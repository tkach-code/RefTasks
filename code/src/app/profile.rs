//! The profile page: who you're signed in as, your avatar and your passkeys.

use leptos::ev::KeyboardEvent;
use leptos::html::Div;
use leptos::prelude::*;
use leptos::server_fn::codec::Json;
use webauthn_rs_proto::{CreationChallengeResponse, RegisterPublicKeyCredential};

use super::CurrentMember;
use super::avatar::Avatar;
use super::dom;
use super::icons::{Icon, IconName};
use super::passkey;
use super::tasks::ErrorMessage;
use crate::shared::member::PasskeyInfo;
use crate::shared::task::format_day;
use crate::shared::{AppError, AvatarChoice, AvatarColor, AvatarStyle, Member};

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

// ---------- Server functions ----------

#[server(endpoint = "set_avatar", input = Json)]
pub async fn set_avatar(avatar: AvatarChoice) -> Result<(), AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::members::set_avatar(&ssr::pool()?, member_id, avatar).await
}

#[server(endpoint = "list_passkeys")]
pub async fn list_passkeys() -> Result<Vec<PasskeyInfo>, AppError> {
    let member_id = ssr::member_id().await?;
    crate::server::members::list_passkeys(&ssr::pool()?, member_id).await
}

/// Step 1 of adding a passkey: get a challenge; the state waits in the session.
#[server(endpoint = "start_add_passkey")]
pub async fn start_add_passkey() -> Result<CreationChallengeResponse, AppError> {
    use crate::server::{auth, internal, members};
    let member_id = ssr::member_id().await?;
    let session = ssr::session().await?;
    let (challenge, pending) =
        members::start_add_passkey(&ssr::pool()?, &*ssr::webauthn()?, member_id).await?;
    session
        .insert(auth::PENDING_ADD_PASSKEY, pending)
        .await
        .map_err(internal)?;
    Ok(challenge)
}

/// Step 2 of adding a passkey: verify what the browser created and store it.
#[server(endpoint = "finish_add_passkey", input = Json)]
pub async fn finish_add_passkey(
    credential: RegisterPublicKeyCredential,
) -> Result<PasskeyInfo, AppError> {
    use crate::server::{auth, internal, members};
    let member_id = ssr::member_id().await?;
    let session = ssr::session().await?;
    let pending: members::PendingAddPasskey = session
        .remove(auth::PENDING_ADD_PASSKEY)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            AppError::Passkey("Adding this passkey has expired. Please try again.".into())
        })?;
    if pending.member_id != member_id {
        return Err(AppError::Unauthorized);
    }
    members::finish_add_passkey(&ssr::pool()?, &*ssr::webauthn()?, pending, &credential).await
}

/// The whole add-passkey flow as the browser sees it.
async fn add_passkey() -> Result<PasskeyInfo, AppError> {
    let challenge = start_add_passkey().await?;
    let credential = passkey::create(challenge)
        .await
        .map_err(|e| AppError::Passkey(e.message("No passkey was added.")))?;
    finish_add_passkey(credential).await
}

// ---------- Page ----------

#[component]
pub fn ProfilePage() -> impl IntoView {
    let current = expect_context::<CurrentMember>();
    // Outlives the details, which render anew when the member reloads after a save.
    let refocus = StoredValue::new(None::<(usize, usize)>);
    view! {
        <section class="profile" aria-labelledby="profile-title">
            <a class="icon-button panel-back" href="/" data-tip="Back to tasks" aria-label="Back to tasks">
                <Icon name=IconName::Back />
            </a>
            <h1 id="profile-title">"Profile"</h1>
            <Suspense fallback=|| view! { <p class="list-message">"Loading profile..."</p> }>
                {move || Suspend::new(async move {
                    match current.0.await {
                        Ok(Some(member)) => view! { <ProfileDetails member refocus /> }.into_any(),
                        Ok(None) => view! { <ErrorMessage error=AppError::Unauthorized /> }.into_any(),
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Suspense>
        </section>
    }
}

#[component]
fn ProfileDetails(member: Member, refocus: StoredValue<Option<(usize, usize)>>) -> impl IntoView {
    let username = member.username.clone();
    let email = member.email.clone();
    view! {
        <div class="profile-card">
            <Avatar member=member.clone() large=true />
            <div class="profile-names">
                <h2>{username}</h2>
                <span>{email}</span>
                <p class="muted">"Your username and email can't be changed."</p>
            </div>
        </div>
        <AvatarPicker member refocus />
        <Passkeys />
    }
}

/// A style and a color, both drawn from the username; the choice shows everywhere avatars appear.
#[component]
fn AvatarPicker(member: Member, refocus: StoredValue<Option<(usize, usize)>>) -> impl IntoView {
    let current = expect_context::<CurrentMember>();
    let chosen = RwSignal::new(member.avatar);
    let saving = RwSignal::new(false);
    let error = RwSignal::new(None::<AppError>);

    let choose = move |choice: AvatarChoice| {
        if saving.get_untracked() || chosen.get_untracked() == choice {
            return;
        }
        let previous = chosen.get_untracked();
        chosen.set(choice);
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match set_avatar(choice).await {
                // Reload the signed-in member so the top bar shows the new avatar.
                Ok(()) => current.0.refetch(),
                Err(err) => {
                    chosen.set(previous);
                    error.set(Some(err));
                    refocus.set_value(None);
                }
            }
            saving.set(false);
        });
    };

    // Saving reloads the signed-in member, which renders this picker anew; the option
    // that had the keyboard gets it back once the new one is on the page.
    let groups = [NodeRef::<Div>::new(), NodeRef::<Div>::new()];
    let focus = move |group: usize, index: usize| {
        if let Some(element) = groups[group].get_untracked() {
            dom::focus_child(&element, index);
        }
    };
    Effect::new(move |_| {
        let ready = groups.iter().all(|g| g.get().is_some());
        if ready && let Some((group, index)) = refocus.get_value() {
            refocus.set_value(None);
            focus(group, index);
        }
    });
    let pick = move |group: usize, index: usize, choice: AvatarChoice| {
        if saving.get_untracked() || chosen.get_untracked() == choice {
            focus(group, index);
            return;
        }
        refocus.set_value(Some((group, index)));
        choose(choice);
        focus(group, index);
    };

    // One option button previewing the member's avatar with `choice`.
    let option = move |choice: Signal<AvatarChoice>, label: &'static str, group, index| {
        let member = member.clone();
        let selected = move || chosen.get() == choice.get();
        view! {
            <button
                type="button"
                class="avatar-option"
                class:selected=selected
                role="radio"
                aria-checked=move || selected().to_string()
                // One stop per group for Tab; the arrow keys move within it.
                tabindex=move || if selected() { "0" } else { "-1" }
                aria-label=label
                data-tip=label
                // Not disabled while saving: that would drop the keyboard's focus.
                // `pick` ignores clicks until the save is done.
                aria-busy=move || saving.get().to_string()
                on:click=move |_| pick(group, index, choice.get_untracked())
            >
                {move || {
                    let preview = Member {
                        avatar: choice.get(),
                        ..member.clone()
                    };
                    view! { <Avatar member=preview large=true /> }
                }}
            </button>
        }
    };

    let styles = AvatarStyle::ALL
        .into_iter()
        .enumerate()
        .map(|(index, style)| {
            let choice = Signal::derive(move || AvatarChoice {
                style,
                ..chosen.get()
            });
            option(choice, style.label(), STYLE, index)
        })
        .collect_view();
    let colors = AvatarColor::ALL
        .into_iter()
        .enumerate()
        .map(|(index, color)| {
            let choice = Signal::derive(move || AvatarChoice {
                color,
                ..chosen.get()
            });
            option(choice, color.label(), COLOR, index)
        })
        .collect_view();

    // Arrow keys, Home and End move a group's choice, as in a native radio group.
    let on_key = move |group: usize, ev: KeyboardEvent| {
        let current = chosen.get_untracked();
        let (at, count) = if group == STYLE {
            let at = AvatarStyle::ALL.iter().position(|s| *s == current.style);
            (at, AvatarStyle::ALL.len())
        } else {
            let at = AvatarColor::ALL.iter().position(|c| *c == current.color);
            (at, AvatarColor::ALL.len())
        };
        let Some(next) = radio_step(&ev.key(), at.unwrap_or(0), count) else {
            return;
        };
        ev.prevent_default();
        let choice = if group == STYLE {
            AvatarChoice {
                style: AvatarStyle::ALL[next],
                ..current
            }
        } else {
            AvatarChoice {
                color: AvatarColor::ALL[next],
                ..current
            }
        };
        pick(group, next, choice);
    };

    view! {
        <div class="profile-section">
            <h3>"Avatar"</h3>
            <p class="muted">"Drawn from your username. Pick a style and a color."</p>
            <span class="avatar-row-label" id="avatar-style-label">"Style"</span>
            <div
                class="avatar-options"
                role="radiogroup"
                aria-labelledby="avatar-style-label"
                node_ref=groups[STYLE]
                on:keydown=move |ev| on_key(STYLE, ev)
            >
                {styles}
            </div>
            <span class="avatar-row-label" id="avatar-color-label">"Color"</span>
            <div
                class="avatar-options avatar-colors"
                role="radiogroup"
                aria-labelledby="avatar-color-label"
                node_ref=groups[COLOR]
                on:keydown=move |ev| on_key(COLOR, ev)
            >
                {colors}
            </div>
            {move || error.get().map(|error| view! { <ErrorMessage error /> })}
        </div>
    }
}

/// The avatar picker's two radio groups.
const STYLE: usize = 0;
const COLOR: usize = 1;

/// Where a key moves a radio group's choice: `at` of `count` options. `None` for keys
/// that don't move it.
fn radio_step(key: &str, at: usize, count: usize) -> Option<usize> {
    match key {
        "ArrowRight" | "ArrowDown" => Some((at + 1) % count),
        "ArrowLeft" | "ArrowUp" => Some((at + count - 1) % count),
        "Home" => Some(0),
        "End" => Some(count - 1),
        _ => None,
    }
}

/// The member's passkeys, with a button to add one from this device.
#[component]
fn Passkeys() -> impl IntoView {
    let version = RwSignal::new(0u32);
    let passkeys = Resource::new(move || version.get(), |_| list_passkeys());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let added = RwSignal::new(false);

    let on_add = move |_| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        added.set(false);
        leptos::task::spawn_local(async move {
            match add_passkey().await {
                Ok(_) => {
                    added.set(true);
                    version.update(|v| *v += 1);
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    view! {
        <div class="profile-section">
            <h3>"Passkeys"</h3>
            <p class="muted">
                "You can sign in with any of these. Add one on another device, such as your phone, to sign in there too."
            </p>
            <Transition fallback=|| view! { <p class="muted">"Loading passkeys..."</p> }>
                {move || Suspend::new(async move {
                    match passkeys.await {
                        Ok(list) => {
                            view! {
                                <ul class="passkey-list">
                                    {list
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, passkey)| {
                                            let day = passkey
                                                .created_at
                                                .get(..10)
                                                .map(format_day)
                                                .unwrap_or_default();
                                            view! {
                                                <li>
                                                    <span class="passkey-name">"Passkey " {i + 1}</span>
                                                    <time datetime=passkey.created_at.clone()>
                                                        "Added " {day}
                                                    </time>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(error) => view! { <ErrorMessage error /> }.into_any(),
                    }
                })}
            </Transition>
            <Show when=move || error.get().is_some()>
                <p class="form-error" role="alert">{move || error.get()}</p>
            </Show>
            <Show when=move || added.get()>
                <p class="form-success" role="status">"Passkey added. You can now sign in with it."</p>
            </Show>
            <button
                type="button"
                class="icon-button primary"
                disabled=move || busy.get()
                aria-busy=move || busy.get().to_string()
                data-tip=move || {
                    if busy.get() { "Waiting for your passkey..." } else { "Add a passkey from this device" }
                }
                aria-label="Add a passkey"
                on:click=on_add
            >
                <Icon name=IconName::Plus />
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::radio_step;

    #[test]
    fn arrow_keys_move_round_a_radio_group() {
        assert_eq!(radio_step("ArrowRight", 0, 3), Some(1));
        assert_eq!(radio_step("ArrowDown", 2, 3), Some(0), "wraps to the first");
        assert_eq!(radio_step("ArrowLeft", 0, 3), Some(2), "wraps to the last");
        assert_eq!(radio_step("ArrowUp", 1, 3), Some(0));
        assert_eq!(radio_step("Home", 2, 3), Some(0));
        assert_eq!(radio_step("End", 0, 3), Some(2));
        assert_eq!(radio_step("a", 0, 3), None);
    }
}
