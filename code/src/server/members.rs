//! Member services: sign-up and sign-in with passkeys, and looking members up.

use crate::shared::Field;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential, RequestChallengeResponse, Uuid, Webauthn,
};

use super::internal;
use super::rows::MemberRow;
use crate::shared::{AppError, AvatarChoice, Member, validation};

/// A sign-up waiting for the browser to create its passkey. Kept in the visitor's session.
#[derive(Debug, Serialize, Deserialize)]
pub struct PendingSignUp {
    pub username: String,
    pub email: String,
    pub user_handle: Uuid,
    pub registration: PasskeyRegistration,
}

/// Check the username and email, and ask the browser to create a passkey.
/// Nothing is stored until [`finish_sign_up`] succeeds.
pub async fn start_sign_up(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    username: &str,
    email: &str,
) -> Result<(CreationChallengeResponse, PendingSignUp), AppError> {
    let username = validation::username(username)?;
    let email = validation::email(email)?;
    ensure_available(pool, &username, &email).await?;

    let user_handle = Uuid::new_v4();
    // The account name the passkey shows is the email, since members sign in by email.
    let (challenge, registration) = webauthn
        .start_passkey_registration(user_handle, &email, &username, None)
        .map_err(internal)?;

    Ok((
        challenge,
        PendingSignUp {
            username,
            email,
            user_handle,
            registration,
        },
    ))
}

/// Verify the new passkey and create the member with it.
pub async fn finish_sign_up(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    pending: PendingSignUp,
    credential: &RegisterPublicKeyCredential,
) -> Result<Member, AppError> {
    let passkey = webauthn
        .finish_passkey_registration(credential, &pending.registration)
        .map_err(|err| {
            tracing::info!(error = %err, "passkey registration rejected");
            AppError::Passkey("The passkey could not be verified. Please try again.".into())
        })?;
    let credential_id = credential_id_hex(passkey.cred_id());
    let passkey_json = serde_json::to_string(&passkey).map_err(internal)?;

    let mut tx = pool.begin().await.map_err(internal)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO member (username, email, user_handle, avatar) VALUES (?, ?, ?, ?)
         RETURNING id",
    )
    .bind(&pending.username)
    .bind(&pending.email)
    .bind(pending.user_handle.to_string())
    .bind(AvatarChoice::default().key())
    .fetch_one(&mut *tx)
    .await
    .map_err(member_insert_error)?;
    sqlx::query("INSERT INTO passkey (member_id, credential_id, passkey) VALUES (?, ?, ?)")
        .bind(id)
        .bind(&credential_id)
        .bind(&passkey_json)
        .execute(&mut *tx)
        .await
        .map_err(|err| match &err {
            sqlx::Error::Database(db) if db.is_unique_violation() => {
                AppError::Passkey("This passkey is already registered.".into())
            }
            _ => internal(err),
        })?;
    tx.commit().await.map_err(internal)?;

    Ok(Member {
        id,
        username: pending.username,
        email: pending.email,
        avatar: AvatarChoice::default(),
    })
}

/// A sign-in waiting for the browser to use a passkey. Kept in the visitor's session.
#[derive(Debug, Serialize, Deserialize)]
pub struct PendingSignIn {
    pub member_id: i64,
    pub authentication: PasskeyAuthentication,
}

/// Find the member by email and ask the browser to use any of their passkeys.
pub async fn start_sign_in(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    email: &str,
) -> Result<(RequestChallengeResponse, PendingSignIn), AppError> {
    let email = validation::email(email)?;
    let member_id: Option<i64> = sqlx::query_scalar("SELECT id FROM member WHERE email = ?")
        .bind(&email)
        .fetch_optional(pool)
        .await
        .map_err(internal)?;
    let member_id = member_id
        .ok_or_else(|| AppError::validation(Field::Email, "No account uses that email."))?;
    let passkeys: Vec<Passkey> = stored_passkeys(pool, member_id)
        .await?
        .into_iter()
        .map(|(_, passkey)| passkey)
        .collect();
    if passkeys.is_empty() {
        return Err(AppError::Passkey(
            "This account has no passkeys, so it can't sign in.".into(),
        ));
    }
    let (challenge, authentication) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(internal)?;
    Ok((
        challenge,
        PendingSignIn {
            member_id,
            authentication,
        },
    ))
}

/// Verify the passkey the browser used. Returns the member to sign in.
pub async fn finish_sign_in(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    pending: PendingSignIn,
    credential: &PublicKeyCredential,
) -> Result<Member, AppError> {
    let result = webauthn
        .finish_passkey_authentication(credential, &pending.authentication)
        .map_err(|err| {
            tracing::info!(error = %err, "passkey sign-in rejected");
            AppError::Passkey("That passkey could not be verified. Please try again.".into())
        })?;

    // Keep the signature counter current (it helps detect cloned authenticators).
    for (row_id, mut passkey) in stored_passkeys(pool, pending.member_id).await? {
        if passkey.update_credential(&result) == Some(true) {
            let json = serde_json::to_string(&passkey).map_err(internal)?;
            sqlx::query("UPDATE passkey SET passkey = ? WHERE id = ?")
                .bind(json)
                .bind(row_id)
                .execute(pool)
                .await
                .map_err(internal)?;
        }
    }

    get_member(pool, pending.member_id)
        .await?
        .ok_or(AppError::Unauthorized)
}

async fn stored_passkeys(
    pool: &SqlitePool,
    member_id: i64,
) -> Result<Vec<(i64, Passkey)>, AppError> {
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, passkey FROM passkey WHERE member_id = ? ORDER BY id")
            .bind(member_id)
            .fetch_all(pool)
            .await
            .map_err(internal)?;
    rows.into_iter()
        .map(|(id, json)| {
            serde_json::from_str(&json)
                .map(|passkey| (id, passkey))
                .map_err(internal)
        })
        .collect()
}

/// Credential ids are stored as lowercase hex, unique across all members.
pub fn credential_id_hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// Every member, ordered by username (for the assignee picker and filters).
pub async fn list_members(pool: &SqlitePool) -> Result<Vec<Member>, AppError> {
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT id AS member_id, username, email, avatar FROM member
         ORDER BY username COLLATE NOCASE",
    )
    .fetch_all(pool)
    .await
    .map_err(internal)?;
    Ok(rows.into_iter().map(Member::from).collect())
}

pub async fn get_member(pool: &SqlitePool, id: i64) -> Result<Option<Member>, AppError> {
    sqlx::query_as::<_, MemberRow>(
        "SELECT id AS member_id, username, email, avatar FROM member WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map(|row| row.map(Member::from))
    .map_err(internal)
}

/// Change how a member appears everywhere.
pub async fn set_avatar(
    pool: &SqlitePool,
    member_id: i64,
    avatar: AvatarChoice,
) -> Result<(), AppError> {
    let result = sqlx::query("UPDATE member SET avatar = ? WHERE id = ?")
        .bind(avatar.key())
        .bind(member_id)
        .execute(pool)
        .await
        .map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(AppError::Unauthorized);
    }
    Ok(())
}

/// One of a member's passkeys as the profile lists it.
pub use crate::shared::member::PasskeyInfo;

/// A member's passkeys, oldest first.
pub async fn list_passkeys(
    pool: &SqlitePool,
    member_id: i64,
) -> Result<Vec<PasskeyInfo>, AppError> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, created_at FROM passkey WHERE member_id = ? ORDER BY created_at, id",
    )
    .bind(member_id)
    .fetch_all(pool)
    .await
    .map_err(internal)?;
    Ok(rows
        .into_iter()
        .map(|(id, created_at)| PasskeyInfo { id, created_at })
        .collect())
}

/// Adding a passkey, waiting for the browser to create it. Kept in the member's session.
#[derive(Debug, Serialize, Deserialize)]
pub struct PendingAddPasskey {
    pub member_id: i64,
    pub registration: PasskeyRegistration,
}

/// Ask the browser to create another passkey for a signed-in member. Passkeys the member
/// already has are excluded, so the same device isn't registered twice.
pub async fn start_add_passkey(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    member_id: i64,
) -> Result<(CreationChallengeResponse, PendingAddPasskey), AppError> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT username, email, user_handle FROM member WHERE id = ?")
            .bind(member_id)
            .fetch_optional(pool)
            .await
            .map_err(internal)?;
    let (username, email, user_handle) = row.ok_or(AppError::Unauthorized)?;
    let user_handle = Uuid::parse_str(&user_handle).map_err(internal)?;
    let existing = stored_passkeys(pool, member_id)
        .await?
        .into_iter()
        .map(|(_, passkey)| passkey.cred_id().clone())
        .collect();
    let (challenge, registration) = webauthn
        .start_passkey_registration(user_handle, &email, &username, Some(existing))
        .map_err(internal)?;
    Ok((
        challenge,
        PendingAddPasskey {
            member_id,
            registration,
        },
    ))
}

/// Verify the new passkey and store it. The member can then sign in with any of them.
pub async fn finish_add_passkey(
    pool: &SqlitePool,
    webauthn: &Webauthn,
    pending: PendingAddPasskey,
    credential: &RegisterPublicKeyCredential,
) -> Result<PasskeyInfo, AppError> {
    let passkey = webauthn
        .finish_passkey_registration(credential, &pending.registration)
        .map_err(|err| {
            tracing::info!(error = %err, "added passkey rejected");
            AppError::Passkey("The passkey could not be verified. Please try again.".into())
        })?;
    let passkey_json = serde_json::to_string(&passkey).map_err(internal)?;
    let (id, created_at): (i64, String) = sqlx::query_as(
        "INSERT INTO passkey (member_id, credential_id, passkey) VALUES (?, ?, ?)
         RETURNING id, created_at",
    )
    .bind(pending.member_id)
    .bind(credential_id_hex(passkey.cred_id()))
    .bind(passkey_json)
    .fetch_one(pool)
    .await
    .map_err(|err| match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::Passkey("This passkey is already registered.".into())
        }
        _ => internal(err),
    })?;
    Ok(PasskeyInfo { id, created_at })
}

async fn ensure_available(pool: &SqlitePool, username: &str, email: &str) -> Result<(), AppError> {
    let (username_taken, email_taken): (bool, bool) = sqlx::query_as(
        "SELECT
            EXISTS(SELECT 1 FROM member WHERE username = ?1),
            EXISTS(SELECT 1 FROM member WHERE email = ?2)",
    )
    .bind(username)
    .bind(email)
    .fetch_one(pool)
    .await
    .map_err(internal)?;
    if username_taken {
        return Err(username_taken_error());
    }
    if email_taken {
        return Err(email_taken_error());
    }
    Ok(())
}

fn username_taken_error() -> AppError {
    AppError::conflict(Field::Username, "That username is already taken.")
}

fn email_taken_error() -> AppError {
    AppError::conflict(Field::Email, "An account with that email already exists.")
}

/// Map a unique-constraint failure (another sign-up won the race) to the right field.
fn member_insert_error(err: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db) = &err
        && db.is_unique_violation()
    {
        if db.message().contains("member.username") {
            return username_taken_error();
        }
        if db.message().contains("member.email") {
            return email_taken_error();
        }
    }
    internal(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::test_support::{Device, test_pool, test_webauthn};

    async fn member_count(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM member")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn sign_up_with_a_passkey_creates_the_member() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let mut device = Device::new();

        let (challenge, pending) = start_sign_up(&pool, &webauthn, " alice ", "Alice@Example.com")
            .await
            .unwrap();
        let credential = device.create(challenge);
        let member = finish_sign_up(&pool, &webauthn, pending, &credential)
            .await
            .unwrap();

        assert_eq!(member.username, "alice");
        assert_eq!(member.email, "Alice@Example.com");
        assert_eq!(
            get_member(&pool, member.id).await.unwrap(),
            Some(member.clone())
        );
        let passkeys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM passkey WHERE member_id = ?")
            .bind(member.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(passkeys, 1);
    }

    #[tokio::test]
    async fn members_are_listed_by_username_ignoring_case() {
        let pool = test_pool().await;
        for name in ["carol", "Alice", "bob"] {
            crate::server::test_support::test_member(&pool, name).await;
        }
        let names: Vec<String> = list_members(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.username)
            .collect();
        assert_eq!(names, ["Alice", "bob", "carol"]);
    }

    #[tokio::test]
    async fn nothing_is_stored_until_the_passkey_is_created() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let _abandoned = start_sign_up(&pool, &webauthn, "alice", "a@example.com")
            .await
            .unwrap();
        assert_eq!(member_count(&pool).await, 0);
        assert_eq!(get_member(&pool, 1).await.unwrap(), None);
    }

    #[tokio::test]
    async fn username_and_email_must_be_unique_ignoring_case() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let mut device = Device::new();
        let (challenge, pending) = start_sign_up(&pool, &webauthn, "alice", "a@example.com")
            .await
            .unwrap();
        finish_sign_up(&pool, &webauthn, pending, &device.create(challenge))
            .await
            .unwrap();

        let err = start_sign_up(&pool, &webauthn, "ALICE", "other@example.com")
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::Conflict {
                field: Field::Username,
                ..
            }
        ));

        let err = start_sign_up(&pool, &webauthn, "bob", "A@EXAMPLE.COM")
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::Conflict {
                field: Field::Email,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn the_second_of_two_racing_sign_ups_gets_a_conflict() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (c1, p1) = start_sign_up(&pool, &webauthn, "alice", "one@example.com")
            .await
            .unwrap();
        let (c2, p2) = start_sign_up(&pool, &webauthn, "alice", "two@example.com")
            .await
            .unwrap();
        finish_sign_up(&pool, &webauthn, p1, &Device::new().create(c1))
            .await
            .unwrap();
        let err = finish_sign_up(&pool, &webauthn, p2, &Device::new().create(c2))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::Conflict {
                field: Field::Username,
                ..
            }
        ));
        assert_eq!(member_count(&pool).await, 1);
    }

    #[tokio::test]
    async fn invalid_input_is_rejected_before_any_passkey_prompt() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let err = start_sign_up(&pool, &webauthn, "al", "a@example.com")
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Username).is_some());
        let err = start_sign_up(&pool, &webauthn, "alice", "not-an-email")
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Email).is_some());
    }

    #[tokio::test]
    async fn a_credential_made_for_another_challenge_is_rejected() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (c1, _p1) = start_sign_up(&pool, &webauthn, "alice", "a@example.com")
            .await
            .unwrap();
        let (_c2, p2) = start_sign_up(&pool, &webauthn, "bob", "b@example.com")
            .await
            .unwrap();
        let credential_for_c1 = Device::new().create(c1);
        let err = finish_sign_up(&pool, &webauthn, p2, &credential_for_c1)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Passkey(_)));
        assert_eq!(member_count(&pool).await, 0);
    }

    /// Sign up a member whose passkey lives on the returned device.
    async fn signed_up(pool: &SqlitePool, webauthn: &Webauthn, name: &str) -> (Member, Device) {
        let mut device = Device::new();
        let (challenge, pending) =
            start_sign_up(pool, webauthn, name, &format!("{name}@example.com"))
                .await
                .unwrap();
        let member = finish_sign_up(pool, webauthn, pending, &device.create(challenge))
            .await
            .unwrap();
        (member, device)
    }

    async fn sign_in_with(
        pool: &SqlitePool,
        webauthn: &Webauthn,
        email: &str,
        device: &mut Device,
    ) -> Result<Member, AppError> {
        let (challenge, pending) = start_sign_in(pool, webauthn, email).await?;
        let credential = device.use_passkey(challenge);
        finish_sign_in(pool, webauthn, pending, &credential).await
    }

    #[tokio::test]
    async fn a_second_passkey_can_be_added_and_either_signs_in() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (alice, mut laptop) = signed_up(&pool, &webauthn, "alice").await;
        let mut phone = Device::new();

        let (challenge, pending) = start_add_passkey(&pool, &webauthn, alice.id).await.unwrap();
        let added = finish_add_passkey(&pool, &webauthn, pending, &phone.create(challenge))
            .await
            .unwrap();

        let passkeys = list_passkeys(&pool, alice.id).await.unwrap();
        assert_eq!(passkeys.len(), 2);
        assert_eq!(passkeys[1], added, "listed oldest first");
        assert!(passkeys.iter().all(|p| p.created_at.ends_with('Z')));

        for device in [&mut laptop, &mut phone] {
            let member = sign_in_with(&pool, &webauthn, "alice@example.com", device)
                .await
                .unwrap();
            assert_eq!(member, alice);
        }
    }

    #[tokio::test]
    async fn an_added_passkey_belongs_only_to_its_member() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (alice, _) = signed_up(&pool, &webauthn, "alice").await;
        let (bob, _) = signed_up(&pool, &webauthn, "bob").await;
        let mut alices_phone = Device::new();

        let (challenge, pending) = start_add_passkey(&pool, &webauthn, alice.id).await.unwrap();
        finish_add_passkey(&pool, &webauthn, pending, &alices_phone.create(challenge))
            .await
            .unwrap();

        assert_eq!(list_passkeys(&pool, bob.id).await.unwrap().len(), 1);
        // Alice's new passkey can't sign in as Bob: answer Alice's challenge, finish Bob's.
        let (_, bobs_pending) = start_sign_in(&pool, &webauthn, "bob@example.com")
            .await
            .unwrap();
        let (alices_challenge, _) = start_sign_in(&pool, &webauthn, "alice@example.com")
            .await
            .unwrap();
        let credential = alices_phone.use_passkey(alices_challenge);
        assert!(matches!(
            finish_sign_in(&pool, &webauthn, bobs_pending, &credential).await,
            Err(AppError::Passkey(_))
        ));
    }

    #[tokio::test]
    async fn an_added_passkey_must_answer_its_own_challenge() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (alice, _) = signed_up(&pool, &webauthn, "alice").await;
        let mut phone = Device::new();

        let (_, first) = start_add_passkey(&pool, &webauthn, alice.id).await.unwrap();
        let (second_challenge, _) = start_add_passkey(&pool, &webauthn, alice.id).await.unwrap();
        let credential = phone.create(second_challenge);
        assert!(matches!(
            finish_add_passkey(&pool, &webauthn, first, &credential).await,
            Err(AppError::Passkey(_))
        ));
        assert_eq!(list_passkeys(&pool, alice.id).await.unwrap().len(), 1);
    }

    const TEAL_PATTERN: AvatarChoice = AvatarChoice {
        style: crate::shared::AvatarStyle::Pattern,
        color: crate::shared::AvatarColor::Teal,
    };

    #[tokio::test]
    async fn the_avatar_choice_is_stored() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (alice, _) = signed_up(&pool, &webauthn, "alice").await;
        assert_eq!(
            alice.avatar,
            AvatarChoice::default(),
            "initials, automatic color"
        );
        let stored: String = sqlx::query_scalar("SELECT avatar FROM member WHERE id = ?")
            .bind(alice.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(stored, "initials:auto");

        set_avatar(&pool, alice.id, TEAL_PATTERN).await.unwrap();
        let stored = get_member(&pool, alice.id).await.unwrap().unwrap();
        assert_eq!(stored.avatar, TEAL_PATTERN);
        assert_eq!(list_members(&pool).await.unwrap()[0].avatar, TEAL_PATTERN);

        set_avatar(&pool, alice.id, AvatarChoice::default())
            .await
            .unwrap();
        let stored = get_member(&pool, alice.id).await.unwrap().unwrap();
        assert_eq!(stored.avatar, AvatarChoice::default());
    }

    #[tokio::test]
    async fn avatars_show_on_tasks_and_comments() {
        use crate::server::{comments, tasks};
        let pool = test_pool().await;
        let alice = crate::server::test_support::test_member(&pool, "alice").await;
        set_avatar(&pool, alice, TEAL_PATTERN).await.unwrap();
        let id = crate::server::test_support::test_task(&pool, alice, &[alice]).await;
        let task = tasks::get_task(&pool, id, "2030-01-01").await.unwrap();
        assert_eq!(task.creator.avatar, TEAL_PATTERN);
        assert_eq!(task.assignees[0].avatar, TEAL_PATTERN);
        let listed = tasks::list_tasks(&pool, "2030-01-01").await.unwrap();
        assert_eq!(listed[0].assignees[0].avatar, TEAL_PATTERN);
        let now = crate::server::clock::tests::at_2030();
        let comment = comments::add_comment(&pool, alice, id, "Hi", &now)
            .await
            .unwrap();
        assert_eq!(comment.author.avatar, TEAL_PATTERN);
    }

    #[tokio::test]
    async fn old_avatar_values_are_moved_to_initials() {
        let pool = test_pool().await;
        let ids = [
            crate::server::test_support::test_member(&pool, "a").await,
            crate::server::test_support::test_member(&pool, "b").await,
            crate::server::test_support::test_member(&pool, "c").await,
        ];
        for (id, old) in ids.iter().zip(["person3", "initials", "letter:red"]) {
            sqlx::query("UPDATE member SET avatar = ? WHERE id = ?")
                .bind(old)
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        // Run the migration's statement again against these old values.
        sqlx::raw_sql(include_str!("../../migrations/0005_generated_avatars.sql"))
            .execute(&pool)
            .await
            .unwrap();
        let avatars: Vec<String> = sqlx::query_scalar("SELECT avatar FROM member ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(avatars, ["initials:auto", "initials:auto", "letter:red"]);
    }

    #[tokio::test]
    async fn sign_in_with_the_passkey_from_sign_up() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (alice, mut device) = signed_up(&pool, &webauthn, "alice").await;

        // Email lookup ignores case; signing in twice also works (counter moves on).
        for email in ["ALICE@example.com", "alice@example.com"] {
            let (challenge, pending) = start_sign_in(&pool, &webauthn, email).await.unwrap();
            let credential = device.use_passkey(challenge);
            let member = finish_sign_in(&pool, &webauthn, pending, &credential)
                .await
                .unwrap();
            assert_eq!(member, alice);
        }
    }

    #[tokio::test]
    async fn unknown_email_is_a_field_error() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let err = start_sign_in(&pool, &webauthn, "nobody@example.com")
            .await
            .unwrap_err();
        assert_eq!(
            err.for_field(Field::Email).as_deref(),
            Some("No account uses that email.")
        );
        let err = start_sign_in(&pool, &webauthn, "not an email")
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Email).is_some());
    }

    #[tokio::test]
    async fn another_members_passkey_is_rejected() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (_alice, _alice_device) = signed_up(&pool, &webauthn, "alice").await;
        let (_bob, mut bob_device) = signed_up(&pool, &webauthn, "bob").await;

        let (_alice_challenge, alice_pending) =
            start_sign_in(&pool, &webauthn, "alice@example.com")
                .await
                .unwrap();
        let (bob_challenge, _bob_pending) = start_sign_in(&pool, &webauthn, "bob@example.com")
            .await
            .unwrap();
        let bobs_credential = bob_device.use_passkey(bob_challenge);

        let err = finish_sign_in(&pool, &webauthn, alice_pending, &bobs_credential)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Passkey(_)));
    }

    #[tokio::test]
    async fn an_answer_to_an_old_challenge_is_rejected() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (_alice, mut device) = signed_up(&pool, &webauthn, "alice").await;

        let (first_challenge, _first_pending) =
            start_sign_in(&pool, &webauthn, "alice@example.com")
                .await
                .unwrap();
        let (_second_challenge, second_pending) =
            start_sign_in(&pool, &webauthn, "alice@example.com")
                .await
                .unwrap();
        let replayed = device.use_passkey(first_challenge);

        let err = finish_sign_in(&pool, &webauthn, second_pending, &replayed)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Passkey(_)));
    }

    #[tokio::test]
    async fn a_tampered_credential_is_rejected() {
        let pool = test_pool().await;
        let webauthn = test_webauthn();
        let (_alice, mut device) = signed_up(&pool, &webauthn, "alice").await;

        let (challenge, pending) = start_sign_in(&pool, &webauthn, "alice@example.com")
            .await
            .unwrap();
        let mut credential = device.use_passkey(challenge);
        // Flip a byte of the signature: a forged answer.
        let mut json = serde_json::to_value(&credential).unwrap();
        let sig = json["response"]["signature"].as_str().unwrap().to_string();
        let forged = match sig.strip_prefix('A') {
            Some(rest) => format!("B{rest}"),
            None => format!("A{}", &sig[1..]),
        };
        json["response"]["signature"] = serde_json::Value::String(forged);
        credential = serde_json::from_value(json).unwrap();

        let err = finish_sign_in(&pool, &webauthn, pending, &credential)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Passkey(_)));
    }
}
