//! What server functions get from the request: database, passkey settings, session,
//! and the signed-in member.

use std::sync::Arc;

use leptos::prelude::*;
use sqlx::SqlitePool;
use tower_sessions::Session;
use webauthn_rs::prelude::Webauthn;

use super::{auth, internal};
use crate::shared::AppError;

pub fn pool() -> Result<SqlitePool, AppError> {
    use_context::<SqlitePool>().ok_or_else(|| internal("no database pool in context"))
}

pub fn rooms() -> Result<super::rooms::Rooms, AppError> {
    use_context::<super::rooms::Rooms>().ok_or_else(|| internal("no rooms in context"))
}

pub fn attempts() -> Result<super::attempts::Attempts, AppError> {
    use_context::<super::attempts::Attempts>().ok_or_else(|| internal("no attempts in context"))
}

pub fn webauthn() -> Result<Arc<Webauthn>, AppError> {
    use_context::<Arc<Webauthn>>().ok_or_else(|| internal("no webauthn in context"))
}

pub fn http() -> Result<reqwest::Client, AppError> {
    use_context::<reqwest::Client>().ok_or_else(|| internal("no HTTP client in context"))
}

pub async fn session() -> Result<Session, AppError> {
    leptos_axum::extract::<Session>().await.map_err(internal)
}

/// The signed-in member's id, or `Unauthorized`. Every server function that acts for a
/// member starts with this.
pub async fn member_id() -> Result<i64, AppError> {
    auth::signed_in_member_id(&session().await?)
        .await?
        .ok_or(AppError::Unauthorized)
}
