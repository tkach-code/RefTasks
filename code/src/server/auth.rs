//! Passkey setup, sessions, and the sign-in guard for pages.

use axum::{
    extract::Request,
    http::{Method, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use tower_sessions::{
    Expiry, Session, SessionManagerLayer,
    cookie::{SameSite, time},
};
use tower_sessions_sqlx_store::SqliteStore;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder};

use super::config::Config;
use super::internal;
use crate::shared::AppError;
use crate::shared::paths::percent_encode;

/// Sessions end after this long without a visit.
pub const SESSION_INACTIVITY_DAYS: i64 = 30;
/// A visitor's sign-in or sign-up that is started and never finished is forgotten
/// after this long, rather than keeping a session row for 30 days.
pub const PENDING_MINUTES: i64 = 10;

const MEMBER_ID: &str = "member_id";
const RENEWED_ON: &str = "renewed_on";
pub const PENDING_SIGN_UP: &str = "pending_sign_up";
pub const PENDING_SIGN_IN: &str = "pending_sign_in";
pub const PENDING_ADD_PASSKEY: &str = "pending_add_passkey";

/// Public pages; every other page needs a signed-in member.
pub const SIGN_IN_PATH: &str = "/sign-in";
pub const SIGN_UP_PATH: &str = "/sign-up";

pub fn build_webauthn(config: &Config) -> Result<Webauthn, String> {
    let origin = Url::parse(&config.rp_origin).map_err(|e| format!("RP_ORIGIN: {e}"))?;
    WebauthnBuilder::new(&config.rp_id, &origin)
        .and_then(|b| b.rp_name("Task Board").build())
        .map_err(|e| format!("passkey settings (RP_ID / RP_ORIGIN) are invalid: {e}"))
}

fn member_expiry() -> Expiry {
    Expiry::OnInactivity(time::Duration::days(SESSION_INACTIVITY_DAYS))
}

pub fn session_layer(store: SqliteStore, config: &Config) -> SessionManagerLayer<SqliteStore> {
    SessionManagerLayer::new(store)
        .with_name("task_board_session")
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_secure(config.rp_origin.starts_with("https://"))
        .with_expiry(member_expiry())
}

/// Keep a passkey step's state (`key`) in the session until the browser answers. For a
/// visitor the session is saved to expire after [`PENDING_MINUTES`], so an abandoned
/// attempt doesn't leave a 30-day row. (tower-sessions stores only the expiry date: the
/// next request that changes the session, such as finishing the sign-in, saves it with
/// the layer's 30 days again.) A signed-in member (adding a passkey) keeps theirs.
pub async fn hold_pending<T: serde::Serialize + Send + Sync>(
    session: &Session,
    key: &str,
    value: T,
) -> Result<(), AppError> {
    let signed_in = session
        .get::<i64>(MEMBER_ID)
        .await
        .map_err(internal)?
        .is_some();
    if !signed_in {
        session.set_expiry(Some(Expiry::OnInactivity(time::Duration::minutes(
            PENDING_MINUTES,
        ))));
    }
    session.insert(key, value).await.map_err(internal)
}

/// The signed-in member's id, if any. Renews the session once a day so it lasts
/// 30 days from the last visit (a session is only saved, and its expiry pushed back,
/// when its data changes).
pub async fn signed_in_member_id(session: &Session) -> Result<Option<i64>, AppError> {
    let Some(id) = session.get::<i64>(MEMBER_ID).await.map_err(internal)? else {
        return Ok(None);
    };
    let today = crate::server::clock::today();
    if session
        .get::<String>(RENEWED_ON)
        .await
        .map_err(internal)?
        .as_deref()
        != Some(&today)
    {
        session.insert(RENEWED_ON, today).await.map_err(internal)?;
    }
    Ok(Some(id))
}

/// Sign `member_id` in on this session, under a fresh session id.
pub async fn start_session(session: &Session, member_id: i64) -> Result<(), AppError> {
    session.cycle_id().await.map_err(internal)?;
    session.set_expiry(Some(member_expiry()));
    session
        .insert(MEMBER_ID, member_id)
        .await
        .map_err(internal)?;
    let today = crate::server::clock::today();
    session.insert(RENEWED_ON, today).await.map_err(internal)
}

/// Sign out: delete the session completely.
pub async fn end_session(session: &Session) -> Result<(), AppError> {
    session.flush().await.map_err(internal)
}

/// Axum middleware: page requests from visitors who aren't signed in go to sign-in,
/// keeping where they were going; signed-in members skip the sign-in and sign-up pages.
pub async fn require_sign_in(session: Session, request: Request, next: Next) -> Response {
    if !is_page_request(&request) {
        return next.run(request).await;
    }
    let path = request.uri().path();
    if path.starts_with(crate::shared::live::SHARE_PREFIX) {
        return next.run(request).await;
    }
    let public = path == SIGN_IN_PATH || path == SIGN_UP_PATH;
    let signed_in = match signed_in_member_id(&session).await {
        Ok(id) => id.is_some(),
        Err(_) => false,
    };
    match (signed_in, public) {
        (false, false) => {
            let target = request
                .uri()
                .path_and_query()
                .map(|pq| pq.as_str())
                .unwrap_or("/");
            let location = if target == "/" {
                SIGN_IN_PATH.to_string()
            } else {
                format!("{SIGN_IN_PATH}?next={}", percent_encode(target))
            };
            Redirect::to(&location).into_response()
        }
        (true, true) => Redirect::to("/").into_response(),
        _ => next.run(request).await,
    }
}

/// GET requests for app pages, as opposed to server functions, built assets and files.
fn is_page_request(request: &Request) -> bool {
    if request.method() != Method::GET {
        return false;
    }
    let path = request.uri().path();
    if path.starts_with("/pkg/") || path.starts_with("/api/") || path == "/health" {
        return false;
    }
    // Static files have an extension; pages never do.
    if path
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
    {
        return false;
    }
    // Browsers prefetching or loading non-HTML resources.
    request
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|accept| accept.contains("text/html") || accept.contains("*/*"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tower_sessions::MemoryStore;

    fn new_session() -> Session {
        Session::new(None, Arc::new(MemoryStore::default()), None)
    }

    #[tokio::test]
    async fn a_new_session_is_not_signed_in() {
        let session = new_session();
        assert_eq!(signed_in_member_id(&session).await.unwrap(), None);
    }

    #[tokio::test]
    async fn starting_and_ending_a_session() {
        let session = new_session();
        start_session(&session, 7).await.unwrap();
        assert_eq!(signed_in_member_id(&session).await.unwrap(), Some(7));
        end_session(&session).await.unwrap();
        assert_eq!(signed_in_member_id(&session).await.unwrap(), None);
    }

    #[test]
    fn webauthn_builds_from_default_config() {
        let config = Config::from_lookup(|_| None).unwrap();
        assert!(build_webauthn(&config).is_ok());
    }

    // ---------- The sign-in gate ----------

    use axum::Router;
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use tower::ServiceExt;
    use tower_sessions::SessionManagerLayer;

    const HTML: &str = "text/html,application/xhtml+xml,*/*;q=0.8";

    fn request(method: Method, uri: &str, accept: Option<&str>) -> Request {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(accept) = accept {
            builder = builder.header(header::ACCEPT, accept);
        }
        builder.body(Body::empty()).unwrap()
    }

    #[test]
    fn page_requests_are_html_gets_of_app_paths() {
        let page = |method, uri, accept| is_page_request(&request(method, uri, accept));
        assert!(page(Method::GET, "/", Some(HTML)));
        assert!(page(Method::GET, "/tasks/5?status=new", Some(HTML)));
        assert!(
            page(Method::GET, "/s/0123", Some(HTML)),
            "still a page; let through later"
        );
        assert!(
            page(Method::GET, "/tasks/5", None),
            "no Accept counts as a page"
        );
        assert!(page(Method::GET, "/tasks/5", Some("*/*")));

        assert!(!page(Method::POST, "/tasks/5", Some(HTML)), "only GET");
        assert!(!page(Method::GET, "/api/list_tasks", Some(HTML)));
        assert!(!page(Method::GET, "/api/artifacts/3/live", None));
        assert!(!page(Method::GET, "/pkg/task-board.wasm", None));
        assert!(!page(Method::GET, "/health", Some(HTML)));
        assert!(!page(Method::GET, "/favicon.ico", Some(HTML)), "a file");
        assert!(!page(Method::GET, "/fonts/open-sans.woff2", Some(HTML)));
        assert!(!page(
            Method::GET,
            "/tasks/5",
            Some("image/avif,image/webp")
        ));
    }

    /// The real middleware and session layer around stand-in pages. `POST /test/sign-in`
    /// signs member 7 in.
    fn gated_app() -> Router {
        let page = || async { "page" };
        Router::new()
            .route("/", get(page))
            .route("/tasks/{id}", get(page))
            .route("/sign-in", get(page))
            .route("/sign-up", get(page))
            .route("/s/{token}", get(page))
            .route("/api/list_tasks", get(page).post(page))
            .route(
                "/test/sign-in",
                post(|session: Session| async move {
                    start_session(&session, 7).await.unwrap();
                    "signed in"
                }),
            )
            .route(
                "/test/pending",
                post(|session: Session| async move {
                    hold_pending(&session, PENDING_SIGN_IN, "challenge state")
                        .await
                        .unwrap();
                    "pending"
                }),
            )
            .layer(axum::middleware::from_fn(require_sign_in))
            .layer(
                // As in production: 30 days unless a request sets otherwise.
                SessionManagerLayer::new(MemoryStore::default())
                    .with_secure(false)
                    .with_expiry(member_expiry()),
            )
    }

    /// Sends `GET uri` as a browser page load, with `cookie` if given.
    async fn visit(app: &Router, uri: &str, cookie: Option<&str>) -> Response {
        let mut req = request(Method::GET, uri, Some(HTML));
        if let Some(cookie) = cookie {
            req.headers_mut()
                .insert(header::COOKIE, cookie.parse().unwrap());
        }
        app.clone().oneshot(req).await.unwrap()
    }

    fn location(response: &Response) -> Option<&str> {
        response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
    }

    /// A signed-in member's session cookie, as `name=value`.
    async fn signed_in_cookie(app: &Router) -> String {
        let response = app
            .clone()
            .oneshot(request(Method::POST, "/test/sign-in", None))
            .await
            .unwrap();
        let set_cookie = response.headers().get(header::SET_COOKIE).unwrap();
        set_cookie
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn visitors_are_sent_to_sign_in_keeping_where_they_were_going() {
        let app = gated_app();

        let home = visit(&app, "/", None).await;
        assert_eq!(home.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&home), Some("/sign-in"), "no next= for the board");

        let task = visit(&app, "/tasks/5?status=new&q=a%20b", None).await;
        assert_eq!(task.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            location(&task),
            Some("/sign-in?next=/tasks/5%3Fstatus%3Dnew%26q%3Da%2520b")
        );

        for public in [
            "/sign-in",
            "/sign-up",
            "/s/0123456789abcdef0123456789abcdef",
        ] {
            assert_eq!(
                visit(&app, public, None).await.status(),
                StatusCode::OK,
                "{public}"
            );
        }
        // Server functions and other non-page requests check the session themselves.
        assert_eq!(
            visit(&app, "/api/list_tasks", None).await.status(),
            StatusCode::OK
        );
        let post = app
            .clone()
            .oneshot(request(Method::POST, "/api/list_tasks", None))
            .await
            .unwrap();
        assert_eq!(post.status(), StatusCode::OK);
    }

    /// Sends `POST uri` with `cookie` if given; returns the `Set-Cookie` header, if any.
    async fn post_for_cookie(app: &Router, uri: &str, cookie: Option<&str>) -> Option<String> {
        let mut req = request(Method::POST, uri, None);
        if let Some(cookie) = cookie {
            req.headers_mut()
                .insert(header::COOKIE, cookie.parse().unwrap());
        }
        let response = app.clone().oneshot(req).await.unwrap();
        response
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().to_string())
    }

    /// How long a `Set-Cookie` keeps the session, in seconds (from `Max-Age`).
    fn max_age(set_cookie: &str) -> i64 {
        set_cookie
            .split(';')
            .find_map(|part| part.trim().strip_prefix("Max-Age="))
            .unwrap_or_else(|| panic!("no Max-Age in {set_cookie}"))
            .parse()
            .unwrap()
    }

    fn name_value(set_cookie: &str) -> &str {
        set_cookie.split(';').next().unwrap()
    }

    #[tokio::test]
    async fn an_unfinished_attempt_keeps_its_session_only_minutes() {
        let app = gated_app();
        let pending = post_for_cookie(&app, "/test/pending", None).await.unwrap();
        assert!(
            (1..=PENDING_MINUTES * 60).contains(&max_age(&pending)),
            "a visitor's pending sign-in lasts minutes: {pending}"
        );

        // Finishing it signs in with the usual 30 days.
        let signed_in = post_for_cookie(&app, "/test/sign-in", Some(name_value(&pending)))
            .await
            .unwrap();
        let month = SESSION_INACTIVITY_DAYS * 24 * 60 * 60;
        assert!(max_age(&signed_in) > month - 60, "{signed_in}");
    }

    #[tokio::test]
    async fn a_member_adding_a_passkey_keeps_the_long_session() {
        let app = gated_app();
        let cookie = signed_in_cookie(&app).await;
        let month = SESSION_INACTIVITY_DAYS * 24 * 60 * 60;
        let after = post_for_cookie(&app, "/test/pending", Some(&cookie))
            .await
            .unwrap();
        assert!(max_age(&after) > month - 60, "{after}");
    }

    #[tokio::test]
    async fn members_reach_pages_and_skip_sign_in() {
        let app = gated_app();
        let cookie = signed_in_cookie(&app).await;

        for page in ["/", "/tasks/5", "/s/0123456789abcdef0123456789abcdef"] {
            let response = visit(&app, page, Some(&cookie)).await;
            assert_eq!(response.status(), StatusCode::OK, "{page}");
        }
        for public in ["/sign-in", "/sign-up"] {
            let response = visit(&app, public, Some(&cookie)).await;
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{public}");
            assert_eq!(location(&response), Some("/"));
        }
        // A cookie for no session is just a visitor.
        let stale = visit(&app, "/tasks/5", Some("task_board_session=nonsense")).await;
        assert_eq!(location(&stale), Some("/sign-in?next=/tasks/5"));
    }
}
