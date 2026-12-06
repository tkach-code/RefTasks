//! Comments in the task detail panel.

use crate::shared::Field;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::server_fn::codec::Json;

use super::CurrentMember;
use super::auth::FieldError;
use super::avatar::Avatar;
use super::dialog::{ConfirmDialog, use_confirm};
use super::icons::{Icon, IconName};
use super::tasks::ErrorMessage;
use crate::shared::validation::COMMENT_MAX;
use crate::shared::{AppError, Comment};

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

// ---------- Server functions ----------

#[server(endpoint = "list_comments")]
pub async fn list_comments(task_id: i64) -> Result<Vec<Comment>, AppError> {
    ssr::member_id().await?;
    use crate::server::comments;
    comments::list_comments(&ssr::pool()?, task_id, &crate::server::clock::now()).await
}

#[server(endpoint = "add_comment", input = Json)]
pub async fn add_comment(task_id: i64, body: String) -> Result<Comment, AppError> {
    let member_id = ssr::member_id().await?;
    use crate::server::comments;
    comments::add_comment(
        &ssr::pool()?,
        member_id,
        task_id,
        &body,
        &crate::server::clock::now(),
    )
    .await
}

/// Only the comment's author may delete it; the server refuses anyone else.
#[server(endpoint = "delete_comment")]
pub async fn delete_comment(id: i64) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::comments::delete_comment(&ssr::pool()?, member_id, id).await
}

// ---------- Components ----------

/// The demo's comment list (oldest first) with a box to post a new comment.
#[component]
pub fn CommentsSection(task_id: i64) -> impl IntoView {
    let version = RwSignal::new(0u32);
    let comments = Resource::new(move || version.get(), move |_| list_comments(task_id));
    let reload = move || version.update(|v| *v += 1);

    // Read inside a Transition like every other read of the resource. Read outside one,
    // it made server rendering of a task's page loop and broke hydration.
    let count = move || {
        Suspend::new(async move {
            comments
                .await
                .map(|c| format!(" ({})", c.len()))
                .unwrap_or_default()
        })
    };

    view! {
        <section class="comments" aria-label="Comments">
            <ul class="comment-header">
                <li>"Comments" <Transition>{count}</Transition></li>
            </ul>
            <Transition fallback=|| view! { <p class="muted">"Loading comments..."</p> }>
                {move || Suspend::new(async move {
                    match comments.await {
                        Ok(list) if list.is_empty() => {
                            view! { <p class="muted no-comments">"No comments yet."</p> }
                                .into_any()
                        }
                        Ok(list) => {
                            list.into_iter()
                                .map(|comment| view! { <CommentItem comment on_deleted=reload /> })
                                .collect_view()
                                .into_any()
                        }
                        // The task panel already says the task is gone.
                        Err(AppError::NotFound) => ().into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Transition>
            <CommentBox task_id on_posted=reload />
        </section>
    }
}

#[component]
fn CommentItem(
    comment: Comment,
    on_deleted: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let current = expect_context::<CurrentMember>();
    let comment_id = comment.id;
    let author_id = comment.author.id;
    let confirm = use_confirm(move || delete_comment(comment_id), on_deleted);

    let delete_button = move || {
        Suspend::new(async move {
            let is_author = matches!(current.0.await, Ok(Some(m)) if m.id == author_id);
            is_author.then(|| {
                view! {
                    <button
                        class="icon-button icon-danger comment-delete"
                        data-tip="Delete comment"
                        aria-label="Delete comment"
                        on:click=move |_| confirm.ask()
                    >
                        <Icon name=IconName::Delete />
                    </button>
                    <ConfirmDialog
                        confirm
                        title="Delete this comment?"
                        message="Your comment will be removed for everyone. This can't be undone."
                            .to_string()
                        confirm_label="Delete comment"
                    />
                }
            })
        })
    };

    view! {
        <div class="comment">
            <div class="img">
                <Avatar member=comment.author.clone() />
            </div>
            <div class="body">
                <div class="comment-meta">
                    <h2>{comment.author.username.clone()}</h2>
                    <time datetime=comment.created_at.clone() title=comment.created_at.clone()>
                        {comment.posted_ago.clone()}
                    </time>
                    <Suspense>{delete_button}</Suspense>
                </div>
                <p class="comment-body">{comment.body.clone()}</p>
            </div>
        </div>
    }
}

#[component]
fn CommentBox(task_id: i64, on_posted: impl Fn() + Copy + Send + Sync + 'static) -> impl IntoView {
    let body = RwSignal::new(String::new());
    let error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let text = body.get_untracked();
        leptos::task::spawn_local(async move {
            match add_comment(task_id, text).await {
                Ok(_) => {
                    body.set(String::new());
                    busy.set(false);
                    on_posted();
                }
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let field_error = move || error.with(|e| e.as_ref()?.for_field(Field::Body));
    let banner = move || error.with(|e| e.clone().filter(|e| !e.is_field_error()));
    let remaining = move || COMMENT_MAX as i64 - body.with(|b| b.chars().count()) as i64;

    view! {
        <form class="comment-box" on:submit=on_submit novalidate>
            <div class="input-row">
                <textarea
                    rows="3"
                    name="body"
                    placeholder="Write a comment..."
                    aria-label="New comment"
                    maxlength=COMMENT_MAX.to_string()
                    prop:value=body
                    on:input=move |ev| body.set(event_target_value(&ev))
                ></textarea>
            </div>
            <FieldError message=Signal::derive(field_error) />
            {move || banner().map(|error| view! { <ErrorMessage error /> })}
            <div class="comment-box-actions">
                <button
                    type="submit"
                    class="icon-button primary"
                    disabled=move || busy.get()
                    aria-busy=move || busy.get().to_string()
                    data-tip=move || if busy.get() { "Posting..." } else { "Post comment" }
                    aria-label="Post comment"
                >
                    <Icon name=IconName::Send />
                </button>
                <Show when=move || { remaining() < 200 }>
                    <span class="muted">{remaining} " characters left"</span>
                </Show>
            </div>
        </form>
    }
}
