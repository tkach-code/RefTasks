#[cfg(feature = "ssr")]
#[tokio::main]
async fn main() {
    // `task-board --health-check`: the container's HEALTHCHECK. Asks the running
    // server's `/health` and exits 0 if it answered 200, 1 otherwise.
    if std::env::args().nth(1).as_deref() == Some("--health-check") {
        std::process::exit(health_check());
    }
    if let Err(err) = task_board::server::run().await {
        eprintln!("task-board failed to start: {err}");
        std::process::exit(1);
    }
}

#[cfg(feature = "ssr")]
fn health_check() -> i32 {
    use task_board::server::health::{probe, probe_addr};
    let site_addr =
        std::env::var("LEPTOS_SITE_ADDR").unwrap_or_else(|_| "127.0.0.1:3344".to_owned());
    let result =
        probe_addr(&site_addr).and_then(|addr| probe(addr, std::time::Duration::from_secs(3)));
    match result {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("health check failed: {err}");
            1
        }
    }
}

#[cfg(not(feature = "ssr"))]
fn main() {
    // The browser bundle starts through `hydrate()` in lib.rs; there is no client-side main.
}
