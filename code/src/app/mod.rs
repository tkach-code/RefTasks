pub mod about;
pub mod artifacts;
pub mod auth;
pub mod avatar;
pub mod comments;
pub mod dialog;
mod dom;
pub mod drawing;
pub mod filters;
pub mod focus;
pub mod icons;
pub mod live;
pub mod passkey;
pub mod profile;
pub mod share;
pub mod split;
pub mod tasks;
pub mod tooltip;

use leptos::prelude::*;
use leptos_meta::{HashedStylesheet, MetaTags, Title, provide_meta_context};
use leptos_router::{
    ParamSegment, StaticSegment,
    components::{Outlet, ParentRoute, Route, Router, Routes},
};

use auth::{SignInPage, SignUpPage, current_member};
use avatar::AvatarMenu;
use icons::{Icon, IconName};
use tasks::{EditTaskPage, NewTaskPage, NoPanel, TaskBoard, TaskDetailPage};

/// The HTML document the server renders around the app.
pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
                <link rel="preconnect" href="https://fonts.googleapis.com" />
                <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="" />
                <link
                    rel="stylesheet"
                    href="https://fonts.googleapis.com/css2?family=Open+Sans:wght@300;500;600;700&display=swap"
                />
                // Hashed name (see `hash-files` in Cargo.toml), so caches never serve an old one.
                <HashedStylesheet options=options.clone() id="leptos" />
                <AutoReload options=options.clone() />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();

    view! {
        <Title text="Task Board" />
        <Router>
            <Routes fallback=|| view! { <NotFound /> }>
                <Route path=StaticSegment("sign-in") view=SignInPage />
                <Route path=StaticSegment("sign-up") view=SignUpPage />
                <Route path=(StaticSegment("s"), ParamSegment("token")) view=share::SharePage />
                <ParentRoute path=StaticSegment("") view=Frame>
                    <Route path=StaticSegment("profile") view=profile::ProfilePage />
                    <Route path=StaticSegment("about") view=about::AboutPage />
                    <Route
                        path=(
                            StaticSegment("tasks"),
                            ParamSegment("id"),
                            StaticSegment("artifacts"),
                            ParamSegment("artifact_id"),
                        )
                        view=artifacts::ArtifactPage
                    />
                    <ParentRoute path=StaticSegment("") view=TaskBoard>
                        <Route path=StaticSegment("") view=NoPanel />
                        <Route path=(StaticSegment("tasks"), StaticSegment("new")) view=NewTaskPage />
                        <Route path=(StaticSegment("tasks"), ParamSegment("id")) view=TaskDetailPage />
                        <Route
                            path=(StaticSegment("tasks"), ParamSegment("id"), StaticSegment("edit"))
                            view=EditTaskPage
                        />
                    </ParentRoute>
                </ParentRoute>
            </Routes>
        </Router>
        <tooltip::Tooltip />
    }
}

/// The signed-in member, loaded once by the frame and shared with every page in it.
#[derive(Clone, Copy)]
pub struct CurrentMember(
    pub Resource<Result<Option<crate::shared::Member>, crate::shared::AppError>>,
);

/// The frame around every signed-in page. The server only serves these pages to
/// signed-in members (see `server::auth::require_sign_in`).
#[component]
fn Frame() -> impl IntoView {
    let member = Resource::new(|| (), |_| current_member());
    provide_context(CurrentMember(member));
    provide_context(filters::FiltersOpen(RwSignal::new(false)));
    view! {
        <div class="app-frame">
            <ActionBar member />
            <main class="app-content">
                <Outlet />
            </main>
        </div>
    }
}

#[component]
fn ActionBar(
    member: Resource<Result<Option<crate::shared::Member>, crate::shared::AppError>>,
) -> impl IntoView {
    let location = leptos_router::hooks::use_location();
    // The plain Board: the list with no task, form or other page open.
    let on_board = move || location.pathname.get() == "/";
    let on_about = move || location.pathname.get() == "/about";
    view! {
        <nav class="action-bar">
            <div class="action-bar-start">
                <a
                    class="action-button"
                    class:active=on_board
                    href=filters::keep_view("/")
                    data-tip="Board"
                    aria-label="Board"
                    aria-current=move || on_board().then_some("page")
                >
                    <Icon name=IconName::Home />
                </a>
                <a class="action-button" href=filters::keep_view("/tasks/new") data-tip="New task" aria-label="New task">
                    <Icon name=IconName::NewTask />
                </a>
            </div>
            <div class="action-bar-end">
                <a
                    class="action-button"
                    class:active=on_about
                    href="/about"
                    data-tip="About"
                    aria-label="About"
                    aria-current=move || on_about().then_some("page")
                >
                    <Icon name=IconName::Info />
                </a>
                <filters::FilterButton />
                <Suspense>
                    {move || Suspend::new(async move {
                        member.await.ok().flatten().map(|member| view! { <AvatarMenu member /> })
                    })}
                </Suspense>
            </div>
        </nav>
    }
}

#[component]
fn NotFound() -> impl IntoView {
    #[cfg(feature = "ssr")]
    {
        if let Some(resp) = use_context::<leptos_axum::ResponseOptions>() {
            resp.set_status(axum::http::StatusCode::NOT_FOUND);
        }
    }

    view! {
        <main class="auth-page">
            <section class="placeholder">
                <h1>"Page not found"</h1>
                <a class="icon-button" href="/" data-tip="Back to the board" aria-label="Back to the board">
                    <Icon name=IconName::Home />
                </a>
            </section>
        </main>
    }
}
