#[cfg(windows)]
mod media;
#[cfg(windows)]
mod rain_native;
#[cfg(windows)]
mod wallpaper_fx;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod peripheral;
#[cfg(windows)]
mod taskbar_patch;
#[cfg(windows)]
mod bt;

#[cfg(windows)]
pub mod monitors;

#[cfg(windows)]
mod display_watch;

/// Shell-tray status probes (master volume / mute, network link kind). Raw
/// FFI, Windows-only — see the module docs for why.
#[cfg(windows)]
pub mod tray_probe;

mod boxes_layer;

pub mod suspend;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;

#[cfg(windows)]
pub use rain_native::{RainOverlay, RainParams, RainPreset};
#[cfg(windows)]
pub use wallpaper_fx::WallpaperCompositor;
#[cfg(windows)]
pub use windows::set_system_wallpaper;
#[cfg(windows)]
pub use windows::set_system_wallpaper_blocking;
#[cfg(windows)]
pub use windows::weather_occluders_debug;
#[cfg(windows)]
pub use windows::windows_default_wallpaper;
#[cfg(windows)]
pub use windows::{
    current_wallpaper_path, pid_alive, power_status, raise_taskbar, set_app_user_model_id,
    set_wallpaper_viewport, taskbar_accent_set, taskbar_autohide_set,
};
#[cfg(windows)]
pub use windows::{
    adopt_active, adopt_into_desktop, adopt_requested, allow_activate, find_defview,
    hide_from_taskbar, is_adopted, make_desktop_item, make_webview_transparent, set_adopt_active,
    set_noactivate, drag_by_cursor, resize_by_cursor, unadopt_from_desktop,
};
/// Non-Windows has no foreign-process probe, so a leftover run marker is
/// always treated as a dirty exit — the restore steps are no-ops there.
#[cfg(not(windows))]
pub fn pid_alive(_pid: u32) -> bool {
    false
}
/// There is no Explorer desktop outside Windows, so the surface is never
/// parented into it and the icon-layer hack must not be skipped.
#[cfg(not(windows))]
pub fn adopt_active() -> bool {
    false
}
/// `(has_battery, percent, on_ac)` — no battery on any other platform.
#[cfg(not(windows))]
pub fn power_status() -> (bool, u8, bool) {
    (false, 0, true)
}

/// Is this a Remote Desktop session?
///
/// An animated full-screen layer is the worst possible thing to run over RDP:
/// every frame is captured, encoded and shipped down the wire for a desktop the
/// client is probably not even looking at. The weather layer parks while this
/// is true (same as "covered by windows"), and resumes on the next local frame.
#[cfg(windows)]
pub fn session_is_remote() -> bool {
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    const SM_REMOTESESSION: i32 = 0x1000;
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}
#[cfg(not(windows))]
pub fn session_is_remote() -> bool {
    false
}

/// Broad device role, classified from the Bluetooth advertised name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtKind {
    Mouse,
    Keyboard,
    Headset,
    Controller,
    /// A USB dongle/receiver. Its wireless link state is not known to Windows,
    /// even though the USB half is necessarily present.
    Receiver,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtBatterySource {
    Gatt,
    WindowsCached,
}

/// 蓝牙设备快照。选择项以 id 为键；仅在 connection_known 时解释 connected。
/// battery 与 battery_source 同时有值或同时为空，仅已确认在线的设备可有电量。
#[derive(Clone, Debug, PartialEq)]
pub struct BtDevice {
    pub id: String,
    pub name: String,
    pub kind: BtKind,
    pub connected: bool,
    pub connection_known: bool,
    pub battery: Option<u8>,
    pub battery_source: Option<BtBatterySource>,
    /// Short, truthful note shown in the tooltip (USB VID:PID, link caveat).
    pub detail: Option<String>,
}

#[cfg(windows)]
pub use bt::{bt_devices, bt_watch_start};

#[cfg(not(windows))]
pub fn bt_devices() -> Vec<BtDevice> {
    Vec::new()
}
#[cfg(not(windows))]
pub fn bt_watch_start() {}

/// `(label, app)` of the window that looks like it is playing media.
/// Deliberately returns plain strings, not the Windows-only probe type.
#[cfg(windows)]
pub fn now_playing() -> Option<(String, String)> {
    media::now_playing().map(|n| (n.label, n.app))
}
#[cfg(not(windows))]
pub fn now_playing() -> Option<(String, String)> {
    None
}

/// Post a transport key (`prev` | `toggle` | `next` | `stop`). `Ok(None)` means
/// no player window was found and the command went to the broadcast instead.
#[cfg(windows)]
pub fn media_command(cmd: &str) -> Result<(), String> {
    media::send_command(cmd)
}
#[cfg(not(windows))]
pub fn media_command(cmd: &str) -> Result<(), String> {
    Err(format!("此平台没有媒体按键: {cmd}"))
}
pub use boxes_layer::{
    any_enabled, is_enabled, notify_cursor_moved, point_in_box, set_enabled, set_menu_open,
    set_override, set_rects, set_widget_rects, set_widgets_enabled, start, HitRect,
};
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
    /// Handle of the native rain overlay, for diagnostics only — there is no
    /// "fx" WebView any more (the weather layer is `rain_native`), and nothing
    /// reads this back.
    pub weather_layer_hwnd: Option<isize>,
    /// true = image applied via SPI system wallpaper (icons visible)
    pub system_wallpaper: bool,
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
                if name.starts_with("nextdesktop_") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Events pushed to the main window for icon/panel toggles.
/// Repaint every native surface after an appearance change: the painters cache
/// their frames, and a preset the user just picked must not wait for a hover.
pub fn repaint_native_surfaces() {
    #[cfg(windows)]
    crate::dock_native::native_force_repaint();
}

pub fn emit_desktop_icons_event(hidden: bool) {
    if let Some(app) = current_app() {
        let _ = app.emit("desktop://icons", serde_json::json!({ "hidden": hidden }));
    }
}

/// Show / hide the desktop's content layer (the boxes). Same event shape as the
/// icon toggle, its own channel: the wallpaper page keeps painting its
/// background through this one — hiding the content must never blank the
/// desktop.
pub fn emit_desktop_content_event(hidden: bool) {
    if let Some(app) = current_app() {
        let _ = app.emit("desktop://content", serde_json::json!({ "hidden": hidden }));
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
        let _ = state;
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
        // The weather layer is the Win32 `rain_native` overlay; there is no
        // cross-platform fallback and no "fx" WebView to show instead.
        let _ = (app, state, res_key);
        Ok("非 Windows：天气层未实现".into())
    }
}

pub fn weather_layer_stop(app: &AppHandle, state: &State<'_, AppState>) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::weather_layer_stop(app, state)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state);
        Ok("非 Windows：天气层未实现".into())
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
        "wallpaper" => "NextDesktop Wallpaper",
        "start" => "NextDesktop Start",
        _ => "NextDesktop",
    };
    // Launchpad corner strategy: the window is per-pixel transparent and CSS
    // owns the rounded glass. The old recipe — an
    // opaque window relying on DWM rounding — left a square dark corner outside
    // the arc, because DWM only rounds windows that still carry a frame and
    // `decorations(false)` removes it.
    let actual_transparent = transparent;
    let mut b =
        tauri::webview::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(url.into()))
            .title(title)
            .inner_size(w, h)
            .decorations(false)
            .resizable(true)
            .skip_taskbar(true)
            // The start menu and the flyout are prewarmed at launch and hidden
            // immediately. Creating either
            // visible paints a blank white WebView frame on the desktop for a moment
            // before the hide lands (and DWM can leave that frame behind until the next
            // redraw). Build it hidden; `toggle_start_menu_on_main` shows it on demand.
            .visible(!matches!(label, "start" | "flyout"))
            .transparent(actual_transparent)
            .background_color(if actual_transparent {
                tauri::window::Color(0, 0, 0, 0)
            } else {
                tauri::window::Color(15, 18, 26, 255)
            })
            .shadow(false);
    if always_on_top {
        b = b.always_on_top(true);
    }
    if always_on_bottom {
        b = b.always_on_bottom(true);
    }
    if label == "start" || label == "flyout" {
        // Prewarm it off-screen: even if the OS shows the surface for a frame
        // while WebView2 attaches, it cannot paint over the desktop.
        b = b.position(-32000.0, -32000.0);
    }
    let window = b.build().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        // `skip_taskbar(true)` above only deletes a button that already exists.
        // The launchpad is built hidden, so its button showed up on first open.
        // WS_EX_TOOLWINDOW stops the shell creating one at all.
        windows::hide_from_taskbar(&window);
    }
    #[cfg(windows)]
    if actual_transparent {
        windows::remove_border(&window);
        windows::make_webview_transparent(&window);
    }
    #[cfg(windows)]
    if label == "start" {
        // Explicitly refuse DWM rounding. It used to be requested here as a
        // belt-and-braces fallback, but it clips the window to DWM's own ~8px
        // arc before the page composites, which visibly cuts the 22px CSS arc
        // and its rim — measured: the painted corner was 5px, not 22px.
        windows::disable_window_rounding(&window);
        // Tao turns the DWM blur-behind on for every transparent window as its
        // transparency mechanism. On this machine that is exactly what ruins the
        // launchpad's corners: DWM paints a flat plate where the page is
        // transparent (measured: a constant rgb(18,19,21) that ignored the
        // wallpaper) and feathers the arc over ~14px. The page paints the
        // wallpaper itself instead, so the blur goes off here and stays off.
        if let Ok(h) = window.hwnd() {
            windows::disable_blur_behind(h.0 as isize);
            // `.resizable(true)` above makes tao re-add WS_CAPTION, and DWM
            // then paints a live title bar over the top of the glass.
            windows::strip_window_frame(h.0 as isize);
            windows::install_nc_shield(h.0 as isize);
        }
        // Deliberately NO `SetWindowRgn` here. Cutting the window round looks
        // like the safe belt, but on Win11 it makes DWM composite the whole
        // surface against the desktop at ~30% alpha and boost that alpha along
        // the region edge — a translucent panel with a bright ring hugging the
        // arc. Measured on an opaque `#ff00ff` page: rgb(76,16,83) mid-panel,
        // rgb(130,4,133) on the arc, rgb(70,14,77) along a straight edge. Drop
        // the region and the same page reads rgb(255,0,255) everywhere while
        // the corner still shows the desktop, so the CSS radius alone is right.
    }
    Ok(())
}

/// Toggle the start-menu box window (dock start button).
/// Create the start-menu window once at startup (main thread, controlled
/// state). Runtime webview creation from other threads intermittently
/// deadlocked the whole app.
pub fn prewarm_start_menu(app: &AppHandle) {
    crate::blog(&format!(
        "prewarm: DEBUG_SHOW_START={:?}",
        std::env::var("NEXDESK_DEBUG_SHOW_START")
    ));
    // Never swallow this: a silent failure here means the launchpad simply does
    // not exist, and every later click on the dock's start button hits
    // `get_webview_window("start") == None` and returns without a word.
    if let Err(e) = ensure_window(app, "start", "start.html", 1200.0, 880.0, true, true, false) {
        crate::blog(&format!("start menu: prewarm failed ({e})"));
        return;
    }
    if let Some(w) = app.get_webview_window("start") {
        // `ensure_window`'s builder position is not applied to hidden windows,
        // so move the HWND explicitly before the first hide.
        #[cfg(windows)]
        windows::park_offscreen(&w);
        let _ = w.hide();
        // No DWM system backdrop here: on this machine it renders as a flat
        // opaque grey (dock-era finding). The start page draws its own
        // translucent liquid-glass layer over a truly transparent window.
        #[cfg(windows)]
        {
            match w.hwnd() {
                Ok(h) => {
                    *START_HWND.lock().unwrap_or_else(|e| e.into_inner()) = Some(h.0 as isize);
                }
                Err(e) => crate::blog(&format!("prewarm: w.hwnd() failed: {e}")),
            }
        }
    }
    #[cfg(windows)]
    start_focus_guard();
    // Debug only: `NEXDESK_DEBUG_SHOW_START="1"` opens the launchpad through
    // the *real* path a few seconds after boot, so a harness can photograph
    // the glass corners without anyone clicking. It must NOT run inline here:
    // prewarm executes inside `RunEvent::Ready`, before the event loop pumps
    // messages, where `show()`/`hwnd()`/page-load all silently fail (measured:
    // `RawHandleError(Unavailable)`, `FailedToReceiveMessage`, and a fully
    // transparent never-painted window). Unset in normal runs.
    #[cfg(windows)]
    if std::env::var("NEXDESK_DEBUG_SHOW_START").is_ok() {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            if let Some(app) = current_app() {
                let app2 = app.clone();
                let _ = app.run_on_main_thread(move || {
                    for (label, w) in app2.webview_windows() {
                        crate::blog(&format!(
                            "debug windows: {label} hwnd={:?} vis={:?}",
                            w.hwnd().map(|h| h.0 as isize),
                            w.is_visible()
                        ));
                    }
                    // Raw scan: does this process own ANY titled top-level
                    // window besides the native helpers?
                    #[repr(C)]
                    struct Data {
                        pid: u32,
                        hits: usize,
                    }
                    unsafe extern "system" fn probe(h: isize, lparam: isize) -> i32 {
                        let d = &mut *(lparam as *mut Data);
                        extern "system" {
                            fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
                            fn GetWindowTextW(h: isize, buf: *mut u16, max: i32) -> i32;
                            fn GetClassNameW(h: isize, buf: *mut u16, max: i32) -> i32;
                        }
                        let mut pid = 0u32;
                        GetWindowThreadProcessId(h, &mut pid);
                        if pid != d.pid {
                            return 1;
                        }
                        let mut tb = [0u16; 64];
                        let n = GetWindowTextW(h, tb.as_mut_ptr(), 64) as usize;
                        let mut cb = [0u16; 64];
                        GetClassNameW(h, cb.as_mut_ptr(), 64);
                        let title: String = String::from_utf16_lossy(&tb[..n]);
                        let class: String = String::from_utf16_lossy(&cb[..32]);
                        crate::blog(&format!("debug scan: {h} [{class}] [{title}]"));
                        d.hits += 1;
                        1
                    }
                    extern "system" {
                        fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
                        fn GetCurrentProcessId() -> u32;
                    }
                    let mut data = Data {
                        pid: unsafe { GetCurrentProcessId() },
                        hits: 0,
                    };
                    unsafe { EnumWindows(probe, &mut data as *mut Data as isize) };
                    crate::blog(&format!("debug scan: {} own top-level windows", data.hits));
                });
            }
            toggle_start_menu();
            // The toggle cleared START_HOLD on its way in; re-arm it so the
            // focus guard lets the harness work.
            std::thread::sleep(std::time::Duration::from_millis(400));
            start_menu_hold(true);
            crate::blog("debug: launchpad opened via real path");
        });
    }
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
/// Set while a native picker opened from the start/launchpad window is up.
/// The focus guard would otherwise treat the picker's foreground window as a
/// click-away and hide the launchpad before the selection returns.
static START_HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn start_menu_hold(on: bool) {
    START_HOLD.store(on, AtomicOrdering::SeqCst);
}

/// Hide the launchpad from non-main threads (the native dock window calls
/// this when the user picks an app): a topmost launchpad left open would
/// cover the window that was just focused/launched and the click reads as
/// "no reaction". Raw `ShowWindow` keeps the tauri `is_visible` checks in
/// sync because they query the real window.
pub fn hide_start_menu() {
    #[cfg(windows)]
    {
        if !START_OPEN.load(AtomicOrdering::SeqCst) {
            return;
        }
        let hwnd = find_own_start_hwnd();
        if hwnd != 0 {
            extern "system" {
                fn ShowWindow(h: isize, cmd: i32) -> i32;
            }
            unsafe {
                ShowWindow(hwnd, 0); // SW_HIDE
            }
        }
        START_OPEN.store(false, AtomicOrdering::SeqCst);
        START_HOLD.store(false, AtomicOrdering::SeqCst);
    }
}

/// The launchpad's own HWND, or 0 while it doesn't exist yet. Prefers the
/// cached START_HWND (re-validated with IsWindow — handles are dead after a
/// restart), falling back to a pid+title EnumWindows scan. A bare FindWindowW
/// by title is NOT usable anywhere: Explorer mirrors our title into a hidden
/// `Windows.Internal.Shell.TabProxyWindow` that shares it and sits earlier in
/// the Z-order, so title-only lookups intermittently return a window that is
/// never visible and never the foreground — which silently defeated both the
/// corner capture and the focus guard.
#[cfg(windows)]
fn find_own_start_hwnd() -> isize {
    extern "system" {
        fn IsWindow(h: isize) -> i32;
        fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetCurrentProcessId() -> u32;
    }
    let cached = START_HWND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unwrap_or(0);
    if cached != 0 && unsafe { IsWindow(cached) } != 0 {
        return cached;
    }
    #[repr(C)]
    struct EnumData {
        want_pid: u32,
        found: isize,
    }
    unsafe extern "system" fn probe(h: isize, lparam: isize) -> i32 {
        extern "system" {
            fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
            fn GetWindowTextW(h: isize, buf: *mut u16, max: i32) -> i32;
        }
        let d = &mut *(lparam as *mut EnumData);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != d.want_pid {
            return 1;
        }
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) as usize;
        let want: Vec<u16> = "NextDesktop Start".encode_utf16().collect();
        if n == want.len() && buf[..n] == want[..] {
            d.found = h;
            return 0;
        }
        1
    }
    let mut data = EnumData {
        want_pid: unsafe { GetCurrentProcessId() },
        found: 0,
    };
    unsafe { EnumWindows(probe, &mut data as *mut EnumData as isize) };
    if data.found != 0 {
        if let Ok(mut g) = START_HWND.lock() {
            *g = Some(data.found);
        }
    }
    data.found
}

/// Auto-close the start menu when focus moves elsewhere (click on desktop /
/// any app / dock). Runs as a plain Win32 poller — no Tauri event-loop
/// re-entrancy. The shown-at / autohidden-at stamps resolve the toggle
/// race: clicking the dock's start button steals focus first, and without
/// the stamps the guard-hide + toggle-show would immediately reopen it.
#[cfg(windows)]
fn start_focus_guard() {
    use std::time::{Duration, Instant};
    extern "system" {
        fn IsWindowVisible(h: isize) -> i32;
        fn ShowWindow(h: isize, cmd: i32) -> i32;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
        fn GetCurrentProcessId() -> u32;
    }
    /// The foreground window is one of *ours* (dock, a desktop box layer, the
    /// settings panel, a preview). Switching boxes or clicking a dock tile
    /// hands the foreground to another NextDesktop window; that is still "inside
    /// the app" and must not count as focus lost, or the launchpad vanishes
    /// the moment the user reaches for something in it.
    let own_window = |h: isize| -> bool {
        if h == 0 {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut pid) };
        pid != 0 && pid == unsafe { GetCurrentProcessId() }
    };
    // The desktop under the launchpad is NextDesktop's OWN non-activating
    // wallpaper/boxes windows — clicking it never changes the foreground, so
    // focus-loss alone cannot detect a click-away. Poll the mouse instead:
    // button down with the cursor outside our rect is a click-away even when
    // foreground never moved.
    #[repr(C)]
    struct Pt {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Rc {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    unsafe fn click_outside(h: isize) -> bool {
        extern "system" {
            fn GetAsyncKeyState(vk: i32) -> i16;
            fn GetCursorPos(p: *mut Pt) -> i32;
            fn GetWindowRect(h: isize, r: *mut Rc) -> i32;
        }
        let held = (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(0x02) as u16 & 0x8000) != 0;
        if !held {
            return false;
        }
        let mut p = Pt { x: 0, y: 0 };
        let mut r = Rc {
            l: 0,
            t: 0,
            r: 0,
            b: 0,
        };
        if GetCursorPos(&mut p) == 0 || GetWindowRect(h, &mut r) == 0 {
            return false;
        }
        p.x < r.l || p.x >= r.r || p.y < r.t || p.y >= r.b
    }
    // Spawn only once.
    static SPAWNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if SPAWNED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("nextdesktop-start-guard".into())
        .spawn(move || {
            loop {
                // The pid-scoped scan walks top-level windows, so only do it
                // at auto-hide granularity while the menu is actually up;
                // closed, a slow tick is enough (nothing can be lost in
                // between). While open the tick also bounds how long a
                // button-down outside can be held before we react — 60 ms
                // catches every real click.
                let tick = if START_OPEN.load(AtomicOrdering::SeqCst) {
                    Duration::from_millis(60)
                } else {
                    Duration::from_millis(2000)
                };
                std::thread::sleep(tick);
                let hwnd = find_own_start_hwnd();
                if hwnd == 0 {
                    continue;
                }
                let visible = unsafe { IsWindowVisible(hwnd) } != 0;
                if !visible {
                    START_OPEN.store(false, AtomicOrdering::SeqCst);
                    continue;
                }
                if START_HOLD.load(AtomicOrdering::SeqCst) {
                    continue;
                }
                let shown_for = START_SHOWN_AT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .map(|t| t.elapsed())
                    .unwrap_or(Duration::from_secs(10));
                // Give the menu time to take focus right after being shown —
                // also the dock's own start-button click (down lands outside
                // the rect a beat before the toggle shows the window).
                let fg = unsafe { GetForegroundWindow() };
                if fg == hwnd || own_window(fg) {
                    START_EVER_FOCUSED.store(true, AtomicOrdering::SeqCst);
                    if shown_for >= Duration::from_millis(700) && unsafe { click_outside(hwnd) } {
                        unsafe {
                            ShowWindow(hwnd, 0);
                        }
                        START_OPEN.store(false, AtomicOrdering::SeqCst);
                        START_EVER_FOCUSED.store(false, AtomicOrdering::SeqCst);
                        let _ = crate::platform::START_AUTOHIDE_AT
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(Instant::now());
                        crate::blog("start menu: auto-hidden (click outside)");
                    }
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
                if shown_for < Duration::from_millis(700) {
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
    // the dock thread deadlocked the whole app (NextDesktop 未响应).
    if let Some(app) = current_app() {
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || toggle_start_menu_on_main(&app2));
    }
}

/// The last corner capture, so a page that mounted late can still ask for it.
static START_CORNERS: std::sync::Mutex<Option<serde_json::Value>> = std::sync::Mutex::new(None);

/// Re-shoot the corner tiles after the desktop behind the launchpad changed
/// (the 30 s wallpaper slideshow is the common case): with the menu open, the
/// tiles captured at show-time are stale within seconds and read as mismatched
/// corner patches. Runs on a worker thread; the delay lets the new wallpaper
/// actually paint before we BitBlt it.
///
/// Only the *tiles* can be re-shot here: they sit in the corner notches, which
/// the window region gives back to the desktop. The full-rect backdrop is
/// under the window itself, so capturing it while the menu is open captures
/// the launchpad's own glass — a blurred photo of itself, which is exactly how
/// the panel ended up reading as a near-black plate. That one keeps the
/// show-time capture.
pub fn refresh_launchpad_corners(app: &tauri::AppHandle) {
    #[cfg(windows)]
    if START_OPEN.load(AtomicOrdering::SeqCst) {
        let app2 = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if !START_OPEN.load(AtomicOrdering::SeqCst) {
                return;
            }
            if let Some(corners) = capture_launchpad_corners(&app2, false) {
                let _ = app2.emit_to("start", "launchpad://corners", corners);
            }
        });
    }
}

/// Grab the four corner squares of the desktop under the launchpad and encode
/// them so the page can paint them back in.
///
/// A WebView2 windowed controller is **not** per-pixel transparent on Windows:
/// wherever the page is transparent, the host window's own painted surface
/// shows through, and Tauri paints that surface opaque black (tao's
/// `WM_ERASEBKGND` fill plus tauri-runtime-wry's softbuffer `BitBlt`). With
/// DWM's blur-behind enabled on top of it, the four corners read four
/// *different* acrylic plates (rgb(18,19,21) / rgb(13,14,16) / rgb(15,17,19) /
/// rgb(20,22,23)) — measured on the real window, against a desktop that read a
/// flat rgb(31,31,31) right next to it. That is the "直角" the user keeps
/// seeing, and the "四个角各不相同" part.
///
/// The page therefore paints the desktop itself: this grabs the four corner
/// squares off the screen while the launchpad is still hidden, and the page
/// drops them back as four small images under the glass.
///
/// `tile` must cover the whole corner notch — the CSS radius is 22px, so the
/// notch is a 22px square per corner, in *device* pixels.
///
/// `fresh_behind` may only be true while the window is hidden (the show path):
/// see `refresh_launchpad_corners` for what happens otherwise.
pub fn capture_launchpad_corners(app: &tauri::AppHandle, fresh_behind: bool) -> Option<serde_json::Value> {
    #[cfg(windows)]
    {
        // `prewarm_start_menu` parks the HWND into START_HWND right after
        // creating the window, but `WebviewWindow::hwnd()` can fail that
        // early; find_own_start_hwnd() revalidates and rescans by pid+title.
        // A bare FindWindowW by title is NOT safe here: Explorer's hidden
        // TabProxyWindow shares the title and wins a 120x0 client rect,
        // which means no tiles.
        let start_hwnd = find_own_start_hwnd();
        if start_hwnd == 0 {
            crate::blog("corners: no own NextDesktop Start window");
            return None;
        }
        let scale = app
            .get_webview_window("start")
            .and_then(|w| w.scale_factor().ok())
            .unwrap_or(1.0);
        let tile = ((LAUNCHPAD_CORNER_RADIUS_CSS + 4.0) * scale).ceil() as i32;
        let (cx, cy, cw, ch, tiles) = match windows::capture_corner_tiles(start_hwnd, tile) {
            Some(v) => v,
            None => {
                crate::blog("corners: capture_corner_tiles None (rect/blit)");
                return None;
            }
        };
        crate::blog(&format!(
            "corners: hwnd={start_hwnd} rect=({cx},{cy},{cw}x{ch}) scale={scale} tile={tile} got={}/4",
            tiles.len()
        ));
        // `NEXDESK_DUMP_CORNERS=1` writes each captured tile next to the log so
        // a harness can see *what* was grabbed when a corner comes out wrong.
        if std::env::var("NEXDESK_DUMP_CORNERS").is_ok() {
            let dir = std::env::temp_dir().join("nextdesktop-corners");
            let _ = std::fs::create_dir_all(&dir);
            for t in &tiles {
                if let Some(img) =
                    image::RgbaImage::from_raw(tile as u32, tile as u32, t.rgba.clone())
                {
                    let _ = img.save(dir.join(format!("tile_{}_{}.png", t.x, t.y)));
                }
            }
        }
        let mut out: Vec<serde_json::Value> = Vec::with_capacity(tiles.len());
        for t in tiles {
            let Some(img) = image::RgbaImage::from_raw(tile as u32, tile as u32, t.rgba) else {
                continue;
            };
            let mut png: Vec<u8> = Vec::new();
            if image::DynamicImage::ImageRgba8(img)
                .write_to(
                    &mut std::io::Cursor::new(&mut png),
                    image::ImageFormat::Png,
                )
                .is_err()
            {
                continue;
            }
            out.push(serde_json::json!({
                "x": t.x,
                "y": t.y,
                "url": format!("data:image/png;base64,{}", base64_encode(&png)),
            }));
        }
        if out.is_empty() {
            return None;
        }
        // The glass backdrop: the same capture pass, but for the WHOLE rect
        // behind the window, blurred and darkened. The page paints it as the
        // bottom layer of `.lp-panel` so the launchpad reads as frosted glass
        // over the real desktop — see `windows::capture_behind_snapshot`.
        let margin = (40.0 * scale).ceil() as i32;
        let behind = if fresh_behind {
            windows::capture_behind_snapshot(start_hwnd, margin, (14.0 * scale) as f32).map(
                |(bx, by, bw, bh, luma, jpg)| {
                    crate::blog(&format!(
                        "behind: ({bx},{by}) {bw}x{bh} luma={luma:.0} jpeg={}KB",
                        jpg.len() / 1024
                    ));
                    if std::env::var("NEXDESK_DUMP_CORNERS").is_ok() {
                        let dir = std::env::temp_dir().join("nextdesktop-corners");
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::fs::write(dir.join("behind.jpg"), &jpg);
                    }
                    serde_json::json!({
                        "x": bx,
                        "y": by,
                        "w": bw,
                        "h": bh,
                        "margin": margin,
                        "luma": luma,
                        "url": format!("data:image/jpeg;base64,{}", base64_encode(&jpg)),
                    })
                },
            )
        } else {
            // Reuse the show-time capture. Read it out of the stored payload
            // before this function overwrites that slot below.
            START_CORNERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .and_then(|v| v.get("behind"))
                .cloned()
        };
        let payload = serde_json::json!({ "tile": tile, "tiles": out, "behind": behind });
        if let Ok(mut slot) = START_CORNERS.lock() {
            *slot = Some(payload.clone());
        }
        Some(payload)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        None
    }
}

/// The last corner capture, if any. The page asks for it when it mounts so a
/// late-loading webview still gets the tiles.
pub fn last_launchpad_corners() -> Option<serde_json::Value> {
    let guard = START_CORNERS.lock().unwrap_or_else(|e| e.into_inner());
    guard.clone()
}

/// The launchpad's corner radius in CSS pixels. Must match `--glass-radius`
/// in `packages/app-ui/src/glass.css`: the corner notch is a square of this
/// size, and the captured tile has to cover all of it.
pub const LAUNCHPAD_CORNER_RADIUS_CSS: f64 = 22.0;

/// Minimal base64 encoder — the crate would be one more dependency for a
/// single call site, and the PNG we encode is a couple of kilobytes.
fn base64_encode(data: &[u8]) -> String {
    const ALPHA: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHA[(n >> 18) as usize & 63] as char);
        out.push(ALPHA[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHA[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHA[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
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
        crate::blog("start toggle: visible -> hide");
        START_OPEN.store(false, AtomicOrdering::SeqCst);
        // A picker that never returned must not leave the guard disabled.
        START_HOLD.store(false, AtomicOrdering::SeqCst);
        let _ = w.hide();
        return;
    }
    START_OPEN.store(true, AtomicOrdering::SeqCst);
    START_HOLD.store(false, AtomicOrdering::SeqCst);
    // The window is prewarmed off-screen, so place it before showing it.
    #[cfg(windows)]
    let hwnd = {
        START_EVER_FOCUSED.store(false, AtomicOrdering::SeqCst);
        let _ = START_SHOWN_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::time::Instant::now());
        // Position via raw Win32 — tauri window calls inside a
        // run_on_main_thread closure re-enter the event loop and deadlock it.
        let Ok(hwnd) = w.hwnd() else {
            crate::blog("start toggle: w.hwnd() failed, aborting show");
            return;
        };
        crate::blog(&format!("start toggle: show path hwnd={:?}", hwnd.0));
        position_above_dock_raw(hwnd.0 as isize);
        // True rounded corners: clip the window itself so the notches show
        // the live desktop (the captured tiles alone still read as square
        // patches whenever anything moves behind the window).
        windows::apply_round_region(hwnd.0 as isize, LAUNCHPAD_CORNER_RADIUS_CSS);
        hwnd.0 as isize
    };
    // Capture the desktop under the four corners NOW, while the window is
    // still hidden — afterwards it would capture its own corners. The page
    // paints these tiles back in, so the rounded corner shows the desktop
    // instead of the host window's opaque black surface.
    #[cfg(windows)]
    if let Some(corners) = capture_launchpad_corners(&app, true) {
        let _ = app.emit_to("start", "launchpad://corners", corners);
    }
    // Same caption race as the flyout: tao's resizable frame is re-applied on
    // the way to visible, so strip it on both sides of the show.
    windows::keep_frameless(hwnd);
    let _ = w.show();
    windows::keep_frameless(hwnd);
    let _ = w.set_focus();
    #[cfg(windows)]
    {
        // Tauri's set_focus loses the foreground-lock race from the dock
        // click; do the AttachThreadInput dance for a guaranteed focus.
        force_focus(hwnd);
        // The first show after the off-screen prewarm can retain the DWM
        // outline or a blank WebView frame. Re-apply the border opt-out and
        // invalidate the whole surface before the first interaction.
        windows::repair_transparent_surface(&w);
    }
    let _ = app.emit_to("start", "nextdesktop://start-refresh", ());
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
    let cls: Vec<u16> = "NextDesktopDockNative"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut mrc = RectW {
        l: 0,
        t: 0,
        r: 0,
        b: 0,
    };
    let mut drc = RectW {
        l: 0,
        t: 0,
        r: 0,
        b: 0,
    };
    unsafe {
        GetWindowRect(start_hwnd, &mut mrc);
    }
    // Anchor on the dock's REST position, never its live rect: with the strip
    // tucked away the HWND sits a full slide lower (off the bottom of the
    // display), so "above the dock" collapsed onto the taskbar at the bottom
    // of the screen. The rest rect is where the launchpad looks right.
    let live = unsafe {
        let dock = FindWindowW(cls.as_ptr(), std::ptr::null());
        if dock != 0 {
            GetWindowRect(dock, &mut drc);
            Some((drc.l, drc.t, drc.r - drc.l, drc.b - drc.t))
        } else {
            None
        }
    };
    let Some((dl, dt, dw, _dh)) = crate::dock_native::rest_rect().or(live) else {
        return;
    };
    let menu_w = mrc.r - mrc.l;
    let menu_h = mrc.b - mrc.t;
    let x = dl + (dw - menu_w) / 2;
    let y = dt - menu_h - 8;
    unsafe {
        SetWindowPos(start_hwnd, 0, x, y, 0, 0, 0x0001 | 0x0004 | 0x0010);
    }
}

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

// --- Self-drawn flyouts ----------------------------------------------------

/// The dock's tray keys used to hand their click to the shell — the network
/// flyout, the hidden-icons chevron — which dropped a Windows panel in the
/// middle of our glass desktop: different material, different controls, and on
/// a cabled box the wrong page. These are our own surfaces instead: one small
/// prewarmed WebView that any flyout can occupy, drawn in the launchpad's
/// glass.
pub const FLYOUT_W: f64 = 380.0;
pub const FLYOUT_H: f64 = 460.0;
/// A context menu is a narrow column, not a panel — but it shares this one
/// window, so every show has to set the width it wants. See `place_flyout_raw`.
pub const FLYOUT_MENU_W: f64 = 224.0;
/// The tray plate is a bare 5-column icon grid (5*44 + 4*2 gap + 2*16 padding),
/// narrower than the text panels so the tiles read as the reference mock.
pub const FLYOUT_TRAY_W: f64 = 260.0;
/// Transparent headroom inside the dock's own window, above its glass capsule
/// (measured: capsule top = window top + 16). A hovered icon magnifies upward
/// into it, so the window rect is not where the bar visibly starts.
pub const DOCK_CAPSULE_TOP_CSS: f64 = 16.0;
// The plate's corner comes from `theme::flyout_radius()` — a preset scales it,
// so it cannot be a constant here.

static FLYOUT_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static FLYOUT_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// When the flyout was shown — a click-away guard needs to know whether the
/// panel has had time to take focus yet.
#[cfg(windows)]
static FLYOUT_SHOWN_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// Which panel the flyout is showing ("net", "tray", …).
#[cfg(windows)]
static FLYOUT_KIND: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// True while the flyout carries a context menu rather than a panel. A panel is
/// anchored to the key that opened it and grows upward; a menu sits under the
/// pointer and grows down and to the right, so the two need different anchors
/// when the page reports its measured size.
#[cfg(windows)]
static FLYOUT_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Screen origin (physical px) of the behind-snapshot grabbed for the current
/// show. `fit_flyout_on_main` moves the window under that fixed bitmap, so it
/// re-emits the page-side offset from here.
#[cfg(windows)]
static FLYOUT_BEHIND_ORIGIN: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
/// The click-away guard sleeps 1.5 s while nothing is open, so a show has to be
/// able to cut that sleep short — otherwise the first second and a half of a
/// freshly opened panel is unwatched and its first click-away is swallowed.
#[cfg(windows)]
static FLYOUT_GUARD_MU: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(windows)]
static FLYOUT_GUARD_CV: std::sync::Condvar = std::sync::Condvar::new();
/// Show/hide generation. A hide starts a fade timer that only the newest
/// generation may act on, so a panel reopened during its own exit is never
/// yanked off screen by the previous close.
#[cfg(windows)]
static FLYOUT_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// How long the page's exit animation runs before the HWND is hidden. Kept in
/// step with `--fly-exit` in flyout.css.
const FLYOUT_EXIT_MS: u64 = crate::theme::FLYOUT_EXIT_MS as u64;
/// Which height tween owns the window. A panel that measures again mid-flight
/// (the tray's rows land after the plate is already up) must be able to take
/// over from the tween still running.
#[cfg(windows)]
static FLYOUT_FIT_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Length of the height tween. The plate's top edge is the only thing that
/// moves, so this is a step-and-settle, not a scene: shorter than the CSS
/// arrival (168ms) and long enough that a 200px difference reads as motion
/// rather than as a snap.
#[cfg(windows)]
const FLYOUT_FIT_MS: u64 = 130;
/// Height each fitted panel settled at when it was last open, in physical
/// pixels. `place_flyout_raw` starts the next open at that height instead of the
/// full 460px plate, so a panel that has always been 260px does not have to
/// shrink back down in view every time it opens. Only the panels that size
/// themselves are remembered; a menu's height belongs to its item list, not to
/// the kind.
#[cfg(windows)]
static FLYOUT_FIT_H: std::sync::Mutex<Vec<(String, i32)>> = std::sync::Mutex::new(Vec::new());

/// Record that a surface is open, in the one order the guard can rely on.
///
/// The button-edge bits are spent *before* `FLYOUT_OPEN` flips: bit 0 of
/// `GetAsyncKeyState` means "went down since the last call", and the click that
/// opened this panel is still sitting in it. Clearing it here is what lets the
/// guard honour a real click-away a hundred milliseconds later instead of
/// hiding the panel it was just asked to show.
#[cfg(windows)]
fn mark_flyout_shown(kind: &str, menu: bool) {
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    unsafe {
        let _ = GetAsyncKeyState(0x01);
        let _ = GetAsyncKeyState(0x02);
    }
    FLYOUT_MENU.store(menu, AtomicOrdering::SeqCst);
    FLYOUT_OPEN.store(true, AtomicOrdering::SeqCst);
    // Cancels any fade-out timer left by the panel this replaces.
    FLYOUT_GEN.fetch_add(1, AtomicOrdering::SeqCst);
    {
        let _ = FLYOUT_SHOWN_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::time::Instant::now());
        let _ = FLYOUT_KIND
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(kind.to_string());
    }
    let _g = FLYOUT_GUARD_MU
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    FLYOUT_GUARD_CV.notify_all();
}

/// Build the flyout hidden and off-screen.
///
/// Creation must be on the main thread — that is why the launchpad is prewarmed
/// at startup instead of built at click time (`prewarm_start_menu`). The flyout
/// is not part of startup, though: a fourth WebView measured ~400 ms off a cold
/// boot for a panel most sessions never open, so it is warmed a few seconds
/// late (`schedule_flyout_prewarm`) and built on demand if anything clicks
/// before then.
fn build_flyout(app: &AppHandle) -> Result<(), String> {
    ensure_window(app, "flyout", "flyout.html", FLYOUT_W, FLYOUT_H, true, true, false)?;
    let Some(w) = app.get_webview_window("flyout") else {
        return Err("flyout 窗口不存在".to_string());
    };
    #[cfg(windows)]
    {
        if let Ok(h) = w.hwnd() {
            let h = h.0 as isize;
            // The launchpad's corner lessons apply verbatim: no DWM blur plate,
            // no re-added caption, and no DWM ~8px arc clipping the page's 18px
            // glass.
            windows::disable_blur_behind(h);
            windows::strip_window_frame(h);
            // Before the first show, not on it: the shield has to be in place
            // when tao's resize logic runs, otherwise the window can be visible
            // with a live caption between "style changed" and "style sampled".
            windows::install_nc_shield(h);
            windows::disable_window_rounding(&w);
            // THE black corner. `make_webview_transparent` is called from
            // `ensure_window` right after `build()`, which is too early: the
            // WebView2 controller does not exist yet, `with_webview` never runs
            // and the controller keeps its default (opaque) background. Every pixel the page
            // leaves empty then paints BLACK — visible only in the four corner
            // notches outside the plate's arc, measured at rgb(0,0,0) while the
            // window behind the same corner was rgb(24,24,24). Re-asserting it
            // here, after the webview is really up, is what fixes it.
            windows::make_webview_transparent(&w);
            // `disable_window_rounding` leaves DWM's own 1px frame colour alone,
            // and a `resizable` window defaults to a dark one: on the FIRST show
            // (nothing has repaired it yet) that read as black wedges in the
            // corners, which is why only the first open of a session looked
            // broken. Repairing at creation makes the first frame as clean as
            // the tenth.
            windows::repair_transparent_surface(&w);
            FLYOUT_HWND.store(h, AtomicOrdering::SeqCst);
        }
        windows::park_offscreen(&w);
    }
    let _ = w.hide();
    Ok(())
}

pub fn prewarm_flyout(app: &AppHandle) {
    match build_flyout(app) {
        Ok(()) => crate::blog("flyout: prewarmed hidden"),
        Err(e) => crate::blog(&format!("flyout: prewarm failed ({e})")),
    }
}

/// Warm the flyout right now (from a worker thread): `build_flyout` must run on
/// the main thread.
pub fn prewarm_flyout_now() {
    let Some(app) = current_app() else {
        return;
    };
    let a = app.clone();
    let _ = app.run_on_main_thread(move || prewarm_flyout(&a));
}

/// Warm the flyout once the desktop is already up and the user is not yet
/// clicking: a background sleep, then the build on the main thread.
pub fn schedule_flyout_prewarm(app: &AppHandle) {
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(6));
        let a = app2.clone();
        let _ = app2.run_on_main_thread(move || prewarm_flyout(&a));
    });
}

/// Show the flyout for `kind` ("net", "tray", …) with its bottom-right corner
/// just above the screen point `(ax, ay)` — the centre of the tray key that was
/// clicked, in physical pixels.
pub fn open_flyout(kind: &str, ax: i32, ay: i32) {
    let Some(app) = current_app() else {
        crate::blog("flyout: no app handle");
        return;
    };
    let app2 = app.clone();
    let kind = kind.to_string();
    let _ = app.run_on_main_thread(move || open_flyout_on_main(&app2, &kind, ax, ay));
}

fn open_flyout_on_main(app: &AppHandle, kind: &str, ax: i32, ay: i32) {
    // True when the plate is already on screen and this is a key switch rather
    // than a fresh arrival: the page keeps the (already settled) plate and only
    // cross-fades its contents, so switching between net / mixer / tray does not
    // replay the arrival as a blink.
    let mut was_open = false;
    #[cfg(windows)]
    {
        // Decide the toggle before `build_flyout`, which parks and hides the
        // surface unconditionally. Same key on an open panel closes it; a
        // different key falls through and switches the panel in place. The
        // guard never hides for a tray-key press (see `tray_key_at_screen`),
        // so the visibility read here is stable.
        if let Some(w) = app.get_webview_window("flyout") {
            if w.is_visible().unwrap_or(false) {
                let same_kind = FLYOUT_KIND
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_deref()
                    == Some(kind);
                if same_kind {
                    hide_flyout();
                    return;
                }
                // Also the case where the previous panel is still fading out: it
                // is visible but no longer "open", and it should arrive again.
                was_open = FLYOUT_OPEN.load(AtomicOrdering::SeqCst);
            }
        }
    }
    if let Err(e) = build_flyout(app) {
        crate::blog(&format!("flyout: build failed ({e})"));
        return;
    }
    let Some(w) = app.get_webview_window("flyout") else {
        crate::blog("flyout: window missing after build");
        return;
    };
    #[cfg(windows)]
    {
        let Ok(hwnd) = w.hwnd() else {
            crate::blog("flyout: w.hwnd() failed, aborting show");
            return;
        };
        let h = hwnd.0 as isize;
        FLYOUT_HWND.store(h, AtomicOrdering::SeqCst);
        // Raw Win32: Tauri window calls inside a run_on_main_thread closure
        // re-enter the event loop and deadlock it.
        let placed = place_flyout_raw(h, ax, ay, kind);
        mark_flyout_shown(kind, false);
        // Open first: the page drops the previous behind on open, so the fresh
        // capture must land after it — and still before show, while hidden.
        let event = if was_open { "flyout://swap" } else { "flyout://open" };
        let _ = app.emit_to("flyout", event, kind.to_string());
        // At least the full plate tall, not just the window: the panel opens at
        // its learned size but can still grow (the mixer gains a stream, the IME
        // list gains a row), and a backdrop grabbed for the short rect would
        // leave the newly revealed top band without a wallpaper behind it.
        if let Some(rect) = placed {
            capture_flyout_behind_rect(app, h, rect, FLYOUT_H);
        }
        // Something on the way to visible re-applies tao's resizable frame:
        // measured here as style `0x04cf0000` (WS_CAPTION|WS_THICKFRAME|…) set
        // while still hidden, the window going visible WITH that caption at
        // +31ms, and `repair_transparent_surface` only stripping it at +61ms.
        // Two composited frames of a live "NextDesktop" title bar is exactly what the
        // user kept seeing. Strip on both sides of the show so DWM never gets a
        // frame where the style still carries the caption.
        windows::keep_frameless(h);
        // Border colour and DWM rounding are re-asserted on the *visible* side
        // too: the first show after a cold build used to reach the screen with
        // the default dark frame in the corners ("第一次打开圆角发黑").
        windows::repair_transparent_surface(&w);
        let _ = w.show();
        // The controller only exists once the webview is really up; asking for
        // a transparent surface again on the visible side closes the window
        // between "controller created" and "first page frame", which otherwise
        // showed as a black rectangle behind the plate for a frame.
        windows::make_webview_transparent(&w);
        windows::keep_frameless(h);
        // The window just changed size for the new panel; make sure the WebView
        // child took it, or the page keeps the previous viewport and the plate
        // paints short (see `fit_webview_to_client`).
        windows::fit_webview_to_client(h);
        let _ = w.set_focus();
        // The plate was mounted with its arrival animation held on the start
        // frame (a hidden WebView2 composites nothing). Now that the window is
        // up, let it play.
        let _ = app.emit_to("flyout", "flyout://reveal", "");
        windows::repair_transparent_surface(&w);
    }
    crate::blog(&format!("flyout: show {kind} @({ax},{ay})"));
    spawn_flyout_guard();
}

/// One row of a glass context menu. `id == 0` is the hairline between groups;
/// the page draws a tick where `checked` is set and red ink where `danger` is.
#[derive(serde::Serialize)]
pub struct MenuEntry {
    pub id: u32,
    pub label: String,
    pub checked: bool,
    pub danger: bool,
}

/// Show a context menu in the flyout glass.
///
/// `TrackPopupMenu` gave us an OS-grey rectangle floating over a desktop we
/// draw ourselves, and its modal loop ran on the dock's only thread — which is
/// how a menu orphaned by a fullscreen game once froze the bar. The page owns
/// the look; the choice comes back through `flyout_menu_pick`.
pub fn open_menu(who: &str, items_json: &str, x: i32, y: i32) {
    let Some(app) = current_app() else {
        crate::blog("menu: no app handle");
        return;
    };
    let app2 = app.clone();
    let json = items_json.to_string();
    let who = who.to_string();
    let _ = app.run_on_main_thread(move || open_menu_on_main(&app2, &who, &json, x, y));
}

fn open_menu_on_main(app: &AppHandle, who: &str, items_json: &str, x: i32, y: i32) {
    #[cfg(windows)]
    {
        if let Err(e) = build_flyout(app) {
            crate::blog(&format!("menu: build failed ({e})"));
            return;
        }
        let Some(w) = app.get_webview_window("flyout") else {
            crate::blog("menu: window missing after build");
            return;
        };
        let Ok(hwnd) = w.hwnd() else {
            crate::blog("menu: w.hwnd() failed, aborting show");
            return;
        };
        let h = hwnd.0 as isize;
        FLYOUT_HWND.store(h, AtomicOrdering::SeqCst);
        place_menu_raw(h, x, y, menu_height_estimate(items_json));
        mark_flyout_shown("menu", true);
        let _ = app.emit_to("flyout", "flyout://open", "menu");
        // The menu's own rect, not a read-back: same parked-window trap as the
        // panels (see `capture_flyout_behind_rect`).
        if let Some(client) = windows::client_rect_screen(h) {
            capture_flyout_behind_rect(app, h, client, FLYOUT_H);
        }
        windows::keep_frameless(h);
        // Border colour and DWM rounding are re-asserted on the *visible* side
        // too: the first show after a cold build used to reach the screen with
        // the default dark frame in the corners ("第一次打开圆角发黑").
        windows::repair_transparent_surface(&w);
        let _ = w.show();
        // The controller only exists once the webview is really up; asking for
        // a transparent surface again on the visible side closes the window
        // between "controller created" and "first page frame", which otherwise
        // showed as a black rectangle behind the plate for a frame.
        windows::make_webview_transparent(&w);
        windows::keep_frameless(h);
        // The window just changed size for the new panel; make sure the WebView
        // child took it, or the page keeps the previous viewport and the plate
        // paints short (see `fit_webview_to_client`).
        windows::fit_webview_to_client(h);
        let _ = w.set_focus();
        let _ = app.emit_to("flyout", "flyout://reveal", "");
        windows::repair_transparent_surface(&w);
        // The very first open of a session composites before the controller's
        // transparent surface has settled: every earlier assertion runs while
        // the controller / first frame are still coming up, so that one frame
        // shows the host's opaque black. Re-assert on the main thread a beat
        // later, once the controller is really up, so the surface repaints
        // transparent instead of leaving a black slab behind the plate.
        {
            let app3 = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                let app4 = app3.clone();
                let _ = app3.run_on_main_thread(move || {
                    let Some(w) = app4.get_webview_window("flyout") else {
                        return;
                    };
                    if w.is_visible().unwrap_or(false) {
                        windows::make_webview_transparent(&w);
                        windows::repair_transparent_surface(&w);
                    }
                });
            });
        }
        let items = serde_json::from_str::<serde_json::Value>(items_json)
            .unwrap_or_else(|_| serde_json::json!([]));
        let _ = app.emit_to("flyout", "flyout://menu", serde_json::json!({ "who": who, "items": items }));
        spawn_flyout_guard();
    }
    #[cfg(not(windows))]
    {
        let _ = (app, who, items_json, x, y);
    }
}

/// Top-left of the menu just under the pointer, flipped inside the work area
/// when it would hang off the right or bottom edge of that monitor.
#[cfg(windows)]
fn place_menu_raw(hwnd: isize, ax: i32, ay: i32, est_css_h: f64) {
    #[repr(C)]
    struct RcW {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    extern "system" {
        fn GetWindowRect(h: isize, r: *mut RcW) -> i32;
        fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    let mut rc = RcW {
        l: 0,
        t: 0,
        r: 0,
        b: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return;
    }
    let (wl, wt, wr, wb, scale) = match crate::platform::monitors::from_point(ax, ay) {
        Some(m) => (
            m.work_x,
            m.work_y,
            m.work_x + m.work_width,
            m.work_y + m.work_height,
            m.scale() as f64,
        ),
        None => (i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4, 1.0),
    };
    // The width is set here rather than left to the page because the flip below
    // has to know the rect it is placing. A menu that closed at 224px would
    // otherwise squeeze the next panel into it.
    let pw = (FLYOUT_MENU_W * scale).round() as i32;
    // NOT the window's current height: the flyout is reused, and before the
    // page measures the new menu `GetWindowRect` still reports the panel that
    // was up a moment ago (457px for the mixer). Feeding that into the flip-up
    // is why a dock icon's menu sometimes appeared hundreds of pixels above the
    // bar instead of sitting over the icon — the estimate is what the menu will
    // actually measure, so "above the pointer" means "just above the pointer".
    let ph = (est_css_h * scale).round() as i32;
    let pad = (4.0 * scale).round() as i32;
    // The pointer should land inside the first row, not on its edge.
    let mut x = ax - pad * 3;
    let mut y = ay + pad;
    if x + pw > wr {
        x = (wr - pw).max(wl);
    }
    if y + ph > wb {
        y = (ay - ph - pad).max(wt);
    }
    unsafe {
        SetWindowPos(hwnd, -1, x, y, pw, ph, 0x0010); // NOACTIVATE, HWND_TOPMOST
    }
}

/// CSS height of a menu plate before the page has measured it: one 30px row per
/// entry (29px row + 1px gap), 10px per hairline (1px line + its 4px margins +
/// the gap), plus the plate's 12/10 padding. The page's own `flyout_fit` lands
/// within a pixel or two of this, which is enough for the flip decision.
fn menu_height_estimate(items_json: &str) -> f64 {
    let items: Vec<serde_json::Value> = serde_json::from_str(items_json).unwrap_or_default();
    let mut rows = 0.0f64;
    let mut seps = 0.0f64;
    for it in &items {
        if it.get("id").and_then(|v| v.as_u64()).unwrap_or(0) == 0 {
            seps += 1.0;
        } else {
            rows += 1.0;
        }
    }
    22.0 + rows * 30.0 + seps * 10.0
}

/// Hide it, from any thread. Raw `ShowWindow`, like `hide_start_menu`: the
/// caller is usually the page's own IPC thread or the guard.
///
/// The window now leaves with the page's own exit: the glass fades and drops
/// 6px over `FLYOUT_EXIT_MS` and the HWND goes away after it. A hard
/// `SW_HIDE` cut a fully opaque plate — the one surface in the app that had no
/// departure at all. Every show bumps `FLYOUT_GEN`, so a panel reopened inside
/// that window keeps its surface instead of being hidden by the timer.
pub fn hide_flyout() {
    #[cfg(windows)]
    {
        let gen = FLYOUT_GEN.fetch_add(1, AtomicOrdering::SeqCst).wrapping_add(1);
        if FLYOUT_HWND.load(AtomicOrdering::SeqCst) == 0 {
            // Nothing has ever been built: nothing to fade.
            return;
        }
        FLYOUT_OPEN.store(false, AtomicOrdering::SeqCst);
        if let Some(app) = current_app() {
            let _ = app.emit_to("flyout", "flyout://hide", "");
        }
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(FLYOUT_EXIT_MS));
            if FLYOUT_GEN.load(AtomicOrdering::SeqCst) != gen {
                return;
            }
            hide_flyout_now();
        });
    }
    #[cfg(not(windows))]
    {
        if let Some(app) = current_app() {
            let _ = app.emit_to("flyout", "flyout://close", "");
        }
    }
}

/// Drop the surface immediately and tell the page to forget its backdrop.
#[cfg(windows)]
fn hide_flyout_now() {
    let h = FLYOUT_HWND.load(AtomicOrdering::SeqCst);
    if h != 0 {
        extern "system" {
            fn ShowWindow(h: isize, cmd: i32) -> i32;
        }
        unsafe {
            ShowWindow(h, 0); // SW_HIDE
        }
    }
    FLYOUT_OPEN.store(false, AtomicOrdering::SeqCst);
    if let Ok(mut slot) = FLYOUT_BEHIND_ORIGIN.lock() {
        *slot = None;
    }
    // The pages keep no timer of their own that survives a hide, except the
    // mixer's — it is reading live COM objects, and the window stays alive after
    // a close, so silence here is the difference between a panel and a spin.
    if let Some(app) = current_app() {
        let _ = app.emit_to("flyout", "flyout://close", "");
    }
}

/// True while one of the dock's flyouts is on screen. The dock asks so the
/// key's tooltip does not sit on top of the panel that same click opened.
pub fn flyout_showing() -> bool {
    #[cfg(windows)]
    {
        FLYOUT_OPEN.load(AtomicOrdering::SeqCst)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Resize the flyout to the height its page measured, holding the bottom edge
/// where `place_flyout_raw` put it.
///
/// One prewarmed shell serves every panel, and 460px of glass is most of a
/// two-stream mixer: the panel is anchored to the key that opened it, so it is
/// the bottom that must stay put while the top comes down. The width is not the
/// page's business — `place_flyout_raw` / `place_menu_raw` set it on the show.
pub fn fit_flyout(height_css: f64, kind: Option<String>) {
    let Some(app) = current_app() else {
        return;
    };
    let _ = app.run_on_main_thread(move || fit_flyout_on_main(height_css, kind));
}

fn fit_flyout_on_main(height_css: f64, kind: Option<String>) {
    #[cfg(windows)]
    {
        // A request that names a panel the window is not showing is a stale
        // measurement, not a size. Caught in the wild: `show tray` at 122px,
        // then 3ms later `fit: want=460 cur=122` measured by the *previous*
        // panel's code — the window grew to the full plate, and the 338px the
        // page had never laid out stayed black (that is the "圆角发黑 /
        // 样式不完整" cluster). The page names the kind now; anything that
        // disagrees is dropped instead of resizing the window.
        if let Some(k) = kind.as_deref() {
            let showing = FLYOUT_KIND
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if showing.as_deref() != Some(k) {
                crate::blog(&format!(
                    "flyout fit: dropped stale {k}={height_css} (showing {:?})",
                    showing
                ));
                return;
            }
        }
        #[repr(C)]
        struct RcW {
            l: i32,
            t: i32,
            r: i32,
            b: i32,
        }
        extern "system" {
            fn GetWindowRect(h: isize, r: *mut RcW) -> i32;
            fn GetDpiForWindow(h: isize) -> u32;
            fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        }
        const SWP_NOZORDER: u32 = 0x0004;
        const SWP_NOACTIVATE: u32 = 0x0010;
        let h = FLYOUT_HWND.load(AtomicOrdering::SeqCst);
        if h == 0 {
            return;
        }
        let mut rc = RcW { l: 0, t: 0, r: 0, b: 0 };
        if unsafe { GetWindowRect(h, &mut rc) } == 0 {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(h) };
        let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        let want_h = (height_css * scale).round() as i32;
        let want_w = rc.r - rc.l;
        let cur_h = rc.b - rc.t;
        if (want_h - cur_h).abs() < 2 {
            return;
        }
        crate::blog(&format!("flyout fit: want={want_h} cur={cur_h}"));
        // A panel hangs from the key that opened it, so the bottom stays put and
        // the top comes down. A menu starts under the pointer and grows away
        // from it, so its top is the edge that must not move.
        let menu = FLYOUT_MENU.load(AtomicOrdering::SeqCst);
        let mut x = rc.l;
        let mut y = if menu { rc.t } else { rc.b - want_h };
        if let Some(m) = crate::platform::monitors::from_point(x, y) {
            let (wr, wb) = (m.work_x + m.work_width, m.work_y + m.work_height);
            if x + want_w > wr {
                x = (wr - want_w).max(m.work_x);
            }
            if y + want_h > wb {
                y = (wb - want_h).max(m.work_y);
            }
        }
        // The height change is tweened instead of applied in one `SetWindowPos`:
        // a panel that measures twice (the tray's rows land after the plate is
        // already up) used to jump the top edge from 460 to its content and
        // again on the second measure. Nothing is scaled on the page's side, so
        // text stays crisp — only the window edge travels.
        let start_bottom = rc.b;
        let end_bottom = y + want_h;
        // Remember the size this panel is settling on: the next open starts here.
        if let Some(kind) = FLYOUT_KIND
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            remember_flyout_h(&kind, want_h);
        }
        let gen = FLYOUT_FIT_GEN.fetch_add(1, AtomicOrdering::SeqCst) + 1;
        // Distance-proportional steps: a 6px correction should not spend the
        // whole budget, a 240px one should still glide.
        let steps = ((want_h - cur_h).abs() / 8).clamp(3, 10) as u32;
        let step_ms = (FLYOUT_FIT_MS / steps as u64).max(8);
        std::thread::spawn(move || {
            for i in 1..=steps {
                if FLYOUT_FIT_GEN.load(AtomicOrdering::SeqCst) != gen {
                    return;
                }
                // Ease-out cubic: most of the distance in the first third, the
                // last pixels settled rather than snapped.
                let t = i as f64 / steps as f64;
                let e = 1.0 - (1.0 - t).powi(3);
                let hh = (cur_h as f64 + (want_h - cur_h) as f64 * e).round() as i32;
                let bb = (start_bottom as f64 + (end_bottom - start_bottom) as f64 * e).round() as i32;
                unsafe {
                    SetWindowPos(h, 0, x, bb - hh, want_w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                // The clip region was built from the old client rect and does
                // not follow the window; without this every intermediate height
                // shows square corners on the moving edge.
                // NO window region here. It is 1-bit, so it cut the page's antialiased
        // 18px arc into a stair-stepped edge and let the controller's black
        // background show inside the notch; the per-pixel transparent WebView
        // (now really transparent, see `build_flyout`) owns the silhouette.
                // …and the WebView child has to follow the same step, or the
                // page lags one size behind and the plate paints short.
                windows::fit_webview_to_client(h);
                // …and the same size change is when Windows re-runs the
                // non-client calculation, which DWM answers with the caption it
                // still has cached. Re-assert on every step, not just at the
                // end: one step is enough to flash a "NextDesktop" strip.
                windows::keep_frameless(h);
                // The backdrop is a fixed bitmap and is positioned relative to
                // the client origin — which is the edge that just moved. Re-emit
                // the offset on every step or the whole blurred desktop slides
                // up with the plate and snaps back at the end.
                let origin = *FLYOUT_BEHIND_ORIGIN.lock().unwrap_or_else(|e| e.into_inner());
                if let (Some((bx, by)), Some((nx, ny, _, _))) =
                    (origin, windows::client_rect_screen(h))
                {
                    if let Some(app) = current_app() {
                        let _ = app.emit_to(
                            "flyout",
                            "flyout://behind-pos",
                            serde_json::json!({ "x": bx - nx, "y": by - ny }),
                        );
                    }
                }
                if i < steps {
                    std::thread::sleep(std::time::Duration::from_millis(step_ms));
                }
            }
            // Windows re-runs the non-client calculation on every size change,
            // and DWM answers it with the caption it still has cached — the
            // "NextDesktop" strip that used to flash along the top edge exactly at
            // the moment the panel shrank.
            windows::keep_frameless(h);
            if let Ok(r) = unsafe {
                let mut rc = RcW { l: 0, t: 0, r: 0, b: 0 };
                GetWindowRect(h, &mut rc);
                Ok::<i32, ()>(rc.b - rc.t)
            } {
                crate::blog(&format!("flyout fit settled h={r}"));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = height_css;
}

/// The launchpad's liquid-glass trick, applied to the flyout: while the window
/// is still hidden, grab the desktop behind it, blur it, and hand it to the
/// page as the bottom glass layer. `backdrop-filter` cannot blur the desktop
/// through a transparent WebView — the page's own backdrop is transparent —
/// so without this the plate reads as flat smoked plastic.
///
/// Grab the desktop behind the rect the plate is *about to* occupy.
///
/// Deliberately not read back from the window: right after a prewarm the window
/// can still be parked at (-32024,-32024) for a frame, and reading that rect
/// produced a black snapshot — which the plate then drew as its own material
/// (a flat black slab) and, worse, as the corner backdrop. The placed rect is
/// known exactly, so use it.
fn capture_flyout_behind_rect(
    app: &AppHandle,
    h: isize,
    rect: (i32, i32, i32, i32),
    min_h_css: f64,
) {
    extern "system" {
        fn GetDpiForWindow(h: isize) -> u32;
    }
    let (cx, cy, cw, ch) = rect;
    let dpi = unsafe { GetDpiForWindow(h) };
    let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
    let margin = (24.0 * scale).ceil() as i32;
    let ch = ch.max((min_h_css * scale).round() as i32);
    let (sx, sy, sw, sh) = (cx - margin, cy - margin, cw + 2 * margin, ch + 2 * margin);
    let Some((luma, jpg)) = windows::capture_screen_blurred(sx, sy, sw, sh, (14.0 * scale) as f32)
    else {
        crate::blog("flyout behind: capture failed");
        return;
    };
    // A snapshot of nothing is worse than no snapshot: the page keeps its tint
    // fallback, while a black frame paints the plate (and its corners) black.
    if luma < 1.0 {
        crate::blog(&format!(
            "flyout behind: skipped black snapshot at ({sx},{sy}) {sw}x{sh}"
        ));
        return;
    }
    if let Ok(mut slot) = FLYOUT_BEHIND_ORIGIN.lock() {
        *slot = Some((sx, sy));
    }
    // The corner backdrop needs the desktop as it really is, so it gets its own
    // 1:1 crop with no blur and no downscale. It spans the *tallest* the plate
    // can get, not the height it opens at: a self-sizing panel keeps its bottom
    // edge and grows upward, and a crop cut to the opening height would leave
    // the new top corners without a backdrop (a dark notch) the moment the
    // measured height came in. Anchored at the bottom, so the extra is above
    // the window and simply clipped until it is needed.
    let edge = (4.0 * scale).ceil() as i32;
    let (kx, ky, kw, kh) = (
        cx - edge,
        sy,
        cw + 2 * edge,
        sh,
    );
    let t0 = std::time::Instant::now();
    let sharp = windows::capture_screen_sharp(kx, ky, kw, kh);
    let sharp_ms = t0.elapsed().as_millis();
    crate::blog(&format!(
        "flyout behind: ({sx},{sy}) {sw}x{sh} luma={luma:.0} jpeg={}KB sharp={}KB in {sharp_ms}ms",
        jpg.len() / 1024,
        sharp.as_ref().map(|s| s.len() / 1024).unwrap_or(0)
    ));
    let sharp_json = match sharp {
        Some(j) => serde_json::json!({
            "x": kx - cx,
            "y": ky - cy,
            "w": kw,
            "h": kh,
            "url": format!("data:image/jpeg;base64,{}", base64_encode(&j)),
        }),
        None => serde_json::Value::Null,
    };
    let _ = app.emit_to(
        "flyout",
        "flyout://behind",
        serde_json::json!({
            "x": sx - cx,
            "y": sy - cy,
            "w": sw,
            "h": sh,
            "luma": luma,
            "url": format!("data:image/jpeg;base64,{}", base64_encode(&jpg)),
            "sharp": sharp_json,
        }),
    );
}

/// The settled height of a self-sizing panel, if it has been open before.
#[cfg(windows)]
fn cached_flyout_h(kind: &str) -> Option<i32> {
    if !matches!(kind, "mixer" | "tray" | "ime") {
        return None;
    }
    if let Some(h) = FLYOUT_FIT_H
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(k, h)| k == kind && *h > 0)
        .map(|(_, h)| *h)
    {
        return Some(h);
    }
    // First open of this panel since launch: ask what it settled on last session
    // and seed the in-memory map, so the very first plate is already the right
    // height instead of growing into place once per boot.
    let h = crate::config::load()
        .flyout_heights
        .iter()
        .find(|(k, _)| k == kind)
        .map(|(_, h)| *h as i32)
        .filter(|h| *h > 0);
    if let Some(hh) = h {
        if let Ok(mut map) = FLYOUT_FIT_H.lock() {
            map.push((kind.to_string(), hh));
        }
    }
    h
}

/// Remember where a panel settled, so the next open starts there.
#[cfg(windows)]
fn remember_flyout_h(kind: &str, h: i32) {
    if !matches!(kind, "mixer" | "tray" | "ime") || h <= 0 {
        return;
    }
    let mut changed = false;
    if let Ok(mut map) = FLYOUT_FIT_H.lock() {
        match map.iter_mut().find(|(k, _)| k == kind) {
            Some(slot) => {
                changed = slot.1 != h;
                slot.1 = h;
            }
            None => {
                map.push((kind.to_string(), h));
                changed = true;
            }
        }
    }
    // Only when it actually moved: a panel that settles at the same height every
    // open must not rewrite the config file on every open. Off the UI thread —
    // this runs inside the fit path, right after a window move.
    if !changed {
        return;
    }
    let kind = kind.to_string();
    std::thread::spawn(move || {
        let mut cfg = crate::config::load();
        match cfg.flyout_heights.iter_mut().find(|(k, _)| k.as_str() == kind.as_str()) {
            Some(slot) => {
                if slot.1 == h as u32 {
                    return;
                }
                slot.1 = h as u32;
            }
            None => cfg.flyout_heights.push((kind, h as u32)),
        }
        let _ = crate::config::save(&cfg);
    });
}

/// Right-anchored above the clicked tray key, flipped below and clamped to the
/// monitor's work area when the panel would run off the top.
#[cfg(windows)]
fn place_flyout_raw(hwnd: isize, ax: i32, ay: i32, kind: &str) -> Option<(i32, i32, i32, i32)> {
    #[repr(C)]
    struct RcW {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    extern "system" {
        fn GetWindowRect(h: isize, r: *mut RcW) -> i32;
        fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    let mut rc = RcW { l: 0, t: 0, r: 0, b: 0 };
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return None;
    }
    // A height tween started by the *previous* panel is still walking the window
    // when the next key is pressed (the tray shrinking back to 150ms of grid
    // while the pointer already sits on the network key). It has its own target
    // and does not know the panel changed, so it drags the new plate down to the
    // old panel's height for its remaining steps. Cancelling the generation here
    // is what makes "the last panel's fit" stop at this show.
    FLYOUT_FIT_GEN.fetch_add(1, AtomicOrdering::SeqCst);
    // The monitor the anchor is on, work area only — the taskbar is not a
    // place to put a panel. Unknown monitor (a hot unplug mid-click) falls
    // back to no clamping rather than a made-up rect.
    let (wl, wt, wr, wb, scale) = match crate::platform::monitors::from_point(ax, ay) {
        Some(m) => (
            m.work_x,
            m.work_y,
            m.work_x + m.work_width,
            m.work_y + m.work_height,
            m.scale() as f64,
        ),
        None => (i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4, 1.0),
    };
    // Back to the panel width on every show: the last surface to close may have
    // been a 224px menu, and the page stretches to whatever the window is.
    let width_css = if kind == "tray" { FLYOUT_TRAY_W } else { FLYOUT_W };
    let pw = (width_css * scale).round() as i32;
    // Panel height on every show: the behind snapshot is grabbed at this rect,
    // and fit only shrinks towards the fixed bottom edge afterwards. A panel that
    // sized itself last time opens at that size, so the first frame the user sees
    // is already the settled one; `FLYOUT_H` is only the cold-start guess.
    let ph = cached_flyout_h(kind).unwrap_or_else(|| (FLYOUT_H * scale).round() as i32);
    // `ay` is the DOCK WINDOW's top edge (`tray_key_anchor` returns the bar's
    // own rect), and that window is taller than the glass inside it: measured
    // 16px of transparent headroom at the top, reserved so a hovered icon can
    // magnify upward. Measuring from the window put the plate 16px further off
    // than the number said — the user read ~26px and asked for half. Anchoring
    // to the capsule instead makes `gap` mean exactly what it says on screen.
    let head = (DOCK_CAPSULE_TOP_CSS * scale).round() as i32;
    let gap = (10.0 * scale).round() as i32;
    // Centred on the clicked key and floating `gap` above the dock's *capsule*;
    // a dock against the top of the screen gets the panel below it instead,
    // where the transparent headroom is at the bottom of that same window.
    let mut x = ax - pw / 2;
    let mut y = ay + head - ph - gap;
    if y < wt {
        y = ay + gap;
    }
    x = x.max(wl);
    if x + pw > wr {
        x = (wr - pw).max(wl);
    }
    y = y.max(wt);
    if y + ph > wb {
        y = (wb - ph).max(wt);
    }
    // SWP_NOACTIVATE, and topmost rather than no-zorder: reading
    // the hidden icons opens the shell's own overflow for a moment, and that
    // island is a topmost window. A plain flyout loses the stacking race and
    // the user sees Windows' popup sitting on our glass.
    unsafe {
        SetWindowPos(hwnd, -1, x, y, pw, ph, 0x0010); // HWND_TOPMOST
    }
    Some((x, y, pw, ph))
}

/// Click-away for the flyout. The dock's window never takes focus, so the page's
/// own `blur` does not always fire; poll the mouse the same way the launchpad's
/// guard does, and only while a flyout is on screen.
///
/// Foreground alone cannot be the test: the flyout is a frameless tool window
/// shown from a non-activating dock click, so `GetForegroundWindow()` often never
/// becomes it. Polling that hid every panel ~600 ms after opening it - the tray
/// list had barely drawn itself before it was gone.
#[cfg(windows)]
fn spawn_flyout_guard() {
    use std::time::Duration;
    static SPAWNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if SPAWNED.set(()).is_err() {
        return;
    }
    #[repr(C)]
    struct Pt {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Rc {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
        fn GetCursorPos(p: *mut Pt) -> i32;
        fn GetWindowRect(h: isize, r: *mut Rc) -> i32;
    }
    unsafe fn click_outside(h: isize) -> bool {
        // Bit 15 is "down right now", bit 0 is "went down since the last call".
        // The held bit alone misses a short click that starts and finishes
        // between two polls, which is how a panel survived a click-away.
        let pressed = |vk: i32| (GetAsyncKeyState(vk) as u16 & 0x8001) != 0;
        let held = pressed(0x01) || pressed(0x02);
        if !held {
            return false;
        }
        let mut p = Pt { x: 0, y: 0 };
        let mut r = Rc {
            l: 0,
            t: 0,
            r: 0,
            b: 0,
        };
        if GetCursorPos(&mut p) == 0 || GetWindowRect(h, &mut r) == 0 {
            return false;
        }
        let outside = p.x < r.l || p.x >= r.r || p.y < r.t || p.y >= r.b;
        if !outside {
            return false;
        }
        // A press on a dock tray key toggles/switches the panel through the
        // dock's button-up handler. Hiding here would race that handler and
        // swallow the click.
        !crate::dock_native::tray_key_at_screen(p.x, p.y)
    }
    let _ = std::thread::Builder::new()
        .name("nextdesktop-flyout-guard".into())
        .spawn(move || {
            loop {
                // Read the flag while holding the lock `mark_flyout_shown` takes
                // before it notifies, so a show that lands between the read and
                // the wait cannot be missed. A held button-down is caught as long
                // as the tick is shorter than a real click, so an open panel
                // polls tightly.
                let idle = FLYOUT_GUARD_MU
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let open = FLYOUT_OPEN.load(AtomicOrdering::SeqCst);
                let budget = Duration::from_millis(if open { 25 } else { 1500 });
                let _ = FLYOUT_GUARD_CV.wait_timeout(idle, budget);
                if !FLYOUT_OPEN.load(AtomicOrdering::SeqCst) {
                    continue;
                }
                let h = FLYOUT_HWND.load(AtomicOrdering::SeqCst);
                if h == 0 {
                    FLYOUT_OPEN.store(false, AtomicOrdering::SeqCst);
                    continue;
                }
                let shown_for = FLYOUT_SHOWN_AT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .map(|t| t.elapsed())
                    .unwrap_or(Duration::from_secs(9));
                // The click that opened this panel is already spent by
                // `mark_flyout_shown`; this short window only covers the button
                // still being physically down when the show happened. Don't read
                // the key state here — a click-away inside these milliseconds has
                // to still be pending when the grace ends, not be eaten.
                if shown_for < Duration::from_millis(250) {
                    continue;
                }
                // Reading the hidden icons means opening the shell's own
                // overflow for a moment. Do not dismiss our panel during that
                // window - it would hide the very panel the click asked for -
                // but also do not take the foreground back: the shell tears the
                // island's content down the instant it loses it, and the read
                // came home with nothing. Our panel does not need the stacking
                // race any more, because the helper parks the island off screen
                // and makes it transparent for the whole trip.
                let tray = FLYOUT_KIND
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_deref()
                    == Some("tray");
                if tray && crate::tray_watch::reading() {
                    continue;
                }
                if unsafe { click_outside(h) } {
                    crate::blog("flyout: auto-hidden (click outside)");
                    hide_flyout();
                }
            }
        });
}

#[cfg(not(windows))]
fn spawn_flyout_guard() {}

/// The ~1.4 s WebView2 build is unavoidable; what is avoidable is paying it
/// *inside a tray-menu click*, which is why the first "显示 NextDesktop" froze the
/// whole UI. The main thread is idle a few seconds after `Ready` — warm the
/// window there instead, hidden (the builder is `visible(false)`), so the
/// first real open is just a show.
pub fn prewarm_settings() {
    let Some(app) = current_app() else {
        return;
    };
    match ensure_settings(&app) {
        Ok(()) => crate::blog("settings prewarm: hidden window built"),
        Err(e) => crate::blog(&format!("settings prewarm failed — {e}")),
    }
}

/// Bring the settings UI to the front (dock context menu): the main
/// window hosts the real settings cards. Created here on first use — see
/// `ensure_settings` for why it is no longer part of startup.
pub fn open_settings_panel() {    if let Some(app) = current_app() {
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(e) = ensure_settings(&app2) {
                crate::blog(&format!("settings window: create failed — {e}"));
                return;
            }
            if let Some(w) = app2.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
}

/// The settings window, on demand.
///
/// It used to be declared in `tauri.conf.json`, which builds it (and its
/// WebView2) inside `.build()` — before `setup` even runs. Measured: 1391 ms of
/// a 2033 ms launch went to a window most launches never open. Own builder
/// rather than `ensure_window`, because this one is a full settings app: real
/// window controls, real resizing, per-pixel alpha.
pub fn ensure_settings(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window("main").is_some() {
        return Ok(());
    }
    let began = std::time::Instant::now();
    let mut builder = tauri::webview::WebviewWindowBuilder::new(
        app,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("NextDesktop 设置")
    .inner_size(980.0, 720.0)
    .min_inner_size(720.0, 520.0)
    .resizable(true)
    // Frameless + per-pixel alpha, exactly like the launchpad and the panel:
    // the page draws the rounded liquid-glass shell (and paints the current
    // wallpaper, blurred, behind it), so the window has to show the desktop in
    // the four corner notches instead of a rectangle of dark grey. The title
    // bar is drawn by the page now — a native one cannot be transparent.
    .decorations(false)
    .transparent(true)
    // A REAL window, unlike every desktop surface: it takes a taskbar slot and
    // must stay in Alt+Tab / Task View. `skip_taskbar(true)` used to be here and
    // it calls `ITaskbarList::DeleteTab`, which removes the window from BOTH
    // lists — the "设置界面在任务栏没图标、Alt+Tab 也找不到" report. The
    // process now carries its own AppUserModelID, so the button groups under
    // NextDesktop with the app icon instead of showing a stray "Tauri App".
    // The page paints a dark shell; without this the WebView's default white
    // surface is visible for the first frame (reported as a white flash when
    // settings is opened).
    .background_color(tauri::window::Color(0, 0, 0, 0))
    // Built hidden: the first opening used to pay the whole WebView2 build
    // (~1.4 s of frozen UI) inside the tray-menu click handler. With the
    // post-startup prewarm below it is normally created long before anyone
    // asks for it, and when it is not, at least no half-drawn frame is ever
    // visible — `open_settings_panel` shows it when it is ready.
    .visible(false)
    .shadow(false);
    // Taskbar / Alt+Tab icons come from the window's own small icon; without
    // this the shell falls back to the generic Tauri glyph.
    if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../../icons/icon.png")) {
        builder = builder.icon(icon).map_err(|e| e.to_string())?;
    }
    let built = builder.build();
    match built {
        Ok(ref window) => {
            #[cfg(windows)]
            {
                windows::remove_border(window);
                windows::make_webview_transparent(window);
            }
            crate::blog(&format!(
                "settings window: created on demand in {}ms",
                began.elapsed().as_millis()
            ));
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Bottom-most engine surface: wallpaper + FX canvas + the interactive boxes.
pub fn ensure_wallpaper(app: &AppHandle) -> Result<(), String> {
    ensure_window(
        app,
        "wallpaper",
        "wallpaper.html",
        1280.0,
        720.0,
        true,
        false,
        true,
    )
}

/// Keep the wallpaper surface attached to `SHELLDLL_DefView`.
///
/// A child window is destroyed together with its parent, so an Explorer restart
/// takes the wallpaper surface down with it. Both halves of that failure are
/// repaired here, on the shell worker's 2-second tick:
///
/// * the HWND is gone → rebuild the window and re-place it, or
/// * the HWND is alive but no longer parented to DefView (Explorer rebuilt the
///   view and dropped our child into the desktop root) → adopt again.
///
/// Without this the desktop goes blank on the first Explorer crash and never
/// recovers.
/// Set while a rebuild is in flight: the dead window has been asked to destroy,
/// and the next tick creates the replacement.
#[cfg(windows)]
static REBUILD_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
pub fn ensure_desktop_adopted() {
    use std::sync::atomic::Ordering;
    if !adopt_requested() || !windows::adopt_session() {
        return;
    }
    let Some(app) = current_app() else {
        return;
    };

    // Stage 2 of the rebuild. `destroy()` does not remove Tauri's registry entry
    // synchronously, so creating the window in the same tick silently no-ops
    // (`ensure_wallpaper` returns early on `get_webview_window().is_some()`) and
    // the loop rebuilds forever without ever producing a window. Waiting one
    // tick for the entry to disappear is what makes the rebuild real.
    if REBUILD_PENDING.load(Ordering::SeqCst) {
        if app.get_webview_window("wallpaper").is_some() {
            return;
        }
        REBUILD_PENDING.store(false, Ordering::SeqCst);
        let app2 = app.clone();
        if let Err(e) = app.run_on_main_thread(move || {
            if let Err(e) = ensure_wallpaper(&app2) {
                crate::blog(&format!("adopt: 重建壁纸窗口失败 {e}"));
                return;
            }
            match app2.get_webview_window("wallpaper") {
                Some(w) => {
                    windows::place_wallpaper_bottom(&app2, &w);
                    crate::blog("adopt: 壁纸窗口已重建");
                }
                None => crate::blog("adopt: 重建后仍无窗口"),
            }
        }) {
            crate::blog(&format!("adopt: 主线程派发失败 {e}"));
        }
        return;
    }

    let hwnd = app
        .get_webview_window("wallpaper")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
        .unwrap_or(0);

    if hwnd == 0 || !windows::hwnd_alive(hwnd) {
        crate::blog("adopt: 壁纸窗口随 DefView 一起销毁 — 准备重建");
        set_adopt_active(false);
        REBUILD_PENDING.store(true, Ordering::SeqCst);
        let app2 = app.clone();
        if let Err(e) = app.run_on_main_thread(move || {
            if let Some(w) = app2.get_webview_window("wallpaper") {
                let _ = w.destroy();
            }
        }) {
            crate::blog(&format!("adopt: destroy 派发失败 {e}"));
        }
        return;
    }
    if windows::is_adopted(hwnd) {
        return;
    }
    // Explorer rebuilt the view; we were dropped back to the desktop root.
    match windows::adopt_into_desktop(hwnd) {
        Ok(msg) => crate::blog(&format!("adopt: 掉出 DefView，已重新挂载 -> {msg}")),
        Err(e) => crate::blog(&format!("adopt: 重新挂载失败 {e}")),
    }
}

#[cfg(not(windows))]
pub fn ensure_desktop_adopted() {}
