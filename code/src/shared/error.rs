//! The one error type services and server functions return.

use leptos::server_fn::codec::JsonEncoding;
use leptos::server_fn::error::{FromServerFnError, ServerFnErrorErr};
use serde::{Deserialize, Serialize};

/// A form field an error can belong to, shown next to it. Sent as its snake_case name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    /// A task's or an artifact's name.
    Name,
    Description,
    Assignees,
    DueDate,
    /// A comment's text.
    Body,
    /// A Document's markdown.
    Text,
    Username,
    Email,
}

/// Errors shown to members. `field` names the form field an error belongs to, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum AppError {
    /// Input breaks a rule (length, format, ...).
    #[error("{message}")]
    Validation { field: Field, message: String },
    /// Input clashes with existing data (username or email taken, ...).
    #[error("{message}")]
    Conflict { field: Field, message: String },
    #[error("not found")]
    NotFound,
    #[error("you are not allowed to do that")]
    Forbidden,
    /// No signed-in member, or the session expired.
    #[error("please sign in")]
    Unauthorized,
    /// A passkey ceremony failed or was not started.
    #[error("{0}")]
    Passkey(String),
    /// Anything unexpected. Details are logged on the server, not sent.
    #[error("something went wrong, please try again")]
    Internal,
    /// Transport or (de)serialization failure between browser and server.
    #[error("could not reach the server: {0}")]
    ServerFn(String),
}

impl AppError {
    pub fn validation(field: Field, message: impl Into<String>) -> Self {
        Self::Validation {
            field,
            message: message.into(),
        }
    }

    pub fn conflict(field: Field, message: impl Into<String>) -> Self {
        Self::Conflict {
            field,
            message: message.into(),
        }
    }

    /// The message for `field`, if this error belongs to it.
    pub fn for_field(&self, wanted: Field) -> Option<String> {
        match self {
            Self::Validation { field, message } | Self::Conflict { field, message }
                if *field == wanted =>
            {
                Some(message.clone())
            }
            _ => None,
        }
    }

    /// True if this error belongs to a form field (shown next to it, not as a banner).
    pub fn is_field_error(&self) -> bool {
        matches!(self, Self::Validation { .. } | Self::Conflict { .. })
    }
}

impl FromServerFnError for AppError {
    type Encoder = JsonEncoding;

    fn from_server_fn_error(value: ServerFnErrorErr) -> Self {
        Self::ServerFn(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_go_over_the_wire_by_their_snake_case_names() {
        let err = AppError::validation(Field::DueDate, "Pick a valid date.");
        let json = serde_json::to_string(&err).unwrap();
        assert!(json.contains(r#""field":"due_date""#), "{json}");
        let back: AppError = serde_json::from_str(&json).unwrap();
        assert_eq!(
            back.for_field(Field::DueDate).as_deref(),
            Some("Pick a valid date.")
        );
        assert_eq!(back.for_field(Field::Name), None);
    }
}
