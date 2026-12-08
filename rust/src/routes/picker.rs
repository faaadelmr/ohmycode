use std::fs;
use std::path::{Path, PathBuf};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use tauri_plugin_dialog::DialogExt;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct PickerQuery {
    pub path: Option<String>,
}

pub async fn get_picker(Query(query): Query<PickerQuery>) -> (StatusCode, Json<Value>) {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let mut target_path = query
        .path
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| home.to_string_lossy().into_owned());

    if let Some(stripped) = target_path.strip_prefix('~') {
        let rest = stripped.trim_start_matches(['/', '\\']);
        target_path = home.join(rest).to_string_lossy().into_owned();
    }

    #[cfg(windows)]
    {
        if target_path.len() == 2
            && target_path.as_bytes()[0].is_ascii_alphabetic()
            && target_path.as_bytes()[1] == b':'
        {
            target_path.push('\\');
        }
    }

    let resolved = PathBuf::from(&target_path);
    if !resolved.exists() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "success": false,
                "error": "Folder does not exist",
                "currentPath": resolved.to_string_lossy()
            })),
        );
    }

    let entries = match fs::read_dir(&resolved) {
        Ok(rd) => rd,
        Err(err) => {
            return (
                StatusCode::OK,
                Json(json!({
                    "success": false,
                    "error": err.to_string(),
                    "currentPath": target_path
                })),
            )
        }
    };

    let mut dir_details: Vec<(String, bool)> = Vec::new();
    for entry in entries.flatten() {
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let is_git = resolved.join(&name).join(".git").exists();
        dir_details.push((name, is_git));
    }

    dir_details.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

    let directories: Vec<String> = dir_details.iter().map(|(n, _)| n.clone()).collect();
    let dir_details_json: Vec<Value> = dir_details
        .iter()
        .map(|(name, is_git)| json!({ "name": name, "isGit": is_git }))
        .collect();

    #[cfg(windows)]
    let drives: Vec<String> = ('A'..='Z')
        .map(|d| format!("{d}:\\"))
        .filter(|d| Path::new(d).exists())
        .collect();

    #[cfg(not(windows))]
    let drives: Vec<String> = Vec::new();

    let is_git_repo = resolved.join(".git").exists();
    let parent_path = resolved
        .parent()
        .filter(|p| *p != resolved.as_path())
        .map(|p| p.to_string_lossy().into_owned());

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "currentPath": resolved.to_string_lossy(),
            "parentPath": parent_path,
            "directories": directories,
            "dirDetails": dir_details_json,
            "drives": drives,
            "isGit": is_git_repo,
            "sep": std::path::MAIN_SEPARATOR_STR
        })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativePickerQuery {
    pub initial_path: Option<String>,
}

pub async fn get_native_picker(
    State(state): State<AppState>,
    Query(query): Query<NativePickerQuery>,
) -> (StatusCode, Json<Value>) {
    let Some(app_handle) = state.tauri_handle.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "success": false,
                "error": "Native folder picker requires desktop runtime"
            })),
        );
    };

    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app_handle.dialog().file().set_title("Select Project Folder");

    if let Some(ref init) = query.initial_path {
        let p = Path::new(init);
        if !init.is_empty() && p.exists() {
            dialog = dialog.set_directory(p);
        }
    }

    dialog.pick_folder(move |folder| {
        let selected = folder.and_then(|f| f.into_path().ok());
        let _ = tx.send(selected);
    });

    match rx.await {
        Ok(Some(path)) => (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "path": path.to_string_lossy()
            })),
        ),
        Ok(None) => (
            StatusCode::OK,
            Json(json!({
                "success": false,
                "cancelled": true,
                "error": "User cancelled folder selection"
            })),
        ),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "success": false,
                "error": "Failed to open native folder browser",
                "raw": err.to_string()
            })),
        ),
    }
}
