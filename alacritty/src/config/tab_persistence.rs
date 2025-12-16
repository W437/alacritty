//! Tab session persistence for saving and restoring tabs across sessions.

use std::env;
use std::fs;
use std::path::PathBuf;

use log::{error, info};
use serde::{Deserialize, Serialize};

/// A saved tab session containing all tabs and their state.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TabSession {
    /// List of saved tabs.
    pub tabs: Vec<TabState>,

    /// Index of the active tab when saved.
    pub active_index: usize,

    /// Version for future compatibility.
    pub version: u32,
}

impl Default for TabSession {
    fn default() -> Self {
        Self { tabs: Vec::new(), active_index: 0, version: 1 }
    }
}

/// State of a single tab for persistence.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TabState {
    /// Display title of the tab.
    pub title: String,

    /// Working directory (if known).
    pub working_directory: Option<String>,

    /// Whether the title was user-set.
    pub title_is_user_set: bool,
}

impl TabState {
    /// Create a new tab state.
    pub fn new(title: String, working_directory: Option<String>, title_is_user_set: bool) -> Self {
        Self { title, working_directory, title_is_user_set }
    }
}

/// Get the path to the tab session file.
pub fn session_file_path() -> Option<PathBuf> {
    // Try XDG config first, then fall back to home directory.
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg_config) = env::var("XDG_CONFIG_HOME") {
            return Some(PathBuf::from(xdg_config).join("alacritty").join("tab_session.json"));
        }
        if let Ok(home) = env::var("HOME") {
            return Some(
                PathBuf::from(home).join(".config").join("alacritty").join("tab_session.json"),
            );
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return Some(PathBuf::from(appdata).join("alacritty").join("tab_session.json"));
        }
    }

    None
}

/// Save a tab session to disk.
pub fn save_session(session: &TabSession) -> Result<(), String> {
    let path = session_file_path().ok_or("Could not determine data directory")?;

    // Ensure parent directory exists.
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create directory: {}", e))?;
        }
    }

    let json =
        serde_json::to_string_pretty(session).map_err(|e| format!("Failed to serialize: {}", e))?;

    fs::write(&path, json).map_err(|e| format!("Failed to write file: {}", e))?;

    info!("Saved tab session with {} tabs to {:?}", session.tabs.len(), path);
    Ok(())
}

/// Load a tab session from disk.
pub fn load_session() -> Option<TabSession> {
    let path = session_file_path()?;

    if !path.exists() {
        info!("No saved tab session found at {:?}", path);
        return None;
    }

    let contents = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => {
            error!("Failed to read tab session file: {}", e);
            return None;
        },
    };

    match serde_json::from_str(&contents) {
        Ok(session) => {
            info!("Loaded tab session from {:?}", path);
            Some(session)
        },
        Err(e) => {
            error!("Failed to parse tab session file: {}", e);
            None
        },
    }
}

/// Delete the saved tab session file.
pub fn clear_session() -> Result<(), String> {
    let path = session_file_path().ok_or("Could not determine data directory")?;

    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("Failed to delete session file: {}", e))?;
        info!("Cleared saved tab session");
    }

    Ok(())
}
