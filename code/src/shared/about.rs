//! What the About page shows about the project and where its README comes from.

use super::markdown::RepoBase;

/// The developer named on the About page.
pub const DEVELOPER: &str = "Andrii Tkach";

/// The project's repository on GitHub.
pub const REPO_URL: &str = "https://github.com/tkach-code/RefTasks";

/// The README, fetched fresh on every visit to the About page.
pub const README_URL: &str =
    "https://raw.githubusercontent.com/tkach-code/RefTasks/refs/heads/main/README.md";

/// Where the README's relative links and images point.
pub const README_BASE: RepoBase = RepoBase {
    links: "https://github.com/tkach-code/RefTasks/blob/main/",
    images: "https://raw.githubusercontent.com/tkach-code/RefTasks/main/",
};
