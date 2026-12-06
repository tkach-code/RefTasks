use leptos::prelude::*;

use crate::shared::{Priority, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconName {
    Select,
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Text,
    Eraser,
    Undo,
    Redo,
    EditText,
    Delete,
    ZoomIn,
    ZoomOut,
    Fit,
    Download,
    Share,
    Refresh,
    Home,
    NewTask,
    Filter,
    FilterOff,
    Plus,
    Check,
    Close,
    Back,
    Send,
    Copy,
    ExternalLink,
    Link,
    LinkOff,
    User,
    Export,
    SignOut,
    Preview,
    Info,
    GitHub,
    StatusNew,
    StatusPending,
    StatusInProgress,
    StatusComplete,
    PriorityLow,
    PriorityMedium,
    PriorityHigh,
}

impl From<Priority> for IconName {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Low => Self::PriorityLow,
            Priority::Medium => Self::PriorityMedium,
            Priority::High => Self::PriorityHigh,
        }
    }
}

impl From<Status> for IconName {
    fn from(status: Status) -> Self {
        match status {
            Status::New => Self::StatusNew,
            Status::Pending => Self::StatusPending,
            Status::InProgress => Self::StatusInProgress,
            Status::Complete => Self::StatusComplete,
        }
    }
}

impl IconName {
    /// SVG markup inside a 24 by 24 box.
    fn markup(self) -> &'static str {
        match self {
            Self::Select => {
                r#"<path d="M6 3l12 9-5.5 1L10 19z" fill="currentColor" stroke-linejoin="round"/>"#
            }
            Self::Pen => r#"<path d="M4 20l1-5L16 4l4 4L9 19z"/><path d="M14 6l4 4"/>"#,
            Self::Line => r#"<path d="M5 19L19 5"/>"#,
            Self::Arrow => r#"<path d="M5 19L19 5"/><path d="M10 5h9v9"/>"#,
            Self::Rectangle => r#"<rect x="4" y="6" width="16" height="12" rx="1"/>"#,
            Self::Ellipse => r#"<ellipse cx="12" cy="12" rx="9" ry="6.5"/>"#,
            Self::Text => r#"<path d="M5 7V4h14v3"/><path d="M12 4v16"/><path d="M9 20h6"/>"#,
            Self::Eraser => {
                r#"<path d="M4 15l9-9 7 7-7 7H9z"/><path d="M9 10l7 7"/><path d="M13 20h8"/>"#
            }
            Self::Undo => r#"<path d="M9 14L4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>"#,
            Self::Redo => r#"<path d="M15 14l5-5-5-5"/><path d="M20 9H10a6 6 0 0 0 0 12h3"/>"#,
            Self::EditText => r#"<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13 7l4 4"/>"#,
            Self::Delete => {
                r#"<path d="M4 7h16"/><path d="M9 7V4h6v3"/><path d="M6 7l1 13h10l1-13"/><path d="M10 11v6"/><path d="M14 11v6"/>"#
            }
            Self::ZoomIn => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
            Self::ZoomOut => r#"<path d="M5 12h14"/>"#,
            Self::Fit => {
                r#"<path d="M4 9V4h5"/><path d="M15 4h5v5"/><path d="M20 15v5h-5"/><path d="M9 20H4v-5"/>"#
            }
            Self::Download => {
                r#"<path d="M12 4v11"/><path d="M7 10l5 5 5-5"/><path d="M5 20h14"/>"#
            }
            // Three linked dots.
            Self::Share => {
                r#"<circle cx="18" cy="5" r="2.5"/><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="19" r="2.5"/><path d="M8.2 10.8l7.6-4.4"/><path d="M8.2 13.2l7.6 4.4"/>"#
            }
            Self::Refresh => r#"<path d="M20 12a8 8 0 1 1-2.3-5.6"/><path d="M20 4v5h-5"/>"#,
            Self::Home => {
                r#"<path d="M4 11l8-7 8 7"/><path d="M6 9.5V20h12V9.5"/><path d="M10 20v-6h4v6"/>"#
            }
            // A pen over a page.
            Self::NewTask => {
                r#"<path d="M12 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-6"/><path d="M18.5 3.5a2.1 2.1 0 0 1 3 3L13 15l-4 1 1-4z"/>"#
            }
            Self::Filter => r#"<path d="M4 5h16l-6 7.5V19l-4 2v-8.5z"/>"#,
            Self::FilterOff => r#"<path d="M4 5h16l-6 7.5V19l-4 2v-8.5z"/><path d="M3 3l18 18"/>"#,
            Self::Plus => r#"<path d="M12 5v14"/><path d="M5 12h14"/>"#,
            Self::Check => r#"<path d="M5 12.5l4.5 4.5L19 7"/>"#,
            Self::Close => r#"<path d="M6 6l12 12"/><path d="M18 6L6 18"/>"#,
            Self::Back => r#"<path d="M19 12H5"/><path d="M11 6l-6 6 6 6"/>"#,
            Self::Send => r#"<path d="M4 12l16-8-6 16-2.5-6.5z"/><path d="M11.5 13.5L20 4"/>"#,
            Self::Copy => {
                r#"<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"#
            }
            Self::Info => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/>"#
            }
            Self::GitHub => {
                r#"<path d="M9 19c-4.3 1.4-4.3-2.5-6-3m12 5v-3.5c0-1 .1-1.4-.5-2 2.8-.3 5.5-1.4 5.5-6a4.6 4.6 0 0 0-1.3-3.2 4.2 4.2 0 0 0-.1-3.2s-1.1-.3-3.5 1.3a12.3 12.3 0 0 0-6.2 0C6.5 2.8 5.4 3.1 5.4 3.1a4.2 4.2 0 0 0-.1 3.2A4.6 4.6 0 0 0 4 9.5c0 4.6 2.7 5.7 5.5 6-.6.6-.6 1.2-.5 2V21"/>"#
            }
            Self::ExternalLink => {
                r#"<path d="M14 4h6v6"/><path d="M20 4l-9 9"/><path d="M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4"/>"#
            }
            Self::Link => {
                r#"<path d="M9 17H7a5 5 0 0 1 0-10h2"/><path d="M15 7h2a5 5 0 0 1 0 10h-2"/><path d="M8 12h8"/>"#
            }
            Self::LinkOff => {
                r#"<path d="M9 17H7a5 5 0 0 1 0-10h2"/><path d="M15 7h2a5 5 0 0 1 3.5 8.5"/><path d="M8 12h3"/><path d="M3 3l18 18"/>"#
            }
            Self::User => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>"#,
            // A box: everything packed up.
            Self::Export => {
                r#"<rect x="3" y="4" width="18" height="5" rx="1"/><path d="M5 9v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9"/><path d="M10 13h4"/>"#
            }
            Self::SignOut => {
                r#"<path d="M10 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4"/><path d="M15 8l4 4-4 4"/><path d="M19 12H9"/>"#
            }
            Self::Preview => {
                r#"<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z"/><circle cx="12" cy="12" r="3"/>"#
            }
            // Task statuses, all in a circle: not started (dashed), waiting (a clock),
            // half done, done.
            Self::StatusNew => r#"<circle cx="12" cy="12" r="8.5" stroke-dasharray="3.4 3.3"/>"#,
            Self::StatusPending => r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"#,
            Self::StatusInProgress => {
                r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 6.5a5.5 5.5 0 0 1 0 11z" fill="currentColor" stroke="none"/>"#
            }
            Self::StatusComplete => {
                r#"<circle cx="12" cy="12" r="8.5"/><path d="M8.5 12.5l2.5 2.5 4.5-5"/>"#
            }
            // Task priorities: signal bars, one, two or three lit; the rest faint.
            Self::PriorityLow => {
                r#"<g stroke-width="3"><path d="M6 19v-4"/><path d="M12 19v-8" opacity=".3"/><path d="M18 19V7" opacity=".3"/></g>"#
            }
            Self::PriorityMedium => {
                r#"<g stroke-width="3"><path d="M6 19v-4"/><path d="M12 19v-8"/><path d="M18 19V7" opacity=".3"/></g>"#
            }
            Self::PriorityHigh => {
                r#"<g stroke-width="3"><path d="M6 19v-4"/><path d="M12 19v-8"/><path d="M18 19V7"/></g>"#
            }
        }
    }
}

/// An icon, hidden from screen readers (the button names it).
#[component]
pub fn Icon(name: IconName) -> impl IntoView {
    view! {
        <svg
            class="icon"
            viewBox="0 0 24 24"
            width="20"
            height="20"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
            inner_html=name.markup()
        ></svg>
    }
}

/// A task's status as its icon in the status colour. The tooltip and screen readers
/// get its name.
#[component]
pub fn StatusIcon(status: Status) -> impl IntoView {
    let name = format!("Status: {}", status.label());
    view! {
        <span
            class=format!("status-icon status-{}", status.css())
            role="img"
            aria-label=name.clone()
            data-tip=name
        >
            <Icon name=status.into() />
        </span>
    }
}

/// A task's priority as its icon in the priority colour. The tooltip and screen readers
/// get its name.
#[component]
pub fn PriorityIcon(priority: Priority) -> impl IntoView {
    let name = format!("Priority: {}", priority.label());
    view! {
        <span
            class=format!("priority-icon priority-{}", priority.as_str())
            role="img"
            aria-label=name.clone()
            data-tip=name
        >
            <Icon name=priority.into() />
        </span>
    }
}
