//! Pieces of database rows the services share: a member joined into another row, and
//! stored kinds read back.

use super::internal;
use crate::shared::{AppError, ArtifactKind, AvatarChoice, Member};

/// A member's columns, selected as `m.id AS member_id, m.username, m.email, m.avatar`
/// and flattened into the row that joins them.
#[derive(sqlx::FromRow)]
pub struct MemberRow {
    pub member_id: i64,
    pub username: String,
    pub email: String,
    pub avatar: String,
}

impl From<MemberRow> for Member {
    fn from(row: MemberRow) -> Self {
        Member {
            id: row.member_id,
            username: row.username,
            email: row.email,
            avatar: AvatarChoice::parse(&row.avatar).unwrap_or_default(),
        }
    }
}

/// An artifact's stored kind. Anything else is damage, reported as internal.
pub fn artifact_kind(id: i64, value: &str) -> Result<ArtifactKind, AppError> {
    ArtifactKind::parse(value)
        .ok_or_else(|| internal(format!("artifact {id} has unknown kind {value:?}")))
}
