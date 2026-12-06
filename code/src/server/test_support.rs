//! Helpers for service tests.

use sqlx::SqlitePool;
use webauthn_authenticator_rs::{WebauthnAuthenticator, softpasskey::SoftPasskey};
use webauthn_rs::prelude::{
    CreationChallengeResponse, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Url, Webauthn,
};

use super::{auth, config::Config, db};

/// The origin tests pretend the browser is on (the default RP origin).
pub const TEST_ORIGIN: &str = "http://localhost:3344";

/// A fresh in-memory database with every migration applied. Each call is isolated.
pub async fn test_pool() -> SqlitePool {
    let pool = db::connect_in_memory()
        .await
        .expect("open in-memory database");
    db::migrate(&pool).await.expect("apply migrations");
    pool
}

/// A fresh database in a temporary file, opened like the running app's (WAL, several
/// connections), for tests of concurrent writes. Call `remove` at the end.
pub struct TestFileDb {
    pub pool: SqlitePool,
    path: std::path::PathBuf,
}

impl TestFileDb {
    pub async fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "task-board-test-{}-{}.db",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let pool = db::connect_file(&path).await.expect("open file database");
        db::migrate(&pool).await.expect("apply migrations");
        Self { pool, path }
    }

    /// Close the pool and delete the files.
    pub async fn remove(self) {
        self.pool.close().await;
        for suffix in ["", "-wal", "-shm"] {
            let mut file = self.path.clone().into_os_string();
            file.push(suffix);
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Live rooms for services that notify them, in tests that open none.
pub fn test_rooms(pool: &SqlitePool) -> super::rooms::Rooms {
    super::rooms::Rooms::new(pool.clone())
}

/// Insert a member directly (no passkey) for tests that only need someone to act as.
pub async fn test_member(pool: &SqlitePool, username: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO member (username, email, user_handle) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(username)
    .bind(format!("{username}@example.com"))
    .bind(format!("handle-{username}"))
    .fetch_one(pool)
    .await
    .expect("insert test member")
}

/// Create a task called "Plan" by `creator`, assigned to `assignees`, for tests that only
/// need one to exist.
pub async fn test_task(pool: &SqlitePool, creator: i64, assignees: &[i64]) -> i64 {
    let input = crate::shared::TaskInput {
        name: "Plan".into(),
        assignee_ids: assignees.to_vec(),
        ..Default::default()
    };
    super::tasks::create_task(pool, creator, &input)
        .await
        .expect("create test task")
}

/// Passkey settings for localhost, as in the default configuration.
pub fn test_webauthn() -> Webauthn {
    let config = Config::from_lookup(|_| None).expect("default config");
    auth::build_webauthn(&config).expect("webauthn")
}

/// A software passkey standing in for a member's device.
#[derive(Default)]
pub struct Device {
    authenticator: SoftPasskeyBox,
}

struct SoftPasskeyBox(SoftPasskey);

impl Default for SoftPasskeyBox {
    fn default() -> Self {
        // `true`: report that the user was verified, as a real passkey prompt would.
        Self(SoftPasskey::new(true))
    }
}

impl Device {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer a sign-up challenge by creating a passkey, as the browser would.
    pub fn create(&mut self, challenge: CreationChallengeResponse) -> RegisterPublicKeyCredential {
        self.authenticator
            .0
            .do_registration(Url::parse(TEST_ORIGIN).unwrap(), challenge)
            .expect("software passkey registration")
    }

    /// Answer a sign-in challenge with a passkey created earlier on this device.
    pub fn use_passkey(&mut self, challenge: RequestChallengeResponse) -> PublicKeyCredential {
        self.authenticator
            .0
            .do_authentication(Url::parse(TEST_ORIGIN).unwrap(), challenge)
            .expect("software passkey authentication")
    }
}
