//! Comment services.

use jiff::ZonedDateTime;
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use super::clock;
use super::internal;
use super::rows::MemberRow;
use crate::shared::{AppError, Comment, validation};

#[derive(sqlx::FromRow)]
struct CommentRow {
    id: i64,
    task_id: i64,
    body: String,
    created_at: String,
    #[sqlx(flatten)]
    author: MemberRow,
}

fn comment(row: CommentRow, now: &ZonedDateTime) -> Comment {
    Comment {
        id: row.id,
        task_id: row.task_id,
        author: row.author.into(),
        body: row.body,
        posted_ago: clock::ago(&row.created_at, now),
        created_at: row.created_at,
    }
}

macro_rules! select_comments {
    ($where:literal) => {
        concat!(
            "SELECT c.id, c.task_id, c.body, c.created_at,
                    m.id AS member_id, m.username, m.email, m.avatar
             FROM comment c JOIN member m ON m.id = c.author_id ",
            $where
        )
    };
}

async fn task_exists(db: impl SqliteExecutor<'_>, task_id: i64) -> Result<bool, AppError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task WHERE id = ?)")
        .bind(task_id)
        .fetch_one(db)
        .await
        .map_err(internal)
}

/// A task's comments, oldest first. `NotFound` if the task doesn't exist.
pub async fn list_comments(
    pool: &SqlitePool,
    task_id: i64,
    now: &ZonedDateTime,
) -> Result<Vec<Comment>, AppError> {
    list_comments_in(&mut *pool.acquire().await.map_err(internal)?, task_id, now).await
}

/// `list_comments` on one connection, such as a transaction's.
pub async fn list_comments_in(
    conn: &mut SqliteConnection,
    task_id: i64,
    now: &ZonedDateTime,
) -> Result<Vec<Comment>, AppError> {
    if !task_exists(&mut *conn, task_id).await? {
        return Err(AppError::NotFound);
    }
    let rows: Vec<CommentRow> = sqlx::query_as(select_comments!(
        "WHERE c.task_id = ? ORDER BY c.created_at, c.id"
    ))
    .bind(task_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;
    Ok(rows.into_iter().map(|row| comment(row, now)).collect())
}

/// Post a comment on a task as `author_id`. Any member may comment.
pub async fn add_comment(
    pool: &SqlitePool,
    author_id: i64,
    task_id: i64,
    body: &str,
    now: &ZonedDateTime,
) -> Result<Comment, AppError> {
    let body = validation::comment_body(body)?;
    if !task_exists(pool, task_id).await? {
        return Err(AppError::NotFound);
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO comment (task_id, author_id, body) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(task_id)
    .bind(author_id)
    .bind(body)
    .fetch_one(pool)
    .await
    .map_err(internal)?;
    let row: CommentRow = sqlx::query_as(select_comments!("WHERE c.id = ?"))
        .bind(id)
        .fetch_one(pool)
        .await
        .map_err(internal)?;
    Ok(comment(row, now))
}

/// Delete a comment. Only its author may. Comments can't be edited.
pub async fn delete_comment(pool: &SqlitePool, actor_id: i64, id: i64) -> Result<(), AppError> {
    let author_id: Option<i64> = sqlx::query_scalar("SELECT author_id FROM comment WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(internal)?;
    match author_id {
        None => Err(AppError::NotFound),
        Some(author_id) if author_id != actor_id => Err(AppError::Forbidden),
        Some(_) => {
            sqlx::query("DELETE FROM comment WHERE id = ? AND author_id = ?")
                .bind(id)
                .bind(actor_id)
                .execute(pool)
                .await
                .map_err(internal)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tasks::delete_task;
    use crate::server::test_support::{test_member, test_pool, test_rooms, test_task};
    use crate::shared::Field;

    #[tokio::test]
    async fn comments_are_listed_oldest_first_with_their_authors() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let task_id = test_task(&pool, alice, &[]).await;

        let first = add_comment(
            &pool,
            bob,
            task_id,
            "  Question?  ",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        assert_eq!(first.body, "Question?");
        assert_eq!(first.author.username, "bob");
        add_comment(
            &pool,
            alice,
            task_id,
            "Answer.",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        add_comment(
            &pool,
            bob,
            task_id,
            "Thanks",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();

        let comments = list_comments(&pool, task_id, &crate::server::clock::tests::at_2030())
            .await
            .unwrap();
        let lines: Vec<(String, String)> = comments
            .iter()
            .map(|c| (c.author.username.clone(), c.body.clone()))
            .collect();
        assert_eq!(
            lines,
            [
                ("bob".to_string(), "Question?".to_string()),
                ("alice".to_string(), "Answer.".to_string()),
                ("bob".to_string(), "Thanks".to_string()),
            ]
        );
        assert_eq!(comments[0], first);
        assert!(!first.posted_ago.is_empty());
    }

    #[tokio::test]
    async fn comment_text_is_checked() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task_id = test_task(&pool, alice, &[]).await;
        for bad in ["", "   \n "] {
            let err = add_comment(
                &pool,
                alice,
                task_id,
                bad,
                &crate::server::clock::tests::at_2030(),
            )
            .await
            .unwrap_err();
            assert!(err.for_field(Field::Body).is_some());
        }
        assert!(
            add_comment(
                &pool,
                alice,
                task_id,
                &"é".repeat(2_000),
                &crate::server::clock::tests::at_2030()
            )
            .await
            .is_ok()
        );
        let err = add_comment(
            &pool,
            alice,
            task_id,
            &"é".repeat(2_001),
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap_err();
        assert!(err.for_field(Field::Body).is_some());
        assert_eq!(
            list_comments(&pool, task_id, &crate::server::clock::tests::at_2030())
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn only_the_author_can_delete_a_comment() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        // Even the task's creator can't delete someone else's comment.
        let task_id = test_task(&pool, alice, &[]).await;
        let bobs = add_comment(
            &pool,
            bob,
            task_id,
            "Mine",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();

        assert_eq!(
            delete_comment(&pool, alice, bobs.id).await.unwrap_err(),
            AppError::Forbidden
        );
        assert_eq!(
            list_comments(&pool, task_id, &crate::server::clock::tests::at_2030())
                .await
                .unwrap()
                .len(),
            1
        );

        delete_comment(&pool, bob, bobs.id).await.unwrap();
        assert!(
            list_comments(&pool, task_id, &crate::server::clock::tests::at_2030())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            delete_comment(&pool, bob, bobs.id).await.unwrap_err(),
            AppError::NotFound
        );
    }

    #[tokio::test]
    async fn comments_go_with_their_task() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let task_id = test_task(&pool, alice, &[]).await;
        add_comment(
            &pool,
            bob,
            task_id,
            "One",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();
        add_comment(
            &pool,
            alice,
            task_id,
            "Two",
            &crate::server::clock::tests::at_2030(),
        )
        .await
        .unwrap();

        delete_task(&pool, &test_rooms(&pool), alice, task_id)
            .await
            .unwrap();

        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comment")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
        assert_eq!(
            list_comments(&pool, task_id, &crate::server::clock::tests::at_2030())
                .await
                .unwrap_err(),
            AppError::NotFound
        );
    }

    #[tokio::test]
    async fn commenting_on_a_missing_task_is_not_found() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        assert_eq!(
            add_comment(
                &pool,
                alice,
                77,
                "Hello?",
                &crate::server::clock::tests::at_2030()
            )
            .await
            .unwrap_err(),
            AppError::NotFound
        );
    }
}
