use std::path::PathBuf;

use tauri::AppHandle;

#[derive(Clone, Default)]
pub struct AppState {
    pub tauri_handle: Option<AppHandle>,
    pub config_dir_override: Option<PathBuf>,
}

impl AppState {
    pub fn with_tauri(handle: AppHandle) -> Self {
        Self {
            tauri_handle: Some(handle),
            config_dir_override: None,
        }
    }

    pub fn with_config_dir(dir: PathBuf) -> Self {
        Self {
            tauri_handle: None,
            config_dir_override: Some(dir),
        }
    }

    pub fn config_dir(&self) -> PathBuf {
        if let Some(dir) = &self.config_dir_override {
            return dir.clone();
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".ohmycode")
    }
}
