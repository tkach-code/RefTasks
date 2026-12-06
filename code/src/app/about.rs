//! The About page: who made Task Board, and the project's README, fetched fresh from
//! GitHub on every visit.

use leptos::prelude::*;

use super::icons::{Icon, IconName};
use crate::shared::AppError;
use crate::shared::about::{DEVELOPER, REPO_URL};

#[cfg(feature = "ssr")]
use crate::server::context as ssr;

// ---------- Server functions ----------

/// The current year on the server's clock, for the copyright line.
#[server(endpoint = "about_year")]
pub async fn about_year() -> Result<i16, AppError> {
    ssr::member_id().await?;
    Ok(crate::server::clock::now().year())
}

/// The project's README as safe HTML, fetched from GitHub now.
#[server(endpoint = "about_readme")]
pub async fn about_readme() -> Result<String, AppError> {
    ssr::member_id().await?;
    crate::server::about::readme_html(&ssr::http()?).await
}

// ---------- Page ----------

#[component]
pub fn AboutPage() -> impl IntoView {
    let year = Resource::new(|| (), |_| about_year());
    let readme = Resource::new(|| (), |_| about_readme());
    view! {
        <section class="about" aria-labelledby="about-title">
            <a class="icon-button panel-back" href="/" data-tip="Back to tasks" aria-label="Back to tasks">
                <Icon name=IconName::Back />
            </a>
            <div class="about-card">
                <div class="about-names">
                    <h1 id="about-title">"Task Board"</h1>
                    <p>
                        "A shared board where a team tracks tasks, discusses them and works on documents and drawings together, live."
                    </p>
                    <p class="muted">
                        "Developed by " {DEVELOPER} " · © "
                        <Suspense>
                            {move || Suspend::new(async move { year.await.ok() })}
                        </Suspense>
                    </p>
                </div>
                <a
                    class="icon-button"
                    href=REPO_URL
                    target="_blank"
                    rel="noopener noreferrer"
                    data-tip="Project on GitHub"
                    aria-label="Project on GitHub"
                >
                    <Icon name=IconName::GitHub />
                </a>
            </div>
            <Suspense fallback=|| view! { <p class="muted about-readme-status">"Loading the README..."</p> }>
                {move || Suspend::new(async move {
                    match readme.await {
                        Ok(html) => view! { <div class="markdown about-readme" inner_html=html></div> }.into_any(),
                        Err(_) => view! {
                            <p class="muted about-readme-status" role="status">
                                "Couldn't load the README right now. "
                                <a href=REPO_URL target="_blank" rel="noopener noreferrer">"Read it on GitHub"</a>
                                "."
                            </p>
                        }
                        .into_any(),
                    }
                })}
            </Suspense>
        </section>
    }
}
