use crate::shared::ArtifactContent;
use leptos::html::Textarea;
use leptos::prelude::*;

use crate::shared::drawing::Shape;
use crate::shared::live::ClosedReason;
use crate::shared::{ArtifactKind, Member};

/// Which live room a page watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomRef {
    Artifact { task_id: i64, artifact_id: i64 },
    Share { token: String },
}

/// The state of the live connection, as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    Connecting,
    Live,
    Reconnecting,
    /// Stopped for good: the room closed or the member was signed out. No more retries.
    Stopped,
}

impl LinkStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting…",
            Self::Live => "Live",
            Self::Reconnecting => "Reconnecting…",
            Self::Stopped => "Disconnected",
        }
    }
}

/// Why the live connection stopped for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The server closed the room (task or artifact deleted, share link turned off).
    Closed(ClosedReason),
    /// The member's session ended, so the room can't be joined again.
    SignedOut,
}

impl Ended {
    pub fn message(self) -> &'static str {
        match self {
            Self::Closed(reason) => reason.message(),
            Self::SignedOut => "You were signed out. Reload the page to sign in again.",
        }
    }
}

/// What the page renders from the live room.
#[derive(Clone, Copy)]
pub struct LiveSignals {
    /// The Document's markdown, as this page has it.
    pub text: RwSignal<String>,
    /// The Drawing's shapes, bottom first, as this page has them.
    pub shapes: RwSignal<Vec<Shape>>,
    /// The server says this member may edit.
    pub can_edit: RwSignal<bool>,
    /// The first sync finished, so the local copy matches the server's and typing is safe.
    pub synced: RwSignal<bool>,
    pub status: RwSignal<LinkStatus>,
    pub presence: RwSignal<Vec<Member>>,
    /// The connection stopped for good, and why.
    pub ended: RwSignal<Option<Ended>>,
    /// The last refusal or problem, shown above the editor.
    pub notice: RwSignal<Option<String>>,
    /// This member has a change of their own to undo, or an undone one to redo.
    pub can_undo: RwSignal<bool>,
    pub can_redo: RwSignal<bool>,
}

impl LiveSignals {
    pub fn new(content: ArtifactContent, can_edit: bool) -> Self {
        let (text, shapes) = match content {
            ArtifactContent::Document(text) => (text, Vec::new()),
            ArtifactContent::Drawing(shapes) => (String::new(), shapes),
        };
        Self {
            text: RwSignal::new(text),
            shapes: RwSignal::new(shapes),
            can_edit: RwSignal::new(can_edit),
            synced: RwSignal::new(false),
            status: RwSignal::new(LinkStatus::Connecting),
            presence: RwSignal::new(Vec::new()),
            ended: RwSignal::new(None),
            notice: RwSignal::new(None),
            can_undo: RwSignal::new(false),
            can_redo: RwSignal::new(false),
        }
    }

    /// The member may type right now.
    pub fn editable(&self) -> bool {
        self.can_edit.get_untracked()
            && self.synced.get_untracked()
            && self.ended.get_untracked().is_none()
    }
}

mod backoff;
#[cfg(feature = "hydrate")]
mod editor;
#[cfg(feature = "hydrate")]
mod model;
#[cfg(feature = "hydrate")]
mod session;
#[cfg(feature = "hydrate")]
mod transport;

#[cfg(feature = "hydrate")]
pub use session::Live;
#[cfg(not(feature = "hydrate"))]
pub use stub::Live;

/// A page's live connection: started in the browser once the page is interactive,
/// stopped when the page goes away. The server never starts one. `editor` is the
/// Document's textarea, if the page has one to type in.
pub fn use_live(
    room: RoomRef,
    kind: ArtifactKind,
    signals: LiveSignals,
    editor: Option<NodeRef<Textarea>>,
) -> StoredValue<Option<Live>, LocalStorage> {
    let live = StoredValue::new_local(None::<Live>);
    Effect::new(move |_| {
        if live.with_value(Option::is_none) {
            live.set_value(Some(Live::start(room.clone(), kind, signals, editor)));
        }
    });
    on_cleanup(move || live.with_value(|live| live.as_ref().map(Live::stop).unwrap_or(())));
    live
}

#[cfg(not(feature = "hydrate"))]
mod stub {
    use super::*;

    /// Server-side stand-in: the live connection only exists in the browser.
    pub struct Live;

    // Pages keep it in `StoredValue::new_local`, a `SendWrapper`. A server render can
    // be cleaned up on another worker thread, and dropping a `SendWrapper` there panics
    // (and hangs the page) unless its value has nothing to drop. Keep it that way.
    const _: () = assert!(
        !std::mem::needs_drop::<Option<Live>>(),
        "the server's Live must have a trivial drop: see the comment above"
    );

    impl Live {
        pub fn start(
            _: RoomRef,
            _: ArtifactKind,
            _: LiveSignals,
            _: Option<NodeRef<Textarea>>,
        ) -> Self {
            Live
        }
        pub fn input(&self, _: String) {}
        pub fn composition_start(&self) {}
        pub fn composition_end(&self, _: String) {}
        pub fn add_shape(&self, _: Shape) {}
        pub fn move_shape(&self, _: &str, _: f64, _: f64) {}
        pub fn remove_shapes(&self, _: &[String]) {}
        pub fn restyle_shape(&self, _: &str, _: Option<&str>, _: Option<f64>) {}
        pub fn set_text(&self, _: &str, _: &str) {}
        pub fn history(&self, _: bool) {}
        pub fn stop(&self) {}
    }
}
