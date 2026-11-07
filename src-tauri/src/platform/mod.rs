#[cfg(windows)]
mod media;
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
    current_wallpaper_path, pid_alive, power_status, raise_taskbar, set_wallpaper_viewport,
    taskbar_accent_set, taskbar_autohide_set,
};
#[cfg(windows)]
pub use windows::{
    adopt_active, adopt_into_desktop, adopt_requested, find_defview, is_adopted, set_adopt_active,
    unadopt_from_desktop,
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
    is_enabled, notify_cursor_moved, point_in_box, set_enabled, set_menu_open, set_override,
    set_rects, start, HitRect,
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
        let _ = app.emit("desktop://icons", serde_json::json!({ "hidden": hidden }));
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
        "wallpaper" => "NexDesk Wallpaper",
        "start" => "NexDesk Start",
        _ => "NexDesk",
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
        let want: Vec<u16> = "NexDesk Start".encode_utf16().collect();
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
    }
    // The desktop under the launchpad is NexDesk's OWN non-activating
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
        .name("nexdesk-start-guard".into())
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
                if fg == hwnd {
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
    // the dock thread deadlocked the whole app (NexDesk 未响应).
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
            crate::blog("corners: no own NexDesk Start window");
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
            let dir = std::env::temp_dir().join("nexdesk-corners");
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
                        let dir = std::env::temp_dir().join("nexdesk-corners");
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
    let _ = w.show();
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
const FLYOUT_RADIUS_CSS: f64 = 18.0;

static FLYOUT_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static FLYOUT_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// When the flyout was shown — a click-away guard needs to know whether the
/// panel has had time to take focus yet.
#[cfg(windows)]
static FLYOUT_SHOWN_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// When the guard last auto-hid it. The dock's own click steals focus a beat
/// before the click handler runs, so without this the guard hides the panel and
/// the very same click re-opens it.
#[cfg(windows)]
static FLYOUT_AUTOHIDE_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// Which panel the flyout is showing ("net", "tray", …).
#[cfg(windows)]
static FLYOUT_KIND: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// True while the flyout carries a context menu rather than a panel. A panel is
/// anchored to the key that opened it and grows upward; a menu sits under the
/// pointer and grows down and to the right, so the two need different anchors
/// when the page reports its measured size.
#[cfg(windows)]
static FLYOUT_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The click-away guard sleeps 1.5 s while nothing is open, so a show has to be
/// able to cut that sleep short — otherwise the first second and a half of a
/// freshly opened panel is unwatched and its first click-away is swallowed.
#[cfg(windows)]
static FLYOUT_GUARD_MU: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(windows)]
static FLYOUT_GUARD_CV: std::sync::Condvar = std::sync::Condvar::new();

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
            windows::disable_window_rounding(&w);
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
    #[cfg(windows)]
    {
        // The guard hid us a moment ago because this same click took focus away.
        let since_autohide = FLYOUT_AUTOHIDE_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|t| t.elapsed())
            .unwrap_or(std::time::Duration::from_secs(9));
        if since_autohide < std::time::Duration::from_millis(450) {
            return;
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
    if w.is_visible().unwrap_or(false) {
        hide_flyout();
        return;
    }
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
        place_flyout_raw(h, ax, ay);
        windows::apply_round_region(h, FLYOUT_RADIUS_CSS);
        mark_flyout_shown(kind, false);
        let _ = w.show();
        let _ = w.set_focus();
        windows::repair_transparent_surface(&w);
    }
    crate::blog(&format!("flyout: show {kind} @({ax},{ay})"));
    let _ = app.emit_to("flyout", "flyout://open", kind.to_string());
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
        place_menu_raw(h, x, y);
        windows::apply_round_region(h, FLYOUT_RADIUS_CSS);
        mark_flyout_shown("menu", true);
        let _ = w.show();
        let _ = w.set_focus();
        windows::repair_transparent_surface(&w);
        let _ = app.emit_to("flyout", "flyout://open", "menu");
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
fn place_menu_raw(hwnd: isize, ax: i32, ay: i32) {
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
    let ph = rc.b - rc.t;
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

/// Hide it, from any thread. Raw `ShowWindow`, like `hide_start_menu`: the
/// caller is usually the page's own IPC thread or the guard.
pub fn hide_flyout() {
    #[cfg(windows)]
    {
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
pub fn fit_flyout(height_css: f64) {
    let Some(app) = current_app() else {
        return;
    };
    let _ = app.run_on_main_thread(move || fit_flyout_on_main(height_css));
}

fn fit_flyout_on_main(height_css: f64) {
    #[cfg(windows)]
    {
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
        if (want_h - (rc.b - rc.t)).abs() < 2 {
            return;
        }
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
        unsafe {
            SetWindowPos(h, 0, x, y, want_w, want_h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        // The clip region was built from the old client rect and does not follow
        // the window; re-cut it or the corners keep the previous height.
        windows::apply_round_region(h, FLYOUT_RADIUS_CSS);
    }
    #[cfg(not(windows))]
    let _ = height_css;
}

/// Right-anchored above the clicked tray key, flipped below and clamped to the
/// monitor's work area when the panel would run off the top.
#[cfg(windows)]
fn place_flyout_raw(hwnd: isize, ax: i32, ay: i32) {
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
        return;
    }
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
    let pw = (FLYOUT_W * scale).round() as i32;
    let ph = rc.b - rc.t;
    let gap = (10.0 * scale).round() as i32;
    // Centred on the clicked key and sitting `gap` above the dock's top edge;
    // a dock against the top of the screen gets the panel below it instead.
    let mut x = ax - pw / 2;
    let mut y = ay - ph - gap;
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
        p.x < r.l || p.x >= r.r || p.y < r.t || p.y >= r.b
    }
    let _ = std::thread::Builder::new()
        .name("nexdesk-flyout-guard".into())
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
                    let _ = FLYOUT_AUTOHIDE_AT
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(std::time::Instant::now());
                    crate::blog("flyout: auto-hidden (click outside)");
                    hide_flyout();
                }
            }
        });
}

#[cfg(not(windows))]
fn spawn_flyout_guard() {}

/// The ~1.4 s WebView2 build is unavoidable; what is avoidable is paying it
/// *inside a tray-menu click*, which is why the first "显示 NexDesk" froze the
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
    let built = tauri::webview::WebviewWindowBuilder::new(
        app,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("NexDesk")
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
    // The settings app is part of the shell, not a document window: it must not
    // take a taskbar slot. It was the one surface without this flag, which is
    // why "NexDesk" appeared in the taskbar the moment settings was opened.
    // `hide_from_taskbar` below is the durable half — see its note.
    .skip_taskbar(true)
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
    .shadow(false)
    .build();
    match built {
        Ok(ref window) => {
            #[cfg(windows)]
            {
                windows::hide_from_taskbar(window);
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
