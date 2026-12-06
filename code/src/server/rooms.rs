use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::mpsc::{Receiver, Sender, channel, error::TrySendError};
use yrs::sync::{Message, SyncMessage};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, GetString, ReadTxn, StateVector, Text, Transact, Update};

use super::artifacts::{is_assignee, shared_artifact_id};
use super::{internal, members};
use crate::shared::artifact::{self, document_text_ref};
use crate::shared::drawing::{
    DRAWING_POINTS_MAX, POINTS_MAX, SHAPE_ID_MAX, TEXT_MAX, shape_count, shapes_ref,
    shapes_within_limits,
};
use crate::shared::live::{ClosedReason, REMOTE_ORIGIN, RoomEvent};
use crate::shared::validation::{DOCUMENT_MAX, DRAWING_SHAPES_MAX};
use crate::shared::{AppError, ArtifactKind, Member};

/// How long applied changes wait before they are saved, so typing saves in batches.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);

/// How many messages may wait for one connection. Typing sends one per keystroke or
/// so, so this is minutes of edits; only a page that has stopped reading gets here.
pub const QUEUE_LIMIT: usize = 512;

/// A message for one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// A y-sync message, v1 encoded (a binary frame).
    Sync(Vec<u8>),
    /// A room event (a JSON text frame).
    Event(RoomEvent),
}

/// Every open room. Cheap to clone; one per server, shared through the app state.
#[derive(Clone)]
pub struct Rooms {
    inner: Arc<Inner>,
}

struct Inner {
    pool: SqlitePool,
    save_delay: Duration,
    /// One slot per artifact with a room open or on its way in or out. The lock guards
    /// only the map: it is never held across an `.await`.
    slots: Mutex<HashMap<i64, Arc<Slot>>>,
    next_connection: AtomicU64,
}

/// One artifact's place among the open rooms. Its `gate` is held while the room loads,
/// takes a connection, saves and unloads after the last one leaves, or closes; so a
/// join never reads a stale saved state, while other artifacts never wait.
#[derive(Default)]
struct Slot {
    gate: Arc<tokio::sync::Mutex<()>>,
    /// The loaded room; `None` until the first join loads it.
    room: Mutex<Option<Arc<Room>>>,
    /// Out of the map (unloaded or closed): whoever was waiting at the gate starts over.
    retired: AtomicBool,
}

impl Slot {
    fn room(&self) -> Option<Arc<Room>> {
        self.room.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_room(&self, room: Option<Arc<Room>>) {
        *self.room.lock().unwrap_or_else(|e| e.into_inner()) = room;
    }
}

struct Room {
    id: i64,
    task_id: i64,
    kind: ArtifactKind,
    state: Mutex<RoomState>,
    /// Serialises saves, so an older state is never written after a newer one.
    saving: tokio::sync::Mutex<()>,
}

struct RoomState {
    doc: Doc,
    /// In the order they joined.
    connections: Vec<(u64, Peer)>,
    /// Who made the last change not yet saved.
    unsaved_by: Option<i64>,
    /// The presence list last sent to everyone, as member ids.
    presence_sent: Vec<i64>,
    save_scheduled: bool,
    closed: bool,
}

struct Peer {
    /// `None` for a share link's viewer.
    member: Option<Member>,
    can_edit: bool,
    tx: Sender<Outgoing>,
}

impl Peer {
    /// Queue a message. `false` if the queue is full: the page has fallen behind. A
    /// closed queue counts as delivered; that connection is already on its way out.
    fn push(&self, message: Outgoing) -> bool {
        !matches!(self.tx.try_send(message), Err(TrySendError::Full(_)))
    }
}

impl Room {
    fn state(&self) -> MutexGuard<'_, RoomState> {
        // A panic while holding the lock leaves the document as it was before the
        // failed transaction; keep serving it.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl RoomState {
    /// Queue `message` for each connection `to` picks, then drop those that fell behind.
    fn deliver(&mut self, to: impl Fn(u64, &Peer) -> bool, message: &Outgoing) {
        let behind: Vec<u64> = self
            .connections
            .iter()
            .filter(|(id, peer)| to(*id, peer) && !peer.push(message.clone()))
            .map(|(id, _)| *id)
            .collect();
        self.drop_behind(&behind);
    }

    /// Remove connections whose queue is full. Dropping a sender ends that connection's
    /// stream once it has read what is queued; its socket then closes and leaves the
    /// usual way. Everything it sent before was applied, so nothing is lost: the page
    /// reconnects and resyncs.
    fn drop_behind(&mut self, behind: &[u64]) {
        if behind.is_empty() {
            return;
        }
        tracing::info!(connections = ?behind, "dropped connections that fell behind");
        self.connections.retain(|(id, _)| !behind.contains(id));
        self.broadcast_presence();
    }

    fn send(&mut self, connection: u64, message: Outgoing) {
        self.deliver(|id, _| id == connection, &message);
    }

    fn send_all(&mut self, message: &Outgoing) {
        self.deliver(|_, _| true, message);
    }

    fn send_members(&mut self, message: &Outgoing) {
        self.deliver(|_, peer| peer.member.is_some(), message);
    }

    fn members(&self) -> Vec<Member> {
        let mut members: Vec<Member> = Vec::new();
        for member in self
            .connections
            .iter()
            .filter_map(|(_, p)| p.member.as_ref())
        {
            if !members.iter().any(|m| m.id == member.id) {
                members.push(Member {
                    email: String::new(),
                    ..member.clone()
                });
            }
        }
        members
    }

    /// Send the presence list to every member if it changed since it was last sent.
    /// Returns whether it was sent.
    fn broadcast_presence(&mut self) -> bool {
        let members = self.members();
        let ids: Vec<i64> = members.iter().map(|m| m.id).collect();
        if ids == self.presence_sent {
            return false;
        }
        self.presence_sent = ids;
        self.send_members(&Outgoing::Event(RoomEvent::Presence { members }));
        true
    }
}

fn sync(message: SyncMessage) -> Outgoing {
    Outgoing::Sync(Message::Sync(message).encode_v1())
}

fn refused(message: impl Into<String>) -> Outgoing {
    Outgoing::Event(RoomEvent::Refused {
        message: message.into(),
    })
}

/// Why an update was not applied. Nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotAnAssignee,
    TooLarge(ArtifactKind),
    /// A Drawing's shape breaks a limit on its points, text or id.
    ShapeTooLarge,
    Invalid,
    Internal,
}

impl Refusal {
    pub fn message(&self) -> &'static str {
        match self {
            Self::NotAnAssignee => {
                "Only the task's assignees can edit this. Your change was undone."
            }
            Self::TooLarge(ArtifactKind::Document) => {
                "A document can be at most 200,000 characters. Your change was undone."
            }
            Self::TooLarge(ArtifactKind::Drawing) => {
                "A drawing can have at most 5,000 shapes. Your change was undone."
            }
            Self::ShapeTooLarge => "That shape is too big for a drawing. Your change was undone.",
            Self::Invalid => "That change could not be read. Your copy was reloaded.",
            Self::Internal => "Something went wrong saving your change. Your copy was reloaded.",
        }
    }
}

/// What a kind's limit counts: a Document's characters, a Drawing's shapes.
fn limit(kind: ArtifactKind) -> usize {
    match kind {
        ArtifactKind::Document => DOCUMENT_MAX,
        ArtifactKind::Drawing => DRAWING_SHAPES_MAX,
    }
}

/// The artifact's size as its limit counts it.
fn size(doc: &Doc, kind: ArtifactKind) -> usize {
    // Get the root type first: that may need a write transaction.
    match kind {
        ArtifactKind::Document => {
            let text = document_text_ref(doc);
            text.get_string(&doc.transact()).chars().count()
        }
        ArtifactKind::Drawing => {
            let shapes = shapes_ref(doc);
            shape_count(&shapes, &doc.transact())
        }
    }
}

/// An upper bound of the size, cheap to get. Every character or shape an update adds
/// takes at least one byte of it, so `quick_size + update.len()` bounds the result.
fn quick_size(doc: &Doc, kind: ArtifactKind) -> usize {
    match kind {
        // UTF-16 units are never fewer than characters.
        ArtifactKind::Document => {
            let text = document_text_ref(doc);
            text.len(&doc.transact()) as usize
        }
        ArtifactKind::Drawing => size(doc, kind),
    }
}

/// A Drawing's update no longer than this can't break a limit inside a shape: points and
/// text are replaced whole, so they can't outgrow the update that brought them, and every
/// such limit is at least this many bytes. Longer updates get the full check.
const SHAPE_CHECK_BYTES: usize = SHAPE_ID_MAX;
const _: () = assert!(SHAPE_CHECK_BYTES <= TEXT_MAX && SHAPE_CHECK_BYTES <= POINTS_MAX);
// Even if every shape got points through small updates only, the total stays in bounds.
const _: () = assert!(DRAWING_SHAPES_MAX * SHAPE_CHECK_BYTES <= DRAWING_POINTS_MAX);

/// `update` applied to a copy of `doc`, and whether it changed anything. The live
/// document is left alone.
fn trial(doc: &Doc, update: &[u8]) -> Result<(Doc, bool), Refusal> {
    let copy = artifact::load(&artifact::encode(doc)).map_err(|_| Refusal::Internal)?;
    let changed = {
        let mut txn = copy.transact_mut();
        let update = Update::decode_v1(update).map_err(|_| Refusal::Invalid)?;
        txn.apply_update(update).map_err(|_| Refusal::Invalid)?;
        !txn.insert_set().is_empty() || !txn.delete_set().is_empty()
    };
    Ok((copy, changed))
}

impl Rooms {
    pub fn new(pool: SqlitePool) -> Self {
        Self::with_save_delay(pool, SAVE_DELAY)
    }

    pub fn with_save_delay(pool: SqlitePool, save_delay: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool,
                save_delay,
                slots: Mutex::new(HashMap::new()),
                next_connection: AtomicU64::new(1),
            }),
        }
    }

    fn pool(&self) -> &SqlitePool {
        &self.inner.pool
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<i64, Arc<Slot>>> {
        self.inner.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The artifact's slot, made if there is none.
    fn slot(&self, artifact_id: i64) -> Arc<Slot> {
        self.slots().entry(artifact_id).or_default().clone()
    }

    /// Every slot, for walking without holding the map.
    fn all_slots(&self) -> Vec<Arc<Slot>> {
        self.slots().values().cloned().collect()
    }

    /// Every loaded room.
    fn loaded(&self) -> Vec<Arc<Room>> {
        self.all_slots()
            .iter()
            .filter_map(|slot| slot.room())
            .collect()
    }

    /// Take the slot out of the map, with its gate held: the room is gone (unloaded or
    /// closed), and the next join loads afresh into a new slot.
    fn retire(&self, artifact_id: i64, slot: &Arc<Slot>) {
        slot.retired.store(true, Ordering::SeqCst);
        slot.set_room(None);
        let mut slots = self.slots();
        if slots
            .get(&artifact_id)
            .is_some_and(|s| Arc::ptr_eq(s, slot))
        {
            slots.remove(&artifact_id);
        }
    }

    /// Whether an artifact exists, checked before a socket is accepted.
    pub async fn artifact_exists(&self, artifact_id: i64) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artifact WHERE id = ?)")
            .bind(artifact_id)
            .fetch_one(self.pool())
            .await
            .map_err(internal)
    }

    /// Open an artifact's room for `member_id`, loading it if nobody has it open.
    /// `NotFound` if the artifact is gone, `Unauthorized` if the member is.
    pub async fn join(&self, member_id: i64, artifact_id: i64) -> Result<Connection, AppError> {
        let member = members::get_member(self.pool(), member_id)
            .await?
            .ok_or(AppError::Unauthorized)?;
        self.join_as(Some(member), Target::Artifact(artifact_id))
            .await
    }

    /// Open an artifact's room for a share link's viewer: read only, and not in presence.
    /// `NotFound` if the artifact is gone.
    pub async fn join_viewer(&self, token: &str) -> Result<Connection, AppError> {
        self.join_as(None, Target::Share(token)).await
    }

    async fn join_as(
        &self,
        member: Option<Member>,
        target: Target<'_>,
    ) -> Result<Connection, AppError> {
        let member_id = member.as_ref().map(|m| m.id);
        let (tx, rx) = channel(QUEUE_LIMIT);
        let id = self.inner.next_connection.fetch_add(1, Ordering::Relaxed);

        let artifact_id = match target {
            Target::Artifact(id) => id,
            Target::Share(token) => shared_artifact_id(self.pool(), token).await?,
        };
        let (slot, _gate) = loop {
            let slot = self.slot(artifact_id);
            let gate = slot.gate.clone().lock_owned().await;
            if !slot.retired.load(Ordering::SeqCst) {
                break (slot, gate);
            }
        };
        let (room, can_edit) = match self.enter(&slot, artifact_id, member_id, target).await {
            Ok(entered) => entered,
            Err(err) => {
                // Nothing loaded: don't leave an empty slot behind.
                if slot.room().is_none() {
                    self.retire(artifact_id, &slot);
                }
                return Err(err);
            }
        };
        {
            let mut state = room.state();
            let sv = state.doc.transact().state_vector();
            state.connections.push((
                id,
                Peer {
                    member,
                    can_edit,
                    tx,
                },
            ));
            state.send(id, Outgoing::Event(RoomEvent::Permission { can_edit }));
            state.send(id, sync(SyncMessage::SyncStep1(sv)));
            // The newcomer always gets the list; the others only if it changed. A viewer
            // changes nothing and is shown nothing.
            if !state.broadcast_presence() && member_id.is_some() {
                let members = state.members();
                state.send(id, Outgoing::Event(RoomEvent::Presence { members }));
            }
        }
        Ok(Connection {
            id,
            member_id,
            refused_edits: AtomicU32::new(0),
            room,
            slot: slot.clone(),
            rooms: self.clone(),
            outgoing: rx,
        })
    }

    /// With the slot's gate held: check the share link again, load the room if needed,
    /// and work out whether the member may edit.
    async fn enter(
        &self,
        slot: &Slot,
        artifact_id: i64,
        member_id: Option<i64>,
        target: Target<'_>,
    ) -> Result<(Arc<Room>, bool), AppError> {
        // Checked again under the gate `unshared` takes too: a viewer either joins before
        // the link is turned off, and is then closed with the others, or finds it gone.
        // Checking only before the upgrade would let one slip in between.
        if let Target::Share(token) = target
            && shared_artifact_id(self.pool(), token).await? != artifact_id
        {
            return Err(AppError::NotFound);
        }
        let room = match slot.room() {
            Some(room) => room,
            None => {
                let room = Arc::new(self.load(artifact_id).await?);
                slot.set_room(Some(room.clone()));
                room
            }
        };
        let can_edit = match member_id {
            Some(member_id) => is_assignee(self.pool(), room.task_id, member_id).await?,
            None => false,
        };
        Ok((room, can_edit))
    }

    async fn load(&self, artifact_id: i64) -> Result<Room, AppError> {
        let (task_id, kind, content): (i64, String, Vec<u8>) =
            sqlx::query_as("SELECT task_id, kind, content FROM artifact WHERE id = ?")
                .bind(artifact_id)
                .fetch_optional(self.pool())
                .await
                .map_err(internal)?
                .ok_or(AppError::NotFound)?;
        let kind = super::rows::artifact_kind(artifact_id, &kind)?;
        let doc = artifact::load(&content)
            .map_err(|e| internal(format!("artifact {artifact_id}: {e}")))?;
        Ok(Room {
            id: artifact_id,
            task_id,
            kind,
            state: Mutex::new(RoomState {
                doc,
                connections: Vec::new(),
                unsaved_by: None,
                presence_sent: Vec::new(),
                save_scheduled: false,
                closed: false,
            }),
            saving: tokio::sync::Mutex::new(()),
        })
    }

    /// Write a room's unsaved changes to the database.
    async fn save(&self, room: &Room) {
        let _saving = room.saving.lock().await;
        let (content, by) = {
            let mut state = room.state();
            state.save_scheduled = false;
            match state.unsaved_by.take() {
                Some(by) if !state.closed => (artifact::encode(&state.doc), by),
                _ => return,
            }
        };
        let result = sqlx::query(
            "UPDATE artifact
             SET content = ?, changed_by = ?, changed_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?",
        )
        .bind(content)
        .bind(by)
        .bind(room.id)
        .execute(self.pool())
        .await;
        if let Err(err) = result {
            tracing::error!(artifact = room.id, error = %err, "could not save artifact");
            // Try again with the next change or when the room unloads.
            room.state().unsaved_by.get_or_insert(by);
        }
    }

    fn schedule_save(&self, room: &Arc<Room>) {
        let rooms = self.clone();
        let room = room.clone();
        tokio::spawn(async move {
            tokio::time::sleep(rooms.inner.save_delay).await;
            rooms.save(&room).await;
        });
    }

    /// Save one artifact's unsaved changes now, if its room is open.
    pub async fn save_artifact(&self, artifact_id: i64) {
        let room = self.slots().get(&artifact_id).and_then(|slot| slot.room());
        if let Some(room) = room {
            self.save(&room).await;
        }
    }

    /// Save every room's unsaved changes now.
    pub async fn save_all(&self) {
        for room in self.loaded() {
            self.save(&room).await;
        }
    }

    /// The task's assignees changed: tell each open connection of its rooms whether it
    /// may edit now.
    pub async fn assignees_changed(&self, task_id: i64) -> Result<(), AppError> {
        let open: Vec<Arc<Slot>> = self
            .all_slots()
            .into_iter()
            .filter(|slot| slot.room().is_some_and(|room| room.task_id == task_id))
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        let assignees: Vec<i64> =
            sqlx::query_scalar("SELECT member_id FROM task_assignee WHERE task_id = ?")
                .bind(task_id)
                .fetch_all(self.pool())
                .await
                .map_err(internal)?;
        for slot in open {
            // Under the gate, so a join that read the old assignees has finished adding
            // its connection (and is corrected here), or hasn't started (and reads the new).
            let _gate = slot.gate.lock().await;
            let Some(room) = slot.room() else { continue };
            let mut state = room.state();
            let mut behind = Vec::new();
            for (id, peer) in state.connections.iter_mut() {
                let Some(member) = &peer.member else { continue };
                let can_edit = assignees.contains(&member.id);
                if peer.can_edit != can_edit {
                    peer.can_edit = can_edit;
                    if !peer.push(Outgoing::Event(RoomEvent::Permission { can_edit })) {
                        behind.push(*id);
                    }
                }
            }
            state.drop_behind(&behind);
        }
        Ok(())
    }

    /// An artifact's share link was turned off: close the connections that came through
    /// it. Members keep theirs.
    pub async fn unshared(&self, artifact_id: i64) {
        let slot = self.slots().get(&artifact_id).cloned();
        let Some(slot) = slot else { return };
        let _gate = slot.gate.lock().await;
        let Some(room) = slot.room() else { return };
        let mut state = room.state();
        let closed = Outgoing::Event(RoomEvent::Closed {
            reason: ClosedReason::ShareRevoked,
        });
        // Dropping a viewer's sender ends its stream after this event; its socket then
        // leaves, and the last one out unloads the room as usual.
        state.connections.retain(|(_, peer)| {
            if peer.member.is_some() {
                return true;
            }
            // Removed either way; a full queue just misses the notice.
            peer.push(closed.clone());
            false
        });
    }

    /// A task was deleted: close its rooms.
    pub async fn task_deleted(&self, task_id: i64) {
        self.close_where(|room| room.task_id == task_id, ClosedReason::TaskDeleted)
            .await;
    }

    /// An artifact was deleted: close its room.
    pub async fn artifact_deleted(&self, artifact_id: i64) {
        self.close_where(|room| room.id == artifact_id, ClosedReason::ArtifactDeleted)
            .await;
    }

    async fn close_where(&self, matches: impl Fn(&Room) -> bool, reason: ClosedReason) {
        for slot in self.all_slots() {
            if !slot.room().is_some_and(|room| matches(&room)) {
                continue;
            }
            let _gate = slot.gate.lock().await;
            // It may have unloaded while we waited.
            let Some(room) = slot.room() else { continue };
            {
                let mut state = room.state();
                state.closed = true;
                state.send_all(&Outgoing::Event(RoomEvent::Closed { reason }));
                // Dropping the senders ends each connection's stream after this event.
                state.connections.clear();
            }
            self.retire(room.id, &slot);
        }
    }

    /// How many rooms are loaded (for tests).
    pub async fn open_rooms(&self) -> usize {
        self.loaded().len()
    }
}

/// One member's connection to a room. Read what to send from [`Connection::next`], hand
/// what arrives to [`Connection::receive`], and call [`Connection::leave`] at the end.
/// What the socket should do after a message from its page.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    KeepOpen,
    /// The page keeps sending changes it may not make: drop it.
    Close,
}

/// How many refused edits a page that can't edit may send before it is dropped. A real
/// page sends none: its editor is read only, and after a refusal it starts over.
pub const MAX_REFUSED_EDITS: u32 = 3;

/// What a page asks to join.
enum Target<'a> {
    Artifact(i64),
    Share(&'a str),
}

pub struct Connection {
    id: u64,
    /// `None` for a share link's viewer.
    member_id: Option<i64>,
    /// Edits refused because this page can't edit.
    refused_edits: AtomicU32,
    room: Arc<Room>,
    slot: Arc<Slot>,
    rooms: Rooms,
    outgoing: Receiver<Outgoing>,
}

impl Connection {
    pub fn artifact_id(&self) -> i64 {
        self.room.id
    }

    /// The next message for this connection. `None` once the room has closed.
    pub async fn next(&mut self) -> Option<Outgoing> {
        self.outgoing.recv().await
    }

    /// A message waiting for this connection, if any (for tests).
    pub fn try_next(&mut self) -> Option<Outgoing> {
        self.outgoing.try_recv().ok()
    }

    /// Handle a y-sync message from the member's page.
    pub async fn receive(&self, data: &[u8]) -> Flow {
        let message = match Message::decode_v1(data) {
            Ok(message) => message,
            Err(_) => {
                self.room
                    .state()
                    .send(self.id, refused(Refusal::Invalid.message()));
                return Flow::KeepOpen;
            }
        };
        match message {
            Message::Sync(SyncMessage::SyncStep1(sv)) => self.send_missing(&sv),
            Message::Sync(SyncMessage::SyncStep2(_) | SyncMessage::Update(_))
                if self.member_id.is_none() => {}
            Message::Sync(SyncMessage::SyncStep2(update) | SyncMessage::Update(update)) => {
                if let Err(refusal) = self.apply(&update).await {
                    self.room.state().send(self.id, refused(refusal.message()));
                    if refusal == Refusal::NotAnAssignee
                        && self.refused_edits.fetch_add(1, Ordering::Relaxed) + 1
                            >= MAX_REFUSED_EDITS
                    {
                        return Flow::Close;
                    }
                }
            }
            // Awareness and auth messages aren't used: presence is sent as a room event.
            _ => {}
        }
        Flow::KeepOpen
    }

    fn send_missing(&self, sv: &StateVector) {
        let mut state = self.room.state();
        let update = state.doc.transact().encode_state_as_update_v1(sv);
        state.send(self.id, sync(SyncMessage::SyncStep2(update)));
    }

    /// Apply an update from this member, relay what it changed, and schedule a save.
    pub async fn apply(&self, update: &[u8]) -> Result<(), Refusal> {
        if Update::decode_v1(update)
            .map_err(|_| Refusal::Invalid)?
            .is_empty()
        {
            return Ok(());
        }
        let can_edit = match self.member_id {
            Some(member_id) => is_assignee(self.rooms.pool(), self.room.task_id, member_id)
                .await
                .map_err(|_| Refusal::Internal)?,
            None => false,
        };

        let mut state = self.room.state();
        if state.closed {
            return Ok(());
        }
        let Some(member_id) = self.member_id.filter(|_| can_edit) else {
            // A page that can't edit still answers the sync handshake; that's fine as long
            // as it brings nothing new.
            return match trial(&state.doc, update)? {
                (_, false) => Ok(()),
                (_, true) => Err(Refusal::NotAnAssignee),
            };
        };
        // Only an update that might cross a limit needs the full check.
        let (kind, max) = (self.room.kind, limit(self.room.kind));
        let check_size = quick_size(&state.doc, kind) + update.len() > max;
        let check_shapes = kind == ArtifactKind::Drawing && update.len() > SHAPE_CHECK_BYTES;
        if check_size || check_shapes {
            let (after, _) = trial(&state.doc, update)?;
            if check_size && size(&after, kind) > max {
                return Err(Refusal::TooLarge(kind));
            }
            if check_shapes {
                let shapes = shapes_ref(&after);
                if !shapes_within_limits(&shapes, &after.transact()) {
                    return Err(Refusal::ShapeTooLarge);
                }
            }
        }
        let changes = {
            let mut txn = state.doc.transact_mut_with(REMOTE_ORIGIN);
            let decoded = Update::decode_v1(update).map_err(|_| Refusal::Invalid)?;
            txn.apply_update(decoded).map_err(|_| Refusal::Invalid)?;
            if txn.insert_set().is_empty() && txn.delete_set().is_empty() {
                None
            } else {
                Some(txn.encode_update_v1())
            }
        };
        let Some(changes) = changes else {
            return Ok(());
        };
        let relay = sync(SyncMessage::Update(changes));
        state.deliver(|id, _| id != self.id, &relay);
        state.unsaved_by = Some(member_id);
        if !state.save_scheduled {
            state.save_scheduled = true;
            drop(state);
            self.rooms.schedule_save(&self.room);
        }
        Ok(())
    }

    /// Leave the room. The last one out saves it and unloads it.
    pub async fn leave(self) {
        let _gate = self.slot.gate.lock().await;
        let empty = {
            let mut state = self.room.state();
            state.connections.retain(|(id, _)| *id != self.id);
            state.broadcast_presence();
            state.connections.is_empty() && !state.closed
        };
        // A closed room was already retired. Nobody joins while the gate is held, so the
        // room stays empty through the save.
        if empty && !self.slot.retired.load(Ordering::SeqCst) {
            self.rooms.save(&self.room).await;
            self.rooms.retire(self.room.id, &self.slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::artifacts::{
        create_artifact, get_artifact, share_artifact, unshare_artifact,
    };
    use crate::server::tasks::{delete_task, get_task, update_task};
    use crate::server::test_support::{test_member, test_pool, test_task};
    use crate::shared::TaskInput;
    use crate::shared::artifact::utf16_diff;
    use crate::shared::drawing::{
        POINTS_MAX, SHAPE_ID_MAX, Shape, ShapeKind, TEXT_MAX, insert_shape, move_shape,
        read_shapes, remove_shape,
    };
    use crate::shared::live::LOCAL_ORIGIN;
    use yrs::{MapRef, TransactionMut};

    /// A page in a browser: its own copy of the document, kept in sync over a connection.
    struct Page {
        conn: Connection,
        doc: Doc,
        can_edit: bool,
        presence: Vec<String>,
        /// The emails in the last presence list.
        presence_emails: Vec<String>,
        /// How many presence lists arrived.
        presence_updates: usize,
        refusals: Vec<String>,
        closed: Option<ClosedReason>,
        /// The server said to drop this page's socket.
        dropped: bool,
    }

    impl Page {
        async fn open(rooms: &Rooms, member: i64, artifact: i64) -> Page {
            Page::start(rooms.join(member, artifact).await.unwrap()).await
        }

        /// A share link's page. Alice shares the artifact first (or reuses its link).
        async fn open_viewer(s: &Setup, artifact: i64) -> Page {
            let token = share_artifact(&s.pool, s.alice, artifact).await.unwrap();
            Page::start(s.rooms.join_viewer(&token).await.unwrap()).await
        }

        async fn start(conn: Connection) -> Page {
            let mut page = Page {
                conn,
                doc: artifact::new_doc(),
                can_edit: false,
                presence: Vec::new(),
                presence_emails: Vec::new(),
                presence_updates: 0,
                refusals: Vec::new(),
                closed: None,
                dropped: false,
            };
            page.sync().await;
            page
        }

        /// Start the handshake from this side and handle everything waiting.
        async fn sync(&mut self) {
            let sv = self.doc.transact().state_vector();
            let flow = self
                .conn
                .receive(&Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1())
                .await;
            self.dropped |= flow == Flow::Close;
            self.pump().await;
        }

        /// Handle every message the server has sent so far.
        async fn pump(&mut self) {
            while let Some(message) = self.conn.try_next() {
                match message {
                    Outgoing::Event(RoomEvent::Permission { can_edit }) => self.can_edit = can_edit,
                    Outgoing::Event(RoomEvent::Presence { members }) => {
                        self.presence_emails = members.iter().map(|m| m.email.clone()).collect();
                        self.presence = members.into_iter().map(|m| m.username).collect();
                        self.presence_updates += 1;
                    }
                    Outgoing::Event(RoomEvent::Refused { message }) => self.refusals.push(message),
                    Outgoing::Event(RoomEvent::Closed { reason }) => self.closed = Some(reason),
                    Outgoing::Sync(bytes) => match Message::decode_v1(&bytes).unwrap() {
                        Message::Sync(SyncMessage::SyncStep1(sv)) => {
                            let update = self.doc.transact().encode_state_as_update_v1(&sv);
                            let reply = Message::Sync(SyncMessage::SyncStep2(update)).encode_v1();
                            let flow = self.conn.receive(&reply).await;
                            self.dropped |= flow == Flow::Close;
                        }
                        Message::Sync(SyncMessage::SyncStep2(u) | SyncMessage::Update(u)) => {
                            self.doc
                                .transact_mut_with(REMOTE_ORIGIN)
                                .apply_update(Update::decode_v1(&u).unwrap())
                                .unwrap();
                        }
                        other => panic!("unexpected {other:?}"),
                    },
                }
            }
        }

        fn text(&self) -> String {
            document_text_ref(&self.doc).get_string(&self.doc.transact())
        }

        /// Change the text locally, as typing would, and return the update without sending it.
        fn edit_offline(&self, new: &str) -> Vec<u8> {
            let text = document_text_ref(&self.doc);
            let mut txn = self.doc.transact_mut_with(LOCAL_ORIGIN);
            let old = text.get_string(&txn);
            let (start, removed, inserted) = utf16_diff(&old, new);
            if removed > 0 {
                text.remove_range(&mut txn, start, removed);
            }
            if !inserted.is_empty() {
                text.insert(&mut txn, start, inserted);
            }
            txn.encode_update_v1()
        }

        fn shapes(&self) -> Vec<Shape> {
            read_shapes(&shapes_ref(&self.doc), &self.doc.transact())
        }

        /// Change the shapes locally and return the update without sending it.
        fn draw_offline(&self, f: impl FnOnce(&MapRef, &mut TransactionMut)) -> Vec<u8> {
            let map = shapes_ref(&self.doc);
            let mut txn = self.doc.transact_mut_with(LOCAL_ORIGIN);
            f(&map, &mut txn);
            txn.encode_update_v1()
        }

        async fn draw(&mut self, f: impl FnOnce(&MapRef, &mut TransactionMut)) {
            let update = self.draw_offline(f);
            self.send(update).await;
        }

        /// Type `new` and send it.
        async fn edit(&mut self, new: &str) {
            let update = self.edit_offline(new);
            self.send(update).await;
        }

        async fn send(&mut self, update: Vec<u8>) {
            let flow = self
                .conn
                .receive(&Message::Sync(SyncMessage::Update(update)).encode_v1())
                .await;
            self.dropped |= flow == Flow::Close;
            self.pump().await;
        }
    }

    struct Setup {
        pool: SqlitePool,
        rooms: Rooms,
        task: i64,
        doc: i64,
        alice: i64,
        bob: i64,
        carol: i64,
    }

    /// Alice and Bob are assigned to a task with one Document; Carol isn't.
    async fn setup() -> Setup {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let carol = test_member(&pool, "carol").await;
        let task = test_task(&pool, alice, &[alice, bob]).await;
        let doc = create_artifact(&pool, alice, task, ArtifactKind::Document, "Notes")
            .await
            .unwrap();
        // A long delay, so tests see saves only when they ask for them.
        let rooms = Rooms::with_save_delay(pool.clone(), Duration::from_secs(3600));
        Setup {
            pool,
            rooms,
            task,
            doc,
            alice,
            bob,
            carol,
        }
    }

    async fn stored_text(s: &Setup) -> String {
        match get_artifact(
            &s.pool,
            s.alice,
            s.task,
            s.doc,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap()
        .content
        {
            crate::shared::ArtifactContent::Document(text) => text,
            other => panic!("not a Document: {other:?}"),
        }
    }

    async fn set_assignees(s: &Setup, assignees: &[i64]) {
        let mut input = TaskInput::from(&get_task(&s.pool, s.task, "2030-01-01").await.unwrap());
        input.assignee_ids = assignees.to_vec();
        update_task(&s.pool, &s.rooms, s.task, &input)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_viewer_watches_live_but_never_edits_or_shows_in_presence() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("# Plan").await;
        let lists_before = alice.presence_updates;

        let mut viewer = Page::open_viewer(&s, s.doc).await;
        alice.pump().await;
        assert!(!viewer.can_edit);
        assert_eq!(viewer.text(), "# Plan");
        // Nobody is told about the viewer, and the viewer isn't told who is here.
        assert_eq!(alice.presence_updates, lists_before);
        assert_eq!(alice.presence, ["alice"]);
        assert_eq!(viewer.presence_updates, 0);

        // Changes reach the viewer live.
        alice.edit("# Plan\n\nStep one").await;
        viewer.pump().await;
        assert_eq!(viewer.text(), "# Plan\n\nStep one");

        // A viewer's own changes are dropped unread: nothing is refused, nothing
        // changes, and the socket stays open (a viewer can't do harm by sending).
        for _ in 0..MAX_REFUSED_EDITS + 2 {
            viewer.edit("vandalised").await;
        }
        assert!(viewer.refusals.is_empty());
        assert!(!viewer.dropped);
        alice.pump().await;
        assert_eq!(alice.text(), "# Plan\n\nStep one");

        // Leaving doesn't change presence either.
        viewer.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence_updates, lists_before);
    }

    #[tokio::test]
    async fn a_viewer_is_never_told_who_comes_and_goes() {
        let s = setup().await;
        let mut viewer = Page::open_viewer(&s, s.doc).await;

        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let bob = Page::open(&s.rooms, s.bob, s.doc).await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "bob"]);
        bob.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice"]);

        viewer.pump().await;
        assert_eq!(viewer.presence_updates, 0);
        assert!(viewer.presence.is_empty());
    }

    #[tokio::test]
    async fn presence_carries_no_emails() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let _bob = Page::open(&s.rooms, s.bob, s.doc).await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "bob"]);
        assert_eq!(alice.presence_emails, ["", ""]);
    }

    #[tokio::test]
    async fn turning_a_share_link_off_closes_only_its_viewers() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut viewer = Page::open_viewer(&s, s.doc).await;
        let mut other_viewer = Page::open_viewer(&s, s.doc).await;

        unshare_artifact(&s.pool, &s.rooms, s.alice, s.doc)
            .await
            .unwrap();
        viewer.pump().await;
        other_viewer.pump().await;
        alice.pump().await;
        assert_eq!(viewer.closed, Some(ClosedReason::ShareRevoked));
        assert_eq!(other_viewer.closed, Some(ClosedReason::ShareRevoked));
        // Their streams end, so their sockets close.
        assert_eq!(viewer.conn.next().await, None);
        assert_eq!(alice.closed, None);

        // The member keeps editing in the same room.
        alice.edit("still here").await;
        assert!(alice.refusals.is_empty());
        assert_eq!(s.rooms.open_rooms().await, 1);
        viewer.conn.leave().await;
        other_viewer.conn.leave().await;
        assert_eq!(s.rooms.open_rooms().await, 1);
    }

    #[tokio::test]
    async fn a_viewer_cannot_join_once_the_link_is_turned_off() {
        let s = setup().await;
        let token = share_artifact(&s.pool, s.alice, s.doc).await.unwrap();
        // Checked before the socket upgrade...
        assert_eq!(shared_artifact_id(&s.pool, &token).await, Ok(s.doc));
        // ...then turned off before the viewer joins.
        unshare_artifact(&s.pool, &s.rooms, s.alice, s.doc)
            .await
            .unwrap();
        assert_eq!(
            s.rooms.join_viewer(&token).await.err(),
            Some(AppError::NotFound)
        );
        assert_eq!(s.rooms.open_rooms().await, 0, "nothing was loaded for it");
        assert_eq!(
            s.rooms.join_viewer("not-a-token").await.err(),
            Some(AppError::NotFound)
        );
    }

    #[tokio::test]
    async fn deleting_a_shared_artifact_closes_its_viewers() {
        let s = setup().await;
        let mut viewer = Page::open_viewer(&s, s.doc).await;
        crate::server::artifacts::delete_artifact(&s.pool, &s.rooms, s.alice, s.doc)
            .await
            .unwrap();
        viewer.pump().await;
        assert_eq!(viewer.closed, Some(ClosedReason::ArtifactDeleted));
    }

    #[tokio::test]
    async fn joining_sends_permission_presence_and_the_current_text() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("# Plan").await;
        let carol = Page::open(&s.rooms, s.carol, s.doc).await;
        alice.pump().await;

        assert!(alice.can_edit);
        assert!(!carol.can_edit);
        assert_eq!(carol.text(), "# Plan");
        assert_eq!(carol.presence, ["alice", "carol"]);
        assert_eq!(alice.presence, ["alice", "carol"]);

        // The same member twice (two tabs) shows once.
        let again = Page::open(&s.rooms, s.alice, s.doc).await;
        assert_eq!(again.presence, ["alice", "carol"]);
        assert_eq!(s.rooms.open_rooms().await, 1);
    }

    #[tokio::test]
    async fn edits_are_relayed_to_everyone_else() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        let mut carol = Page::open(&s.rooms, s.carol, s.doc).await;

        alice.edit("Hello").await;
        bob.pump().await;
        carol.pump().await;
        assert_eq!(bob.text(), "Hello");
        assert_eq!(carol.text(), "Hello", "non-assignees watch live");
    }

    #[tokio::test]
    async fn concurrent_edits_from_two_members_both_survive() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        alice.edit("middle").await;
        bob.pump().await;

        // Both type before seeing the other's change.
        let from_alice = alice.edit_offline("start middle");
        let from_bob = bob.edit_offline("middle end");
        alice.send(from_alice).await;
        bob.send(from_bob).await;
        alice.pump().await;
        bob.pump().await;

        assert_eq!(alice.text(), "start middle end");
        assert_eq!(bob.text(), "start middle end");
        alice.conn.leave().await;
        bob.conn.leave().await;
        assert_eq!(stored_text(&s).await, "start middle end");
    }

    #[tokio::test]
    async fn edits_made_offline_merge_on_reconnect() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        alice.edit("one").await;
        bob.pump().await;

        // Bob's connection drops; he keeps typing while Alice does too.
        let Page { conn, doc, .. } = bob;
        conn.leave().await;
        let offline = Page {
            conn: s.rooms.join(s.bob, s.doc).await.unwrap(),
            doc,
            can_edit: true,
            presence: Vec::new(),
            presence_emails: Vec::new(),
            presence_updates: 0,
            refusals: Vec::new(),
            closed: None,
            dropped: false,
        };
        offline.edit_offline("one two");
        alice.edit("zero one").await;

        let mut bob = offline;
        bob.sync().await;
        alice.pump().await;
        assert_eq!(bob.text(), "zero one two");
        assert_eq!(alice.text(), "zero one two");
    }

    #[tokio::test]
    async fn updates_from_non_assignees_are_refused_and_change_nothing() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("Alice's").await;
        let mut carol = Page::open(&s.rooms, s.carol, s.doc).await;
        assert!(carol.refusals.is_empty(), "the handshake alone is fine");

        carol.edit("Carol's").await;
        assert_eq!(carol.refusals.len(), 1);
        alice.pump().await;
        assert_eq!(alice.text(), "Alice's");

        assert!(!carol.dropped, "one refusal is forgiven");

        // The creator isn't special: Alice, once unassigned, is refused too.
        set_assignees(&s, &[s.bob]).await;
        alice.edit("Alice again").await;
        assert_eq!(alice.refusals.len(), 1);
        let bob = Page::open(&s.rooms, s.bob, s.doc).await;
        assert_eq!(bob.text(), "Alice's");
    }

    #[tokio::test]
    async fn a_page_that_keeps_sending_refused_edits_is_dropped() {
        let s = setup().await;
        let mut carol = Page::open(&s.rooms, s.carol, s.doc).await;
        // Each try starts from a fresh copy, as a real page does after a refusal, so each
        // one is a change on its own rather than waiting on the one refused before.
        for n in 1..MAX_REFUSED_EDITS {
            carol.doc = Doc::new();
            carol.edit(&format!("try {n}")).await;
            assert!(!carol.dropped);
        }
        carol.doc = Doc::new();
        carol.edit("once more").await;
        assert_eq!(carol.refusals.len() as u32, MAX_REFUSED_EDITS);
        assert!(carol.dropped);

        // Other refusals don't count: an assignee sending garbage stays.
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        for _ in 0..MAX_REFUSED_EDITS + 1 {
            alice.send(vec![0xff, 0x01]).await;
        }
        assert!(!alice.dropped);
    }

    #[tokio::test]
    async fn an_update_over_the_size_limit_is_refused_whole() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        let full = format!("{}x", "é".repeat(DOCUMENT_MAX - 1));
        alice.edit(&full).await;
        bob.pump().await;
        assert!(alice.refusals.is_empty(), "exactly at the limit is fine");

        alice.edit(&format!("{full}🎉")).await;
        assert_eq!(alice.refusals.len(), 1);
        bob.pump().await;
        assert_eq!(bob.text(), full, "nothing of it was applied or relayed");
        alice.conn.leave().await;
        bob.conn.leave().await;
        assert_eq!(stored_text(&s).await, full);
    }

    #[tokio::test]
    async fn assignee_changes_are_pushed_to_open_connections() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut carol = Page::open(&s.rooms, s.carol, s.doc).await;
        assert!(alice.can_edit && !carol.can_edit);

        set_assignees(&s, &[s.carol]).await;
        alice.pump().await;
        carol.pump().await;
        assert!(!alice.can_edit, "removed: read-only now");
        assert!(carol.can_edit, "added: editable now");

        carol.edit("Carol's turn").await;
        assert!(carol.refusals.is_empty());
        alice.pump().await;
        assert_eq!(alice.text(), "Carol's turn");
    }

    #[tokio::test]
    async fn deleting_the_task_or_artifact_closes_rooms() {
        let s = setup().await;
        let other = create_artifact(&s.pool, s.alice, s.task, ArtifactKind::Document, "Other")
            .await
            .unwrap();
        let mut one = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut two = Page::open(&s.rooms, s.bob, other).await;

        crate::server::artifacts::delete_artifact(&s.pool, &s.rooms, s.alice, s.doc)
            .await
            .unwrap();
        one.pump().await;
        two.pump().await;
        assert_eq!(one.closed, Some(ClosedReason::ArtifactDeleted));
        assert_eq!(two.closed, None);
        assert_eq!(one.conn.next().await, None, "the connection ends");

        delete_task(&s.pool, &s.rooms, s.alice, s.task)
            .await
            .unwrap();
        two.pump().await;
        assert_eq!(two.closed, Some(ClosedReason::TaskDeleted));
        assert_eq!(s.rooms.open_rooms().await, 0);
        assert_eq!(
            s.rooms.join(s.alice, other).await.err(),
            Some(AppError::NotFound)
        );
        one.conn.leave().await;
        two.conn.leave().await;
    }

    #[tokio::test]
    async fn a_refused_delete_or_unshare_closes_nothing() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut viewer = Page::open_viewer(&s, s.doc).await;

        // Carol isn't an assignee, and only the creator (Alice) may delete the task.
        let refused = [
            crate::server::artifacts::delete_artifact(&s.pool, &s.rooms, s.carol, s.doc).await,
            unshare_artifact(&s.pool, &s.rooms, s.carol, s.doc).await,
            delete_task(&s.pool, &s.rooms, s.bob, s.task).await,
        ];
        assert!(
            refused.iter().all(|r| *r == Err(AppError::Forbidden)),
            "{refused:?}"
        );
        alice.pump().await;
        viewer.pump().await;
        assert_eq!(alice.closed, None);
        assert_eq!(viewer.closed, None);
        assert_eq!(s.rooms.open_rooms().await, 1);
    }

    /// The loaded room of an artifact, to hold its save lock in race tests.
    fn loaded_room(s: &Setup, artifact: i64) -> Arc<Room> {
        s.rooms
            .slots()
            .get(&artifact)
            .and_then(|slot| slot.room())
            .unwrap()
    }

    /// Let spawned tasks run until they wait on something.
    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn a_join_while_the_last_one_leaves_reads_what_was_saved() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("Saved on the way out").await;

        // Hold the save, so Alice's leave stops inside it.
        let room = loaded_room(&s, s.doc);
        let saving = room.saving.lock().await;
        let leave = tokio::spawn(alice.conn.leave());
        settle().await;
        let rooms = s.rooms.clone();
        let (bob, doc) = (s.bob, s.doc);
        let join = tokio::spawn(async move { rooms.join(bob, doc).await });
        settle().await;
        assert!(!join.is_finished(), "the join waits for the save");

        drop(saving);
        leave.await.unwrap();
        let bob = Page::start(join.await.unwrap().unwrap()).await;
        assert_eq!(bob.text(), "Saved on the way out");
        assert_eq!(stored_text(&s).await, "Saved on the way out");
        assert_eq!(s.rooms.open_rooms().await, 1);
        assert!(!Arc::ptr_eq(&bob.conn.room, &room), "loaded afresh");
    }

    #[tokio::test]
    async fn two_joins_while_the_room_loads_share_one_room() {
        let s = setup().await;
        let (one, two) = tokio::join!(s.rooms.join(s.alice, s.doc), s.rooms.join(s.bob, s.doc));
        let mut one = Page::start(one.unwrap()).await;
        let mut two = Page::start(two.unwrap()).await;
        assert!(Arc::ptr_eq(&one.conn.room, &two.conn.room));
        assert_eq!(s.rooms.open_rooms().await, 1);

        one.edit("Both here").await;
        two.pump().await;
        assert_eq!(two.text(), "Both here");
        one.pump().await;
        assert_eq!(one.presence, ["alice", "bob"]);
    }

    #[tokio::test]
    async fn a_save_holds_up_only_its_own_artifact() {
        let s = setup().await;
        let other = create_artifact(&s.pool, s.alice, s.task, ArtifactKind::Document, "Other")
            .await
            .unwrap();
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("Unsaved").await;

        let room = loaded_room(&s, s.doc);
        let saving = room.saving.lock().await;
        let leave = tokio::spawn(alice.conn.leave());
        settle().await;

        // Another artifact opens while this one is stuck saving...
        let wait = Duration::from_secs(1);
        let elsewhere = tokio::time::timeout(wait, s.rooms.join(s.bob, other)).await;
        assert!(
            matches!(elsewhere, Ok(Ok(_))),
            "another artifact doesn't wait"
        );
        // ...while this one waits for its save.
        let here = tokio::time::timeout(Duration::from_millis(50), s.rooms.join(s.bob, s.doc));
        assert!(here.await.is_err(), "its own artifact waits");

        drop(saving);
        leave.await.unwrap();
        assert_eq!(stored_text(&s).await, "Unsaved");
        let bob = Page::open(&s.rooms, s.bob, s.doc).await;
        assert_eq!(bob.text(), "Unsaved");
    }

    #[tokio::test]
    async fn saves_record_the_last_change_and_the_last_one_out_unloads() {
        let s = setup().await;
        sqlx::query("UPDATE artifact SET changed_at = '2029-01-01T00:00:00Z' WHERE id = ?")
            .bind(s.doc)
            .execute(&s.pool)
            .await
            .unwrap();
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        let carol = Page::open(&s.rooms, s.carol, s.doc).await;

        // Watching and empty handshakes are not changes.
        s.rooms.save_all().await;
        let row = get_artifact(
            &s.pool,
            s.alice,
            s.task,
            s.doc,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(row.artifact.changed_at, "2029-01-01T00:00:00Z");

        alice.edit("A").await;
        bob.pump().await;
        bob.edit("AB").await;
        s.rooms.save_all().await;
        let row = get_artifact(
            &s.pool,
            s.alice,
            s.task,
            s.doc,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(
            row.content,
            crate::shared::ArtifactContent::Document("AB".into())
        );
        assert_eq!(row.artifact.changed_by.username, "bob");
        assert_ne!(row.artifact.changed_at, "2029-01-01T00:00:00Z");

        alice.pump().await;
        alice.edit("ABC").await;
        alice.conn.leave().await;
        bob.conn.leave().await;
        assert_eq!(s.rooms.open_rooms().await, 1, "Carol still has it open");
        carol.conn.leave().await;
        assert_eq!(s.rooms.open_rooms().await, 0);
        let row = get_artifact(
            &s.pool,
            s.alice,
            s.task,
            s.doc,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(
            row.content,
            crate::shared::ArtifactContent::Document("ABC".into())
        );
        assert_eq!(row.artifact.changed_by.username, "alice");
    }

    #[tokio::test]
    async fn changes_save_on_their_own_after_a_short_delay() {
        let s = setup().await;
        let rooms = Rooms::with_save_delay(s.pool.clone(), Duration::from_millis(20));
        let mut alice = Page::open(&rooms, s.alice, s.doc).await;
        alice.edit("soon").await;
        // Poll rather than sleep a fixed time: done as soon as the save lands, and a slow
        // machine gets five seconds before the test fails.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while stored_text(&s).await != "soon" {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the change was not saved on its own"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        alice.conn.leave().await;
    }

    /// Makes every save of an artifact's content fail, as a full disk or a lost database
    /// would, until `allow_saves`.
    async fn refuse_saves(pool: &SqlitePool) {
        sqlx::query(
            "CREATE TRIGGER refuse_saves BEFORE UPDATE OF content ON artifact
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .execute(pool)
        .await
        .unwrap();
    }

    async fn allow_saves(pool: &SqlitePool) {
        sqlx::query("DROP TRIGGER refuse_saves")
            .execute(pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_failed_save_is_retried_with_the_next_change_and_nothing_is_lost() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        alice.edit("first").await;
        refuse_saves(&s.pool).await;
        s.rooms.save_artifact(s.doc).await;
        assert_eq!(stored_text(&s).await, "", "the save failed");
        allow_saves(&s.pool).await;
        // The next save writes the change that failed along with the new one.
        alice.edit("first, second").await;
        s.rooms.save_artifact(s.doc).await;
        assert_eq!(stored_text(&s).await, "first, second");
        alice.conn.leave().await;
    }

    #[tokio::test]
    async fn a_failed_save_is_retried_when_the_room_unloads() {
        let s = setup().await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        bob.edit("kept").await;
        refuse_saves(&s.pool).await;
        s.rooms.save_all().await;
        assert_eq!(stored_text(&s).await, "", "the save failed");
        allow_saves(&s.pool).await;
        // No further change: the last one out saves what is still unsaved.
        bob.conn.leave().await;
        assert_eq!(s.rooms.open_rooms().await, 0);
        assert_eq!(stored_text(&s).await, "kept");
        let row = get_artifact(
            &s.pool,
            s.alice,
            s.task,
            s.doc,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(
            row.artifact.changed_by.username, "bob",
            "still credited to Bob"
        );
    }

    #[tokio::test]
    async fn presence_follows_joins_and_leaves() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        assert_eq!(alice.presence, ["alice"]);
        let bob = Page::open(&s.rooms, s.bob, s.doc).await;
        let carol = Page::open(&s.rooms, s.carol, s.doc).await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "bob", "carol"], "in join order");
        bob.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "carol"]);
        carol.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice"]);
    }

    #[tokio::test]
    async fn a_page_that_stops_reading_is_dropped_and_the_others_keep_up() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut viewer = Page::open_viewer(&s, s.doc).await;
        // Bob's page joins, then never reads again (a stalled phone).
        let mut bob = s.rooms.join(s.bob, s.doc).await.unwrap();
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "bob"]);

        let mut text = String::new();
        for i in 0..QUEUE_LIMIT + 10 {
            text.push(char::from(b'a' + (i % 26) as u8));
            alice.edit(&text).await;
            viewer.pump().await;
        }
        assert_eq!(viewer.text(), text, "a page that reads keeps up");
        assert!(viewer.closed.is_none());
        assert_eq!(alice.presence, ["alice"], "Bob is gone from presence");

        // Bob's stream hands over what was queued, then ends: its socket would close.
        let mut queued = 0;
        while bob.next().await.is_some() {
            queued += 1;
        }
        assert_eq!(queued, QUEUE_LIMIT);
        bob.leave().await;
        assert_eq!(
            s.rooms.open_rooms().await,
            1,
            "the others keep the room open"
        );

        // Nothing applied was lost: Bob's page reconnects and gets all of it.
        let bob = Page::open(&s.rooms, s.bob, s.doc).await;
        assert_eq!(bob.text(), text);
        alice.pump().await;
        assert_eq!(alice.presence, ["alice", "bob"]);
    }

    #[tokio::test]
    async fn a_second_tab_of_the_same_member_changes_nothing_for_others() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let mut bob = Page::open(&s.rooms, s.bob, s.doc).await;
        alice.pump().await;
        let seen = alice.presence_updates;

        // Bob opens a second tab: he gets the list, Alice gets nothing new.
        let bob_again = Page::open(&s.rooms, s.bob, s.doc).await;
        assert_eq!(bob_again.presence, ["alice", "bob"]);
        alice.pump().await;
        assert_eq!(alice.presence_updates, seen);

        // Closing one of his tabs keeps him listed; closing the last removes him.
        bob_again.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence_updates, seen);
        assert_eq!(alice.presence, ["alice", "bob"]);
        bob.pump().await;
        bob.conn.leave().await;
        alice.pump().await;
        assert_eq!(alice.presence, ["alice"]);
        assert_eq!(alice.presence_updates, seen + 1);
    }

    fn square(id: &str, x: f64) -> Shape {
        Shape {
            id: id.into(),
            kind: ShapeKind::Rectangle,
            x,
            y: 0.0,
            points: vec![0.0, 0.0, 10.0, 10.0],
            color: "#1e1e1e".into(),
            width: 2.0,
            z: 1.0,
            text: None,
        }
    }

    async fn drawing(s: &Setup) -> i64 {
        create_artifact(&s.pool, s.alice, s.task, ArtifactKind::Drawing, "Sketch")
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn shapes_added_and_moved_at_once_merge() {
        let s = setup().await;
        let id = drawing(&s).await;
        let mut alice = Page::open(&s.rooms, s.alice, id).await;
        let mut bob = Page::open(&s.rooms, s.bob, id).await;
        alice
            .draw(|m, t| insert_shape(m, t, &square("shared", 0.0)))
            .await;
        bob.pump().await;

        // Both add a shape and move the shared one before seeing each other's change.
        let from_alice = alice.draw_offline(|m, t| {
            insert_shape(m, t, &square("a", 100.0));
            move_shape(m, t, "shared", 5.0, 0.0);
        });
        let from_bob = bob.draw_offline(|m, t| {
            insert_shape(m, t, &square("b", 200.0));
            move_shape(m, t, "shared", 0.0, 9.0);
        });
        alice.send(from_alice).await;
        bob.send(from_bob).await;
        alice.pump().await;
        bob.pump().await;

        let (mine, theirs) = (alice.shapes(), bob.shapes());
        assert_eq!(mine, theirs);
        let ids: Vec<&str> = mine.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "shared"]);
        let shared = &mine[2];
        assert!(matches!((shared.x, shared.y), (5.0, 0.0) | (0.0, 9.0)));

        // A delete reaches everyone too, and is saved.
        bob.draw(|m, t| {
            remove_shape(m, t, "a");
        })
        .await;
        alice.pump().await;
        assert_eq!(alice.shapes().len(), 2);
        alice.conn.leave().await;
        bob.conn.leave().await;
        let stored = get_artifact(
            &s.pool,
            s.alice,
            s.task,
            id,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(
            stored.content,
            crate::shared::ArtifactContent::Drawing(
                theirs
                    .into_iter()
                    .filter(|s| s.id != "a")
                    .collect::<Vec<_>>()
            )
        );
    }

    /// A download saves the open room first, so it has changes made a moment ago.
    #[tokio::test]
    async fn saving_one_artifact_writes_its_unsaved_changes_now() {
        let s = setup().await; // Saves are an hour away on their own.
        let id = drawing(&s).await;
        let mut alice = Page::open(&s.rooms, s.alice, id).await;
        alice
            .draw(|m, t| insert_shape(m, t, &square("fresh", 0.0)))
            .await;
        let stored = || async {
            match get_artifact(
                &s.pool,
                s.alice,
                s.task,
                id,
                &crate::server::clock::tests::at_2030(),
            )
            .await
            .unwrap()
            .content
            {
                crate::shared::ArtifactContent::Drawing(shapes) => shapes.len(),
                other => panic!("not a Drawing: {other:?}"),
            }
        };
        assert_eq!(stored().await, 0, "not saved yet");
        s.rooms.save_artifact(id).await;
        assert_eq!(stored().await, 1);
        // An artifact nobody has open: nothing to do.
        s.rooms.save_artifact(id + 100).await;
        alice.conn.leave().await;
    }

    #[tokio::test]
    async fn a_shape_too_big_is_refused() {
        let s = setup().await;
        let id = drawing(&s).await;
        let mut alice = Page::open(&s.rooms, s.alice, id).await;
        let mut bob = Page::open(&s.rooms, s.bob, id).await;

        // Exactly at each limit is fine.
        let longest_stroke = Shape {
            kind: ShapeKind::Stroke,
            points: vec![1.5; POINTS_MAX],
            ..square("long", 0.0)
        };
        let longest_text = Shape {
            kind: ShapeKind::Text,
            text: Some("é".repeat(TEXT_MAX)),
            ..square("words", 0.0)
        };
        alice
            .draw(|m, t| {
                insert_shape(m, t, &longest_stroke);
                insert_shape(m, t, &longest_text);
                insert_shape(m, t, &square(&"i".repeat(SHAPE_ID_MAX), 0.0));
            })
            .await;
        assert!(alice.refusals.is_empty(), "{:?}", alice.refusals);

        let too_big = [
            // New ids: from a fresh copy, writing an existing id races the old value.
            Shape {
                id: "longer".into(),
                points: vec![1.5; POINTS_MAX + 2],
                ..longest_stroke.clone()
            },
            Shape {
                id: "more-words".into(),
                text: Some("é".repeat(TEXT_MAX + 1)),
                ..longest_text.clone()
            },
            square(&"i".repeat(SHAPE_ID_MAX + 1), 0.0),
        ];
        for (n, shape) in too_big.iter().enumerate() {
            alice.doc = Doc::new();
            alice.draw(|m, t| insert_shape(m, t, shape)).await;
            assert_eq!(alice.refusals.len(), n + 1, "{}", shape.id);
            assert!(alice.refusals[n].contains("too big"));
        }
        bob.pump().await;
        assert_eq!(bob.shapes().len(), 3, "nothing too big got through");
    }

    #[tokio::test]
    async fn a_drawing_holds_at_most_5000_shapes() {
        let s = setup().await;
        let id = drawing(&s).await;
        let mut alice = Page::open(&s.rooms, s.alice, id).await;
        let mut bob = Page::open(&s.rooms, s.bob, id).await;
        alice
            .draw(|m, t| {
                for i in 0..DRAWING_SHAPES_MAX {
                    insert_shape(m, t, &square(&format!("s{i}"), i as f64));
                }
            })
            .await;
        assert!(alice.refusals.is_empty(), "exactly at the limit is fine");

        alice
            .draw(|m, t| insert_shape(m, t, &square("one-more", 0.0)))
            .await;
        assert_eq!(alice.refusals.len(), 1);
        assert!(alice.refusals[0].contains("5,000 shapes"));
        bob.pump().await;
        assert_eq!(bob.shapes().len(), DRAWING_SHAPES_MAX);

        // Moving or removing is still fine at the limit.
        bob.draw(|m, t| {
            move_shape(m, t, "s0", 1.0, 1.0);
        })
        .await;
        assert!(bob.refusals.is_empty());
    }

    #[tokio::test]
    async fn non_assignees_cannot_draw() {
        let s = setup().await;
        let id = drawing(&s).await;
        let mut alice = Page::open(&s.rooms, s.alice, id).await;
        let mut carol = Page::open(&s.rooms, s.carol, id).await;
        assert!(!carol.can_edit);
        carol
            .draw(|m, t| insert_shape(m, t, &square("c", 0.0)))
            .await;
        assert_eq!(carol.refusals.len(), 1);
        alice
            .draw(|m, t| insert_shape(m, t, &square("a", 0.0)))
            .await;
        carol.pump().await;
        alice.pump().await;
        assert_eq!(alice.shapes().len(), 1);
        assert!(carol.shapes().iter().any(|s| s.id == "a"), "watches live");
    }

    #[tokio::test]
    async fn garbage_is_refused() {
        let s = setup().await;
        let mut alice = Page::open(&s.rooms, s.alice, s.doc).await;
        let _ = alice.conn.receive(&[0xff, 0xff, 0xff]).await;
        alice.send(vec![0xff, 0x01]).await;
        alice.pump().await;
        assert_eq!(alice.refusals.len(), 2);
        assert_eq!(
            s.rooms.join(s.alice, 9999).await.err(),
            Some(AppError::NotFound)
        );
    }
}
