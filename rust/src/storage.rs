use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_storage_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_author_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_author_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_global_git_author: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub title: String,
    pub content: String,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub id: String,
    pub title: String,
    pub before_code: String,
    pub after_code: String,
    pub view_mode: String,
    pub layout: String,
    pub created_at: i64,
    pub updated_at: i64,
}

pub fn get_settings(config_dir: &Path) -> AppSettings {
    let path = config_dir.join("config.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_settings(config_dir: &Path, settings: &AppSettings) -> std::io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let path = config_dir.join("config.json");
    let serialized = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    fs::write(path, serialized)
}

pub fn get_default_logs_root(config_dir: &Path) -> PathBuf {
    config_dir.join("logs")
}

pub fn get_logs_root(config_dir: &Path) -> PathBuf {
    let settings = get_settings(config_dir);
    if let Some(custom) = settings.log_storage_path {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    get_default_logs_root(config_dir)
}

pub fn get_snippets(config_dir: &Path) -> Vec<Snippet> {
    let path = config_dir.join("snippets.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_snippets(config_dir: &Path, snippets: &[Snippet]) -> std::io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let path = config_dir.join("snippets.json");
    let serialized = serde_json::to_string_pretty(snippets).map_err(std::io::Error::other)?;
    fs::write(path, serialized)
}

pub fn get_comparisons(config_dir: &Path) -> Vec<Comparison> {
    let path = config_dir.join("comparisons.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_comparisons(config_dir: &Path, comparisons: &[Comparison]) -> std::io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let path = config_dir.join("comparisons.json");
    let serialized = serde_json::to_string_pretty(comparisons).map_err(std::io::Error::other)?;
    fs::write(path, serialized)
}
