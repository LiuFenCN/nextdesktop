use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::Manager;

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
/// 程序 3D 壁纸（GLB）的动画/镜头控制意图，与视频控制一样由 Rust 保存并广播，
/// 设置面板与常驻壁纸 WebView 共用同一份状态。
/// 单个程序壁纸（按 GLB 路径索引）的模型摆放：由桌面 HUD 的「模型」面板调整，
/// 存进 nextdesktop-config.json，切换壁纸/重启后仍保持。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProgramTransform {
    /// 世界坐标水平偏移（+ 向右）。
    pub pos_x: f32,
    /// 世界坐标垂直偏移（+ 向上）。
    pub pos_y: f32,
    /// 绕 Y 轴旋转（度，0 = 模型默认正面）。
    pub rot_y: f32,
    /// 相对默认取景的缩放倍率（1 = 默认）。
    pub scale: f32,
}

impl Default for ProgramTransform {
    fn default() -> Self {
        Self {
            pos_x: 0.0,
            pos_y: 0.0,
            rot_y: 0.0,
            scale: 1.0,
        }
    }
}

impl ProgramTransform {
    pub fn clamped(self) -> Self {
        Self {
            pos_x: self.pos_x.clamp(-2.5, 2.5),
            pos_y: self.pos_y.clamp(-2.5, 2.5),
            // 保持在 (-180, 180]：滑块两端是同一个朝向，避免数值无限增大。
            rot_y: {
                let mut v = self.rot_y % 360.0;
                if v > 180.0 {
                    v -= 360.0;
                } else if v <= -180.0 {
                    v += 360.0;
                }
                v
            },
            scale: self.scale.clamp(0.3, 3.0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProgramCtrl {
    pub playing: bool,
    /// 0.25..=2.0 动画速度倍率。
    pub speed: f32,
    pub auto_rotate: bool,
    /// 选中动作名；空串 = 自动待机。
    pub clip: String,
    /// 重置镜头按钮的递增代号，WebView 看到变化即复位相机。
    pub camera_rev: u32,
    /// 模型位置/旋转/缩放（每个程序壁纸单独记住）。
    pub pos_x: f32,
    pub pos_y: f32,
    pub rot_y: f32,
    pub scale: f32,
}

impl Default for ProgramCtrl {
    fn default() -> Self {
        Self {
            playing: true,
            speed: 1.0,
            auto_rotate: false,
            clip: String::new(),
            camera_rev: 0,
            pos_x: 0.0,
            pos_y: 0.0,
            rot_y: 0.0,
            scale: 1.0,
        }
    }
}

impl ProgramCtrl {
    pub fn transform(&self) -> ProgramTransform {
        ProgramTransform {
            pos_x: self.pos_x,
            pos_y: self.pos_y,
            rot_y: self.rot_y,
            scale: self.scale,
        }
        .clamped()
    }

    pub fn set_transform(&mut self, t: ProgramTransform) {
        let t = t.clamped();
        self.pos_x = t.pos_x;
        self.pos_y = t.pos_y;
        self.rot_y = t.rot_y;
        self.scale = t.scale;
    }
}

/// 程序壁纸 WebView 扫到的动画片段（供设置面板下拉选择）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramClipInfo {
    pub name: String,
    pub duration: f32,
    pub r#loop: bool,
}

/// One row of `<package>/clips/index.json` — the action library that ships next
/// to a program wallpaper.
///
/// The list is what makes lazy loading possible: the picker is built from this
/// JSON alone, and only the ONE clip the user actually plays is loaded from
/// disk. The old code loaded all 703 sibling GLBs up front to find out their
/// names, which is why a program wallpaper took tens of seconds to come alive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipIndexEntry {
    /// Path relative to the package root, e.g. `clips/xxx.glb`.
    pub file: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub duration: f32,
    #[serde(default)]
    pub r#loop: bool,
    /// Curated mirror metadata (viewer menu state, e.g. `Overview.OverviewIdle`).
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub state: String,
}

/// `<package>/clips/index.json` for a `<package>/models/<file>.glb` wallpaper.
pub fn clip_index_path(glb: &str) -> Option<std::path::PathBuf> {
    let p = std::path::Path::new(glb);
    let models = p.parent()?;
    let package = models.parent()?;
    let direct = package.join("clips").join("index.json");
    if direct.is_file() {
        return Some(direct);
    }
    None
}

/// Read the action library, newest-first deduplicated by name. Missing file →
/// empty list (a wallpaper without a clip package is legal).
pub fn read_clip_index(glb: &str) -> Vec<ClipIndexEntry> {
    let Some(path) = clip_index_path(glb) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        crate::blog(&format!("clips index: unreadable {}", path.display()));
        return Vec::new();
    };
    match serde_json::from_str::<Vec<ClipIndexEntry>>(&text) {
        Ok(mut list) => {
            list.retain(|e| !e.file.is_empty());
            list
        }
        Err(e) => {
            crate::blog(&format!("clips index: parse failed {e}"));
            Vec::new()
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
    Some(sample(path)?.mean)
}

struct LumaSample {
    gray: image::GrayImage,
    mean: u8,
}

struct SampleEntry {
    path: String,
    modified: std::time::SystemTime,
    len: u64,
    value: OnceLock<Option<Arc<LumaSample>>>,
}

static SAMPLE_CACHE: Mutex<Option<Arc<SampleEntry>>> = Mutex::new(None);

fn sample(path: &str) -> Option<Arc<LumaSample>> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let len = metadata.len();
    // 锁内只选择缓存项；切到另一张图不必等待旧图解码。
    let entry = {
        let mut cache = SAMPLE_CACHE.lock().ok()?;
        if !cache
            .as_ref()
            .is_some_and(|e| e.path == path && e.modified == modified && e.len == len)
        {
            *cache = Some(Arc::new(SampleEntry {
                path: path.to_owned(),
                modified,
                len,
                value: OnceLock::new(),
            }));
        }
        Arc::clone(cache.as_ref()?)
    };
    entry
        .value
        .get_or_init(|| decode_sample(path).map(Arc::new))
        .clone()
}

/// Mean luma of the wallpaper *under* a screen rectangle, given in screen px.
/// Fractions are resolved against the virtual desktop so a widget in the
/// bottom-right corner reads the bright part of the picture, not the average.
/// `None` for videos and web wallpapers: no stable frame to sample.
pub fn luma_region(kind: &str, path: &str, x: f64, y: f64, w: f64, h: f64) -> Option<u8> {
    if path.is_empty() || path.starts_with("http") {
        return None;
    }
    match kind {
        "image" | "system_image" => {}
        "color" => return color_luma(path),
        _ => return None,
    }
    let sample = sample(path)?;
    let small = &sample.gray;
    let (vx, vy, vw, vh) = crate::platform::monitors::virtual_bounds();
    let (vx, vy) = (vx as f64, vy as f64);
    let (vw, vh) = (vw.max(1) as f64, vh.max(1) as f64);
    let fw = small.width() as f64;
    let fh = small.height() as f64;
    // The wallpaper may not fill the screen (Explore keeps the aspect and
    // crops), so clamp rather than trust the caller's numbers.
    let x0 = (((x - vx) / vw) * fw).clamp(0.0, fw - 1.0) as u32;
    let y0 = (((y - vy) / vh) * fh).clamp(0.0, fh - 1.0) as u32;
    let x1 = (((x - vx + w.max(1.0)) / vw) * fw).clamp(1.0, fw) as u32;
    let y1 = (((y - vy + h.max(1.0)) / vh) * fh).clamp(1.0, fh) as u32;
    let mut sum: u64 = 0;
    let mut n: u64 = 0;
    for py in y0..y1 {
        for px in x0..x1 {
            sum += small.get_pixel(px, py).0[0] as u64;
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    Some((sum / n) as u8)
}

fn decode_sample(path: &str) -> Option<LumaSample> {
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
    let mean = (small.pixels().map(|p| p.0[0] as u64).sum::<u64>() / n) as u8;
    Some(LumaSample { gray: small, mean })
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
        "program" => "program",
        "gradient" => "gradient",
        other => return Err(format!("不支持的壁纸类型: {other}")),
    };

    let path = if kind == "gradient" {
        String::new()
    } else {
        normalize_fs_path(&request.path)?
    };

    if kind == "image" || kind == "video" || kind == "program" {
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
        sync_hud(app);
        return Ok(value);
    }

    // A program wallpaper being switched away from keeps the model placement
    // the user dragged in the HUD; switching back restores it.
    let old_program = {
        let wp = state.wallpaper.lock().unwrap();
        if wp.current.kind == "program" && !wp.current.path.is_empty() {
            Some(wp.current.path.clone())
        } else {
            None
        }
    };
    if let Some(ref old_path) = old_program {
        if kind != "program" || old_path != &path {
            let t = state.program.lock().unwrap().transform();
            crate::config::save_program_transform(old_path, t);
        }
    }
    let payload = WallpaperPayloadDto {
        kind: kind.to_string(),
        path: path.clone(),
    };
    {
        let mut wp = state.wallpaper.lock().unwrap();
        wp.current = payload.clone();
    }
    if kind == "program" {
        let same = old_program.as_deref() == Some(path.as_str());
        let ctrl = {
            let mut guard = state.program.lock().unwrap();
            if !same {
                // 新模型不能沿用上一个壁纸选中的动作名；重新按待机优先级挑选，
                // 并从 config 恢复这个壁纸上次的模型摆放。
                guard.clip.clear();
                guard.set_transform(crate::config::load_program_transform(&path));
            }
            guard.clone()
        };
        crate::emit_program(app, &ctrl);
    }
    let value = serde_json::to_value(&payload).map_err(|e| e.to_string())?;
    // Image on the engine layer: sync the OS wallpaper too. Any sub-pixel
    // leak around the window then shows the SAME picture instead of the
    // stale first wallpaper (the "residual seam" users saw).
    if kind == "image" {
        let _ = crate::platform::set_system_wallpaper(&path);
    }
    // The engine WebView must exist before `show_engine_wallpaper` places it.
    // The startup restore path calls `apply` directly (not the `wallpaper_apply`
    // Tauri command), so the command-side `ensure_wallpaper` is bypassed and the
    // window was never created for a video/web/program item restored at boot.
    if kind == "video" || kind == "web" || kind == "program" {
        crate::platform::ensure_wallpaper(app)?;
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
    sync_hud(app);
    Ok(value)
}

/// Keep the on-wallpaper control bar in step with what is on the desktop.
/// Window work must happen on the main thread, and `apply` runs inside
/// `spawn_blocking` (SPI/registry are too slow for the IPC thread).
fn sync_hud(app: &tauri::AppHandle) {
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || crate::hud_window::sync(&app2));
}

/// Is `candidate` one of the images NextDesktop itself applies (i.e. under the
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
    // nothing and the random NextDesktop image stays put; (2) if we capture a path
    // that is one of OUR OWN images (a previous launch already overwrote the
    // registry with a picture from image_dir), we would "restore" straight
    // back to another NextDesktop image — the exact symptom. So only accept a
    // candidate that lives outside our wallpaper directory.
    if cfg.original_wallpaper.is_empty() {
        if let Some(orig) = crate::platform::current_wallpaper_path() {
            if !is_our_wallpaper(&orig, &cfg.image_dir) {
                cfg.original_wallpaper = orig;
                let _ = crate::config::save(&cfg);
            }
        }
    }
    // Restore the last shown sequence item first — this may be an image, video,
    // web page or a local program (3D) wallpaper. Only when the sequence has no
    // usable current item do we fall back to a random image from the directory.
    let current = cfg.sequence.get(cfg.current_index).cloned();
    if let Some(item) = current {
        let exists = !item.path.is_empty() && std::path::Path::new(&item.path).exists();
        if exists {
            let Some(state) = app.try_state::<AppState>() else { return; };
            let req = crate::ApplyWallpaperRequest {
                kind: item.kind.clone(),
                path: item.path.clone(),
            };
            match apply(app, &state, req) {
                Ok(_) => crate::blog(&format!("startup wallpaper restored: {}", item.name)),
                Err(e) => crate::blog(&format!("startup wallpaper restore failed: {e}")),
            }
            return;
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
    fn concurrent_luma_requests_share_the_same_sample() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../examples/test-wallpaper.bmp"
        );
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        super::sample(path).unwrap()
                    })
                })
                .collect();
            let samples: Vec<_> = readers.into_iter().map(|r| r.join().unwrap()).collect();
            assert!(samples
                .iter()
                .all(|s| std::sync::Arc::ptr_eq(s, &samples[0])));
            assert_eq!(super::luma_of("image", path), Some(samples[0].mean));
        });
    }

    #[test]
    fn an_image_from_our_directory_is_rejected_as_original() {
        // The exact broken state: registry points at a NextDesktop picture, so it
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
