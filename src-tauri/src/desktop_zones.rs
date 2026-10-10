//! DeskMakeover-style zone store + snapshot/restore.
//! Zones are cell-grid organizers baked onto the wallpaper image.
//! Any apply captures a snapshot first so one click restores the original.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ZoneDto {
    pub id: String,
    pub cell_x: f64,
    pub cell_y: f64,
    pub cells_wide: f64,
    pub cells_tall: f64,
    pub title: String,
    pub emoji: Option<String>,
    pub accent: Option<String>,
    pub tone: String,
    pub material: String,
    pub title_style: String,
    pub shadow: bool,
    pub fill_opacity: Option<f64>,
    pub corner_radius: f64,
    pub title_size: String,
    pub font_family: Option<String>,
}

impl Default for ZoneDto {
    fn default() -> Self {
        Self {
            id: String::new(),
            cell_x: 0.5,
            cell_y: 0.5,
            cells_wide: 6.0,
            cells_tall: 4.0,
            title: "分区".into(),
            emoji: None,
            accent: None,
            tone: "Auto".into(),
            material: "Frost".into(),
            title_style: "Chip".into(),
            shadow: true,
            fill_opacity: None,
            corner_radius: 20.0,
            title_size: "M".into(),
            font_family: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ZonesFile {
    pub zones: Vec<ZoneDto>,
    /// Original wallpaper captured before first bake (restore target).
    pub snapshot_wallpaper: Option<String>,
    /// True when zones are currently painted onto the system wallpaper.
    pub applied: bool,
}

fn zones_path() -> PathBuf {
    crate::paths::zones_path()
}

pub fn load() -> ZonesFile {
    let p = zones_path();
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(file: &ZonesFile) -> Result<(), String> {
    let s = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    std::fs::write(zones_path(), s).map_err(|e| e.to_string())
}

pub fn zones_json() -> Value {
    serde_json::to_value(load()).unwrap_or_else(|_| json!({ "zones": [] }))
}

pub fn save_zones(zones: Vec<ZoneDto>) -> Result<Value, String> {
    let mut f = load();
    f.zones = zones;
    save(&f)?;
    Ok(zones_json())
}

/// Capture current system wallpaper path into the snapshot (before first bake).
pub fn capture_snapshot(current_wallpaper: &str) -> Result<Value, String> {
    let mut f = load();
    if f.snapshot_wallpaper.is_none() && !current_wallpaper.is_empty() {
        f.snapshot_wallpaper = Some(current_wallpaper.to_string());
        save(&f)?;
    }
    Ok(zones_json())
}

pub fn set_applied(applied: bool) -> Result<Value, String> {
    let mut f = load();
    f.applied = applied;
    if !applied {
        // Restore path: drop snapshot so the next apply re-captures.
        f.snapshot_wallpaper = None;
    }
    save(&f)?;
    Ok(zones_json())
}

pub fn snapshot_wallpaper() -> Option<String> {
    load().snapshot_wallpaper
}

// ---------------------------------------------------------------------------
// Zone bake scratch files
// ---------------------------------------------------------------------------

/// Every zone bake is written into `%TEMP%` under this pattern, and
/// `zones_restore` re-applies a recorded *path* rather than saved bytes, so a
/// bake can outlive the click that made it.
const BAKE_PREFIX: &str = "nexdesk_wallpaper_zones_";

pub fn temp_bake_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "{BAKE_PREFIX}{}.png",
        chrono::Utc::now().timestamp_millis()
    ))
}

/// `<BAKE_PREFIX><timestamp_millis>.png` -> the millis. Anything else (a stray
/// file someone else left in %TEMP% that happens to start with our prefix) is
/// not ours to touch.
fn bake_stamp(name: &str) -> Option<i64> {
    let digits = name
        .strip_prefix(BAKE_PREFIX)?
        .strip_suffix(".png")?;
    digits.parse::<i64>().ok()
}

/// Drop every bake except the newest `keep`, and never the `protected_name`
/// (the snapshot `zones_restore` still points at). Ordered by the timestamp in
/// the file name, not mtime — mtime moves when a file is copied, the name does
/// not lie. Returns what was actually deleted; failures are left in place.
pub fn gc_temp_bakes_in(
    dir: &std::path::Path,
    keep: usize,
    protected_name: Option<&str>,
) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut bakes: Vec<(i64, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(stamp) = bake_stamp(&name) {
            bakes.push((stamp, e.path()));
        }
    }
    bakes.sort_by(|a, b| b.0.cmp(&a.0));

    let mut stale: Vec<PathBuf> = Vec::new();
    for (_, path) in bakes.iter().skip(keep) {
        if protected_name.is_some_and(|want| path.file_name().is_some_and(|n| n == want)) {
            continue;
        }
        if std::fs::remove_file(path).is_ok() {
            stale.push(path.clone());
        }
    }
    stale
}

/// The apply path's view of it: %TEMP%, keep the newest few, protect whatever
/// the snapshot still refers to.
pub fn gc_temp_bakes(keep: usize) -> Vec<PathBuf> {
    let protected = snapshot_wallpaper()
        .as_deref()
        .and_then(|s| std::path::Path::new(s).file_name())
        .map(|n| n.to_string_lossy().into_owned());
    gc_temp_bakes_in(&std::env::temp_dir(), keep, protected.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Each test gets its own scratch directory so they stay order-independent
    /// (only `paths::init` needs the single-threaded runner, not these). Under
    /// `target/`, never the real `%TEMP%` — that location is not writable for a
    /// test on a locked-down machine, and a test must not sweep a user's temp.
    fn scratch(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("nexdesk-bake-gc")
            .join(tag);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn temp_bake_gc_keeps_the_newest_and_ignores_foreign_names() {
        let dir = scratch("keep");
        for stamp in [1000i64, 2000, 3000, 4000, 5000] {
            std::fs::write(dir.join(format!("{BAKE_PREFIX}{stamp}.png")), b"x").unwrap();
        }
        // Older than everything here, but not a timestamped bake -> leave it.
        std::fs::write(dir.join("nexdesk_wallpaper_zones_notes.png"), b"x").unwrap();

        let deleted = gc_temp_bakes_in(&dir, 2, None);
        let mut names: Vec<String> = deleted
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                format!("{BAKE_PREFIX}1000.png"),
                format!("{BAKE_PREFIX}2000.png"),
                format!("{BAKE_PREFIX}3000.png")
            ],
            "must delete exactly the three oldest bakes"
        );
        assert!(
            dir.join("nexdesk_wallpaper_zones_notes.png").exists(),
            "a non-numeric name is not ours to delete"
        );
        assert!(dir.join(format!("{BAKE_PREFIX}5000.png")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_bake_gc_never_deletes_the_protected_snapshot() {
        let dir = scratch("protect");
        for stamp in [1000i64, 2000, 3000] {
            std::fs::write(dir.join(format!("{BAKE_PREFIX}{stamp}.png")), b"x").unwrap();
        }
        let snap = format!("{BAKE_PREFIX}1000.png");
        let deleted = gc_temp_bakes_in(&dir, 1, Some(&snap));
        assert_eq!(deleted.len(), 1, "only 2000 goes: {deleted:?}");
        assert!(
            dir.join(&snap).exists(),
            "zones_restore re-applies this path and only checks exists()"
        );
        assert!(dir.join(format!("{BAKE_PREFIX}3000.png")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
