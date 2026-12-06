//! `Live`: one open page's session in a live room. It ties the transport, the model and
//! the editor to the page's signals, and speaks the yrs sync protocol.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use leptos::html::Textarea;
use leptos::prelude::*;
use yrs::sync::{Message, SyncMessage};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{MapRef, StateVector, TransactionMut};

use super::backoff::check_now;
use super::editor::Editor;
use super::model::{DrawingModel, Model};
use super::transport::{Events, Incoming, Transport};
use super::{Ended, LinkStatus, LiveSignals, RoomRef};
use crate::app::artifacts::{get_artifact, get_shared_artifact};
use crate::shared::artifact::utf16_diff;
use crate::shared::drawing::{self, Shape};
use crate::shared::live::{ClosedReason, RoomEvent};
use crate::shared::{AppError, ArtifactKind, validation};

struct Session {
    room: RoomRef,
    kind: ArtifactKind,
    signals: LiveSignals,
    editor: Option<NodeRef<Textarea>>,
    model: Model,
    transport: Transport,
    stopped: bool,
    /// The member is composing with an input method (IME). Setting the textarea now
    /// would cancel or garble the word, so remote updates wait in `held`.
    composing: bool,
    held: Vec<Vec<u8>>,
}

/// The live connection of one open artifact page.
pub struct Live {
    session: Rc<RefCell<Session>>,
}

impl Live {
    /// Join `room` and keep `signals` up to date. `editor` is the Document's textarea,
    /// if the page has one; a share page has none.
    pub fn start(
        room: RoomRef,
        kind: ArtifactKind,
        signals: LiveSignals,
        editor: Option<NodeRef<Textarea>>,
    ) -> Self {
        let session = Rc::new_cyclic(|weak: &Weak<RefCell<Session>>| {
            let events = Events {
                opened: Box::new({
                    let weak = weak.clone();
                    move || with(&weak, opened)
                }),
                received: Box::new({
                    let weak = weak.clone();
                    move |incoming| received(&weak, incoming)
                }),
                lost: Box::new({
                    let weak = weak.clone();
                    move |failures| lost(&weak, failures)
                }),
            };
            RefCell::new(Session {
                transport: Transport::new(&room, events),
                room,
                kind,
                signals,
                editor,
                model: Model::new(kind),
                stopped: false,
                composing: false,
                held: Vec::new(),
            })
        });
        // Not borrowed: a socket that can't even open reports at once.
        let transport = session.borrow().transport.clone();
        transport.connect();
        Live { session }
    }

    /// The textarea now holds `value`: turn the difference into a yrs change and send it.
    pub fn input(&self, value: String) {
        let mut session = self.session.borrow_mut();
        // The half-composed word goes out once, when composition ends.
        if session.composing {
            return;
        }
        let signals = session.signals;
        let Model::Document(model) = &session.model else {
            return;
        };
        let old = signals.text.get_untracked();
        let too_long = validation::document_text(&value).err();
        if !signals.editable() || too_long.is_some() {
            // Put the textarea back as it was.
            if let Some(editor) = &session.editor {
                let caret = editor
                    .selection()
                    .map_or(0, |(start, _)| start)
                    .min(old.encode_utf16().count() as u32);
                editor.show(&old, Some((caret, caret)));
            }
            if let (true, Some(err)) = (signals.editable(), too_long) {
                signals.notice.set(Some(err.to_string()));
            }
            return;
        }
        model.edit(&old, &value);
        note_history(&session);
        flush(&mut session);
        drop(session);
        signals.notice.set(None);
        signals.text.set(value);
    }

    /// Change the Drawing's shapes locally and send the change.
    fn draw(&self, change: impl FnOnce(&MapRef, &mut TransactionMut)) {
        let mut session = self.session.borrow_mut();
        let signals = session.signals;
        if !signals.editable() {
            return;
        }
        let Model::Drawing(model) = &session.model else {
            return;
        };
        model.change(change);
        let shapes = model.shapes();
        // Each drawing action is one undo step, however quickly the next one follows.
        session.model.replica_mut().end_step();
        note_history(&session);
        flush(&mut session);
        drop(session);
        signals.shapes.set(shapes);
    }

    pub fn add_shape(&self, shape: Shape) {
        self.draw(|map, txn| drawing::insert_shape(map, txn, &shape));
    }

    pub fn move_shape(&self, id: &str, dx: f64, dy: f64) {
        self.draw(|map, txn| {
            drawing::move_shape(map, txn, id, dx, dy);
        });
    }

    /// Remove several shapes as one change (one undo step), as the eraser does.
    pub fn remove_shapes(&self, ids: &[String]) {
        self.draw(|map, txn| {
            for id in ids {
                drawing::remove_shape(map, txn, id);
            }
        });
    }

    pub fn restyle_shape(&self, id: &str, color: Option<&str>, width: Option<f64>) {
        self.draw(|map, txn| {
            drawing::restyle_shape(map, txn, id, color, width);
        });
    }

    pub fn set_text(&self, id: &str, text: &str) {
        self.draw(|map, txn| {
            drawing::set_text(map, txn, id, text);
        });
    }

    /// Undo (or redo) this member's own last change.
    pub fn history(&self, redo: bool) {
        let mut session = self.session.borrow_mut();
        let signals = session.signals;
        if !signals.editable() || !session.model.replica_mut().step(redo) {
            return;
        }
        match &session.model {
            Model::Drawing(model) => {
                let shapes = model.shapes();
                session.model.replica_mut().end_step();
                note_history(&session);
                flush(&mut session);
                drop(session);
                signals.shapes.set(shapes);
            }
            Model::Document(model) => {
                let new = model.text();
                note_history(&session);
                // Put the caret at the end of what changed.
                let old = signals.text.get_untracked();
                let (start, _, inserted) = utf16_diff(&old, &new);
                let caret = start + inserted.encode_utf16().count() as u32;
                if let Some(editor) = &session.editor {
                    editor.show(&new, Some((caret, caret)));
                }
                flush(&mut session);
                drop(session);
                signals.text.set(new);
            }
        }
    }

    /// The member started composing a word with an input method.
    pub fn composition_start(&self) {
        self.session.borrow_mut().composing = true;
    }

    /// Composition ended with the textarea holding `value`: send the word as one
    /// change, then apply what arrived meanwhile (yrs merges the two).
    pub fn composition_end(&self, value: String) {
        let held = {
            let mut session = self.session.borrow_mut();
            session.composing = false;
            std::mem::take(&mut session.held)
        };
        self.input(value);
        let session = self.session.borrow();
        for update in held {
            apply_remote(&session, &update);
        }
    }

    /// Leave the room for good: the page is going away.
    pub fn stop(&self) {
        stop(&mut self.session.borrow_mut());
    }
}

fn with(weak: &Weak<RefCell<Session>>, f: impl FnOnce(&mut Session)) {
    if let Some(rc) = weak.upgrade() {
        f(&mut rc.borrow_mut());
    }
}

/// Tell the page whether undo and redo have anything to do.
fn note_history(session: &Session) {
    let replica = session.model.replica();
    let signals = session.signals;
    if signals.can_undo.get_untracked() != replica.can_undo() {
        signals.can_undo.set(replica.can_undo());
    }
    if signals.can_redo.get_untracked() != replica.can_redo() {
        signals.can_redo.set(replica.can_redo());
    }
}

fn stop(session: &mut Session) {
    session.stopped = true;
    session.transport.stop();
}

/// Stop for good and tell the page why.
fn end(session: &mut Session, ended: Ended) {
    stop(session);
    let signals = session.signals;
    signals.status.set(LinkStatus::Stopped);
    signals.presence.set(Vec::new());
    signals.ended.set(Some(ended));
}

fn send(session: &Session, message: Message) {
    session.transport.send(&message.encode_v1());
}

/// Send the local changes made since the last flush. While disconnected they stay in
/// the document and go out with the next handshake instead.
fn flush(session: &mut Session) {
    for update in session.model.replica().take_outbox() {
        send(session, Message::Sync(SyncMessage::Update(update)));
    }
}

fn opened(session: &mut Session) {
    session.signals.status.set(LinkStatus::Live);
    // What was waiting goes with the handshake: the server asks for what it lacks.
    let replica = session.model.replica();
    replica.clear_outbox();
    let sv = replica.state_vector();
    send(session, Message::Sync(SyncMessage::SyncStep1(sv)));
}

fn lost(weak: &Weak<RefCell<Session>>, failures: u32) {
    let Some(rc) = weak.upgrade() else { return };
    let room = {
        let session = rc.borrow();
        if session.stopped {
            return;
        }
        session.signals.status.set(LinkStatus::Reconnecting);
        session.room.clone()
    };
    if check_now(failures) {
        check_still_there(weak.clone(), room);
    }
}

/// The socket keeps failing: find out whether the artifact (or share link) is gone or
/// the member was signed out, and stop trying if so.
fn check_still_there(weak: Weak<RefCell<Session>>, room: RoomRef) {
    leptos::task::spawn_local(async move {
        let (result, gone) = match room {
            RoomRef::Artifact {
                task_id,
                artifact_id,
            } => (
                get_artifact(task_id, artifact_id).await.map(|_| ()),
                ClosedReason::ArtifactDeleted,
            ),
            RoomRef::Share { token } => (
                get_shared_artifact(token).await.map(|_| ()),
                ClosedReason::ShareRevoked,
            ),
        };
        with(&weak, |session| {
            if session.stopped {
                return;
            }
            match result {
                Err(AppError::NotFound) => end(session, Ended::Closed(gone)),
                Err(AppError::Unauthorized) => end(session, Ended::SignedOut),
                _ => {}
            }
        });
    });
}

fn received(weak: &Weak<RefCell<Session>>, incoming: Incoming) {
    with(weak, |session| match incoming {
        Incoming::Text(json) => {
            if let Ok(event) = serde_json::from_str::<RoomEvent>(&json) {
                room_event(session, event);
            }
        }
        Incoming::Binary(bytes) => {
            if let Ok(Message::Sync(message)) = Message::decode_v1(&bytes) {
                sync(session, message);
            }
        }
    });
}

fn sync(session: &mut Session, message: SyncMessage) {
    match message {
        // A share link's page has nothing of its own to offer, and the server drops
        // whatever it sends but its state vector.
        SyncMessage::SyncStep1(_) if matches!(session.room, RoomRef::Share { .. }) => {}
        SyncMessage::SyncStep1(sv) => {
            let update = session.model.replica().diff(&sv);
            send(session, Message::Sync(SyncMessage::SyncStep2(update)));
        }
        SyncMessage::SyncStep2(update) => {
            apply_or_hold(session, update);
            session.signals.synced.set(true);
        }
        SyncMessage::Update(update) => apply_or_hold(session, update),
    }
}

fn room_event(session: &mut Session, event: RoomEvent) {
    let signals = session.signals;
    match event {
        RoomEvent::Permission { can_edit } => signals.can_edit.set(can_edit),
        RoomEvent::Presence { members } => signals.presence.set(members),
        RoomEvent::Refused { message } => {
            // Our copy has a change the server doesn't: start over from the server's.
            signals.notice.set(Some(message));
            signals.synced.set(false);
            // Held updates belong to the copy being thrown away; the resync below
            // brings everything, and is applied even mid-word.
            session.composing = false;
            session.held.clear();
            session.model = Model::new(session.kind);
            note_history(session);
            let empty = StateVector::default();
            send(session, Message::Sync(SyncMessage::SyncStep1(empty)));
        }
        RoomEvent::Closed { reason } => end(session, Ended::Closed(reason)),
    }
}

/// Apply an update from the server now, or hold it while the member is composing.
fn apply_or_hold(session: &mut Session, update: Vec<u8>) {
    if session.composing {
        session.held.push(update);
    } else {
        apply_remote(session, &update);
    }
}

/// Apply an update from the server, keeping the member's caret and selection where
/// they were in the text.
fn apply_remote(session: &Session, update: &[u8]) {
    let signals = session.signals;
    match &session.model {
        Model::Drawing(model) => apply_drawing(model, signals, update),
        Model::Document(model) => {
            let selection = session.editor.as_ref().and_then(Editor::selection);
            let Some((new, selection)) = model.apply_remote(update, selection) else {
                return;
            };
            if signals.text.with_untracked(|t| *t == new) {
                return;
            }
            if let Some(editor) = &session.editor {
                editor.show(&new, selection);
            }
            signals.text.set(new);
        }
    }
}

fn apply_drawing(model: &DrawingModel, signals: LiveSignals, update: &[u8]) {
    if model.apply_remote(update) {
        signals.shapes.set(model.shapes());
    }
}
