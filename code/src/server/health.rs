//! Health check service: proves the database answers. Also the container's health
//! probe (`task-board --health-check`), which asks a running server's `/health`.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Health {
    pub status: &'static str,
    pub sqlite_version: String,
}

pub async fn check(pool: &SqlitePool) -> Result<Health, sqlx::Error> {
    let sqlite_version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(pool)
        .await?;
    Ok(Health {
        status: "ok",
        sqlite_version,
    })
}

/// The address to probe for a server listening on `site_addr` (`LEPTOS_SITE_ADDR`):
/// one listening on every interface (`0.0.0.0` or `::`) is asked on loopback.
pub fn probe_addr(site_addr: &str) -> Result<SocketAddr, String> {
    let mut addr: SocketAddr = site_addr
        .parse()
        .map_err(|_| format!("LEPTOS_SITE_ADDR is not an address: {site_addr}"))?;
    if addr.ip().is_unspecified() {
        addr.set_ip(match addr.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        });
    }
    Ok(addr)
}

/// Ask the server at `addr` for `/health`; `Ok` only for a 200 within `timeout`.
/// Plain HTTP/1.0 over std, so the runtime image needs no curl and no async runtime.
pub fn probe(addr: SocketAddr, timeout: Duration) -> Result<(), String> {
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect {addr}: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\nAccept: application/json\r\n\r\n")
        .map_err(|e| format!("send: {e}"))?;
    // The status line is enough; don't wait for (or trust the size of) the body.
    let mut head = [0u8; 64];
    let mut read = 0;
    while read < head.len() && !head[..read].contains(&b'\n') {
        match stream.read(&mut head[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    let line = String::from_utf8_lossy(&head[..read]);
    let line = line.lines().next().unwrap_or_default();
    match line.split_whitespace().nth(1) {
        Some("200") => Ok(()),
        _ => Err(format!("unhealthy: {line:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::test_support::test_pool;

    #[tokio::test]
    async fn reports_ok_with_sqlite_version() {
        let pool = test_pool().await;
        let health = check(&pool).await.unwrap();
        assert_eq!(health.status, "ok");
        assert!(health.sqlite_version.starts_with('3'));
    }

    #[tokio::test]
    async fn foreign_keys_are_enforced() {
        let pool = test_pool().await;
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
    }

    #[test]
    fn probes_loopback_for_a_server_on_every_interface() {
        assert_eq!(
            probe_addr("0.0.0.0:3344").unwrap(),
            "127.0.0.1:3344".parse().unwrap()
        );
        assert_eq!(
            probe_addr("[::]:3344").unwrap(),
            "[::1]:3344".parse().unwrap()
        );
        assert_eq!(
            probe_addr("192.168.1.5:80").unwrap(),
            "192.168.1.5:80".parse().unwrap()
        );
        assert!(probe_addr("localhost:3344").is_err());
    }

    /// A one-request server that answers with `response` and reports what it was asked.
    fn stand_in(response: &'static str) -> (SocketAddr, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0u8; 256];
            let n = socket.read(&mut request).unwrap();
            socket.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        (addr, handle)
    }

    #[test]
    fn probe_is_healthy_only_on_a_200_from_health() {
        let timeout = Duration::from_secs(2);

        let (addr, server) = stand_in("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
        assert_eq!(probe(addr, timeout), Ok(()));
        assert!(
            server
                .join()
                .unwrap()
                .starts_with("GET /health HTTP/1.0\r\n")
        );

        let (addr, server) = stand_in("HTTP/1.1 500 Internal Server Error\r\n\r\n");
        assert!(probe(addr, timeout).unwrap_err().contains("500"));
        server.join().unwrap();

        // Nothing listening: the port of a listener that has just been dropped.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(probe(closed, timeout).is_err());
    }
}
