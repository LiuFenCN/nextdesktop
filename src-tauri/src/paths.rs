//! Centralized app-data path resolution.
//!
//! Historically every module hardcoded this developer's machine path (e.g.
//! `<checkout>\\nextdesktop-config.json`). On any other machine those files
//! silently did not exist, so the app fell back to empty defaults — config,
//! boxes, zones and the thumbnail cache all "never saved".
//!
//! This module resolves one stable data root per platform and lets every
//! module ask for its file under it. The root is a `OnceLock`, so it can be
//! primed from `lib.rs::setup` (Tauri's real `app_config_dir`) while free
//! functions that do not carry an `AppHandle` can still read it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DATA_ROOT: OnceLock<PathBuf> = OnceLock::new();

const APP_DIR: &str = "com.nextdesktop.app";
const LEGACY_APP_DIR: &str = "com.nexdesk.app";
const LEGACY_FILE_PREFIX: &str = "nexdesk-";
const FILE_PREFIX: &str = "nextdesktop-";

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
    // Windows: %APPDATA%\com.nextdesktop.app — matches Tauri's app_config_dir.
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join(APP_DIR);
    }
    // macOS: ~/Library/Application Support/com.nextdesktop.app
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Library/Application Support").join(APP_DIR);
        }
    }
    // Other Unix: $XDG_DATA_HOME/nextdesktop (fall back to ~/.local/share/nextdesktop).
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("nextdesktop");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".local/share/nextdesktop");
        }
    }
    // Last resort: next to the running executable.
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn legacy_root() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join(LEGACY_APP_DIR));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support").join(LEGACY_APP_DIR));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("nexdesk"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            return Some(PathBuf::from(home).join(".local/share/nexdesk"));
        }
    }
    #[allow(unreachable_code)]
    None
}

/// One-time upgrade path from the old `com.nexdesk.app` / `nexdesk-*` names.
///
/// The old data directory is renamed into the new one, and every data file is
/// renamed to its `nextdesktop-*` counterpart. If the old app left a directory
/// behind after a partial move, both directories are merged without overwriting
/// data that already exists in the new location; the old directory is removed
/// so no duplicate copy or stale folder remains. The old run marker is dropped
/// because it described a dead session, and the old WebView2 folder is renamed
/// so localStorage stays intact.
pub fn migrate_legacy_data() {
    let new_root = default_root();
    if let Some(old_root) = legacy_root() {
        if old_root != new_root && old_root.exists() {
            let _ = move_dir_contents(&old_root, &new_root);
            let _ = fs::remove_file(new_root.join("nexdesk-run.json"));
            let _ = rename_prefixed_entries(&new_root);
            let backups = new_root.join("backups");
            if let Ok(rd) = fs::read_dir(&backups) {
                for entry in rd.flatten() {
                    if entry.path().is_dir() {
                        let _ = rename_prefixed_entries(&entry.path());
                    }
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let old_cache = std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join(LEGACY_APP_DIR));
        let new_cache = std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join(APP_DIR));
        if let (Some(old), Some(new)) = (old_cache, new_cache) {
            if old.exists() && old != new {
                if !new.exists() && fs::rename(&old, &new).is_ok() {
                    // moved cleanly — old folder is gone
                } else if new.exists() {
                    // The new WebView has already created its own folder; the
                    // legacy cache is no longer needed and only wastes space.
                    let _ = fs::remove_dir_all(&old);
                }
            }
        }
    }
}

fn move_dir_contents(src: &Path, dst: &Path) -> io::Result<()> {
    if !src.exists() {
        return Ok(());
    }
    if !dst.exists() {
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::rename(src, dst).is_ok() {
            return Ok(());
        }
    }
    fs::create_dir_all(dst)?;
    let entries = fs::read_dir(src)?;
    for entry in entries.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if to.exists() {
            if from.is_dir() && to.is_dir() {
                let _ = move_dir_contents(&from, &to);
                let _ = fs::remove_dir(&from);
            } else if from.is_dir() {
                let _ = fs::remove_dir_all(&from);
            } else {
                let _ = fs::remove_file(&from);
            }
        } else if fs::rename(&from, &to).is_err() {
            if from.is_dir() {
                let _ = move_dir_contents(&from, &to);
                let _ = fs::remove_dir_all(&from);
            } else if fs::copy(&from, &to).is_ok() {
                let _ = fs::remove_file(&from);
            }
        }
    }
    let _ = fs::remove_dir(src);
    Ok(())
}

fn rename_prefixed_entries(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix(LEGACY_FILE_PREFIX) else {
            continue;
        };
        let from = entry.path();
        let to = dir.join(format!("{FILE_PREFIX}{rest}"));
        if to.exists() {
            if from.is_dir() && to.is_dir() {
                let _ = move_dir_contents(&from, &to);
            } else if from.is_dir() {
                let _ = fs::remove_dir_all(&from);
            } else {
                let _ = fs::remove_file(&from);
            }
        } else {
            let _ = fs::rename(&from, &to);
        }
    }
    Ok(())
}

pub fn config_path() -> PathBuf {
    root().join("nextdesktop-config.json")
}

/// Launch marker for dirty-exit detection (see `config::write_run_marker`).
pub fn run_marker_path() -> PathBuf {
    root().join("nextdesktop-run.json")
}

pub fn thumb_dir() -> PathBuf {
    root().join("nextdesktop-thumbs")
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
    let probe = dir.join("nextdesktop-writable.probe");
    match std::fs::write(&probe, b"1") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_directory_and_files_migrate_without_leftovers() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("nextdesktop-paths-migration-test");
        let _ = fs::remove_dir_all(&base);
        let old = base.join("old");
        let new = base.join("new");
        fs::create_dir_all(old.join("backups").join("b_1")).unwrap();
        fs::create_dir_all(old.join("nexdesk-thumbs")).unwrap();
        fs::write(old.join("nexdesk-config.json"), b"{}").unwrap();
        fs::write(old.join("nexdesk-run.json"), b"{}").unwrap();
        fs::write(old.join("nexdesk-thumbs").join("a.png"), b"x").unwrap();
        fs::write(
            old.join("backups").join("b_1").join("nexdesk-config.json"),
            b"{}",
        )
        .unwrap();

        move_dir_contents(&old, &new).unwrap();
        assert!(!old.exists(), "old root must be gone after migration");
        let _ = fs::remove_file(new.join("nexdesk-run.json"));
        rename_prefixed_entries(&new).unwrap();
        rename_prefixed_entries(&new.join("backups").join("b_1")).unwrap();

        assert!(new.join("nextdesktop-config.json").is_file());
        assert!(new.join("nextdesktop-thumbs").join("a.png").is_file());
        assert!(new
            .join("backups")
            .join("b_1")
            .join("nextdesktop-config.json")
            .is_file());
        assert!(!new.join("nexdesk-config.json").exists());
        assert!(!new.join("nexdesk-run.json").exists());
        assert!(!new.join("nexdesk-thumbs").exists());

        let _ = fs::remove_dir_all(&base);
    }
}
