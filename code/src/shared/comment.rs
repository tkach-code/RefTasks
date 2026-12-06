//! Comments.

use serde::{Deserialize, Serialize};

use super::Member;

/// A message a member posted on a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: i64,
    pub task_id: i64,
    pub author: Member,
    pub body: String,
    /// UTC timestamp, `YYYY-MM-DDTHH:MM:SSZ`.
    pub created_at: String,
    /// "3 h ago", worked out by the server when loaded (`server::clock::ago`).
    pub posted_ago: String,
}
