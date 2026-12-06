//! The page's local copy of an artifact: a yrs document, the undo manager for this
//! member's own changes, and the updates waiting to be sent. One model per Artifact kind
//! knows how to edit it and how to read it back.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use yrs::undo::{Options as UndoOptions, UndoManager};
use yrs::updates::decoder::Decode;
use yrs::{
    Assoc, Doc, GetString, IndexedSequence, MapRef, Origin, ReadTxn, StateVector, Text, TextRef,
    Transact, TransactionMut, Update,
};

use crate::shared::ArtifactKind;
use crate::shared::artifact::{document_text_ref, new_doc, utf16_diff};
use crate::shared::drawing::{Shape, read_shapes, shapes_ref};
use crate::shared::live::{LOCAL_ORIGIN, REMOTE_ORIGIN};

/// What every kind shares: the document, undo, and the outbox.
pub struct Replica {
    doc: Doc,
    undo: UndoManager<()>,
    outbox: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl Replica {
    fn new() -> Self {
        let doc = new_doc();
        let outbox = Rc::new(RefCell::new(Vec::new()));
        // Everything not from the server goes out: typing, undo and redo.
        let queue = outbox.clone();
        let remote = Origin::from(REMOTE_ORIGIN);
        let _ = doc.observe_update_v1("outbox", move |txn, event| {
            if txn.origin() != Some(&remote) {
                queue.borrow_mut().push(event.update.clone());
            }
        });
        let undo = UndoManager::with_options(UndoOptions {
            capture_timeout_millis: 500,
            tracked_origins: HashSet::from([Origin::from(LOCAL_ORIGIN)]),
            capture_transaction: None,
            timestamp: Arc::new(|| js_sys::Date::now() as u64),
            init_undo_stack: Vec::new(),
            init_redo_stack: Vec::new(),
        });
        Self { doc, undo, outbox }
    }

    pub fn state_vector(&self) -> StateVector {
        self.doc.transact().state_vector()
    }

    /// What `sv` lacks, as one update.
    pub fn diff(&self, sv: &StateVector) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(sv)
    }

    /// The local updates since the last call.
    pub fn take_outbox(&self) -> Vec<Vec<u8>> {
        self.outbox.borrow_mut().drain(..).collect()
    }

    /// Forget waiting updates: the handshake sends everything the server lacks.
    pub fn clear_outbox(&self) {
        self.outbox.borrow_mut().clear();
    }

    /// Undo (or redo) this member's own last change. False if there was none.
    pub fn step(&mut self, redo: bool) -> bool {
        if redo {
            self.undo.redo_blocking()
        } else {
            self.undo.undo_blocking()
        }
    }

    /// End the current undo step, so the next change is a step of its own.
    pub fn end_step(&mut self) {
        self.undo.reset();
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }
}

/// A Document: markdown text.
pub struct DocumentModel {
    replica: Replica,
    text: TextRef,
}

impl DocumentModel {
    pub fn text(&self) -> String {
        self.text.get_string(&self.replica.doc.transact())
    }

    /// The member's edit took the text from `old` to `new`.
    pub fn edit(&self, old: &str, new: &str) {
        let (start, removed, inserted) = utf16_diff(old, new);
        let mut txn = self.replica.doc.transact_mut_with(LOCAL_ORIGIN);
        if removed > 0 {
            self.text.remove_range(&mut txn, start, removed);
        }
        if !inserted.is_empty() {
            self.text.insert(&mut txn, start, inserted);
        }
    }

    /// Apply an update from the server. Returns the new text and `selection` (UTF-16
    /// offsets) moved along with the text around it; `None` if the update is unreadable.
    pub fn apply_remote(
        &self,
        update: &[u8],
        selection: Option<(u32, u32)>,
    ) -> Option<(String, Option<(u32, u32)>)> {
        let update = Update::decode_v1(update).ok()?;
        let mut txn = self.replica.doc.transact_mut_with(REMOTE_ORIGIN);
        let marks = selection.map(|(start, end)| {
            (
                self.text.sticky_index(&txn, start, Assoc::After),
                self.text.sticky_index(&txn, end, Assoc::After),
            )
        });
        txn.apply_update(update).ok()?;
        let new = self.text.get_string(&txn);
        let units = new.encode_utf16().count() as u32;
        let place = |mark: Option<yrs::StickyIndex>, old: u32| {
            mark.and_then(|m| m.get_offset(&txn))
                .map(|o| o.index)
                .unwrap_or(old)
                .min(units)
        };
        let selection = marks
            .zip(selection)
            .map(|((a, b), (start, end))| (place(a, start), place(b, end)));
        Some((new, selection))
    }
}

/// A Drawing: a map of shapes.
pub struct DrawingModel {
    replica: Replica,
    shapes: MapRef,
}

impl DrawingModel {
    pub fn shapes(&self) -> Vec<Shape> {
        read_shapes(&self.shapes, &self.replica.doc.transact())
    }

    /// Make a change of the member's own.
    pub fn change(&self, change: impl FnOnce(&MapRef, &mut TransactionMut)) {
        let mut txn = self.replica.doc.transact_mut_with(LOCAL_ORIGIN);
        change(&self.shapes, &mut txn);
    }

    /// Apply an update from the server. False if it is unreadable.
    pub fn apply_remote(&self, update: &[u8]) -> bool {
        let Ok(update) = Update::decode_v1(update) else {
            return false;
        };
        self.replica
            .doc
            .transact_mut_with(REMOTE_ORIGIN)
            .apply_update(update)
            .is_ok()
    }
}

/// The local copy, by kind.
pub enum Model {
    Document(DocumentModel),
    Drawing(DrawingModel),
}

impl Model {
    /// An empty copy; the first sync fills it.
    pub fn new(kind: ArtifactKind) -> Self {
        let mut replica = Replica::new();
        match kind {
            ArtifactKind::Document => {
                let text = document_text_ref(&replica.doc);
                replica.undo.expand_scope(&replica.doc, &text);
                Model::Document(DocumentModel { replica, text })
            }
            ArtifactKind::Drawing => {
                let shapes = shapes_ref(&replica.doc);
                replica.undo.expand_scope(&replica.doc, &shapes);
                Model::Drawing(DrawingModel { replica, shapes })
            }
        }
    }

    pub fn replica(&self) -> &Replica {
        match self {
            Model::Document(m) => &m.replica,
            Model::Drawing(m) => &m.replica,
        }
    }

    pub fn replica_mut(&mut self) -> &mut Replica {
        match self {
            Model::Document(m) => &mut m.replica,
            Model::Drawing(m) => &mut m.replica,
        }
    }
}
