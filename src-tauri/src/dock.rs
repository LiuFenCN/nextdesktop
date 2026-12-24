//! NextDesktop Dock — a fully self-controlled replacement strip for the Win11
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
    /// User-chosen icon override (absolute path; still image or animated GIF).
    /// Empty = use the auto-extracted `icon`. Serde-defaulted so old configs load.
    pub custom_icon: String,
}

impl Default for DockItem {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            icon: String::new(),
            custom_icon: String::new(),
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
    /// NextDesktop hides the system bar. The dock stays at the edge and comes back
    /// when the pointer goes there. Default on: a strip floating over the
    /// user's maximized editor is what this setting exists to fix.
    pub auto_hide: bool,
    /// How long the band must stay claimed before the strip tucks away (ms).
    /// Was a 500 ms constant, which snapped the strip out from under a pointer
    /// that was only crossing the bottom of the screen.
    pub hide_delay_ms: u64,
    /// How long the pointer has to rest in the bottom edge strip before the
    /// tucked strip comes back (ms). Without it a pointer on its way to the
    /// taskbar yanked the dock up on the first frame it touched the edge.
    pub reveal_delay_ms: u64,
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
            hide_delay_ms: 1200,
            reveal_delay_ms: 350,
        }
    }
}

/// A box tile in the launchpad's grid.
///
/// Folder boxes are the desktop's boxes — the same object, read from
/// `nextdesktop-boxes.json`, shown here in a grid instead of at their wallpaper
/// x/y. Only the launchpad-exclusive kind stays in the dock config: a
/// hand-built tile (`folder` empty, apps picked one by one) or a nested child
/// tile, neither of which has a place on the wallpaper.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchpadTab {
    pub title: String,
    pub folder: String,
    /// Type-family split ("image" / "video" / …). Desktop boxes carry this per
    /// label so one folder can show as several tabs; the launchpad has to
    /// honour it too, or opening the "图片" label would list every file.
    pub filter: String,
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
        .unwrap_or_else(|_| crate::paths::root());
    let _ = std::fs::create_dir_all(&dir);
    let _ = DOCK_PATH.set(dir.join("nextdesktop-dock.json"));
    // Repair a store written before the unique-name rule: two boxes titled
    // "App" existed on disk (2026-11-17), and nothing in the grid can tell them
    // apart. Done on this thread, before the bar is drawn.
    {
        let mut cfg = load();
        if normalize_box_titles(&mut cfg) {
            match save(&cfg) {
                Ok(()) => crate::blog("dock: renamed duplicate box titles"),
                Err(e) => crate::blog(&format!("dock: box title repair failed: {e}")),
            }
        }
    }
    // One PNG per exe/lnk ever seen: without a cap the folder grows forever.
    // Off the startup path, and it never touches icons the user pinned.
    let _ = std::thread::Builder::new()
        .name("dock-icon-gc".into())
        .spawn(prune_icon_cache);
}

/// Cache ceiling; a few hundred apps is far beyond any real pin/run set.
/// Raised from 400: a launchpad box mapped onto a folder (`C:\Users\Public\Desktop\Game`
/// and friends) contributes ~40 paths that are not in any config list, so at
/// 400 the prune evicted them every single start and every box tile had to
/// re-extract — which is what made the grid look like it had no icon cache.
/// A PNG here is ~2-4 KB; 1200 of them is a rounding error on disk.
const ICON_CACHE_MAX_FILES: usize = 1200;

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
        .unwrap_or_else(|| crate::paths::root().join("nextdesktop-dock.json"))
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

/// A block list entry is either an exe path (whole app) or `exe|class`
/// (one window of that app). The second form exists because a desktop-lyric
/// overlay shares its program's exe: blocking the lyric used to take the player
/// itself out of the dock with it.
pub fn entry_matches(entry: &str, exe: &str, cls: &str) -> bool {
    match entry.split_once('|') {
        Some((e, c)) => e.eq_ignore_ascii_case(exe) && c.eq_ignore_ascii_case(cls),
        None => entry.eq_ignore_ascii_case(exe),
    }
}

pub fn entry_is_window(entry: &str) -> bool {
    entry.contains('|')
}

pub fn block_app(exe: &str) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    if !cfg.blocked.iter().any(|b| !entry_is_window(b) && b.eq_ignore_ascii_case(exe)) {
        cfg.blocked.retain(|b| !(entry_is_window(b) && b.split_once('|').map(|(e, _)| e.eq_ignore_ascii_case(exe)).unwrap_or(false)));
        cfg.blocked.push(exe.to_string());
        save(&cfg)?;
    }
    Ok(cfg.blocked.len())
}

/// Block exactly one window of a program (identified by its window class).
pub fn block_window(exe: &str, cls: &str) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    let key = format!("{exe}|{cls}");
    if !cfg.blocked.iter().any(|b| b.eq_ignore_ascii_case(&key)) {
        cfg.blocked.push(key);
        save(&cfg)?;
    }
    Ok(cfg.blocked.len())
}

/// Removes the entry as given; a plain exe also clears every per-window entry of
/// that program, because "解除" on an app should not leave half of it hidden.
/// Removes the entry as given. A plain exe also clears every per-window entry of
/// that program, because "解除" on an app should not leave half of it hidden;
/// a window entry (`exe|class`) removes only itself.
pub fn unblock_app(exe: &str) -> Result<usize, String> {
    let _guard = write_guard();
    let mut cfg = load();
    let window_entry = entry_is_window(exe);
    cfg.blocked.retain(|b| {
        if b.eq_ignore_ascii_case(exe) {
            return false;
        }
        if !window_entry && entry_is_window(b) {
            return !b
                .split_once('|')
                .map(|(e, _)| e.eq_ignore_ascii_case(exe))
                .unwrap_or(false);
        }
        true
    });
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

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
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

    /// Serialises the shell icon lookup. `SHGetFileInfoW` on two dozen `.lnk`
    /// shortcuts at the same time is not thread-safe in practice: with 24
    /// concurrent callers, 23 came back `ret=1 hicon=0` (measured here) —
    /// success with no icon — which is exactly a grid of letter tiles. The
    /// shell call is milliseconds, the PNG encoding below stays parallel.
    static SHELL_ICON_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
        let ok = {
            let _guard = SHELL_ICON_GUARD
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            unsafe {
                SHGetFileInfoW(
                    wpath.as_ptr(),
                    attrs,
                    &mut sfi,
                    std::mem::size_of::<ShFileInfoW>() as u32,
                    flags,
                )
            }
        };
        if ok == 0 || sfi.h_icon == 0 {
            let err = unsafe { GetLastError() };
            crate::blog(&format!(
                "icon: SHGetFileInfo {path} ret={ok} hicon={} err={err}",
                sfi.h_icon
            ));
            return None;
        }
        let png = paint_hicon_png(sfi.h_icon);
        if png.is_none() {
            crate::blog(&format!("icon: paint failed {path}"));
        }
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
            custom_icon: String::new(),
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
            custom_icon: String::new(),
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

// --- Launchpad app folders ------------------------------------------------

/// The launchpad's own box list.
///
/// A launchpad box and a desktop box are the **same kind of object** — the same
/// model (`folder` + `tabs{title,folder,filter}` + `items` + `parentId`), the
/// same title-uniqueness rule, the same create/rename/tab/delete behaviour —
/// and only the placement differs: the launchpad lays them out in a grid, the
/// desktop keeps an x/y on the wallpaper. They are *not* one shared list, though:
/// what you put in the launchpad stays in the launchpad, and the wallpaper's
/// boxes stay on the wallpaper.
pub fn launchpad_boxes() -> Vec<LaunchpadBox> {
    load().launchpad_boxes
}

/// Box titles are unique.
///
/// Measured 2026-11-17: the store held two root boxes both titled "App", one of
/// them with no items and no tabs. Two identical names are indistinguishable
/// in the grid, and the empty twin only reads as a stray glass plate on the
/// desktop. Anything that can set a title goes through here, so a collision
/// becomes "App 2" instead of a duplicate.
pub(crate) fn unique_box_title(taken: &[String], wanted: &str) -> String {
    let base = wanted.trim();
    let base = if base.is_empty() { "新盒子" } else { base };
    if !taken.iter().any(|t| t.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let cand = format!("{base} {n}");
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
        n += 1;
    }
}

fn box_titles(cfg: &DockConfig, skip_id: Option<&str>) -> Vec<String> {
    cfg.launchpad_boxes
        .iter()
        .filter(|b| skip_id.map_or(true, |id| b.id != id))
        .map(|b| b.title.clone())
        .collect()
}

/// Titles the launchpad can collide with.
///
/// A launchpad box and a desktop box are the same kind of object with the same
/// "names are unique" rule, so a box made here must not reuse a title the
/// wallpaper already shows — otherwise the two surfaces read as one duplicated
/// pair even though they are separate lists.
fn all_box_titles(cfg: &DockConfig, skip_id: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = crate::desktop_boxes::load_boxes()
        .boxes
        .iter()
        .filter(|b| skip_id.map_or(true, |id| b.id != id))
        .map(|b| b.title.clone())
        .collect();
    out.extend(box_titles(cfg, skip_id));
    out
}

/// Rename every duplicate title in place. Runs once at startup so a store
/// written before the rule existed is repaired instead of rejected.
///
/// A title that is already distinct is kept verbatim — the duplicate moves to
/// the next free suffix, never the other way round (a store with "App",
/// "App", "App 2" must not turn the survivor into "App 3").
fn normalize_box_titles(cfg: &mut DockConfig) -> bool {
    let all: Vec<String> = cfg.launchpad_boxes.iter().map(|b| b.title.clone()).collect();
    let mut taken: Vec<String> = Vec::new();
    let mut changed = false;
    for b in cfg.launchpad_boxes.iter_mut() {
        let base = b.title.trim();
        let base = if base.is_empty() { "新盒子" } else { base };
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(base)) {
            if b.title != base {
                b.title = base.to_string();
                changed = true;
            }
            taken.push(b.title.clone());
            continue;
        }
        // Duplicate: a suffix that no *existing* title already holds.
        let mut n = 2usize;
        loop {
            let cand = format!("{base} {n}");
            let free = !all.iter().any(|r| r.eq_ignore_ascii_case(&cand))
                && !taken.iter().any(|t| t.eq_ignore_ascii_case(&cand));
            if free {
                b.title = cand;
                changed = true;
                taken.push(b.title.clone());
                break;
            }
            n += 1;
        }
    }
    changed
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
    // A new folder box reuses the box that already maps this folder: two tiles
    // over one folder is the same view twice.
    if !folder.is_empty() {
        if let Some(existing) = cfg
            .launchpad_boxes
            .iter()
            .find(|b| b.folder.eq_ignore_ascii_case(folder))
        {
            return Ok(json!({ "box": existing.clone() }));
        }
    }
    let title = unique_box_title(&all_box_titles(&cfg, None), &title);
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

/// One-way import of the wallpaper's folder boxes into the launchpad, at the
/// user's request. The two lists stay independent afterwards — a tab added here
/// does not touch the wallpaper box, and vice versa — this only seeds the
/// launchpad from what is already on the desktop.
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
                            filter: t
                                .get("filter")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Imported boxes follow the same unique-name rule as hand-made ones: a
        // desktop box titled "桌面" next to an existing one must not create a
        // second "桌面".
        let title = unique_box_title(&all_box_titles(&cfg, None), &title);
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
    let title = unique_box_title(&all_box_titles(&cfg, None), &title);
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
            filter: String::new(),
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
            filter: String::new(),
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
            custom_icon: String::new(),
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
    // Another box already holds this name: stay unique instead of creating a
    // second "App". Desktop boxes count too — the same name on both surfaces
    // reads as a duplicated pair.
    let title = unique_box_title(&all_box_titles(&cfg, Some(id)), title);
    let box_ = launchpad_box_find(&mut cfg, id)?;
    box_.title = title;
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

/// Effective icon source for a pinned item: the user's custom override when it
/// still exists on disk, otherwise the auto-extracted icon.
pub fn item_icon_path(it: &DockItem) -> &str {
    if !it.custom_icon.is_empty() && Path::new(&it.custom_icon).exists() {
        &it.custom_icon
    } else {
        &it.icon
    }
}

/// Resize an RGBA image to a square tile and pack it as the native dock's BGRA.
pub fn image_to_bgra(img: &image::RgbaImage, size: u32) -> Vec<u8> {
    let resized = image::imageops::resize(img, size, size, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for px in resized.pixels() {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    out
}

/// A still custom icon (png/jpg/webp/…) decoded to a 48px BGRA tile.
pub fn custom_icon_tile(path: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(image_to_bgra(&img, 48))
}

/// An animated custom icon (GIF) decoded to 48px BGRA frames + per-frame delays
/// in ms. Returns None for a still image or a single-frame GIF so the caller
/// falls back to `custom_icon_tile`. Delays are floored at 33ms (~30fps) to match
/// the native frame loop and avoid a zero-delay spin.
pub fn custom_icon_anim(path: &str) -> Option<(Vec<Vec<u8>>, Vec<u32>)> {
    use image::AnimationDecoder;
    let bytes = std::fs::read(path).ok()?;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let frames = decoder.into_frames().collect_frames().ok()?;
    if frames.len() < 2 {
        return None;
    }
    let mut tiles = Vec::with_capacity(frames.len());
    let mut delays = Vec::with_capacity(frames.len());
    for f in frames {
        let (num, den) = f.delay().numer_denom_ms();
        let ms = (if den == 0 { 100 } else { num / den }).max(33);
        tiles.push(image_to_bgra(&f.into_buffer(), 48));
        delays.push(ms);
    }
    Some((tiles, delays))
}

/// Point a pinned item at a user-chosen icon (still or animated GIF). An empty
/// `image_src` clears the override. The source is validated by decoding, then
/// copied into the icon cache (GIF kept verbatim so frames survive; stills
/// normalized to a 64px PNG) and persisted on the item.
pub fn set_custom_icon(item_path: &str, image_src: &str) -> Result<(), String> {
    use image::AnimationDecoder;
    let _guard = write_guard();
    let mut cfg = load();
    let item = cfg
        .items
        .iter_mut()
        .find(|i| i.path.eq_ignore_ascii_case(item_path))
        .ok_or_else(|| "未找到该 Dock 项".to_string())?;
    if image_src.trim().is_empty() {
        item.custom_icon = String::new();
        return save(&cfg);
    }
    let src = Path::new(image_src);
    if !src.exists() {
        return Err("图标文件不存在".into());
    }
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let (dest_ext, out_bytes): (&str, Vec<u8>) = if ext == "gif" {
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes.clone()))
            .map_err(|_| "无法解析 GIF".to_string())?;
        let n = dec
            .into_frames()
            .collect_frames()
            .map_err(|_| "无法解析 GIF 帧".to_string())?
            .len();
        if n == 0 {
            return Err("GIF 没有可用帧".into());
        }
        ("gif", bytes)
    } else {
        let img = image::load_from_memory(&bytes)
            .map_err(|_| "无法解析图片".to_string())?
            .to_rgba8();
        let resized = image::imageops::resize(&img, 64, 64, image::imageops::FilterType::Lanczos3);
        let mut cur = std::io::Cursor::new(Vec::new());
        resized
            .write_to(&mut cur, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        ("png", cur.into_inner())
    };
    let dest = icon_cache_dir().join(format!("custom_{}.{}", fnv1a(image_src), dest_ext));
    std::fs::write(&dest, &out_bytes).map_err(|e| e.to_string())?;
    item.custom_icon = dest.to_string_lossy().to_string();
    save(&cfg)
}

/// Extract-and-cache the icon of every Start-Menu shortcut, once per session.
///
/// The launcher resolves icons on demand, and the first keystroke in the search
/// box used to kick off ~200 shell extractions that the user then watched land
/// one by one. Running the same loop in the background at startup means the disk
/// cache is already warm when the grid actually needs it; every later call is a
/// `stat` plus a path, so this costs a few seconds of IO once and nothing after.
pub fn prewarm_start_menu_icons() {
    for app in start_menu_apps() {
        if let Some(path) = app.get("path").and_then(|v| v.as_str()) {
            let _ = icon_for_lnk(path);
        }
    }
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
    let bytes = uwp_logo_png(exe)
        .or_else(|| extract_icon_png(exe, false))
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

/// The tile art a packaged (UWP) app ships, or `None` for anything else.
///
/// A packaged exe carries only the generic frame-host picture, so
/// `SHGetFileInfo` handed every one of them the same grey window. The real logo
/// is a plain PNG the package's `AppxManifest.xml` names
/// (`Square44x44Logo="Assets\AppTiles\StoreAppList.png"`), and that asset folder
/// is readable without elevation.
///
/// The manifest is found by walking up from the exe rather than assuming the
/// `WindowsApps` layout, because system packages install elsewhere — Settings is
/// `C:\Windows\ImmersiveControlPanel` with a lowercase `appxmanifest.xml` beside
/// `Images\logo.png` — while other packages nest their exe several folders below
/// the manifest. Every `Square44x44Logo` entry is tried, since one manifest can
/// describe several apps.
#[cfg(windows)]
fn uwp_logo_png(exe: &str) -> Option<Vec<u8>> {
    const KEY: &str = "Square44x44Logo=\"";
    let (pkg_dir, manifest) = manifest_for(exe)?;
    for (at, _) in manifest.match_indices(KEY) {
        // `match_indices` hands back the pattern itself, so the value starts
        // after it; `ms-resource:` names are a resource lookup instead of a
        // path, and another entry may well name a real file.
        let rel = match manifest[at + KEY.len()..].split('"').next() {
            Some(r) if !r.is_empty() && !r.starts_with("ms-resource:") => r.replace('/', "\\"),
            _ => continue,
        };
        let logo = pkg_dir.join(&rel);
        let (Some(dir), Some(stem)) = (logo.parent(), logo.file_stem()) else {
            continue;
        };
        let base = stem.to_string_lossy().to_string();
        // 64 is what the dock rasterises to; `_altform-unplated` is the bare
        // logo instead of the tile with its background colour.
        let mut names = vec![
            format!("{base}.targetsize-64_altform-unplated.png"),
            format!("{base}.targetsize-64.png"),
            format!("{base}.targetsize-48_altform-unplated.png"),
            format!("{base}.targetsize-48.png"),
            format!("{base}.scale-100.png"),
        ];
        if let Some(n) = logo.file_name() {
            names.push(n.to_string_lossy().to_string());
        }
        for name in &names {
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                if bytes.len() > 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

/// The package manifest that describes this exe, with the directory it was
/// read from (relative asset names resolve against that).
#[cfg(windows)]
fn manifest_for(exe: &str) -> Option<(PathBuf, String)> {
    let dir = package_manifest_dir(exe)?;
    let name = ["AppxManifest.xml", "appxmanifest.xml"]
        .into_iter()
        .find(|n| dir.join(n).exists())?;
    Some((dir.clone(), std::fs::read_to_string(dir.join(name)).ok()?))
}

#[cfg(not(windows))]
fn manifest_for(_exe: &str) -> Option<(PathBuf, String)> {
    None
}

/// Where this exe's package manifest lives, found by walking up from the exe a
/// few levels and checking for the file — no read, so this stays cheap enough
/// to call on every running-apps poll. Both spellings count (system packages
/// ship `appxmanifest.xml`), and the walk stops at `WindowsApps` so an
/// unrelated manifest higher in a normal install tree cannot answer for the
/// wrong program.
#[cfg(windows)]
fn package_manifest_dir(exe: &str) -> Option<PathBuf> {
    let mut dir = Path::new(exe).parent()?;
    for _ in 0..5 {
        if ["AppxManifest.xml", "appxmanifest.xml"]
            .iter()
            .any(|n| dir.join(n).exists())
        {
            return Some(dir.to_path_buf());
        }
        if dir
            .file_name()
            .map(|n| n.eq_ignore_ascii_case("WindowsApps"))
            .unwrap_or(false)
        {
            return None;
        }
        dir = dir.parent()?;
    }
    None
}

#[cfg(not(windows))]
fn package_manifest_dir(_exe: &str) -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
fn uwp_logo_png(_exe: &str) -> Option<Vec<u8>> {
    None
}

/// Whether this exe belongs to a package, i.e. a manifest describes it. Only
/// the file is checked, not read: this runs on every running-apps poll, and
/// `icon_for_exe` does the full parse on a cache miss.
#[cfg(windows)]
fn is_packaged_exe(exe: &str) -> bool {
    package_manifest_dir(exe).is_some()
}

/// Ask a window for *its* icon, the way the taskbar does: `WM_GETICON` first,
/// then the class icon, and only then the exe resource. Two apps that ship the
/// same embedded icon but set different runtime icons ("Qoder" and "Qoder CN")
/// were collapsing into identical tiles because the exe was the whole story.
///
/// Packaged apps are the exception and go straight to the exe: their frame
/// window belongs to `ApplicationFrameHost.exe`, so whatever icon it reports is
/// the host's, and the app's own branding only exists in the package assets.
#[cfg(windows)]
fn icon_for_window(hwnd: isize, exe: &str) -> String {
    if is_packaged_exe(exe) {
        return icon_for_exe(exe);
    }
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

    // Memoised per window: the dock re-polls the running list every couple of
    // seconds, and re-rendering + re-encoding every icon each time is the kind
    // of per-frame shell I/O this file has already been burned by once.
    //
    // The fast path deliberately skips `WM_GETICON`/`GetClassLongPtr` too. Those
    // are cross-process round trips (up to three 80 ms `SendMessageTimeout`
    // attempts per window) and measured 28 ms of every 38 ms running-apps walk
    // on this machine — for an icon that, by construction, only changes when the
    // program itself changes it. A cached entry younger than `ICON_MEMO_TTL`
    // answers without touching the other process at all.
    type IconMemo = std::collections::HashMap<isize, (isize, String, std::time::Instant)>;
    const ICON_MEMO_TTL: std::time::Duration = std::time::Duration::from_secs(12);
    static MEMO: std::sync::Mutex<Option<IconMemo>> = std::sync::Mutex::new(None);
    {
        if let Ok(g) = MEMO.lock() {
            if let Some(map) = g.as_ref() {
                if let Some((_, path, at)) = map.get(&hwnd) {
                    if at.elapsed() < ICON_MEMO_TTL && Path::new(path).exists() {
                        return path.clone();
                    }
                }
            }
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

    if let Ok(mut g) = MEMO.lock() {
        let map = g.get_or_insert_with(Default::default);
        if map.len() > 256 {
            map.clear();
        }
        if let Some(bytes) = paint_hicon_png(hicon) {
            // A phantom window/class HICON rasterises to a transparent tile; do
            // not cache it — drop through to the exe resource icon instead.
            if raster_is_blank(&bytes) {
                return icon_for_exe(exe);
            }
            // Content-addressed: handles are recycled on every launch, so a
            // name derived from the handle (or the exe, which two same-icon
            // apps would fight over) would churn or collide.
            let path = icon_cache_dir().join(format!("w{}.png", fnv1a(&String::from_utf8_lossy(&bytes))));
            if std::fs::write(&path, &bytes).is_ok() {
                let s = path.to_string_lossy().to_string();
                map.insert(hwnd, (hicon, s.clone(), std::time::Instant::now()));
                return s;
            }
        }
    }
    icon_for_exe(exe)
}

/// Whether a rasterised icon carries no visible pixels. A phantom window/class
/// HICON (nonzero handle, but DrawIconEx blits nothing) otherwise lands in the
/// cache as a fully transparent tile; the dock must then fall back to the exe
/// resource icon instead of showing an empty slot.
#[cfg(windows)]
fn raster_is_blank(png: &[u8]) -> bool {
    use image::GenericImageView;
    let Ok(img) = image::load_from_memory(png) else { return true };
    !img.pixels().any(|(_, _, p)| p[3] > 40)
}

/// Pull the first "NN%" out of a shell file-operation dialog title ("已完成 58%").
/// ASCII scan only — the CJK bytes are all >= 0x80 and never match a digit, so
/// slicing at the digit boundaries is always on a char boundary.
#[cfg(windows)]
fn fileop_percent(title: &str) -> Option<u8> {
    let b = title.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let mut j = i;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j < b.len() && b[j] == b'%' {
                if let Ok(v) = title[i..j].parse::<u32>() {
                    return Some(v.min(100) as u8);
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

/// What a shell file-operation dialog is actually doing, so the dock tile can
/// match the action instead of showing one generic bin for everything.
#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FileOpKind {
    Delete,
    Move,
    Copy,
    Other,
}

#[cfg(windows)]
impl FileOpKind {
    fn slug(self) -> &'static str {
        match self {
            FileOpKind::Delete => "del",
            FileOpKind::Move => "move",
            FileOpKind::Copy => "copy",
            FileOpKind::Other => "other",
        }
    }
}

/// Classify an assembled dialog text by its action verb. Chinese first; the
/// English fallback matches whole words so "remove" cannot read as "move".
#[cfg(windows)]
fn classify_op(text: &str) -> FileOpKind {
    let lower = text.to_lowercase();
    // Stem prefix so the gerund forms ("copying"/"moving"/"deleting") match;
    // "remove" does not start with any stem, so it still cannot read as a move.
    // Stems drop the trailing e ("mov"/"delet") because move→moving and
    // delete→deleting drop that e before adding -ing.
    let has = |stem: &str| {
        lower
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|w| w.starts_with(stem))
    };
    if text.contains("删除") || has("delet") {
        FileOpKind::Delete
    } else if text.contains("复制") || has("cop") {
        FileOpKind::Copy
    } else if text.contains("移动") || has("mov") {
        FileOpKind::Move
    } else {
        FileOpKind::Other
    }
}

/// Read every top-level static/control child's text: the action sentence
/// ("正在将 … 移动到 …") lives in a child control, not the dialog title.
#[cfg(windows)]
fn collect_child_text(hwnd: isize) -> String {
    unsafe {
        extern "system" {
            fn GetWindow(hwnd: isize, cmd: u32) -> isize;
            fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        }
        const GW_CHILD: u32 = 5;
        const GW_HWNDNEXT: u32 = 2;
        let mut out = String::new();
        let mut child = GetWindow(hwnd, GW_CHILD);
        while child != 0 {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(child, buf.as_mut_ptr(), 512);
            if n > 0 {
                out.push_str(&String::from_utf16_lossy(&buf[..n as usize]));
                out.push(' ');
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        out
    }
}

#[cfg(windows)]
fn fileop_kind(hwnd: isize, title: &str) -> FileOpKind {
    let mut text = String::from(title);
    text.push_str(&collect_child_text(hwnd));
    classify_op(&text)
}

/// Software-render a file-operation glyph with a progress ring into a 64×64
/// PNG. Pure pixel math, no GDI handles: the dock downscales 64→48 with
/// Lanczos, which smooths the hard edges, so per-pixel anti-aliasing is
/// unnecessary. `pct = None` (title had no percentage yet) draws the faint
/// track only.
#[cfg(windows)]
fn paint_fileop_png(kind: FileOpKind, pct: Option<u8>) -> Vec<u8> {
    use image::{Rgba, RgbaImage};
    const SZ: u32 = 64;
    let mut img = RgbaImage::new(SZ, SZ);
    let (cx, cy) = (31.5f32, 31.5f32);
    let track = [95u8, 99, 104, 90];
    let arc = [52u8, 211, 153, 255];
    let glyph = [218u8, 220, 224, 255];
    let frac = pct.map(|p| p as f32 / 100.0).unwrap_or(0.0);
    let tau = std::f32::consts::TAU;

    let folder = |img: &mut RgbaImage, ox: i32, oy: i32, g: [u8; 4]| {
        // Panel + top-left tab, filled.
        for fx in ox + 2..ox + 30 {
            for fy in oy + 8..oy + 24 {
                img.put_pixel(fx as u32, fy as u32, Rgba(g));
            }
        }
        for fx in ox + 2..ox + 16 {
            for fy in oy + 4..oy + 8 {
                img.put_pixel(fx as u32, fy as u32, Rgba(g));
            }
        }
    };

    match kind {
        FileOpKind::Delete => {
            // Recycle bin: lid, handle, tapered body with two rib slots.
            for y in 0..SZ {
                for x in 0..SZ {
                    let (fx, fy) = (x as f32, y as f32);
                    let lid = fy >= 22.0 && fy <= 26.0 && fx >= 18.0 && fx <= 46.0;
                    let handle = fy >= 17.0 && fy < 22.0 && fx >= 27.0 && fx <= 37.0;
                    let body = if fy < 27.0 || fy > 47.0 {
                        false
                    } else {
                        let hw = 13.0 - 3.0 * ((fy - 27.0) / 20.0);
                        (fx - 32.0).abs() <= hw
                    };
                    let slot = fy >= 30.0
                        && fy <= 44.0
                        && ((fx >= 27.0 && fx <= 29.0) || (fx >= 35.0 && fx <= 37.0));
                    if lid || handle || (body && !slot) {
                        img.put_pixel(x, y, Rgba(glyph));
                    }
                }
            }
        }
        FileOpKind::Move => {
            // Folder on the left, an outgoing right arrow.
            folder(&mut img, 12, 20, glyph);
            // Arrow shaft.
            for fx in 30..44 {
                for fy in 31..36 {
                    img.put_pixel(fx as u32, fy as u32, Rgba(glyph));
                }
            }
            // Arrow head (triangle pointing right).
            for ax in 44..=51 {
                let hh = (((51 - ax) as f32 / 7.0) * 6.0).round() as i32;
                for ay in 33 - hh..=33 + hh {
                    img.put_pixel(ax as u32, ay as u32, Rgba(glyph));
                }
            }
        }
        FileOpKind::Copy => {
            // Two overlapping folders, back one shifted up-right.
            folder(&mut img, 18, 16, glyph);
            folder(&mut img, 12, 22, glyph);
        }
        FileOpKind::Other => {
            folder(&mut img, 16, 18, glyph);
        }
    }

    // Progress ring band, clockwise from 12 o'clock, over the glyph.
    for y in 0..SZ {
        for x in 0..SZ {
            let (fx, fy) = (x as f32, y as f32);
            let (dx, dy) = (fx - cx, fy - cy);
            let r = (dx * dx + dy * dy).sqrt();
            if r >= 26.0 && r <= 31.0 {
                let mut ang = dx.atan2(-dy);
                if ang < 0.0 {
                    ang += tau;
                }
                let on = pct.is_some() && ang <= frac * tau;
                let cov = (r - 26.0).min(31.0 - r).clamp(0.0, 1.0);
                let c = if on { arc } else { track };
                img.put_pixel(x, y, Rgba([c[0], c[1], c[2], (c[3] as f32 * cov) as u8]));
            }
        }
    }

    let mut out = std::io::Cursor::new(Vec::new());
    let _ = img.write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

/// Cached file-operation tile, keyed by action kind and percentage so the ring
/// advances and the glyph matches the dialog as the dock re-polls. Falls back to
/// the program's own icon only if the render or cache write fails.
#[cfg(windows)]
fn fileop_icon(kind: FileOpKind, pct: Option<u8>, exe: &str) -> String {
    let tag = match pct {
        Some(p) => format!("p{p}"),
        None => "ind".to_string(),
    };
    let path = icon_cache_dir().join(format!("op{}_{}.png", kind.slug(), tag));
    if path.exists() {
        return path.to_string_lossy().to_string();
    }
    let bytes = paint_fileop_png(kind, pct);
    if !bytes.is_empty() && std::fs::write(&path, &bytes).is_ok() {
        return path.to_string_lossy().to_string();
    }
    cached_icon(exe)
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
    /// Window class. Two windows of one program (a player and its desktop
    /// lyric overlay) share the exe but not the class, so this is what lets a
    /// block hit one of them instead of the whole app.
    pub cls: String,
}

/// Per-pass accounting for the `NEXDESK_PERF` log: how much of one
/// `running_apps()` walk went into exe resolution and icon lookup.
#[cfg(windows)]
pub(crate) mod enum_perf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub static WALKED: AtomicUsize = AtomicUsize::new(0);
    pub static EXE_US: AtomicUsize = AtomicUsize::new(0);
    pub static EXE_N: AtomicUsize = AtomicUsize::new(0);
    pub static ICON_US: AtomicUsize = AtomicUsize::new(0);
    pub static ICON_N: AtomicUsize = AtomicUsize::new(0);
    pub fn bump(c: &AtomicUsize, us: u128) {
        c.fetch_add(us as usize, Ordering::Relaxed);
    }
}

/// Visible top-level windows (taskbar "running apps" list).
///
/// Four threads want this list at different cadences — the strip itself (dirty
/// flag / 4 s safety net), the minimize watcher (1 Hz), the preview snapshotter
/// (5 s) and the tray panel's "is this app already open" probe. Each used to
/// re-walk every top-level window plus a cross-process `OpenProcess`/`WM_GETICON`
/// per candidate, which measured 38 ms per walk and ~5 % of a core at idle. One
/// shared snapshot with a short TTL collapses those into a single walk, and the
/// mutex is held across the walk so simultaneous callers wait for the result
/// instead of each doing their own.
#[cfg(windows)]
pub fn running_apps() -> Vec<RunningApp> {
    running_apps_ttl(std::time::Duration::from_millis(700))
}

/// Same snapshot, but tolerant of a staler list. Background consumers (the
/// minimize watcher, the preview snapshotter, the tray panel's "already open?"
/// probe) act on a 1 px `IsIconic` difference, not on the exact 300 ms the
/// strip cares about — letting them ride a 3 s snapshot keeps them from being the
/// one that forces a walk every second.
#[cfg(windows)]
pub fn running_apps_loose() -> Vec<RunningApp> {
    running_apps_ttl(std::time::Duration::from_secs(3))
}

#[cfg(windows)]
fn running_apps_ttl(ttl: std::time::Duration) -> Vec<RunningApp> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Option<(std::time::Instant, Vec<RunningApp>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut g = cache.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, list)) = g.as_ref() {
        if at.elapsed() < ttl {
            return list.clone();
        }
    }
    let fresh = running_apps_walk();
    *g = Some((std::time::Instant::now(), fresh.clone()));
    fresh
}

#[cfg(windows)]
fn running_apps_walk() -> Vec<RunningApp> {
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
        fn GetWindowRect(hwnd: isize, rect: *mut RECT) -> i32;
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
    const WS_EX_TRANSPARENT: isize = 0x20;
    const WS_EX_TOPMOST: isize = 0x8;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[repr(C)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    fn exe_of_pid(pid: u32) -> Option<String> {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
        unsafe {
            CloseHandle(h);
        }
        if ok == 0 {
            return None;
        }
        let exe = String::from_utf16_lossy(&buf[..size as usize]);
        if exe.is_empty() {
            None
        } else {
            Some(exe)
        }
    }

    /// The program a UWP window really belongs to.
    ///
    /// Store, Settings and every other packaged app is hosted by
    /// `ApplicationFrameHost.exe`, which owns the frame window the enumerator
    /// sees — so naming the tile by that window's process gave all of them the
    /// host's one generic icon (and pointed "结束任务"/relaunch at the shell's
    /// host instead of the app). The app's own `Windows.UI.Core.CoreWindow` is a
    /// child of the frame and belongs to the app's process, so the first
    /// foreign-pid descendant names the program.
    unsafe fn hosted_uwp_exe(hwnd: isize, frame_pid: u32) -> Option<String> {
        extern "system" {
            fn GetWindow(hwnd: isize, cmd: u32) -> isize;
        }
        const GW_CHILD: u32 = 5;
        const GW_HWNDNEXT: u32 = 2;
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(hwnd);
        // A frame has a handful of children; the cap only keeps a hostile tree
        // from turning the running-apps poll into a crawl.
        for _ in 0..256 {
            let Some(cur) = queue.pop_front() else { break };
            let mut child = unsafe { GetWindow(cur, GW_CHILD) };
            while child != 0 {
                let mut pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(child, &mut pid);
                }
                if pid != 0 && pid != frame_pid {
                    return exe_of_pid(pid);
                }
                queue.push_back(child);
                child = unsafe { GetWindow(child, GW_HWNDNEXT) };
            }
        }
        None
    }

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
        enum_perf::WALKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        // Ownership first: `GetWindowTextW` on a window we do not own is a
        // cross-thread WM_GETTEXT, so it blocks until that thread pumps. Own
        // windows are the worst case — the webview, the boxes and the dock all
        // run on busy threads of this very process — and this walk asked every
        // one of them for a title it then threw away. Measured: a pass over 560
        // windows cost 20-50 ms, of which the windows we filter out here were
        // most of it.
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 || pid == ctx.self_pid {
            return 1;
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        // Click-through overlays (WS_EX_TRANSPARENT) are not switchable app
        // windows: a desktop-lyric layer passes every click to what's beneath
        // it, yet shares its program's exe. Listing it gave lx-music two keys,
        // and "屏蔽此应用" on the lyric then hid the main window too because the
        // block is keyed by exe. Such overlays never belong in the running list.
        if ex & WS_EX_TRANSPARENT != 0 {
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
        let mut title = [0u16; 256];
        let n = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), 256) };
        if n <= 0 {
            return 1;
        }
        // exe path
        let t_exe = std::time::Instant::now();
        let exe = match exe_of_pid(pid) {
            Some(exe) => exe,
            None => return 1,
        };
        let exe = match std::path::Path::new(&exe)
            .file_name()
            .map(|n| n.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
            .unwrap_or(false)
        {
            true => unsafe { hosted_uwp_exe(hwnd, pid) }.unwrap_or(exe),
            false => exe,
        };
        enum_perf::bump(&enum_perf::EXE_US, t_exe.elapsed().as_micros());
        enum_perf::EXE_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Desktop pets and tiny always-on-top overlays are decoration, not
        // switchable apps. Trae CN ships a 64×64 and a 105×105 character window
        // that share the IDE's exe and "Trae CN" title, so size + topmost is the
        // only reliable tell; the real IDE frame (1440×900) is far larger and
        // stays. Tool/click-through overlays are already gone above — this
        // catches the non-tool, non-transparent pet. The on-screen guard keeps
        // a minimized window (rect parked at -32000) from being mistaken for one.
        if ex & WS_EX_TOPMOST != 0 {
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 && rc.left >= 0 && rc.top >= 0 {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w > 0 && h > 0 && w <= 256 && h <= 256 {
                    return 1;
                }
            }
        }
        // User-blocked apps (managed in settings) never reach the dock. An
        // entry may name one window class, so a lyric layer can be hidden while
        // the player window stays.
        if ctx
            .blocked
            .iter()
            .any(|b| entry_matches(b, &exe, &cls))
        {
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
        // Skip DWM-cloaked windows (IME/system ghosts like "Windows 输入体验"
        // that report visible but are cloaked by the compositor).
        //
        // Last of the cheap filters, not the middle: this is a synchronous query
        // to the compositor and measured ~1 ms per window. Asking it for every
        // visible window turned a walk into 150-200 ms; by this point the
        // candidates that survive the class/exe/overlay checks are just the dozen
        // real apps, so it costs single-digit milliseconds.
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
        // The shell file-operation dialog (delete/move/copy) reports a generic
        // icon and a "已完成 NN%" title. Give it an action-specific glyph whose
        // ring tracks that percentage, so the dock matches what is actually
        // happening instead of a clock-like placeholder or one shared bin.
        let t_icon = std::time::Instant::now();
        let (icon, title) = if cls == "OperationStatusWindow" {
            let pct = fileop_percent(&t);
            let kind = fileop_kind(hwnd, &t);
            (fileop_icon(kind, pct, &exe), t)
        } else {
            (icon_for_window(hwnd, &exe), t)
        };
        enum_perf::bump(&enum_perf::ICON_US, t_icon.elapsed().as_micros());
        enum_perf::ICON_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ctx.out.push(RunningApp {
            hwnd,
            title,
            icon,
            exe,
            cls,
        });
        1
    }

    let mut ctx = Ctx {
        self_pid: std::process::id(),
        blocked: load().blocked,
        out: Vec::new(),
    };
    let t_all = std::time::Instant::now();
    unsafe {
        EnumWindows(Some(enum_run), &mut ctx as *mut Ctx as LPARAM);
    }
    if crate::perf_flag() {
        use std::sync::atomic::Ordering as O;
        crate::blog(&format!(
            "[perf] walk: {}ms windows={} exe={}ms(n={}) icon={}ms(n={})",
            t_all.elapsed().as_millis(),
            enum_perf::WALKED.load(O::Relaxed),
            enum_perf::EXE_US.load(O::Relaxed) / 1000,
            enum_perf::EXE_N.load(O::Relaxed),
            enum_perf::ICON_US.load(O::Relaxed) / 1000,
            enum_perf::ICON_N.load(O::Relaxed)
        ));
        enum_perf::WALKED.store(0, O::Relaxed);
        enum_perf::EXE_US.store(0, O::Relaxed);
        enum_perf::EXE_N.store(0, O::Relaxed);
        enum_perf::ICON_US.store(0, O::Relaxed);
        enum_perf::ICON_N.store(0, O::Relaxed);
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
    /// Diagnostic, not a guarantee: launchpad grids read their icons from
    /// mapped folders, and those paths are machine-specific. Run with
    /// `--ignored --nocapture` on a machine that has them.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn probe_folder_icon_extraction() {
        for p in [
            "C:\\Users\\Public\\Desktop\\Work\\Krita.lnk",
            "C:\\Users\\Public\\Desktop\\Work\\Maya 2027.lnk",
            "C:\\Users\\Public\\Desktop\\Work\\Blender.url",
            "C:\\Users\\Public\\Desktop\\Work\\start-openclaw.bat",
        ] {
            let got = super::extract_icon_png(p, false);
            println!("{p} -> {:?}", got.as_ref().map(|v| v.len()));
        }
    }

    /// Same extraction, 24 threads at once — the launchpad fires one invoke per
    /// tile and `icons_for` runs eight, so this is the real shape of the load.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn probe_folder_icon_extraction_parallel() {
        let paths: Vec<String> = [
            "Krita.lnk",
            "Maya 2027.lnk",
            "Blender.url",
            "start-openclaw.bat",
            "LM Studio.lnk",
            "Marvis.lnk",
            "Preview.lnk",
            "Qoder.lnk",
            "electerm.lnk",
            "Cherry Studio.lnk",
            "METATailor.lnk",
            "Bambu Studio.lnk",
        ]
        .iter()
        .flat_map(|n| {
            let a = format!("C:\\Users\\Public\\Desktop\\Work\\{n}");
            let b = format!("C:\\Users\\Public\\Desktop\\Work\\{n}");
            [a, b]
        })
        .collect();
        let paths = std::sync::Arc::new(paths);
        let mut hs = Vec::new();
        for _ in 0..2 {
            let ps = paths.clone();
            hs.push(std::thread::spawn(move || {
                for p in ps.iter() {
                    let got = super::extract_icon_png(p, false);
                    if got.is_none() {
                        println!("MISS {p}");
                    }
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        println!("parallel probe done");
    }

    /// Same extraction, but on a thread that has already joined the MTA — the
    /// state tokio's blocking pool threads can be in. If this returns `None`
    /// while the test above returns bytes, an apartment mismatch is why the
    /// launchpad grid falls back to letter tiles.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn probe_folder_icon_extraction_mta() {
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(reserved: *mut std::ffi::c_void, mode: u32) -> i32;
            fn CoUninitialize();
        }
        std::thread::spawn(|| {
            let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x0) }; // MULTITHREADED
            println!("CoInitializeEx -> {hr:#x}");
            for p in [
                "C:\\Users\\Public\\Desktop\\Work\\Krita.lnk",
                "C:\\Users\\Public\\Desktop\\Work\\Maya 2027.lnk",
                "C:\\Users\\Public\\Desktop\\Work\\Blender.url",
            ] {
                let got = super::extract_icon_png(p, false);
                println!("{p} -> {:?}", got.as_ref().map(|v| v.len()));
            }
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }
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

    #[test]
    fn duplicate_box_titles_get_a_suffix_and_old_stores_are_repaired() {
        // The two "App" roots measured on disk 2026-11-17.
        assert_eq!(unique_box_title(&[], "App"), "App");
        assert_eq!(unique_box_title(&["App".into()], "App"), "App 2");
        assert_eq!(unique_box_title(&["App".into()], "app"), "app 2");
        assert_eq!(
            unique_box_title(&["App".into(), "App 2".into()], "App"),
            "App 3",
            "a suffix that is already taken must be skipped, not reused"
        );
        assert_eq!(
            unique_box_title(&["  ".into()], "   "),
            "新盒子",
            "an empty title still has to be unique"
        );

        let mut cfg = DockConfig::default();
        let mk = |id: &str, title: &str| LaunchpadBox {
            id: id.into(),
            title: title.into(),
            folder: String::new(),
            items: Vec::new(),
            tabs: Vec::new(),
            parent_id: String::new(),
        };
        cfg.launchpad_boxes = vec![
            mk("a", "App"),
            mk("b", "App"),
            mk("c", "Work"),
            mk("d", "App 2"),
        ];
        assert!(normalize_box_titles(&mut cfg));
        let titles: Vec<&str> = cfg.launchpad_boxes.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, ["App", "App 3", "Work", "App 2"]);
        assert!(
            !normalize_box_titles(&mut cfg),
            "a repaired store must be left alone on the next pass"
        );
    }

    #[test]
    #[cfg(windows)]
    fn fileop_percent_reads_title() {
        assert_eq!(fileop_percent("已完成 58%"), Some(58));
        assert_eq!(fileop_percent("已完成 100%"), Some(100));
        assert_eq!(fileop_percent("正在删除"), None);
        assert_eq!(fileop_percent("0%"), Some(0));
        assert_eq!(fileop_percent("已完成 123%"), Some(100));
        assert_eq!(fileop_percent(""), None);
        assert_eq!(fileop_percent("第 3 个项目，共 12 个 45%"), Some(45));
    }

    #[test]
    #[cfg(windows)]
    fn fileop_classifies_action() {
        use FileOpKind::*;
        assert_eq!(classify_op("正在将 2,157 个项目从 rail_apps 移动到 rail_apps"), Move);
        assert_eq!(classify_op("正在将项目复制到 下载"), Copy);
        assert_eq!(classify_op("正在删除 3 个项目"), Delete);
        assert_eq!(classify_op("Copying 12 items"), Copy);
        assert_eq!(classify_op("Moving files"), Move);
        assert_eq!(classify_op("Deleting files"), Delete);
        // "remove" must not be mistaken for the move verb.
        assert_ne!(classify_op("Remove from list"), Move);
        assert_eq!(classify_op("已完成 93%"), Other);
    }

    #[test]
    #[cfg(windows)]
    fn fileop_ring_grows_with_progress() {
        use image::GenericImageView;
        let green = |pct: Option<u8>| -> u32 {
            let bytes = paint_fileop_png(FileOpKind::Delete, pct);
            let img = image::load_from_memory(&bytes).unwrap();
            assert_eq!(img.dimensions(), (64, 64));
            img.pixels()
                .filter(|(_, _, p)| p[1] > 180 && p[0] < 120 && p[2] < 180 && p[3] > 200)
                .count() as u32
        };
        let (g0, g50, g100) = (green(Some(0)), green(Some(50)), green(Some(100)));
        assert!(g50 > g0, "g50={g50} g0={g0}");
        assert!(g100 > g50, "g100={g100} g50={g50}");
        let bytes = paint_fileop_png(FileOpKind::Delete, Some(100));
        let img = image::load_from_memory(&bytes).unwrap();
        let glyph = img
            .pixels()
            .filter(|(_, _, p)| p[0] > 200 && p[1] > 200 && p[2] > 200 && p[3] > 200)
            .count();
        assert!(glyph > 100, "glyph pixels={glyph}");
    }

    #[test]
    #[cfg(windows)]
    fn raster_blank_detects_transparent() {
        fn png_of(img: image::RgbaImage) -> Vec<u8> {
            let dyn_img: image::DynamicImage = img.into();
            let mut cur = std::io::Cursor::new(Vec::new());
            dyn_img
                .write_to(&mut cur, image::ImageFormat::Png)
                .unwrap();
            cur.into_inner()
        }
        let blank = png_of(image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0])));
        assert!(raster_is_blank(&blank));
        let solid = png_of(image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255])));
        assert!(!raster_is_blank(&solid));
    }

    #[test]
    fn image_to_bgra_packs_bgra() {
        // Solid color so the Lanczos3 resize cannot round the channels; the
        // point is the B,G,R,A byte order the native canvas expects.
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 40]));
        let bgra = image_to_bgra(&img, 2);
        assert_eq!(bgra.len(), 2 * 2 * 4);
        for px in bgra.chunks(4) {
            assert_eq!(px, &[30, 20, 10, 40]);
        }
    }

    #[test]
    fn item_icon_path_prefers_existing_custom() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("icon-path-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let custom = dir.join("c.png");
        std::fs::write(&custom, b"x").unwrap();
        let mut it = DockItem {
            name: "n".into(),
            path: "p".into(),
            icon: "default.png".into(),
            custom_icon: String::new(),
        };
        assert_eq!(item_icon_path(&it), "default.png");
        it.custom_icon = custom.to_str().unwrap().to_string();
        assert_eq!(item_icon_path(&it), custom.to_str().unwrap());
        it.custom_icon = dir.join("missing.png").to_str().unwrap().to_string();
        assert_eq!(item_icon_path(&it), "default.png");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_icon_tile_decodes_still_and_anim_rejects_png() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("custom-still-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("still.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 100, 50, 255]))
            .save(&png)
            .unwrap();
        let p = png.to_str().unwrap();
        assert_eq!(custom_icon_tile(p).unwrap().len(), 48 * 48 * 4);
        assert!(custom_icon_anim(p).is_none(), "a PNG is not animated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_icon_anim_decodes_gif_frames_and_delays() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("custom-gif-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gif = dir.join("anim.gif");
        let bytes = {
            let mut cur = std::io::Cursor::new(Vec::new());
            let mut enc = image::codecs::gif::GifEncoder::new(&mut cur);
            let f1 = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            let f2 = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]));
            enc.encode_frame(image::Frame::from_parts(
                f1,
                0,
                0,
                image::Delay::from_numer_denom_ms(100, 1),
            ))
            .unwrap();
            enc.encode_frame(image::Frame::from_parts(
                f2,
                0,
                0,
                image::Delay::from_numer_denom_ms(0, 1),
            ))
            .unwrap();
            // gif::Encoder writes the trailer on Drop — flush before reading.
            drop(enc);
            cur.into_inner()
        };
        std::fs::write(&gif, bytes).unwrap();
        let (tiles, delays) = custom_icon_anim(gif.to_str().unwrap()).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!(delays.len(), 2);
        for t in &tiles {
            assert_eq!(t.len(), 48 * 48 * 4);
        }
        assert_eq!(delays[0], 100);
        assert_eq!(delays[1], 33, "0ms frame floored to ~30fps");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
