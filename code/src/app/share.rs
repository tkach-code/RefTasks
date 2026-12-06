use leptos::prelude::*;
use leptos_router::hooks::use_params_map;

use super::artifacts::{DocumentView, KindIcon, LinkStatusPill, get_shared_artifact};
use super::dom;
use super::drawing::DrawingBoard;
use super::icons::{Icon, IconName};
use super::live::{LiveSignals, RoomRef, use_live};
use super::tasks::ErrorMessage;
use crate::shared::markdown::Images;
use crate::shared::{AppError, ArtifactKind, SharedArtifact};

#[component]
pub fn SharePage() -> impl IntoView {
    let params = use_params_map();
    let token = move || params.with(|p| p.get("token").unwrap_or_default());
    let shared = Resource::new(token, get_shared_artifact);

    view! {
        <main class="share-page">
            <Suspense fallback=|| view! { <p class="list-message">"Loading..."</p> }>
                {move || Suspend::new(async move {
                    match shared.await {
                        Ok(artifact) => view! { <SharedView token=token() artifact /> }.into_any(),
                        Err(AppError::NotFound) => view! { <ShareGone /> }.into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Suspense>
        </main>
    }
}

#[component]
fn SharedView(token: String, artifact: SharedArtifact) -> impl IntoView {
    let SharedArtifact {
        task_name,
        name,
        content,
    } = artifact;
    let kind = content.kind();
    let signals = LiveSignals::new(content, false);
    // A viewer gets no editor.
    let live = use_live(RoomRef::Share { token }, kind, signals, None);

    // Once the link is turned off (or the artifact deleted), only the message is left.
    view! {
        <Show when=move || signals.ended.with(Option::is_none) fallback=|| view! { <ShareGone /> }>
            <header class="share-bar">
                <KindIcon kind />
                <span class="share-task" title=task_name.clone()>{task_name.clone()}</span>
                <span class="share-separator" aria-hidden="true">"/"</span>
                <h1 title=name.clone()>{name.clone()}</h1>
                <LinkStatusPill status=signals.status />
                <button
                    type="button"
                    class="icon-button"
                    aria-label="Refresh"
                    data-tip="Reload the page"
                    on:click=move |_| dom::reload()
                >
                    <Icon name=IconName::Refresh />
                </button>
            </header>
            {match kind {
                ArtifactKind::Drawing => {
                    view! { <DrawingBoard signals live fit_on_open=true /> }.into_any()
                }
                ArtifactKind::Document => {
                    view! {
                        <div class="share-document">
                            <DocumentView text=signals.text images=Images::Blocked />
                        </div>
                    }
                        .into_any()
                }
            }}
        </Show>
    }
}

/// The link was never valid, was turned off, or its artifact or task was deleted. Which
/// one isn't said: the page shouldn't tell a stranger anything.
#[component]
fn ShareGone() -> impl IntoView {
    view! {
        <div class="share-gone" role="alert">
            <h1>"This share link no longer exists."</h1>
            <p class="muted">"Ask whoever sent it for a new one."</p>
        </div>
    }
}
