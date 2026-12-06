use crate::shared::Field;
use jiff::ZonedDateTime;
use sqlx::{SqliteExecutor, SqlitePool};

use super::clock;
use super::internal;
use super::rooms::Rooms;
use super::rows::{MemberRow, artifact_kind};
use crate::shared::artifact::{self, ContentError};
use crate::shared::validation::{self, ARTIFACTS_PER_TASK_MAX};
use crate::shared::{
    AppError, ArtifactContent, ArtifactDetail, ArtifactKind, ArtifactList, ArtifactSummary,
    SharedArtifact,
};

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: i64,
    task_id: i64,
    kind: String,
    name: String,
    changed_at: String,
    shared: bool,
    #[sqlx(flatten)]
    changed_by: MemberRow,
}

macro_rules! select_artifacts {
    ($where:literal) => {
        concat!(
            "SELECT a.id, a.task_id, a.kind, a.name, a.changed_at,
                    a.share_token IS NOT NULL AS shared,
                    m.id AS member_id, m.username, m.email, m.avatar
             FROM artifact a JOIN member m ON m.id = a.changed_by ",
            $where
        )
    };
}

fn summary(row: SummaryRow, now: &ZonedDateTime) -> Result<ArtifactSummary, AppError> {
    Ok(ArtifactSummary {
        id: row.id,
        task_id: row.task_id,
        kind: artifact_kind(row.id, &row.kind)?,
        name: row.name,
        changed_ago: clock::ago(&row.changed_at, now),
        changed_at: row.changed_at,
        changed_by: row.changed_by.into(),
        shared: row.shared,
    })
}

fn damaged(id: i64, err: ContentError) -> AppError {
    internal(format!("artifact {id}: {err}"))
}

async fn task_name(pool: &SqlitePool, task_id: i64) -> Result<Option<String>, AppError> {
    sqlx::query_scalar("SELECT name FROM task WHERE id = ?")
        .bind(task_id)
        .fetch_optional(pool)
        .await
        .map_err(internal)
}

/// Whether `member_id` is one of the task's assignees.
pub async fn is_assignee(
    pool: &SqlitePool,
    task_id: i64,
    member_id: i64,
) -> Result<bool, AppError> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM task_assignee WHERE task_id = ? AND member_id = ?)",
    )
    .bind(task_id)
    .bind(member_id)
    .fetch_one(pool)
    .await
    .map_err(internal)
}

/// The task an artifact belongs to, after checking `actor_id` may change it.
/// `NotFound` if the artifact is gone, `Forbidden` if the actor isn't an assignee.
async fn task_for_change(pool: &SqlitePool, actor_id: i64, id: i64) -> Result<i64, AppError> {
    let task_id: i64 = sqlx::query_scalar("SELECT task_id FROM artifact WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .ok_or(AppError::NotFound)?;
    if !is_assignee(pool, task_id, actor_id).await? {
        return Err(AppError::Forbidden);
    }
    Ok(task_id)
}

/// A task's artifacts, oldest first, and whether `member_id` may change them.
/// `NotFound` if the task doesn't exist.
pub async fn list_artifacts(
    pool: &SqlitePool,
    member_id: i64,
    task_id: i64,
    now: &ZonedDateTime,
) -> Result<ArtifactList, AppError> {
    if task_name(pool, task_id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    Ok(ArtifactList {
        artifacts: task_artifacts(pool, task_id, now).await?,
        can_edit: is_assignee(pool, task_id, member_id).await?,
    })
}

/// A task's artifacts, oldest first, with no rights checked: for the export. Empty if
/// the task doesn't exist. `db` is the pool, or a transaction.
pub async fn task_artifacts(
    db: impl SqliteExecutor<'_>,
    task_id: i64,
    now: &ZonedDateTime,
) -> Result<Vec<ArtifactSummary>, AppError> {
    let rows: Vec<SummaryRow> = sqlx::query_as(select_artifacts!(
        "WHERE a.task_id = ? ORDER BY a.created_at, a.id"
    ))
    .bind(task_id)
    .fetch_all(db)
    .await
    .map_err(internal)?;
    rows.into_iter().map(|row| summary(row, now)).collect()
}

/// One artifact of a task, with its content, as `member_id` sees it.
/// `NotFound` if the task or artifact is missing or the artifact belongs elsewhere.
pub async fn get_artifact(
    pool: &SqlitePool,
    member_id: i64,
    task_id: i64,
    id: i64,
    now: &ZonedDateTime,
) -> Result<ArtifactDetail, AppError> {
    let task_name = task_name(pool, task_id).await?.ok_or(AppError::NotFound)?;
    let row: SummaryRow = sqlx::query_as(select_artifacts!("WHERE a.id = ? AND a.task_id = ?"))
        .bind(id)
        .bind(task_id)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .ok_or(AppError::NotFound)?;
    let artifact = summary(row, now)?;
    let (content, token): (Vec<u8>, Option<String>) =
        sqlx::query_as("SELECT content, share_token FROM artifact WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .map_err(internal)?;
    let content = read_content(id, artifact.kind, &content)?;
    let can_edit = is_assignee(pool, task_id, member_id).await?;
    Ok(ArtifactDetail {
        artifact,
        task_name,
        can_edit,
        content,
        share_token: token.filter(|_| can_edit),
    })
}

/// A Document's markdown or a Drawing's shapes; damage is reported as internal.
fn read_content(id: i64, kind: ArtifactKind, state: &[u8]) -> Result<ArtifactContent, AppError> {
    ArtifactContent::read(kind, state).map_err(|e| damaged(id, e))
}

/// Create an empty artifact on a task as `actor_id`, who must be an assignee.
/// Returns its id.
pub async fn create_artifact(
    pool: &SqlitePool,
    actor_id: i64,
    task_id: i64,
    kind: ArtifactKind,
    name: &str,
) -> Result<i64, AppError> {
    let name = validation::artifact_name(name)?;
    if task_name(pool, task_id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    if !is_assignee(pool, task_id, actor_id).await? {
        return Err(AppError::Forbidden);
    }
    let content = match kind {
        ArtifactKind::Document => artifact::empty_document(),
        ArtifactKind::Drawing => artifact::empty_drawing(),
    };
    // The count and the insert share a transaction so two creates can't both pass. It
    // takes the write lock up front: a deferred one reads first, and under WAL its later
    // write fails at once ("database is locked") if another create committed meanwhile.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(internal)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artifact WHERE task_id = ?")
        .bind(task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    if count >= ARTIFACTS_PER_TASK_MAX as i64 {
        return Err(AppError::validation(
            Field::Name,
            format!("A task can have at most {ARTIFACTS_PER_TASK_MAX} artifacts."),
        ));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO artifact (task_id, kind, name, content, created_by, changed_by)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(task_id)
    .bind(kind.as_str())
    .bind(name)
    .bind(content)
    .bind(actor_id)
    .bind(actor_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(id)
}

/// Rename an artifact. Assignees only. Renaming isn't an edit to its content, so the
/// last change stays as it was.
pub async fn rename_artifact(
    pool: &SqlitePool,
    actor_id: i64,
    id: i64,
    name: &str,
) -> Result<(), AppError> {
    let name = validation::artifact_name(name)?;
    task_for_change(pool, actor_id, id).await?;
    sqlx::query("UPDATE artifact SET name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(pool)
        .await
        .map_err(internal)?;
    Ok(())
}

/// Turn on an artifact's share link and return its token; the existing one if it is
/// already shared. Assignees only.
pub async fn share_artifact(pool: &SqlitePool, actor_id: i64, id: i64) -> Result<String, AppError> {
    task_for_change(pool, actor_id, id).await?;
    // Only fills an empty token, so two assignees sharing at once get the same link.
    sqlx::query("UPDATE artifact SET share_token = ? WHERE id = ? AND share_token IS NULL")
        .bind(new_share_token())
        .bind(id)
        .execute(pool)
        .await
        .map_err(internal)?;
    sqlx::query_scalar::<_, Option<String>>("SELECT share_token FROM artifact WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .flatten()
        .ok_or(AppError::NotFound)
}

/// Turn off an artifact's share link for good: its address stops working, and sharing
/// again makes a new one, and pages open through it close. Assignees only. Nothing to
/// do if it isn't shared.
pub async fn unshare_artifact(
    pool: &SqlitePool,
    rooms: &Rooms,
    actor_id: i64,
    id: i64,
) -> Result<(), AppError> {
    task_for_change(pool, actor_id, id).await?;
    sqlx::query("UPDATE artifact SET share_token = NULL WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(internal)?;
    rooms.unshared(id).await;
    Ok(())
}

/// The artifact a share link opens. `NotFound` if no artifact has that token (never
/// shared, turned off, or deleted with its artifact or task).
pub async fn shared_artifact_id(pool: &SqlitePool, token: &str) -> Result<i64, AppError> {
    if !is_share_token(token) {
        return Err(AppError::NotFound);
    }
    sqlx::query_scalar("SELECT id FROM artifact WHERE share_token = ?")
        .bind(token)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .ok_or(AppError::NotFound)
}

/// What a share link shows, for anyone. `NotFound` as in `shared_artifact_id`.
pub async fn shared_artifact(pool: &SqlitePool, token: &str) -> Result<SharedArtifact, AppError> {
    let id = shared_artifact_id(pool, token).await?;
    let (task_name, name, kind, content): (String, String, String, Vec<u8>) = sqlx::query_as(
        "SELECT t.name, a.name, a.kind, a.content
         FROM artifact a JOIN task t ON t.id = a.task_id WHERE a.id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(internal)?
    .ok_or(AppError::NotFound)?;
    let kind = artifact_kind(id, &kind)?;
    Ok(SharedArtifact {
        task_name,
        name,
        content: read_content(id, kind, &content)?,
    })
}

/// A new share token: 32 hex characters from a random (v4) UUID, 122 random bits, so
/// links can't be guessed.
fn new_share_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Whether `token` looks like one `new_share_token` makes, before asking the database.
fn is_share_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Delete an artifact and close its open room. Assignees only.
pub async fn delete_artifact(
    pool: &SqlitePool,
    rooms: &Rooms,
    actor_id: i64,
    id: i64,
) -> Result<(), AppError> {
    task_for_change(pool, actor_id, id).await?;
    sqlx::query("DELETE FROM artifact WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(internal)?;
    rooms.artifact_deleted(id).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tasks::{delete_task, get_task, list_tasks, update_task};
    use crate::server::test_support::{TestFileDb, test_member, test_pool, test_rooms, test_task};
    use crate::shared::TaskInput;

    const TODAY: &str = "2030-01-01";

    #[tokio::test]
    async fn only_assignees_share_and_the_link_stays_the_same_until_turned_off() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let carol = test_member(&pool, "carol").await;
        let task_id = test_task(&pool, alice, &[alice, bob]).await;
        let id = create_artifact(&pool, alice, task_id, ArtifactKind::Document, "Notes")
            .await
            .unwrap();
        assert!(!listed(&pool, task_id).await[0].shared);

        assert_eq!(
            share_artifact(&pool, carol, id).await,
            Err(AppError::Forbidden)
        );
        let token = share_artifact(&pool, alice, id).await.unwrap();
        assert!(is_share_token(&token), "{token}");
        // Sharing again, by anyone assigned, gives the same link.
        assert_eq!(share_artifact(&pool, bob, id).await.unwrap(), token);
        assert_eq!(
            share_artifact(&pool, 999, id + 1).await,
            Err(AppError::NotFound)
        );

        // Everyone sees that it is shared; only assignees get the token.
        assert!(listed(&pool, task_id).await[0].shared);
        let for_alice = get_artifact(
            &pool,
            alice,
            task_id,
            id,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(for_alice.share_token.as_deref(), Some(token.as_str()));
        assert!(for_alice.artifact.shared);
        let for_carol = get_artifact(
            &pool,
            carol,
            task_id,
            id,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(for_carol.share_token, None);
        assert!(for_carol.artifact.shared);

        // Turning it off is for good: sharing again makes a new link.
        assert_eq!(
            unshare_artifact(&pool, &test_rooms(&pool), carol, id).await,
            Err(AppError::Forbidden)
        );
        unshare_artifact(&pool, &test_rooms(&pool), bob, id)
            .await
            .unwrap();
        assert!(!listed(&pool, task_id).await[0].shared);
        assert_eq!(
            shared_artifact_id(&pool, &token).await,
            Err(AppError::NotFound)
        );
        let again = share_artifact(&pool, alice, id).await.unwrap();
        assert_ne!(again, token);
        // Turning off twice is fine.
        unshare_artifact(&pool, &test_rooms(&pool), alice, id)
            .await
            .unwrap();
        unshare_artifact(&pool, &test_rooms(&pool), alice, id)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_share_link_shows_only_the_artifact_and_its_task_name() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        let id = create_artifact(&pool, alice, task_id, ArtifactKind::Document, "Notes")
            .await
            .unwrap();
        sqlx::query("UPDATE artifact SET content = ? WHERE id = ?")
            .bind(artifact::set_document_text(&artifact::empty_document(), "# Hello").unwrap())
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let token = share_artifact(&pool, alice, id).await.unwrap();

        assert_eq!(shared_artifact_id(&pool, &token).await, Ok(id));
        assert_eq!(
            shared_artifact(&pool, &token).await.unwrap(),
            SharedArtifact {
                task_name: "Plan".into(),
                name: "Notes".into(),
                content: ArtifactContent::Document("# Hello".into()),
            }
        );
        // Unknown, malformed or guessed tokens find nothing.
        for bad in [
            "0123456789abcdef0123456789abcdef",
            "",
            "short",
            "' OR 1=1 --",
            &token
                .to_uppercase()
                .replace(|c: char| c.is_ascii_digit(), "g"),
        ] {
            assert_eq!(shared_artifact(&pool, bad).await, Err(AppError::NotFound));
        }
    }

    #[tokio::test]
    async fn deleting_the_artifact_or_its_task_kills_the_link() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        let first = create_artifact(&pool, alice, task_id, ArtifactKind::Drawing, "A")
            .await
            .unwrap();
        let second = create_artifact(&pool, alice, task_id, ArtifactKind::Drawing, "B")
            .await
            .unwrap();
        let first_token = share_artifact(&pool, alice, first).await.unwrap();
        let second_token = share_artifact(&pool, alice, second).await.unwrap();
        assert_ne!(first_token, second_token);

        delete_artifact(&pool, &test_rooms(&pool), alice, first)
            .await
            .unwrap();
        assert_eq!(
            shared_artifact(&pool, &first_token).await,
            Err(AppError::NotFound)
        );
        assert!(shared_artifact(&pool, &second_token).await.is_ok());
        delete_task(&pool, &test_rooms(&pool), alice, task_id)
            .await
            .unwrap();
        assert_eq!(
            shared_artifact(&pool, &second_token).await,
            Err(AppError::NotFound)
        );
    }

    /// A task's artifacts, as a member who isn't assigned sees them.
    async fn listed(pool: &SqlitePool, task_id: i64) -> Vec<ArtifactSummary> {
        list_artifacts(pool, 0, task_id, &crate::server::clock::tests::at_2030())
            .await
            .unwrap()
            .artifacts
    }

    /// Store `text` as a Document's content directly (live edits are tested in `rooms`).
    async fn put_text(pool: &SqlitePool, id: i64, text: &str) {
        let content = artifact::set_document_text(&artifact::empty_document(), text).unwrap();
        sqlx::query("UPDATE artifact SET content = ? WHERE id = ?")
            .bind(content)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn new_doc(pool: &SqlitePool, actor: i64, task_id: i64, name: &str) -> i64 {
        create_artifact(pool, actor, task_id, ArtifactKind::Document, name)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn assignees_create_documents_listed_oldest_first() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;

        let first = new_doc(&pool, alice, task_id, "  Notes  ").await;
        new_doc(&pool, alice, task_id, "Notes").await;
        new_doc(&pool, alice, task_id, "Plan").await;

        let list = listed(&pool, task_id).await;
        let names: Vec<&str> = list.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Notes", "Notes", "Plan"], "trimmed, not unique");
        assert_eq!(list[0].id, first);
        assert_eq!(list[0].kind, ArtifactKind::Document);
        assert_eq!(list[0].changed_by.username, "alice");
        assert!(!list[0].changed_ago.is_empty());

        let detail = get_artifact(
            &pool,
            alice,
            task_id,
            first,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(detail.content, ArtifactContent::Document(String::new()));
        assert_eq!(detail.task_name, "Plan");
        assert!(detail.can_edit);
    }

    #[tokio::test]
    async fn drawings_start_with_no_shapes() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        let id = create_artifact(&pool, alice, task_id, ArtifactKind::Drawing, "Sketch")
            .await
            .unwrap();
        let detail = get_artifact(
            &pool,
            alice,
            task_id,
            id,
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(detail.artifact.kind, ArtifactKind::Drawing);
        assert_eq!(detail.content, ArtifactContent::Drawing(Vec::new()));
    }

    #[tokio::test]
    async fn only_assignees_change_artifacts_and_everyone_can_read_them() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await; // creator, not assigned
        let bob = test_member(&pool, "bob").await; // assignee
        let carol = test_member(&pool, "carol").await; // neither
        let task_id = test_task(&pool, alice, &[bob]).await;

        for outsider in [alice, carol] {
            assert_eq!(
                create_artifact(&pool, outsider, task_id, ArtifactKind::Document, "X")
                    .await
                    .unwrap_err(),
                AppError::Forbidden
            );
        }
        let id = new_doc(&pool, bob, task_id, "Spec").await;
        assert!(
            list_artifacts(&pool, bob, task_id, &crate::server::clock::tests::at_2030())
                .await
                .unwrap()
                .can_edit
        );
        put_text(&pool, id, "# Spec").await;

        for outsider in [alice, carol] {
            assert_eq!(
                rename_artifact(&pool, outsider, id, "Mine")
                    .await
                    .unwrap_err(),
                AppError::Forbidden
            );
            assert_eq!(
                delete_artifact(&pool, &test_rooms(&pool), outsider, id)
                    .await
                    .unwrap_err(),
                AppError::Forbidden
            );
            let detail = get_artifact(
                &pool,
                outsider,
                task_id,
                id,
                &crate::server::clock::tests::at_2030(),
            )
            .await
            .unwrap();
            assert_eq!(detail.content, ArtifactContent::Document("# Spec".into()));
            assert!(!detail.can_edit);
        }
        assert_eq!(listed(&pool, task_id).await[0].name, "Spec");
    }

    #[tokio::test]
    async fn rights_follow_the_current_assignees() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        let id = new_doc(&pool, alice, task_id, "Doc").await;

        let mut input = TaskInput::from(&get_task(&pool, task_id, TODAY).await.unwrap());
        input.assignee_ids = vec![bob];
        update_task(&pool, &test_rooms(&pool), task_id, &input)
            .await
            .unwrap();

        assert_eq!(
            rename_artifact(&pool, alice, id, "no").await.unwrap_err(),
            AppError::Forbidden
        );
        rename_artifact(&pool, bob, id, "yes").await.unwrap();
        assert!(
            !get_artifact(
                &pool,
                alice,
                task_id,
                id,
                &crate::server::clock::tests::at_2030()
            )
            .await
            .unwrap()
            .can_edit
        );
    }

    #[tokio::test]
    async fn names_are_checked() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        for bad in ["", "   ", &"x".repeat(101)] {
            let err = create_artifact(&pool, alice, task_id, ArtifactKind::Document, bad)
                .await
                .unwrap_err();
            assert!(err.for_field(Field::Name).is_some(), "{bad:?}");
        }
        let id = new_doc(&pool, alice, task_id, &"é".repeat(100)).await;
        let err = rename_artifact(&pool, alice, id, " ").await.unwrap_err();
        assert!(err.for_field(Field::Name).is_some());
        rename_artifact(&pool, alice, id, " Renamed ")
            .await
            .unwrap();
        assert_eq!(listed(&pool, task_id).await[0].name, "Renamed");
    }

    #[tokio::test]
    async fn a_task_holds_at_most_twenty_artifacts() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        for i in 0..ARTIFACTS_PER_TASK_MAX {
            new_doc(&pool, alice, task_id, &format!("Doc {i}")).await;
        }
        let err = create_artifact(&pool, alice, task_id, ArtifactKind::Document, "One more")
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Name).is_some());
        assert_eq!(listed(&pool, task_id).await.len(), 20);

        // Another task has its own allowance.
        let other = test_task(&pool, alice, &[alice]).await;
        new_doc(&pool, alice, other, "Fine").await;
    }

    /// Two assignees creating at once on a real (WAL) database: every create succeeds
    /// or meets the limit, never an internal error, and the limit holds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_creates_meet_the_limit_not_an_error() {
        let db = TestFileDb::new().await;
        let pool = db.pool.clone();
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[alice]).await;
        let creates = (0..ARTIFACTS_PER_TASK_MAX + 10).map(|i| {
            let pool = pool.clone();
            tokio::spawn(async move {
                create_artifact(
                    &pool,
                    alice,
                    task_id,
                    ArtifactKind::Document,
                    &format!("D{i}"),
                )
                .await
            })
        });
        let mut created = 0;
        for create in creates.collect::<Vec<_>>() {
            match create.await.unwrap() {
                Ok(_) => created += 1,
                Err(err) => assert!(err.for_field(Field::Name).is_some(), "{err:?}"),
            }
        }
        assert_eq!(created, ARTIFACTS_PER_TASK_MAX);
        assert_eq!(listed(&pool, task_id).await.len(), ARTIFACTS_PER_TASK_MAX);
        db.remove().await;
    }

    #[tokio::test]
    async fn renaming_does_not_change_the_last_change() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let task_id = test_task(&pool, alice, &[alice, bob]).await;
        let id = new_doc(&pool, alice, task_id, "Doc").await;
        sqlx::query("UPDATE artifact SET changed_at = '2029-01-01T00:00:00Z' WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();

        rename_artifact(&pool, bob, id, "Renamed").await.unwrap();
        let row = &listed(&pool, task_id).await[0];
        assert_eq!(row.changed_by.username, "alice");
        assert_eq!(row.changed_at, "2029-01-01T00:00:00Z");
    }

    #[tokio::test]
    async fn assignees_delete_artifacts() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let task_id = test_task(&pool, alice, &[alice, bob]).await;
        let id = new_doc(&pool, alice, task_id, "Doc").await;

        delete_artifact(&pool, &test_rooms(&pool), bob, id)
            .await
            .unwrap();
        assert!(listed(&pool, task_id).await.is_empty());
        assert_eq!(
            delete_artifact(&pool, &test_rooms(&pool), bob, id)
                .await
                .unwrap_err(),
            AppError::NotFound
        );
        assert_eq!(
            get_artifact(
                &pool,
                bob,
                task_id,
                id,
                &crate::server::clock::tests::at_2030()
            )
            .await
            .unwrap_err(),
            AppError::NotFound
        );
    }

    #[tokio::test]
    async fn an_artifact_is_only_found_under_its_own_task() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let one = test_task(&pool, alice, &[alice]).await;
        let two = test_task(&pool, alice, &[alice]).await;
        let id = new_doc(&pool, alice, one, "Doc").await;
        assert_eq!(
            get_artifact(
                &pool,
                alice,
                two,
                id,
                &crate::server::clock::tests::at_2030()
            )
            .await
            .unwrap_err(),
            AppError::NotFound
        );
        assert_eq!(
            list_artifacts(&pool, alice, 999, &crate::server::clock::tests::at_2030())
                .await
                .unwrap_err(),
            AppError::NotFound
        );
        assert_eq!(
            create_artifact(&pool, alice, 999, ArtifactKind::Document, "X")
                .await
                .unwrap_err(),
            AppError::NotFound
        );
    }

    #[tokio::test]
    async fn artifacts_go_with_their_task_and_are_counted() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let with = test_task(&pool, alice, &[alice]).await;
        let without = test_task(&pool, alice, &[alice]).await;
        new_doc(&pool, alice, with, "One").await;
        new_doc(&pool, alice, with, "Two").await;

        let counts: Vec<(i64, usize)> = list_tasks(&pool, TODAY)
            .await
            .unwrap()
            .iter()
            .map(|t| (t.id, t.artifact_count))
            .collect();
        assert!(counts.contains(&(with, 2)));
        assert!(counts.contains(&(without, 0)));
        assert_eq!(
            get_task(&pool, with, TODAY).await.unwrap().artifact_count,
            2
        );

        delete_task(&pool, &test_rooms(&pool), alice, with)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artifact")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }
}
