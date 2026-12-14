//! Request policy at the router boundary, including preflight and actual writes.

use super::*;

async fn send(app: &Router, builder: axum::http::request::Builder) -> axum::response::Response {
    app.clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn local_panes_get_cors_and_native_clients_need_no_origin() {
    let app = test_app();
    for host in ["localhost", "127.0.0.1:8787", "[::1]:8787"] {
        let resp = send(&app, Request::get("/health").header("host", host)).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(!resp.headers().contains_key("access-control-allow-origin"));
    }
    for origin in [
        "http://127.0.0.1:8787",
        "http://localhost",
        "http://localhost:5173",
        "http://[::1]",
        "http://[::1]:5173",
        "vscode-webview://abc123-456",
    ] {
        let resp = send(
            &app,
            Request::get("/health")
                .header("host", "127.0.0.1")
                .header("origin", origin),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK, "{origin}");
        assert_eq!(resp.headers()["access-control-allow-origin"], origin);
    }
}

#[tokio::test]
async fn only_local_origins_pass_preflight_and_actual_requests() {
    let app = test_app();
    let preflight = || {
        Request::builder()
            .method("OPTIONS")
            .uri("/nodes")
            .header("host", "localhost:8787")
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "content-type")
    };
    let origin = "http://localhost:5173";
    let resp = send(&app, preflight().header("origin", origin)).await;
    assert!(resp.status().is_success());
    assert_eq!(resp.headers()["access-control-allow-origin"], origin);
    assert!(
        resp.headers()["access-control-allow-methods"]
            .to_str()
            .unwrap()
            .contains("POST")
    );
    assert!(
        resp.headers()["access-control-allow-headers"]
            .to_str()
            .unwrap()
            .contains("content-type")
    );

    for origin in [
        "null",
        "https://example.org",
        "http://0.0.0.0:5173",
        "http://192.168.1.1",
        "http://127.0.0.1.example.org",
        "http://localhost:5173@example.org",
        "http://localhost:",
        "http://localhost:65536",
        "http://localhost:80/path",
        "http://[::1]:80?x",
        "vscode-webview://",
        "vscode-webview://abc/path",
    ] {
        for builder in [
            preflight(),
            Request::get("/events").header("host", "localhost"),
        ] {
            let resp = send(&app, builder.header("origin", origin)).await;
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{origin}");
            assert!(!resp.headers().contains_key("access-control-allow-origin"));
        }
    }
}

#[tokio::test]
async fn missing_foreign_and_ambiguous_authorities_are_refused() {
    let app = test_app();
    for builder in [
        Request::get("/health"),
        Request::get("/").header("host", "example.org"),
        Request::get("/projects/current/graph").header("host", "0.0.0.0:8787"),
        Request::get("http://example.org/health").header("host", "localhost"),
        Request::get("/health")
            .header("host", "localhost")
            .header("host", "localhost"),
        Request::get("/health")
            .header("host", "localhost")
            .header("origin", "http://localhost")
            .header("origin", "http://localhost"),
    ] {
        assert_eq!(send(&app, builder).await.status(), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn rejected_simple_post_leaves_the_node_unapproved() {
    let app = test_app();
    let (_, node) = req(&app, "POST", "/nodes", Some(decision("Provisional", "x"))).await;
    let path = format!("/projects/current/nodes/{}", node["id"].as_str().unwrap());
    let approve = |origin| {
        Request::post(format!("{path}/approve"))
            .header("host", "127.0.0.1:8787")
            .header("origin", origin)
    };
    assert_eq!(
        send(&app, approve("https://example.org")).await.status(),
        StatusCode::FORBIDDEN
    );
    let (status, after) = req(&app, "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(after["approved_at"].is_null());
    assert_eq!(
        send(&app, approve("http://localhost:5173")).await.status(),
        StatusCode::OK
    );
    let (_, after) = req(&app, "GET", &path, None).await;
    assert!(!after["approved_at"].is_null());
}

/// An SSH -L tunnel passes the original Host through unchanged, including
/// the workstation's chosen port. A public reverse proxy is unsupported.
#[tokio::test]
async fn forwarded_loopback_port_works_but_hosted_panes_are_refused() {
    let app = test_app();
    let proxied = || Request::get("/health").header("host", "127.0.0.1:8787");
    for builder in [
        proxied().header("forwarded", "host=pane.example.org"),
        proxied().header("x-forwarded-host", "pane.example.org"),
        proxied().header("x-forwarded-for", "192.0.2.1, 127.0.0.1"),
    ] {
        assert_eq!(send(&app, builder).await.status(), StatusCode::FORBIDDEN);
    }
    let local = proxied()
        .header("x-forwarded-host", "localhost:18787")
        .header("x-forwarded-for", "::1, 127.0.0.1");
    assert_eq!(send(&app, local).await.status(), StatusCode::OK);
    let post = |host: &str, origin: &str| {
        Request::post("/nodes")
            .header("host", host)
            .header("origin", origin)
            .header("content-type", "application/json")
            .body(Body::from(
                decision("Remote workspace", "Via SSH").to_string(),
            ))
            .unwrap()
    };
    for (host, origin) in [
        ("pane.example.org", "http://localhost:18787"),
        ("127.0.0.1:8787", "https://pane.example.org"),
        ("192.168.1.10:8787", "http://192.168.1.10:8787"),
    ] {
        let resp = app.clone().oneshot(post(host, origin)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }
    let host = "127.0.0.1:18787";
    let resp = app
        .clone()
        .oneshot(post(host, "http://127.0.0.1:18787"))
        .await
        .unwrap();
    assert!(resp.status().is_success());
    let stream = send(&app, Request::get("/events").header("host", host)).await;
    assert_eq!(stream.status(), StatusCode::OK);
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
}
