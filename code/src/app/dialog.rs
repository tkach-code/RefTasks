//! A confirmation dialog in the app's style (never the browser's built-in confirm).

use leptos::html;
use leptos::prelude::*;
use web_sys::HtmlElement;

use super::focus::{focus_while_open, keep_tab_inside};
use crate::shared::AppError;

/// A "delete this?" flow: whether its dialog is open, whether the action is running, and
/// what went wrong. Make one with `use_confirm`, open it with `ask`, and give it to a
/// `ConfirmDialog`.
#[derive(Clone, Copy)]
pub struct Confirm {
    open: RwSignal<bool>,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    run: Callback<()>,
}

impl Confirm {
    /// Open the dialog, clearing any earlier error.
    pub fn ask(self) {
        self.error.set(None);
        self.open.set(true);
    }
}

/// Ask before running `action`. When it succeeds, or finds the thing already gone
/// (`NotFound`), the dialog closes and `on_done` runs; any other error shows in the dialog.
pub fn use_confirm<Fut>(
    action: impl Fn() -> Fut + Copy + Send + Sync + 'static,
    on_done: impl Fn() + Clone + Send + Sync + 'static,
) -> Confirm
where
    Fut: std::future::Future<Output = Result<(), AppError>> + 'static,
{
    let open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let run = Callback::new(move |()| {
        busy.set(true);
        error.set(None);
        let on_done = on_done.clone();
        leptos::task::spawn_local(async move {
            match action().await {
                Ok(()) | Err(AppError::NotFound) => {
                    open.set(false);
                    busy.set(false);
                    on_done();
                }
                Err(err) => {
                    error.set(Some(err.to_string()));
                    busy.set(false);
                }
            }
        });
    });
    Confirm {
        open,
        busy,
        error,
        run,
    }
}

/// A modal asking to confirm something destructive. Escape, Cancel or a click outside
/// closes it. `confirm`'s action runs when the member confirms; while it runs the
/// buttons wait.
/// Cancel takes focus when it opens, Tab stays inside, and focus goes back to whatever
/// opened it when it closes.
#[component]
pub fn ConfirmDialog(
    confirm: Confirm,
    title: &'static str,
    #[prop(into)] message: Signal<String>,
    confirm_label: &'static str,
) -> impl IntoView {
    let Confirm {
        open,
        busy,
        error,
        run: on_confirm,
    } = confirm;
    let close = move || {
        if !busy.get_untracked() {
            open.set(false);
        }
    };
    let confirm_button = NodeRef::<html::Button>::new();
    let cancel_button = NodeRef::<html::Button>::new();
    // `autofocus` doesn't work on something added after the page loaded.
    focus_while_open(open, move || cancel_button.get().map(HtmlElement::from));
    view! {
        <Show when=move || open.get()>
            <div class="dialog-backdrop" on:click=move |_| close()>
                <div
                    class="dialog"
                    role="alertdialog"
                    aria-modal="true"
                    aria-labelledby="dialog-title"
                    on:click=|ev| ev.stop_propagation()
                    on:keydown=move |ev| {
                        if ev.key() == "Escape" {
                            close();
                        }
                        keep_tab_inside(
                            &ev,
                            confirm_button.get_untracked().map(HtmlElement::from),
                            cancel_button.get_untracked().map(HtmlElement::from),
                        );
                    }
                >
                    <h2 id="dialog-title">{title}</h2>
                    <p>{move || message.get()}</p>
                    <Show when=move || error.get().is_some()>
                        <p class="form-error" role="alert">{move || error.get()}</p>
                    </Show>
                    <div class="dialog-buttons">
                        <button
                            class="danger"
                            node_ref=confirm_button
                            disabled=move || busy.get()
                            on:click=move |_| on_confirm.run(())
                        >
                            {move || if busy.get() { "Working..." } else { confirm_label }}
                        </button>
                        <button
                            class="button-secondary"
                            node_ref=cancel_button
                            disabled=move || busy.get()
                            on:click=move |_| close()
                        >
                            "Cancel"
                        </button>
                    </div>
                </div>
            </div>
        </Show>
    }
}
