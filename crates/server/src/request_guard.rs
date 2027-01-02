//! Who a worker answers. It listens on loopback only, but any web page open in
//! the user's browser can reach loopback too.
//!
//! A browser names the page a request comes from in `Origin`, and a page
//! cannot forge it. A request is answered when:
//!
//! - it has no `Origin` (the CLI, the TUI, MCP, a page's own navigation) and
//!   `Host` is a loopback name;
//! - its `Origin` is the authority in `Host`, a loopback name again (the web
//!   UI, and the gateway, which rewrites `Origin` to the worker's);
//! - its `Origin` is a VS Code webview, whatever `Host` is (a remote window
//!   reaches the worker through a forwarded name).
//!
//! The `Host` rule refuses DNS rebinding. Other programs on this machine are
//! not kept out: they send whatever headers they like.

use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, Any, CorsLayer};

const WEBVIEW_SCHEME: &str = "vscode-webview://";

fn allowed(headers: &HeaderMap) -> bool {
    let value = |name| headers.get(name).map(HeaderValue::to_str);
    let origin = match value(header::ORIGIN) {
        None => None,
        Some(Ok(origin)) if origin.starts_with(WEBVIEW_SCHEME) => return true,
        Some(Ok(origin)) => Some(origin),
        Some(Err(_)) => return false,
    };
    let Some(Ok(host)) = value(header::HOST) else {
        return false;
    };
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    if !["127.0.0.1", "localhost", "[::1]"]
        .iter()
        .any(|loopback| name.eq_ignore_ascii_case(loopback))
    {
        return false;
    }
    origin.is_none_or(|origin| {
        origin
            .split_once("://")
            .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
    })
}

/// Middleware for every route: 403 unless [`allowed`].
pub(crate) async fn guard(request: Request, next: Next) -> Response {
    if allowed(request.headers()) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "cross-origin request refused").into_response()
    }
}

/// The only page that reads a worker from another origin is the VS Code
/// webview, whose document is the web UI itself.
pub(crate) fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            origin.as_bytes().starts_with(WEBVIEW_SCHEME.as_bytes())
        }))
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers(Any)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    const EVIL: &str = "https://evil.example";

    /// A canvas whose one block leaves a file behind when it runs.
    async fn server() -> (SocketAddr, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("meshfox-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let canvas = dir.join("guard.canvas.md");
        std::fs::write(
            &canvas,
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ```sh name=\"mark\"\ntouch ran\n```\n",
        )
        .unwrap();
        let addr = crate::spawn_test_server(canvas.clone()).await;
        (addr, canvas, dir.join("ran"))
    }

    /// Whether the socket that runs the block opens for `origin`; runs it to
    /// the end when it does.
    async fn run_from(addr: SocketAddr, origin: &str) -> bool {
        use futures_util::StreamExt;
        let mut request = format!("ws://{addr}/api/run?block=mark")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
        let Ok((mut socket, _)) = tokio_tungstenite::connect_async(request).await else {
            return false;
        };
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
        true
    }

    #[tokio::test]
    async fn another_sites_page_cannot_run_a_block() {
        let (addr, _, ran) = server().await;
        assert!(!run_from(addr, EVIL).await, "the socket opened");
        assert!(!ran.exists(), "the block ran");
    }

    /// One HTTP request; returns the status and the lowercased head.
    async fn send(
        addr: SocketAddr,
        method: &str,
        path: &str,
        host: &str,
        origin: Option<&str>,
        body: &str,
    ) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{origin}\
             Content-Type: application/json\r\nContent-Length: {}\r\n\
             Access-Control-Request-Method: PUT\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let response = String::from_utf8_lossy(&response).to_ascii_lowercase();
        let status = response.split(' ').nth(1).unwrap().parse().unwrap();
        let head = response.split("\r\n\r\n").next().unwrap().to_string();
        (status, head)
    }

    #[tokio::test]
    async fn another_sites_page_cannot_read_or_change_the_canvas() {
        let (addr, canvas, _) = server().await;
        let before = std::fs::read_to_string(&canvas).unwrap();
        let host = addr.to_string();
        let new_node = r#"{"parentId":"root","title":"Planted"}"#;
        for (method, path, body) in [
            ("GET", "/api/canvas", ""),
            ("GET", "/api/info", ""),
            ("GET", "/", ""),
            ("OPTIONS", "/api/canvas/raw", ""),
            ("POST", "/api/nodes", new_node),
        ] {
            for origin in [EVIL, "null", "http://127.0.0.1:1"] {
                let (status, head) = send(addr, method, path, &host, Some(origin), body).await;
                assert_eq!(status, 403, "{method} {path} from {origin}");
                assert!(!head.contains("access-control-allow"), "{head}");
            }
        }
        assert_eq!(std::fs::read_to_string(&canvas).unwrap(), before);
    }

    /// DNS rebinding: a name of the attacker's that resolves to loopback.
    #[tokio::test]
    async fn a_host_that_is_not_loopback_is_refused() {
        let (addr, _, _) = server().await;
        let rebound = "evil.example:80";
        for origin in [None, Some("http://evil.example:80")] {
            let (status, _) = send(addr, "GET", "/api/canvas", rebound, origin, "").await;
            assert_eq!(status, 403, "{origin:?}");
        }
    }

    #[tokio::test]
    async fn local_clients_and_the_web_ui_are_answered() {
        let (addr, _, ran) = server().await;
        let port = addr.port();
        for host in [
            addr.to_string(),
            format!("localhost:{port}"),
            "[::1]:1".into(),
        ] {
            for origin in [None, Some(format!("http://{host}"))] {
                let (status, head) =
                    send(addr, "GET", "/api/canvas", &host, origin.as_deref(), "").await;
                assert_eq!(status, 200, "{host} {origin:?}");
                assert!(!head.contains("access-control-allow-origin"), "{head}");
            }
        }
        assert!(run_from(addr, &format!("http://{addr}")).await);
        assert!(ran.exists());
    }

    /// The webview's document is on its own origin, so it needs CORS — also
    /// when a remote window forwards the worker under another name.
    #[tokio::test]
    async fn a_vs_code_webview_is_answered_and_may_read_the_answers() {
        let (addr, _, ran) = server().await;
        let webview = "vscode-webview://abc123";
        for host in [addr.to_string(), "forwarded.example".to_string()] {
            for method in ["GET", "OPTIONS"] {
                let (status, head) =
                    send(addr, method, "/api/canvas", &host, Some(webview), "").await;
                assert_eq!(status, 200, "{method} {host}");
                assert!(
                    head.contains(&format!("access-control-allow-origin: {webview}")),
                    "{head}"
                );
            }
        }
        assert!(run_from(addr, webview).await);
        assert!(ran.exists());
    }
}
