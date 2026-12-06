//! The task board: list of tasks and the panel beside it (task details or the form).

use crate::shared::Field;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::server_fn::codec::Json;
use leptos_router::components::Outlet;
use leptos_router::hooks::{use_location, use_navigate, use_params_map};

use super::CurrentMember;
use super::artifacts::ArtifactsSection;
use super::auth::FieldError;
use super::avatar::Avatar;
use super::comments::CommentsSection;
use super::dialog::{ConfirmDialog, use_confirm};
use super::filters::{FilterBar, NoMatches, keep_view, use_task_query, with_query};
use super::icons::{Icon, IconName, PriorityIcon, StatusIcon};
use super::split::{Divider, use_split};
use crate::shared::task::format_day;
use crate::shared::validation::{TASK_DESCRIPTION_MAX, TASK_NAME_MAX};
use crate::shared::{
    AppError, Member, Priority, Status, TaskDetail, TaskInput, TaskQuery, TaskSummary,
};

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

// ---------- Server functions ----------

/// The list with the view's filters and sort; "me" is the signed-in member.
#[server(endpoint = "list_tasks", input = Json)]
pub async fn list_tasks(query: TaskQuery) -> Result<Vec<TaskSummary>, AppError> {
    let me = ssr::member_id().await?;
    use crate::server::tasks;
    tasks::query_tasks(&ssr::pool()?, &crate::server::clock::today(), &query, me).await
}

#[server(endpoint = "get_task")]
pub async fn get_task(id: i64) -> Result<TaskDetail, AppError> {
    ssr::member_id().await?;
    use crate::server::tasks;
    tasks::get_task(&ssr::pool()?, id, &crate::server::clock::today()).await
}

/// Returns the new task's number.
#[server(endpoint = "create_task", input = Json)]
pub async fn create_task(task: TaskInput) -> Result<i64, AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::tasks::create_task(&ssr::pool()?, member_id, &task).await
}

/// Any signed-in member may edit any task.
/// Only the task's creator may delete it; the server refuses anyone else.
#[server(endpoint = "delete_task")]
pub async fn delete_task(id: i64) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::tasks::delete_task(&ssr::pool()?, &ssr::rooms()?, member_id, id).await
}

/// Every member, for the assignee picker.
#[server(endpoint = "list_members")]
pub async fn list_members() -> Result<Vec<Member>, AppError> {
    ssr::member_id().await?;
    crate::server::members::list_members(&ssr::pool()?).await
}

#[server(endpoint = "update_task", input = Json)]
pub async fn update_task(id: i64, task: TaskInput) -> Result<(), AppError> {
    ssr::member_id().await?;
    crate::server::tasks::update_task(&ssr::pool()?, &ssr::rooms()?, id, &task).await
}

// ---------- Board ----------

/// Bumped after any change to tasks, so the list reloads.
#[derive(Clone, Copy)]
pub struct TasksChanged(pub RwSignal<u32>);

impl TasksChanged {
    pub fn notify(self) {
        self.0.update(|v| *v += 1);
    }
}

/// The list, with the selected panel (form or details) beside it on desktop, split by
/// a divider members can move. On mobile, an open panel replaces the list.
#[component]
pub fn TaskBoard() -> impl IntoView {
    let changed = TasksChanged(RwSignal::new(0));
    provide_context(changed);
    let query = use_task_query();
    let tasks = Resource::new(
        move || (changed.0.get(), query.get()),
        |(_, query)| list_tasks(query),
    );
    let location = use_location();
    let has_panel = move || location.pathname.get() != "/";
    let split = use_split();
    let board = NodeRef::new();

    view! {
        <div
            class="board"
            class:has-panel=has_panel
            class:resizing=move || split.dragging.get()
            style=move || split.style()
            node_ref=board
        >
            <section class="task-list" aria-label="Tasks">
                <FilterBar />
                <Transition fallback=|| view! { <p class="list-message">"Loading tasks..."</p> }>
                    {move || Suspend::new(async move {
                        match tasks.await {
                            Ok(tasks) if tasks.is_empty() => {
                                if query.with_untracked(TaskQuery::is_filtered) {
                                    view! { <NoMatches /> }.into_any()
                                } else {
                                    view! { <EmptyBoard /> }.into_any()
                                }
                            }
                            Ok(tasks) => {
                                view! {
                                    <ul class="task-items">
                                        {tasks
                                            .into_iter()
                                            .map(|task| view! { <li><TaskRow task /></li> })
                                            .collect_view()}
                                    </ul>
                                }
                                    .into_any()
                            }
                            Err(err) => view! { <ErrorMessage error=err /> }.into_any(),
                        }
                    })}
                </Transition>
            </section>
            <Show when=has_panel>
                <Divider split board />
            </Show>
            <Outlet />
        </div>
    }
}

#[component]
fn TaskRow(task: TaskSummary) -> impl IntoView {
    let href = format!("/tasks/{}", task.id);
    let location = use_location();
    let selected = {
        let href = href.clone();
        move || location.pathname.get() == href
    };
    let due = task
        .due_date
        .as_deref()
        .map(format_day)
        .unwrap_or_else(|| "—".to_string());
    view! {
        <a class="item" class:selected-item=selected href=keep_view(href.clone())>
            <span class="cell task-number">"#"{task.id}</span>
            <PriorityIcon priority=task.priority />
            <span class="cell task-name" title=task.name.clone()>{task.name.clone()}</span>
            <AssigneeAvatars members=task.assignees.clone() />
            // Always there, so the columns after it line up; empty when there are none.
            <span
                class="cell artifact-count"
                title=match task.artifact_count {
                    0 => String::new(),
                    1 => "1 artifact".to_string(),
                    n => format!("{n} artifacts"),
                }
            >
                {(task.artifact_count > 0).then(|| format!("📎 {}", task.artifact_count))}
            </span>
            <span
                class="cell width-100-px task-due"
                class:overdue=task.overdue
                title=if task.overdue { "Overdue" } else { "" }
            >
                {due}
            </span>
            <StatusIcon status=task.status />
        </a>
    }
}

#[component]
fn EmptyBoard() -> impl IntoView {
    view! {
        <div class="empty-state">
            <h2>"No tasks yet"</h2>
            <p>"Tasks your team creates will show up here."</p>
            <a
                class="icon-button primary"
                href=keep_view("/tasks/new")
                data-tip="Create your first task"
                aria-label="Create your first task"
            >
                <Icon name=IconName::NewTask />
            </a>
        </div>
    }
}

/// Shows an error; a lapsed session gets a link to sign in again.
#[component]
pub fn ErrorMessage(error: AppError) -> impl IntoView {
    if error == AppError::Unauthorized {
        view! {
            <p class="list-message" role="alert">
                "Your session has ended. " <a href="/sign-in" rel="external">"Sign in again"</a>
            </p>
        }
        .into_any()
    } else {
        view! { <p class="list-message" role="alert">{error.to_string()}</p> }.into_any()
    }
}

/// The right-hand panel when nothing is open (desktop shows only the list).
#[component]
pub fn NoPanel() -> impl IntoView {}

// ---------- Create and edit ----------

#[component]
pub fn NewTaskPage() -> impl IntoView {
    let changed = expect_context::<TasksChanged>();
    let navigate = use_navigate();
    let save = move |task: TaskInput| async move {
        let id = create_task(task).await?;
        changed.notify();
        Ok(format!("/tasks/{id}"))
    };
    view! {
        <Panel title="New task".to_string()>
            <TaskForm
                initial=TaskInput::default()
                submit_label="Create task"
                cancel_href=None
                save
                navigate
            />
        </Panel>
    }
}

#[component]
pub fn EditTaskPage() -> impl IntoView {
    let params = use_params_map();
    let changed = expect_context::<TasksChanged>();
    let id = move || params.with(|p| p.get("id").and_then(|id| id.parse::<i64>().ok()));
    // Loaded once per task id: later changes to the list must not reset what is being typed.
    let task = Resource::new(id, |id| async move {
        match id {
            Some(id) => get_task(id).await,
            None => Err(AppError::NotFound),
        }
    });

    view! {
        <Panel title="Edit task".to_string()>
            <Suspense fallback=|| view! { <p class="list-message">"Loading task..."</p> }>
                {move || Suspend::new(async move {
                    match task.await {
                        Ok(task) => {
                            let id = task.id;
                            let save = move |input: TaskInput| async move {
                                update_task(id, input).await?;
                                changed.notify();
                                Ok(format!("/tasks/{id}"))
                            };
                            view! {
                                <TaskForm
                                    initial=TaskInput::from(&task)
                                    submit_label="Save changes"
                                    cancel_href=Some(format!("/tasks/{id}"))
                                    save
                                    navigate=use_navigate()
                                />
                            }
                                .into_any()
                        }
                        Err(AppError::NotFound) => view! { <TaskNotFound /> }.into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Suspense>
        </Panel>
    }
}

/// Closes the panel and goes back to the board, keeping its filters; nothing is saved.
#[component]
fn CloseTaskButton(tip: &'static str) -> impl IntoView {
    view! {
        <a class="icon-button" href=keep_view("/") data-tip=tip aria-label=tip>
            <Icon name=IconName::Close />
        </a>
    }
}

/// The task form used for both creating and editing. `save` returns where to go next.
/// `cancel_href`, when given, is where Cancel goes back to; Close always goes to the board.
#[component]
fn TaskForm<S, Fut, N>(
    initial: TaskInput,
    submit_label: &'static str,
    cancel_href: Option<String>,
    save: S,
    navigate: N,
) -> impl IntoView
where
    S: Fn(TaskInput) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<String, AppError>> + 'static,
    N: Fn(&str, leptos_router::NavigateOptions) + Clone + Send + Sync + 'static,
{
    let name = RwSignal::new(initial.name);
    let description = RwSignal::new(initial.description);
    let priority = RwSignal::new(initial.priority);
    let status = RwSignal::new(initial.status);
    let due_date = RwSignal::new(initial.due_date.unwrap_or_default());
    let assignee_ids = RwSignal::new(initial.assignee_ids);
    let view = use_task_query();
    let error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let input = TaskInput {
            name: name.get_untracked(),
            description: description.get_untracked(),
            priority: priority.get_untracked(),
            status: status.get_untracked(),
            due_date: Some(due_date.get_untracked()).filter(|d| !d.is_empty()),
            assignee_ids: assignee_ids.get_untracked(),
        };
        let save = save.clone();
        let navigate = navigate.clone();
        leptos::task::spawn_local(async move {
            match save(input).await {
                Ok(next) => navigate(
                    &with_query(&next, &view.get_untracked()),
                    Default::default(),
                ),
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let field_error = move |field: Field| error.with(|e| e.as_ref()?.for_field(field));
    let banner = move || error.with(|e| e.clone().filter(|e| !e.is_field_error()));

    view! {
        <form class="task-form" on:submit=on_submit novalidate>
            <div class="input-row">
                <input
                    type="text"
                    name="name"
                    placeholder="Task name"
                    maxlength=TASK_NAME_MAX.to_string()
                    aria-label="Task name"
                    required
                    prop:value=name
                    on:input=move |ev| name.set(event_target_value(&ev))
                />
            </div>
            <FieldError message=Signal::derive(move || field_error(Field::Name)) />
            <div class="input-row">
                <textarea
                    rows="8"
                    name="description"
                    placeholder="Task description"
                    maxlength=TASK_DESCRIPTION_MAX.to_string()
                    aria-label="Task description"
                    prop:value=description
                    on:input=move |ev| description.set(event_target_value(&ev))
                ></textarea>
            </div>
            <FieldError message=Signal::derive(move || field_error(Field::Description)) />
            <AssigneePicker selected=assignee_ids />
            <FieldError message=Signal::derive(move || field_error(Field::Assignees)) />
            <div class="form-fields">
                // Icon buttons, like Status below.
                <div class="field">
                    <span id="task-priority-label">"Priority"</span>
                    <div class="icon-picker" role="radiogroup" aria-labelledby="task-priority-label">
                        {Priority::ALL
                            .into_iter()
                            .map(|p| {
                                view! {
                                    <button
                                        type="button"
                                        role="radio"
                                        class=format!("icon-button priority-{}", p.as_str())
                                        class:active=move || priority.get() == p
                                        aria-checked=move || (priority.get() == p).to_string()
                                        aria-label=p.label()
                                        data-tip=p.label()
                                        on:click=move |_| priority.set(p)
                                    >
                                        <Icon name=p.into() />
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
                // A native select can't show pictures, so one icon button per status.
                <div class="field">
                    <span id="task-status-label">"Status"</span>
                    <div class="icon-picker" role="radiogroup" aria-labelledby="task-status-label">
                        {Status::ALL
                            .into_iter()
                            .map(|s| {
                                view! {
                                    <button
                                        type="button"
                                        role="radio"
                                        class=format!("icon-button status-{}", s.css())
                                        class:active=move || status.get() == s
                                        aria-checked=move || (status.get() == s).to_string()
                                        aria-label=s.label()
                                        data-tip=s.label()
                                        on:click=move |_| status.set(s)
                                    >
                                        <Icon name=s.into() />
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
                <label class="field">
                    <span>"Due date"</span>
                    <div class="date-field">
                        <input
                            type="date"
                            name="due_date"
                            prop:value=due_date
                            on:input=move |ev| due_date.set(event_target_value(&ev))
                        />
                        <Show when=move || !due_date.get().is_empty()>
                            <button
                                type="button"
                                class="icon-button"
                                data-tip="Clear the due date"
                                aria-label="Clear the due date"
                                on:click=move |_| due_date.set(String::new())
                            >
                                <Icon name=IconName::Close />
                            </button>
                        </Show>
                    </div>
                    <FieldError message=Signal::derive(move || field_error(Field::DueDate)) />
                </label>
            </div>
            {move || banner().map(|error| view! { <ErrorMessage error /> })}
            <div class="button-container">
                <button
                    type="submit"
                    class="icon-button primary"
                    disabled=move || busy.get()
                    aria-busy=move || busy.get().to_string()
                    data-tip=move || if busy.get() { "Saving..." } else { submit_label }
                    aria-label=submit_label
                >
                    <Icon name=IconName::Check />
                </button>
                {cancel_href
                    .map(|href| {
                        view! {
                            <a
                                class="icon-button"
                                href=keep_view(href)
                                data-tip="Cancel"
                                aria-label="Cancel"
                            >
                                <Icon name=IconName::Back />
                            </a>
                        }
                    })}
                <CloseTaskButton tip="Close without saving" />
            </div>
        </form>
    }
}

/// The right-hand panel on desktop; a full screen with a back control on mobile. Its
/// content sits in a centred reading column.
#[component]
pub fn Panel(#[prop(optional)] title: Option<String>, children: Children) -> impl IntoView {
    let label = title.clone().unwrap_or_else(|| "Task".into());
    view! {
        <section class="form-container panel" aria-label=label>
            <div class="panel-column">
                <a
                    class="icon-button panel-back mobile-only"
                    href=keep_view("/")
                    data-tip="Back to tasks"
                    aria-label="Back to tasks"
                >
                    <Icon name=IconName::Back />
                </a>
                {title.map(|title| view! { <h2 class="panel-title">{title}</h2> })}
                {children()}
            </div>
        </section>
    }
}

// ---------- Task details ----------

#[component]
pub fn TaskDetailPage() -> impl IntoView {
    let params = use_params_map();
    let id = move || params.with(|p| p.get("id").and_then(|id| id.parse::<i64>().ok()));
    // Loaded once per task id. Not on `TasksChanged`: adding an artifact bumps that for
    // the board's count, and reloading here would rebuild the artifacts and comments
    // below, losing a comment being typed. Saving an edit opens this page afresh anyway.
    let task = Resource::new(id, |id| async move {
        match id {
            Some(id) => get_task(id).await,
            None => Err(AppError::NotFound),
        }
    });

    view! {
        <Panel>
            <Transition fallback=|| view! { <p class="list-message">"Loading task..."</p> }>
                {move || Suspend::new(async move {
                    match task.await {
                        Ok(task) => view! { <TaskDetails task /> }.into_any(),
                        Err(AppError::NotFound) => view! { <TaskNotFound /> }.into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Transition>
        </Panel>
    }
}

#[component]
fn TaskDetails(task: TaskDetail) -> impl IntoView {
    let due = task.due_date.as_deref().map(format_day);
    // Kept current by the artifacts section, for the delete confirmation.
    let artifact_count = RwSignal::new(task.artifact_count);
    let created = format_day(task.created_at.get(..10).unwrap_or(&task.created_at));
    view! {
        <article class="task-details">
            <div class="row">
                <div class="details-toolbar">
                    <span class="task-number-label">"#"{task.id}</span>
                    <div class="details-actions">
                        <a
                            class="icon-button"
                            href=keep_view(format!("/tasks/{}/edit", task.id))
                            data-tip="Edit task"
                            aria-label="Edit task"
                        >
                            <Icon name=IconName::EditText />
                        </a>
                        <DeleteTaskButton
                            task_id=task.id
                            creator_id=task.creator.id
                            name=task.name.clone()
                            artifact_count
                        />
                        <CloseTaskButton tip="Close task" />
                    </div>
                </div>
                <h2>{task.name.clone()}</h2>
                <footer>
                    <ul>
                        <li>
                            <div class=format!(
                                "task-attribute task-priority-{}",
                                task.priority.as_str(),
                            )>
                                <span class="attribute-label">"Priority"</span>
                                <PriorityIcon priority=task.priority />
                            </div>
                        </li>
                        <li>
                            <div class=format!(
                                "task-attribute task-status-{}",
                                task.status.css(),
                            )>
                                <span class="attribute-label">"Status"</span>
                                <StatusIcon status=task.status />
                            </div>
                        </li>
                        {due
                            .map(|due| {
                                view! {
                                    <li>
                                        <div
                                            class="task-attribute task-due-date"
                                            class:overdue=task.overdue
                                        >
                                            <span class="attribute-label">
                                                {if task.overdue { "Overdue" } else { "Due date" }}
                                            </span>
                                            <span>{due}</span>
                                        </div>
                                    </li>
                                }
                            })}
                    </ul>
                    <div class="task-creator">
                        <Avatar member=task.creator.clone() />
                        <span class="task-creator-lines">
                            <span>"Created by " <strong>{task.creator.username.clone()}</strong></span>
                            <span>{created}</span>
                        </span>
                    </div>
                </footer>
            </div>
            <div class="row">
                {if task.description.is_empty() {
                    view! { <p class="task-description empty">"No description."</p> }.into_any()
                } else {
                    view! { <p class="task-description">{task.description.clone()}</p> }.into_any()
                }}
            </div>
            // Side by side when the panel is wide enough, stacked otherwise.
            <div class="task-sections">
                <div class="row task-assignees">
                    <h3>"Assignees"</h3>
                    {if task.assignees.is_empty() {
                        view! { <p class="muted">"No one is assigned."</p> }.into_any()
                    } else {
                        view! {
                            <ul class="assignee-names">
                                {task
                                    .assignees
                                    .iter()
                                    .cloned()
                                    .map(|member| {
                                        let name = member.username.clone();
                                        view! {
                                            <li>
                                                <Avatar member />
                                                <span>{name}</span>
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }}
                </div>
                <ArtifactsSection task_id=task.id count=artifact_count />
            </div>
            <CommentsSection task_id=task.id />
        </article>
    }
}

#[component]
pub fn TaskNotFound() -> impl IntoView {
    #[cfg(feature = "ssr")]
    if let Some(response) = use_context::<leptos_axum::ResponseOptions>() {
        response.set_status(axum::http::StatusCode::NOT_FOUND);
    }
    view! {
        <div class="empty-state task-not-found">
            <h2>"Task not found"</h2>
            <p>"It may have been deleted, or the link is wrong."</p>
            <a
                class="icon-button"
                href=keep_view("/")
                data-tip="Back to tasks"
                aria-label="Back to tasks"
            >
                <Icon name=IconName::Back />
            </a>
        </div>
    }
}

// ---------- Assignees ----------

/// Overlapping avatars, as in the demo's list rows. Shows up to three, then "+N".
#[component]
fn AssigneeAvatars(members: Vec<Member>) -> impl IntoView {
    const SHOWN: usize = 3;
    let extra = members.len().saturating_sub(SHOWN);
    let title = members
        .iter()
        .map(|m| m.username.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    view! {
        <ul class="cell task-users-list" title=title>
            {members
                .into_iter()
                .take(SHOWN)
                .map(|member| view! { <li><Avatar member /></li> })
                .collect_view()}
            {(extra > 0).then(|| view! { <li class="more-assignees">"+"{extra}</li> })}
        </ul>
    }
}

/// The demo's member picker: a drop-down list where clicking a member toggles them.
#[component]
fn AssigneePicker(selected: RwSignal<Vec<i64>>) -> impl IntoView {
    let members = Resource::new(|| (), |_| list_members());
    // Until the members load, a count; then their names.
    let count = move || match selected.with(Vec::len) {
        0 => "No one".to_string(),
        1 => "1 member".to_string(),
        n => format!("{n} members"),
    };
    let toggle = move |id: i64| {
        selected.update(|ids| {
            if let Some(pos) = ids.iter().position(|&x| x == id) {
                ids.remove(pos);
            } else {
                ids.push(id);
            }
        })
    };

    view! {
        <details class="user-list assignee-picker">
            // A field: its label and its value, like Priority and Status.
            <summary>
                <span class="picker-label">"Assignees"</span>
                <span class="picker-value">
                    <Suspense fallback=count>
                        {move || {
                            // Read before the await, so a change re-renders the names.
                            let ids = selected.get();
                            Suspend::new(async move {
                                let names = members
                                    .await
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter(|m| ids.contains(&m.id))
                                    .map(|m| m.username)
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                if names.is_empty() { "No one".to_string() } else { names }
                            })
                        }}
                    </Suspense>
                </span>
            </summary>
            <Suspense fallback=|| view! { <p class="list-message">"Loading members..."</p> }>
                {move || Suspend::new(async move {
                    match members.await {
                        Ok(members) => {
                            members
                                .into_iter()
                                .map(|member| {
                                    let id = member.id;
                                    let name = member.username.clone();
                                    let is_selected = move || selected.with(|ids| ids.contains(&id));
                                    view! {
                                        <div
                                            class="user-item"
                                            class:user-item-selected=is_selected
                                            role="checkbox"
                                            tabindex="0"
                                            aria-checked=move || is_selected().to_string()
                                            on:click=move |_| toggle(id)
                                            on:keydown=move |ev| {
                                                if ev.key() == " " || ev.key() == "Enter" {
                                                    ev.prevent_default();
                                                    toggle(id);
                                                }
                                            }
                                        >
                                            <Avatar member />
                                            <span>{name}</span>
                                            <Show when=is_selected>
                                                <span class="check" aria-hidden="true">"✓"</span>
                                            </Show>
                                        </div>
                                    }
                                })
                                .collect_view()
                                .into_any()
                        }
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Suspense>
        </details>
    }
}

// ---------- Delete ----------

/// Shown only to the task's creator. Asks for confirmation, deletes, returns to the list.
#[component]
fn DeleteTaskButton(
    task_id: i64,
    creator_id: i64,
    name: String,
    #[prop(into)] artifact_count: Signal<usize>,
) -> impl IntoView {
    let current = expect_context::<CurrentMember>();
    let changed = expect_context::<TasksChanged>();
    let view = use_task_query();
    let navigate = use_navigate();
    let confirm = use_confirm(
        move || delete_task(task_id),
        move || {
            changed.notify();
            navigate(&with_query("/", &view.get_untracked()), Default::default());
        },
    );

    let message = Signal::derive(move || {
        let attached = match artifact_count.get() {
            0 => "its comments".to_string(),
            1 => "its comments and its artifact".to_string(),
            n => format!("its comments and its {n} artifacts"),
        };
        format!("\"{name}\", {attached} will be deleted for everyone. This can't be undone.")
    });
    view! {
        <Suspense>
            {move || Suspend::new({
                async move {
                    let is_creator = matches!(
                        current.0.await, Ok(Some(member)) if member.id == creator_id
                    );
                    is_creator
                        .then(|| {
                            view! {
                                <button
                                    class="icon-button icon-danger"
                                    data-tip="Delete task"
                                    aria-label="Delete task"
                                    on:click=move |_| confirm.ask()
                                >
                                    <Icon name=IconName::Delete />
                                </button>
                                <ConfirmDialog
                                    confirm
                                    title="Delete this task?"
                                    message
                                    confirm_label="Delete task"
                                />
                            }
                        })
                }
            })}
        </Suspense>
    }
}
