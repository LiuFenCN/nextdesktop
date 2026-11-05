use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperPayloadDto {
    pub kind: String,
    pub path: String,
}

impl Default for WallpaperPayloadDto {
    fn default() -> Self {
        Self {
            kind: "gradient".into(),
            path: String::new(),
        }
    }
}

#[derive(Default)]
pub struct WallpaperState {
    pub current: WallpaperPayloadDto,
}

/// Playback intent for a video wallpaper. Lives in Rust, not in the engine's
/// DOM, so the panel, a webview reload and a wallpaper switch all agree — and
/// so the engine can fetch it once at startup instead of being polled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoCtrl {
    pub playing: bool,
    pub muted: bool,
    /// 0..=100, integer so a slider drag never drifts through JSON round trips.
    pub volume: u32,
}

impl Default for VideoCtrl {
    fn default() -> Self {
        // Matches the hardcoded element the engine used to render: autoplay,
        // silent. Unmuting has to be an explicit choice.
        Self {
            playing: true,
            muted: true,
            volume: 100,
        }
    }
}

/// Mean luminance of a wallpaper, 0..=255 — the one number every surface
/// agrees on to decide day or night ink.
///
/// The launchpad reads this off the desktop snapshot it grabs for its corners,
/// but the wallpaper window is on screen permanently, so a capture there would
/// photograph the boxes instead of what is behind them. The picture file is the
/// source of truth, and it is already decoded off the IPC thread.
/// `None` for a video/web/gradient wallpaper: those have no single frame to
/// average, so the caller keeps the dark theme.
pub fn luma_of(kind: &str, path: &str) -> Option<u8> {
    if path.is_empty() || path.starts_with("http") {
        return None;
    }
    match kind {
        "image" | "system_image" => {}
        "color" => return color_luma(path),
        _ => return None,
    }
    let stamp = std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = format!("{path}|{stamp}");
    if let Ok(c) = LUMA_CACHE.lock() {
        if let Some((k, v)) = c.as_ref() {
            if *k == key {
                return *v;
            }
        }
    }
    let v = compute_luma(path);
    if let Ok(mut c) = LUMA_CACHE.lock() {
        *c = Some((key, v));
    }
    v
}

static LUMA_CACHE: std::sync::Mutex<Option<(String, Option<u8>)>> = std::sync::Mutex::new(None);

fn compute_luma(path: &str) -> Option<u8> {
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    // 64px across is plenty — the tone flip wants a frame average, not detail.
    let small = img.thumbnail(64, 64).to_luma8();
    let n = small.width() as u64 * small.height() as u64;
    if n == 0 {
        return None;
    }
    Some((small.pixels().map(|p| p.0[0] as u64).sum::<u64>() / n) as u8)
}

/// `#rrggbb` (the solid-fill wallpaper kind).
fn color_luma(hex: &str) -> Option<u8> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    let (r, g, b) = ((v >> 16) & 255, (v >> 8) & 255, v & 255);
    Some(((299 * r + 587 * g + 114 * b) / 1000) as u8)
}

fn normalize_fs_path(raw: &str) -> Result<String, String> {
    let p = raw.trim();
    if p.is_empty() {
        return Err("壁纸路径为空".into());
    }
    if p.starts_with("http://") || p.starts_with("https://") {
        return Ok(p.to_string());
    }
    let mut s = p.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("file:///") {
        s = rest.to_string();
    } else if let Some(rest) = s.strip_prefix("file://") {
        s = rest.to_string();
    }
    s = s.replace('/', "\\");
    Ok(s)
}

/// Wallpaper layer only — never composites weather into the image.
pub fn apply(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, AppState>,
    request: crate::ApplyWallpaperRequest,
) -> Result<serde_json::Value, String> {
    let kind = match request.kind.as_str() {
        "video" => "video",
        "image" => "image",
        "web" => "web",
        "gradient" => "gradient",
        other => return Err(format!("不支持的壁纸类型: {other}")),
    };

    let path = if kind == "gradient" {
        String::new()
    } else {
        normalize_fs_path(&request.path)?
    };

    if kind == "image" || kind == "video" {
        if !path.starts_with("http") && !std::path::Path::new(&path).exists() {
            return Err(format!("文件不存在: {path}"));
        }
    }

    // Image → system wallpaper layer (icons stay visible; resolution = image, OS Fill).
    // Exception: while the interactive boxes layer is on, the engine window is
    // the boxes' surface — render the image there instead of hiding it.
    if kind == "image" && !crate::platform::is_enabled() {
        let msg = crate::platform::apply_image_as_system_wallpaper(app, state, &path)?;
        let payload = WallpaperPayloadDto {
            kind: "system_image".into(),
            path: path.clone(),
        };
        {
            let mut wp = state.wallpaper.lock().unwrap();
            wp.current = payload.clone();
        }
        let mut value = serde_json::to_value(&payload).map_err(|e| e.to_string())?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("note".into(), serde_json::Value::String(msg));
        }
        crate::emit_wallpaper(app, &value);
        crate::platform::refresh_launchpad_corners(app);
        return Ok(value);
    }

    let payload = WallpaperPayloadDto {
        kind: kind.to_string(),
        path: path.clone(),
    };
    {
        let mut wp = state.wallpaper.lock().unwrap();
        wp.current = payload.clone();
    }
    let value = serde_json::to_value(&payload).map_err(|e| e.to_string())?;
    // Image on the engine layer: sync the OS wallpaper too. Any sub-pixel
    // leak around the window then shows the SAME picture instead of the
    // stale first wallpaper (the "residual seam" users saw).
    if kind == "image" {
        let _ = crate::platform::set_system_wallpaper(&path);
    }
    if kind == "video" {
        // A new clip starts from the default intent — a pause or mute left over
        // from the previous clip must not silently apply to this one.
        let fresh = VideoCtrl::default();
        {
            let mut guard = state.video.lock().unwrap();
            *guard = fresh.clone();
        }
        crate::emit_video(app, &fresh);
    }
    crate::emit_wallpaper(app, &value);
    crate::platform::show_engine_wallpaper(app, state)?;
    crate::platform::refresh_launchpad_corners(app);
    Ok(value)
}

/// Is `candidate` one of the images NexDesk itself applies (i.e. under the
/// configured wallpaper directory)? Used to reject self-polluted "originals".
/// Comparison is case-insensitive and separator-insensitive on the directory
/// prefix, because the registry stores the path however it was last set.
fn is_our_wallpaper(candidate: &str, image_dir: &str) -> bool {
    let dir = image_dir.trim();
    if dir.is_empty() || candidate.trim().is_empty() {
        return false;
    }
    let norm = |s: &str| -> String { s.trim().replace('\\', "/").to_ascii_lowercase() };
    let mut c = norm(candidate);
    let mut d = norm(dir);
    while d.ends_with('/') {
        d.pop();
    }
    if c == d {
        return true;
    }
    if !c.ends_with('/') {
        c.push('/');
    }
    c.starts_with(&format!("{d}/"))
}

/// Every launch: pick a random image from the configured wallpaper directory
/// and apply it (OS wallpaper + engine window stay in sync). No generated
/// art — if the user hasn't set a directory, the main window's hint tells
/// them to and the desktop keeps its OS default.
pub fn ensure_default_wallpaper(app: &tauri::AppHandle) {
    let mut cfg = crate::config::load();
    // Remember the user's OS wallpaper once, so exit can restore it. Two
    // traps this has to dodge: (1) if we never capture it, exit restores
    // nothing and the random NexDesk image stays put; (2) if we capture a path
    // that is one of OUR OWN images (a previous launch already overwrote the
    // registry with a picture from image_dir), we would "restore" straight
    // back to another NexDesk image — the exact symptom. So only accept a
    // candidate that lives outside our wallpaper directory.
    if cfg.original_wallpaper.is_empty() {
        if let Some(orig) = crate::platform::current_wallpaper_path() {
            if !is_our_wallpaper(&orig, &cfg.image_dir) {
                cfg.original_wallpaper = orig;
                let _ = crate::config::save(&cfg);
            }
        }
    }
    let dir = cfg.image_dir.trim().to_string();
    let picked = if dir.is_empty() {
        None
    } else {
        pick_random_image(&dir)
    };
    let Some(path) = picked else {
        crate::blog("startup wallpaper skipped: 壁纸目录未设置 — 请在主界面「壁纸目录」中选择");
        return;
    };
    // Non-occluding mode: the OS desktop (SPI wallpaper + icons) stays the
    // visible background; the engine window only draws transparent FX and
    // boxes on top. So the SPI broadcast ALWAYS runs — one explorer decode
    // hiccup at launch is the price of icons that stay visible.
    match crate::platform::set_system_wallpaper(&path) {
        Ok(msg) => crate::blog(&format!("startup wallpaper applied: {msg}")),
        Err(e) => {
            crate::blog(&format!("startup wallpaper failed: {e}"));
            return;
        }
    }
    // Keep the engine window on the same picture (boxes layer renders there).
    {
        use tauri::{Emitter, Manager};
        let state = app.state::<crate::AppState>();
        let payload = WallpaperPayloadDto {
            kind: "image".into(),
            path: path.clone(),
        };
        {
            let mut wp = state.wallpaper.lock().unwrap();
            wp.current = payload.clone();
        }
        if let Ok(value) = serde_json::to_value(&payload) {
            let _ = app.emit("wallpaper://changed", value);
        }
    }
}

fn pick_random_image(dir: &str) -> Option<String> {
    const EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];
    let d = std::path::Path::new(dir);
    if !d.is_dir() {
        return None;
    }
    let files: Vec<std::path::PathBuf> = std::fs::read_dir(d)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| {
                        let e = e.to_string_lossy().to_lowercase();
                        EXTS.iter().any(|x| *x == e)
                    })
                    .unwrap_or(false)
        })
        .collect();
    if files.is_empty() {
        return None;
    }
    // xorshift pick (deterministic per second — fine for "random enough")
    let mut r = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(12345);
    r ^= r << 13;
    r ^= r >> 7;
    r ^= r << 17;
    Some(
        files[(r as usize) % files.len()]
            .to_string_lossy()
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::is_our_wallpaper;

    #[test]
    fn an_image_from_our_directory_is_rejected_as_original() {
        // The exact broken state: registry points at a NexDesk picture, so it
        // must not be mistaken for the wallpaper to restore back to.
        assert!(is_our_wallpaper(
            r"C:\Users\Public\Pictures\Wallpapers\横版壁纸\a.png",
            r"C:\Users\Public\Pictures\Wallpapers"
        ));
        assert!(is_our_wallpaper(
            r"C:\Users\Public\Pictures\Wallpapers\a.png",
            r"C:\Users\Public\Pictures\Wallpapers\"
        ));
    }

    #[test]
    fn a_foreign_wallpaper_is_a_legit_original() {
        assert!(!is_our_wallpaper(
            r"C:\Windows\Web\Wallpaper\Windows\img0.jpg",
            r"C:\Users\Public\Pictures\Wallpapers"
        ));
        // Sibling folder whose name only shares a prefix is not "ours".
        assert!(!is_our_wallpaper(
            r"C:\Users\Public\Pictures\Wallpapers2024\a.png",
            r"C:\Users\Public\Pictures\Wallpapers"
        ));
    }

    #[test]
    fn empty_inputs_are_never_ours() {
        assert!(!is_our_wallpaper("", r"C:\Users\Public\Pictures\Wallpapers"));
        assert!(!is_our_wallpaper(r"C:\Users\Public\Pictures\Wallpapers\a.png", ""));
    }
}
