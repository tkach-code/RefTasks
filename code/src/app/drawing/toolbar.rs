//! The tools, colors and widths above the board.

use leptos::prelude::*;

use super::tool::Tool;
use crate::app::icons::{Icon, IconName};
use crate::shared::drawing::{COLORS, WIDTHS};

/// The toolbar. Colors and widths show `shown_color` and `shown_width`: the selected
/// shape's style, or what the next shape gets.
#[component]
pub fn DrawingToolbar(
    tool: RwSignal<Tool>,
    #[prop(into)] shown_color: Signal<String>,
    #[prop(into)] shown_width: Signal<f64>,
    on_tool: Callback<Tool>,
    on_color: Callback<&'static str>,
    on_width: Callback<f64>,
    /// A text shape is selected, so it can be edited.
    #[prop(into)]
    text_selected: Signal<bool>,
    #[prop(into)] any_selected: Signal<bool>,
    on_edit_text: Callback<()>,
    on_delete: Callback<()>,
    #[prop(into)] hint: Signal<&'static str>,
) -> impl IntoView {
    let tool_button = move |which: Tool| {
        view! {
            <button
                type="button"
                class="icon-button"
                class:active=move || tool.get() == which
                aria-pressed=move || (tool.get() == which).to_string()
                aria-label=which.label()
                data-tip=format!("{}: {}", which.label(), which.hint())
                on:click=move |_| on_tool.run(which)
            >
                <Icon name=which.icon() />
            </button>
        }
    };
    // Phones: colours and widths sit in a sheet behind one button (see main.css); on
    // desktop they are inline and this stays false.
    let style_open = RwSignal::new(false);
    let swatches = COLORS
        .into_iter()
        .map(|(name, value)| {
            view! {
                <button
                    type="button"
                    class="swatch"
                    class:active=move || shown_color.get() == value
                    aria-pressed=move || (shown_color.get() == value).to_string()
                    aria-label=name
                    data-tip=name
                    style=format!("--swatch: {value}")
                    on:click=move |_| {
                        on_color.run(value);
                        style_open.set(false);
                    }
                ></button>
            }
        })
        .collect_view();
    let widths = WIDTHS
        .into_iter()
        .map(|(value, name)| {
            view! {
                <button
                    type="button"
                    class="width-button"
                    class:active=move || shown_width.get() == value
                    aria-pressed=move || (shown_width.get() == value).to_string()
                    aria-label=name
                    data-tip=name
                    on:click=move |_| {
                        on_width.run(value);
                        style_open.set(false);
                    }
                >
                    <span style=format!("height: {value}px")></span>
                </button>
            }
        })
        .collect_view();
    view! {
        <div class="drawing-toolbar" role="toolbar" aria-label="Drawing tools">
            <div class="tool-group">{Tool::ALL.into_iter().map(tool_button).collect_view()}</div>
            // Phones only: the current colour and width, opening the sheet below.
            <button
                type="button"
                class="icon-button style-button"
                class:active=move || style_open.get()
                aria-label="Colour and width"
                aria-expanded=move || style_open.get().to_string()
                data-tip="Colour and width"
                on:click=move |_| style_open.update(|o| *o = !*o)
            >
                <span class="style-dot" style=move || format!("--swatch: {}", shown_color.get())></span>
            </button>
            <div class="style-backdrop" class:open=move || style_open.get() on:click=move |_| style_open.set(false)></div>
            <div
                class="style-groups"
                class:open=move || style_open.get()
                on:keydown=move |ev| {
                    if ev.key() == "Escape" {
                        style_open.set(false);
                    }
                }
            >
                <div class="tool-group" role="group" aria-label="Color">
                    {swatches}
                </div>
                <div class="tool-group" role="group" aria-label="Stroke width">
                    {widths}
                </div>
            </div>
            <div class="tool-group">
                <Show when=move || text_selected.get()>
                    <button
                        type="button"
                        class="icon-button"
                        aria-label="Edit text"
                        data-tip="Edit the selected text (or double-click it)"
                        on:click=move |_| on_edit_text.run(())
                    >
                        <Icon name=IconName::EditText />
                    </button>
                </Show>
                <Show when=move || any_selected.get()>
                    <button
                        type="button"
                        class="icon-button icon-danger"
                        aria-label="Delete"
                        data-tip="Delete the selected shape (Delete key)"
                        on:click=move |_| on_delete.run(())
                    >
                        <Icon name=IconName::Delete />
                    </button>
                </Show>
            </div>
            <span class="muted drawing-hint">{move || hint.get()}</span>
        </div>
    }
}
