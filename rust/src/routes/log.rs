use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

use axum::body::Body;
use axum::extract::{FromRequest, Multipart, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Local, TimeZone, Utc};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::git_exec::{
    compute_files_diff, get_current_branch, get_file_at_ref, get_latest_commit_field,
    read_git_config_value, run_git,
};
use crate::state::AppState;
use crate::storage::{get_logs_root, get_settings};

fn resolve_safe_child_path(root: &Path, relative_file: &str) -> Option<PathBuf> {
    let rel_path = Path::new(relative_file);
    if rel_path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(c) => clean.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(root.join(clean))
}

fn sanitize_folder_segment(input: &str) -> String {
    input
        .replace("..", "")
        .trim_start_matches(['/', '\\'])
        .to_string()
}

fn build_folder_name(project_logs_dir: &Path, title: &str) -> String {
    let mut next_num: u32 = 1;
    if project_logs_dir.exists() {
        if let Ok(entries) = fs::read_dir(project_logs_dir) {
            let re = Regex::new(r"^(\d+)\.").expect("valid regex");
            let mut max_num: u32 = 0;
            for entry in entries.flatten() {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(caps) = re.captures(&name) {
                        if let Ok(n) = caps[1].parse::<u32>() {
                            if n > max_num {
                                max_num = n;
                            }
                        }
                    }
                }
            }
            if max_num > 0 {
                next_num = max_num + 1;
            }
        }
    }

    let padded = format!("{next_num:02}");
    let stripped: String = title
        .chars()
        .filter(|&c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                && (c as u32) >= 0x20
        })
        .collect();
    let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(80).collect();
    let safe_title = if truncated.is_empty() {
        "untitled".to_string()
    } else {
        truncated
    };

    format!("{padded}. {safe_title}")
}

fn format_date_folder_from_millis(millis: i64) -> Option<String> {
    let dt: DateTime<Local> = Local.timestamp_millis_opt(millis).single()?;
    Some(dt.format("%Y%m%d").to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTaskInput {
    pub title: String,
    pub description: Option<String>,
    pub notes: Option<String>,
    pub files: Option<Vec<String>>,
    pub git_commit_hash: Option<String>,
    pub file_diffs: Option<HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveLogPayload {
    pub task: SaveTaskInput,
    pub project_path: String,
    pub include_git_commit: Option<bool>,
}

pub async fn save_log(
    State(state): State<AppState>,
    Json(payload): Json<SaveLogPayload>,
) -> (StatusCode, Json<Value>) {
    let project_path = Path::new(&payload.project_path);
    if payload.project_path.is_empty() || !project_path.exists() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    }

    let config_dir = state.config_dir();
    let logs_root = get_logs_root(&config_dir);
    let project_name = project_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown_project".to_string());
    let project_logs_dir = logs_root.join(&project_name);

    let folder_name = build_folder_name(&project_logs_dir, &payload.task.title);
    let target_dir = project_logs_dir.join(&folder_name);
    let old_files_dir = target_dir.join("old_files");
    let changes_files_dir = target_dir.join("changes_files");

    if let Err(err) = fs::create_dir_all(&old_files_dir).and_then(|_| fs::create_dir_all(&changes_files_dir)) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    let file_path = target_dir.join("readme.md");

    let branch_name = get_current_branch(&payload.project_path)
        .await
        .unwrap_or_else(|_| "main".to_string());

    let settings = get_settings(&config_dir);
    let author_name = match settings
        .git_author_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => name.to_string(),
        None => {
            let cfg = read_git_config_value(&payload.project_path, "user.name").await;
            if cfg.is_empty() {
                "N/A".to_string()
            } else {
                cfg
            }
        }
    };

    let commit_hash = get_latest_commit_field(&payload.project_path, "%h", &[])
        .await
        .unwrap_or_else(|_| "N/A".to_string());
    let commit_date = get_latest_commit_field(&payload.project_path, "%ad", &["--date=short"])
        .await
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| Utc::now().format("%Y-%m-%d").to_string());

    let (seq_num, task_title) = match folder_name.split_once(". ") {
        Some((n, t)) => (n.to_string(), t.to_string()),
        None => ("01".to_string(), payload.task.title.clone()),
    };

    let files = payload.task.files.unwrap_or_default();
    let files_lines = if files.is_empty() {
        "  - None".to_string()
    } else {
        files
            .iter()
            .map(|f| format!("  - {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let notes_lines = match payload
        .task
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(notes) => notes
            .lines()
            .map(|line| format!("  - {}", line.trim()))
            .collect::<Vec<_>>()
            .join("\n"),
        None => format!(
            "  - {}",
            payload
                .task
                .description
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("No notes provided.")
        ),
    };

    let content = format!(
        "# {seq_num}. {task_title}\n\n## Commit: {commit_hash}\n- Author: {author_name}\n- Date: {commit_date}\n- Branch: {branch_name}\n- Files Changed:\n{files_lines}\n- Notes:\n{notes_lines}"
    );

    if let Err(err) = fs::write(&file_path, content) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    let mut copied_changes = 0usize;
    let mut copied_old = 0usize;
    let target_old_ref = if payload.include_git_commit.unwrap_or(false)
        || payload
            .task
            .git_commit_hash
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    {
        "HEAD~1"
    } else {
        "HEAD"
    };

    for relative_file in &files {
        let mut current_content: Option<String> = None;
        if let Some(src_path) = resolve_safe_child_path(project_path, relative_file) {
            if src_path.exists() {
                if let Some(dest_changes) = resolve_safe_child_path(&changes_files_dir, relative_file) {
                    if let Some(parent) = dest_changes.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    if let Ok(text) = fs::read_to_string(&src_path) {
                        if fs::write(&dest_changes, &text).is_ok() {
                            copied_changes += 1;
                            current_content = Some(text);
                        }
                    }
                }
            }
        }

        let mut old_content = get_file_at_ref(&payload.project_path, target_old_ref, relative_file).await;
        if let (Some(ref old_text), Some(ref cur_text)) = (&old_content, &current_content) {
            if old_text == cur_text {
                if let Some(prev) = get_file_at_ref(&payload.project_path, "HEAD~1", relative_file).await {
                    old_content = Some(prev);
                }
            }
        }

        if let Some(old_text) = old_content {
            if let Some(dest_old) = resolve_safe_child_path(&old_files_dir, relative_file) {
                if let Some(parent) = dest_old.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if fs::write(&dest_old, old_text).is_ok() {
                    copied_old += 1;
                }
            }
        }
    }

    if let Some(file_diffs) = payload.task.file_diffs {
        let diffs_dir = target_dir.join("diffs");
        for (diff_file, diff_text) in file_diffs {
            if !diff_text.trim().is_empty() {
                let rel_diff = format!("{diff_file}.diff");
                if let Some(dest_diff) = resolve_safe_child_path(&diffs_dir, &rel_diff) {
                    if let Some(parent) = dest_diff.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(dest_diff, diff_text);
                }
            }
        }
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "folderName": folder_name,
            "filePath": file_path.to_string_lossy(),
            "centralDir": target_dir.to_string_lossy(),
            "copiedCount": copied_changes,
            "diffCount": copied_changes.max(copied_old)
        })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteLogTask {
    pub id: Option<String>,
    pub title: Option<String>,
    pub project_path: Option<String>,
    pub log_folder_name: Option<String>,
    pub created_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteLogPayload {
    pub task: Option<DeleteLogTask>,
}

pub async fn delete_log(
    State(state): State<AppState>,
    Json(payload): Json<DeleteLogPayload>,
) -> (StatusCode, Json<Value>) {
    let task = match payload.task {
        Some(t) if t.id.as_deref().is_some_and(|s| !s.is_empty()) => t,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "Task ID is required" })),
            )
        }
    };

    let logs_root = get_logs_root(&state.config_dir());
    let project_name = task
        .project_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown_project".to_string());
    let project_logs_dir = logs_root.join(project_name);

    let mut target_dir: Option<PathBuf> = None;

    if let Some(ref folder) = task.log_folder_name {
        let safe = sanitize_folder_segment(folder);
        let candidate = project_logs_dir.join(safe);
        if candidate.exists() {
            target_dir = Some(candidate);
        }
    }

    if target_dir.is_none() {
        if let Some(created_at) = task.created_at {
            if let Some(date_folder) = format_date_folder_from_millis(created_at) {
                let candidate = project_logs_dir.join(date_folder);
                if candidate.exists() {
                    let safe_title: String = task
                        .title
                        .as_deref()
                        .unwrap_or_default()
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() {
                                c.to_ascii_lowercase()
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let id_prefix: String = task
                        .id
                        .as_deref()
                        .unwrap_or_default()
                        .chars()
                        .take(8)
                        .collect();
                    let file_path = candidate.join(format!("{safe_title}_{id_prefix}.md"));
                    if file_path.exists() {
                        let _ = fs::remove_file(&file_path);
                    }
                    let remaining_md = fs::read_dir(&candidate)
                        .map(|rd| {
                            rd.flatten()
                                .filter(|e| {
                                    e.file_name()
                                        .to_string_lossy()
                                        .ends_with(".md")
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    if remaining_md == 0 {
                        let _ = fs::remove_dir_all(&candidate);
                    }
                    return (
                        StatusCode::OK,
                        Json(json!({
                            "success": true,
                            "deletedFrom": candidate.to_string_lossy()
                        })),
                    );
                }
            }
        }
    }

    if let Some(ref dir) = target_dir {
        if let Err(err) = fs::remove_dir_all(dir) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": err.to_string() })),
            );
        }
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "deletedFrom": target_dir.map(|d| d.to_string_lossy().into_owned())
        })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogDiffQuery {
    pub project_path: Option<String>,
    pub file: Option<String>,
    pub log_folder: Option<String>,
    pub created_at: Option<String>,
    pub commit: Option<String>,
}

pub async fn get_log_diff(
    State(state): State<AppState>,
    Query(query): Query<LogDiffQuery>,
) -> (StatusCode, Json<Value>) {
    let (Some(project_path), Some(relative_file)) = (query.project_path, query.file) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Missing required parameters" })),
        );
    };

    let logs_root = get_logs_root(&state.config_dir());
    let project_name = Path::new(&project_path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown_project".to_string());
    let project_dir = logs_root.join(&project_name);

    let mut folder_candidates: Vec<PathBuf> = Vec::new();
    if let Some(ref log_folder) = query.log_folder {
        let trimmed = log_folder.trim();
        if !trimmed.is_empty() {
            folder_candidates.push(project_dir.join(sanitize_folder_segment(trimmed)));
        }
    }
    if let Some(ref created_at) = query.created_at {
        if let Ok(millis) = created_at.parse::<i64>() {
            if let Some(date_folder) = format_date_folder_from_millis(millis) {
                folder_candidates.push(project_dir.join(date_folder));
            }
        }
    }
    if project_dir.exists() {
        if let Ok(entries) = fs::read_dir(&project_dir) {
            for entry in entries.flatten() {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let sub = entry.path();
                    if !folder_candidates.contains(&sub) {
                        folder_candidates.push(sub);
                    }
                }
            }
        }
    }

    // 1. Primary: Dynamic diff between old_files and changes_files
    for folder in &folder_candidates {
        let old_path = resolve_safe_child_path(&folder.join("old_files"), &relative_file)
            .filter(|p| p.exists())
            .or_else(|| {
                resolve_safe_child_path(&folder.join("old files"), &relative_file)
                    .filter(|p| p.exists())
            });
        let changes_path = resolve_safe_child_path(&folder.join("changes_files"), &relative_file)
            .filter(|p| p.exists())
            .or_else(|| {
                resolve_safe_child_path(&folder.join("changes files"), &relative_file)
                    .filter(|p| p.exists())
            })
            .or_else(|| {
                resolve_safe_child_path(&folder.join("files"), &relative_file)
                    .filter(|p| p.exists())
            });

        if old_path.is_some() || changes_path.is_some() {
            let old_str = old_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let new_str = changes_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let diff = compute_files_diff(&old_str, &new_str).await;
            if !diff.trim().is_empty() {
                return (StatusCode::OK, Json(json!({ "success": true, "diff": diff })));
            }
        }
    }

    // 2. Fallback: Legacy static .diff file
    for folder in &folder_candidates {
        let rel_diff = format!("{relative_file}.diff");
        if let Some(diff_path) = resolve_safe_child_path(&folder.join("diffs"), &rel_diff) {
            if let Ok(static_diff) = fs::read_to_string(diff_path) {
                if !static_diff.trim().is_empty() {
                    return (
                        StatusCode::OK,
                        Json(json!({ "success": true, "diff": static_diff })),
                    );
                }
            }
        }
    }

    // 3. Fallback: Recover diff from Git commit hash
    let commit_candidate = query.commit.filter(|s| !s.is_empty()).or_else(|| {
        let re = Regex::new(r"(?i)## Commit:\s*([a-f0-9]{5,40})").expect("valid regex");
        for folder in &folder_candidates {
            let readme = folder.join("readme.md");
            if let Ok(content) = fs::read_to_string(readme) {
                if let Some(caps) = re.captures(&content) {
                    return Some(caps[1].to_string());
                }
            }
        }
        None
    });

    if let Some(commit_hash) = commit_candidate {
        let clean_file = relative_file.replace('\\', "/");
        let git_diff = match run_git(
            &project_path,
            &[
                "show",
                "--format=",
                "--strip-trailing-cr",
                "-U3",
                &commit_hash,
                "--",
                &clean_file,
            ],
            10000,
            None,
        )
        .await
        {
            Ok(out) => out,
            Err(_) => {
                let parent_ref = format!("{commit_hash}~1");
                run_git(
                    &project_path,
                    &["diff", &parent_ref, &commit_hash, "--", &clean_file],
                    10000,
                    None,
                )
                .await
                .unwrap_or_default()
            }
        };
        if !git_diff.trim().is_empty() {
            return (
                StatusCode::OK,
                Json(json!({ "success": true, "diff": git_diff })),
            );
        }
    }

    (StatusCode::OK, Json(json!({ "success": true, "diff": "" })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLogQuery {
    pub project_path: Option<String>,
    pub file: Option<String>,
    pub log_folder: Option<String>,
    pub created_at: Option<String>,
    pub version: Option<String>,
    #[serde(rename = "type")]
    pub file_type: Option<String>,
}

pub async fn download_log_file(
    State(state): State<AppState>,
    Query(query): Query<DownloadLogQuery>,
) -> Response {
    let (Some(project_path), Some(relative_file)) = (query.project_path, query.file) else {
        return (StatusCode::BAD_REQUEST, "Missing required parameters").into_response();
    };

    let logs_root = get_logs_root(&state.config_dir());
    let project_name = Path::new(&project_path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown_project".to_string());
    let version = query.version.or(query.file_type);
    let is_old = version.as_deref() == Some("old");

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(ref log_folder) = query.log_folder {
        let trimmed = log_folder.trim();
        if !trimmed.is_empty() {
            let base = logs_root
                .join(&project_name)
                .join(sanitize_folder_segment(trimmed));
            if is_old {
                if let Some(p) = resolve_safe_child_path(&base.join("old_files"), &relative_file) {
                    candidates.push(p);
                }
                if let Some(p) = resolve_safe_child_path(&base.join("old files"), &relative_file) {
                    candidates.push(p);
                }
            } else {
                for sub in ["changes_files", "changes files", "files", "old_files"] {
                    if let Some(p) = resolve_safe_child_path(&base.join(sub), &relative_file) {
                        candidates.push(p);
                    }
                }
            }
        }
    }

    if let Some(ref created_at) = query.created_at {
        if let Ok(millis) = created_at.parse::<i64>() {
            if let Some(date_folder) = format_date_folder_from_millis(millis) {
                let base = logs_root.join(&project_name).join(date_folder);
                let subs: &[&str] = if is_old {
                    &["old_files", "old files"]
                } else {
                    &["changes_files", "changes files", "files"]
                };
                for sub in subs {
                    if let Some(p) = resolve_safe_child_path(&base.join(sub), &relative_file) {
                        candidates.push(p);
                    }
                }
            }
        }
    }

    if let Some(p) = resolve_safe_child_path(Path::new(&project_path), &relative_file) {
        candidates.push(p);
    }

    for path in candidates {
        if path.exists() && path.is_file() {
            if let Ok(bytes) = fs::read(&path) {
                let file_name = Path::new(&relative_file)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "download".to_string());
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header(
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"{file_name}\""),
                    )
                    .body(Body::from(bytes))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
        }
    }

    (
        StatusCode::NOT_FOUND,
        "File not found in backup or original project",
    )
        .into_response()
}

fn add_dir_to_zip<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    dir: &Path,
    zip_prefix: &str,
) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let full_path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_zip_path = format!("{zip_prefix}/{name}");
        if entry.file_type()?.is_dir() {
            add_dir_to_zip(zip, &full_path, &entry_zip_path)?;
        } else if entry.file_type()?.is_file() {
            let bytes = fs::read(&full_path)?;
            zip.start_file(&entry_zip_path, options)
                .map_err(std::io::Error::other)?;
            zip.write_all(&bytes)?;
        }
    }
    Ok(())
}

fn count_log_files(dir: &Path) -> (usize, usize) {
    let mut logs = 0usize;
    let mut files = 0usize;
    if !dir.exists() {
        return (0, 0);
    }
    fn walk(d: &Path, logs: &mut usize, files: &mut usize) {
        if let Ok(entries) = fs::read_dir(d) {
            for entry in entries.flatten() {
                let p = entry.path();
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    walk(&p, logs, files);
                } else if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    if entry.file_name().to_string_lossy().ends_with(".md") {
                        *logs += 1;
                    } else {
                        *files += 1;
                    }
                }
            }
        }
    }
    walk(dir, &mut logs, &mut files);
    (logs, files)
}

#[derive(Debug, Deserialize)]
pub struct ExportPayload {
    pub tasks: Option<Vec<Value>>,
}

pub async fn export_logs(
    State(state): State<AppState>,
    Json(payload): Json<ExportPayload>,
) -> Response {
    let config_dir = state.config_dir();
    let logs_root = get_logs_root(&config_dir);
    let settings = get_settings(&config_dir);

    let tasks = payload.tasks.unwrap_or_default();
    let light_tasks: Vec<Value> = tasks
        .iter()
        .map(|t| {
            let mut obj = t.as_object().cloned().unwrap_or_default();
            obj.remove("fileDiffs");
            Value::Object(obj)
        })
        .collect();

    let manifest = json!({
        "version": "1.0",
        "exportedAt": Utc::now().to_rfc3339(),
        "settings": { "logStoragePath": settings.log_storage_path },
        "tasks": light_tasks
    });

    let cursor = Cursor::new(Vec::<u8>::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let manifest_bytes = match serde_json::to_vec_pretty(&manifest) {
        Ok(b) => b,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": err.to_string() })),
            )
                .into_response();
        }
    };

    if let Err(err) = zip
        .start_file("manifest.json", options)
        .map_err(std::io::Error::other)
        .and_then(|_| zip.write_all(&manifest_bytes))
        .and_then(|_| add_dir_to_zip(&mut zip, &logs_root, "logs"))
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        )
            .into_response();
    }

    let zip_bytes = match zip.finish() {
        Ok(c) => c.into_inner(),
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let (logs_count, files_count) = count_log_files(&logs_root);
    let stats = json!({
        "tasks": tasks.len(),
        "logs": logs_count,
        "files": files_count
    });
    let filename = format!("ohmycode-backup-{}.zip", Utc::now().format("%Y-%m-%d"));

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CONTENT_LENGTH, zip_bytes.len().to_string())
        .header("X-Ohmycode-Stats", stats.to_string())
        .body(Body::from(zip_bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn summarize_diffs(file_diffs: Option<&Map<String, Value>>) -> Value {
    let mut additions = 0usize;
    let mut deletions = 0usize;
    if let Some(diffs) = file_diffs {
        for val in diffs.values() {
            if let Some(diff_text) = val.as_str() {
                for line in diff_text.lines() {
                    if line.starts_with('+') && !line.starts_with("+++") {
                        additions += 1;
                    }
                    if line.starts_with('-') && !line.starts_with("---") {
                        deletions += 1;
                    }
                }
            }
        }
    }
    json!({ "additions": additions, "deletions": deletions })
}

pub async fn import_logs(
    State(state): State<AppState>,
    request: Request,
) -> (StatusCode, Json<Value>) {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let zip_bytes: Vec<u8> = if content_type.contains("multipart/form-data") {
        let mut multipart = match Multipart::from_request(request, &state).await {
            Ok(m) => m,
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "success": false, "error": err.to_string() })),
                )
            }
        };
        let mut uploaded: Option<Vec<u8>> = None;
        while let Ok(Some(field)) = multipart.next_field().await {
            if field.name() == Some("file") {
                if let Ok(bytes) = field.bytes().await {
                    uploaded = Some(bytes.to_vec());
                    break;
                }
            }
        }
        match uploaded {
            Some(bytes) => bytes,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "success": false, "error": "No file uploaded" })),
                )
            }
        }
    } else {
        match axum::body::to_bytes(request.into_body(), 100 * 1024 * 1024).await {
            Ok(bytes) => bytes.to_vec(),
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "success": false, "error": err.to_string() })),
                )
            }
        }
    };

    let mut archive = match ZipArchive::new(Cursor::new(zip_bytes)) {
        Ok(a) => a,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "Invalid or corrupted ZIP file" })),
            )
        }
    };

    let manifest_raw = {
        let mut entry = match archive.by_name("manifest.json") {
            Ok(e) => e,
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "success": false,
                        "error": "Invalid backup: manifest.json not found inside ZIP"
                    })),
                )
            }
        };
        let mut buf = String::new();
        if entry.read_to_string(&mut buf).is_err() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Invalid manifest.json: could not parse JSON"
                })),
            );
        }
        buf
    };

    let manifest: Value = match serde_json::from_str(&manifest_raw) {
        Ok(v) => v,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Invalid manifest.json: could not parse JSON"
                })),
            )
        }
    };

    let has_version = manifest
        .get("version")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let raw_tasks = match manifest.get("tasks").and_then(Value::as_array) {
        Some(arr) if has_version => arr,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Invalid manifest.json: missing version or tasks fields"
                })),
            )
        }
    };

    let logs_root = get_logs_root(&state.config_dir());
    let mut restored_files = 0usize;

    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if name == "manifest.json" || !name.starts_with("logs/") {
            continue;
        }
        let rel = &name["logs/".len()..];
        let Some(dest_path) = resolve_safe_child_path(&logs_root, rel) else {
            continue;
        };
        if let Some(parent) = dest_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_ok() && fs::write(&dest_path, &buf).is_ok() {
            restored_files += 1;
        }
    }

    let tasks: Vec<Value> = raw_tasks
        .iter()
        .map(|t| {
            let mut obj = t.as_object().cloned().unwrap_or_default();
            let file_diffs = obj.remove("fileDiffs");
            let file_diffs_map = file_diffs.as_ref().and_then(Value::as_object);
            let has_saved = obj
                .get("hasSavedDiffs")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| file_diffs_map.is_some_and(|m| !m.is_empty()));
            obj.insert("hasSavedDiffs".to_string(), Value::Bool(has_saved));
            if !obj.contains_key("diffStats") {
                obj.insert("diffStats".to_string(), summarize_diffs(file_diffs_map));
            }
            Value::Object(obj)
        })
        .collect();

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "tasks": tasks,
            "stats": {
                "tasks": tasks.len(),
                "files": restored_files
            }
        })),
    )
}
