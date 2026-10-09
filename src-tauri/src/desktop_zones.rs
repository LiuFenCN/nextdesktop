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
