//! What a Document's model needs from the editor on the page.

use leptos::html::Textarea;
use leptos::prelude::*;

/// A text editor showing the Document: its selection (UTF-16 offsets) and a way to show
/// new text with a selection.
pub trait Editor {
    fn selection(&self) -> Option<(u32, u32)>;
    fn show(&self, text: &str, selection: Option<(u32, u32)>);
}

impl Editor for NodeRef<Textarea> {
    fn selection(&self) -> Option<(u32, u32)> {
        let textarea = self.get_untracked()?;
        Some((
            textarea.selection_start().ok().flatten()?,
            textarea.selection_end().ok().flatten()?,
        ))
    }

    fn show(&self, text: &str, selection: Option<(u32, u32)>) {
        if let Some(textarea) = self.get_untracked() {
            textarea.set_value(text);
            if let Some((start, end)) = selection {
                let _ = textarea.set_selection_range(start, end);
            }
        }
    }
}
