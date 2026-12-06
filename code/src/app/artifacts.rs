//! Artifacts: the section in a task's detail panel, and each artifact's own page.

use crate::shared::Field;
use leptos::ev::{InputEvent, KeyboardEvent, SubmitEvent};
use leptos::html::Textarea;
use leptos::prelude::*;
use leptos::server_fn::codec::Json;
use leptos_router::hooks::{use_navigate, use_params_map};
use web_sys::HtmlElement;

use super::auth::FieldError;
use super::avatar::Avatar;
use super::dialog::{ConfirmDialog, use_confirm};
use super::dom;
use super::drawing::DrawingBoard;
use super::focus::focus_while_open;
use super::icons::{Icon, IconName};
use super::live::{Ended, LinkStatus, Live, LiveSignals, RoomRef, use_live};
use super::tasks::{ErrorMessage, TasksChanged};
use crate::shared::live::{ClosedReason, download_path, share_path};
use crate::shared::markdown::{Images, to_html};
use crate::shared::validation::{ARTIFACT_NAME_MAX, DOCUMENT_MAX};
use crate::shared::{
    AppError, ArtifactDetail, ArtifactKind, ArtifactList, ArtifactSummary, Member, SharedArtifact,
};

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

// ---------- Server functions ----------

#[server(endpoint = "list_artifacts")]
pub async fn list_artifacts(task_id: i64) -> Result<ArtifactList, AppError> {
    let member_id = ssr::member_id().await?;
    use crate::server::{artifacts, clock::now};
    artifacts::list_artifacts(&ssr::pool()?, member_id, task_id, &now()).await
}

#[server(endpoint = "get_artifact")]
pub async fn get_artifact(task_id: i64, id: i64) -> Result<ArtifactDetail, AppError> {
    let member_id = ssr::member_id().await?;
    use crate::server::{artifacts, clock::now};
    artifacts::get_artifact(&ssr::pool()?, member_id, task_id, id, &now()).await
}

/// Assignees only; the server refuses anyone else. Returns the new artifact's id.
#[server(endpoint = "create_artifact", input = Json)]
pub async fn create_artifact(
    task_id: i64,
    kind: ArtifactKind,
    name: String,
) -> Result<i64, AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::artifacts::create_artifact(&ssr::pool()?, member_id, task_id, kind, &name).await
}

#[server(endpoint = "rename_artifact", input = Json)]
pub async fn rename_artifact(id: i64, name: String) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::artifacts::rename_artifact(&ssr::pool()?, member_id, id, &name).await
}

#[server(endpoint = "delete_artifact")]
pub async fn delete_artifact(id: i64) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::artifacts::delete_artifact(&ssr::pool()?, &ssr::rooms()?, member_id, id).await
}

/// Turn on the artifact's share link (assignees only) and return its token.
#[server(endpoint = "share_artifact")]
pub async fn share_artifact(id: i64) -> Result<String, AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::artifacts::share_artifact(&ssr::pool()?, member_id, id).await
}

/// Turn off the artifact's share link for good (assignees only); its viewers are closed.
#[server(endpoint = "unshare_artifact")]
pub async fn unshare_artifact(id: i64) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::artifacts::unshare_artifact(&ssr::pool()?, &ssr::rooms()?, member_id, id).await
}

#[server(endpoint = "shared_artifact")]
pub async fn get_shared_artifact(token: String) -> Result<SharedArtifact, AppError> {
    crate::server::artifacts::shared_artifact(&ssr::pool()?, &token).await
}

pub fn artifact_href(task_id: i64, id: i64) -> String {
    format!("/tasks/{task_id}/artifacts/{id}")
}

// ---------- The section in the task detail ----------

/// The task's artifacts, oldest first. Assignees can add, rename and delete them.
/// Keeps `count` current, for the task's delete confirmation.
#[component]
pub fn ArtifactsSection(task_id: i64, count: RwSignal<usize>) -> impl IntoView {
    let version = RwSignal::new(0u32);
    let artifacts = Resource::new(move || version.get(), move |_| list_artifacts(task_id));
    let reload = move || version.update(|v| *v += 1);
    let changed = use_context::<TasksChanged>();
    // Adding or removing one also changes the count on the board.
    let on_list_changed = move || {
        reload();
        if let Some(changed) = changed {
            changed.notify();
        }
    };

    view! {
        <section class="row artifacts" aria-label="Artifacts">
            <h3>"Artifacts"</h3>
            <Transition fallback=|| view! { <p class="muted">"Loading artifacts..."</p> }>
                {move || {
                    Suspend::new(async move {
                        match artifacts.await {
                            Ok(ArtifactList { can_edit, artifacts: list }) => {
                                count.set(list.len());
                                let empty = list.is_empty();
                                view! {
                                    {empty
                                        .then(|| {
                                            view! {
                                                <p class="muted">
                                                    {if can_edit {
                                                        "No artifacts yet. Add a document or a drawing to start."
                                                    } else {
                                                        "No artifacts yet. Assignees can add them."
                                                    }}
                                                </p>
                                            }
                                        })}
                                    <ul class="artifact-list">
                                        {list
                                            .into_iter()
                                            .map(|artifact| {
                                                view! {
                                                    <ArtifactRow
                                                        artifact
                                                        can_edit
                                                        on_renamed=reload
                                                        on_deleted=on_list_changed
                                                    />
                                                }
                                            })
                                            .collect_view()}
                                    </ul>
                                    {can_edit.then(|| view! { <NewArtifactForm task_id /> })}
                                }
                                    .into_any()
                            }
                            // The task panel already says the task is gone.
                            Err(AppError::NotFound) => ().into_any(),
                            Err(error) => view! { <ErrorMessage error /> }.into_any(),
                        }
                    })
                }}
            </Transition>
        </section>
    }
}

#[component]
pub fn KindIcon(kind: ArtifactKind) -> impl IntoView {
    match kind {
        // A page with a folded corner.
        ArtifactKind::Document => view! {
            <svg class="artifact-icon" viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
                <path
                    d="M6 2h8l6 6v14H6z M14 2v6h6 M9 13h8 M9 17h8"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.6"
                    stroke-linejoin="round"
                />
            </svg>
        },
        // A squiggle inside a frame.
        ArtifactKind::Drawing => view! {
            <svg class="artifact-icon" viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
                <path
                    d="M3 4h18v16H3z M6 15c2-4 4-6 5-3s3 2 4-1 2-4 3-2"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.6"
                    stroke-linejoin="round"
                    stroke-linecap="round"
                />
            </svg>
        },
    }
}

#[component]
fn ArtifactRow(
    artifact: ArtifactSummary,
    can_edit: bool,
    on_renamed: impl Fn() + Copy + Send + Sync + 'static,
    on_deleted: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let id = artifact.id;
    let renaming = RwSignal::new(false);
    let name = RwSignal::new(artifact.name.clone());
    let rename_error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);

    let input = NodeRef::<leptos::html::Input>::new();
    // Put the cursor in the name field, with the name selected, when renaming starts.
    Effect::new(move |_| {
        if renaming.get()
            && let Some(input) = input.get()
        {
            // After the frame is drawn, once the field holds the current name.
            request_animation_frame(move || {
                let _ = input.focus();
                input.select();
            });
        }
    });

    let on_rename = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        rename_error.set(None);
        leptos::task::spawn_local(async move {
            match rename_artifact(id, name.get_untracked()).await {
                Ok(()) => {
                    busy.set(false);
                    renaming.set(false);
                    on_renamed();
                }
                Err(err) => {
                    rename_error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let confirm = use_confirm(move || delete_artifact(id), on_deleted);

    let href = artifact_href(artifact.task_id, id);
    let original = artifact.name.clone();
    let field_error = move || rename_error.with(|e| e.as_ref().map(ToString::to_string));
    let message = format!(
        "\"{}\" will be deleted for everyone. This can't be undone.",
        artifact.name
    );

    view! {
        <li class="artifact-item">
            <span class="artifact-kind" title=artifact.kind.label()>
                <KindIcon kind=artifact.kind />
            </span>
            <div class="artifact-main">
                <Show
                    when=move || renaming.get()
                    fallback={
                        let href = href.clone();
                        let shown = artifact.name.clone();
                        move || {
                            view! {
                                <a class="artifact-name" href=href.clone() title=shown.clone()>
                                    {shown.clone()}
                                </a>
                            }
                        }
                    }
                >
                    <form class="artifact-rename" on:submit=on_rename novalidate>
                        <input
                            type="text"
                            name="name"
                            aria-label="Artifact name"
                            maxlength=ARTIFACT_NAME_MAX.to_string()
                            node_ref=input
                            prop:value=name
                            on:input=move |ev| name.set(event_target_value(&ev))
                            on:keydown={
                                let original = original.clone();
                                move |ev| {
                                    if ev.key() == "Escape" {
                                        name.set(original.clone());
                                        rename_error.set(None);
                                        renaming.set(false);
                                    }
                                }
                            }
                        />
                        <button
                            type="submit"
                            class="icon-button primary"
                            disabled=move || busy.get()
                            data-tip="Save name"
                            aria-label="Save name"
                        >
                            <Icon name=IconName::Check />
                        </button>
                        <button
                            type="button"
                            class="icon-button"
                            data-tip="Cancel"
                            aria-label="Cancel renaming"
                            on:click={
                                let original = original.clone();
                                move |_| {
                                    name.set(original.clone());
                                    rename_error.set(None);
                                    renaming.set(false);
                                }
                            }
                        >
                            <Icon name=IconName::Close />
                        </button>
                    </form>
                    <FieldError message=Signal::derive(field_error) />
                </Show>
                <span class="artifact-meta">
                    <time datetime=artifact.changed_at.clone() title=artifact.changed_at.clone()>
                        "Changed " {artifact.changed_ago.clone()}
                    </time>
                    " by "
                    <Avatar member=artifact.changed_by.clone() />
                    <strong>{artifact.changed_by.username.clone()}</strong>
                    {artifact.shared.then(|| view! { <SharedBadge /> })}
                </span>
            </div>
            <div class="artifact-actions">
                <a
                    class="icon-button"
                    href=download_path(artifact.id)
                    download=""
                    data-tip=format!("Download as {}", artifact.kind.file_kind())
                    aria-label="Download"
                >
                    <Icon name=IconName::Download />
                </a>
                {can_edit
                    .then(|| {
                        view! {
                            <button
                                class="icon-button"
                                data-tip="Rename"
                                aria-label="Rename"
                                on:click=move |_| {
                                    rename_error.set(None);
                                    renaming.set(true);
                                }
                            >
                                <Icon name=IconName::EditText />
                            </button>
                            <button
                                class="icon-button icon-danger"
                                data-tip="Delete artifact"
                                aria-label="Delete artifact"
                                on:click=move |_| confirm.ask()
                            >
                                <Icon name=IconName::Delete />
                            </button>
                            <ConfirmDialog
                                confirm
                                title="Delete this artifact?"
                                message=message.clone()
                                confirm_label="Delete artifact"
                            />
                        }
                    })}
            </div>
        </li>
    }
    // Type-erased: otherwise the list's view type is too deep for the release build.
    .into_any()
}

/// Choose Document or Drawing, name it, and open it.
#[component]
fn NewArtifactForm(task_id: i64) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let kind = RwSignal::new(ArtifactKind::Document);
    let error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);
    let navigate = use_navigate();

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let navigate = navigate.clone();
        leptos::task::spawn_local(async move {
            match create_artifact(task_id, kind.get_untracked(), name.get_untracked()).await {
                Ok(id) => navigate(&artifact_href(task_id, id), Default::default()),
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let field_error = move || error.with(|e| e.as_ref()?.for_field(Field::Name));
    let banner = move || error.with(|e| e.clone().filter(|e| !e.is_field_error()));

    view! {
        <form class="new-artifact" on:submit=on_submit novalidate>
            // A native select can't show pictures, so one icon button per kind.
            <div class="icon-picker" role="radiogroup" aria-label="Kind of artifact">
                {ArtifactKind::ALL
                    .into_iter()
                    .map(|k| {
                        view! {
                            <button
                                type="button"
                                role="radio"
                                class="icon-button"
                                class:active=move || kind.get() == k
                                aria-checked=move || (kind.get() == k).to_string()
                                aria-label=k.label()
                                data-tip=k.label()
                                on:click=move |_| kind.set(k)
                            >
                                <KindIcon kind=k />
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <input
                type="text"
                name="name"
                placeholder=move || format!("New {} name", kind.get().label().to_lowercase())
                aria-label="New artifact name"
                maxlength=ARTIFACT_NAME_MAX.to_string()
                prop:value=name
                on:input=move |ev| name.set(event_target_value(&ev))
            />
            <button
                type="submit"
                class="icon-button primary"
                disabled=move || busy.get()
                aria-busy=move || busy.get().to_string()
                data-tip=move || {
                    if busy.get() { "Adding...".to_string() } else { format!("Add {}", kind.get().label().to_lowercase()) }
                }
                aria-label="Add"
            >
                <Icon name=IconName::Plus />
            </button>
        </form>
        <FieldError message=Signal::derive(field_error) />
        {move || banner().map(|error| view! { <ErrorMessage error /> })}
    }
    .into_any()
}

// ---------- An artifact's own page ----------

#[component]
pub fn ArtifactPage() -> impl IntoView {
    let params = use_params_map();
    let ids = move || {
        params.with(|p| {
            let task = p.get("id")?.parse::<i64>().ok()?;
            let artifact = p.get("artifact_id")?.parse::<i64>().ok()?;
            Some((task, artifact))
        })
    };
    let artifact = Resource::new(ids, |ids| async move {
        match ids {
            Some((task_id, id)) => get_artifact(task_id, id).await,
            None => Err(AppError::NotFound),
        }
    });

    view! {
        <section class="artifact-page" aria-label="Artifact">
            <Suspense fallback=|| view! { <p class="list-message">"Loading artifact..."</p> }>
                {move || Suspend::new(async move {
                    match artifact.await {
                        Ok(detail) => view! { <ArtifactView detail /> }.into_any(),
                        Err(AppError::NotFound) => view! { <ArtifactNotFound ids=ids() /> }.into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Suspense>
        </section>
    }
}

/// An artifact's page: header with who is here, then the live Document.
#[component]
fn ArtifactView(detail: ArtifactDetail) -> impl IntoView {
    let ArtifactDetail {
        artifact,
        task_name,
        can_edit,
        content,
        share_token,
    } = detail;
    let (task_id, id, kind) = (artifact.task_id, artifact.id, artifact.kind);
    // Assignees know the token and can change it; everyone else only sees whether it is
    // shared, as it was when the page loaded.
    let token = RwSignal::new(share_token);
    let was_shared = artifact.shared;
    let shared = move || {
        if can_edit {
            token.with(Option::is_some)
        } else {
            was_shared
        }
    };
    let signals = LiveSignals::new(content, can_edit);
    let textarea = NodeRef::<Textarea>::new();
    let live = use_live(
        RoomRef::Artifact {
            task_id,
            artifact_id: id,
        },
        kind,
        signals,
        Some(textarea),
    );

    let back = format!("/tasks/{task_id}");
    let editing = move || signals.can_edit.get() && signals.ended.get().is_none();
    let download_hint = format!("Download as {}", artifact.kind.file_kind());
    // Whether the Document editor shows its preview pane; toggled from the header.
    let preview_shown = RwSignal::new(true);
    let previewing = move || kind == ArtifactKind::Document && editing();
    // Type-erased: the whole page as one view type is too deep for the compiler.
    let header = view! {
        // One compact line, leaving the rest of the page to the Document or the board.
        <header class="artifact-header compact">
            <a class="panel-back" href=back.clone() data-tip="Back to the task">
                <Icon name=IconName::Back />
                <span>"#" {task_id} " " {task_name}</span>
            </a>
            <div class="artifact-title">
                <KindIcon kind=artifact.kind />
                <h1>{artifact.name.clone()}</h1>
            </div>
            <div class="artifact-meta">
                <span>
                    {artifact.kind.label()} " · changed " {artifact.changed_ago.clone()} " by "
                    <Avatar member=artifact.changed_by.clone() />
                    <strong>{artifact.changed_by.username.clone()}</strong>
                </span>
                {move || (!editing()).then(|| view! { <span class="read-only-badge">"Read only"</span> })}
                {move || shared().then(|| view! { <SharedBadge /> })}
            </div>
            <div class="artifact-live">
                <LinkStatusPill status=signals.status />
                <Presence members=signals.presence />
            </div>
            // Last on the line, so they sit at its right end.
            <div class="artifact-header-actions">
                {move || {
                    previewing()
                        .then(|| {
                            view! {
                                <button
                                    type="button"
                                    class="icon-button"
                                    class:active=move || preview_shown.get()
                                    aria-pressed=move || preview_shown.get().to_string()
                                    aria-label="Preview"
                                    data-tip=move || {
                                        if preview_shown.get() { "Hide preview" } else { "Show preview" }
                                    }
                                    on:click=move |_| preview_shown.update(|shown| *shown = !*shown)
                                >
                                    <Icon name=IconName::Preview />
                                </button>
                            }
                        })
                }}
                {move || editing().then(|| view! { <ShareControl artifact_id=id token /> })}
                <a
                    class="icon-button"
                    href=download_path(artifact.id)
                    download=""
                    aria-label="Download"
                    data-tip=download_hint
                >
                    <Icon name=IconName::Download />
                </a>
            </div>
        </header>
    }
    .into_any();
    view! {
        {header}
        // Shown once here, for editors and read-only Members alike.
        {move || {
            signals
                .ended
                .get()
                .map(|ended| {
                    view! {
                        <div class="error-banner closed-banner" role="alert">
                            {ended.message()} " "
                            {(ended == Ended::Closed(ClosedReason::ArtifactDeleted))
                                .then(|| view! { <a href=back.clone()>"Back to the task"</a> })}
                            {(ended == Ended::Closed(ClosedReason::TaskDeleted))
                                .then(|| view! { <a href="/">"Back to the board"</a> })}
                        </div>
                    }
                })
        }}
        {move || match kind {
            ArtifactKind::Drawing => view! { <DrawingBoard signals live /> }.into_any(),
            ArtifactKind::Document if editing() => {
                view! { <DocumentEditor signals textarea live preview_shown /> }.into_any()
            }
            ArtifactKind::Document => {
                view! { <DocumentView text=signals.text images=Images::Shown /> }.into_any()
            }
        }}
    }
}

/// Marks an artifact anyone can watch through its share link.
#[component]
fn SharedBadge() -> impl IntoView {
    view! {
        <span class="read-only-badge shared-badge" title="Anyone with its share link can watch it live">
            "Shared"
        </span>
    }
}

#[component]
fn ShareControl(artifact_id: i64, token: RwSignal<Option<String>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let copied = RwSignal::new(false);
    let copy_failed = RwSignal::new(false);
    let error = RwSignal::new(None::<AppError>);
    let url = move || {
        token
            .get()
            .map(|t| format!("{}{}", dom::origin(), share_path(&t)))
            .unwrap_or_default()
    };
    let create = move |_| {
        busy.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match share_artifact(artifact_id).await {
                Ok(t) => token.set(Some(t)),
                Err(err) => error.set(Some(err)),
            }
            busy.set(false);
        });
    };
    let turn_off = move |_| {
        busy.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match unshare_artifact(artifact_id).await {
                Ok(()) => {
                    token.set(None);
                    copied.set(false);
                }
                Err(err) => error.set(Some(err)),
            }
            busy.set(false);
        });
    };
    let copy = move |_| dom::copy(url(), copied, copy_failed);
    let toggle = move |_| {
        copied.set(false);
        copy_failed.set(false);
        open.update(|o| *o = !*o);
    };
    // Focus goes to the panel's main button (Create link, or Copy link once there is a
    // link), and back to Share when it closes.
    let create_button = NodeRef::<leptos::html::Button>::new();
    let copy_button = NodeRef::<leptos::html::Button>::new();
    focus_while_open(open, move || {
        copy_button
            .get()
            .or_else(|| create_button.get())
            .map(HtmlElement::from)
    });

    view! {
        <div class="share-control">
            <button
                type="button"
                class="icon-button"
                class:active=move || open.get()
                aria-label="Share"
                aria-expanded=move || open.get().to_string()
                data-tip="Share a read-only live link"
                on:click=toggle
            >
                <Icon name=IconName::Share />
            </button>
            <Show when=move || open.get()>
                <div class="menu-backdrop" on:click=move |_| open.set(false)></div>
                <div
                    class="share-panel"
                    role="dialog"
                    aria-label="Share link"
                    on:keydown=move |ev| {
                        if ev.key() == "Escape" {
                            open.set(false);
                        }
                    }
                >
                    <Show
                        when=move || token.with(Option::is_some)
                        fallback=move || {
                            view! {
                                <p>
                                    "Make a link that lets anyone watch this artifact live, "
                                    "without signing in. They can't edit or download it."
                                </p>
                                <div class="share-actions">
                                    <button
                                        type="button"
                                        class="icon-button primary"
                                        node_ref=create_button
                                        disabled=move || busy.get()
                                        data-tip="Create link"
                                        aria-label="Create link"
                                        on:click=create
                                    >
                                        <Icon name=IconName::Link />
                                    </button>
                                </div>
                            }
                        }
                    >
                        <p>
                            "Anyone with this link can watch this artifact live, without "
                            "signing in. They can't edit or download it."
                        </p>
                        <input
                            type="text"
                            class="share-url"
                            readonly
                            aria-label="Share link"
                            prop:value=url
                            on:focus=|ev| dom::select_all(&ev)
                        />
                        <div class="share-actions">
                            <button
                                type="button"
                                class="icon-button primary"
                                node_ref=copy_button
                                data-tip=move || if copied.get() { "Copied" } else { "Copy link" }
                                aria-label="Copy link"
                                on:click=copy
                            >
                                {move || {
                                    let name = if copied.get() { IconName::Check } else { IconName::Copy };
                                    view! { <Icon name /> }
                                }}
                            </button>
                            // Announced when the link is copied: the icon alone says it silently.
                            <span class="visually-hidden" role="status">
                                {move || if copied.get() { "Link copied" } else { "" }}
                            </span>
                            <a
                                class="icon-button"
                                href=url
                                target="_blank"
                                rel="noopener"
                                data-tip="Open the link in a new tab"
                                aria-label="Open the link"
                            >
                                <Icon name=IconName::ExternalLink />
                            </a>
                            <button
                                type="button"
                                class="icon-button icon-danger"
                                disabled=move || busy.get()
                                data-tip="Turn the link off for good"
                                aria-label="Turn off the link"
                                on:click=turn_off
                            >
                                <Icon name=IconName::LinkOff />
                            </button>
                        </div>
                        <Show when=move || copy_failed.get()>
                            <p class="field-error" role="alert">
                                "The link couldn't be copied. Select it above and copy it yourself."
                            </p>
                        </Show>
                        <p class="muted share-note">
                            "Turning it off stops this link for good. Sharing again makes a new one."
                        </p>
                    </Show>
                    {move || error.get().map(|error| view! { <ErrorMessage error /> })}
                </div>
            </Show>
        </div>
    }
    .into_any()
}

/// At most this many avatars show; the rest are counted.
const PRESENCE_SHOWN: usize = 8;

/// The avatars of the members who have this artifact open, with their names on hover.
#[component]
fn Presence(members: RwSignal<Vec<Member>>) -> impl IntoView {
    move || {
        let members = members.get();
        if members.is_empty() {
            return None;
        }
        let names = members
            .iter()
            .map(|m| m.username.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let hidden = members.len().saturating_sub(PRESENCE_SHOWN);
        let more_title = members
            .iter()
            .skip(PRESENCE_SHOWN)
            .map(|m| m.username.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Some(view! {
            <span class="presence" role="group" aria-label=format!("Here now: {names}")>
                <span class="muted" aria-hidden="true">"Here now:"</span>
                {members
                    .into_iter()
                    .take(PRESENCE_SHOWN)
                    .map(|member| view! { <Avatar member /> })
                    .collect_view()}
                {(hidden > 0)
                    .then(|| {
                        view! {
                            <span class="presence-more" title=more_title aria-hidden="true">
                                "+" {hidden}
                            </span>
                        }
                    })}
            </span>
        })
    }
}

/// A Document as read-only markdown. `images` says whether its images load.
/// How the live connection is doing: Live, Reconnecting, ...
#[component]
pub fn LinkStatusPill(status: RwSignal<LinkStatus>) -> impl IntoView {
    view! {
        <span
            class="link-status"
            class:live=move || status.get() == LinkStatus::Live
            class:reconnecting=move || status.get() == LinkStatus::Reconnecting
            role="status"
        >
            {move || status.get().label()}
        </span>
    }
}

#[component]
pub fn DocumentView(text: RwSignal<String>, images: Images) -> impl IntoView {
    move || {
        text.with(|text| {
            if text.trim().is_empty() {
                view! { <p class="muted">"This document is empty."</p> }.into_any()
            } else {
                view! { <div class="markdown document-view" inner_html=to_html(text, images)></div> }
                    .into_any()
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Edit,
    Preview,
}

/// Markdown with a preview: side by side when the editor is wide, icon tabs when it is
/// narrow (a container query on the editor's own width). Every
/// change goes to the live room as it is typed. With `preview_shown` off (the header's
/// Preview button), only the markdown pane is shown, at any width.
#[component]
fn DocumentEditor(
    signals: LiveSignals,
    textarea: NodeRef<Textarea>,
    live: StoredValue<Option<Live>, LocalStorage>,
    preview_shown: RwSignal<bool>,
) -> impl IntoView {
    let pane = RwSignal::new(Pane::Edit);
    let text = signals.text;
    let call = move |f: &dyn Fn(&Live)| live.with_value(|live| live.as_ref().map(f).unwrap_or(()));

    let on_keydown = move |ev: KeyboardEvent| {
        if !(ev.ctrl_key() || ev.meta_key()) {
            return;
        }
        // Undo and redo cover only this member's own changes, so the browser's own
        // history (which knows nothing of the others) is bypassed.
        let redo = match ev.key().to_ascii_lowercase().as_str() {
            "z" => ev.shift_key(),
            "y" => true,
            _ => return,
        };
        ev.prevent_default();
        call(&|live| live.history(redo));
    };
    let on_beforeinput = move |ev: InputEvent| {
        let redo = match ev.input_type().as_str() {
            "historyUndo" => false,
            "historyRedo" => true,
            _ => return,
        };
        ev.prevent_default();
        call(&|live| live.history(redo));
    };

    let remaining = move || DOCUMENT_MAX as i64 - text.with(|t| t.chars().count()) as i64;
    let preview = move || {
        text.with(|t| {
            if t.trim().is_empty() {
                "<p class=\"muted\">Nothing to preview yet.</p>".to_string()
            } else {
                to_html(t, Images::Shown)
            }
        })
    };

    view! {
        <div
            class="document-editor"
            class:show-preview=move || pane.get() == Pane::Preview
            class:hide-preview=move || !preview_shown.get()
        >
            <div class="editor-toolbar">
                <div class="pane-tabs" role="tablist">
                    <button
                        role="tab"
                        class="icon-button pane-tab"
                        class:active=move || pane.get() == Pane::Edit
                        aria-selected=move || (pane.get() == Pane::Edit).to_string()
                        data-tip="Edit"
                        aria-label="Edit"
                        on:click=move |_| pane.set(Pane::Edit)
                    >
                        <Icon name=IconName::EditText />
                    </button>
                    <button
                        role="tab"
                        class="icon-button pane-tab"
                        class:active=move || pane.get() == Pane::Preview
                        aria-selected=move || (pane.get() == Pane::Preview).to_string()
                        data-tip="Preview"
                        aria-label="Preview"
                        on:click=move |_| pane.set(Pane::Preview)
                    >
                        <Icon name=IconName::Preview />
                    </button>
                </div>
                <span class="save-status">
                    {move || {
                        if signals.synced.get() {
                            "Changes are shared as you type"
                        } else {
                            "Loading the latest version…"
                        }
                    }}
                </span>
                <Show when=move || { remaining() < 10_000 }>
                    <span class="muted">{remaining} " characters left"</span>
                </Show>
            </div>
            <FieldError message=Signal::derive(move || signals.notice.get()) />
            <div class="document-panes">
                // The text is set once here; after that the live connection sets it, so
                // the caret isn't moved by re-rendering.
                <textarea
                    class="document-input"
                    name="text"
                    aria-label="Document markdown"
                    placeholder="Write markdown here..."
                    spellcheck="true"
                    node_ref=textarea
                    readonly=move || !signals.synced.get()
                    on:input=move |ev| {
                        let value = event_target_value(&ev);
                        call(&|live| live.input(value.clone()));
                    }
                    on:keydown=on_keydown
                    on:beforeinput=on_beforeinput
                    on:compositionstart=move |_| call(&|live| live.composition_start())
                    on:compositionend=move |ev| {
                        let value = event_target_value(&ev);
                        call(&|live| live.composition_end(value.clone()));
                    }
                >
                    {text.get_untracked()}
                </textarea>
                <div class="markdown document-preview" inner_html=preview></div>
            </div>
        </div>
    }
}

#[component]
fn ArtifactNotFound(ids: Option<(i64, i64)>) -> impl IntoView {
    #[cfg(feature = "ssr")]
    if let Some(response) = use_context::<leptos_axum::ResponseOptions>() {
        response.set_status(axum::http::StatusCode::NOT_FOUND);
    }
    let back = ids
        .map(|(task_id, _)| format!("/tasks/{task_id}"))
        .unwrap_or_else(|| "/".to_string());
    view! {
        <div class="empty-state">
            <h2>"Artifact not found"</h2>
            <p>"It, or its task, may have been deleted, or the link is wrong."</p>
            <a class="button" href=back>"Back to the task"</a>
        </div>
    }
}
