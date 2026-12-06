//! Task services.

use crate::shared::Field;
use std::collections::HashMap;

use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use super::internal;
use super::rooms::Rooms;
use super::rows::MemberRow;
use crate::shared::task::is_overdue;
use crate::shared::{
    AppError, AssigneeFilter, Member, Priority, SortBy, Status, TaskDetail, TaskInput, TaskQuery,
    TaskSummary, validation,
};

fn parse_priority(id: i64, value: &str) -> Result<Priority, AppError> {
    Priority::parse(value)
        .ok_or_else(|| internal(format!("task {id} has unknown priority {value:?}")))
}

fn parse_status(id: i64, value: &str) -> Result<Status, AppError> {
    Status::parse(value).ok_or_else(|| internal(format!("task {id} has unknown status {value:?}")))
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: i64,
    name: String,
    priority: String,
    status: String,
    due_date: Option<String>,
}

/// Every task, newest first. `today` decides which are Overdue.
pub async fn list_tasks(pool: &SqlitePool, today: &str) -> Result<Vec<TaskSummary>, AppError> {
    list_tasks_in(&mut *pool.acquire().await.map_err(internal)?, today).await
}

/// `list_tasks` on one connection, such as a transaction's.
pub async fn list_tasks_in(
    conn: &mut SqliteConnection,
    today: &str,
) -> Result<Vec<TaskSummary>, AppError> {
    let rows: Vec<SummaryRow> = sqlx::query_as(
        "SELECT id, name, priority, status, due_date FROM task ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;
    let mut assignees = all_assignees(&mut *conn).await?;
    let artifact_counts: HashMap<i64, i64> =
        sqlx::query_as("SELECT task_id, COUNT(*) FROM artifact GROUP BY task_id")
            .fetch_all(&mut *conn)
            .await
            .map_err(internal)?
            .into_iter()
            .collect();
    rows.into_iter()
        .map(|row| {
            let id = row.id;
            let status = parse_status(id, &row.status)?;
            Ok(TaskSummary {
                id,
                name: row.name,
                priority: parse_priority(id, &row.priority)?,
                overdue: is_overdue(row.due_date.as_deref(), status, today),
                status,
                due_date: row.due_date,
                assignees: assignees.remove(&id).unwrap_or_default(),
                artifact_count: artifact_counts.get(&id).copied().unwrap_or(0) as usize,
            })
        })
        .collect()
}

/// The list with `query`'s filters and sort applied. `me` is the signed-in member,
/// for the "assigned to me" filter.
pub async fn query_tasks(
    pool: &SqlitePool,
    today: &str,
    query: &TaskQuery,
    me: i64,
) -> Result<Vec<TaskSummary>, AppError> {
    // Small boards: filter and sort the newest-first list in memory.
    let mut tasks = list_tasks(pool, today).await?;
    let assignee_id = query.assignee.map(|a| match a {
        AssigneeFilter::Me => me,
        AssigneeFilter::Member(id) => id,
    });
    tasks.retain(|task| {
        (query.statuses.is_empty() || query.statuses.contains(&task.status))
            && assignee_id.is_none_or(|id| task.assignees.iter().any(|m| m.id == id))
    });
    // Stable sorts keep newest-first among equals.
    match query.sort {
        SortBy::Created => {}
        SortBy::DueDate => tasks.sort_by(|a, b| match (&a.due_date, &b.due_date) {
            (Some(x), Some(y)) => x.cmp(y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }),
        SortBy::Priority => tasks.sort_by_key(|t| std::cmp::Reverse(t.priority)),
    }
    Ok(tasks)
}

#[derive(sqlx::FromRow)]
struct AssigneeRow {
    task_id: i64,
    #[sqlx(flatten)]
    member: MemberRow,
}

/// Assignees of every task, by task id, each list ordered by username.
async fn all_assignees(db: impl SqliteExecutor<'_>) -> Result<HashMap<i64, Vec<Member>>, AppError> {
    let rows: Vec<AssigneeRow> = sqlx::query_as(
        "SELECT ta.task_id, m.id AS member_id, m.username, m.email, m.avatar
         FROM task_assignee ta JOIN member m ON m.id = ta.member_id
         ORDER BY m.username COLLATE NOCASE",
    )
    .fetch_all(db)
    .await
    .map_err(internal)?;
    let mut by_task: HashMap<i64, Vec<Member>> = HashMap::new();
    for row in rows {
        by_task
            .entry(row.task_id)
            .or_default()
            .push(row.member.into());
    }
    Ok(by_task)
}

async fn task_assignees(
    db: impl SqliteExecutor<'_>,
    task_id: i64,
) -> Result<Vec<Member>, AppError> {
    let rows: Vec<AssigneeRow> = sqlx::query_as(
        "SELECT ta.task_id, m.id AS member_id, m.username, m.email, m.avatar
         FROM task_assignee ta JOIN member m ON m.id = ta.member_id
         WHERE ta.task_id = ?
         ORDER BY m.username COLLATE NOCASE",
    )
    .bind(task_id)
    .fetch_all(db)
    .await
    .map_err(internal)?;
    Ok(rows.into_iter().map(|row| row.member.into()).collect())
}

/// Replace a task's assignees. Every id must be a member.
async fn set_assignees(
    conn: &mut SqliteConnection,
    task_id: i64,
    member_ids: &[i64],
) -> Result<(), AppError> {
    for &member_id in member_ids {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM member WHERE id = ?)")
            .bind(member_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(internal)?;
        if !exists {
            return Err(AppError::validation(
                Field::Assignees,
                "One of the assignees is not a member.",
            ));
        }
    }
    sqlx::query("DELETE FROM task_assignee WHERE task_id = ?")
        .bind(task_id)
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
    for &member_id in member_ids {
        sqlx::query("INSERT INTO task_assignee (task_id, member_id) VALUES (?, ?)")
            .bind(task_id)
            .bind(member_id)
            .execute(&mut *conn)
            .await
            .map_err(internal)?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct DetailRow {
    id: i64,
    name: String,
    description: String,
    priority: String,
    status: String,
    due_date: Option<String>,
    created_at: String,
    #[sqlx(flatten)]
    creator: MemberRow,
}

/// One task with its creator, or `NotFound`.
pub async fn get_task(pool: &SqlitePool, id: i64, today: &str) -> Result<TaskDetail, AppError> {
    get_task_in(&mut *pool.acquire().await.map_err(internal)?, id, today).await
}

/// `get_task` on one connection, such as a transaction's.
pub async fn get_task_in(
    conn: &mut SqliteConnection,
    id: i64,
    today: &str,
) -> Result<TaskDetail, AppError> {
    let row: Option<DetailRow> = sqlx::query_as(
        "SELECT t.id, t.name, t.description, t.priority, t.status, t.due_date, t.created_at,
                m.id AS member_id, m.username, m.email, m.avatar
         FROM task t JOIN member m ON m.id = t.creator_id
         WHERE t.id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(internal)?;
    let row = row.ok_or(AppError::NotFound)?;
    let id = row.id;
    let status = parse_status(id, &row.status)?;
    let assignees = task_assignees(&mut *conn, id).await?;
    let artifact_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artifact WHERE task_id = ?")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(internal)?;
    Ok(TaskDetail {
        id,
        name: row.name,
        description: row.description,
        priority: parse_priority(id, &row.priority)?,
        overdue: is_overdue(row.due_date.as_deref(), status, today),
        status,
        due_date: row.due_date,
        assignees,
        creator: row.creator.into(),
        created_at: row.created_at,
        artifact_count: artifact_count as usize,
    })
}

/// Checked, trimmed input ready to store.
struct ValidTask {
    name: String,
    description: String,
    priority: Priority,
    status: Status,
    due_date: Option<String>,
    assignee_ids: Vec<i64>,
}

fn validate(input: &TaskInput) -> Result<ValidTask, AppError> {
    Ok(ValidTask {
        name: validation::task_name(&input.name)?,
        description: validation::task_description(&input.description)?,
        priority: input.priority,
        status: input.status,
        due_date: validation::due_date(input.due_date.as_deref())?,
        assignee_ids: {
            let mut ids = input.assignee_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            ids
        },
    })
}

/// Create a task as `creator_id`. Returns its permanent number.
pub async fn create_task(
    pool: &SqlitePool,
    creator_id: i64,
    input: &TaskInput,
) -> Result<i64, AppError> {
    let task = validate(input)?;
    let mut tx = pool.begin().await.map_err(internal)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO task (name, description, priority, status, due_date, creator_id)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(task.name)
    .bind(task.description)
    .bind(task.priority.as_str())
    .bind(task.status.as_str())
    .bind(task.due_date)
    .bind(creator_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    set_assignees(&mut tx, id, &task.assignee_ids).await?;
    tx.commit().await.map_err(internal)?;
    Ok(id)
}

/// Replace a task's fields. Any member may edit any task. Open artifact pages of the
/// task switch between editable and read-only as the assignees change.
pub async fn update_task(
    pool: &SqlitePool,
    rooms: &Rooms,
    id: i64,
    input: &TaskInput,
) -> Result<(), AppError> {
    let task = validate(input)?;
    let mut tx = pool.begin().await.map_err(internal)?;
    let result = sqlx::query(
        "UPDATE task
         SET name = ?, description = ?, priority = ?, status = ?, due_date = ?,
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(task.name)
    .bind(task.description)
    .bind(task.priority.as_str())
    .bind(task.status.as_str())
    .bind(task.due_date)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    set_assignees(&mut tx, id, &task.assignee_ids).await?;
    tx.commit().await.map_err(internal)?;
    rooms.assignees_changed(id).await
}

/// Delete a task and everything attached to it, closing its artifacts' open rooms.
/// Only its creator may.
pub async fn delete_task(
    pool: &SqlitePool,
    rooms: &Rooms,
    actor_id: i64,
    id: i64,
) -> Result<(), AppError> {
    let creator_id: Option<i64> = sqlx::query_scalar("SELECT creator_id FROM task WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(internal)?;
    match creator_id {
        None => Err(AppError::NotFound),
        Some(creator_id) if creator_id != actor_id => Err(AppError::Forbidden),
        Some(_) => {
            // Assignees, comments and artifacts go with it through ON DELETE CASCADE.
            sqlx::query("DELETE FROM task WHERE id = ? AND creator_id = ?")
                .bind(id)
                .bind(actor_id)
                .execute(pool)
                .await
                .map_err(internal)?;
            rooms.task_deleted(id).await;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::test_support::{test_member, test_pool, test_rooms};

    const TODAY: &str = "2026-03-10";

    fn named(name: &str) -> TaskInput {
        TaskInput {
            name: name.into(),
            ..TaskInput::default()
        }
    }

    #[tokio::test]
    async fn a_new_task_starts_as_new_with_low_priority() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let id = create_task(
            &pool,
            alice,
            &TaskInput {
                name: "  Write the spec ".into(),
                description: " Details ".into(),
                ..TaskInput::default()
            },
        )
        .await
        .unwrap();
        let task = get_task(&pool, id, TODAY).await.unwrap();
        assert_eq!(task.name, "Write the spec");
        assert_eq!(task.description, "Details");
        assert_eq!(task.priority, Priority::Low);
        assert_eq!(task.status, Status::New);
        assert_eq!(task.due_date, None);
        assert!(!task.overdue);
        assert_eq!(task.creator.id, alice);
        assert_eq!(task.creator.username, "alice");
        assert_eq!(task.created_at.len(), "2026-01-01T00:00:00Z".len());
    }

    #[tokio::test]
    async fn priority_status_and_due_date_can_be_set_when_creating() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let id = create_task(
            &pool,
            alice,
            &TaskInput {
                name: "Urgent".into(),
                description: String::new(),
                priority: Priority::High,
                status: Status::InProgress,
                due_date: Some("2026-03-20".into()),
                assignee_ids: Vec::new(),
            },
        )
        .await
        .unwrap();
        let task = get_task(&pool, id, TODAY).await.unwrap();
        assert_eq!(task.priority, Priority::High);
        assert_eq!(task.status, Status::InProgress);
        assert_eq!(task.due_date.as_deref(), Some("2026-03-20"));
    }

    #[tokio::test]
    async fn any_member_can_edit_any_task() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let _bob = test_member(&pool, "bob").await;
        let id = create_task(&pool, alice, &named("Draft")).await.unwrap();

        // The server function checks only that someone is signed in; editing is open to all.
        let edited = TaskInput {
            name: "Final".into(),
            description: "Now with details".into(),
            priority: Priority::Medium,
            status: Status::Pending,
            due_date: Some("2026-04-01".into()),
            assignee_ids: Vec::new(),
        };
        update_task(&pool, &test_rooms(&pool), id, &edited)
            .await
            .unwrap();
        let task = get_task(&pool, id, TODAY).await.unwrap();
        assert_eq!(TaskInput::from(&task), edited);
        assert_eq!(
            task.creator.id, alice,
            "editing does not change the creator"
        );

        // Clearing the due date.
        update_task(
            &pool,
            &test_rooms(&pool),
            id,
            &TaskInput {
                due_date: Some(String::new()),
                ..edited.clone()
            },
        )
        .await
        .unwrap();
        assert_eq!(get_task(&pool, id, TODAY).await.unwrap().due_date, None);
    }

    #[tokio::test]
    async fn status_can_change_from_any_value_to_any_other() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let id = create_task(&pool, alice, &named("Loop")).await.unwrap();
        for from in Status::ALL {
            for to in Status::ALL {
                for status in [from, to] {
                    let input = TaskInput {
                        status,
                        ..named("Loop")
                    };
                    update_task(&pool, &test_rooms(&pool), id, &input)
                        .await
                        .unwrap();
                    assert_eq!(get_task(&pool, id, TODAY).await.unwrap().status, status);
                }
            }
        }
    }

    #[tokio::test]
    async fn editing_checks_input_and_missing_tasks() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let id = create_task(&pool, alice, &named("Keep me")).await.unwrap();

        let err = update_task(&pool, &test_rooms(&pool), id, &named(" "))
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Name).is_some());
        let bad_date = TaskInput {
            due_date: Some("2026-02-30".into()),
            ..named("x")
        };
        let err = update_task(&pool, &test_rooms(&pool), id, &bad_date)
            .await
            .unwrap_err();
        assert!(err.for_field(Field::DueDate).is_some());
        assert_eq!(get_task(&pool, id, TODAY).await.unwrap().name, "Keep me");

        assert_eq!(
            update_task(&pool, &test_rooms(&pool), 999, &named("x"))
                .await
                .unwrap_err(),
            AppError::NotFound
        );
    }

    #[tokio::test]
    async fn overdue_starts_at_midnight_in_the_server_zone() {
        use crate::server::clock::day;
        use jiff::ZonedDateTime;
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let input = TaskInput {
            name: "due on the 5th".into(),
            due_date: Some("2026-12-05".into()),
            ..TaskInput::default()
        };
        let id = create_task(&pool, alice, &input).await.unwrap();
        let kyiv =
            |local: &str| -> ZonedDateTime { format!("{local}[Europe/Kyiv]").parse().unwrap() };
        // 23:59 in Kyiv on the 5th: still due today, though UTC is long past 21:00.
        let before = day(&kyiv("2026-12-05T23:59:00"));
        assert!(!get_task(&pool, id, &before).await.unwrap().overdue);
        // 00:30 in Kyiv on the 6th is 22:30 UTC on the 5th: overdue in Kyiv already.
        let after = kyiv("2026-12-06T00:30:00");
        assert_eq!(crate::server::clock::stamp(&after), "2026-12-05T22:30:00Z");
        assert!(get_task(&pool, id, &day(&after)).await.unwrap().overdue);
        assert!(list_tasks(&pool, &day(&after)).await.unwrap()[0].overdue);
    }

    #[tokio::test]
    async fn overdue_is_worked_out_from_today() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let due = |name: &str, status: Status, day: Option<&str>| TaskInput {
            name: name.into(),
            status,
            due_date: day.map(String::from),
            ..TaskInput::default()
        };
        for input in [
            due("late", Status::New, Some("2026-03-09")),
            due("late but done", Status::Complete, Some("2026-03-01")),
            due("due today", Status::InProgress, Some(TODAY)),
            due("future", Status::Pending, Some("2026-03-11")),
            due("no date", Status::New, None),
        ] {
            create_task(&pool, alice, &input).await.unwrap();
        }
        let overdue: Vec<String> = list_tasks(&pool, TODAY)
            .await
            .unwrap()
            .into_iter()
            .filter(|t| t.overdue)
            .map(|t| t.name)
            .collect();
        assert_eq!(overdue, ["late"]);
        // The same task is not overdue on an earlier day.
        assert!(
            list_tasks(&pool, "2026-03-01")
                .await
                .unwrap()
                .iter()
                .all(|t| !t.overdue)
        );
    }

    #[tokio::test]
    async fn the_list_is_newest_first_and_numbers_never_change() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let first = create_task(&pool, alice, &named("first")).await.unwrap();
        let second = create_task(&pool, alice, &named("second")).await.unwrap();
        let third = create_task(&pool, alice, &named("third")).await.unwrap();
        assert!(first < second && second < third);

        let names: Vec<String> = list_tasks(&pool, TODAY)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, ["third", "second", "first"]);

        // A removed number is never handed out again.
        sqlx::query("DELETE FROM task WHERE id = ?")
            .bind(third)
            .execute(&pool)
            .await
            .unwrap();
        let fourth = create_task(&pool, alice, &named("fourth")).await.unwrap();
        assert!(fourth > third);
    }

    #[tokio::test]
    async fn names_and_descriptions_are_checked() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let err = create_task(&pool, alice, &named("  ")).await.unwrap_err();
        assert!(err.for_field(Field::Name).is_some());
        let err = create_task(&pool, alice, &named(&"n".repeat(201)))
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Name).is_some());
        let long_description = TaskInput {
            description: "d".repeat(5_001),
            ..named("ok")
        };
        let err = create_task(&pool, alice, &long_description)
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Description).is_some());
        assert!(list_tasks(&pool, TODAY).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn assignees_can_be_set_changed_and_cleared() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let carol = test_member(&pool, "carol").await;
        let usernames = |task: &TaskDetail| -> Vec<String> {
            task.assignees.iter().map(|m| m.username.clone()).collect()
        };

        // Set on create (duplicates ignored), shown ordered by username.
        let input = TaskInput {
            assignee_ids: vec![carol, alice, carol],
            ..named("Pair up")
        };
        let id = create_task(&pool, alice, &input).await.unwrap();
        let task = get_task(&pool, id, TODAY).await.unwrap();
        assert_eq!(usernames(&task), ["alice", "carol"]);
        let listed = list_tasks(&pool, TODAY).await.unwrap();
        assert_eq!(listed[0].assignees, task.assignees);

        // Changed on edit.
        let changed = TaskInput {
            assignee_ids: vec![bob],
            ..TaskInput::from(&task)
        };
        update_task(&pool, &test_rooms(&pool), id, &changed)
            .await
            .unwrap();
        assert_eq!(
            usernames(&get_task(&pool, id, TODAY).await.unwrap()),
            ["bob"]
        );

        // Cleared.
        let cleared = TaskInput {
            assignee_ids: vec![],
            ..changed
        };
        update_task(&pool, &test_rooms(&pool), id, &cleared)
            .await
            .unwrap();
        assert!(
            get_task(&pool, id, TODAY)
                .await
                .unwrap()
                .assignees
                .is_empty()
        );
        assert!(
            list_tasks(&pool, TODAY).await.unwrap()[0]
                .assignees
                .is_empty()
        );
    }

    #[tokio::test]
    async fn assignees_must_be_members() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let unknown = TaskInput {
            assignee_ids: vec![alice, 999],
            ..named("Ghost")
        };
        let err = create_task(&pool, alice, &unknown).await.unwrap_err();
        assert!(err.for_field(Field::Assignees).is_some());
        assert!(
            list_tasks(&pool, TODAY).await.unwrap().is_empty(),
            "nothing created"
        );

        let id = create_task(
            &pool,
            alice,
            &TaskInput {
                assignee_ids: vec![alice],
                ..named("Real")
            },
        )
        .await
        .unwrap();
        let err = update_task(&pool, &test_rooms(&pool), id, &unknown)
            .await
            .unwrap_err();
        assert!(err.for_field(Field::Assignees).is_some());
        let task = get_task(&pool, id, TODAY).await.unwrap();
        assert_eq!(task.name, "Real", "a failed edit changes nothing");
        assert_eq!(task.assignees.len(), 1);
    }

    #[tokio::test]
    async fn the_creator_can_delete_a_task() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let keep = create_task(&pool, alice, &named("Keep")).await.unwrap();
        let id = create_task(
            &pool,
            alice,
            &TaskInput {
                assignee_ids: vec![alice, bob],
                ..named("Mistake")
            },
        )
        .await
        .unwrap();

        delete_task(&pool, &test_rooms(&pool), alice, id)
            .await
            .unwrap();

        assert_eq!(
            get_task(&pool, id, TODAY).await.unwrap_err(),
            AppError::NotFound
        );
        let ids: Vec<i64> = list_tasks(&pool, TODAY)
            .await
            .unwrap()
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, [keep]);
        let leftover: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM task_assignee WHERE task_id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(leftover, 0, "assignees are removed with the task");
    }

    #[tokio::test]
    async fn other_members_cannot_delete_a_task() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let id = create_task(
            &pool,
            alice,
            &TaskInput {
                assignee_ids: vec![bob],
                ..named("Alice's")
            },
        )
        .await
        .unwrap();

        // Even an assignee is refused: only the creator may delete.
        assert_eq!(
            delete_task(&pool, &test_rooms(&pool), bob, id)
                .await
                .unwrap_err(),
            AppError::Forbidden
        );
        assert_eq!(get_task(&pool, id, TODAY).await.unwrap().name, "Alice's");
    }

    #[tokio::test]
    async fn deleting_a_missing_task_is_not_found() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        assert_eq!(
            delete_task(&pool, &test_rooms(&pool), alice, 404)
                .await
                .unwrap_err(),
            AppError::NotFound
        );
        let id = create_task(&pool, alice, &named("Once")).await.unwrap();
        delete_task(&pool, &test_rooms(&pool), alice, id)
            .await
            .unwrap();
        assert_eq!(
            delete_task(&pool, &test_rooms(&pool), alice, id)
                .await
                .unwrap_err(),
            AppError::NotFound
        );
    }

    /// Creates the fixtures for the filter tests; returns (alice, bob).
    async fn filter_fixture(pool: &SqlitePool) -> (i64, i64) {
        let alice = test_member(pool, "alice").await;
        let bob = test_member(pool, "bob").await;
        let task =
            |name: &str, priority, status, due: Option<&str>, assignees: Vec<i64>| TaskInput {
                name: name.into(),
                priority,
                status,
                due_date: due.map(String::from),
                assignee_ids: assignees,
                ..TaskInput::default()
            };
        // Created in this order, so newest first is e, d, c, b, a.
        for input in [
            task(
                "a",
                Priority::Low,
                Status::New,
                Some("2026-05-01"),
                vec![alice],
            ),
            task("b", Priority::High, Status::InProgress, None, vec![bob]),
            task(
                "c",
                Priority::Medium,
                Status::Complete,
                Some("2026-04-01"),
                vec![alice, bob],
            ),
            task("d", Priority::High, Status::New, Some("2026-06-01"), vec![]),
            task("e", Priority::Low, Status::Pending, None, vec![alice]),
        ] {
            create_task(pool, alice, &input).await.unwrap();
        }
        (alice, bob)
    }

    async fn names(pool: &SqlitePool, query: TaskQuery, me: i64) -> Vec<String> {
        query_tasks(pool, TODAY, &query, me)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect()
    }

    #[tokio::test]
    async fn filter_by_status() {
        let pool = test_pool().await;
        let (alice, _) = filter_fixture(&pool).await;
        let only = |statuses: Vec<Status>| TaskQuery {
            statuses,
            ..TaskQuery::default()
        };
        assert_eq!(
            names(&pool, TaskQuery::default(), alice).await,
            ["e", "d", "c", "b", "a"]
        );
        assert_eq!(
            names(&pool, only(vec![Status::New]), alice).await,
            ["d", "a"]
        );
        assert_eq!(
            names(
                &pool,
                only(vec![Status::InProgress, Status::Complete]),
                alice
            )
            .await,
            ["c", "b"]
        );
    }

    #[tokio::test]
    async fn filter_by_assignee_including_me() {
        let pool = test_pool().await;
        let (alice, bob) = filter_fixture(&pool).await;
        let assigned = |assignee| TaskQuery {
            assignee: Some(assignee),
            ..TaskQuery::default()
        };
        assert_eq!(
            names(&pool, assigned(AssigneeFilter::Member(bob)), alice).await,
            ["c", "b"]
        );
        assert_eq!(
            names(&pool, assigned(AssigneeFilter::Me), alice).await,
            ["e", "c", "a"]
        );
        assert_eq!(
            names(&pool, assigned(AssigneeFilter::Me), bob).await,
            ["c", "b"]
        );
        assert!(
            names(&pool, assigned(AssigneeFilter::Member(999)), alice)
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn sort_by_due_date_and_priority() {
        let pool = test_pool().await;
        let (alice, _) = filter_fixture(&pool).await;
        let sorted = |sort| TaskQuery {
            sort,
            ..TaskQuery::default()
        };
        // Earliest first; no due date last (newest first among them).
        assert_eq!(
            names(&pool, sorted(SortBy::DueDate), alice).await,
            ["c", "a", "d", "e", "b"]
        );
        // High first; newest first within a priority.
        assert_eq!(
            names(&pool, sorted(SortBy::Priority), alice).await,
            ["d", "b", "c", "e", "a"]
        );
    }

    #[tokio::test]
    async fn filters_and_sort_combine() {
        let pool = test_pool().await;
        let (alice, _) = filter_fixture(&pool).await;
        let query = TaskQuery {
            statuses: vec![Status::New, Status::Pending, Status::Complete],
            assignee: Some(AssigneeFilter::Me),
            sort: SortBy::DueDate,
        };
        assert_eq!(names(&pool, query, alice).await, ["c", "a", "e"]);
    }

    #[tokio::test]
    async fn a_missing_task_is_not_found() {
        let pool = test_pool().await;
        assert_eq!(
            get_task(&pool, 42, TODAY).await.unwrap_err(),
            AppError::NotFound
        );
    }
}
