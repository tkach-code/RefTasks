use serde::{Deserialize, Serialize};

use super::Member;

/// The WebSocket address of an artifact's live room.
pub fn live_path(artifact_id: i64) -> String {
    format!("/api/artifacts/{artifact_id}/live")
}

/// Where an artifact is downloaded: a Document as `.md`, a Drawing as `.png`.
pub fn download_path(artifact_id: i64) -> String {
    format!("/api/artifacts/{artifact_id}/download")
}

pub fn share_path(token: &str) -> String {
    format!("{SHARE_PREFIX}{token}")
}

/// Every share link's page starts with this. Anyone may open them, signed in or not.
pub const SHARE_PREFIX: &str = "/s/";

/// The WebSocket address a share link's page watches the artifact through, read only.
pub fn share_live_path(token: &str) -> String {
    format!("/api/share/{token}/live")
}

/// Where the Export (every task, its comments and its artifacts as a zip) is downloaded.
pub const EXPORT_PATH: &str = "/api/export";

/// What the server tells a connection besides document updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RoomEvent {
    /// Whether this connection may edit. Sent on join and whenever the task's assignees change.
    Permission { can_edit: bool },
    /// Everyone connected to the room, in the order they joined, each member once.
    Presence { members: Vec<Member> },
    /// An update was refused and changed nothing. The client drops its copy and resyncs.
    Refused { message: String },
    /// The room closed for good; the socket closes after this.
    Closed { reason: ClosedReason },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedReason {
    TaskDeleted,
    ArtifactDeleted,
    /// The share link this page was opened with was turned off.
    ShareRevoked,
}

impl ClosedReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::TaskDeleted => "This task was deleted.",
            Self::ArtifactDeleted => "This artifact was deleted.",
            Self::ShareRevoked => "This share link no longer exists.",
        }
    }
}

/// Origin of transactions made by the member on this page. Undo tracks only these.
pub const LOCAL_ORIGIN: &str = "local";
/// Origin of transactions applying what came from the server.
pub const REMOTE_ORIGIN: &str = "remote";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_tagged_json() {
        let json = serde_json::to_string(&RoomEvent::Closed {
            reason: ClosedReason::TaskDeleted,
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"closed","reason":"task_deleted"}"#);
        let back: RoomEvent =
            serde_json::from_str(r#"{"type":"permission","can_edit":true}"#).unwrap();
        assert_eq!(back, RoomEvent::Permission { can_edit: true });
    }
}
