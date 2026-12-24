//! Display-topology watcher: reacts to resolution / monitor changes at
//! runtime instead of only at launch.
//!
//! Win32 broadcasts `WM_DISPLAYCHANGE` to every top-level window after the
//! desktop resolution or the monitor layout changes. A message-only window
//! (`HWND_MESSAGE`) is not a broadcast target, so this listens on a real
//! hidden zero-size popup.
//!
//! `WM_SETTINGCHANGE` is deliberately NOT handled here: every
//! `SystemParametersInfoW(SPI_SETDESKWALLPAPER)` broadcasts it, and remounting
//! the weather overlay on each wallpaper switch re-triggered itself in a loop.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Emitter, Manager};

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type LRESULT = isize;
#[allow(non_camel_case_types)]
type WPARAM = usize;
#[allow(non_camel_case_types)]
type BOOL = i32;
#[allow(non_camel_case_types)]
type HINSTANCE = isize;
#[allow(non_camel_case_types)]
type HICON = isize;
#[allow(non_camel_case_types)]
type HCURSOR = isize;
#[allow(non_camel_case_types)]
type HBRUSH = isize;
#[allow(non_camel_case_types)]
type HMENU = isize;

const WM_DESTROY: u32 = 0x0002;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClass {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn RegisterClassW(wc: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        hinstance: HINSTANCE,
        param: *mut std::ffi::c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32) -> BOOL;
    fn TranslateMessage(msg: *const Msg) -> BOOL;
    fn DispatchMessageW(msg: *const Msg) -> LRESULT;
    fn PostQuitMessage(code: i32);
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

static APP: OnceLock<AppHandle> = OnceLock::new();
static WATCH_HWND: AtomicIsize = AtomicIsize::new(0);
/// Last layout we acted on. `WM_DISPLAYCHANGE` fires once per top-level
/// window per monitor, so the same change arrives many times in a row.
static LAYOUT: Mutex<Option<String>> = Mutex::new(None);

unsafe extern "system" fn watch_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            crate::blog(&format!("display watch: WM_DISPLAYCHANGE bpp={wparam}"));
            if let Some(app) = APP.get() {
                on_display_change(app);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Re-fit every surface that assumed the previous desktop geometry.
fn on_display_change(app: &AppHandle) {
    crate::platform::monitors::invalidate();
    let summary = crate::platform::monitors::summary();
    {
        let Ok(mut last) = LAYOUT.lock() else { return };
        if last.as_deref() == Some(summary.as_str()) {
            return;
        }
        *last = Some(summary.clone());
    }
    crate::blog(&format!("display change: {summary}"));

    let (vx, vy, vw, vh) = crate::platform::monitors::virtual_bounds();

    // Engine wallpaper window spans the whole desktop — re-fit it. Hidden in
    // system-wallpaper mode, where re-showing it would cover the icons.
    if let Some(w) = app.get_webview_window("wallpaper") {
        if w.is_visible().unwrap_or(false) {
            super::windows::place_wallpaper_bottom(app, &w);
        }
    }

    // Native weather overlay: keep its buffer, stretch to the new bounds.
    // Lock released before anything that could take it again.
    let state = app.state::<crate::AppState>();
    {
        let mut rain = state.rain.lock().unwrap();
        if rain.is_running() {
            let _ = rain.rematch_display((vx, vy, vw, vh));
        }
    }

    // The native dock is a top-level window too, so it gets this broadcast
    // directly and re-anchors on ITS OWN thread (dock_wnd_proc). Reposing the
    // layered window from here would paint cross-thread.

    // Desktop boxes: absolute px over the wallpaper window, so a smaller
    // desktop strands the right/bottom ones off-screen. The webview maps
    // physical px by the DPI of the display it renders on.
    let scale = app
        .get_webview_window("wallpaper")
        .as_ref()
        .and_then(|w| w.hwnd().ok())
        .and_then(|h| crate::platform::monitors::from_hwnd(h.0 as isize))
        .unwrap_or_else(crate::platform::monitors::primary)
        .scale();
    let moved =
        crate::desktop_boxes::clamp_to_desktop(vw as f64 / scale as f64, vh as f64 / scale as f64);
    if moved > 0 {
        crate::blog(&format!("display change: {moved} boxes pulled on-screen"));
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }

    // Desktop widgets use the same absolute window coordinates and the same
    // stranding failure.
    let wmoved =
        crate::widgets::clamp_to_desktop(vw as f64 / scale as f64, vh as f64 / scale as f64);
    if wmoved > 0 {
        crate::blog(&format!(
            "display change: {wmoved} widgets pulled on-screen"
        ));
        let _ = app.emit("widgets://changed", serde_json::json!({}));
    }

    // Frontend surfaces (FX canvas, boxes) measure from the webview, so they
    // need an explicit nudge to re-read the new size.
    let _ = app.emit(
        "nextdesktop://display",
        serde_json::json!({
            "summary": summary,
            "x": vx,
            "y": vy,
            "width": vw,
            "height": vh,
            "monitors": crate::platform::monitors::all().len(),
        }),
    );
}

/// Start the listener. Idempotent: a second call is a no-op.
pub fn start(app: &AppHandle) {
    if WATCH_HWND.load(Ordering::SeqCst) != 0 {
        return;
    }
    let _ = APP.set(app.clone());
    // Prime the dedupe key with the launch layout, so the first spurious
    // broadcast (happens on some drivers) costs nothing.
    if let Ok(mut last) = LAYOUT.lock() {
        *last = Some(crate::platform::monitors::summary());
    }
    std::thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name = wide("NextDesktopDisplayWatch");
        let wc = WndClass {
            style: 0,
            lpfn_wnd_proc: Some(watch_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinstance,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            crate::blog("display watch: RegisterClassW failed");
            return;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            0,
            0,
            hinstance,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            crate::blog("display watch: CreateWindowExW failed");
            return;
        }
        WATCH_HWND.store(hwnd, Ordering::SeqCst);
        crate::blog(&format!(
            "display watch listening | {}",
            crate::platform::monitors::summary()
        ));
        let mut msg = std::mem::zeroed::<Msg>();
        loop {
            let got = GetMessageW(&mut msg, 0, 0, 0);
            if got <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        WATCH_HWND.store(0, Ordering::SeqCst);
        crate::blog("display watch stopped");
    });
}
