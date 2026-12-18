//! The web app may live on its own host (`web_url`): only that page may call the API from a browser.
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use tower::ServiceExt;
mod common;

use sieve::api::with_cors;

const WEB: &str = "https://app.example";

fn app(web_url: &str) -> axum::Router {
    with_cors(common::app(common::Opts::default()).app, web_url).unwrap()
}

async fn send(app: &axum::Router, r: Request<Body>) -> (StatusCode, HeaderMap) {
    let resp = app.clone().oneshot(r).await.unwrap();
    (resp.status(), resp.headers().clone())
}

fn preflight(origin: &str) -> Request<Body> {
    Request::options("/v1/me")
        .header(header::ORIGIN, origin)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "authorization")
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn the_web_app_may_send_signed_in_requests() {
    let (status, h) = send(&app(WEB), preflight(WEB)).await;
    assert!(status.is_success(), "preflight: {status}");
    assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], WEB);
    let allowed = h[header::ACCESS_CONTROL_ALLOW_HEADERS].to_str().unwrap().to_ascii_lowercase();
    assert!(allowed.contains("authorization"), "allow-headers: {allowed}");
    let methods = h[header::ACCESS_CONTROL_ALLOW_METHODS].to_str().unwrap();
    for m in ["GET", "POST", "PUT", "DELETE"] {
        assert!(methods.contains(m), "allow-methods {methods} lacks {m}");
    }
}

#[tokio::test]
async fn answers_to_the_web_app_name_its_origin() {
    let r = Request::get("/healthz").header(header::ORIGIN, WEB).body(Body::empty()).unwrap();
    let (status, h) = send(&app(WEB), r).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], WEB);
}

#[tokio::test]
async fn other_sites_are_not_allowed() {
    let app = app(WEB);
    let (_, h) = send(&app, preflight("https://evil.example")).await;
    assert!(h.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none(), "{h:?}");
    let r = Request::get("/healthz").header(header::ORIGIN, "https://evil.example").body(Body::empty()).unwrap();
    let (_, h) = send(&app, r).await;
    assert!(h.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none(), "{h:?}");
}

#[tokio::test]
async fn a_web_url_with_a_path_allows_its_origin() {
    let (_, h) = send(&app("https://app.example/inbox/"), preflight(WEB)).await;
    assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], WEB);
}
