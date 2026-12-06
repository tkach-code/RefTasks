//! The WebSocket route of an artifact's live room: a thin adapter between a socket and
//! [`rooms::Connection`](super::rooms::Connection). Untested by design; the room module is.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};
use tower_sessions::Session;

use super::rooms::{Connection, Flow, Outgoing};
use super::{AppState, artifacts, auth};
use crate::shared::AppError;
use crate::shared::live::{ClosedReason, RoomEvent};

/// The largest frame a page may send. A full Document fits many times over.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
/// The largest frame a share link's page may send. It only ever needs to send its state
/// vector; the room drops everything else it sends unread.
const MAX_SHARE_MESSAGE: usize = 64 * 1024;

/// How often the server pings each socket. Well under the roughly 100 seconds after
/// which Cloudflare's tunnel closes an idle WebSocket, so quiet rooms stay connected.
const PING_EVERY: Duration = Duration::from_secs(30);
/// A socket that has sent nothing, not even a pong, for this long is closed. Browsers
/// answer pings by themselves, so only a page that is gone or stalled gets here.
const SILENT_FOR: Duration = Duration::from_secs(75);
/// A single send that takes longer than this closes the socket: the page has stopped
/// reading. (The room separately drops a connection whose queue fills up.)
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// `GET /api/artifacts/{id}/live`. Refuses the upgrade without a signed-in session.
pub async fn artifact_socket(
    ws: WebSocketUpgrade,
    Path(artifact_id): Path<i64>,
    session: Session,
    State(state): State<AppState>,
) -> Response {
    let member_id = match auth::signed_in_member_id(&session).await {
        Ok(Some(id)) => id,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match state.rooms.artifact_exists(artifact_id).await {
        Ok(true) => {}
        Ok(false) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    let rooms = state.rooms.clone();
    ws.max_message_size(MAX_MESSAGE)
        .on_upgrade(move |mut socket| async move {
            match rooms.join(member_id, artifact_id).await {
                Ok(connection) => serve(socket, connection).await,
                // Deleted between the check and the upgrade.
                Err(_) => {
                    let _ = send_event(
                        &mut socket,
                        &RoomEvent::Closed {
                            reason: ClosedReason::ArtifactDeleted,
                        },
                    )
                    .await;
                    let _ = socket.send(Message::Close(None)).await;
                }
            }
        })
}

pub async fn share_socket(
    ws: WebSocketUpgrade,
    Path(token): Path<String>,
    State(state): State<AppState>,
) -> Response {
    // Checked here for a plain 404, and again when joining, under the rooms lock.
    match artifacts::shared_artifact_id(&state.pool, &token).await {
        Ok(_) => {}
        Err(AppError::NotFound) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    let rooms = state.rooms.clone();
    ws.max_message_size(MAX_SHARE_MESSAGE)
        .on_upgrade(move |mut socket| async move {
            match rooms.join_viewer(&token).await {
                Ok(connection) => serve(socket, connection).await,
                // Turned off, or the artifact deleted, between the check and the upgrade.
                Err(_) => {
                    let _ = send_event(
                        &mut socket,
                        &RoomEvent::Closed {
                            reason: ClosedReason::ShareRevoked,
                        },
                    )
                    .await;
                    let _ = socket.send(Message::Close(None)).await;
                }
            }
        })
}

/// Send one frame, giving up after [`SEND_TIMEOUT`].
async fn send(socket: &mut WebSocket, message: Message) -> Result<(), ()> {
    match timeout(SEND_TIMEOUT, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}

async fn send_event(socket: &mut WebSocket, event: &RoomEvent) -> Result<(), ()> {
    let json = serde_json::to_string(event).map_err(|_| ())?;
    send(socket, Message::text(json)).await
}

async fn serve(mut socket: WebSocket, mut connection: Connection) {
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if heard.elapsed() > SILENT_FOR
                    || send(&mut socket, Message::Ping(Bytes::new())).await.is_err()
                {
                    break;
                }
            }
            outgoing = connection.next() => match outgoing {
                Some(Outgoing::Sync(bytes)) => {
                    if send(&mut socket, Message::binary(bytes)).await.is_err() {
                        break;
                    }
                }
                Some(Outgoing::Event(event)) => {
                    let closed = matches!(event, RoomEvent::Closed { .. });
                    if send_event(&mut socket, &event).await.is_err() {
                        break;
                    }
                    if closed {
                        let _ = send(&mut socket, Message::Close(None)).await;
                        break;
                    }
                }
                None => break,
            },
            incoming = socket.recv() => {
                heard = Instant::now();
                match incoming {
                    Some(Ok(Message::Binary(bytes))) => {
                        if connection.receive(&bytes).await == Flow::Close {
                            let _ = send(&mut socket, Message::Close(None)).await;
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    // Text, ping and pong: nothing more to do (axum answers pings; a pong
                    // has already counted as hearing from the page).
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    connection.leave().await;
}
