//! Sign-up, sign-in and sign-out: server functions and pages.

use crate::shared::Field;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::server_fn::codec::Json;
use leptos_router::hooks::use_query_map;
use webauthn_rs_proto::{
    CreationChallengeResponse, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse,
};

use super::passkey::{self, go_to};
use crate::shared::paths::{percent_encode, safe_next};
use crate::shared::{AppError, Member};

// ---------- Server functions ----------

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

/// The signed-in member, or `None` for visitors.
#[server(endpoint = "current_member")]
pub async fn current_member() -> Result<Option<Member>, AppError> {
    use crate::server::{auth, members};
    let session = ssr::session().await?;
    match auth::signed_in_member_id(&session).await? {
        Some(id) => members::get_member(&ssr::pool()?, id).await,
        None => Ok(None),
    }
}

/// Step 1 of sign-up: check the details and get a passkey challenge for the browser.
#[server(endpoint = "start_sign_up", input = Json)]
pub async fn start_sign_up(
    username: String,
    email: String,
) -> Result<CreationChallengeResponse, AppError> {
    use crate::server::{auth, members};
    ssr::attempts()?.try_start(&email, std::time::Instant::now())?;
    let session = ssr::session().await?;
    let (challenge, pending) =
        members::start_sign_up(&ssr::pool()?, &*ssr::webauthn()?, &username, &email).await?;
    auth::hold_pending(&session, auth::PENDING_SIGN_UP, pending).await?;
    Ok(challenge)
}

/// Step 2 of sign-up: verify the passkey the browser created, create the member, sign in.
#[server(endpoint = "finish_sign_up", input = Json)]
pub async fn finish_sign_up(credential: RegisterPublicKeyCredential) -> Result<(), AppError> {
    use crate::server::{auth, internal, members};
    let session = ssr::session().await?;
    let pending: members::PendingSignUp = session
        .remove(auth::PENDING_SIGN_UP)
        .await
        .map_err(internal)?
        .ok_or_else(|| AppError::Passkey("This sign-up has expired. Please start again.".into()))?;
    let member =
        members::finish_sign_up(&ssr::pool()?, &*ssr::webauthn()?, pending, &credential).await?;
    auth::start_session(&session, member.id).await
}

/// Step 1 of sign-in: find the member by email and get a passkey challenge.
#[server(endpoint = "start_sign_in", input = Json)]
pub async fn start_sign_in(email: String) -> Result<RequestChallengeResponse, AppError> {
    use crate::server::{auth, members};
    ssr::attempts()?.try_start(&email, std::time::Instant::now())?;
    let session = ssr::session().await?;
    let (challenge, pending) =
        members::start_sign_in(&ssr::pool()?, &*ssr::webauthn()?, &email).await?;
    auth::hold_pending(&session, auth::PENDING_SIGN_IN, pending).await?;
    Ok(challenge)
}

/// Step 2 of sign-in: verify the passkey the browser used and sign in.
#[server(endpoint = "finish_sign_in", input = Json)]
pub async fn finish_sign_in(credential: PublicKeyCredential) -> Result<(), AppError> {
    use crate::server::{auth, internal, members};
    let session = ssr::session().await?;
    let pending: members::PendingSignIn = session
        .remove(auth::PENDING_SIGN_IN)
        .await
        .map_err(internal)?
        .ok_or_else(|| AppError::Passkey("This sign-in has expired. Please try again.".into()))?;
    let member =
        members::finish_sign_in(&ssr::pool()?, &*ssr::webauthn()?, pending, &credential).await?;
    auth::start_session(&session, member.id).await
}

#[server(endpoint = "sign_out")]
pub async fn sign_out() -> Result<(), AppError> {
    crate::server::auth::end_session(&ssr::session().await?).await
}

// ---------- Pages ----------

/// The whole sign-up flow as the browser sees it.
async fn sign_up(username: String, email: String) -> Result<(), AppError> {
    let challenge = start_sign_up(username, email).await?;
    let credential = passkey::create(challenge)
        .await
        .map_err(|e| AppError::Passkey(e.message("No account was created.")))?;
    finish_sign_up(credential).await
}

/// The whole sign-in flow as the browser sees it.
async fn sign_in(email: String) -> Result<(), AppError> {
    let challenge = start_sign_in(email).await?;
    let credential = passkey::use_passkey(challenge)
        .await
        .map_err(|e| AppError::Passkey(e.message("You are not signed in.")))?;
    finish_sign_in(credential).await
}

#[component]
pub fn SignUpPage() -> impl IntoView {
    let username = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);
    let query = use_query_map();

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let next = safe_next(query.with_untracked(|q| q.get("next")));
        let (u, e) = (username.get_untracked(), email.get_untracked());
        leptos::task::spawn_local(async move {
            match sign_up(u, e).await {
                Ok(()) => go_to(&next),
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let field_error = move |name: Field| error.with(|e| e.as_ref()?.for_field(name));
    let banner = move || {
        error.with(|e| {
            e.as_ref()
                .filter(|e| !e.is_field_error())
                .map(|e| e.to_string())
        })
    };
    let sign_in_href = move || match query.with(|q| q.get("next")) {
        Some(next) => format!("/sign-in?next={}", percent_encode(&next)),
        None => "/sign-in".to_string(),
    };

    view! {
        <AuthLayout title="Create your account">
            <form class="auth-form" on:submit=on_submit novalidate>
                <label class="field">
                    <span>"Username"</span>
                    <input
                        type="text"
                        name="username"
                        autocomplete="username"
                        placeholder="3-32 letters, digits, _ or -"
                        required
                        prop:value=username
                        on:input=move |ev| username.set(event_target_value(&ev))
                    />
                    <FieldError message=Signal::derive(move || field_error(Field::Username)) />
                </label>
                <label class="field">
                    <span>"Email"</span>
                    <input
                        type="email"
                        name="email"
                        autocomplete="email"
                        placeholder="you@example.com"
                        required
                        prop:value=email
                        on:input=move |ev| email.set(event_target_value(&ev))
                    />
                    <FieldError message=Signal::derive(move || field_error(Field::Email)) />
                </label>
                <Show when=move || banner().is_some()>
                    <p class="form-error" role="alert">{banner}</p>
                </Show>
                <button type="submit" class="primary" disabled=move || busy.get()>
                    {move || if busy.get() { "Waiting for your passkey..." } else { "Sign up with a passkey" }}
                </button>
                <p class="auth-hint">
                    "Your browser will ask you to create a passkey. No password is needed."
                </p>
            </form>
            <p class="auth-switch">
                "Already have an account? " <a href=sign_in_href>"Sign in"</a>
            </p>
        </AuthLayout>
    }
}

#[component]
pub fn SignInPage() -> impl IntoView {
    let email = RwSignal::new(String::new());
    let error = RwSignal::new(None::<AppError>);
    let busy = RwSignal::new(false);
    let query = use_query_map();

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let next = safe_next(query.with_untracked(|q| q.get("next")));
        let address = email.get_untracked();
        leptos::task::spawn_local(async move {
            match sign_in(address).await {
                Ok(()) => go_to(&next),
                Err(err) => {
                    error.set(Some(err));
                    busy.set(false);
                }
            }
        });
    };

    let field_error = move || error.with(|e| e.as_ref()?.for_field(Field::Email));
    let banner = move || {
        error.with(|e| {
            e.as_ref()
                .filter(|e| !e.is_field_error())
                .map(|e| e.to_string())
        })
    };
    let sign_up_href = move || match query.with(|q| q.get("next")) {
        Some(next) => format!("/sign-up?next={}", percent_encode(&next)),
        None => "/sign-up".to_string(),
    };

    view! {
        <AuthLayout title="Sign in">
            <form class="auth-form" on:submit=on_submit novalidate>
                <label class="field">
                    <span>"Email"</span>
                    <input
                        type="email"
                        name="email"
                        autocomplete="email webauthn"
                        placeholder="you@example.com"
                        required
                        prop:value=email
                        on:input=move |ev| email.set(event_target_value(&ev))
                    />
                    <FieldError message=Signal::derive(field_error) />
                </label>
                <Show when=move || banner().is_some()>
                    <p class="form-error" role="alert">{banner}</p>
                </Show>
                <button type="submit" class="primary" disabled=move || busy.get()>
                    {move || if busy.get() { "Waiting for your passkey..." } else { "Sign in with a passkey" }}
                </button>
                <p class="auth-hint">"Your browser will ask you to confirm with your passkey."</p>
            </form>
            <p class="auth-switch">"New here? " <a href=sign_up_href>"Create an account"</a></p>
        </AuthLayout>
    }
}

#[component]
fn AuthLayout(title: &'static str, children: Children) -> impl IntoView {
    view! {
        <main class="auth-page">
            <section class="auth-card">
                <h1 class="brand">"Task Board"</h1>
                <h2>{title}</h2>
                {children()}
            </section>
        </main>
    }
}

#[component]
pub fn FieldError(message: Signal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || message.get().is_some()>
            <span class="field-error" role="alert">{move || message.get()}</span>
        </Show>
    }
}
