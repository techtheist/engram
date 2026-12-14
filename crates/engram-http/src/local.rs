//! Browser-facing policy shared by the pane, REST, SSE and MCP.

use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// A bare loopback host, optionally followed by a decimal TCP port.
/// Match the entire authority, including the brackets around IPv6.
fn loopback(authority: &str) -> bool {
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') => (host, Some(port)),
        _ => (authority, None),
    };
    (host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "[::1]"))
        && port.is_none_or(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u16>().is_ok())
}

fn allowed_origin(value: &HeaderValue) -> bool {
    let Ok(origin) = value.to_str() else {
        return false;
    };
    // VS Code and its forks run the bundled pane under a per-webview ID.
    origin.strip_prefix("http://").is_some_and(loopback)
        || origin.strip_prefix("vscode-webview://").is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

// A reverse proxy may replace Host with its upstream address. Use forwarding
// headers only to reject requests, never to grant access. SSH -L adds none.
fn local_proxy_headers(headers: &axum::http::HeaderMap) -> bool {
    // The structured Forwarded format can contain quoted proxy chains.
    // We don't implement that proxy protocol on a loopback-only daemon.
    !headers.contains_key(header::FORWARDED)
        && headers
            .get_all("x-forwarded-host")
            .iter()
            .all(|value| value.to_str().is_ok_and(loopback))
        && headers.get_all("x-forwarded-for").iter().all(|value| {
            value.to_str().is_ok_and(|chain| {
                chain.split(',').all(|ip| {
                    ip.trim()
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
                })
            })
        })
}

/// Reject before dispatch, including simple POSTs that need no preflight.
/// Native clients omit Origin but still address the daemon by a local Host.
pub async fn require_local(req: Request, next: Next) -> Result<Response, StatusCode> {
    let mut hosts = req.headers().get_all(header::HOST).iter();
    let mut origins = req.headers().get_all(header::ORIGIN).iter();
    if !hosts
        .next()
        .and_then(|h| h.to_str().ok())
        .is_some_and(loopback)
        || hosts.next().is_some()
        || req.uri().authority().is_some_and(|a| !loopback(a.as_str()))
        || !local_proxy_headers(req.headers())
        || origins.next().is_some_and(|o| !allowed_origin(o))
        || origins.next().is_some()
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(req).await)
}

pub(crate) fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| allowed_origin(origin)))
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::HeaderName::from_static("last-event-id"),
        ])
}
