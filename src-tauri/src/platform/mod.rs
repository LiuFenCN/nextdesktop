#[cfg(windows)]
mod rain_native;
#[cfg(windows)]
mod wallpaper_fx;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub mod monitors;

#[cfg(windows)]
mod display_watch;

mod boxes_layer;

pub mod suspend;

use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::AppState;

#[cfg(windows)]
pub use rain_native::{describe_desktop, RainOverlay, RainParams, RainPreset};
#[cfg(windows)]
pub use wallpaper_fx::WallpaperCompositor;
#[cfg(windows)]
pub use windows::set_system_wallpaper;
#[cfg(windows)]
pub use windows::weather_occluders_debug;
#[cfg(windows)]
pub use windows::{
    current_wallpaper_path, pid_alive, power_status, raise_taskbar, set_wallpaper_viewport,
    taskbar_accent_set, taskbar_autohide_set, wallpaper_rect_debug,
};
/// Non-Windows has no foreign-process probe, so a leftover run marker is
/// always treated as a dirty exit — the restore steps are no-ops there.
#[cfg(not(windows))]
pub fn pid_alive(_pid: u32) -> bool {
    false
}
/// `(has_battery, percent, on_ac)` — no battery on any other platform.
#[cfg(not(windows))]
pub fn power_status() -> (bool, u8, bool) {
    (false, 0, true)
}
pub use boxes_layer::{is_enabled, notify_cursor_moved, set_enabled, set_override, set_rects, start, HitRect};
#[cfg(windows)]
pub use display_watch::start as start_display_watch;

pub fn apply_wallpaper_fill(fill: &str) {
    #[cfg(windows)]
    {
        windows::apply_wallpaper_fill(fill);
    }
    #[cfg(not(windows))]
    {
        let _ = fill;
    }
}

#[derive(Default)]
pub struct SpikeState {
    pub attached: bool,
    pub parent_kind: String,
    pub message: String,
    pub wallpaper_hwnd: Option<isize>,
    pub fx_hwnd: Option<isize>,
    /// true = image applied via SPI system wallpaper (icons visible)
    pub system_wallpaper: bool,
}

pub fn platform_name() -> String {
    if cfg!(windows) {
        "windows".into()
    } else if cfg!(target_os = "linux") {
        "linux".into()
    } else if cfg!(target_os = "macos") {
        "macos".into()
    } else {
        "unknown".into()
    }
}

/// Best-effort disk cleanup of generated wallpaper bitmaps.
pub fn cleanup_temp_wallpapers() {
    #[cfg(windows)]
    {
        windows::cleanup_temp_wallpapers();
    }
    #[cfg(not(windows))]
    {
        let t = std::env::temp_dir();
        if let Ok(rd) = std::fs::read_dir(&t) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("nexdesk_") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Events pushed to the main window for icon/panel toggles.
pub fn emit_desktop_icons_event(hidden: bool) {
    if let Some(app) = current_app() {
        let _ = app.emit(
            "desktop://icons",
            serde_json::json!({ "hidden": hidden }),
        );
    }
}

pub fn emit_show_panel_event() {
    if let Some(app) = current_app() {
        let _ = app.emit("panel://show", serde_json::json!({}));
    }
}

pub(crate) fn current_app() -> Option<tauri::AppHandle> {
    // stored in a OnceLock during setup
    APP_HANDLE.lock().ok().and_then(|g| g.clone())
}

static APP_HANDLE: std::sync::Mutex<Option<tauri::AppHandle>> = std::sync::Mutex::new(None);

pub fn store_app_handle(app: &AppHandle) {
    if let Ok(mut g) = APP_HANDLE.lock() {
        *g = Some(app.clone());
    }
}

fn window_hwnd(window: &WebviewWindow) -> Option<isize> {
    #[cfg(windows)]
    {
        window.hwnd().ok().map(|h| h.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

pub fn attach_desktop(app: &AppHandle, state: &State<'_, AppState>) {
    #[cfg(windows)]
    {
        windows::attach_desktop(app, state);
    }
    #[cfg(not(windows))]
    {
        let wallpaper = app.get_webview_window("wallpaper");
        let fx = app.get_webview_window("fx");
        let mut spike = state.spike.lock().unwrap();
        spike.wallpaper_hwnd = wallpaper.as_ref().and_then(window_hwnd);
        spike.fx_hwnd = fx.as_ref().and_then(window_hwnd);
        spike.attached = true;
        spike.parent_kind = "toplevel".into();
        spike.message = "非 Windows：普通窗口显示".into();
        let _ = wallpaper.map(|w| w.show());
        let _ = fx.map(|w| w.show());
    }
}

pub fn detach_desktop(app: &AppHandle, state: &State<'_, AppState>) {
    #[cfg(windows)]
    {
        windows::detach_desktop(app, state);
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        let mut spike = state.spike.lock().unwrap();
        spike.attached = false;
        spike.parent_kind = "none".into();
        spike.message = "detached".into();
    }
}

pub fn show_surface_windows(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::show_surface_windows(app, state)
    }
    #[cfg(not(windows))]
    {
        if let Some(w) = app.get_webview_window("wallpaper") {
            w.show().map_err(|e| e.to_string())?;
        }
        if let Some(w) = app.get_webview_window("fx") {
            let _ = w.set_ignore_cursor_events(true);
            w.show().map_err(|e| e.to_string())?;
        }
        let _ = state;
        Ok(())
    }
}

pub fn bring_main_to_front(app: &AppHandle) {
    #[cfg(windows)]
    {
        windows::bring_main_to_front(app);
    }
    #[cfg(not(windows))]
    {
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.unminimize();
            let _ = main.show();
            let _ = main.set_focus();
        }
    }
}

pub fn hide_surface_windows(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::hide_surface_windows(app, state)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        if let Some(w) = app.get_webview_window("wallpaper") {
            w.hide().map_err(|e| e.to_string())?;
        }
        if let Some(w) = app.get_webview_window("fx") {
            let _ = w.hide();
        }
        Ok(())
    }
}

/// Apply local image as OS system wallpaper (keeps desktop icons visible)
/// and start the native WorkerW rain overlay so rain shows on the wallpaper
/// without covering desktop icons.
pub fn apply_image_as_system_wallpaper(
    app: &AppHandle,
    state: &State<'_, AppState>,
    path: &str,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::apply_image_as_system_wallpaper(app, state, path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        show_surface_windows(app, state)?;
        Ok("非 Windows：仍用引擎壁纸窗口".into())
    }
}

pub fn show_engine_wallpaper(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::show_engine_wallpaper(app, state)
    }
    #[cfg(not(windows))]
    {
        {
            let mut spike = state.spike.lock().unwrap();
            spike.system_wallpaper = false;
        }
        show_surface_windows(app, state)
    }
}

/// Weather layer independent from wallpaper (see ADR-002).
/// WebView canvas overlay — never composited into the wallpaper bitmap.
pub fn weather_layer_start(
    app: &AppHandle,
    state: &State<'_, AppState>,
    res_key: &str,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::weather_layer_start(app, state, res_key)
    }
    #[cfg(not(windows))]
    {
        if let Some(w) = app.get_webview_window("fx") {
            let _ = w.set_always_on_top(true);
            let _ = w.set_ignore_cursor_events(true);
            let _ = w.show();
        }
        let _ = (state, res_key);
        Ok("weather webview shown".into())
    }
}

pub fn weather_layer_stop(app: &AppHandle, state: &State<'_, AppState>) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::weather_layer_stop(app, state)
    }
    #[cfg(not(windows))]
    {
        if let Some(w) = app.get_webview_window("fx") {
            let _ = w.hide();
        }
        let _ = state;
        Ok("weather webview hidden".into())
    }
}

/// Window/icon/taskbar rects for immersive rain edges.
pub fn weather_occluders() -> (serde_json::Value, i64) {
    #[cfg(windows)]
    {
        let (rects, taskbar_h) = windows::weather_occluders();
        (serde_json::Value::Array(rects), taskbar_h)
    }
    #[cfg(not(windows))]
    {
        (serde_json::Value::Array(vec![]), 48)
    }
}

pub fn rain_debug_toplevel(state: &State<'_, AppState>) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::rain_debug_toplevel(state)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err("仅 Windows 支持原生雨层".into())
    }
}

pub fn rain_desktop_remount(state: &State<'_, AppState>) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::rain_desktop_remount(state)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err("仅 Windows 支持原生雨层".into())
    }
}

/// Lazily create a surface window (avoids starting 5 WebViews at launch).
pub fn ensure_window(
    app: &AppHandle,
    label: &str,
    url: &str,
    w: f64,
    h: f64,
    transparent: bool,
    always_on_top: bool,
    always_on_bottom: bool,
) -> Result<(), String> {
    if app.get_webview_window(label).is_some() {
        return Ok(());
    }
    let title = match label {
        "wallpaper" => "NexDesk Wallpaper",
        "panel" => "NexDesk Panel",
        "start" => "NexDesk Start",
        _ => "NexDesk",
    };
    let mut b = tauri::webview::WebviewWindowBuilder::new(
        app,
        label,
        tauri::WebviewUrl::App(url.into()),
    )
    .title(title)
    .inner_size(w, h)
    .decorations(false)
    .resizable(true)
    .skip_taskbar(true)
    .visible(true)
    .transparent(transparent);
    if always_on_top {
        b = b.always_on_top(true);
    }
    if always_on_bottom {
        b = b.always_on_bottom(true);
    }
    b.build().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn ensure_panel(app: &AppHandle) -> Result<(), String> {
    ensure_window(app, "panel", "panel.html", 520.0, 640.0, true, true, false)
}

/// Toggle the start-menu box window (dock start button).
/// Create the start-menu window once at startup (main thread, controlled
/// state). Runtime webview creation from other threads intermittently
/// deadlocked the whole app.
pub fn prewarm_start_menu(app: &AppHandle) {
    let _ = ensure_window(
        app,
        "start",
        "start.html",
        1200.0,
        880.0,
        true,
        true,
        false,
    );
    if let Some(w) = app.get_webview_window("start") {
        let _ = w.hide();
        // No DWM system backdrop here: on this machine it renders as a flat
        // opaque grey (dock-era finding). The start page draws its own
        // translucent liquid-glass layer over a truly transparent window.
        #[cfg(windows)]
        {
            if let Ok(h) = w.hwnd() {
                *START_HWND.lock().unwrap_or_else(|e| e.into_inner()) = Some(h.0 as isize);
            }
        }
    }
    #[cfg(windows)]
    start_focus_guard();
}

#[cfg(windows)]
static START_HWND: std::sync::Mutex<Option<isize>> = std::sync::Mutex::new(None);
#[cfg(windows)]
static START_EVER_FOCUSED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
use std::sync::atomic::Ordering as AtomicOrdering;

/// Real foreground steal: attach to the current foreground thread so
/// Windows grants the switch (a bare SetForegroundWindow loses the
/// foreground-lock race from a background process).
#[cfg(windows)]
fn force_focus(hwnd: isize) {
    extern "system" {
        fn SetForegroundWindow(h: isize) -> i32;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
        fn GetCurrentThreadId() -> u32;
        fn AttachThreadInput(a: u32, b: u32, attach: i32) -> i32;
        fn ShowWindow(h: isize, cmd: i32) -> i32;
    }
    unsafe {
        ShowWindow(hwnd, 5); // SW_SHOW
        let fg = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        if fg != hwnd && fg != 0 {
            let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let this_thread = GetCurrentThreadId();
            let _ = AttachThreadInput(this_thread, fg_thread, 1);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(this_thread, fg_thread, 0);
        }
    }
}
#[cfg(windows)]
static START_SHOWN_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
#[cfg(windows)]
static START_AUTOHIDE_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);
/// Set while the start menu is on screen — the guard only needs tight
/// polling while it can actually lose focus. Not cfg-gated: the toggle path
/// that maintains it compiles on every platform.
static START_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Auto-close the start menu when focus moves elsewhere (click on desktop /
/// any app / dock). Runs as a plain Win32 poller — no Tauri event-loop
/// re-entrancy. The shown-at / autohidden-at stamps resolve the toggle
/// race: clicking the dock's start button steals focus first, and without
/// the stamps the guard-hide + toggle-show would immediately reopen it.
#[cfg(windows)]
fn start_focus_guard() {
    use std::time::{Duration, Instant};
    extern "system" {
        fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
        fn IsWindowVisible(h: isize) -> i32;
        fn ShowWindow(h: isize, cmd: i32) -> i32;
        fn GetForegroundWindow() -> isize;
    }
    // Spawn only once.
    static SPAWNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if SPAWNED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("nexdesk-start-guard".into())
        .spawn(move || {
            let title: Vec<u16> = "NexDesk Start\0".encode_utf16().collect();
            loop {
                // FindWindowW walks every top-level window, so only do it at
                // auto-hide granularity while the menu is actually up; closed,
                // a slow tick is enough (nothing can be lost in between).
                let tick = if START_OPEN.load(AtomicOrdering::SeqCst) {
                    Duration::from_millis(150)
                } else {
                    Duration::from_millis(2000)
                };
                std::thread::sleep(tick);
                let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
                if hwnd == 0 {
                    continue;
                }
                let visible = unsafe { IsWindowVisible(hwnd) } != 0;
                if !visible {
                    START_OPEN.store(false, AtomicOrdering::SeqCst);
                    continue;
                }
                let fg = unsafe { GetForegroundWindow() };
                if fg == hwnd {
                    START_EVER_FOCUSED.store(true, AtomicOrdering::SeqCst);
                    continue;
                }
                let shown_for = START_SHOWN_AT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .map(|t| t.elapsed())
                    .unwrap_or(Duration::from_secs(10));
                // Give the menu time to take focus right after being shown.
                if shown_for < Duration::from_millis(700) {
                    continue;
                }
                // Only auto-hide once the menu HAS been focused (a plain
                // click-away). If focus never landed — foreground steal lost
                // — treat 3s as a failed open and hide so the next click can
                // retry cleanly.
                if !START_EVER_FOCUSED.load(AtomicOrdering::SeqCst) {
                    if shown_for < Duration::from_secs(3) {
                        continue;
                    }
                    unsafe {
                        ShowWindow(hwnd, 0);
                    }
                    START_OPEN.store(false, AtomicOrdering::SeqCst);
                    let _ = crate::platform::START_AUTOHIDE_AT
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(Instant::now());
                    START_EVER_FOCUSED.store(false, AtomicOrdering::SeqCst);
                    crate::blog("start menu: focus never landed, hid after 3s");
                    continue;
                }
                unsafe {
                    ShowWindow(hwnd, 0);
                }
                START_OPEN.store(false, AtomicOrdering::SeqCst);
                START_EVER_FOCUSED.store(false, AtomicOrdering::SeqCst);
                let _ = crate::platform::START_AUTOHIDE_AT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(Instant::now());
                crate::blog("start menu: auto-hidden (focus lost)");
            }
        });
}

pub fn toggle_start_menu() {
    // Window/webview creation must happen on the main thread; doing it on
    // the dock thread deadlocked the whole app (NexDesk 未响应).
    if let Some(app) = current_app() {
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || toggle_start_menu_on_main(&app2));
    }
}

fn toggle_start_menu_on_main(app: &tauri::AppHandle) {
    #[cfg(windows)]
    {
        // If the focus guard just auto-hid the menu (click landed on the
        // dock start button and stole focus), treat this click as "close".
        let autohidden = START_AUTOHIDE_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|t| t.elapsed())
            .unwrap_or(std::time::Duration::from_secs(10));
        if autohidden < std::time::Duration::from_millis(450) {
            return;
        }
    }
    let Some(w) = app.get_webview_window("start") else {
        crate::blog("start menu: window missing (prewarm skipped)");
        return;
    };
    if w.is_visible().unwrap_or(false) {
        START_OPEN.store(false, AtomicOrdering::SeqCst);
        let _ = w.hide();
        return;
    }
    START_OPEN.store(true, AtomicOrdering::SeqCst);
    let _ = w.show();
    let _ = w.set_focus();
    #[cfg(windows)]
    {
        START_EVER_FOCUSED.store(false, AtomicOrdering::SeqCst);
        let _ = START_SHOWN_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::time::Instant::now());
        // Position via raw Win32 — tauri window calls inside a
        // run_on_main_thread closure re-enter the event loop and deadlock it.
        let Ok(hwnd) = w.hwnd() else { return };
        position_above_dock_raw(hwnd.0 as isize);
        // Tauri's set_focus loses the foreground-lock race from the dock
        // click; do the AttachThreadInput dance for a guaranteed focus.
        force_focus(hwnd.0 as isize);
    }
    let _ = app.emit_to("start", "nexdesk://start-refresh", ());
}

/// Center a popup horizontally over the dock, bottom edge 8px above the
/// dock's top — pure Win32, no event-loop re-entrancy.
#[cfg(windows)]
fn position_above_dock_raw(start_hwnd: isize) {
    #[repr(C)]
    struct RectW {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    extern "system" {
        fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
        fn GetWindowRect(h: isize, r: *mut RectW) -> i32;
        fn SetWindowPos(
            h: isize,
            after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }
    let cls: Vec<u16> = "NexDeskDockNative"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let dock = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
    if dock == 0 {
        return;
    }
    let mut mrc = RectW { l: 0, t: 0, r: 0, b: 0 };
    let mut drc = RectW { l: 0, t: 0, r: 0, b: 0 };
    unsafe {
        GetWindowRect(start_hwnd, &mut mrc);
        GetWindowRect(dock, &mut drc);
    }
    let menu_w = mrc.r - mrc.l;
    let menu_h = mrc.b - mrc.t;
    let x = drc.l + ((drc.r - drc.l) - menu_w) / 2;
    let y = drc.t - menu_h - 8;
    unsafe {
        SetWindowPos(start_hwnd, 0, x, y, 0, 0, 0x0001 | 0x0004 | 0x0010);
    }
}

/// Win11 system acrylic backdrop behind the start menu (real blur of
/// whatever is on screen behind the window).
#[cfg(windows)]
fn apply_window_acrylic(w: &tauri::WebviewWindow) {
    let Some(hwnd) = w.hwnd().ok().map(|h| h.0 as isize) else {
        return;
    };
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_TRANSIENTWINDOW: u32 = 3; // acrylic
    let backdrop: u32 = DWMSBT_TRANSIENTWINDOW;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

/// Center a popup horizontally over the dock, bottom edge 8px above it.
#[cfg(windows)]
fn position_above_dock(w: &tauri::WebviewWindow) {
    #[repr(C)]
    struct RectW {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    extern "system" {
        fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
        fn GetWindowRect(h: isize, r: *mut RectW) -> i32;
    }
    let cls: Vec<u16> = "NexDeskDockNative"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
    if hwnd == 0 {
        return;
    }
    let mut r = RectW { l: 0, t: 0, r: 0, b: 0 };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return;
    }
    // outer_size is fresh here: the caller settles 140ms after set_size.
    let (sw, sh) = match w.outer_size() {
        Ok(s) => (s.width as i32, s.height as i32),
        Err(_) => return,
    };
    let x = r.l + ((r.r - r.l) - sw) / 2;
    let y = r.t - sh - 8;
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

#[cfg(not(windows))]
fn position_above_dock(_w: &tauri::WebviewWindow) {}

#[cfg(not(windows))]
fn dock_rect() -> Option<()> {
    None
}

#[cfg(not(windows))]
fn fit_start_window(_w: &tauri::WebviewWindow, _d: &Option<()>) -> (f64, f64) {
    (1200.0, 880.0)
}

#[cfg(not(windows))]
fn place_start_window(_w: &tauri::WebviewWindow, _d: &Option<()>, _lw: f64, _lh: f64) {}

/// Bring the settings UI to the front (dock context menu): the main
/// window hosts the real settings cards.
pub fn open_settings_panel() {
    if let Some(app) = current_app() {
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = app2.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
}

/// Bottom-most engine surface: wallpaper + FX canvas + the interactive boxes.
pub fn ensure_wallpaper(app: &AppHandle) -> Result<(), String> {
    ensure_window(app, "wallpaper", "wallpaper.html", 1280.0, 720.0, true, false, true)
}
