use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{NaiveDate, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::git_exec::{
    commit, get_current_branch, get_diff, get_full_head, get_recent_commit_lines, get_short_head,
    get_status_porcelain, is_inside_work_tree, read_git_config_value, run_git, run_global_git,
    stage_all, stage_files, unstage_all, unstage_files,
};
use crate::state::AppState;
use crate::storage::get_settings;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".svelte-kit",
    "dist",
    "build",
    ".vscode",
    "out",
    "target",
    "vendor",
    ".gradle",
    ".idea",
    "bin",
    "obj",
];

const IGNORED_FUNCTIONS: &[&str] = &[
    "onMount",
    "onDestroy",
    "$state",
    "$derived",
    "$props",
    "$effect",
];

fn resolve_safe_file_path(project_path: &str, file: &str) -> Option<PathBuf> {
    let root = Path::new(project_path);
    let rel = Path::new(file);
    if rel.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(c) => clean.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(root.join(clean))
}

fn status_type_label(code: char) -> &'static str {
    match code {
        'A' | '?' => "Added",
        'D' => "Deleted",
        'R' => "Renamed",
        _ => "Modified",
    }
}

#[derive(Debug, Clone)]
struct GitFileEntry {
    file: String,
    status: String,
    change_type: String,
    is_staged: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiffStats {
    additions: usize,
    deletions: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionEntry {
    file: String,
    status: String,
    #[serde(rename = "type")]
    change_type: String,
    is_staged: bool,
    functions: Vec<String>,
    diff: String,
    stats: DiffStats,
}

fn get_directory_diff(dir_path: &Path, relative_root: &str, depth: usize) -> (String, usize) {
    if depth > 4 {
        return (String::new(), 0);
    }
    let mut diff = String::new();
    let mut additions = 0usize;

    let Ok(entries) = fs::read_dir(dir_path) else {
        return (diff, additions);
    };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if IGNORED_DIRS.contains(&name.as_str()) {
            continue;
        }
        let full_path = entry.path();
        let rel_path = Path::new(relative_root)
            .join(&name)
            .to_string_lossy()
            .into_owned();
        let Ok(meta) = fs::symlink_metadata(&full_path) else {
            continue;
        };
        if meta.is_dir() {
            let (sub_diff, sub_add) = get_directory_diff(&full_path, &rel_path, depth + 1);
            diff.push_str(&sub_diff);
            additions += sub_add;
        } else if meta.is_file() && meta.len() <= 200 * 1024 {
            if let Ok(content) = fs::read_to_string(&full_path) {
                let lines: Vec<&str> = content.split('\n').collect();
                diff.push_str(&format!("\n--- {rel_path} ---\n"));
                for line in &lines {
                    diff.push('+');
                    diff.push_str(line);
                    diff.push('\n');
                }
                additions += lines.len();
            }
        }
    }

    (diff, additions)
}

async fn process_suggestion(
    target_path: &str,
    change: GitFileEntry,
    include_diff: bool,
) -> SuggestionEntry {
    if !include_diff {
        return SuggestionEntry {
            file: change.file,
            status: change.status,
            change_type: change.change_type,
            is_staged: change.is_staged,
            functions: Vec::new(),
            diff: String::new(),
            stats: DiffStats {
                additions: 0,
                deletions: 0,
            },
        };
    }

    let mut functions: Vec<String> = Vec::new();
    let mut diff_data = String::new();
    let mut diff_stats = DiffStats {
        additions: 0,
        deletions: 0,
    };

    let full_path = Path::new(target_path).join(&change.file);

    if change.change_type != "Deleted" {
        let is_huge = fs::metadata(&full_path)
            .map(|m| m.is_file() && m.len() > 250 * 1024)
            .unwrap_or(false);
        if is_huge {
            return SuggestionEntry {
                file: change.file,
                status: change.status,
                change_type: change.change_type,
                is_staged: change.is_staged,
                functions: Vec::new(),
                diff: "File diff skipped (File too large)".to_string(),
                stats: DiffStats {
                    additions: 0,
                    deletions: 0,
                },
            };
        }

        if change.status == "?"
            || change.status == "??"
            || (change.is_staged && change.status == "A")
        {
            if let Ok(meta) = fs::symlink_metadata(&full_path) {
                if meta.is_dir() {
                    let (dir_diff, adds) = get_directory_diff(&full_path, &change.file, 0);
                    diff_data = if dir_diff.is_empty() {
                        "New empty directory".to_string()
                    } else {
                        dir_diff
                    };
                    diff_stats.additions = adds;
                } else if let Ok(content) = fs::read_to_string(&full_path) {
                    let lines: Vec<&str> = content.split('\n').collect();
                    let mut preview = lines
                        .iter()
                        .take(1000)
                        .map(|l| format!("+{l}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if lines.len() > 1000 {
                        preview.push_str("\n... [Diff truncated to 1000 lines] ...\n");
                    }
                    diff_data = preview;
                    diff_stats.additions = lines.len();

                    let path_str = full_path.to_string_lossy();
                    if path_str.ends_with(".ts")
                        || path_str.ends_with(".js")
                        || path_str.ends_with(".svelte")
                    {
                        let re = Regex::new(
                            r"(?:function\s+(\w+)|const\s+(\w+)\s*=\s*(?:\([^)]*\)|[^\n=]+)\s*=>)",
                        )
                        .expect("valid regex");
                        for caps in re.captures_iter(&content) {
                            if let Some(m) = caps.get(1).or_else(|| caps.get(2)) {
                                let name = m.as_str();
                                if !IGNORED_FUNCTIONS.contains(&name) {
                                    functions.push(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        } else if let Ok(raw_diff) = get_diff(target_path, &change.file, change.is_staged).await {
            diff_data = raw_diff;
            let hunk_re = Regex::new(r"@@.*@@\s+(?:.*?\s+)?(\w+)").expect("valid regex");
            let fn_re = Regex::new(r"(?:function\s+|const\s+)(\w+)\s*=?\s*(?:\(|=)")
                .expect("valid regex");

            for line in diff_data.split('\n') {
                if line.starts_with('+') && !line.starts_with("+++") {
                    diff_stats.additions += 1;
                    if let Some(caps) = fn_re.captures(line) {
                        if let Some(m) = caps.get(1) {
                            functions.push(m.as_str().to_string());
                        }
                    }
                } else if line.starts_with('-') && !line.starts_with("---") {
                    diff_stats.deletions += 1;
                } else if line.starts_with("@@") {
                    if let Some(caps) = hunk_re.captures(line) {
                        if let Some(m) = caps.get(1) {
                            let token = m.as_str();
                            if !token.chars().all(|c| c.is_ascii_digit()) {
                                functions.push(token.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut seen = HashSet::new();
    let dedup_functions: Vec<String> = functions
        .into_iter()
        .filter(|f| f.len() > 2 && seen.insert(f.clone()))
        .take(8)
        .collect();

    SuggestionEntry {
        file: change.file,
        status: change.status,
        change_type: change.change_type,
        is_staged: change.is_staged,
        functions: dedup_functions,
        diff: diff_data,
        stats: diff_stats,
    }
}

#[derive(Debug, Deserialize)]
pub struct GitStatusQuery {
    pub path: Option<String>,
    pub file: Option<String>,
    pub staged: Option<String>,
    pub diff: Option<String>,
}

pub async fn get_git_status(Query(query): Query<GitStatusQuery>) -> (StatusCode, Json<Value>) {
    let target_path = query.path.filter(|s| !s.is_empty()).unwrap_or_else(|| {
        std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".to_string())
    });
    let requested_file = query.file.filter(|s| !s.is_empty());
    let requested_staged = query.staged.as_deref() == Some("true");
    let include_diff = query.diff.as_deref() == Some("1") || requested_file.is_some();

    if !Path::new(&target_path).exists() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Directory does not exist" })),
        );
    }

    if !is_inside_work_tree(&target_path).await {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Not a git repository" })),
        );
    }

    let status_output = match get_status_porcelain(&target_path, None).await {
        Ok(out) => out,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": err.message })),
            )
        }
    };

    let mut staged_files: Vec<GitFileEntry> = Vec::new();
    let mut unstaged_files: Vec<GitFileEntry> = Vec::new();

    for line in status_output.split('\n') {
        if line.trim().is_empty() || line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let file_path = line[3..].replace('"', "").trim().to_string();

        if x != ' ' && x != '?' {
            staged_files.push(GitFileEntry {
                file: file_path.clone(),
                status: x.to_string(),
                change_type: status_type_label(x).to_string(),
                is_staged: true,
            });
        }

        if y != ' ' || (x == '?' && y == '?') {
            let effective = if y == ' ' { x } else { y };
            unstaged_files.push(GitFileEntry {
                file: file_path,
                status: if y == '?' {
                    "?".to_string()
                } else {
                    y.to_string()
                },
                change_type: status_type_label(effective).to_string(),
                is_staged: false,
            });
        }
    }

    if let Some(req_file) = requested_file {
        let source_list = if requested_staged {
            &staged_files
        } else {
            &unstaged_files
        };
        let entry = source_list
            .iter()
            .find(|item| item.file == req_file)
            .cloned()
            .unwrap_or_else(|| GitFileEntry {
                file: req_file,
                status: "M".to_string(),
                change_type: "Modified".to_string(),
                is_staged: requested_staged,
            });
        let change = process_suggestion(&target_path, entry, true).await;
        return (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "path": target_path,
                "change": change
            })),
        );
    }

    let mut suggestions = Vec::with_capacity(unstaged_files.len());
    for item in unstaged_files {
        suggestions.push(process_suggestion(&target_path, item, include_diff).await);
    }
    let mut staged_changes = Vec::with_capacity(staged_files.len());
    for item in staged_files {
        staged_changes.push(process_suggestion(&target_path, item, include_diff).await);
    }

    let recent_commits = get_recent_commit_lines(&target_path, 3).await;
    let active_branch = get_current_branch(&target_path)
        .await
        .unwrap_or_else(|_| "main".to_string());

    let staged_count = staged_changes.len();
    let unstaged_count = suggestions.len();

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "path": target_path,
            "branch": active_branch,
            "suggestions": suggestions,
            "stagedChanges": staged_changes,
            "recentCommits": recent_commits,
            "counts": {
                "staged": staged_count,
                "unstaged": unstaged_count,
                "total": staged_count + unstaged_count
            }
        })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagePayload {
    pub project_path: Option<String>,
    pub file: Option<String>,
    pub stage: Option<bool>,
    pub all: Option<bool>,
}

pub async fn put_git_stage(Json(payload): Json<StagePayload>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };
    let should_stage = payload.stage.unwrap_or(false);

    let result = if payload.all.unwrap_or(false) {
        if should_stage {
            stage_all(&project_path).await
        } else {
            unstage_all(&project_path).await
        }
    } else {
        let Some(file) = payload.file.filter(|f| !f.is_empty()) else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "error": "File is required" })),
            );
        };
        if should_stage {
            stage_files(&project_path, &[file]).await
        } else {
            unstage_files(&project_path, &[file]).await
        }
    };

    match result {
        Ok(_) => (StatusCode::OK, Json(json!({ "success": true }))),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Git command failed",
                "raw": err.raw_message()
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPayload {
    pub project_path: Option<String>,
    pub message: Option<String>,
    pub files: Option<Vec<String>>,
}

pub async fn post_git_commit(
    State(state): State<AppState>,
    Json(payload): Json<CommitPayload>,
) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };
    let Some(message) = payload.message.filter(|m| !m.trim().is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Commit message is required" })),
        );
    };

    let files = payload.files.unwrap_or_default();
    if !files.is_empty() {
        if let Err(err) = stage_files(&project_path, &files).await {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Git staging failed.",
                    "raw": err.raw_message()
                })),
            );
        }
    } else {
        match get_status_porcelain(&project_path, None).await {
            Ok(status) => {
                let has_staged = status.lines().any(|line| {
                    line.chars()
                        .next()
                        .is_some_and(|c| c != ' ' && c != '?')
                });
                if !has_staged {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({
                            "success": false,
                            "error": "No staged changes to commit. Select files or stage changes first."
                        })),
                    );
                }
            }
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "success": false,
                        "error": "Git staging failed.",
                        "raw": err.raw_message()
                    })),
                );
            }
        }
    }

    let temp_msg_file =
        std::env::temp_dir().join(format!("ohmycode_commit_{}.txt", Uuid::new_v4().simple()));
    if let Err(err) = fs::write(&temp_msg_file, &message) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        );
    }

    let settings = get_settings(&state.config_dir());
    let author_name = match settings
        .git_author_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => name.to_string(),
        None => read_git_config_value(&project_path, "user.name").await,
    };
    let author_email = match settings
        .git_author_email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(email) => email.to_string(),
        None => read_git_config_value(&project_path, "user.email").await,
    };

    let mut env_map = HashMap::new();
    if !author_name.is_empty() {
        env_map.insert("GIT_AUTHOR_NAME".to_string(), author_name.clone());
        env_map.insert("GIT_COMMITTER_NAME".to_string(), author_name);
    }
    if !author_email.is_empty() {
        env_map.insert("GIT_AUTHOR_EMAIL".to_string(), author_email.clone());
        env_map.insert("GIT_COMMITTER_EMAIL".to_string(), author_email);
    }

    let msg_path_str = temp_msg_file.to_string_lossy().into_owned();
    let commit_res = commit(&project_path, &msg_path_str, &files, Some(&env_map)).await;
    let _ = fs::remove_file(&temp_msg_file);

    match commit_res {
        Ok(output) => {
            let commit_hash = get_short_head(&project_path).await.unwrap_or_default();
            (
                StatusCode::OK,
                Json(json!({
                    "success": true,
                    "output": output,
                    "commitHash": commit_hash
                })),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Git commit failed.",
                "raw": err.raw_message()
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoCommitPayload {
    pub project_path: Option<String>,
    pub commit_hash: Option<String>,
}

pub async fn delete_git_undo(Json(payload): Json<UndoCommitPayload>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };

    if let Some(ref hash) = payload.commit_hash {
        if !hash.is_empty() {
            let short_head = get_short_head(&project_path).await.unwrap_or_default();
            let full_head = get_full_head(&project_path).await.unwrap_or_default();
            if short_head != *hash && full_head != *hash {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "success": false,
                        "error": "Cannot undo this log commit because it is no longer the latest commit."
                    })),
                );
            }
        }
    }

    match run_git(&project_path, &["reset", "--soft", "HEAD~1"], 5000, None).await {
        Ok(output) => (
            StatusCode::OK,
            Json(json!({ "success": true, "output": output })),
        ),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Failed to undo commit.",
                "raw": err.raw_message()
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClonePayload {
    pub source_path: Option<String>,
    pub target_path: Option<String>,
}

pub async fn post_git_clone(Json(payload): Json<ClonePayload>) -> (StatusCode, Json<Value>) {
    let Some(source_path) = payload.source_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Source directory does not exist" })),
        );
    };
    let Some(target_path) = payload.target_path.filter(|p| !p.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Target path is required" })),
        );
    };

    let target = Path::new(&target_path);
    if let Some(parent) = target.parent() {
        if !parent.exists() && fs::create_dir_all(parent).is_err() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": "Failed to create target parent directory" })),
            );
        }
    }

    if target.exists()
        && fs::read_dir(target)
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(false)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Target directory already exists and is not empty"
            })),
        );
    }

    if !Path::new(&source_path).join(".git").exists() {
        if let Err(err) = run_git(&source_path, &["init"], 5000, None).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "error": "Failed to initialize source directory as git repository",
                    "raw": err.message
                })),
            );
        }

        let has_files = fs::read_dir(&source_path)
            .map(|rd| {
                rd.flatten()
                    .any(|e| e.file_name().to_string_lossy() != ".git")
            })
            .unwrap_or(false);

        if has_files {
            if let Err(err) = run_git(&source_path, &["add", "."], 10000, None).await {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "success": false,
                        "error": "Failed to initialize source directory as git repository",
                        "raw": err.message
                    })),
                );
            }
            let mut env_map = HashMap::new();
            env_map.insert("GIT_AUTHOR_NAME".to_string(), "ohmycode".to_string());
            env_map.insert(
                "GIT_AUTHOR_EMAIL".to_string(),
                "ohmycode@local".to_string(),
            );
            env_map.insert("GIT_COMMITTER_NAME".to_string(), "ohmycode".to_string());
            env_map.insert(
                "GIT_COMMITTER_EMAIL".to_string(),
                "ohmycode@local".to_string(),
            );
            if let Err(err) = run_git(
                &source_path,
                &["commit", "-m", "Initial commit from ohmycode auto-init"],
                10000,
                Some(&env_map),
            )
            .await
            {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "success": false,
                        "error": "Failed to initialize source directory as git repository",
                        "raw": err.message
                    })),
                );
            }
        }
    }

    match run_global_git(&["clone", &source_path, &target_path], 30000, None).await {
        Ok(_) => (StatusCode::OK, Json(json!({ "success": true }))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "success": false,
                "error": "Failed to clone repository",
                "raw": err.message
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct CommitsQuery {
    pub path: Option<String>,
    pub commit: Option<String>,
    pub file: Option<String>,
}

pub async fn get_git_commits(Query(query): Query<CommitsQuery>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = query.path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Directory does not exist" })),
        );
    };

    if let (Some(commit_hash), Some(file)) = (
        query.commit.as_deref().filter(|s| !s.is_empty()),
        query.file.as_deref().filter(|s| !s.is_empty()),
    ) {
        let clean_file = file.replace('\\', "/");
        return match run_git(
            &project_path,
            &[
                "show",
                "--format=",
                "--strip-trailing-cr",
                "-U3",
                commit_hash,
                "--",
                &clean_file,
            ],
            10000,
            None,
        )
        .await
        {
            Ok(diff) => (
                StatusCode::OK,
                Json(json!({ "success": true, "diff": diff })),
            ),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": "Failed to fetch commit file diff" })),
            ),
        };
    }

    if let Some(commit_hash) = query.commit.as_deref().filter(|s| !s.is_empty()) {
        return match run_git(
            &project_path,
            &["show", "--name-status", "--pretty=format:", commit_hash],
            5000,
            None,
        )
        .await
        {
            Ok(out) => {
                let files: Vec<Value> = out
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .filter_map(|line| {
                        let mut parts = line.split('\t');
                        let status = parts.next()?;
                        let file_path = parts.next()?;
                        let change_type = if status.starts_with('A') {
                            "Added"
                        } else if status.starts_with('D') {
                            "Deleted"
                        } else if status.starts_with('R') {
                            "Renamed"
                        } else {
                            "Modified"
                        };
                        Some(json!({
                            "file": file_path,
                            "type": change_type,
                            "status": status,
                            "isStaged": false
                        }))
                    })
                    .collect();
                (
                    StatusCode::OK,
                    Json(json!({ "success": true, "files": files })),
                )
            }
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": "Failed to fetch commit changed files" })),
            ),
        };
    }

    match run_git(
        &project_path,
        &[
            "log",
            "-n",
            "15",
            "--pretty=format:%h|%an|%ad|%s|%d",
            "--date=short",
        ],
        5000,
        None,
    )
    .await
    {
        Ok(out) => {
            let commits: Vec<Value> = out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let parts: Vec<&str> = line.splitn(5, '|').collect();
                    let hash = parts.first().copied().unwrap_or("");
                    let author = parts.get(1).copied().unwrap_or("");
                    let date = parts.get(2).copied().unwrap_or("");
                    let subject = parts.get(3).copied().unwrap_or("");
                    let refs_raw = parts.get(4).copied().unwrap_or("").trim();
                    let formatted_refs = refs_raw
                        .strip_prefix('(')
                        .and_then(|s| s.strip_suffix(')'))
                        .unwrap_or(refs_raw);
                    let created_at = NaiveDate::parse_from_str(date, "%Y-%m-%d")
                        .ok()
                        .and_then(|d| d.and_hms_opt(0, 0, 0))
                        .map(|dt| dt.and_utc().timestamp_millis())
                        .unwrap_or_else(|| Utc::now().timestamp_millis());
                    json!({
                        "id": hash,
                        "title": subject,
                        "author": author,
                        "date": date,
                        "refs": formatted_refs,
                        "files": [],
                        "createdAt": created_at
                    })
                })
                .collect();
            (
                StatusCode::OK,
                Json(json!({ "success": true, "commits": commits })),
            )
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.message })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscardPayload {
    pub project_path: Option<String>,
    pub file: Option<String>,
    pub all: Option<bool>,
}

pub async fn post_git_discard(Json(payload): Json<DiscardPayload>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };

    if payload.all.unwrap_or(false) {
        if let Err(err) = run_git(&project_path, &["checkout", "--", "."], 10000, None).await {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Bulk discard failed",
                    "raw": err.raw_message()
                })),
            );
        }
        if let Err(err) = run_git(&project_path, &["clean", "-fd"], 10000, None).await {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "Bulk discard failed",
                    "raw": err.raw_message()
                })),
            );
        }
        return (StatusCode::OK, Json(json!({ "success": true })));
    }

    let Some(file) = payload.file.filter(|f| !f.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "File is required" })),
        );
    };

    let Some(full_path) = resolve_safe_file_path(&project_path, &file) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Invalid file path" })),
        );
    };

    let status_out = get_status_porcelain(&project_path, Some(&file))
        .await
        .unwrap_or_default();
    if status_out.starts_with("??") {
        if let Ok(meta) = fs::symlink_metadata(&full_path) {
            let res = if meta.is_dir() {
                fs::remove_dir_all(&full_path)
            } else {
                fs::remove_file(&full_path)
            };
            if let Err(err) = res {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "success": false,
                        "error": format!("Discard failed for {file}"),
                        "raw": err.to_string()
                    })),
                );
            }
        }
    } else if let Err(err) = run_git(&project_path, &["checkout", "--", &file], 5000, None).await {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": format!("Discard failed for {file}"),
                "raw": err.raw_message()
            })),
        );
    }

    (StatusCode::OK, Json(json!({ "success": true })))
}

#[derive(Debug, Deserialize)]
pub struct FileQuery {
    pub path: Option<String>,
    pub file: Option<String>,
}

pub async fn get_git_file(Query(query): Query<FileQuery>) -> (StatusCode, Json<Value>) {
    let (Some(project_path), Some(file)) = (
        query.path.filter(|p| Path::new(p).exists()),
        query.file.filter(|f| !f.is_empty()),
    ) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Valid project path and file are required"
            })),
        );
    };

    let Some(full_path) = resolve_safe_file_path(&project_path, &file) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Invalid file path" })),
        );
    };

    if !full_path.exists() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "error": "File does not exist" })),
        );
    }

    match fs::read_to_string(&full_path) {
        Ok(content) => (
            StatusCode::OK,
            Json(json!({ "success": true, "content": content })),
        ),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutFilePayload {
    pub project_path: Option<String>,
    pub file: Option<String>,
    pub content: Option<String>,
}

pub async fn put_git_file(Json(payload): Json<PutFilePayload>) -> (StatusCode, Json<Value>) {
    let (Some(project_path), Some(file), Some(content)) = (
        payload.project_path.filter(|p| Path::new(p).exists()),
        payload.file.filter(|f| !f.is_empty()),
        payload.content,
    ) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Valid project path, file, and content are required"
            })),
        );
    };

    let Some(full_path) = resolve_safe_file_path(&project_path, &file) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Invalid file path" })),
        );
    };

    if !full_path.exists() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "error": "File does not exist" })),
        );
    }

    match fs::write(&full_path, content) {
        Ok(_) => (StatusCode::OK, Json(json!({ "success": true }))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "error": err.to_string() })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPathPayload {
    pub project_path: Option<String>,
}

pub async fn post_git_pull(Json(payload): Json<ProjectPathPayload>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };

    match run_git(&project_path, &["pull"], 30000, None).await {
        Ok(output) => (
            StatusCode::OK,
            Json(json!({ "success": true, "output": output })),
        ),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Git pull failed.",
                "raw": err.raw_message()
            })),
        ),
    }
}

pub async fn post_git_push(Json(payload): Json<ProjectPathPayload>) -> (StatusCode, Json<Value>) {
    let Some(project_path) = payload.project_path.filter(|p| Path::new(p).exists()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Valid project path is required" })),
        );
    };

    match run_git(&project_path, &["push"], 30000, None).await {
        Ok(output) => (
            StatusCode::OK,
            Json(json!({ "success": true, "output": output })),
        ),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": "Git push failed.",
                "raw": err.raw_message()
            })),
        ),
    }
}
