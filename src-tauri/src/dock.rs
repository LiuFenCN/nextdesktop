//! NexDesk Dock — a fully self-controlled replacement strip for the Win11
//! taskbar: user-pinned apps, extracted icons, click to launch.
//!
//! Transparency is free here: the dock is OUR window, its background is CSS.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static DOCK_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DockConfig {
    pub enabled: bool,
    pub items: Vec<DockItem>,
    /// Running-app exe paths hidden from the dock (managed in settings).
    pub blocked: Vec<String>,
    pub settings: DockSettings,
}

pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("nexdesk"));
    let _ = std::fs::create_dir_all(&dir);
    let _ = DOCK_PATH.set(dir.join("nexdesk-dock.json"));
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
pub fn save_align_x(align: &str, custom_x: i32) -> Result<(), String> {
    let mut cfg = load();
    if cfg.settings.align == align && cfg.settings.custom_x == custom_x {
        return Ok(());
    }
    cfg.settings.align = align.to_string();
    cfg.settings.custom_x = custom_x;
    save(&cfg)
}

pub fn save(cfg: &DockConfig) -> Result<(), String> {
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(dock_path(), s).map_err(|e| e.to_string())
}

/// Persist a new pinned-item order (matched by name+path identity).
pub fn reorder_items(order: &[(String, String)]) -> Result<usize, String> {
    let mut cfg = load();
    let mut out = Vec::with_capacity(cfg.items.len());
    for (n, p) in order {
        if let Some(pos) = cfg
            .items
            .iter()
            .position(|i| &i.name == n && &i.path == p)
        {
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
    let mut cfg = load();
    if !cfg.blocked.iter().any(|b| b.eq_ignore_ascii_case(exe)) {
        cfg.blocked.push(exe.to_string());
        save(&cfg)?;
    }
    Ok(cfg.blocked.len())
}

pub fn unblock_app(exe: &str) -> Result<usize, String> {
    let mut cfg = load();
    cfg.blocked.retain(|b| !b.eq_ignore_ascii_case(exe));
    save(&cfg)?;
    Ok(cfg.blocked.len())
}

pub fn set_settings(s: DockSettings) -> Result<(), String> {
    let mut cfg = load();
    cfg.settings = s;
    save(&cfg)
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
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BmiHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Bmi {
        bmi_header: BmiHeader,
        bmi_colors: [u32; 1],
    }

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

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn DeleteDC(hdc: *mut std::ffi::c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut std::ffi::c_void,
            bmi: *mut Bmi,
            usage: u32,
            bits: *mut *mut std::ffi::c_void,
            section: isize,
            offset: u32,
        ) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn SelectObject(hdc: *mut std::ffi::c_void, obj: isize) -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetDC(hwnd: isize) -> *mut std::ffi::c_void;
        fn ReleaseDC(hwnd: isize, hdc: *mut std::ffi::c_void) -> i32;
    }

    const SHGFI_ICON: u32 = 0x100;
    const SHGFI_LARGEICON: u32 = 0x0;
    const DI_NORMAL: u32 = 0x3;
    const DIB_RGB_COLORS: u32 = 0;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Extract the large icon for a file (exe/dll/lnk) and encode a 48×48 PNG.
    pub fn extract_icon_png(path: &str, use_attrs: bool) -> Option<Vec<u8>> {
        use image::{Rgba, RgbaImage};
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
            (FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES)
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

        const SZ: i32 = 64;
        let screen_dc = unsafe { GetDC(0) };
        let mem = unsafe { CreateCompatibleDC(screen_dc) };
        if mem.is_null() {
            return None;
        }
        let mut bmi = Bmi {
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
        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = unsafe {
            CreateDIBSection(
                mem,
                &mut bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                0,
                0,
            )
        };
        if bmp == 0 || bits_ptr.is_null() {
            unsafe {
                let _ = DeleteDC(mem);
                let _ = ReleaseDC(0, screen_dc);
                let _ = DestroyIcon(sfi.h_icon);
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
                mem, 0, 0, sfi.h_icon, SZ, SZ, 0, std::ptr::null_mut(), DI_NORMAL,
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
            let _ = DestroyIcon(sfi.h_icon);
        }
        // BGRA → RGBA (top-down).
        let mut img = RgbaImage::new(SZ as u32, SZ as u32);
        for y in 0..SZ as u32 {
            for x in 0..SZ as u32 {
                let i = ((y * SZ as u32 + x) * 4) as usize;
                img.put_pixel(
                    x,
                    y,
                    Rgba([bits[i + 2], bits[i + 1], bits[i], bits[i + 3]]),
                );
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner())
    }
}

#[cfg(windows)]
pub use imp::extract_icon_png;

#[cfg(not(windows))]
pub fn extract_icon_png(_path: &str, _use_attrs: bool) -> Option<Vec<u8>> {
    None
}

/// Add one or more files (exe/lnk) to the dock, extracting icons.
pub fn add_items(paths: &[String]) -> Result<Value, String> {
    let mut cfg = load();
    let mut added = 0usize;
    for p in paths {
        let p = p.trim();
        if p.is_empty() || !Path::new(p).exists() {
            continue;
        }
        if cfg.items.iter().any(|i| i.path == p) {
            continue;
        }
        let name = Path::new(p)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "App".into());
        let icon_path = icon_cache_dir().join(format!("{}.png", fnv1a(p)));
        let icon = if Path::new(&icon_path).exists() {
            icon_path.to_string_lossy().to_string()
        } else {
            let bytes = extract_icon_png(p, false)
                .or_else(|| extract_icon_png("fallback.exe", true))
                .unwrap_or_default();
            if bytes.is_empty() {
                String::new()
            } else {
                std::fs::write(&icon_path, &bytes).map_err(|e| e.to_string())?;
                icon_path.to_string_lossy().to_string()
            }
        };
        cfg.items.push(DockItem {
            name,
            path: p.to_string(),
            icon,
        });
        added += 1;
    }
    save(&cfg)?;
    Ok(json!({ "added": added, "total": cfg.items.len() }))
}

pub fn remove_item(index: usize) -> Result<Value, String> {
    let mut cfg = load();
    if index >= cfg.items.len() {
        return Err("索引超出".into());
    }
    let item = cfg.items.remove(index);
    save(&cfg)?;
    Ok(json!({ "removed": item.name, "total": cfg.items.len() }))
}

pub fn move_item(from: usize, to: usize) -> Result<Value, String> {
    let mut cfg = load();
    if from >= cfg.items.len() || to > cfg.items.len() {
        return Err("索引超出".into());
    }
    let item = cfg.items.remove(from);
    cfg.items.insert(to.min(cfg.items.len()), item);
    save(&cfg)?;
    Ok(json!({ "total": cfg.items.len() }))
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let mut cfg = load();
    cfg.enabled = enabled;
    save(&cfg)
}

/// Contents of a docked folder (first level, limited) for the stack flyout.
pub fn folder_items(path: &str, limit: usize) -> Vec<Value> {
    let d = Path::new(path);
    if !d.is_dir() {
        return Vec::new();
    }
    let mut out: Vec<Value> = Vec::new();
    let Ok(rd) = std::fs::read_dir(d) else {
        return out;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort_by_key(|p| {
        (
            !p.is_dir(),
            p.file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
        )
    });
    for p in entries.into_iter().take(limit) {
        let name = p
            .file_stem()
            .or_else(|| p.file_name())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let is_dir = p.is_dir();
        out.push(json!({
            "name": name,
            "path": p.to_string_lossy(),
            "isDir": is_dir,
            "icon": icon_for_exe(&p.to_string_lossy()),
        }));
    }
    out
}

/// Applications discovered from the Start Menu (user + common), for the
/// "add from Start Menu" picker.
/// Decode a cached icon PNG into the native dock's BGRA canvas format.
/// Decode a cached icon PNG into BGRA at an arbitrary square size.
pub fn icon_png_bgra_sized(png_path: &str, size: i32) -> Option<Vec<u8>> {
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
    Some(out)
}

pub fn icon_png_bgra(png_path: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(png_path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let resized = image::imageops::resize(
        &img,
        48,
        48,
        image::imageops::FilterType::Lanczos3,
    );
    let mut out = Vec::with_capacity(48 * 48 * 4);
    for px in resized.pixels() {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    Some(out)
}

pub fn start_menu_apps() -> Vec<Value> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(&appdata)
            .join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(progdata) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(&progdata)
            .join(r"Microsoft\Windows\Start Menu\Programs"));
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
    out.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
    });
    out
}

// ---------------------------------------------------------------------------
// Live window previews via DWM thumbnails.
// The compositor renders a real, live miniature of a source window directly
// into a rectangle of our dock window — zero copies, zero polling.
// Ported from TheAgencyMGE/aero-dock (MIT).
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DwmThumbnailProps {
    dw_flags: u32,
    rc_destination: [i32; 4], // left, top, right, bottom
    rc_source: [i32; 4],
    opacity: f32,
    f_visible: i32,
    f_source_client_area_only: i32,
}

const DWM_TNP_RECT_DESTINATION: u32 = 0x1;
const DWM_TNP_SOURCE_CLIENT_AREA_ONLY: u32 = 0x2;
const DWM_TNP_VISIBLE: u32 = 0x4;

#[cfg(windows)]
static ACTIVE_THUMBS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// Replace all live previews with the given slots
/// (`{ hwnd, x, y, w, h }`, dock client-area physical px).
#[cfg(windows)]
pub fn show_window_previews(dest_hwnd: isize, slots: &[(isize, i32, i32, i32, i32)]) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmRegisterThumbnail(dst: isize, src: isize, thumb: *mut isize) -> i32;
        fn DwmUnregisterThumbnail(thumb: isize) -> i32;
        fn DwmUpdateThumbnailProperties(
            thumb: isize,
            props: *const DwmThumbnailProps,
        ) -> i32;
    }
    hide_window_previews();
    let mut active = ACTIVE_THUMBS.lock().unwrap();
    for (hwnd, x, y, w, h) in slots {
        let mut thumb: isize = 0;
        if unsafe { DwmRegisterThumbnail(dest_hwnd, *hwnd, &mut thumb) } != 0 || thumb == 0 {
            continue;
        }
        let props = DwmThumbnailProps {
            dw_flags: DWM_TNP_RECT_DESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCE_CLIENT_AREA_ONLY,
            rc_destination: [*x, *y, x + w, y + h],
            rc_source: [0, 0, 0, 0],
            opacity: 1.0,
            f_visible: 1,
            f_source_client_area_only: 0,
        };
        if unsafe { DwmUpdateThumbnailProperties(thumb, &props) } != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(thumb);
            }
            continue;
        }
        active.push(thumb);
    }
}

/// Tear down all live previews.
#[cfg(windows)]
pub fn hide_window_previews() {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmUnregisterThumbnail(thumb: isize) -> i32;
    }
    let mut active = ACTIVE_THUMBS.lock().unwrap();
    for id in active.drain(..) {
        unsafe {
            let _ = DwmUnregisterThumbnail(id);
        }
    }
}

#[cfg(not(windows))]
pub fn show_window_previews(_dest: isize, _slots: &[(isize, i32, i32, i32, i32)]) {}
#[cfg(not(windows))]
pub fn hide_window_previews() {}

/// System acrylic backdrop for our own dock window (the WinUI3-style look:
/// real DWM blur of the wallpaper behind the capsule). Works on our window —
/// what failed before was applying this to explorer's taskbar.
pub fn set_window_backdrop(hwnd: isize, w: i32, h: i32, on: bool) {
    #[repr(C)]
    struct Margins {
        cx_left: i32,
        cx_right: i32,
        cy_top: i32,
        cy_bottom: i32,
    }
    extern "system" {
        fn SetWindowRgn(hwnd: isize, rgn: *mut std::ffi::c_void, redraw: i32) -> i32;
        fn CreateRoundRectRgn(
            x1: i32,
            y1: i32,
            x2: i32,
            y2: i32,
            cw: i32,
            ch: i32,
        ) -> *mut std::ffi::c_void;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const Margins) -> i32;
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_NONE: u32 = 1;
    // TransientWindow = system acrylic (frosted, wallpaper-tinted) — the
    // WinUI3 SystemBackdrop look, drawn by DWM itself.
    const DWMSBT_TRANSIENTWINDOW: u32 = 3;
    // Backdrop windows get an automatic system border line — kill it.
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    unsafe {
        if on {
            let rgn = CreateRoundRectRgn(0, 0, w, h, 44, 44);
            SetWindowRgn(hwnd, rgn, 1);
            let margins = Margins {
                cx_left: -1,
                cx_right: -1,
                cy_top: -1,
                cy_bottom: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            let backdrop = DWMSBT_TRANSIENTWINDOW;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const u32 as *const std::ffi::c_void,
                4,
            );
            let no_border = DWMWA_COLOR_NONE;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &no_border as *const u32 as *const std::ffi::c_void,
                4,
            );
        } else {
            SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
            let none = DWMSBT_NONE;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &none as *const u32 as *const std::ffi::c_void,
                4,
            );
        }
    }
}

/// Resize the dock window (physical px).
#[cfg(windows)]
pub fn set_dock_size(app: &tauri::AppHandle, w: i32, h: i32) {
    use tauri::Manager;
    extern "system" {
        fn GetWindowRect(hwnd: isize, rect: *mut [i32; 4]) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            after: isize,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            flags: u32,
        ) -> i32;
    }
    const SWP_NOACTIVATE: u32 = 0x10;
    const SWP_SHOWWINDOW: u32 = 0x40;
    const HWND_TOPMOST: isize = -1;
    if let Some(win) = app.get_webview_window("dock") {
        if let Some(hwnd) = win.hwnd().ok().map(|v| v.0 as isize) {
            let (pw, work_h) = crate::platform::physical_display_and_work_height();
            let x = (((pw - w) / 2).max(0)) as i32;
            let y = work_h - h - 4;
            // Skip when unchanged: the caller's ResizeObserver fires on every
            // window move, and a SetWindowPos loop here froze the cursor.
            let mut cur = [0i32; 4];
            if unsafe { GetWindowRect(hwnd, &mut cur) } != 0
                && cur[0] == x
                && cur[1] == y
                && cur[2] - cur[0] == w
                && cur[3] - cur[1] == h
            {
                return;
            }
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
}

#[cfg(not(windows))]
pub fn set_dock_size(_app: &tauri::AppHandle, _w: i32, _h: i32) {}

// ---------------------------------------------------------------------------
// Running windows — the data a real taskbar shows (Cairo/RetroBar approach:
// EnumWindows + per-exe icon cache + focus/close commands).
// ---------------------------------------------------------------------------

fn icon_for_exe(exe: &str) -> String {
    let icon_path = icon_cache_dir().join(format!("{}.png", fnv1a(exe)));
    if Path::new(&icon_path).exists() {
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

/// Visible top-level windows (taskbar "running apps" list).
#[cfg(windows)]
pub fn running_apps() -> Vec<Value> {
    use std::os::windows::ffi::OsStringExt as _;

    type HWND = isize;
    type LPARAM = isize;
    type BOOL = i32;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            cb: Option<unsafe extern "system" fn(isize, LPARAM) -> i32>,
            lp: LPARAM,
        ) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn GetClassNameW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn QueryFullProcessImageNameW(
            h: isize,
            flags: u32,
            buf: *mut u16,
            size: *mut u32,
        ) -> i32;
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
        out: Vec<Value>,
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
        let ok = unsafe {
            QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size)
        };
        unsafe { CloseHandle(h) };
        if ok == 0 {
            return 1;
        }
        let exe = String::from_utf16_lossy(&buf[..size as usize]);
        if exe.is_empty() {
            return 1;
        }
        // User-blocked apps (managed in settings) never reach the dock.
        if load()
            .blocked
            .iter()
            .any(|b| b.eq_ignore_ascii_case(&exe))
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
        ctx.out.push(json!({
            "hwnd": hwnd as i64,
            "title": t,
            "minimized": unsafe { IsIconic(hwnd) } != 0,
            "icon": icon_for_exe(&exe),
            "exe": exe,
        }));
        1
    }

    let mut ctx = Ctx {
        self_pid: std::process::id(),
        out: Vec::new(),
    };
    unsafe {
        EnumWindows(
            Some(enum_run),
            &mut ctx as *mut Ctx as LPARAM,
        );
    }
    ctx.out
}

#[cfg(not(windows))]
pub fn running_apps() -> Vec<Value> {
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
    }
    const SW_RESTORE: i32 = 9;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        // Explorer owns foreground rights; a tiny AttachThreadInput dance is
        // the reliable way from a background process.
        let fg = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        if fg != hwnd {
            let _ = SetForegroundWindow(hwnd);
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
/// Taskbar-standard click behavior: focused -> minimize; otherwise ->
/// restore/switch to it.
#[cfg(windows)]
pub fn toggle_window(hwnd: isize) -> Result<(), String> {
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn ShowWindowAsync(hwnd: isize, cmd: i32) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetCurrentThreadId() -> u32;
        fn AttachThreadInput(this_tid: u32, other_tid: u32, attach: i32) -> i32;
    }
    const SW_MINIMIZE: i32 = 6;
    const SW_RESTORE: i32 = 9;
    unsafe {
        if GetForegroundWindow() == hwnd {
            // Already focused -> minimize. Async so a hung target can't
            // block our dock thread.
            ShowWindowAsync(hwnd, SW_MINIMIZE);
            return Ok(());
        }
        // Foreground-lock bypass via input-queue attachment (the standard
        // taskbar technique). No synthetic keys — those triggered the
        // menu-bar/Alt UI.
        let fg = GetForegroundWindow();
        let mut fg_pid = 0u32;
        let fg_thread = if fg != 0 {
            GetWindowThreadProcessId(fg, &mut fg_pid)
        } else {
            0
        };
        let this_thread = GetCurrentThreadId();
        let mut tgt_pid = 0u32;
        let tgt_thread = GetWindowThreadProcessId(hwnd, &mut tgt_pid);
        if fg_thread != 0 && fg_thread != this_thread {
            AttachThreadInput(this_thread, fg_thread, 1);
        }
        if tgt_thread != 0 && tgt_thread != this_thread && tgt_thread != fg_thread {
            AttachThreadInput(this_thread, tgt_thread, 1);
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        if tgt_thread != 0 && tgt_thread != this_thread && tgt_thread != fg_thread {
            AttachThreadInput(this_thread, tgt_thread, 0);
        }
        if fg_thread != 0 && fg_thread != this_thread {
            AttachThreadInput(this_thread, fg_thread, 0);
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn toggle_window(_hwnd: isize) -> Result<(), String> {
    Err("仅 Windows".into())
}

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

/// Battery / AC status for the dock system area.
#[cfg(windows)]
pub fn battery_status() -> Value {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        reserved: u8,
        battery_seconds: u32,
        full_seconds: u32,
    }
    extern "system" {
        fn GetSystemPowerStatus(sps: *mut SystemPowerStatus) -> i32;
    }
    let mut sps = SystemPowerStatus {
        ac_line: 0,
        battery_flag: 0,
        battery_percent: 0,
        reserved: 0,
        battery_seconds: 0,
        full_seconds: 0,
    };
    if unsafe { GetSystemPowerStatus(&mut sps) } == 0 {
        return json!({ "available": false });
    }
    json!({
        "available": sps.battery_flag != 128,
        "percent": sps.battery_percent,
        "ac": sps.ac_line == 1,
    })
}

#[cfg(not(windows))]
pub fn battery_status() -> Value {
    json!({ "available": false })
}
