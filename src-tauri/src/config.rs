//! Fast file scan: NO image decode. Thumbs are generated later on demand.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The rotation thread registers its waker here, so changing the interval
/// takes effect immediately — it used to re-read the whole config every 2 s
/// just to find out.
pub static SWITCH_WAKE: OnceLock<SyncSender<()>> = OnceLock::new();

/// Same idea for the thumbnail backfill thread: nudged by `save()`, because
/// every sequence change goes through `save()` and a nudge there cannot land
/// before the write it is announcing.
pub static THUMB_WAKE: OnceLock<SyncSender<()>> = OnceLock::new();

pub fn thumb_wake() {
    if let Some(tx) = THUMB_WAKE.get() {
        // Capacity 1 and `try_send`: a queue that is already full is announcing
        // the same thing twice.
        let _ = tx.try_send(());
    }
}

/// Covers somebody is waiting on right now, oldest first.
///
/// The backfill used to know exactly one source of work: the wallpaper
/// sequence. A desktop box full of pictures therefore had no cache at all and
/// the page fell back to the originals — an 8K JPEG decoded by the webview to
/// fill a 52x38 slot, which is what "盒子预览很慢" was. `folder_list` pushes
/// what it just handed to the UI, and the thread serves that queue *ahead* of
/// the rotation because it is the thing on screen.
static THUMB_WANTS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

fn thumb_wants() -> &'static Mutex<VecDeque<String>> {
    THUMB_WANTS.get_or_init(Default::default)
}

/// Queue the picture paths that still have no cover. Returns how many were
/// added. Non-images and already-cached files never enter the queue, so a
/// folder re-list is free.
pub fn thumb_want(paths: &[String]) -> usize {
    let mut added = 0usize;
    if let Ok(mut q) = thumb_wants().lock() {
        for p in paths {
            let ext = ext_of(Path::new(p));
            if !IMG_EXT.iter().any(|e| *e == ext) {
                continue;
            }
            // Skip what already has a cover, and skip what is already queued.
            // (This used to be inverted — `!is_file()` — so the queue only ever
            // held sources that were *already* cached and no box picture beyond
            // the Oct cache ever got a preview; the grid fell back to shell icons.)
            if thumb_path_for(p).is_file() || q.iter().any(|w| w == p) || thumb_gave_up(p) {
                continue;
            }
            // A box caps its list at 300 rows; anything past a generous ceiling
            // is a folder the user has already scrolled away from.
            if q.len() >= 900 {
                break;
            }
            q.push_back(p.clone());
            added += 1;
        }
    }
    if added > 0 {
        thumb_wake();
    }
    added
}

/// Generate up to `limit` requested covers (blocking — backfill thread only).
/// Returns `(source, cover)` pairs so the caller can tell the page exactly which
/// rows just became loadable.
pub fn thumb_wants_generate(limit: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        if out.len() >= limit {
            break;
        }
        let Some(src) = (match thumb_wants().lock() {
            Ok(mut q) => q.pop_front(),
            Err(_) => None,
        }) else {
            break;
        };
        if let Some(t) = generate_thumb_blocking(&src, "image") {
            out.push((src, t));
        }
    }
    out
}

pub fn thumb_wants_pending() -> usize {
    thumb_wants().lock().map(|q| q.len()).unwrap_or(0)
}

const IMG_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const VID_EXT: &[&str] = &["mp4", "webm", "mov", "mkv", "avi"];
/// 程序壁纸：本地 WebGL 渲染的 3D 场景（GLB 模型 / 场景包）。
const PROGRAM_EXT: &[&str] = &["glb"];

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

/// Why a source produced no cover, logged once per file per process. The backfill
/// re-attempts a dead decode on every wake, so an unguarded log line grows the
/// debug file forever over a source that will never make a thumbnail. The same
/// set doubles as the give-up list: a file that failed once is not re-queued by
/// the next folder re-list.
fn complained() -> &'static Mutex<std::collections::HashSet<String>> {
    static COMPLAINED: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    COMPLAINED.get_or_init(Default::default)
}

/// Has this source already failed a cover attempt in this process?
pub fn thumb_gave_up(src: &str) -> bool {
    complained()
        .lock()
        .map(|s| s.contains(src))
        .unwrap_or(false)
}

fn thumb_complain(src: &str, why: &str) {
    if !complained()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(src.to_string())
    {
        return;
    }
    crate::blog(&format!("thumb: {why} — {src}"));
}

/// Generate one thumbnail (blocking). Call from a background task.
pub fn generate_thumb_blocking(src: &str, kind: &str) -> Option<String> {
    use image::imageops::FilterType;
    use image::ImageFormat;

    let src_p = Path::new(src);
    if !src_p.is_file() {
        thumb_complain(src, "source is gone");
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
        let mut ff = std::process::Command::new("ffmpeg");
        ff.args([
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
        ]);
        crate::hide_console(&mut ff);
        let out = ff
            .output()
            .map_err(|e| {
                thumb_complain(src, &format!("cannot run ffmpeg ({e})"));
                e
            })
            .ok()?;
        if !out.status.success() {
            thumb_complain(src, &format!("ffmpeg stopped with {}", out.status));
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

    // Shell first. Explorer's own thumbnail provider scales with the codec
    // (JPEG DCT scaling, WIC, video frames) instead of decoding the full frame
    // in software, so a 4096×4096 albedo map costs milliseconds here and
    // seconds through `image`. It also covers formats this crate cannot read.
    #[cfg(windows)]
    if let Some(img) = crate::thumb_win::shell_thumbnail(src, 256, 256) {
        let thumb = image::DynamicImage::ImageRgba8(img).resize(256, 512, FilterType::Triangle);
        let crop_h = (thumb.width() * 9 / 16).min(thumb.height());
        let thumb = image::imageops::crop_imm(&thumb, 0, 0, thumb.width(), crop_h).to_image();
        // JPEG has no alpha channel — hand the encoder RGB or it refuses.
        let thumb = image::DynamicImage::ImageRgba8(thumb).to_rgb8();
        return match thumb.save_with_format(&dest, ImageFormat::Jpeg) {
            Ok(()) => Some(dest.to_string_lossy().to_string()),
            Err(e) => {
                thumb_complain(src, &format!("cannot write cover ({e})"));
                None
            }
        };
    }

    // Fast-ish: open, resize to 192w, jpeg q72.
    // `image::open` picks the decoder from the file *extension*, and wallpaper
    // dumps lie about theirs — here eleven ".png" covers hold JPEG bytes and the
    // ".jpg" one holds a PNG, so every one of them failed to decode and the grid
    // showed placeholders forever. Sniffing the magic bytes decodes them all.
    let t0 = std::time::Instant::now();
    if std::env::var_os("NEXDESK_THUMB_LOG").is_some() {
        crate::blog(&format!("thumb: begin {src}"));
    }
    let reader = match image::ImageReader::open(src) {
        Ok(r) => r,
        Err(e) => {
            thumb_complain(src, &format!("cannot open ({e})"));
            return None;
        }
    };
    let guessed = match reader.with_guessed_format() {
        Ok(r) => r,
        Err(e) => {
            thumb_complain(src, &format!("cannot read header ({e})"));
            return None;
        }
    };
    // A 20480x9904 render is 200 megapixels: decoding it allocates ~800 MB, hits
    // the crate's memory ceiling, and on slower files can wedge the backfill
    // thread for minutes. The header knows the size for free, so refuse the
    // monster before touching the pixels — a 256px cover of it would be useless
    // anyway.
    let dims = guessed.into_dimensions().unwrap_or((0, 0));
    if dims.0 == 0 || dims.1 == 0 {
        thumb_complain(src, "cannot read dimensions");
        return None;
    }
    if (dims.0 as u64) * (dims.1 as u64) > 60_000_000 {
        thumb_complain(src, &format!("too large to preview ({}x{})", dims.0, dims.1));
        return None;
    }
    let reader = match image::ImageReader::open(src) {
        Ok(r) => r,
        Err(e) => {
            thumb_complain(src, &format!("cannot reopen ({e})"));
            return None;
        }
    };
    let img = match reader.with_guessed_format() {
        Ok(r) => match r.decode() {
            Ok(i) => i,
            Err(e) => {
                thumb_complain(src, &format!("cannot decode ({e})"));
                return None;
            }
        },
        Err(e) => {
            thumb_complain(src, &format!("cannot read header ({e})"));
            return None;
        }
    };
    if std::env::var_os("NEXDESK_THUMB_LOG").is_some() {
        crate::blog(&format!(
            "thumb: {}ms {}x{} {}",
            t0.elapsed().as_millis(),
            dims.0,
            dims.1,
            src
        ));
    }
    let thumb = img.resize(256, 512, FilterType::Triangle);
    // A panorama resized to 256x60 has no 144 rows to crop — `crop_imm` panics on
    // out-of-bounds, and `panic = "abort"` in release means that panic takes the
    // whole app down, not just this thread. The video branch already clamps.
    let crop_h = (thumb.width() * 9 / 16).min(thumb.height());
    let thumb = thumb.crop_imm(0, 0, thumb.width(), crop_h);
    // Same alpha problem as the shell branch: a PNG cover arrives RGBA8 and the
    // JPEG encoder rejects it outright.
    let thumb = thumb.to_rgb8();
    match thumb.save_with_format(&dest, ImageFormat::Jpeg) {
        Ok(()) => Some(dest.to_string_lossy().to_string()),
        Err(e) => {
            thumb_complain(src, &format!("cannot write cover ({e})"));
            None
        }
    }
}

/// If thumb already exists, return it; else None (don't decode).
///
/// Two shapes live in the cache: JPEG covers produced by the shell/ffmpeg path
/// (`<hash>.jpg`) and transparent PNGs rendered for 3D program wallpapers
/// (`<hash>.png` — JPEG has no alpha, and a character cut-out is the whole
/// point of that preview).
pub fn existing_thumb(src: &str) -> Option<String> {
    let dest = thumb_path_for(src);
    if dest.is_file() {
        return Some(dest.to_string_lossy().to_string());
    }
    let png = program_preview_path(src);
    if png.is_file() {
        return Some(png.to_string_lossy().to_string());
    }
    None
}

/// Cache path for a rendered program-wallpaper preview (transparent PNG).
pub fn program_preview_path(src: &str) -> PathBuf {
    thumb_dir().join(hash_name(src).replace(".jpg", ".png"))
}

/// Write a rendered preview (raw PNG bytes) for a program wallpaper and hang it
/// on the sequence item, so the settings grid shows the character instead of a
/// "3D" placeholder. Called by the settings page after it renders the model
/// offscreen, and again by the wallpaper page with its real NPR frame.
pub fn save_program_preview(src: &str, png: &[u8]) -> Result<String, String> {
    std::fs::create_dir_all(thumb_dir()).map_err(|e| e.to_string())?;
    let dest = program_preview_path(src);
    std::fs::write(&dest, png).map_err(|e| format!("写入预览失败: {e}"))?;
    let shown = dest.to_string_lossy().to_string();
    // Best effort: the file is the deliverable; the config field only caches
    // which file the grid should point at.
    let mut cfg = load();
    for item in cfg.sequence.iter_mut() {
        if item.path == src {
            item.thumb = shown.clone();
        }
    }
    let _ = save(&cfg);
    Ok(shown)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WeatherConfig {
    pub enabled: bool,
    pub mode: String,
    pub lat: f64,
    pub lon: f64,
    pub city: String,
    pub country: String,
}

impl Default for WeatherConfig {
    /// `#[serde(default)]` on the container consults *this* impl, so it has to
    /// be the sane fallback rather than the derived all-zeros one: a config
    /// file carrying a partial `weather` object used to land on lat 0/lon 0
    /// (Null Island) with an empty city, and the fetch still reported success.
    fn default() -> Self {
        Self {
            // On by default: the weather layer is part of the desktop look, and
            // a switch that has to be found in settings before the desktop does
            // anything at all reads as "it's broken".
            enabled: true,
            // Beijing here is only the pre-first-launch placeholder: a stored
            // "auto" makes the startup resolver replace it with the real city.
            // Someone who picks a city by hand gets "manual" and is never
            // overwritten.
            mode: "auto".into(),
            lat: 39.9042,
            lon: 116.4074,
            city: "北京".into(),
            country: "CN".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SequenceItem {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub name: String,
    pub thumb: String,
    /// Program packages carry their display name / rarity in manifest.json.
    #[serde(default)]
    pub rarity: u8,
}

impl Default for SequenceItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "image".into(),
            path: String::new(),
            name: String::new(),
            thumb: String::new(),
            rarity: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub image_dir: String,
    pub video_dir: String,
    /// 程序壁纸目录：本地 WebGL 渲染的 3D 场景（GLB）所在位置。
    pub program_dir: String,
    pub weather: WeatherConfig,
    pub sequence: Vec<SequenceItem>,
    pub sequence_index: usize,
    pub current_index: usize,
    pub switch_interval_sec: u32,
    /// Rotate in shuffled order instead of walking the list front to back, so a
    /// 500-picture album actually reaches every picture.
    pub sequence_random: bool,
    pub wallpaper_fill: String,
    /// WebView2 hardware acceleration (default on; needs restart).
    #[serde(default = "default_true")]
    pub hw_accel: bool,
    /// Generated the built-in default wallpaper once (desktop never bare).
    pub default_wallpaper_done: bool,
    /// OS wallpaper before NextDesktop first touched it — restored on exit.
    pub original_wallpaper: String,
    /// Special-FX settings, persisted so a restart keeps the preset, the
    /// intensity and the schedule window the user chose.
    pub fx: crate::fx::FxConfigDto,
    /// Taskbar accent picked in the panel. Re-applied at launch; exit still
    /// restores the stock taskbar, so this is intent, not current state.
    pub taskbar_accent: String,
    /// NextDesktop hid the *system* taskbar (dock on / autohide toggle). Only
    /// undo what we actually did when restoring — the user's own auto-hide
    /// choice must survive an exit. Persisted, so a crash still restores it.
    pub taskbar_autohide_forced: bool,
    /// Pause the weather/rain layer, the composited frames and the rotation
    /// while a fullscreen app or game covers the monitor.
    #[serde(default = "default_true")]
    pub pause_on_fullscreen: bool,
    /// Same pause on battery power (no AC), to save laptop runtime.
    pub pause_on_battery: bool,
    /// Learned flyout heights in device pixels, keyed by panel kind ("tray",
    /// "mixer", "ime"). The dock's side panels size themselves to their content;
    /// opening at the size the panel settled on last time is what keeps the plate
    /// from visibly growing into place on every open. A hint, not a rule — the
    /// page still measures and the window follows.
    pub flyout_heights: Vec<(String, u32)>,
    /// Appearance presets (material / motion / radius). Lives here rather than
    /// in `nextdesktop-boxes.json` because it governs the dock, the flyout and the
    /// settings window too — not just the desktop content.
    #[serde(default)]
    pub theme: crate::theme::Prefs,
    /// Which theme document is live (`themes/<id>.json`). Separate from the
    /// presets above: the doc says what the glass/ink *are*, the presets say how
    /// much of them to show, and the user changes the two independently.
    #[serde(default = "default_theme_id")]
    pub theme_id: String,
    /// 每个程序壁纸（GLB 路径 → 位置/旋转/缩放）的模型摆放，桌面 HUD 里改的
    /// 变换记在这里，切换壁纸或重启后原样恢复。
    #[serde(default)]
    pub program_transforms: std::collections::HashMap<String, crate::wallpaper::ProgramTransform>,
}

fn default_theme_id() -> String {
    "graphite".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            image_dir: String::new(),
            video_dir: String::new(),
            program_dir: String::new(),
            weather: WeatherConfig::default(),
            sequence: Vec::new(),
            sequence_index: 0,
            current_index: 0,
            hw_accel: true,
            switch_interval_sec: 0,
            sequence_random: false,
            wallpaper_fill: "fill".into(),
            default_wallpaper_done: false,
            original_wallpaper: String::new(),
            fx: crate::fx::FxConfigDto::default(),
            taskbar_accent: "off".into(),
            taskbar_autohide_forced: false,
            pause_on_fullscreen: true,
            pause_on_battery: false,
            flyout_heights: Vec::new(),
            theme: crate::theme::Prefs::default(),
            theme_id: default_theme_id(),
            program_transforms: std::collections::HashMap::new(),
        }
    }
}

pub fn config_path() -> PathBuf {
    crate::paths::config_path()
}

/// Drop a leading UTF-8 BOM. `serde_json` rejects it at byte 0, and a Windows
/// editor or `Set-Content -Encoding utf8` writes one.
fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

pub fn load() -> AppConfig {
    let p = config_path();
    match std::fs::read_to_string(&p) {
        Ok(s) => {
            // A UTF-8 BOM is legal on disk and fatal to serde_json. Anything
            // that rewrites the file with a Windows editor or PowerShell adds
            // one, and the old loader answered with `default()` — measured
            // 2026-11-17: a 141-picture wallpaper sequence plus every setting
            // silently vanished into `nextdesktop-config.json.corrupt`, and the
            // desktop came back as a bare gradient ("壁纸怎么不见了"). Strip it
            // instead of throwing the file away.
            let s = strip_bom(&s).to_string();
            match serde_json::from_str(&s) {
                Ok(cfg) => cfg,
                Err(e) => {
                    crate::blog(&format!("config load: parse error in {}: {e}", p.display()));
                    // Preserve the bad file so the user can inspect it, but
                    // never let a corrupt config take the app down.
                    let backup = p.with_extension("json.corrupt");
                    let _ = std::fs::rename(&p, &backup);
                    AppConfig::default()
                }
            }
        }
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
    // Only a sequence that still holds items without a thumb is backfill work.
    // Checking it here also keeps `thumbs_generate_batch`'s own save from
    // waking the thread that just called it.
    if cfg.sequence.iter().any(|i| i.thumb.is_empty()) {
        thumb_wake();
    }
    Ok(())
}

/// 程序壁纸的模型摆放（位置/旋转/缩放）。按 GLB 路径单独记，切换回来时还原。
pub fn load_program_transform(path: &str) -> crate::wallpaper::ProgramTransform {
    if path.is_empty() {
        return Default::default();
    }
    load()
        .program_transforms
        .get(path)
        .copied()
        .unwrap_or_default()
        .clamped()
}

pub fn save_program_transform(path: &str, transform: crate::wallpaper::ProgramTransform) {
    if path.is_empty() {
        return;
    }
    let mut cfg = load();
    cfg.program_transforms
        .insert(path.to_string(), transform.clamped());
    if let Err(e) = save(&cfg) {
        crate::blog(&format!("program transform save failed: {e}"));
    }
}

// ---------------------------------------------------------------------------
// Run marker — dirty-exit detection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMarker {
    pub pid: u32,
    /// Launch time in ms since UNIX_EPOCH; only used for the log line.
    pub started_ms: u64,
}

/// Written at launch, deleted on clean exit. A leftover whose pid is gone
/// means the last run died before it could restore the desktop (crash, Task
/// Manager kill, logoff) — so the next launch repairs before taking over.
pub fn write_run_marker() {
    let _ = crate::paths::ensure_dir();
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let m = RunMarker {
        pid: std::process::id(),
        started_ms: ms,
    };
    let _ = std::fs::write(
        crate::paths::run_marker_path(),
        serde_json::to_string(&m).unwrap_or_default(),
    );
}

pub fn read_run_marker() -> Option<RunMarker> {
    let s = std::fs::read_to_string(crate::paths::run_marker_path()).ok()?;
    serde_json::from_str(&s).ok()
}

pub fn clear_run_marker() {
    let _ = std::fs::remove_file(crate::paths::run_marker_path());
}

/// Read `displayName` / `rarity` from `<package>/manifest.json` for a model GLB.
fn program_manifest_meta(glb: &Path) -> Option<(String, u8)> {
    let package = glb.parent()?.parent()?;
    let raw = std::fs::read_to_string(package.join("manifest.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let display = v
        .get("displayName")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());
    let rarity = v.get("rarity").and_then(|x| x.as_u64()).unwrap_or(0) as u8;
    match (display, rarity) {
        (Some(n), r) => Some((n, r)),
        (None, r) if r > 0 => Some((String::new(), r)),
        _ => None,
    }
}

pub fn scan_dir(dir: &str, kind: &str) -> Vec<SequenceItem> {
    let mut out = Vec::new();
    let d = Path::new(dir);
    if dir.trim().is_empty() || !d.is_dir() {
        return out;
    }
    let allowed = match kind {
        "image" => IMG_EXT,
        "video" => VID_EXT,
        "program" => PROGRAM_EXT,
        _ => IMG_EXT,
    };
    // Wallpaper albums live in sub-folders, and the old one-level scan silently
    // dropped every file inside them — those pictures could then never be
    // picked by the rotation. Walk down, but bounded: a wallpaper directory must
    // never turn into a whole-disk scan.
    const MAX_DEPTH: usize = 3;
    const MAX_ITEMS: usize = 3000;
    let mut stack: Vec<(PathBuf, usize)> = vec![(d.to_path_buf(), 0)];
    while let Some((current, depth)) = stack.pop() {
        if out.len() >= MAX_ITEMS {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&current) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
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
            let (display_name, rarity) = if kind == "program" {
                match program_manifest_meta(&path) {
                    Some((meta_name, r)) => (
                        if meta_name.is_empty() { name.clone() } else { meta_name },
                        r,
                    ),
                    None => (name.clone(), 0),
                }
            } else {
                (name.clone(), 0)
            };
            out.push(SequenceItem {
                id: format!("{kind}:{full}"),
                kind: kind.to_string(),
                path: full,
                name: display_name,
                thumb,
                rarity,
            });
            if out.len() >= MAX_ITEMS {
                break;
            }
        }
    }
    // Group by album: a plain path sort puts every folder's files together and
    // orders them by name inside it.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    fn touch(path: &Path) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(path, b"x").unwrap();
    }

    /// The old one-level scan silently dropped everything inside a sub-folder,
    /// so an album on disk never reached the rotation.
    #[test]
    fn scan_dir_reaches_into_subfolders_and_groups_by_album() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("nextdesktop-scan-test");
        let _ = std::fs::remove_dir_all(&root);
        let wallpapers = root.join("wallpapers");
        touch(&wallpapers.join("top.png"));
        touch(&wallpapers.join("album-b").join("inner.jpg"));
        touch(&wallpapers.join("album-a").join("deep").join("nested.jpeg"));
        // Must be ignored: wrong kind and too deep.
        touch(&wallpapers.join("notes.txt"));
        touch(
            &wallpapers
                .join("x1")
                .join("x2")
                .join("x3")
                .join("x4")
                .join("far.png"),
        );

        let found = scan_dir(&wallpapers.to_string_lossy(), "image");
        let names: Vec<&str> = found.iter().map(|i| i.name.as_str()).collect();
        assert!(
            names.contains(&"inner.jpg") && names.contains(&"nested.jpeg"),
            "sub-folder pictures must join the sequence, got {names:?}"
        );
        assert!(
            !names.contains(&"notes.txt"),
            "non-wallpaper extension leaks in"
        );
        assert!(
            !names.contains(&"far.png"),
            "the depth cap must stop a whole-disk walk"
        );
        let paths: Vec<&str> = found.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(
            paths,
            {
                let mut s = paths.clone();
                s.sort();
                s
            },
            "albums must stay grouped, not interleaved"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sequential rotation walks the list one step at a time; random rotation
    /// must jump around and must never repeat the picture already up.
    #[test]
    fn sequence_random_jumps_around_without_repeating() {
        let mut cfg = AppConfig::default();
        cfg.sequence = (0..12)
            .map(|i| SequenceItem {
                id: format!("image:{i}"),
                kind: "image".into(),
                path: format!("c{i}"),
                name: format!("c{i}"),
                thumb: String::new(),
                rarity: 0,
            })
            .collect();
        cfg.sequence_random = true;
        cfg.current_index = 0;
        let mut last = String::from("c0");
        let mut jumped = 0usize;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let item = next_item(&mut cfg).expect("sequence has items");
            assert_ne!(item.path, last, "the visible picture must not repeat");
            let prev: usize = last[1..].parse().unwrap_or(usize::MAX);
            let now: usize = item.path[1..].parse().unwrap();
            if now != (prev + 1) % 12 {
                jumped += 1;
            }
            seen.insert(item.path.clone());
            last = item.path;
        }
        assert!(
            jumped > 20,
            "random mode never left the neighbour, jumped {jumped}"
        );
        assert!(
            seen.len() >= 8,
            "200 draws must cover the album, saw {:?}",
            seen.len()
        );
    }
}

pub fn rebuild_sequence(cfg: &mut AppConfig) {
    let mut items = scan_dir(&cfg.image_dir, "image");
    items.extend(scan_dir(&cfg.video_dir, "video"));
    items.extend(scan_dir(&cfg.program_dir, "program"));
    if cfg.sequence.is_empty() {
        cfg.sequence = items;
        cfg.sequence_index = 0;
        cfg.current_index = 0;
        return;
    }
    let existing: std::collections::HashSet<String> =
        cfg.sequence.iter().map(|i| i.path.clone()).collect();
    // Keep display metadata fresh for entries already in the sequence (e.g. a
    // manifest gained a localized name after the first scan).
    let fresh: std::collections::HashMap<String, (String, u8)> = items
        .iter()
        .map(|i| (i.path.clone(), (i.name.clone(), i.rarity)))
        .collect();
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
            if let Some((name, rarity)) = fresh.get(&c.path) {
                c.name = name.clone();
                c.rarity = *rarity;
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
    let idx = if cfg.sequence_random && cfg.sequence.len() > 1 {
        // Never repeat the picture that is already up.
        loop {
            let r = (rand_u32() as usize) % cfg.sequence.len();
            if r != cfg.current_index {
                break r;
            }
        }
    } else {
        cfg.sequence_index
    };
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
    } else if PROGRAM_EXT.contains(&ext.as_str()) {
        "program"
    } else {
        return Err(format!("不支持的类型: .{ext}"));
    };
    let mut cfg = load();
    let dest_dir = match kind {
        "image" => cfg.image_dir.clone(),
        "video" => cfg.video_dir.clone(),
        _ => cfg.program_dir.clone(),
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
        rarity: 0,
    })
}

/// What a delete actually did, so the UI can tell the user and repaint.
pub struct DeleteOutcome {
    pub message: String,
    /// Index of the item that is on the desktop after the delete (−1 = none).
    pub current_index: i64,
    /// True when the deleted item was the one being shown, i.e. the wallpaper
    /// has to be re-applied.
    pub was_current: bool,
}

/// Move an item to the Recycle Bin and drop it from the sequence.
///
/// Two things made this feel "stuck" before:
/// * it shelled out to `powershell -Command … Shell.Application.MoveHere`, which
///   costs a PowerShell start (1–3 s) per click and can hang on the COM object;
///   `SHFileOperationW(FOF_ALLOWUNDO)` does the same thing natively in
///   milliseconds, so that is what runs now;
/// * a program wallpaper is a whole folder (`<name>/models/<file>.glb` +
///   `textures/` + `clips/`). Recycling one 40-byte file left the folder behind
///   and the next scan looked like nothing had happened — so the package folder
///   goes with it.
///
/// Blocking: callers must not run this on the UI thread.
pub fn delete_to_recycle(path: &str) -> Result<DeleteOutcome, String> {
    let p = Path::new(path);
    let before = load();
    let was_current = before
        .sequence
        .get(before.current_index)
        .map(|i| i.path == path)
        .unwrap_or(false);

    if p.exists() {
        let target = package_root_for(path).unwrap_or_else(|| p.to_path_buf());
        #[cfg(windows)]
        crate::shell_ops::delete_to_recycle(&[target.to_string_lossy().to_string()])?;
        #[cfg(not(windows))]
        std::fs::remove_file(&target).map_err(|e| e.to_string())?;
        // A package folder shows up in the sequence through its `.glb`, which is
        // gone with it — nothing else to unlink.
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
    let current_index = if cfg.sequence.is_empty() {
        -1
    } else {
        cfg.current_index as i64
    };
    Ok(DeleteOutcome {
        message: "已移到回收站".into(),
        current_index,
        was_current,
    })
}

/// The package folder a program wallpaper belongs to, if the path has the
/// `<package>/models/<file>.glb` shape. Anything else returns None so a random
/// GLB is deleted on its own.
fn package_root_for(path: &str) -> Option<PathBuf> {
    let p = Path::new(path);
    if p.extension().map(|e| !e.eq_ignore_ascii_case("glb")) != Some(false) {
        return None;
    }
    let models = p.parent()?;
    if !models.file_name()?.eq_ignore_ascii_case("models") {
        return None;
    }
    let package = models.parent()?;
    // Never recycle the configured program directory itself.
    let cfg = load();
    let dir = cfg.program_dir.trim();
    if !dir.is_empty() {
        let same = |a: &Path, b: &str| -> bool {
            a.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .eq_ignore_ascii_case(b.trim_end_matches(['\\', '/']))
        };
        if same(package, dir) {
            return None;
        }
    }
    // Only considered a package when it actually carries siblings.
    let is_package = package.join("textures").is_dir() || package.join("clips").is_dir();
    if is_package {
        Some(package.to_path_buf())
    } else {
        None
    }
}

/// Remember that *we* hid the system taskbar, so the restore undoes exactly
/// our change instead of also clearing the user's own auto-hide setting.
pub fn set_autohide_forced(on: bool) {
    let mut cfg = load();
    if cfg.taskbar_autohide_forced == on {
        return;
    }
    cfg.taskbar_autohide_forced = on;
    let _ = save(&cfg);
}

/// The suspend flags are mirrored into an atomic as they are saved, so the
/// running loops react to the switch without re-reading the config from disk.
pub fn set_pause_on_fullscreen(on: bool) -> Result<AppConfig, String> {
    let mut cfg = load();
    cfg.pause_on_fullscreen = on;
    save(&cfg)?;
    crate::platform::suspend::configure(cfg.pause_on_fullscreen, cfg.pause_on_battery);
    Ok(cfg)
}

pub fn set_pause_on_battery(on: bool) -> Result<AppConfig, String> {
    let mut cfg = load();
    cfg.pause_on_battery = on;
    save(&cfg)?;
    crate::platform::suspend::configure(cfg.pause_on_fullscreen, cfg.pause_on_battery);
    Ok(cfg)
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

pub fn set_sequence_random(on: bool) -> Result<AppConfig, String> {
    let mut cfg = load();
    cfg.sequence_random = on;
    save(&cfg)?;
    Ok(cfg)
}

/// Batch-generate thumbs for up to `limit` items missing thumbs. Returns JSON.
pub fn thumbs_generate_batch(limit: usize) -> Value {
    let mut cfg = load();
    let mut done = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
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
        match generate_thumb_blocking(&it.path, &it.kind) {
            Some(t) => {
                it.thumb = t;
                done += 1;
            }
            // No log here: `generate_thumb_blocking` already named this source and
            // the reason, and a batch that keeps failing re-runs on every wake.
            None => failed += 1,
        }
    }
    // Only a batch that produced something is worth a 50 KB rewrite. Without
    // this, a source that never decodes turns the backfill into a disk hammer.
    if done > 0 {
        let _ = save(&cfg);
    }
    json!({ "ok": true, "generated": done, "skipped": skipped, "failed": failed, "remaining": cfg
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

/// Single writer for the weather location, shared by the panel command and the
/// startup auto-locate so neither can forget one of the five fields.
pub fn set_weather_location(
    lat: f64,
    lon: f64,
    city: &str,
    country: &str,
    mode: &str,
) -> Result<WeatherConfig, String> {
    let mut cfg = load();
    cfg.weather.lat = lat;
    cfg.weather.lon = lon;
    cfg.weather.city = city.to_string();
    cfg.weather.country = country.to_string();
    cfg.weather.mode = mode.to_string();
    save(&cfg)?;
    Ok(cfg.weather)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All persistence under test goes to a throwaway data root, never the
    /// user's real `%APPDATA%\com.nextdesktop.app` files. Under `target/` because
    /// that is the one writable location every machine has.
    fn sandbox_root() -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("nextdesktop-test");
        std::fs::create_dir_all(&dir).expect("create test data root");
        crate::paths::init(Some(dir.clone()));
        dir
    }

    #[test]
    fn run_marker_drives_the_startup_repair_decision() {
        let _dir = sandbox_root();
        let marker = crate::paths::run_marker_path();

        clear_run_marker();
        assert!(
            read_run_marker().is_none(),
            "absent marker = clean exit, nothing to repair"
        );

        write_run_marker();
        let m = read_run_marker().expect("marker written at launch must read back");
        assert_eq!(m.pid, std::process::id());
        #[cfg(windows)]
        assert!(
            crate::platform::pid_alive(m.pid),
            "a live pid must never trigger repair — it would strip a running instance's desktop"
        );

        let gone = RunMarker {
            pid: 0x7FFF_FFFF,
            started_ms: 1,
        };
        std::fs::write(&marker, serde_json::to_string(&gone).unwrap()).unwrap();
        let m = read_run_marker().expect("leftover marker must read back");
        assert_eq!(m.started_ms, 1);
        #[cfg(windows)]
        assert!(
            !crate::platform::pid_alive(m.pid),
            "a dead pid is exactly what startup repair keys on"
        );

        std::fs::write(&marker, "{ not json").unwrap();
        assert!(
            read_run_marker().is_none(),
            "a corrupt marker must mean no-repair, not a panic"
        );

        clear_run_marker();
        assert!(!marker.exists());
    }

    /// A UTF-8 BOM in front of the JSON must be ignored, not reset the app.
    ///
    /// Measured 2026-11-17: a BOM at byte 0 made the loader answer `default()`
    /// and rename the real config to `.corrupt` — 141 wallpapers and every
    /// preference gone, desktop back to a bare gradient. Pure-string form on
    /// purpose: the file-based version raced with the other config tests, which
    /// all write the same sandbox path.
    #[test]
    fn config_with_a_byte_order_mark_still_loads() {
        let json = r#"{"imageDir":"C:/pics","currentIndex":9}"#;
        let with_bom = format!("\u{feff}{json}");
        let cfg: AppConfig = serde_json::from_str(strip_bom(&with_bom)).unwrap();
        assert_eq!(cfg.image_dir, "C:/pics");
        assert_eq!(cfg.current_index, 9);
        let plain: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(
            cfg.image_dir, plain.image_dir,
            "a BOM profile must read the same as the file `save()` writes"
        );
    }

    #[test]
    fn old_configs_still_load_with_new_fields_defaulted() {
        let _dir = sandbox_root();
        std::fs::write(
            crate::paths::config_path(),
            r#"{"imageDir":"C:/pics","sequence":[],"switchIntervalSec":300}"#,
        )
        .unwrap();
        let cfg = load();
        assert_eq!(cfg.switch_interval_sec, 300);
        assert!(
            !cfg.taskbar_autohide_forced,
            "a config written before the auto-hide flag existed must not claim we hid the taskbar"
        );
        assert!(
            cfg.pause_on_fullscreen,
            "auto-pause ships on, so an old config must not silently lose it"
        );
        assert!(
            !cfg.pause_on_battery,
            "battery saver is opt-in; false is the safe default"
        );

        save(&cfg).unwrap();
        let on_disk = std::fs::read_to_string(crate::paths::config_path()).unwrap();
        assert!(
            on_disk.contains("taskbarAutohideForced"),
            "new fields must be persisted, not just defaulted: {on_disk}"
        );
        assert!(!load().taskbar_autohide_forced);
    }

    /// A partial `weather` object used to fall through to the *derived*
    /// all-zeros default — lat 0, lon 0, i.e. Null Island in the Gulf of
    /// Guinea — and the fetch still came back reporting success.
    #[test]
    fn partial_weather_object_never_lands_on_null_island() {
        let w: WeatherConfig = serde_json::from_str(r#"{"city":"上海"}"#).unwrap();
        assert_eq!(w.city, "上海");
        assert!(
            w.lat.abs() > 0.1 && w.lon.abs() > 0.1,
            "coordinates fell back to the derived 0,0: {w:?}"
        );
        assert_eq!(
            w.mode, "auto",
            "the fallback location is a placeholder the startup resolver replaces"
        );

        let empty: WeatherConfig = serde_json::from_str("{}").unwrap();
        assert!(empty.enabled);
        assert_eq!(empty.city, WeatherConfig::default().city);
    }

    /// Wallpaper dumps label bytes by provenance, not by content: in the real
    /// library eleven ".png" files carried JPEG bytes and a ".jpg" carried a PNG.
    /// The extension-driven decoder rejected all twelve, so the grid showed
    /// placeholders forever while the wallpaper itself played fine.
    #[test]
    fn a_cover_survives_an_extension_that_lies_about_the_bytes() {
        let dir = sandbox_root();
        let src = dir.join("mislabelled.png");
        image::DynamicImage::new_rgb8(640, 360)
            .save_with_format(&src, image::ImageFormat::Jpeg)
            .expect("write a JPEG behind a .png name");

        let made = generate_thumb_blocking(&src.to_string_lossy(), "image");
        let made = made.expect("the name must not decide whether the file decodes");
        assert!(
            Path::new(&made).is_file(),
            "a thumb path without a file behind it is how the grid gets its '…': {made}"
        );

        // Idempotent: the second call must reuse the cached cover, not re-decode.
        assert_eq!(
            existing_thumb(&src.to_string_lossy()).as_deref(),
            Some(made.as_str())
        );
    }
}
