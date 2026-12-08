use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::assets;
use crate::routes;
use crate::state::AppState;

async fn health_handler() -> Json<Value> {
    Json(json!({
        "success": true,
        "engine": "rust",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health_handler))
        // Settings, Snippets, Comparisons
        .route(
            "/api/settings",
            get(routes::settings::get_settings).post(routes::settings::post_settings),
        )
        .route(
            "/api/snippets",
            get(routes::snippets::get_snippets)
                .post(routes::snippets::post_snippet)
                .delete(routes::snippets::delete_snippet),
        )
        .route(
            "/api/comparisons",
            get(routes::comparisons::get_comparisons)
                .post(routes::comparisons::post_comparison)
                .delete(routes::comparisons::delete_comparison),
        )
        // Log & Backup ZIP routes
        .route("/api/log/save", post(routes::log::save_log))
        .route("/api/log/delete", post(routes::log::delete_log))
        .route("/api/log/diff", get(routes::log::get_log_diff))
        .route("/api/log/download", get(routes::log::download_log_file))
        .route("/api/log/export", post(routes::log::export_logs))
        .route("/api/log/import", post(routes::log::import_logs))
        // Git & Picker & Watcher SSE routes
        .route(
            "/api/git",
            get(routes::git::get_git_status)
                .put(routes::git::put_git_stage)
                .post(routes::git::post_git_commit)
                .delete(routes::git::delete_git_undo),
        )
        .route("/api/git/clone", post(routes::git::post_git_clone))
        .route("/api/git/commits", get(routes::git::get_git_commits))
        .route("/api/git/discard", post(routes::git::post_git_discard))
        .route(
            "/api/git/file",
            get(routes::git::get_git_file).put(routes::git::put_git_file),
        )
        .route("/api/git/pull", post(routes::git::post_git_pull))
        .route("/api/git/push", post(routes::git::post_git_push))
        .route("/api/git/picker", get(routes::picker::get_picker))
        .route(
            "/api/git/picker/native",
            get(routes::picker::get_native_picker),
        )
        .route("/api/git/watch", get(routes::watch::get_watch_sse))
        .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
        .layer(CorsLayer::permissive())
        .with_state(state)
        .fallback(assets::static_handler)
}
