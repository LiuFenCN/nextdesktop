//! Centralized app-data path resolution.
//!
//! Historically every module hardcoded this developer's machine path (e.g.
//! `<checkout>\\nexdesk-config.json`). On any other machine those files
//! silently did not exist, so the app fell back to empty defaults — config,
//! boxes, zones and the thumbnail cache all "never saved".
//!
//! This module resolves one stable data root per platform and lets every
//! module ask for its file under it. The root is a `OnceLock`, so it can be
//! primed from `lib.rs::setup` (Tauri's real `app_config_dir`) while free
//! functions that do not carry an `AppHandle` can still read it.

use std::path::PathBuf;
use std::sync::OnceLock;

static DATA_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Prime the data root. Idempotent — first call wins, later calls are no-ops.
/// Pass `None` to use the platform default (derived from env vars).
pub fn init(root: Option<PathBuf>) -> PathBuf {
    DATA_ROOT.get_or_init(|| root.unwrap_or_else(default_root)).clone()
}

/// Return the configured root, or the platform default if `init` never ran.
pub fn root() -> PathBuf {
    DATA_ROOT
        .get()
        .cloned()
        .unwrap_or_else(default_root)
}

fn default_root() -> PathBuf {
    // Windows: %APPDATA%\com.nexdesk.app — matches Tauri's app_config_dir.
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("com.nexdesk.app");
    }
    // macOS: ~/Library/Application Support/com.nexdesk.app
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Library/Application Support/com.nexdesk.app");
        }
    }
    // Other Unix: $XDG_DATA_HOME/nexdesk (fall back to ~/.local/share/nexdesk).
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("nexdesk");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".local/share/nexdesk");
        }
    }
    // Last resort: next to the running executable.
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    root().join("nexdesk-config.json")
}

pub fn boxes_path() -> PathBuf {
    root().join("nexdesk-boxes.json")
}

pub fn zones_path() -> PathBuf {
    root().join("nexdesk-zones.json")
}

pub fn dock_path() -> PathBuf {
    root().join("nexdesk-dock.json")
}

/// Launch marker for dirty-exit detection (see `config::write_run_marker`).
pub fn run_marker_path() -> PathBuf {
    root().join("nexdesk-run.json")
}

pub fn thumb_dir() -> PathBuf {
    root().join("nexdesk-thumbs")
}

/// Legacy in-repo config file (pre-migration layout). Relative to CWD so it
/// keeps working when the app is launched from the repository root.
pub fn legacy_repo_config() -> PathBuf {
    PathBuf::from("nexdesk-config.json")
}

pub fn legacy_repo_boxes() -> PathBuf {
    PathBuf::from("nexdesk-boxes.json")
}

pub fn legacy_repo_zones() -> PathBuf {
    PathBuf::from("nexdesk-zones.json")
}

/// FNV-1a 64 — stable cache-key hash for thumbnail filenames.
pub fn hash_name(src: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in src.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}.jpg")
}

/// Ensure the data root exists on disk (idempotent).
pub fn ensure_dir() -> std::io::Result<()> {
    std::fs::create_dir_all(root())
}
