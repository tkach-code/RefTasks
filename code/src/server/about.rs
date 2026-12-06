//! The About page's README: fetched from GitHub on every visit, never stored.

use std::time::Duration;

use reqwest::Client;

use super::internal;
use crate::shared::AppError;
use crate::shared::about::{README_BASE, README_URL};
use crate::shared::markdown::{Images, to_html_in_repo};

/// How long a README fetch may take before the page shows without it.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The one HTTP client for outside requests, built at startup and shared.
pub fn client() -> reqwest::Result<Client> {
    Client::builder()
        .timeout(TIMEOUT)
        .user_agent(concat!("task-board/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// The README as safe HTML, with its relative links and images pointing into the repo.
/// A failure is logged and reaches the member only as `Internal`.
pub async fn readme_html(client: &Client) -> Result<String, AppError> {
    let markdown = client
        .get(README_URL)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| internal(format!("README fetch: {e}")))?
        .text()
        .await
        .map_err(|e| internal(format!("README read: {e}")))?;
    Ok(to_html_in_repo(&markdown, Images::Shown, README_BASE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reaches GitHub, so it only runs on request: `cargo test --features ssr -- --ignored readme`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn fetches_and_renders_the_readme() {
        let client = client().expect("client");
        let html = readme_html(&client).await.expect("README");
        assert!(html.contains('<'), "{html}");
    }
}
