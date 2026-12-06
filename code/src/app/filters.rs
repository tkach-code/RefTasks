//! Filters and sort for the task list. They live in the page address
//! (`?status=new,pending&assignee=me&sort=due`), so a view can be bookmarked,
//! survives a reload, and is kept while moving between the list and a task.

use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate, use_query_map};

use super::icons::{Icon, IconName};
use super::tasks::list_members;
use crate::shared::{AssigneeFilter, SortBy, Status, TaskQuery};

/// The filters and sort in the current address.
pub fn use_task_query() -> Memo<TaskQuery> {
    let params = use_query_map();
    Memo::new(move |_| params.with(|p| TaskQuery::from_params(|key| p.get(key))))
}

/// `path` with the view's query string, if there is one.
pub fn with_query(path: &str, query: &TaskQuery) -> String {
    match query.to_query_string() {
        qs if qs.is_empty() => path.to_string(),
        qs => format!("{path}?{qs}"),
    }
}

/// A link target that keeps the current filters and sort.
pub fn keep_view(path: impl Into<String>) -> impl Fn() -> String + Clone + Send + Sync + 'static {
    let query = use_task_query();
    let path = path.into();
    move || with_query(&path, &query.get())
}

/// Whether the mobile filter sheet is open. Provided by the frame.
#[derive(Clone, Copy)]
pub struct FiltersOpen(pub RwSignal<bool>);

fn filters_open() -> RwSignal<bool> {
    use_context::<FiltersOpen>()
        .map(|f| f.0)
        .unwrap_or_else(|| RwSignal::new(false))
}

/// The filters and sort, behind the funnel in the action bar: a popover beside the side
/// bar on desktop, a sheet sliding up from the bottom on phones.
#[component]
pub fn FilterBar() -> impl IntoView {
    let query = use_task_query();
    let open = filters_open();
    let location = use_location();
    let navigate = use_navigate();
    let members = Resource::new(|| (), |_| list_members());
    // Opening moves the keyboard to the first status; closing gives it back.
    let group = NodeRef::<leptos::html::Div>::new();
    super::focus::focus_while_open(open, move || {
        use leptos::wasm_bindgen::JsCast;
        if !open.get() {
            return None;
        }
        group
            .get()?
            .first_element_child()?
            .dyn_into::<web_sys::HtmlElement>()
            .ok()
    });

    // Replace the address (no new history entry per click); the list reloads from it.
    let apply = Callback::new(move |next: TaskQuery| {
        let path = location.pathname.get_untracked();
        navigate(
            &with_query(&path, &next),
            NavigateOptions {
                replace: true,
                scroll: false,
                ..Default::default()
            },
        );
    });
    let update = move |change: &dyn Fn(&mut TaskQuery)| {
        let mut next = query.get_untracked();
        change(&mut next);
        apply.run(next);
    };

    let status_chips = Status::ALL
        .into_iter()
        .map(|status| {
            let active = move || query.with(|q| q.statuses.contains(&status));
            view! {
                <button
                    type="button"
                    class=format!("filter-chip filter-chip-{}", status.css())
                    class:active=active
                    aria-pressed=move || active().to_string()
                    aria-label=status.label()
                    data-tip=status.label()
                    on:click=move |_| update(&|q| q.toggle_status(status))
                >
                    <Icon name=status.into() />
                </button>
            }
        })
        .collect_view();

    let assignee_value =
        move || query.with(|q| q.assignee.map(AssigneeFilter::as_param).unwrap_or_default());
    let on_assignee = move |ev| {
        let value = event_target_value(&ev);
        update(&|q| q.assignee = AssigneeFilter::parse(&value));
    };
    let on_sort = move |ev| {
        let value = event_target_value(&ev);
        update(&|q| q.sort = SortBy::parse(&value).unwrap_or_default());
    };

    view! {
        <div class="filter-backdrop" class:open=move || open.get() on:click=move |_| open.set(false)></div>
        <div
            class="filter-bar"
            class:open=move || open.get()
            role="region"
            aria-label="Filters and sort"
            on:keydown=move |ev| {
                if ev.key() == "Escape" {
                    open.set(false);
                }
            }
        >
            <div class="filter-sheet-header">
                <h2>"Filters"</h2>
                <Show when=move || query.with(TaskQuery::is_filtered)>
                    <button
                        type="button"
                        class="icon-button"
                        data-tip="Clear filters"
                        aria-label="Clear filters"
                        on:click=move |_| {
                            update(&|q| {
                                q.statuses.clear();
                                q.assignee = None;
                            })
                        }
                    >
                        <Icon name=IconName::FilterOff />
                    </button>
                </Show>
                <button
                    type="button"
                    class="icon-button"
                    data-tip="Close"
                    aria-label="Close filters"
                    on:click=move |_| open.set(false)
                >
                    <Icon name=IconName::Close />
                </button>
            </div>
            <div class="filter-group" role="group" aria-label="Status" node_ref=group>
                {status_chips}
            </div>
            <label class="filter-field">
                <span>"Assignee"</span>
                // Each option sets both the `selected` attribute (for the server's HTML)
                // and the property: once a person has picked an option, browsers ignore
                // later attribute changes, so after Back to an address with other filters
                // the select would show a stale choice.
                <select on:change=on_assignee>
                    <option
                        value=""
                        selected=move || assignee_value().is_empty()
                        prop:selected=move || assignee_value().is_empty()
                    >
                        "Anyone"
                    </option>
                    <option
                        value="me"
                        selected=move || assignee_value() == "me"
                        prop:selected=move || assignee_value() == "me"
                    >
                        "Me"
                    </option>
                    <Suspense>
                        {move || Suspend::new(async move {
                            members
                                .await
                                .unwrap_or_default()
                                .into_iter()
                                .map(|member| {
                                    let value = member.id.to_string();
                                    let selected = {
                                        let value = value.clone();
                                        move || assignee_value() == value
                                    };
                                    view! {
                                        <option
                                            value=value
                                            selected=selected.clone()
                                            prop:selected=selected
                                        >
                                            {member.username}
                                        </option>
                                    }
                                })
                                .collect_view()
                        })}
                    </Suspense>
                </select>
            </label>
            <label class="filter-field">
                <span>"Sort"</span>
                <select on:change=on_sort>
                    {SortBy::ALL
                        .into_iter()
                        .map(|sort| {
                            view! {
                                <option
                                    value=sort.as_str()
                                    selected=move || query.with(|q| q.sort == sort)
                                    prop:selected=move || query.with(|q| q.sort == sort)
                                >
                                    {sort.label()}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            </label>
        </div>
    }
}

/// The action bar's funnel: opens the filters wherever the task list is on screen. It
/// carries a dot while any filter is on.
#[component]
pub fn FilterButton() -> impl IntoView {
    let open = filters_open();
    let query = use_task_query();
    let location = use_location();
    let path = move || location.pathname.get();
    // The list is on screen on the board and beside a task or a task form; on phones
    // only on the board itself (a panel covers it), so the funnel hides there in CSS.
    let on_board = move || {
        let path = path();
        path == "/" || (path.starts_with("/tasks/") && !path.contains("/artifacts/"))
    };
    view! {
        <Show when=on_board>
            <button
                class="filter-button"
                class:filtered=move || query.with(TaskQuery::is_filtered)
                class:active=move || open.get()
                class:beside-panel=move || path() != "/"
                data-tip=move || {
                    if query.with(TaskQuery::is_filtered) { "Filters and sort (on)" } else { "Filters and sort" }
                }
                aria-label="Filters and sort"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|o| *o = !*o)
            >
                <Icon name=IconName::Filter />
            </button>
        </Show>
    }
}

/// Shown when filters hide every task (the board itself isn't empty, or may not be).
#[component]
pub fn NoMatches() -> impl IntoView {
    let open = filters_open();
    view! {
        <div class="empty-state no-matches">
            <h2>"No tasks match these filters"</h2>
            <p>"Try other statuses or another assignee."</p>
            <a
                class="icon-button"
                href=keep_view_sort_only()
                data-tip="Clear filters"
                aria-label="Clear filters"
                on:click=move |_| open.set(false)
            >
                <Icon name=IconName::FilterOff />
            </a>
        </div>
    }
}

/// The list with the current sort but no filters.
fn keep_view_sort_only() -> impl Fn() -> String + Clone + Send + Sync + 'static {
    let query = use_task_query();
    move || {
        let sort = query.with(|q| q.sort);
        with_query(
            "/",
            &TaskQuery {
                sort,
                ..TaskQuery::default()
            },
        )
    }
}
