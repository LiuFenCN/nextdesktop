//! Fast file scan: NO image decode. Thumbs are generated later on demand.

use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The rotation thread registers its waker here, so changing the interval
/// takes effect immediately — it used to re-read the whole config every 2 s
/// just to find out.
pub static SWITCH_WAKE: OnceLock<SyncSender<()>> = OnceLock::new();

const IMG_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const VID_EXT: &[&str] = &["mp4", "webm", "mov", "mkv", "avi"];

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn thumb_dir() -> PathBuf {
    crate::paths::thumb_dir()
}

fn hash_name(src: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in src.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}.jpg")
}

pub fn thumb_path_for(src: &str) -> PathBuf {
    thumb_dir().join(hash_name(src))
}

/// Generate one thumbnail (blocking). Call from a background task.
pub fn generate_thumb_blocking(src: &str, kind: &str) -> Option<String> {
    use image::imageops::FilterType;
    use image::ImageFormat;

    let src_p = Path::new(src);
    if !src_p.is_file() {
        return None;
    }
    let dest = thumb_path_for(src);
    if dest.is_file() {
        if let (Ok(ts), Ok(tt)) = (src_p.metadata(), dest.metadata()) {
            if let (Some(s), Some(t)) = (ts.modified().ok(), tt.modified().ok()) {
                if t >= s {
                    return Some(dest.to_string_lossy().to_string());
                }
            }
        }
    }
    let _ = std::fs::create_dir_all(thumb_dir());

    if kind == "video" {
        let tmp = thumb_dir().join(format!("tmp_{}", hash_name(src)));
        let out = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-i",
                src,
                "-vframes",
                "1",
                "-vf",
                "scale=256:-2",
                "-q:v",
                "5",
                &tmp.to_string_lossy(),
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        if let Ok(img) = image::open(&tmp) {
            let h = img.width() * 9 / 16;
            let crop = img.crop_imm(0, 0, img.width(), h.min(img.height()));
            let _ = crop.save_with_format(&dest, ImageFormat::Jpeg);
            let _ = std::fs::remove_file(&tmp);
        }
        return Some(dest.to_string_lossy().to_string());
    }

    // Fast-ish: open, resize to 192w, jpeg q72
    let img = image::open(src).ok()?;
    let thumb = img.resize(256, 512, FilterType::Triangle);
    let thumb = thumb.crop_imm(0, 0, thumb.width(), thumb.width() * 9 / 16);
    thumb.save_with_format(&dest, ImageFormat::Jpeg).ok()?;
    Some(dest.to_string_lossy().to_string())
}

/// If thumb already exists, return it; else None (don't decode).
pub fn existing_thumb(src: &str) -> Option<String> {
    let dest = thumb_path_for(src);
    if dest.is_file() {
        Some(dest.to_string_lossy().to_string())
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WeatherConfig {
    pub enabled: bool,
    pub mode: String,
    pub lat: f64,
    pub lon: f64,
    pub city: String,
    pub country: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SequenceItem {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub name: String,
    pub thumb: String,
}

impl Default for SequenceItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "image".into(),
            path: String::new(),
            name: String::new(),
            thumb: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub image_dir: String,
    pub video_dir: String,
    pub weather: WeatherConfig,
    pub sequence: Vec<SequenceItem>,
    pub sequence_index: usize,
    pub current_index: usize,
    pub switch_interval_sec: u32,
    pub wallpaper_fill: String,
    /// WebView2 hardware acceleration (default on; needs restart).
    #[serde(default = "default_true")]
    pub hw_accel: bool,
    /// Generated the built-in default wallpaper once (desktop never bare).
    pub default_wallpaper_done: bool,
    /// OS wallpaper before NexDesk first touched it — restored on exit.
    pub original_wallpaper: String,
    /// Special-FX settings, persisted so a restart keeps the preset, the
    /// intensity and the schedule window the user chose.
    pub fx: crate::fx::FxConfigDto,
    /// Taskbar accent picked in the panel. Re-applied at launch; exit still
    /// restores the stock taskbar, so this is intent, not current state.
    pub taskbar_accent: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            image_dir: String::new(),
            video_dir: String::new(),
            weather: WeatherConfig {
                enabled: false,
                mode: "auto".into(),
                lat: 39.9042,
                lon: 116.4074,
                city: "北京".into(),
                country: "CN".into(),
            },
            sequence: Vec::new(),
            sequence_index: 0,
            current_index: 0,
            hw_accel: true,
            switch_interval_sec: 0,
            wallpaper_fill: "fill".into(),
            default_wallpaper_done: false,
            original_wallpaper: String::new(),
            fx: crate::fx::FxConfigDto::default(),
            taskbar_accent: "off".into(),
        }
    }
}

pub fn config_path() -> PathBuf {
    crate::paths::config_path()
}

pub fn load() -> AppConfig {
    let p = config_path();
    match std::fs::read_to_string(&p) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(cfg) => cfg,
            Err(e) => {
                crate::blog(&format!("config load: parse error in {}: {e}", p.display()));
                // Preserve the bad file so the user can inspect it, but
                // never let a corrupt config take the app down.
                let backup = p.with_extension("json.corrupt");
                let _ = std::fs::rename(&p, &backup);
                AppConfig::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AppConfig::default(),
        Err(e) => {
            crate::blog(&format!("config load: read error in {}: {e}", p.display()));
            AppConfig::default()
        }
    }
}

pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let p = config_path();
    let _ = crate::paths::ensure_dir();
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&p, s).map_err(|e| {
        crate::blog(&format!("config save: write error in {}: {e}", p.display()));
        e.to_string()
    })?;
    Ok(())
}

pub fn scan_dir(dir: &str, kind: &str) -> Vec<SequenceItem> {
    let mut out = Vec::new();
    let d = Path::new(dir);
    if dir.trim().is_empty() || !d.is_dir() {
        return out;
    }
    let allowed = if kind == "image" { IMG_EXT } else { VID_EXT };
    let Ok(rd) = std::fs::read_dir(d) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        let ext = ext_of(&path);
        if !allowed.contains(&ext.as_str()) {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let full = path.to_string_lossy().to_string();
        // reuse cached thumb if present — NEVER decode here
        let thumb = existing_thumb(&full).unwrap_or_default();
        out.push(SequenceItem {
            id: format!("{kind}:{full}"),
            kind: kind.to_string(),
            path: full,
            name,
            thumb,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn rebuild_sequence(cfg: &mut AppConfig) {
    let mut items = scan_dir(&cfg.image_dir, "image");
    items.extend(scan_dir(&cfg.video_dir, "video"));
    if cfg.sequence.is_empty() {
        cfg.sequence = items;
        cfg.sequence_index = 0;
        cfg.current_index = 0;
        return;
    }
    let existing: std::collections::HashSet<String> =
        cfg.sequence.iter().map(|i| i.path.clone()).collect();
    for it in items {
        if !existing.contains(&it.path) {
            cfg.sequence.push(it);
        }
    }
    let keep: Vec<SequenceItem> = cfg
        .sequence
        .iter()
        .filter(|i| Path::new(&i.path).exists())
        .map(|i| {
            let mut c = i.clone();
            if c.thumb.is_empty() {
                c.thumb = existing_thumb(&c.path).unwrap_or_default();
            }
            c
        })
        .collect();
    cfg.sequence = keep;
    if cfg.sequence_index >= cfg.sequence.len() {
        cfg.sequence_index = 0;
    }
    if cfg.current_index >= cfg.sequence.len() {
        cfg.current_index = 0;
    }
}

pub fn shuffle_sequence(cfg: &mut AppConfig) {
    if cfg.sequence.len() < 2 {
        return;
    }
    let n = cfg.sequence.len();
    for i in (1..n).rev() {
        let j = (rand_u32() as usize) % (i + 1);
        cfg.sequence.swap(i, j);
    }
    cfg.sequence_index = 0;
    cfg.current_index = 0;
}

fn rand_u32() -> u32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static S: AtomicU64 = AtomicU64::new(0x9e3779b97f4a7c15);
    let mut x = S.fetch_add(0x9e3779b97f4a7c15, Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    (x % u32::MAX as u64) as u32
}

pub fn next_item(cfg: &mut AppConfig) -> Option<SequenceItem> {
    if cfg.sequence.is_empty() {
        return None;
    }
    if cfg.sequence_index >= cfg.sequence.len() {
        cfg.sequence_index = 0;
    }
    let idx = cfg.sequence_index;
    let mut item = cfg.sequence[idx].clone();
    if item.thumb.is_empty() {
        item.thumb = existing_thumb(&item.path).unwrap_or_default();
    }
    cfg.current_index = idx;
    cfg.sequence_index = (idx + 1) % cfg.sequence.len().max(1);
    Some(item)
}

pub fn set_current_index(cfg: &mut AppConfig, index: usize) -> Option<SequenceItem> {
    if index >= cfg.sequence.len() {
        return None;
    }
    cfg.current_index = index;
    cfg.sequence_index = (index + 1) % cfg.sequence.len().max(1);
    let mut item = cfg.sequence[index].clone();
    if item.thumb.is_empty() {
        item.thumb = existing_thumb(&item.path).unwrap_or_default();
    }
    Some(item)
}

pub fn set_wallpaper_fill(fill: &str) -> Result<AppConfig, String> {
    let mut cfg = load();
    let fill = match fill {
        "fit" => "fit",
        "stretch" => "stretch",
        "center" => "center",
        "tile" => "tile",
        _ => "fill",
    };
    cfg.wallpaper_fill = fill.to_string();
    save(&cfg)?;
    crate::platform::apply_wallpaper_fill(fill);
    Ok(cfg)
}

pub fn import_file(src: &str) -> Result<SequenceItem, String> {
    let src_p = Path::new(src);
    if !src_p.is_file() {
        return Err(format!("文件不存在: {src}"));
    }
    let ext = ext_of(src_p);
    let kind = if IMG_EXT.contains(&ext.as_str()) {
        "image"
    } else if VID_EXT.contains(&ext.as_str()) {
        "video"
    } else {
        return Err(format!("不支持的类型: .{ext}"));
    };
    let mut cfg = load();
    let dest_dir = if kind == "image" {
        cfg.image_dir.clone()
    } else {
        cfg.video_dir.clone()
    };
    if dest_dir.trim().is_empty() {
        return Err("请先设置对应目录".into());
    }
    let dest_dir_p = Path::new(&dest_dir);
    std::fs::create_dir_all(dest_dir_p).map_err(|e| e.to_string())?;
    let fname = src_p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("wallpaper.{ext}"));
    let mut dest = dest_dir_p.join(&fname);
    if dest.exists() {
        let stem = dest
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or("w".into());
        dest = dest_dir_p.join(format!("{stem}_imported.{ext}"));
    }
    if std::fs::rename(src_p, &dest).is_err() {
        std::fs::copy(src_p, &dest).map_err(|e| e.to_string())?;
    }
    rebuild_sequence(&mut cfg);
    save(&cfg)?;
    let dest_str = dest.to_string_lossy().to_string();
    Ok(SequenceItem {
        id: format!("{kind}:{}", dest_str),
        kind: kind.to_string(),
        path: dest_str,
        name: fname,
        thumb: String::new(),
    })
}

pub fn delete_to_recycle(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    if p.exists() {
        let abs = p.canonicalize().map_err(|e| e.to_string())?;
        let mut abs_str = abs.to_string_lossy().replace('/', "\\");
        if let Some(s) = abs_str.strip_prefix(r"\\?\") {
            abs_str = s.to_string();
        }
        let ps = format!(
            "$p='{}'; $sh=New-Object -ComObject Shell.Application; $sh.Namespace(0).MoveHere($p)",
            abs_str.replace('\'', "''")
        );
        let st = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("回收站操作失败".into());
        }
    }
    let mut cfg = load();
    cfg.sequence.retain(|i| i.path != path);
    if cfg.sequence_index >= cfg.sequence.len() {
        cfg.sequence_index = 0;
    }
    if cfg.current_index >= cfg.sequence.len() {
        cfg.current_index = 0;
    }
    save(&cfg)?;
    Ok("已处理".into())
}

pub fn set_switch_interval(sec: u32) -> Result<AppConfig, String> {
    let mut cfg = load();
    cfg.switch_interval_sec = sec;
    save(&cfg)?;
    if let Some(tx) = SWITCH_WAKE.get() {
        let _ = tx.try_send(());
    }
    Ok(cfg)
}

/// Update one item's thumb in config after background generation.
pub fn set_item_thumb(path: &str, thumb: &str) {
    let mut cfg = load();
    for it in cfg.sequence.iter_mut() {
        if it.path == path {
            it.thumb = thumb.to_string();
        }
    }
    let _ = save(&cfg);
}

/// Batch-generate thumbs for up to `limit` items missing thumbs. Returns JSON.
pub fn thumbs_generate_batch(limit: usize) -> Value {
    let mut cfg = load();
    let mut done = 0usize;
    let mut skipped = 0usize;
    for it in cfg.sequence.iter_mut() {
        if done >= limit {
            break;
        }
        // A thumb path string alone proves nothing — if the cached file
        // was cleared, regenerate. (Stale paths used to be skipped forever,
        // leaving "…" placeholders in the grid.)
        if !it.thumb.is_empty() && std::path::Path::new(&it.thumb).is_file() {
            skipped += 1;
            continue;
        }
        if let Some(t) = generate_thumb_blocking(&it.path, &it.kind) {
            it.thumb = t;
            done += 1;
        }
    }
    let _ = save(&cfg);
    json!({ "ok": true, "generated": done, "skipped": skipped, "remaining": cfg
        .sequence
        .iter()
        .filter(|i| i.thumb.is_empty() || !std::path::Path::new(&i.thumb).is_file())
        .count() })
}


fn default_true() -> bool {
    true
}

pub fn set_hw_accel(enabled: bool) -> Result<(), String> {
    let mut cfg = load();
    cfg.hw_accel = enabled;
    save(&cfg)
}
