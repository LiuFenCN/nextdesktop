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
    DATA_ROOT
        .get_or_init(|| root.unwrap_or_else(default_root))
        .clone()
}

/// Return the configured root, or the platform default if `init` never ran.
pub fn root() -> PathBuf {
    DATA_ROOT.get().cloned().unwrap_or_else(default_root)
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

/// Launch marker for dirty-exit detection (see `config::write_run_marker`).
pub fn run_marker_path() -> PathBuf {
    root().join("nexdesk-run.json")
}

pub fn thumb_dir() -> PathBuf {
    root().join("nexdesk-thumbs")
}

/// Ensure the data root exists on disk (idempotent).
pub fn ensure_dir() -> std::io::Result<()> {
    std::fs::create_dir_all(root())
}

/// A directory this process can really write into: `%TEMP%` when it answers,
/// then the data root, then the folder the executable lives in.
///
/// `%TEMP%` is the obvious place for scratch files, but it is not a promise.
/// A launch can land in an integrity level that is not allowed to write *up* —
/// measured with a process running Low, because the exe had inherited a Low
/// mandatory label from its own folder — and then every artifact that lives in
/// `%TEMP%` or the data root fails *quietly*: the debug log stays empty, the
/// tray helper script is never written, and a live process looks dead. The
/// data root is where the config already survives; the executable's folder is
/// where the process itself demonstrably can write, since it was loaded from
/// it. First one that accepts a file wins.
pub fn work_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let temp = std::env::temp_dir();
        let root = root();
        let _ = std::fs::create_dir_all(&root);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        for cand in [Some(temp.clone()), Some(root), exe_dir].into_iter().flatten() {
            if writable(&cand) {
                return cand;
            }
        }
        temp
    })
    .clone()
}

/// Does a write actually land here? `metadata().is_dir()` is not enough: a
/// directory can exist and still refuse us.
fn writable(dir: &std::path::Path) -> bool {
    let probe = dir.join("nexdesk-writable.probe");
    match std::fs::write(&probe, b"1") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
