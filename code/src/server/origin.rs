//! Refuses state-changing requests and live sockets from other origins.
//!
//! The session cookie is `SameSite=Lax`, which keeps it off requests from other
//! *sites*, but not from other origins on the same site, such as another app on a
//! sibling subdomain. So every request that can change something (any method but GET,
//! HEAD and OPTIONS) and every WebSocket upgrade must carry an `Origin` header equal to
//! `RP_ORIGIN`, the address browsers use. Browsers always send `Origin` on those, so a
//! missing one is refused too. Plain GETs (pages, downloads, `/health`) pass.

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use webauthn_rs::prelude::Url;

/// The one origin allowed to change things, in the form browsers send it
/// (`https://tasks.devatk.org`, no trailing slash, no default port).
#[derive(Clone)]
pub struct ExpectedOrigin(Arc<str>);

impl ExpectedOrigin {
    /// From `RP_ORIGIN`. `Config` has already checked it starts with http(s).
    pub fn new(rp_origin: &str) -> Result<Self, String> {
        let url = Url::parse(rp_origin).map_err(|e| format!("RP_ORIGIN: {e}"))?;
        Ok(Self(url.origin().ascii_serialization().into()))
    }
}

/// Whether a request with this method and these headers may go on.
pub fn allowed(method: &Method, headers: &HeaderMap, expected: &ExpectedOrigin) -> bool {
    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if safe && !is_websocket_upgrade(headers) {
        return true;
    }
    headers
        .get(header::ORIGIN)
        .and_then(|origin| origin.to_str().ok())
        .is_some_and(|origin| origin == &*expected.0)
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// Axum middleware: 403 for a request [`allowed`] refuses.
pub async fn same_origin_only(
    State(expected): State<ExpectedOrigin>,
    request: Request,
    next: Next,
) -> Response {
    if allowed(request.method(), request.headers(), &expected) {
        return next.run(request).await;
    }
    tracing::warn!(
        method = %request.method(),
        path = request.uri().path(),
        origin = ?request.headers().get(header::ORIGIN),
        "refused a request from another origin"
    );
    (
        StatusCode::FORBIDDEN,
        "Requests from other sites are refused.",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Body, middleware, routing::get};
    use tower::ServiceExt;

    const SITE: &str = "https://tasks.devatk.org";

    fn expected() -> ExpectedOrigin {
        ExpectedOrigin::new(SITE).unwrap()
    }

    fn headers(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(name.clone(), value.parse().unwrap());
        }
        map
    }

    #[test]
    fn expected_origin_is_normalized_like_browsers_send_it() {
        let ok = |rp: &str, sent: &str| {
            allowed(
                &Method::POST,
                &headers(&[(header::ORIGIN, sent)]),
                &ExpectedOrigin::new(rp).unwrap(),
            )
        };
        assert!(ok("https://tasks.devatk.org/", "https://tasks.devatk.org"));
        assert!(ok("https://Tasks.Devatk.org", "https://tasks.devatk.org"));
        assert!(ok(
            "https://tasks.devatk.org:443",
            "https://tasks.devatk.org"
        ));
        assert!(ok("http://localhost:3344", "http://localhost:3344"));
        assert!(!ok("http://localhost:3344", "http://127.0.0.1:3344"));
        assert!(!ok("http://localhost:3344", "http://localhost:3345"));
    }

    #[test]
    fn changes_need_this_origin() {
        let e = expected();
        let origin = |o: &str| headers(&[(header::ORIGIN, o)]);
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(allowed(&method, &origin(SITE), &e), "{method} same origin");
            assert!(
                !allowed(&method, &origin("https://evil.devatk.org"), &e),
                "{method} sibling"
            );
            assert!(
                !allowed(&method, &origin("https://example.com"), &e),
                "{method} other site"
            );
            assert!(
                !allowed(&method, &origin("http://tasks.devatk.org"), &e),
                "{method} http"
            );
            assert!(!allowed(&method, &origin("null"), &e), "{method} null");
            assert!(
                !allowed(&method, &HeaderMap::new(), &e),
                "{method} no origin"
            );
        }
    }

    #[test]
    fn plain_reads_pass_from_anywhere() {
        let e = expected();
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert!(allowed(&method, &HeaderMap::new(), &e));
            assert!(allowed(
                &method,
                &headers(&[(header::ORIGIN, "https://example.com")]),
                &e
            ));
        }
    }

    #[test]
    fn sockets_need_this_origin() {
        let e = expected();
        let upgrade = |origin: Option<&str>| {
            let mut h = headers(&[
                (header::UPGRADE, "WebSocket"),
                (header::CONNECTION, "Upgrade"),
            ]);
            if let Some(o) = origin {
                h.insert(header::ORIGIN, o.parse().unwrap());
            }
            h
        };
        assert!(allowed(&Method::GET, &upgrade(Some(SITE)), &e));
        assert!(!allowed(
            &Method::GET,
            &upgrade(Some("https://evil.devatk.org")),
            &e
        ));
        assert!(!allowed(&Method::GET, &upgrade(None), &e));
    }

    /// The middleware on a small Router, as it sits in the app.
    #[tokio::test]
    async fn middleware_refuses_with_403_and_passes_the_rest() {
        let app = Router::new()
            .route(
                "/api/create_task",
                axum::routing::post(|| async { "created" }),
            )
            .route("/api/share/abc/live", get(|| async { "socket" }))
            .route("/tasks/1", get(|| async { "page" }))
            .layer(middleware::from_fn_with_state(expected(), same_origin_only));
        let send = |method: Method, path: &str, extra: &[(header::HeaderName, &str)]| {
            let mut request = Request::builder().method(method).uri(path);
            for (name, value) in extra {
                request = request.header(name, *value);
            }
            app.clone().oneshot(request.body(Body::empty()).unwrap())
        };

        let status = |r: Response| r.status();
        assert_eq!(
            status(
                send(Method::POST, "/api/create_task", &[(header::ORIGIN, SITE)])
                    .await
                    .unwrap()
            ),
            StatusCode::OK
        );
        assert_eq!(
            status(
                send(
                    Method::POST,
                    "/api/create_task",
                    &[(header::ORIGIN, "https://evil.devatk.org")]
                )
                .await
                .unwrap()
            ),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(send(Method::POST, "/api/create_task", &[]).await.unwrap()),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(send(Method::GET, "/tasks/1", &[]).await.unwrap()),
            StatusCode::OK
        );
        let socket_from = |origin: &'static str| {
            send(
                Method::GET,
                "/api/share/abc/live",
                &[(header::UPGRADE, "websocket"), (header::ORIGIN, origin)],
            )
        };
        assert_eq!(
            status(socket_from("https://evil.devatk.org").await.unwrap()),
            StatusCode::FORBIDDEN
        );
        assert_eq!(status(socket_from(SITE).await.unwrap()), StatusCode::OK);
    }
}
