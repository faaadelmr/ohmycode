use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::state::AppState;
use crate::storage::{get_snippets as load_snippets, save_snippets, Snippet};

#[derive(Debug, Deserialize)]
pub struct SnippetPayload {
    pub id: Option<String>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub language: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeletePayload {
    pub id: Option<String>,
}

pub async fn get_snippets(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let snippets = load_snippets(&state.config_dir());
    (
        StatusCode::OK,
        Json(json!({ "success": true, "snippets": snippets })),
    )
}

pub async fn post_snippet(
    State(state): State<AppState>,
    Json(body): Json<SnippetPayload>,
) -> (StatusCode, Json<Value>) {
    let title = match body.title {
        Some(t) if !t.is_empty() => t,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "Title is required" })),
            )
        }
    };
    let content = match body.content {
        Some(c) => c,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "Content is required" })),
            )
        }
    };

    let config_dir = state.config_dir();
    let mut snippets = load_snippets(&config_dir);
    let now = Utc::now().timestamp_millis();
    let language = body
        .language
        .unwrap_or_else(|| "text".to_string())
        .trim()
        .to_string();
    let description = body.description.unwrap_or_default().trim().to_string();

    let target = if let Some(id) = body.id.filter(|s| !s.is_empty()) {
        if let Some(existing) = snippets.iter_mut().find(|s| s.id == id) {
            existing.title = title.trim().to_string();
            existing.content = content;
            existing.language = language;
            existing.description = Some(description);
            existing.updated_at = now;
            existing.clone()
        } else {
            let item = Snippet {
                id,
                title: title.trim().to_string(),
                content,
                language,
                description: Some(description),
                created_at: now,
                updated_at: now,
            };
            snippets.push(item.clone());
            item
        }
    } else {
        let short_rand = &Uuid::new_v4().simple().to_string()[..7];
        let item = Snippet {
            id: format!("snippet-{now}-{short_rand}"),
            title: title.trim().to_string(),
            content,
            language,
            description: Some(description),
            created_at: now,
            updated_at: now,
        };
        snippets.push(item.clone());
        item
    };

    if let Err(err) = save_snippets(&config_dir, &snippets) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "snippet": target,
            "snippets": snippets
        })),
    )
}

pub async fn delete_snippet(
    State(state): State<AppState>,
    Json(body): Json<DeletePayload>,
) -> (StatusCode, Json<Value>) {
    let id = match body.id {
        Some(id) if !id.is_empty() => id,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "ID is required" })),
            )
        }
    };

    let config_dir = state.config_dir();
    let snippets = load_snippets(&config_dir);
    let next_snippets: Vec<Snippet> = snippets.iter().filter(|s| s.id != id).cloned().collect();

    if next_snippets.len() == snippets.len() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "error": "Snippet not found" })),
        );
    }

    if let Err(err) = save_snippets(&config_dir, &next_snippets) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({ "success": true, "snippets": next_snippets })),
    )
}
