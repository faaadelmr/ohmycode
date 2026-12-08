use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use ohmycode_lib::server::build_router;
use ohmycode_lib::state::AppState;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("valid JSON response")
}

#[tokio::test]
async fn health_endpoint_returns_rust_engine() {
    let tmp = TempDir::new().expect("temp dir");
    let app = build_router(AppState::with_config_dir(tmp.path().to_path_buf()));

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    let body = json_body(res).await;
    assert_eq!(body["success"], true);
    assert_eq!(body["engine"], "rust");
}

#[tokio::test]
async fn snippets_crud_roundtrip() {
    let tmp = TempDir::new().expect("temp dir");
    let state = AppState::with_config_dir(tmp.path().to_path_buf());

    // 1. Create snippet
    let res = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/snippets")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "title": "Rust Hello",
                        "content": "fn main() {}",
                        "language": "rust"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let created = json_body(res).await;
    assert_eq!(created["success"], true);
    let id = created["snippet"]["id"].as_str().unwrap().to_string();

    // 2. List snippets
    let res = build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/api/snippets")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let listed = json_body(res).await;
    assert_eq!(listed["snippets"].as_array().unwrap().len(), 1);

    // 3. Delete snippet
    let res = build_router(state)
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/snippets")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "id": id }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let deleted = json_body(res).await;
    assert_eq!(deleted["snippets"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn comparisons_crud_roundtrip() {
    let tmp = TempDir::new().expect("temp dir");
    let state = AppState::with_config_dir(tmp.path().to_path_buf());

    let res = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/comparisons")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "title": "Before vs After",
                        "beforeCode": "let x = 1;",
                        "afterCode": "let x = 2;"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let created = json_body(res).await;
    let id = created["comparison"]["id"].as_str().unwrap().to_string();

    let res = build_router(state)
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/comparisons")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "id": id }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let deleted = json_body(res).await;
    assert_eq!(deleted["comparisons"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn log_export_and_import_zip_roundtrip() {
    let tmp = TempDir::new().expect("temp dir");
    let state = AppState::with_config_dir(tmp.path().to_path_buf());

    // Export backup ZIP
    let export_res = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/log/export")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tasks": [{ "id": "t1", "title": "First Task" }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export_res.status(), StatusCode::OK);
    assert_eq!(
        export_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/zip"
    );
    let zip_bytes = export_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();

    // Import the exported ZIP back as raw binary body
    let import_res = build_router(state)
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/log/import")
                .header(header::CONTENT_TYPE, "application/zip")
                .body(Body::from(zip_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(import_res.status(), StatusCode::OK);
    let imported = json_body(import_res).await;
    assert_eq!(imported["success"], true);
    assert_eq!(imported["stats"]["tasks"], 1);
}
