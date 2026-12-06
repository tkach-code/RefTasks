//! Member avatars and the avatar menu.

use leptos::html;
use leptos::prelude::*;
use web_sys::HtmlElement;

use super::auth::sign_out;
use super::focus::{focus_while_open, move_between};
use super::icons::{Icon, IconName};
use super::passkey::go_to;
use crate::shared::{AvatarStyle, Member};

/// A round avatar drawn from the username in the member's chosen style and color.
#[component]
pub fn Avatar(member: Member, #[prop(optional)] large: bool) -> impl IntoView {
    let size = if large { " avatar-large" } else { "" };
    let style = format!("--avatar-hue: {}", member.avatar_hue());
    let title = member.username.clone();
    match member.avatar.style {
        AvatarStyle::Initials => view! {
            <span class=format!("avatar{size}") style=style title=title aria-hidden="true">
                {member.initials()}
            </span>
        }
        .into_any(),
        AvatarStyle::Letter => view! {
            <span class=format!("avatar avatar-letter{size}") style=style title=title aria-hidden="true">
                {member.letter()}
            </span>
        }
        .into_any(),
        AvatarStyle::Pattern => {
            let d = pattern_path(&member.avatar_pattern());
            view! {
                <span class=format!("avatar avatar-pattern{size}") style=style title=title aria-hidden="true">
                    <svg viewBox="0 0 7 7" xmlns="http://www.w3.org/2000/svg" shape-rendering="crispEdges">
                        <path d=d></path>
                    </svg>
                </span>
            }
            .into_any()
        }
    }
}

/// One SVG path of unit squares for a pattern's cells (column, row) in a 5x5 grid, drawn
/// with a margin of one cell in a 7x7 view box.
fn pattern_path(cells: &[(u8, u8)]) -> String {
    cells
        .iter()
        .map(|(col, row)| format!("M{} {}h1v1h-1z", col + 1, row + 1))
        .collect()
}

/// The signed-in member's avatar; opens a menu with Sign out.
#[component]
pub fn AvatarMenu(member: Member) -> impl IntoView {
    let open = RwSignal::new(false);
    let signing_out = RwSignal::new(false);
    let failed = RwSignal::new(false);

    let on_sign_out = move |_| {
        signing_out.set(true);
        failed.set(false);
        leptos::task::spawn_local(async move {
            match sign_out().await {
                Ok(()) => go_to("/sign-in"),
                Err(_) => {
                    signing_out.set(false);
                    failed.set(true);
                }
            }
        });
    };

    // The first item takes focus when the menu opens; the arrow keys move between the
    // items, Escape closes it, and focus goes back to the avatar.
    let profile_item = NodeRef::<html::A>::new();
    let export_item = NodeRef::<html::A>::new();
    let sign_out_item = NodeRef::<html::Button>::new();
    focus_while_open(open, move || profile_item.get().map(HtmlElement::from));
    let on_menu_key = move |ev: leptos::ev::KeyboardEvent| {
        if ev.key() == "Escape" {
            open.set(false);
            return;
        }
        move_between(
            &ev,
            &[
                profile_item.get_untracked().map(HtmlElement::from),
                export_item.get_untracked().map(HtmlElement::from),
                sign_out_item.get_untracked().map(HtmlElement::from),
            ],
        );
    };

    let menu_member = member.clone();
    view! {
        <div class="avatar-menu">
            <button
                class="avatar-button"
                aria-haspopup="menu"
                aria-expanded=move || open.get().to_string()
                data-tip="Account"
                aria-label="Account"
                on:click=move |_| open.update(|o| *o = !*o)
            >
                <Avatar member=member />
            </button>
            <Show when=move || open.get()>
                <div class="menu-backdrop" on:click=move |_| open.set(false)></div>
                <div class="menu" role="menu" on:keydown=on_menu_key>
                    <div class="menu-header">
                        <strong>{menu_member.username.clone()}</strong>
                        <span>{menu_member.email.clone()}</span>
                    </div>
                    <a
                        class="menu-item"
                        role="menuitem"
                        node_ref=profile_item
                        href="/profile"
                        on:click=move |_| open.set(false)
                    >
                        <Icon name=IconName::User />
                        "Profile"
                    </a>
                    // `download`: the router leaves it to the browser, which saves the zip.
                    <a
                        class="menu-item"
                        role="menuitem"
                        node_ref=export_item
                        href=crate::shared::live::EXPORT_PATH
                        download=""
                        data-tip="Download every task, its comments and its artifacts as a zip"
                        on:click=move |_| open.set(false)
                    >
                        <Icon name=IconName::Export />
                        "Export all data"
                    </a>
                    <button
                        class="menu-item"
                        role="menuitem"
                        node_ref=sign_out_item
                        disabled=move || signing_out.get()
                        on:click=on_sign_out
                    >
                        <Icon name=IconName::SignOut />
                        {move || if signing_out.get() { "Signing out..." } else { "Sign out" }}
                    </button>
                    <Show when=move || failed.get()>
                        <p class="menu-error">"Could not sign out. Try again."</p>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::pattern_path;
    use crate::shared::member::avatar_pattern;

    #[test]
    fn the_pattern_path_draws_each_cell_inside_the_margin() {
        assert_eq!(pattern_path(&[]), "");
        assert_eq!(
            pattern_path(&[(0, 0), (4, 2)]),
            "M1 1h1v1h-1zM5 3h1v1h-1z",
            "cells shift by one for the margin"
        );
        // A real username's pattern: one square per cell, all inside the 7x7 view box.
        let cells = avatar_pattern("alice");
        let path = pattern_path(&cells);
        assert_eq!(path.matches('M').count(), cells.len());
        for square in path.split('M').skip(1) {
            let (x, y) = square.trim_end_matches("h1v1h-1z").split_once(' ').unwrap();
            let (x, y): (u8, u8) = (x.parse().unwrap(), y.parse().unwrap());
            assert!((1..=5).contains(&x) && (1..=5).contains(&y), "{square}");
        }
    }
}
