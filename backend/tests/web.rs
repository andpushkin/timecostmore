//! The backend can serve the Flutter web build (same origin as the API).
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use sieve::api::{AppState, router, with_web};
use sieve::classifier::{Decision, Fixed};
use sieve::pipeline::Pipeline;
use sieve::store::Store;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

struct Site {
    dir: PathBuf,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn site(name: &str) -> Site {
    let dir = std::env::temp_dir().join(format!("sieve-web-{name}-{}", std::process::id()));
    let web = dir.join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>Sieve</title>").unwrap();
    std::fs::write(web.join("main.dart.js"), "console.log('app')").unwrap();
    std::fs::write(web.join("assets/font.txt"), "font").unwrap();
    std::fs::write(dir.join("secret.txt"), "do not serve").unwrap();
    Site { dir }
}

fn app(site: &Site) -> axum::Router {
    let store = Store::open_memory().unwrap();
    let ai = Arc::new(Fixed::new(Ok(Decision { show: true, reason: String::new() })));
    let pipeline = Arc::new(Pipeline::new(store.clone(), ai));
    let state = AppState { store, pipeline, api_token: "api".into(), ingest_token: "ingest".into() };
    with_web(router(state), &site.dir.join("web"))
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn root_serves_index_html() {
    let s = site("root");
    let (status, headers, body) = get(&app(&s), "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<title>Sieve</title>"));
    assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache", "a new deploy must not be hidden by a stale cache");
}

#[tokio::test]
async fn static_files_are_served_with_their_type() {
    let s = site("static");
    let app = app(&s);
    let (status, headers, body) = get(&app, "/main.dart.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log('app')");
    assert!(headers[header::CONTENT_TYPE].to_str().unwrap().contains("javascript"));
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(get(&app, "/assets/font.txt").await.2, "font");
}

#[tokio::test]
async fn unknown_page_paths_fall_back_to_the_app() {
    let s = site("spa");
    let (status, _, body) = get(&app(&s), "/inbox/whatever").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<title>Sieve</title>"));
}

#[tokio::test]
async fn api_routes_are_not_shadowed() {
    let s = site("api");
    let app = app(&s);
    assert_eq!(get(&app, "/healthz").await.2, "ok");
    assert_eq!(get(&app, "/v1/messages").await.0, StatusCode::UNAUTHORIZED);
    let (status, _, body) = get(&app, "/v1/no-such-endpoint").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown API paths must not return the HTML app");
    assert!(!body.contains("Sieve"));
}

#[tokio::test]
async fn files_outside_the_web_root_are_not_served() {
    let s = site("traversal");
    let app = app(&s);
    for uri in ["/../secret.txt", "/%2e%2e/secret.txt", "/assets/..%2f..%2fsecret.txt"] {
        let (_, _, body) = get(&app, uri).await;
        assert!(!body.contains("do not serve"), "{uri} escaped the web root");
    }
}
