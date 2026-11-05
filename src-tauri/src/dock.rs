//! NexDesk Dock — a fully self-controlled replacement strip for the Win11
//! taskbar: user-pinned apps, extracted icons, click to launch.
//!
//! Transparency is free here: the dock is OUR window, its background is CSS.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static DOCK_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Every mutator below is a read-modify-write of the same JSON file, and they
/// now run from several threads (dock UI, settings window, spawn_blocking icon
/// extraction, the native strip's context menu). Without this lock two
/// concurrent adds could each load the old config and the last save would drop
/// the other's item. Reads stay lock-free; `save` is only called while held.
static CONFIG_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_guard() -> std::sync::MutexGuard<'static, ()> {
    CONFIG_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DockItem {
    pub name: String,
    pub path: String,
    /// Cached PNG for the extracted icon (absolute path).
    pub icon: String,
}

impl Default for DockItem {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            icon: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DockSettings {
    /// left | center | right — horizontal alignment on screen.
    pub align: String,
    /// Pinned icon edge length in px (48 default).
    pub icon_size: i32,
    /// Gap between icon cells in px.
    pub icon_spacing: i32,
    /// Capsule corner radius in px.
    pub corner_radius: i32,
    /// Extra vertical offset from the work-area bottom.
    pub y_offset: i32,
    /// Free-drag x (physical px) when align == "custom" (-1 = unset).
    pub custom_x: i32,
    /// Auto-hide the Windows taskbar while the dock runs. Opt-in — the
    /// old always-on behavior surprised users.
    pub autohide_taskbar: bool,
    /// Display the dock anchors to. -1 = whichever display the dock window
    /// currently sits on (updated when the user drags it across screens).
    pub monitor: i32,
    /// Clock/battery system area at the right end of the capsule. The WebView
    /// dock had one; the native dock lost it, so it is opt-out, not opt-in.
    pub show_clock: bool,
    /// Add seconds to the time line (wider system area).
    pub clock_seconds: bool,
    /// Second line with the date under the time.
    pub clock_date: bool,
    /// Weather column left of the clock (temperature + condition). Needs the
    /// system area, and opt-in: enabling it makes the app talk to Open-Meteo
    /// on a machine that may never have asked for weather.
    pub show_weather: bool,
    /// Media transport block (⏮ ⏯ ⏭ + title guess). Opt-in: it needs an
    /// `EnumWindows` pass twice a second and shows a title read from a window,
    /// which is a guess rather than a media session.
    pub show_media: bool,
    /// Slide the strip away while another app owns its band — a fullscreen
    /// game or a maximized window, which reaches the screen bottom because
    /// NexDesk hides the system bar. The dock stays at the edge and comes back
    /// when the pointer goes there. Default on: a strip floating over the
    /// user's maximized editor is what this setting exists to fix.
    pub auto_hide: bool,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            align: "center".into(),
            icon_size: 48,
            icon_spacing: 12,
            corner_radius: 22,
            y_offset: 0,
            custom_x: -1,
            autohide_taskbar: false,
            monitor: -1,
            show_clock: true,
            clock_seconds: false,
            clock_date: true,
            show_weather: false,
            show_media: false,
            auto_hide: true,
        }
    }
}

/// A launchpad-only folder tile. Deliberately separate from the desktop
/// boxes: creating one here must never put a glass box on the wallpaper.
/// `folder` is empty for a hand-built box (items are picked one by one);
/// otherwise the viewer lists the mapped folder live.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchpadTab {
    pub title: String,
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchpadBox {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub items: Vec<DockItem>,
    /// Additional mapped folders shown as tabs. `folder` stays the active
    /// one, so older configs without this field keep working.
    pub tabs: Vec<LaunchpadTab>,
    /// Empty for a top-level launchpad box; otherwise the parent box id.
    /// The viewer renders children as nested box tiles.
    pub parent_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DockConfig {
    pub enabled: bool,
    pub items: Vec<DockItem>,
    /// Running-app exe paths hidden from the dock (managed in settings).
    pub blocked: Vec<String>,
    pub settings: DockSettings,
    /// Launchpad tiles, independent of the dock's pinned items.
    /// `None` = never customized: the pinned items are shown as the starting
    /// set, so an existing install opens a populated launchpad on day one.
    /// Once the user adds/removes/reorders, the (possibly empty) list lives
    /// here and the two surfaces stop sharing a list.
    pub launchpad: Option<Vec<DockItem>>,
    /// App-grid folders shown above the launchpad tiles. These are scoped to
    /// the launchpad window only.
    pub launchpad_boxes: Vec<LaunchpadBox>,
}

pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("nexdesk"));
    let _ = std::fs::create_dir_all(&dir);
    let _ = DOCK_PATH.set(dir.join("nexdesk-dock.json"));
    // One PNG per exe/lnk ever seen: without a cap the folder grows forever.
    // Off the startup path, and it never touches icons the user pinned.
    let _ = std::thread::Builder::new()
        .name("dock-icon-gc".into())
        .spawn(prune_icon_cache);
}

/// Cache ceiling; a few hundred apps is far beyond any real pin/run set.
const ICON_CACHE_MAX_FILES: usize = 400;

fn prune_icon_cache() {
    let cfg = load();
    let items = cfg.launchpad.as_deref().unwrap_or(&cfg.items);
    let keep: std::collections::HashSet<String> = items
        .iter()
        .map(|i| format!("{}.png", fnv1a(&i.path)))
        .collect();
    let mut keep = keep;
    for b in &cfg.launchpad_boxes {
        for i in &b.items {
            keep.insert(format!("{}.png", fnv1a(&i.path)));
        }
    }
    prune_icon_cache_in(&icon_cache_dir(), &keep, ICON_CACHE_MAX_FILES);
}

fn prune_icon_cache_in(dir: &Path, keep: &std::collections::HashSet<String>, max: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("png") {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= max {
        return;
    }
    // Oldest first. Pinned/launchpad icons are skipped, so a large cached
    // running set can be trimmed without making the visible tiles re-extract.
    files.sort_by_key(|(modified, _)| *modified);
    let mut excess = files.len() - max;
    for (_, path) in files {
        if excess == 0 {
            break;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if keep.contains(name) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            excess -= 1;
        }
    }
}

fn dock_path() -> PathBuf {
    DOCK_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("nexdesk-dock.json"))
}

pub fn load() -> DockConfig {
    std::fs::read_to_string(dock_path())
        .ok()
        // Tolerate UTF-8 BOM (same trap as the boxes config).
        .map(|s| s.trim_start_matches('\u{feff}').to_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Persist the horizontal alignment after a dock drag
/// ("left"|"center"|"right"|"custom" + physical x for custom).
pub fn save_align_x(align: &str, custom_x: i32, monitor: i32) -> Result<(), String> {
    let _guard = write_guard();
    let mut cfg = load();
    if cfg.settings.align == align
        && cfg.settings.custom_x == custom_x
        && cfg.settings.monitor == monitor
    {
        return Ok(());
    }
    cfg.settings.align = align.to_string();
    cfg.settings.custom_x = custom_x;
    cfg.settings.monitor = monitor;
    save(&cfg)
}

fn save(cfg: &DockConfig) -> Result<(), String> {
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let path = dock_path();
    // Write-then-rename: `load()` has no lock, so a reader must never see the
    // half-written file (it would fall back to defaults and flash the strip).
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, s).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Persist a new pinned-item order (matched by name+path identity).
pub fn reorder_items(order: &[(String, String)]) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    let mut out = Vec::with_capacity(cfg.items.len());
    for (n, p) in order {
        if let Some(pos) = cfg.items.iter().position(|i| &i.name == n && &i.path == p) {
            out.push(cfg.items.remove(pos));
        }
    }
    out.extend(cfg.items);
    cfg.items = out;
    save(&cfg)?;
    Ok(cfg.items.len())
}

/// Icon for a start-menu entry (.lnk) — the shell resolves the target's
/// icon. Cached by path like exe icons.
pub fn icon_for_lnk(path: &str) -> String {
    let icon_path = icon_cache_dir().join(format!("{}.png", fnv1a(path)));
    if Path::new(&icon_path).exists() {
        return icon_path.to_string_lossy().to_string();
    }
    let bytes = extract_icon_png(path, false).unwrap_or_default();
    if bytes.is_empty() {
        return String::new();
    }
    if std::fs::write(&icon_path, &bytes).is_ok() {
        icon_path.to_string_lossy().to_string()
    } else {
        String::new()
    }
}

pub fn block_app(exe: &str) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    if !cfg.blocked.iter().any(|b| b.eq_ignore_ascii_case(exe)) {
        cfg.blocked.push(exe.to_string());
        save(&cfg)?;
    }
    Ok(cfg.blocked.len())
}

pub fn unblock_app(exe: &str) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    cfg.blocked.retain(|b| !b.eq_ignore_ascii_case(exe));
    save(&cfg)?;
    Ok(cfg.blocked.len())
}

pub fn set_settings(s: DockSettings) -> Result<(), String> {
    let _guard = write_guard();
    let mut cfg = load();
    cfg.settings = s;
    save(&cfg)
}

/// Flip the auto-hide flag. Driven by the dock's own right-click menu, and
/// deliberately kept out of `dock_set_settings`' payload: the settings card
/// posts appearance only, so a slider save must never re-tuck a strip the user
/// just chose to keep on screen.
pub fn set_auto_hide(on: bool) -> Result<(), String> {
    let _guard = write_guard();
    let mut cfg = load();
    if cfg.settings.auto_hide == on {
        return Ok(());
    }
    cfg.settings.auto_hide = on;
    save(&cfg)
}

/// Flip the clock/battery system-area flags. `None` = leave as-is. The dock's
/// own right-click menu drives these, and `dock_set_settings` keeps them out
/// of its payload, so a settings-slider save can never re-enable a hidden clock.
pub fn set_clock_flags(
    show: Option<bool>,
    seconds: Option<bool>,
    date: Option<bool>,
    weather: Option<bool>,
    media: Option<bool>,
) -> Result<(), String> {
    let _guard = write_guard();
    let mut cfg = load();
    if let Some(v) = show {
        cfg.settings.show_clock = v;
    }
    if let Some(v) = seconds {
        cfg.settings.clock_seconds = v;
    }
    if let Some(v) = date {
        cfg.settings.clock_date = v;
    }
    if let Some(v) = weather {
        cfg.settings.show_weather = v;
    }
    if let Some(v) = media {
        cfg.settings.show_media = v;
    }
    save(&cfg)?;
    // Turning the column on from *this* command's point of view should show a
    // reading now, not on the refresher loop's next 10-minute round. Both the
    // panel and the dock's own right-click menu arrive here.
    if weather == Some(true) {
        if let Some(app) = crate::platform::current_app() {
            tauri::async_runtime::spawn(async move {
                let _ = crate::refresh_weather(&app).await;
            });
        }
    }
    Ok(())
}

pub fn dock_json() -> Value {
    serde_json::to_value(load()).unwrap_or_else(|_| json!({ "items": [] }))
}

fn icon_cache_dir() -> PathBuf {
    let base = dock_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("dock-icons");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn fnv1a(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use crate::win32::{
        Bmi, BmiHeader, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    };

    #[repr(C)]
    struct ShFileInfoW {
        h_icon: isize,
        i_icon: i32,
        dw_attributes: u32,
        sz_display_name: [u16; 260],
        sz_type_name: [u16; 80],
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetFileInfoW(
            path: *const u16,
            attrs: u32,
            sfi: *mut ShFileInfoW,
            cb_file_info: u32,
            flags: u32,
        ) -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn DestroyIcon(hicon: isize) -> i32;
        fn DrawIconEx(
            hdc: *mut std::ffi::c_void,
            x: i32,
            y: i32,
            hicon: isize,
            cx: i32,
            cy: i32,
            step: u32,
            flicker_free_draw: *mut std::ffi::c_void,
            flags: u32,
        ) -> i32;
    }

    const SHGFI_ICON: u32 = 0x100;
    const SHGFI_LARGEICON: u32 = 0x0;
    const DI_NORMAL: u32 = 0x3;
    const DIB_RGB_COLORS: u32 = 0;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// Extract the large icon for a file (exe/dll/lnk) and encode a 48×48 PNG.
    pub fn extract_icon_png(path: &str, use_attrs: bool) -> Option<Vec<u8>> {
        let wpath = wide(path);
        let mut sfi = ShFileInfoW {
            h_icon: 0,
            i_icon: 0,
            dw_attributes: 0,
            sz_display_name: [0; 260],
            sz_type_name: [0; 80],
        };
        // SHGFI_USEFILEATTRIBUTES lets a dummy ".exe" path yield the default
        // application icon. ONLY pass it in the fallback mode: with the flag
        // set and attrs=0 the shell never touches the real file and returns
        // the generic white document icon for folders/normal files.
        const SHGFI_USEFILEATTRIBUTES: u32 = 0x10;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
        let (attrs, flags) = if use_attrs {
            (
                FILE_ATTRIBUTE_NORMAL,
                SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
            )
        } else {
            (0u32, SHGFI_ICON | SHGFI_LARGEICON)
        };
        let ok = unsafe {
            SHGetFileInfoW(
                wpath.as_ptr(),
                attrs,
                &mut sfi,
                std::mem::size_of::<ShFileInfoW>() as u32,
                flags,
            )
        };
        if ok == 0 || sfi.h_icon == 0 {
            return None;
        }
        let png = paint_hicon_png(sfi.h_icon);
        unsafe {
            let _ = DestroyIcon(sfi.h_icon);
        }
        png
    }

    /// Draw any HICON — one `SHGetFileInfo` handed us, or a window's own icon
    /// from `WM_GETICON` — into a 64×64 alpha PNG. The caller keeps ownership
    /// of the handle: window icons belong to that app and destroying them
    /// breaks the app's own title bar and Alt+Tab.
    pub fn paint_hicon_png(hicon: isize) -> Option<Vec<u8>> {
        use image::{Rgba, RgbaImage};

        const SZ: i32 = 64;
        let screen_dc = unsafe { GetDC(0) };
        let mem = unsafe { CreateCompatibleDC(screen_dc) };
        if mem.is_null() {
            return None;
        }
        let bmi = Bmi {
            bmi_header: BmiHeader {
                bi_size: std::mem::size_of::<BmiHeader>() as u32,
                bi_width: SZ,
                bi_height: -SZ, // top-down
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: DIB_RGB_COLORS,
                bi_size_image: (SZ * SZ * 4) as u32,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits_ptr: *mut u8 = std::ptr::null_mut();
        let bmp = unsafe { CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0) };
        if bmp == 0 || bits_ptr.is_null() {
            unsafe {
                let _ = DeleteDC(mem);
                let _ = ReleaseDC(0, screen_dc);
            }
            return None;
        }
        // Transparent canvas before drawing the icon.
        unsafe {
            std::ptr::write_bytes(bits_ptr, 0, (SZ * SZ * 4) as usize);
        }
        let old = unsafe { SelectObject(mem, bmp) };
        unsafe {
            let _ = DrawIconEx(
                mem,
                0,
                0,
                hicon,
                SZ,
                SZ,
                0,
                std::ptr::null_mut(),
                DI_NORMAL,
            );
        }
        let bits =
            unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, (SZ * SZ * 4) as usize) }
                .to_vec();
        unsafe {
            let _ = SelectObject(mem, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
            let _ = ReleaseDC(0, screen_dc);
        }
        // BGRA → RGBA (top-down).
        let mut img = RgbaImage::new(SZ as u32, SZ as u32);
        for y in 0..SZ as u32 {
            for x in 0..SZ as u32 {
                let i = ((y * SZ as u32 + x) * 4) as usize;
                img.put_pixel(x, y, Rgba([bits[i + 2], bits[i + 1], bits[i], bits[i + 3]]));
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner())
    }
}

#[cfg(windows)]
pub use imp::{extract_icon_png, paint_hicon_png};

#[cfg(not(windows))]
pub fn extract_icon_png(_path: &str, _use_attrs: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
pub fn paint_hicon_png(_hicon: isize) -> Option<Vec<u8>> {
    None
}

/// Extract (and cache) the shell icon for an app path. Shared by the dock and
/// the launchpad so both surfaces reuse the same PNG cache.
fn cached_icon(path: &str) -> String {
    let icon_path = icon_cache_dir().join(format!("{}.png", fnv1a(path)));
    if Path::new(&icon_path).exists() {
        return icon_path.to_string_lossy().to_string();
    }
    let bytes = extract_icon_png(path, false)
        .or_else(|| extract_icon_png("fallback.exe", true))
        .unwrap_or_default();
    if bytes.is_empty() {
        return String::new();
    }
    if std::fs::write(&icon_path, &bytes).is_ok() {
        icon_path.to_string_lossy().to_string()
    } else {
        String::new()
    }
}

fn display_name(path: &str) -> String {
    let p = Path::new(path);
    let name = if p.is_dir() {
        p.file_name()
    } else {
        p.file_stem()
            .filter(|s| !s.is_empty())
            .or_else(|| p.file_name())
    };
    name.map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "App".into())
}

/// Add one or more files (exe/lnk) to the dock, extracting icons.
pub fn add_items(paths: &[String]) -> Result<Value, String> {
    // Icon extraction hits the shell and can take tens of ms per file; do it
    // before taking the write lock so a concurrent settings save is not stuck
    // behind it.
    let candidates: Vec<DockItem> = paths
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && Path::new(p).exists())
        .map(|p| DockItem {
            name: display_name(p),
            path: p.to_string(),
            icon: cached_icon(p),
        })
        .collect();
    if candidates.is_empty() {
        return Ok(json!({ "added": 0, "total": load().items.len() }));
    }
    let _guard = write_guard();
    let mut cfg = load();
    let mut added = 0usize;
    for item in candidates {
        if cfg
            .items
            .iter()
            .any(|i| i.path.eq_ignore_ascii_case(&item.path))
        {
            continue;
        }
        cfg.items.push(item);
        added += 1;
    }
    save(&cfg)?;
    Ok(json!({ "added": added, "total": cfg.items.len() }))
}

/// The launchpad's effective list: the persisted list once customized,
/// otherwise the dock's pinned items.
pub fn launchpad_items() -> Vec<DockItem> {
    let cfg = load();
    cfg.launchpad.unwrap_or(cfg.items)
}

/// Persist `list` as the launchpad's own list (first write detaches it from
/// the dock pins).
fn save_launchpad(mut cfg: DockConfig, list: Vec<DockItem>) -> Result<Value, String> {
    let total = list.len();
    cfg.launchpad = Some(list);
    save(&cfg)?;
    Ok(json!({ "total": total }))
}

pub fn add_launchpad_items(paths: &[String]) -> Result<Value, String> {
    let candidates: Vec<DockItem> = paths
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && Path::new(p).exists())
        .map(|p| DockItem {
            name: display_name(p),
            path: p.to_string(),
            icon: cached_icon(p),
        })
        .collect();
    if candidates.is_empty() {
        return Ok(json!({ "added": 0, "total": launchpad_items().len() }));
    }
    let _guard = write_guard();
    let mut cfg = load();
    let mut list = cfg.launchpad.take().unwrap_or_else(|| cfg.items.clone());
    let mut added = 0usize;
    for item in candidates {
        if list.iter().any(|i| i.path.eq_ignore_ascii_case(&item.path)) {
            continue;
        }
        list.push(item);
        added += 1;
    }
    let out = save_launchpad(cfg, list)?;
    Ok(json!({ "added": added, "total": out["total"] }))
}

pub fn remove_launchpad_item(index: usize) -> Result<Value, String> {
    let _guard = write_guard();
    let cfg = load();
    let mut list = cfg.launchpad.unwrap_or(cfg.items);
    if index >= list.len() {
        return Err("索引超出".into());
    }
    list.remove(index);
    save_launchpad(load(), list)
}

/// Persist a new launchpad order (matched by path). Paths not named in
/// `order` keep their relative order at the end, so a stale UI can never
/// drop tiles.
pub fn reorder_launchpad(order: &[String]) -> Result<Value, String> {
    let _guard = write_guard();
    let cfg = load();
    let mut rest = cfg.launchpad.unwrap_or(cfg.items);
    let mut out = Vec::with_capacity(rest.len());
    for p in order {
        if let Some(pos) = rest.iter().position(|i| i.path.eq_ignore_ascii_case(p)) {
            out.push(rest.remove(pos));
        }
    }
    out.extend(rest);
    save_launchpad(load(), out)
}

// --- Launchpad-only app folders -------------------------------------------

pub fn launchpad_boxes() -> Vec<LaunchpadBox> {
    load().launchpad_boxes
}

fn launchpad_box_find<'a>(
    cfg: &'a mut DockConfig,
    id: &str,
) -> Result<&'a mut LaunchpadBox, String> {
    cfg.launchpad_boxes
        .iter_mut()
        .find(|b| b.id == id)
        .ok_or_else(|| "盒子不存在".to_string())
}

pub fn add_launchpad_box(folder: &str, title: &str) -> Result<Value, String> {
    let folder = folder.trim();
    if !folder.is_empty() && !Path::new(folder).exists() {
        return Err("文件夹不存在".into());
    }
    let title = if title.trim().is_empty() {
        if folder.is_empty() {
            "新盒子".to_string()
        } else {
            display_name(folder)
        }
    } else {
        title.trim().to_string()
    };
    let _guard = write_guard();
    let mut cfg = load();
    if !folder.is_empty() {
        if let Some(existing) = cfg
            .launchpad_boxes
            .iter()
            .find(|b| b.folder.eq_ignore_ascii_case(folder))
        {
            return Ok(json!({ "box": existing }));
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let box_ = LaunchpadBox {
        id: format!("lpbox-{stamp}-{}", cfg.launchpad_boxes.len()),
        title,
        folder: folder.to_string(),
        items: Vec::new(),
        tabs: Vec::new(),
        parent_id: String::new(),
    };
    cfg.launchpad_boxes.push(box_.clone());
    save(&cfg)?;
    Ok(json!({ "box": box_ }))
}

/// Merge the desktop boxes into the launchpad, one launchpad box per desktop
/// box that has a folder. The two surfaces keep separate stores (desktop boxes
/// live in `nexdesk-boxes.json`, launchpad boxes in the dock config), so this is
/// a one-way import at the user's request — nothing is linked, and re-running it
/// only adds the boxes that are missing (matched by folder, case-insensitive).
pub fn import_desktop_boxes() -> Result<Value, String> {
    let desktop = crate::desktop_boxes::boxes_json();
    let list = desktop
        .get("boxes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let _guard = write_guard();
    let mut cfg = load();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut added = 0usize;
    let mut skipped = 0usize;
    for (i, v) in list.iter().enumerate() {
        let folder = v.get("folder").and_then(|x| x.as_str()).unwrap_or("").trim();
        if folder.is_empty() {
            // A box with no folder has no contents to show in the launchpad.
            skipped += 1;
            continue;
        }
        if cfg
            .launchpad_boxes
            .iter()
            .any(|b| b.folder.eq_ignore_ascii_case(folder))
        {
            skipped += 1;
            continue;
        }
        let title = v
            .get("title")
            .and_then(|x| x.as_str())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| display_name(folder));
        // Desktop tabs carry the same shape as launchpad tabs.
        let tabs: Vec<LaunchpadTab> = v
            .get("tabs")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let folder = t.get("folder")?.as_str()?.trim();
                        if folder.is_empty() {
                            return None;
                        }
                        let title = t
                            .get("title")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some(LaunchpadTab {
                            title: if title.trim().is_empty() {
                                display_name(folder)
                            } else {
                                title
                            },
                            folder: folder.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        cfg.launchpad_boxes.push(LaunchpadBox {
            id: format!("lpbox-desk-{stamp}-{i}"),
            title,
            folder: folder.to_string(),
            items: Vec::new(),
            tabs,
            parent_id: String::new(),
        });
        added += 1;
    }
    if added > 0 {
        save(&cfg)?;
    }
    Ok(json!({ "added": added, "skipped": skipped, "boxes": cfg.launchpad_boxes }))
}

/// Create a box nested under another launchpad box. The viewer shows it as a
/// tile inside the parent; its own tabs/children work recursively.
pub fn add_launchpad_child_box(
    parent_id: &str,
    folder: &str,
    title: &str,
) -> Result<Value, String> {
    let folder = folder.trim();
    if !folder.is_empty() && !Path::new(folder).exists() {
        return Err("文件夹不存在".into());
    }
    let title = if title.trim().is_empty() {
        if folder.is_empty() {
            "新盒子".to_string()
        } else {
            display_name(folder)
        }
    } else {
        title.trim().to_string()
    };
    let _guard = write_guard();
    let mut cfg = load();
    if !cfg.launchpad_boxes.iter().any(|b| b.id == parent_id) {
        return Err("父盒子不存在".into());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let box_ = LaunchpadBox {
        id: format!("lpbox-{stamp}-{}", cfg.launchpad_boxes.len()),
        title,
        folder: folder.to_string(),
        items: Vec::new(),
        tabs: Vec::new(),
        parent_id: parent_id.to_string(),
    };
    cfg.launchpad_boxes.push(box_.clone());
    save(&cfg)?;
    Ok(json!({ "box": box_ }))
}

/// Add a mapped-folder tab to a box. The first tab seeds the box's current
/// folder so existing single-folder boxes keep it when they gain a second tab.
pub fn add_launchpad_box_tab(id: &str, folder: &str, title: &str) -> Result<Value, String> {
    let folder = folder.trim();
    if folder.is_empty() || !Path::new(folder).exists() {
        return Err("文件夹不存在".into());
    }
    let title = if title.trim().is_empty() {
        display_name(folder)
    } else {
        title.trim().to_string()
    };
    let _guard = write_guard();
    let mut cfg = load();
    let box_ = launchpad_box_find(&mut cfg, id)?;
    if box_.tabs.is_empty() && !box_.folder.is_empty() {
        box_.tabs.push(LaunchpadTab {
            title: display_name(&box_.folder),
            folder: box_.folder.clone(),
        });
    }
    if box_
        .tabs
        .iter()
        .any(|t| t.folder.eq_ignore_ascii_case(folder))
    {
        box_.folder = folder.to_string();
    } else {
        box_.tabs.push(LaunchpadTab {
            title,
            folder: folder.to_string(),
        });
        box_.folder = folder.to_string();
    }
    let out = box_.clone();
    save(&cfg)?;
    Ok(json!({ "box": out }))
}

pub fn remove_launchpad_box_tab(id: &str, folder: &str) -> Result<Value, String> {
    let _guard = write_guard();
    let mut cfg = load();
    let box_ = launchpad_box_find(&mut cfg, id)?;
    if box_.tabs.len() <= 1 {
        return Err("至少保留一个标签页".into());
    }
    box_.tabs.retain(|t| !t.folder.eq_ignore_ascii_case(folder));
    if box_.folder.eq_ignore_ascii_case(folder)
        || !box_.tabs.iter().any(|t| t.folder == box_.folder)
    {
        box_.folder = box_
            .tabs
            .first()
            .map(|t| t.folder.clone())
            .unwrap_or_default();
    }
    let out = box_.clone();
    save(&cfg)?;
    Ok(json!({ "box": out }))
}

/// Add picked apps to a hand-built (folder-less) launchpad box.
pub fn add_launchpad_box_items(id: &str, paths: &[String]) -> Result<Value, String> {
    let candidates: Vec<DockItem> = paths
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && Path::new(p).exists())
        .map(|p| DockItem {
            name: display_name(p),
            path: p.to_string(),
            icon: cached_icon(p),
        })
        .collect();
    let _guard = write_guard();
    let mut cfg = load();
    let box_ = launchpad_box_find(&mut cfg, id)?;
    if !box_.folder.is_empty() {
        return Err("映射盒子跟随文件夹内容，不能单独添加应用".into());
    }
    for item in candidates {
        if box_
            .items
            .iter()
            .any(|i| i.path.eq_ignore_ascii_case(&item.path))
        {
            continue;
        }
        box_.items.push(item);
    }
    let out = box_.clone();
    save(&cfg)?;
    Ok(json!({ "box": out }))
}

pub fn remove_launchpad_box(id: &str) -> Result<Value, String> {
    if id.trim().is_empty() {
        return Err("盒子不存在".into());
    }
    let _guard = write_guard();
    let mut cfg = load();
    let before = cfg.launchpad_boxes.len();
    let mut doomed = vec![id.to_string()];
    loop {
        let mut grew = false;
        for b in &cfg.launchpad_boxes {
            if !doomed.iter().any(|d| d == &b.id) && doomed.iter().any(|d| d == &b.parent_id) {
                doomed.push(b.id.clone());
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    cfg.launchpad_boxes
        .retain(|b| !doomed.iter().any(|d| d == &b.id));
    if cfg.launchpad_boxes.len() == before {
        return Err("盒子不存在".into());
    }
    save(&cfg)?;
    Ok(json!({ "total": cfg.launchpad_boxes.len(), "removed": before - cfg.launchpad_boxes.len() }))
}

pub fn rename_launchpad_box(id: &str, title: &str) -> Result<Value, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("盒子名称不能为空".into());
    }
    let _guard = write_guard();
    let mut cfg = load();
    let box_ = launchpad_box_find(&mut cfg, id)?;
    box_.title = title.to_string();
    let out = box_.clone();
    save(&cfg)?;
    Ok(json!({ "box": out }))
}

pub fn remove_item(index: usize) -> Result<Value, String> {
    let _guard = write_guard();
    let mut cfg = load();
    if index >= cfg.items.len() {
        return Err("索引超出".into());
    }
    let item = cfg.items.remove(index);
    save(&cfg)?;
    Ok(json!({ "removed": item.name, "total": cfg.items.len() }))
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let _guard = write_guard();
    let mut cfg = load();
    cfg.enabled = enabled;
    save(&cfg)
}

/// Decoded BGRA tiles keyed by `(PNG path, size)`. Every dock config reload
/// and every running-window enum used to re-decode each icon with a Lanczos
/// resize; a settings slider drag reloads the config dozens of times a second,
/// so that decode alone made the strip stutter. The PNG behind a path only
/// changes when its exe does, so the decoded tile is worth keeping for the
/// life of the process.
type IconBgraCache = std::sync::Mutex<std::collections::HashMap<(String, i32), Vec<u8>>>;

static ICON_BGRA_CACHE: std::sync::LazyLock<IconBgraCache> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// A decoded-tile cache big enough for any realistic pin/run set; beyond it we
/// drop everything rather than grow without bound across a long session.
const ICON_BGRA_CACHE_MAX: usize = 512;

/// Decode a cached icon PNG into the native dock's BGRA canvas format.
/// Decode a cached icon PNG into BGRA at an arbitrary square size.
pub fn icon_png_bgra_sized(png_path: &str, size: i32) -> Option<Vec<u8>> {
    if let Ok(cache) = ICON_BGRA_CACHE.lock() {
        if let Some(hit) = cache.get(&(png_path.to_string(), size)) {
            return Some(hit.clone());
        }
    }
    let bytes = std::fs::read(png_path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let resized = image::imageops::resize(
        &img,
        size as u32,
        size as u32,
        image::imageops::FilterType::Lanczos3,
    );
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for px in resized.pixels() {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    if let Ok(mut cache) = ICON_BGRA_CACHE.lock() {
        if cache.len() >= ICON_BGRA_CACHE_MAX {
            cache.clear();
        }
        cache.insert((png_path.to_string(), size), out.clone());
    }
    Some(out)
}

pub fn icon_png_bgra(png_path: &str) -> Option<Vec<u8>> {
    icon_png_bgra_sized(png_path, 48)
}

/// Applications discovered from the Start Menu (user + common), for the
/// "add from Start Menu" picker.
pub fn start_menu_apps() -> Vec<Value> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(&appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(progdata) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(&progdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in dirs {
        let mut stack = vec![d];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let ext = p
                    .extension()
                    .map(|x| x.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if ext != "lnk" && ext != "url" {
                    continue;
                }
                let name = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if seen.insert(name.clone()) {
                    out.push(json!({
                        "name": name,
                        "path": p.to_string_lossy(),
                    }));
                }
            }
        }
    }
    // Precompute the lowercase key once per entry: calling `to_lowercase`
    // inside the comparator allocated N log N strings.
    let mut keyed: Vec<(String, Value)> = out
        .into_iter()
        .map(|v| {
            let key = v["name"].as_str().unwrap_or("").to_lowercase();
            (key, v)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.into_iter().map(|(_, v)| v).collect()
}

// ---------------------------------------------------------------------------
// Running windows — the data a real taskbar shows (Cairo/RetroBar approach:
// EnumWindows + per-exe icon cache + focus/close commands).
// ---------------------------------------------------------------------------

/// The cache key is the program's path, and a rebuild keeps the path and swaps
/// the icon, so a cached PNG older than its exe is the previous build's tile.
/// Anything unreadable counts as fresh — re-extracting on a metadata hiccup
/// would throw the cache away on every call.
fn cache_outlives_source(exe: &str, cached: &Path) -> bool {
    let (Ok(src), Ok(dst)) = (std::fs::metadata(exe), std::fs::metadata(cached)) else {
        return true;
    };
    match (src.modified(), dst.modified()) {
        (Ok(s), Ok(c)) => c >= s,
        _ => true,
    }
}

pub fn icon_for_exe(exe: &str) -> String {
    let icon_path = icon_cache_dir().join(format!("{}.png", fnv1a(exe)));
    if Path::new(&icon_path).exists() && cache_outlives_source(exe, &icon_path) {
        return icon_path.to_string_lossy().to_string();
    }
    let bytes = extract_icon_png(exe, false)
        .or_else(|| extract_icon_png("fallback.exe", true))
        .unwrap_or_default();
    if bytes.is_empty() {
        return String::new();
    }
    if std::fs::write(&icon_path, &bytes).is_ok() {
        icon_path.to_string_lossy().to_string()
    } else {
        String::new()
    }
}

/// Ask a window for *its* icon, the way the taskbar does: `WM_GETICON` first,
/// then the class icon, and only then the exe resource. Two apps that ship the
/// same embedded icon but set different runtime icons ("Qoder" and "Qoder CN")
/// were collapsing into identical tiles because the exe was the whole story.
#[cfg(windows)]
fn icon_for_window(hwnd: isize, exe: &str) -> String {
    extern "system" {
        fn GetClassLongPtrW(hwnd: isize, index: i32) -> isize;
    }
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const ICON_SMALL2: usize = 2;
    const GCLP_HICON: i32 = -14;
    const GCLP_HICONSM: i32 = -34;

    fn get_icon(hwnd: isize, which: usize) -> isize {
        extern "system" {
            fn SendMessageTimeoutW(
                hwnd: isize,
                msg: u32,
                wparam: usize,
                lparam: isize,
                flags: u32,
                ms: u32,
                result: *mut usize,
            ) -> isize;
        }
        const WM_GETICON: u32 = 0x007F;
        const SMTO_ABORTIFHUNG: u32 = 0x0002;
        let mut res: usize = 0;
        // 80ms, not the default infinite: a hung window must not stall the
        // whole running-apps poll (three tries each, so <=240ms per app).
        let ok = unsafe {
            SendMessageTimeoutW(hwnd, WM_GETICON, which, 0, SMTO_ABORTIFHUNG, 80, &mut res)
        };
        if ok == 0 {
            0
        } else {
            res as isize
        }
    }

    let mut hicon = [ICON_BIG, ICON_SMALL2, ICON_SMALL]
        .into_iter()
        .map(|w| get_icon(hwnd, w))
        .find(|h| *h != 0)
        .unwrap_or(0);
    if hicon == 0 {
        hicon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
    }
    if hicon == 0 {
        hicon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICONSM) };
    }
    if hicon == 0 {
        return icon_for_exe(exe);
    }

    // Memoised per window: the dock re-polls the running list every couple of
    // seconds, and re-rendering + re-encoding every icon each time is the kind
    // of per-frame shell I/O this file has already been burned by once.
    static MEMO: std::sync::Mutex<Option<std::collections::HashMap<isize, (isize, String)>>> =
        std::sync::Mutex::new(None);
    if let Ok(mut g) = MEMO.lock() {
        let map = g.get_or_insert_with(Default::default);
        if map.len() > 256 {
            map.clear();
        }
        if let Some((h, path)) = map.get(&hwnd) {
            if *h == hicon && Path::new(path).exists() {
                return path.clone();
            }
        }
        if let Some(bytes) = paint_hicon_png(hicon) {
            // Content-addressed: handles are recycled on every launch, so a
            // name derived from the handle (or the exe, which two same-icon
            // apps would fight over) would churn or collide.
            let path = icon_cache_dir().join(format!("w{}.png", fnv1a(&String::from_utf8_lossy(&bytes))));
            if std::fs::write(&path, &bytes).is_ok() {
                let s = path.to_string_lossy().to_string();
                map.insert(hwnd, (hicon, s.clone()));
                return s;
            }
        }
    }
    icon_for_exe(exe)
}

/// A visible top-level window offered to the dock's running list. Plain data
/// on purpose: the native strip consumes it directly, so there is no reason to
/// build (and re-parse) a serde_json::Value per window every few seconds.
#[derive(Clone)]
pub struct RunningApp {
    pub hwnd: isize,
    pub title: String,
    pub icon: String,
    pub exe: String,
}

/// Visible top-level windows (taskbar "running apps" list).
#[cfg(windows)]
pub fn running_apps() -> Vec<RunningApp> {
    type LPARAM = isize;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            cb: Option<unsafe extern "system" fn(isize, LPARAM) -> i32>,
            lp: LPARAM,
        ) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn GetClassNameW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *mut std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    const DWMWA_CLOAKED: u32 = 14;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    struct Ctx {
        self_pid: u32,
        /// Read once per enumeration. Asking per window meant opening and
        /// parsing the whole dock config for every visible window — with the
        /// WinEvent hook flagging several times a second, that was dozens of
        /// file reads a second for a list that changes when the user edits it.
        blocked: Vec<String>,
        out: Vec<RunningApp>,
    }

    unsafe extern "system" fn enum_run(hwnd: isize, lp: LPARAM) -> i32 {
        let ctx = unsafe { &mut *(lp as *mut Ctx) };
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let mut title = [0u16; 256];
        let n = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), 256) };
        if n <= 0 {
            return 1;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        // Skip DWM-cloaked windows (IME/system ghosts like "Windows 输入体验"
        // that report visible but are cloaked by the compositor).
        let mut cloaked: u32 = 0;
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut std::ffi::c_void,
                4,
            )
        } == 0
            && cloaked != 0
        {
            return 1;
        }
        // Known shell/system classes never belong in a taskbar list.
        // `TopLevelWindowForOverflowXamlIsland` is the Win11 "显示隐藏的图标"
        // popup: it is a real top-level, non-tool, titled window owned by
        // explorer, so it passed every test above and turned up as a running
        // app key whenever the tray read had the overflow open.
        let mut cls = [0u16; 64];
        let ncls = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), 64) };
        let cls = String::from_utf16_lossy(&cls[..ncls.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Windows.UI.Core.CoreWindow"
                | "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "TopLevelWindowForOverflowXamlIsland"
                | "NotifyIconOverflowWindow"
        ) {
            return 1;
        }
        // exe path
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 {
            return 1;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
        unsafe { CloseHandle(h) };
        if ok == 0 {
            return 1;
        }
        let exe = String::from_utf16_lossy(&buf[..size as usize]);
        if exe.is_empty() {
            return 1;
        }
        // User-blocked apps (managed in settings) never reach the dock.
        if ctx.blocked.iter().any(|b| b.eq_ignore_ascii_case(&exe)) {
            return 1;
        }
        let t = String::from_utf16_lossy(&title[..n as usize]);
        // Tauri apps often keep the default window title — show the exe name
        // instead so the running list stays meaningful.
        let t = match t.trim() {
            "" | "Tauri App" => Path::new(&exe)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(t),
            _ => t,
        };
        ctx.out.push(RunningApp {
            hwnd,
            title: t,
            icon: icon_for_window(hwnd, &exe),
            exe,
        });
        1
    }

    let mut ctx = Ctx {
        self_pid: std::process::id(),
        blocked: load().blocked,
        out: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_run), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.out
}

#[cfg(not(windows))]
pub fn running_apps() -> Vec<RunningApp> {
    Vec::new()
}

/// Bring a window to the foreground (restore first if minimized).
#[cfg(windows)]
pub fn focus_window(hwnd: isize) -> Result<(), String> {
    extern "system" {
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
        fn GetCurrentThreadId() -> u32;
        fn AttachThreadInput(a: u32, b: u32, attach: i32) -> i32;
    }
    const SW_RESTORE: i32 = 9;
    unsafe {
        let was_iconic = IsIconic(hwnd);
        let restore = if was_iconic != 0 {
            ShowWindow(hwnd, SW_RESTORE)
        } else {
            -1
        };
        crate::blog(&format!(
            "dock: focus pre hwnd={hwnd} iconic={was_iconic} restore={restore} iconic_now={}",
            IsIconic(hwnd)
        ));
        // The dock window never takes focus itself, so this process is a
        // background process and a bare SetForegroundWindow loses the
        // foreground-lock race — the click looked dead. Attaching to the
        // current foreground thread grants the switch.
        let fg = GetForegroundWindow();
        let first = SetForegroundWindow(hwnd);
        if fg != hwnd && GetForegroundWindow() != hwnd && fg != 0 {
            let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let this_thread = GetCurrentThreadId();
            let att = AttachThreadInput(this_thread, fg_thread, 1);
            let second = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(this_thread, fg_thread, 0);
            let now = GetForegroundWindow();
            crate::blog(&format!(
                "dock: focus hwnd={hwnd} fg={fg} set1={first} attach={att} set2={second} now={now} iconic_end={}",
                IsIconic(hwnd)
            ));
        } else {
            crate::blog(&format!(
                "dock: focus hwnd={hwnd} fg={fg} set1={first} direct iconic_end={}",
                IsIconic(hwnd)
            ));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn focus_window(_hwnd: isize) -> Result<(), String> {
    Err("仅 Windows".into())
}

/// Politely close a window (WM_CLOSE → app may prompt to save).
#[cfg(windows)]
pub fn close_window(hwnd: isize) -> Result<(), String> {
    extern "system" {
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    }
    const WM_CLOSE: u32 = 0x0010;
    let ok = unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    if ok == 0 {
        return Err("PostMessage 失败".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn close_window(_hwnd: isize) -> Result<(), String> {
    Err("仅 Windows".into())
}

/// Task-Manager-style "end task": ask the window to close, and if it is still
/// there a moment later kill the process behind it. Hung or dialog-stuck apps
/// are exactly the cases where `close_window` alone does nothing, which is why
/// the dock offers both.
#[cfg(windows)]
pub fn terminate_window(hwnd: isize) -> Result<(), String> {
    extern "system" {
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn IsWindow(hwnd: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn TerminateProcess(process: isize, code: u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const WM_CLOSE: u32 = 0x0010;
    const PROCESS_TERMINATE: u32 = 0x0001;
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        if unsafe { IsWindow(hwnd) } == 0 {
            return;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // Never shoot the shell itself: a mis-tagged window would take the
        // whole desktop down with it.
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if h == 0 {
            crate::blog(&format!("terminate: OpenProcess pid={pid} failed"));
            return;
        }
        unsafe {
            let _ = TerminateProcess(h, 1);
            let _ = CloseHandle(h);
        }
    });
    Ok(())
}

#[cfg(not(windows))]
pub fn terminate_window(_hwnd: isize) -> Result<(), String> {
    Err("仅 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_gc_trims_to_cap_and_keeps_pinned_files() {
        // `target/` instead of %TEMP%: some CI sandboxes deny directory
        // creation under the injected temp root.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("icon-gc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join(format!("f{i}.png")), b"x").unwrap();
        }
        let keep: std::collections::HashSet<String> = ["f0.png".to_string()].into();
        prune_icon_cache_in(&dir, &keep, 2);
        let left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left.len(), 2);
        assert!(left.iter().any(|n| n == "f0.png"));
    }
}
