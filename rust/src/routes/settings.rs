use std::fs;
use std::path::Path;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::git_exec::{read_git_config_value, write_global_git_config};
use crate::state::AppState;
use crate::storage::{get_default_logs_root, get_logs_root, get_settings as load_settings, save_settings};

pub async fn get_settings(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let config_dir = state.config_dir();
    let settings = load_settings(&config_dir);
    let logs_root = get_logs_root(&config_dir);
    let default_logs_root = get_default_logs_root(&config_dir);

    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let global_name = read_git_config_value(&cwd, "user.name").await;
    let global_email = read_git_config_value(&cwd, "user.email").await;

    let name = settings
        .git_author_name
        .clone()
        .unwrap_or_else(|| global_name.clone());
    let email = settings
        .git_author_email
        .clone()
        .unwrap_or_else(|| global_email.clone());
    let update_global = settings.update_global_git_author.unwrap_or(false);

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "settings": settings,
            "logsRoot": logs_root.to_string_lossy(),
            "defaultLogsRoot": default_logs_root.to_string_lossy(),
            "gitAuthor": {
                "name": name,
                "email": email,
                "globalName": global_name,
                "globalEmail": global_email,
                "updateGlobal": update_global
            }
        })),
    )
}

pub async fn post_settings(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let config_dir = state.config_dir();
    let obj = match body.as_object() {
        Some(o) => o,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "Invalid JSON body" })),
            )
        }
    };

    let has_log_storage_path = obj.contains_key("logStoragePath");
    let next_log_storage_path = obj
        .get("logStoragePath")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    if has_log_storage_path && !next_log_storage_path.is_empty() {
        let p = Path::new(&next_log_storage_path);
        if !p.exists() && fs::create_dir_all(p).is_err() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Path does not exist and could not be created"
                })),
            );
        }
    }

    let current = load_settings(&config_dir);
    let mut next_settings = current.clone();

    if has_log_storage_path {
        next_settings.log_storage_path = if next_log_storage_path.is_empty() {
            None
        } else {
            Some(next_log_storage_path)
        };
    }

    let has_git_name = obj.contains_key("gitAuthorName");
    let has_git_email = obj.contains_key("gitAuthorEmail");
    let has_update_global = obj.contains_key("updateGlobalGitAuthor");

    let next_git_name = obj
        .get("gitAuthorName")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .or(current.git_author_name);
    let next_git_email = obj
        .get("gitAuthorEmail")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .or(current.git_author_email);
    let should_update_global = obj
        .get("updateGlobalGitAuthor")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| current.update_global_git_author.unwrap_or(false));

    if has_git_name || has_git_email || has_update_global {
        next_settings.git_author_name = next_git_name.clone().filter(|s| !s.is_empty());
        next_settings.git_author_email = next_git_email.clone().filter(|s| !s.is_empty());
        next_settings.update_global_git_author = Some(should_update_global);

        if should_update_global {
            if let Some(ref name) = next_settings.git_author_name {
                let _ = write_global_git_config("user.name", name).await;
            }
            if let Some(ref email) = next_settings.git_author_email {
                let _ = write_global_git_config("user.email", email).await;
            }
        }
    }

    if let Err(err) = save_settings(&config_dir, &next_settings) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let global_name = read_git_config_value(&cwd, "user.name").await;
    let global_email = read_git_config_value(&cwd, "user.email").await;

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "logsRoot": get_logs_root(&config_dir).to_string_lossy(),
            "gitAuthor": {
                "name": next_settings.git_author_name.clone().unwrap_or_else(|| global_name.clone()),
                "email": next_settings.git_author_email.clone().unwrap_or_else(|| global_email.clone()),
                "globalName": global_name,
                "globalEmail": global_email,
                "updateGlobal": next_settings.update_global_git_author.unwrap_or(false)
            }
        })),
    )
}
