use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct GitError {
    pub stdout: String,
    pub stderr: String,
    pub message: String,
}

impl GitError {
    pub fn raw_message(&self) -> String {
        if !self.stdout.trim().is_empty() {
            self.stdout.clone()
        } else if !self.stderr.trim().is_empty() {
            self.stderr.clone()
        } else {
            self.message.clone()
        }
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for GitError {}

pub async fn run_global_git(
    args: &[&str],
    timeout_ms: u64,
    extra_env: Option<&HashMap<String, String>>,
) -> Result<String, GitError> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }

    if let Some(envs) = extra_env {
        for (k, v) in envs {
            cmd.env(k, v);
        }
    }

    let output = tokio::time::timeout(Duration::from_millis(timeout_ms), cmd.output())
        .await
        .map_err(|_| GitError {
            stdout: String::new(),
            stderr: String::new(),
            message: format!("Git command timed out after {timeout_ms}ms"),
        })?
        .map_err(|err| GitError {
            stdout: String::new(),
            stderr: String::new(),
            message: format!("Failed to spawn git: {err}"),
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    if output.status.success() {
        Ok(stdout)
    } else {
        Err(GitError {
            stdout,
            stderr: stderr.clone(),
            message: if stderr.trim().is_empty() {
                format!("Git exited with status {:?}", output.status.code())
            } else {
                stderr.trim().to_string()
            },
        })
    }
}

pub async fn run_git(
    project_path: &str,
    args: &[&str],
    timeout_ms: u64,
    extra_env: Option<&HashMap<String, String>>,
) -> Result<String, GitError> {
    let mut full_args = Vec::with_capacity(args.len() + 2);
    full_args.push("-C");
    full_args.push(project_path);
    full_args.extend_from_slice(args);
    run_global_git(&full_args, timeout_ms, extra_env).await
}

pub async fn read_git_config_value(project_path: &str, key: &str) -> String {
    if let Ok(val) = run_global_git(&["config", "--global", "--get", key], 5000, None).await {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if !project_path.is_empty() {
        if let Ok(val) = run_git(project_path, &["config", "--get", key], 5000, None).await {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

pub async fn write_global_git_config(key: &str, value: &str) -> Result<String, GitError> {
    run_global_git(&["config", "--global", key, value], 5000, None).await
}

pub async fn is_inside_work_tree(project_path: &str) -> bool {
    run_git(
        project_path,
        &["rev-parse", "--is-inside-work-tree"],
        5000,
        None,
    )
    .await
    .map(|out| out.trim() == "true")
    .unwrap_or(false)
}

pub async fn get_status_porcelain(
    project_path: &str,
    file: Option<&str>,
) -> Result<String, GitError> {
    match file {
        Some(f) => run_git(project_path, &["status", "--porcelain", "--", f], 5000, None).await,
        None => run_git(project_path, &["status", "--porcelain"], 5000, None).await,
    }
}

pub async fn get_diff(project_path: &str, file: &str, staged: bool) -> Result<String, GitError> {
    if staged {
        run_git(
            project_path,
            &["diff", "--cached", "-U3", "--", file],
            2000,
            None,
        )
        .await
    } else {
        run_git(project_path, &["diff", "-U3", "--", file], 2000, None).await
    }
}

pub async fn stage_files(project_path: &str, files: &[String]) -> Result<String, GitError> {
    let mut args: Vec<&str> = vec!["add", "--"];
    for f in files {
        args.push(f.as_str());
    }
    run_git(project_path, &args, 5000, None).await
}

pub async fn stage_all(project_path: &str) -> Result<String, GitError> {
    run_git(project_path, &["add", "."], 5000, None).await
}

pub async fn unstage_files(project_path: &str, files: &[String]) -> Result<String, GitError> {
    let mut args: Vec<&str> = vec!["reset", "HEAD", "--"];
    for f in files {
        args.push(f.as_str());
    }
    run_git(project_path, &args, 5000, None).await
}

pub async fn unstage_all(project_path: &str) -> Result<String, GitError> {
    run_git(project_path, &["reset", "HEAD", "."], 5000, None).await
}

pub async fn get_recent_commit_lines(project_path: &str, count: usize) -> Vec<String> {
    let count_str = count.to_string();
    run_git(
        project_path,
        &["log", "-n", &count_str, "--oneline"],
        5000,
        None,
    )
    .await
    .map(|out| {
        out.lines()
            .filter(|line| !line.trim().is_empty())
            .map(ToString::to_string)
            .collect()
    })
    .unwrap_or_default()
}

pub async fn get_short_head(project_path: &str) -> Result<String, GitError> {
    run_git(project_path, &["rev-parse", "--short", "HEAD"], 5000, None)
        .await
        .map(|s| s.trim().to_string())
}

pub async fn get_full_head(project_path: &str) -> Result<String, GitError> {
    run_git(project_path, &["rev-parse", "HEAD"], 5000, None)
        .await
        .map(|s| s.trim().to_string())
}

pub async fn get_current_branch(project_path: &str) -> Result<String, GitError> {
    run_git(
        project_path,
        &["rev-parse", "--abbrev-ref", "HEAD"],
        5000,
        None,
    )
    .await
    .map(|s| s.trim().to_string())
}

pub async fn get_latest_commit_field(
    project_path: &str,
    format: &str,
    extra_args: &[&str],
) -> Result<String, GitError> {
    let fmt_arg = format!("--format={format}");
    let mut args: Vec<&str> = vec!["log", "-n", "1", &fmt_arg];
    args.extend_from_slice(extra_args);
    run_git(project_path, &args, 5000, None)
        .await
        .map(|s| s.trim().to_string())
}

pub async fn commit(
    project_path: &str,
    message_file: &str,
    files: &[String],
    extra_env: Option<&HashMap<String, String>>,
) -> Result<String, GitError> {
    let mut args: Vec<&str> = vec!["commit", "--no-verify", "-F", message_file];
    if !files.is_empty() {
        args.push("--");
        for f in files {
            args.push(f.as_str());
        }
    }
    run_git(project_path, &args, 15000, extra_env).await
}

pub async fn get_file_at_ref(
    project_path: &str,
    git_ref: &str,
    relative_file: &str,
) -> Option<String> {
    let git_path = relative_file.replace('\\', "/");
    let spec = format!("{git_ref}:{git_path}");
    run_git(project_path, &["show", &spec], 5000, None)
        .await
        .ok()
}

pub async fn compute_files_diff(old_path: &str, new_path: &str) -> String {
    let old_exists = !old_path.is_empty() && Path::new(old_path).exists();
    let new_exists = !new_path.is_empty() && Path::new(new_path).exists();
    if !old_exists && !new_exists {
        return String::new();
    }

    let empty_temp = std::env::temp_dir().join("ohmycode_empty_base.tmp");
    if !empty_temp.exists() {
        let _ = fs::write(&empty_temp, "");
    }
    let empty_str = empty_temp.to_string_lossy().into_owned();
    let safe_old = if old_exists { old_path } else { &empty_str };
    let safe_new = if new_exists { new_path } else { &empty_str };

    match run_global_git(
        &[
            "diff",
            "--no-index",
            "--strip-trailing-cr",
            "-U3",
            "--",
            safe_old,
            safe_new,
        ],
        10000,
        None,
    )
    .await
    {
        Ok(stdout) => stdout,
        Err(err) => err.stdout,
    }
}
