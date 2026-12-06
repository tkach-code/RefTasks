//! Export: every task, its comments and its artifacts as readable files in one zip, for
//! any signed-in member. It is a snapshot to read, not a backup to restore from.
//!
//! ```text
//! task-board-export/
//!   index.md                  every task in one table
//!   0005-Fix login/
//!     task.md                 fields, description, artifacts and comments
//!     artifacts/
//!       Notes.md              Documents as markdown
//!       Flow.png              Drawings as PNG
//! ```
//!
//! Members appear by username only; emails stay out. Times are shown in the export's
//! time zone (the server's, which `TZ` sets).

use std::collections::HashSet;
use std::io::{Cursor, Write};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use jiff::ZonedDateTime;
use jiff::tz::TimeZone;
use sqlx::SqlitePool;
use tokio::sync::Semaphore;
use tower_sessions::Session;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::downloads::{Download, artifact_file, blocking, file_response, safe_stem};
use super::{AppState, artifacts, auth, comments, internal, tasks};
use crate::shared::{AppError, ArtifactSummary, Comment, TaskDetail};

/// The folder everything sits in, and the zip's name after the timestamp.
const ROOT: &str = "task-board-export";
/// The longest a task folder's name gets after its number.
const FOLDER_NAME_MAX: usize = 60;

/// One export at a time: each renders every Drawing, so a second waits for the first
/// rather than doubling the work.
static EXPORTS: Semaphore = Semaphore::const_new(1);

/// The zip of everything, as it was last saved, named with the time `at` as a prefix.
/// Times inside are shown in `at`'s time zone. PNGs and the zip are made off the async
/// runtime.
pub async fn export_zip(pool: &SqlitePool, at: &ZonedDateTime) -> Result<Download, AppError> {
    let _turn = EXPORTS.acquire().await.map_err(internal)?;
    let zone = at.time_zone().clone();
    let today = crate::server::clock::day(at);

    // Everything is read in one transaction: a consistent snapshot, which changes made
    // meanwhile (WAL lets them go on) don't reach.
    let mut tx = pool.begin().await.map_err(internal)?;
    let mut summaries = tasks::list_tasks_in(&mut tx, &today).await?;
    summaries.sort_by_key(|task| task.id);

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut rows = Vec::new();
    for summary in summaries {
        let task = tasks::get_task_in(&mut tx, summary.id, &today).await?;
        let folder = task_folder(task.id, &task.name);
        let task_comments = comments::list_comments_in(&mut tx, task.id, at).await?;
        let task_artifacts = artifacts::task_artifacts(&mut *tx, task.id, at).await?;

        let mut taken = HashSet::new();
        let mut listed = Vec::new();
        for artifact in task_artifacts {
            let file = artifact_file(&mut *tx, artifact.id).await?;
            let name = unique_name(&file.filename, &mut taken);
            files.push((format!("{ROOT}/{folder}/artifacts/{name}"), file.bytes));
            listed.push((artifact, name));
        }

        let page = task_page(&task, &listed, &task_comments, &zone);
        files.push((format!("{ROOT}/{folder}/task.md"), page.into_bytes()));
        rows.push(IndexRow {
            folder,
            artifacts: listed.len(),
            comments: task_comments.len(),
            task,
        });
    }
    tx.rollback().await.map_err(internal)?;
    files.insert(
        0,
        (
            format!("{ROOT}/index.md"),
            index_page(&rows, at).into_bytes(),
        ),
    );

    let zipped_at = at.clone();
    let bytes = blocking(move || zip_files(&files, &zipped_at)).await?;
    Ok(Download {
        filename: format!("{}{ROOT}.zip", crate::server::clock::file_prefix(at)),
        content_type: "application/zip",
        bytes,
    })
}

/// `GET /api/export`, for any signed-in member. Saves every open room first, so the
/// export has the latest changes.
pub async fn export_route(session: Session, State(state): State<AppState>) -> Response {
    match auth::signed_in_member_id(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    state.rooms.save_all().await;
    file_response(export_zip(&state.pool, &crate::server::clock::now()).await)
}

/// `0005-Fix login`: the number keeps folders in task order and apart.
fn task_folder(id: i64, name: &str) -> String {
    format!("{id:04}-{}", safe_stem(name, "task", FOLDER_NAME_MAX))
}

/// `name`, or `name (2)` and so on when the task already has a file by that name.
fn unique_name(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut candidate = name.to_string();
    let mut n = 2;
    // Compare as Windows and macOS do: "Plan.md" and "plan.md" are the same file there.
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{stem} ({n}).{extension}");
        n += 1;
    }
    candidate
}

struct IndexRow {
    folder: String,
    task: TaskDetail,
    artifacts: usize,
    comments: usize,
}

fn index_page(rows: &[IndexRow], at: &ZonedDateTime) -> String {
    let mut page = String::from("# Task Board export\n\n");
    page += &format!(
        "Exported on {} ({}). Times are in that time zone.\n\n",
        at.strftime("%Y-%m-%d %H:%M"),
        zone_name(at.time_zone()),
    );
    if rows.is_empty() {
        page += "There are no tasks.\n";
        return page;
    }
    page += &format!(
        "{} {}.\n\n",
        rows.len(),
        if rows.len() == 1 { "task" } else { "tasks" }
    );
    page += "| # | Task | Status | Priority | Due date | Assignees | Artifacts | Comments |\n";
    page += "|---|---|---|---|---|---|---|---|\n";
    for row in rows {
        let task = &row.task;
        page += &format!(
            "| {} | [{}](<{}/task.md>) | {} | {} | {} | {} | {} | {} |\n",
            task.id,
            cell(&task.name),
            row.folder,
            task.status.label(),
            task.priority.label(),
            due(task),
            cell(&usernames(task)),
            row.artifacts,
            row.comments,
        );
    }
    page
}

fn task_page(
    task: &TaskDetail,
    artifacts: &[(ArtifactSummary, String)],
    comments: &[Comment],
    zone: &TimeZone,
) -> String {
    let mut page = format!("# #{} {}\n\n", task.id, task.name.trim());
    page += "| | |\n|---|---|\n";
    page += &format!("| Status | {} |\n", task.status.label());
    page += &format!("| Priority | {} |\n", task.priority.label());
    page += &format!("| Due date | {} |\n", due(task));
    page += &format!("| Assignees | {} |\n", cell(&usernames(task)));
    page += &format!(
        "| Created | {} by {} |\n",
        crate::server::clock::local_time(&task.created_at, zone),
        cell(&task.creator.username),
    );

    page += "\n## Description\n\n";
    if task.description.trim().is_empty() {
        page += "_No description._\n";
    } else {
        page += task.description.trim_end();
        page += "\n";
    }

    page += "\n## Artifacts\n\n";
    if artifacts.is_empty() {
        page += "_None._\n";
    }
    for (artifact, file) in artifacts {
        page += &format!(
            "- [{}](<artifacts/{file}>): {}, last changed {} by {}\n",
            artifact.name.trim(),
            artifact.kind.label(),
            crate::server::clock::local_time(&artifact.changed_at, zone),
            artifact.changed_by.username,
        );
    }

    page += &format!("\n## Comments ({})\n", comments.len());
    if comments.is_empty() {
        page += "\n_None._\n";
    }
    for comment in comments {
        page += &format!(
            "\n**{}**, {}\n\n",
            comment.author.username,
            crate::server::clock::local_time(&comment.created_at, zone),
        );
        // Quoted, so a comment's own headings or lists don't break the page.
        for line in comment.body.trim_end().lines() {
            page += if line.is_empty() { ">" } else { "> " };
            page += line;
            page += "\n";
        }
    }
    page
}

fn usernames(task: &TaskDetail) -> String {
    if task.assignees.is_empty() {
        return "Nobody".into();
    }
    task.assignees
        .iter()
        .map(|member| member.username.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn due(task: &TaskDetail) -> String {
    match &task.due_date {
        Some(day) if task.overdue => format!("{day} (overdue)"),
        Some(day) => day.clone(),
        None => "None".into(),
    }
}

/// Text that is safe inside a markdown table cell.
fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|")
}

fn zone_name(zone: &TimeZone) -> String {
    zone.iana_name()
        .unwrap_or("the server's local time")
        .to_string()
}

fn zip_files(files: &[(String, Vec<u8>)], at: &ZonedDateTime) -> Result<Vec<u8>, AppError> {
    let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // Without this the files would say 1980.
    if let Ok(time) = zip::DateTime::from_date_and_time(
        at.year() as u16,
        at.month() as u8,
        at.day() as u8,
        at.hour() as u8,
        at.minute() as u8,
        at.second() as u8,
    ) {
        options = options.last_modified_time(time);
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        zip.start_file(path.as_str(), options).map_err(internal)?;
        zip.write_all(bytes).map_err(internal)?;
    }
    Ok(zip.finish().map_err(internal)?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::server::artifacts::create_artifact;
    use crate::server::comments::add_comment;
    use crate::server::tasks::create_task;
    use crate::server::test_support::{test_member, test_pool, test_task};
    use crate::shared::drawing::{Shape, ShapeKind, insert_shape, shapes_ref};
    use crate::shared::{ArtifactKind, Priority, Status, TaskInput, artifact};
    use yrs::Transact;

    fn at() -> ZonedDateTime {
        "2026-12-05T09:07:03[Europe/Kyiv]".parse().unwrap()
    }

    /// Every file in the zip, by path.
    fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        (0..archive.len())
            .map(|i| {
                let mut file = archive.by_index(i).unwrap();
                let mut content = Vec::new();
                file.read_to_end(&mut content).unwrap();
                (file.name().unwrap().to_string(), content)
            })
            .collect()
    }

    fn text<'a>(files: &'a [(String, Vec<u8>)], path: &str) -> &'a str {
        let (_, bytes) = files
            .iter()
            .find(|(name, _)| name == path)
            .unwrap_or_else(|| panic!("{path} is in the zip"));
        std::str::from_utf8(bytes).unwrap()
    }

    async fn set_content(pool: &SqlitePool, id: i64, content: Vec<u8>) {
        sqlx::query("UPDATE artifact SET content = ? WHERE id = ?")
            .bind(content)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_exports_at_once_both_finish_with_the_same_content() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let task = test_task(&pool, alice, &[alice]).await;
        create_artifact(&pool, alice, task, ArtifactKind::Drawing, "Sketch")
            .await
            .unwrap();

        let at = at();
        let (first, second) = tokio::join!(export_zip(&pool, &at), export_zip(&pool, &at));
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_eq!(unzip(&first.bytes), unzip(&second.bytes));
    }

    #[tokio::test]
    async fn an_empty_board_exports_just_the_index() {
        let pool = test_pool().await;
        let file = export_zip(&pool, &at()).await.unwrap();
        assert_eq!(file.filename, "20261205-090703-task-board-export.zip");
        assert_eq!(file.content_type, "application/zip");
        let files = unzip(&file.bytes);
        assert_eq!(files.len(), 1);
        let index = text(&files, "task-board-export/index.md");
        assert!(index.contains("Exported on 2026-12-05 09:07 (Europe/Kyiv)"));
        assert!(index.contains("There are no tasks."));
    }

    #[tokio::test]
    async fn every_task_its_comments_and_artifacts_are_exported() {
        let pool = test_pool().await;
        let alice = test_member(&pool, "alice").await;
        let bob = test_member(&pool, "bob").await;
        let plan = create_task(
            &pool,
            alice,
            &TaskInput {
                name: "Fix: login | signup".into(),
                description: "Users can't sign in.\n\n- check passkeys".into(),
                priority: Priority::High,
                status: Status::InProgress,
                due_date: Some("2026-12-01".into()),
                assignee_ids: vec![alice, bob],
            },
        )
        .await
        .unwrap();
        let empty = create_task(
            &pool,
            bob,
            &TaskInput {
                name: "Empty".into(),
                ..TaskInput::default()
            },
        )
        .await
        .unwrap();
        // Posted at known times (stored in UTC), so the page's local times can be checked.
        for (author, body, posted) in [
            (bob, "First!\n\n# not a heading", "2026-12-04T10:00:00Z"),
            (alice, "Second", "2026-12-04T11:30:00Z"),
        ] {
            let comment = add_comment(&pool, author, plan, body, &at()).await.unwrap();
            sqlx::query("UPDATE comment SET created_at = ? WHERE id = ?")
                .bind(posted)
                .bind(comment.id)
                .execute(&pool)
                .await
                .unwrap();
        }

        let notes = create_artifact(&pool, alice, plan, ArtifactKind::Document, "Notes")
            .await
            .unwrap();
        let markdown = "# Notes\n\n- one \u{1F600}\r\nend";
        set_content(
            &pool,
            notes,
            artifact::set_document_text(&artifact::empty_document(), markdown).unwrap(),
        )
        .await;
        // Two artifacts with the same name (names aren't unique) don't overwrite.
        create_artifact(&pool, alice, plan, ArtifactKind::Document, "notes")
            .await
            .unwrap();
        let flow = create_artifact(&pool, bob, plan, ArtifactKind::Drawing, "Flow")
            .await
            .unwrap();
        let shape = Shape {
            id: "a".into(),
            kind: ShapeKind::Rectangle,
            x: 10.0,
            y: 10.0,
            points: vec![0.0, 0.0, 50.0, 40.0],
            color: "#1e1e1e".into(),
            width: 2.0,
            z: 1.0,
            text: None,
        };
        let doc = artifact::load(&artifact::empty_drawing()).unwrap();
        let map = shapes_ref(&doc);
        insert_shape(&map, &mut doc.transact_mut(), &shape);
        set_content(&pool, flow, artifact::encode(&doc)).await;

        let file = export_zip(&pool, &at()).await.unwrap();
        let files = unzip(&file.bytes);
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        let folder = format!("task-board-export/{plan:04}-Fix- login - signup");
        assert_eq!(
            names,
            [
                "task-board-export/index.md".to_string(),
                format!("{folder}/artifacts/Notes.md"),
                format!("{folder}/artifacts/notes (2).md"),
                format!("{folder}/artifacts/Flow.png"),
                format!("{folder}/task.md"),
                format!("task-board-export/{empty:04}-Empty/task.md"),
            ]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
        );

        // Documents are their exact markdown; Drawings are real PNGs.
        assert_eq!(
            text(&files, &format!("{folder}/artifacts/Notes.md")),
            markdown
        );
        let (_, png) = files
            .iter()
            .find(|(name, _)| name.ends_with("Flow.png"))
            .unwrap();
        assert!(resvg::tiny_skia::Pixmap::decode_png(png).is_ok());

        let index = text(&files, "task-board-export/index.md");
        assert!(index.contains("2 tasks."));
        assert!(index.contains(&format!(
            "| {plan} | [Fix: login \\| signup](<{plan:04}-Fix- login - signup/task.md>) \
             | In Progress | High | 2026-12-01 (overdue) | alice, bob | 3 | 2 |"
        )));
        assert!(index.contains(&format!(
            "| {empty} | [Empty](<{empty:04}-Empty/task.md>) | New | Low | None | Nobody | 0 | 0 |"
        )));

        let page = text(&files, &format!("{folder}/task.md"));
        assert!(page.starts_with(&format!("# #{plan} Fix: login | signup\n")));
        assert!(page.contains("| Assignees | alice, bob |"));
        assert!(page.contains("by alice |"));
        assert!(page.contains("Users can't sign in.\n\n- check passkeys\n"));
        assert!(page.contains("- [Notes](<artifacts/Notes.md>): Document, last changed "));
        assert!(page.contains("- [notes](<artifacts/notes (2).md>): Document"));
        assert!(page.contains("- [Flow](<artifacts/Flow.png>): Drawing, last changed "));
        assert!(page.contains("## Comments (2)"));
        assert!(page.contains("**bob**, 2026-12-04 12:00\n"));
        assert!(page.contains("**alice**, 2026-12-04 13:30\n"));
        // Quoted, oldest first.
        let first = page.find("> First!\n>\n> # not a heading").unwrap();
        let second = page.find("> Second").unwrap();
        assert!(first < second);
        let empty_page = text(
            &files,
            &format!("task-board-export/{empty:04}-Empty/task.md"),
        );
        assert!(empty_page.contains("_No description._"));
        assert!(empty_page.contains("## Comments (0)"));

        // Members by username only: no email anywhere.
        for (name, bytes) in &files {
            if name.ends_with(".md") {
                assert!(
                    !String::from_utf8_lossy(bytes).contains("@example.com"),
                    "{name} has no emails"
                );
            }
        }
    }

    #[test]
    fn times_are_shown_in_the_export_zone() {
        let kyiv: TimeZone = at().time_zone().clone();
        assert_eq!(
            crate::server::clock::local_time("2026-12-05T07:07:03Z", &kyiv),
            "2026-12-05 09:07"
        );
        assert_eq!(
            crate::server::clock::local_time("2026-07-01T12:00:00Z", &kyiv),
            "2026-07-01 15:00"
        );
        assert_eq!(crate::server::clock::local_time("odd", &kyiv), "odd");
    }

    #[test]
    fn names_in_one_folder_stay_apart() {
        let mut taken = HashSet::new();
        assert_eq!(unique_name("Plan.md", &mut taken), "Plan.md");
        assert_eq!(unique_name("plan.md", &mut taken), "plan (2).md");
        assert_eq!(unique_name("Plan.md", &mut taken), "Plan (3).md");
        assert_eq!(unique_name("Plan.png", &mut taken), "Plan.png");
    }

    #[test]
    fn table_cells_stay_on_one_line() {
        assert_eq!(cell("a | b\nc"), "a \\| b c");
    }
}
