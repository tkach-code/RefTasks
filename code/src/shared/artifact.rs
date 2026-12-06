//! Artifacts attached to tasks, and the CRDT content behind a Document.

use serde::{Deserialize, Serialize};
use yrs::updates::decoder::Decode;
use yrs::{
    Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update,
};

use super::Member;
use super::drawing::{Shape, read_shapes, shapes_ref};

keyed_enum! {
    /// What an artifact is made of.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum ArtifactKind {
        /// Markdown text.
        Document = "document",
        /// A whiteboard of shapes.
        Drawing = "drawing",
    }
}

impl ArtifactKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Document => "Document",
            Self::Drawing => "Drawing",
        }
    }

    /// What a download of this kind is, for button hints.
    pub fn file_kind(self) -> &'static str {
        match self {
            Self::Document => "a Markdown file (.md)",
            Self::Drawing => "an image (.png)",
        }
    }
}

/// An artifact as listed on its task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSummary {
    pub id: i64,
    pub task_id: i64,
    pub kind: ArtifactKind,
    pub name: String,
    pub changed_at: String,
    pub changed_ago: String,
    pub changed_by: Member,
    pub shared: bool,
}

/// A task's artifacts as one member sees them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactList {
    /// The member is one of the task's assignees.
    pub can_edit: bool,
    /// Oldest first.
    pub artifacts: Vec<ArtifactSummary>,
}

/// Everything an artifact's own page shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactDetail {
    pub artifact: ArtifactSummary,
    pub task_name: String,
    /// The signed-in member is one of the task's assignees.
    pub can_edit: bool,
    pub content: ArtifactContent,
    /// The share link's token, for assignees only (they manage it); `None` for everyone
    /// else, and when it isn't shared.
    pub share_token: Option<String>,
}

/// What a share link shows to anyone: the artifact and its task's name, nothing else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedArtifact {
    pub task_name: String,
    pub name: String,
    pub content: ArtifactContent,
}

/// What an artifact holds, as last saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArtifactContent {
    /// A Document's markdown.
    Document(String),
    /// A Drawing's shapes, bottom first.
    Drawing(Vec<Shape>),
}

impl ArtifactContent {
    /// Read stored yrs state as `kind`.
    pub fn read(kind: ArtifactKind, state: &[u8]) -> Result<Self, ContentError> {
        Ok(match kind {
            ArtifactKind::Document => Self::Document(document_text(state)?),
            ArtifactKind::Drawing => Self::Drawing(drawing_shapes(state)?),
        })
    }

    pub fn kind(&self) -> ArtifactKind {
        match self {
            Self::Document(_) => ArtifactKind::Document,
            Self::Drawing(_) => ArtifactKind::Drawing,
        }
    }
}

/// The name of the root text in a Document's yrs document.
const DOCUMENT_TEXT: &str = "markdown";

/// A yrs document indexed in UTF-16 code units, as browser text fields are.
pub fn new_doc() -> Doc {
    Doc::with_options(Options {
        offset_kind: OffsetKind::Utf16,
        ..Default::default()
    })
}

/// Content could not be decoded or applied: the stored state is damaged.
#[derive(Debug, thiserror::Error)]
#[error("invalid artifact content: {0}")]
pub struct ContentError(String);

/// A Document's markdown text inside its yrs document.
pub fn document_text_ref(doc: &Doc) -> TextRef {
    doc.get_or_insert_text(DOCUMENT_TEXT)
}

/// A yrs document holding the stored `state`.
pub fn load(state: &[u8]) -> Result<Doc, ContentError> {
    let doc = new_doc();
    if !state.is_empty() {
        let update = Update::decode_v1(state).map_err(|e| ContentError(e.to_string()))?;
        doc.transact_mut()
            .apply_update(update)
            .map_err(|e| ContentError(e.to_string()))?;
    }
    Ok(doc)
}

/// A yrs document's whole state, as stored.
pub fn encode(doc: &Doc) -> Vec<u8> {
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// The stored state of a new, empty Document.
pub fn empty_document() -> Vec<u8> {
    let doc = new_doc();
    doc.get_or_insert_text(DOCUMENT_TEXT);
    encode(&doc)
}

/// The stored state of a new Drawing with no shapes.
pub fn empty_drawing() -> Vec<u8> {
    let doc = new_doc();
    shapes_ref(&doc);
    encode(&doc)
}

/// The shapes held in a Drawing's stored state, bottom first.
pub fn drawing_shapes(state: &[u8]) -> Result<Vec<Shape>, ContentError> {
    let doc = load(state)?;
    let shapes = shapes_ref(&doc);
    Ok(read_shapes(&shapes, &doc.transact()))
}

/// The markdown held in a Document's stored state.
pub fn document_text(state: &[u8]) -> Result<String, ContentError> {
    let doc = load(state)?;
    let text = doc.get_or_insert_text(DOCUMENT_TEXT);
    Ok(text.get_string(&doc.transact()))
}

/// Change a Document's text to `new`, editing only the part that differs (so the
/// change merges with others' edits), and return the new stored state.
pub fn set_document_text(state: &[u8], new: &str) -> Result<Vec<u8>, ContentError> {
    let doc = load(state)?;
    let text = doc.get_or_insert_text(DOCUMENT_TEXT);
    {
        let mut txn = doc.transact_mut();
        let old = text.get_string(&txn);
        let (start, removed, inserted) = utf16_diff(&old, new);
        if removed > 0 {
            text.remove_range(&mut txn, start, removed);
        }
        if !inserted.is_empty() {
            text.insert(&mut txn, start, inserted);
        }
    }
    Ok(encode(&doc))
}

/// The one changed span between `old` and `new`: where it starts (in UTF-16 units),
/// how many units of `old` it removes, and what it inserts.
pub fn utf16_diff<'a>(old: &str, new: &'a str) -> (u32, u32, &'a str) {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
    let suffix: usize = old_rest
        .chars()
        .rev()
        .zip(new_rest.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let removed = &old_rest[..old_rest.len() - suffix];
    let inserted = &new_rest[..new_rest.len() - suffix];
    let units = |s: &str| s.encode_utf16().count() as u32;
    (units(&old[..prefix]), units(removed), inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip() {
        for k in ArtifactKind::ALL {
            assert_eq!(ArtifactKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ArtifactKind::parse("image"), None);
    }

    #[test]
    fn a_new_document_is_empty() {
        assert_eq!(document_text(&empty_document()).unwrap(), "");
        assert!(drawing_shapes(&empty_drawing()).unwrap().is_empty());
        assert_eq!(document_text(&[]).unwrap(), "");
    }

    #[test]
    fn document_text_round_trips_through_edits() {
        let mut state = empty_document();
        for text in [
            "# Plan\n\nStep one",
            "# Plan\n\nStep one 🎉 and two",
            "# Plän\n\nStep 🎉 and two",
            "Ünïcode only — 日本語",
            "",
            "again",
        ] {
            state = set_document_text(&state, text).unwrap();
            assert_eq!(document_text(&state).unwrap(), text);
        }
    }

    #[test]
    fn saving_only_changes_the_differing_span() {
        assert_eq!(utf16_diff("abcdef", "abXYef"), (2, 2, "XY"));
        assert_eq!(utf16_diff("a🎉b", "a🎉cb"), (3, 0, "c"));
        assert_eq!(utf16_diff("aaa", "aa"), (2, 1, ""));
        assert_eq!(utf16_diff("same", "same"), (4, 0, ""));
    }

    #[test]
    fn edits_from_two_copies_both_survive_a_merge() {
        let base = set_document_text(&empty_document(), "middle").unwrap();
        let alice = set_document_text(&base, "start middle").unwrap();
        let bob = set_document_text(&base, "middle end").unwrap();
        // Apply Bob's state on top of Alice's.
        let doc = load(&alice).unwrap();
        doc.transact_mut()
            .apply_update(Update::decode_v1(&bob).unwrap())
            .unwrap();
        assert_eq!(document_text(&encode(&doc)).unwrap(), "start middle end");
    }

    #[test]
    fn damaged_content_is_an_error() {
        assert!(document_text(&[0xff, 0xff, 0xff]).is_err());
    }
}
