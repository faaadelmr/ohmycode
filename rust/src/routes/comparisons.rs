use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::state::AppState;
use crate::storage::{get_comparisons as load_comparisons, save_comparisons, Comparison};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonPayload {
    pub id: Option<String>,
    pub title: Option<String>,
    pub before_code: Option<String>,
    pub after_code: Option<String>,
    pub view_mode: Option<String>,
    pub layout: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeletePayload {
    pub id: Option<String>,
}

pub async fn get_comparisons(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let comparisons = load_comparisons(&state.config_dir());
    (
        StatusCode::OK,
        Json(json!({ "success": true, "comparisons": comparisons })),
    )
}

pub async fn post_comparison(
    State(state): State<AppState>,
    Json(body): Json<ComparisonPayload>,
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

    let config_dir = state.config_dir();
    let mut comparisons = load_comparisons(&config_dir);
    let now = Utc::now().timestamp_millis();
    let before_code = body.before_code.unwrap_or_default();
    let after_code = body.after_code.unwrap_or_default();
    let view_mode = body
        .view_mode
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "edit".to_string());
    let layout = body
        .layout
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "split".to_string());

    let target = if let Some(id) = body.id.filter(|s| !s.is_empty()) {
        if let Some(existing) = comparisons.iter_mut().find(|c| c.id == id) {
            existing.title = title.trim().to_string();
            existing.before_code = before_code;
            existing.after_code = after_code;
            existing.view_mode = view_mode;
            existing.layout = layout;
            existing.updated_at = now;
            existing.clone()
        } else {
            let item = Comparison {
                id,
                title: title.trim().to_string(),
                before_code,
                after_code,
                view_mode,
                layout,
                created_at: now,
                updated_at: now,
            };
            comparisons.push(item.clone());
            item
        }
    } else {
        let short_rand = &Uuid::new_v4().simple().to_string()[..7];
        let item = Comparison {
            id: format!("compare-{now}-{short_rand}"),
            title: title.trim().to_string(),
            before_code,
            after_code,
            view_mode,
            layout,
            created_at: now,
            updated_at: now,
        };
        comparisons.push(item.clone());
        item
    };

    if let Err(err) = save_comparisons(&config_dir, &comparisons) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "comparison": target,
            "comparisons": comparisons
        })),
    )
}

pub async fn delete_comparison(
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
    let comparisons = load_comparisons(&config_dir);
    let next_comparisons: Vec<Comparison> =
        comparisons.iter().filter(|c| c.id != id).cloned().collect();

    if next_comparisons.len() == comparisons.len() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "error": "Comparison not found" })),
        );
    }

    if let Err(err) = save_comparisons(&config_dir, &next_comparisons) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({ "success": true, "comparisons": next_comparisons })),
    )
}
