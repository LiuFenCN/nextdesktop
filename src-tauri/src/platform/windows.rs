//! Windows desktop-layer helpers.
//!
//! IMPORTANT: WebView2 child-of-desktop (SetParent Progman) often does NOT
//! paint and can freeze the UI. Default path uses normal top-level windows.
//! Desktop attach is optional and must never run on every FX config change.

use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::AppState;

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type WPARAM = usize;
#[allow(non_camel_case_types)]
type LRESULT = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;

const WM_SPAWN_WORKERW: u32 = 0x052C;
const GW_HWNDNEXT: u32 = 5;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const HWND_BOTTOM: HWND = 1;
const HWND_TOPMOST: HWND = -1;
const HWND_NOTOPMOST: HWND = -2;
const HWND_TOP: HWND = 0;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TRANSPARENT: isize = 0x0000_0020;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_LAYERED: isize = 0x0008_0000;
const WS_EX_NOACTIVATE: isize = 0x0800_0000;

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: HWND,
        hwnd_child_after: HWND,
        lpsz_class: *const u16,
        lpsz_window: *const u16,
    ) -> HWND;
    fn GetClassNameW(hwnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn EnumChildWindows(
        hwnd_parent: HWND,
        lp_enum_func: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        l_param: LPARAM,
    ) -> BOOL;
    fn SetWindowRgn(hwnd: HWND, hrgn: *mut std::ffi::c_void, redraw: i32) -> i32;
    fn GetWindow(hwnd: HWND, ucmd: u32) -> HWND;
    fn GetShellWindow() -> HWND;
    fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn SetParent(hwnd_child: HWND, hwnd_new_parent: HWND) -> HWND;
    fn SetWindowPos(
        hwnd: HWND,
        hwnd_insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> BOOL;
    fn ShowWindow(hwnd: HWND, n_cmd_show: i32) -> BOOL;
    fn EnumWindows(
        lp_enum_func: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, n_index: i32, dw_new_long: isize) -> isize;
    fn SetForegroundWindow(hwnd: HWND) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut std::ffi::c_void;
}

fn apply_click_through(hwnd: HWND, enabled: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut ex = ex | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if enabled {
            ex |= WS_EX_TRANSPARENT;
        } else {
            ex &= !WS_EX_TRANSPARENT;
        }
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
    }
}

fn focus_main_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_always_on_top(true);
        let _ = main.set_focus();
        if let Some(hwnd) = hwnd_to_tauri(&main) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
        // Drop topmost after bring-to-front so it doesn't stay over other apps forever.
        // Keep it topmost over FX click-through anyway — FX is click-through so OK.
        let _ = HWND_NOTOPMOST;
        let _ = HWND_TOP;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn valid(hwnd: HWND) -> Option<HWND> {
    if hwnd == 0 {
        None
    } else {
        Some(hwnd)
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn find_progman() -> Option<HWND> {
    let class = wide("Progman");
    valid(unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) })
}

fn find_shell_defview(parent: HWND) -> Option<HWND> {
    let class = wide("SHELLDLL_DefView");
    valid(unsafe { FindWindowExW(parent, 0, class.as_ptr(), std::ptr::null()) })
}

fn find_workerw() -> Option<HWND> {
    let class = wide("WorkerW");
    valid(unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) })
}

unsafe extern "system" fn enum_workerw_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if find_shell_defview(hwnd).is_some() {
        let slot = lparam as *mut Option<HWND>;
        if !slot.is_null() {
            *slot = Some(hwnd);
        }
    }
    1
}

fn spawn_workerw_once() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(progman) = find_progman() {
        unsafe {
            let _ = SendMessageW(progman, WM_SPAWN_WORKERW, 0x0D, 0x0C);
        }
    }
}

fn resolve_desktop_parent() -> (&'static str, Option<HWND>) {
    if let Some(progman) = find_progman() {
        return ("progman_child", Some(progman));
    }
    spawn_workerw_once();

    let workerw_with_icons: Option<HWND> = unsafe {
        let mut slot: Option<HWND> = None;
        let _ = EnumWindows(
            Some(enum_workerw_proc),
            &mut slot as *mut Option<HWND> as LPARAM,
        );
        slot
    };

    if let Some(icons_w) = workerw_with_icons {
        if let Some(next) = valid(unsafe { GetWindow(icons_w, GW_HWNDNEXT) }) {
            return ("workerw_sibling", Some(next));
        }
        return ("workerw_sibling", Some(icons_w));
    }

    if let Some(w) = find_workerw() {
        return ("workerw_sibling", Some(w));
    }

    let shell = unsafe { GetShellWindow() };
    if let Some(s) = valid(shell) {
        return ("workerw_sibling", Some(s));
    }

    ("none", None)
}

fn hwnd_to_tauri(window: &WebviewWindow) -> Option<HWND> {
    window.hwnd().ok().map(|h| h.0 as HWND)
}

fn fit_window_to_primary(app: &AppHandle, window: &WebviewWindow) {
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let size = monitor.size();
        let scale = monitor.scale_factor();
        let physical = tauri::PhysicalSize::new(size.width, size.height);
        let _ = window.set_size(physical);
        let _ = window.set_position(tauri::PhysicalPosition::new(
            monitor.position().x,
            monitor.position().y,
        ));
        let _ = scale;
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const SPI_GETWORKAREA: u32 = 0x0030;

#[link(name = "user32")]
extern "system" {
    fn SystemParametersInfoW(
        ui_action: u32,
        ui_param: u32,
        pv_param: *mut std::ffi::c_void,
        f_win_ini: u32,
    ) -> BOOL;
}

fn work_area() -> Option<(i32, i32, u32, u32)> {
    let m = super::monitors::primary();
    if m.work_width <= 0 || m.work_height <= 0 {
        return None;
    }
    Some((
        m.work_x,
        m.work_y,
        m.work_width as u32,
        m.work_height as u32,
    ))
}

// Win11 rounds top-level window corners by default — the wallpaper layer
// must reach the screen corners.
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attr: u32,
        value: *const u32,
        size: u32,
    ) -> i32;
}

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_DONOTROUND: u32 = 1;

fn disable_round_corners(hwnd: HWND) {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_DONOTROUND,
            4,
        );
    }
}

/// Bring the taskbar back to the top of the topmost band. Full-screen layers
/// (wallpaper, native rain) are also topmost and get created later, which can
/// bury the taskbar inside that band — re-asserting its z-order fixes it.
pub fn raise_taskbar() {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray != 0 {
        unsafe {
            let _ = SetWindowPos(
                tray,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

/// Is `pid` still running? Distinguishes a crashed previous instance (repair
/// the desktop) from one that is still alive (never take the desktop away
/// from it). A process we cannot open counts as gone.
pub fn pid_alive(pid: u32) -> bool {
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE
    }
}

/// `(has_battery, percent, on_ac)` — the crate's only `GetSystemPowerStatus`
/// call site, shared by the dock's system area, its battery command and the
/// power-saver pause. Desktop PCs report `NO_SYSTEM_BATTERY`, so `has_battery`
/// is false there and callers skip the battery UI entirely.
pub fn power_status() -> (bool, u8, bool) {
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        reserved: u8,
        battery_seconds: u32,
        full_seconds: u32,
    }
    const NO_BATTERY: u8 = 128;
    const ON_AC: u8 = 1;
    const UNKNOWN_PERCENT: u8 = 255;
    let mut sps = SystemPowerStatus {
        ac_line: 0,
        battery_flag: NO_BATTERY,
        battery_percent: 0,
        reserved: 0,
        battery_seconds: 0,
        full_seconds: 0,
    };
    if unsafe { GetSystemPowerStatus(&mut sps) } == 0 {
        return (false, 0, true);
    }
    let percent = if sps.battery_percent == UNKNOWN_PERCENT {
        0
    } else {
        sps.battery_percent.min(100)
    };
    (
        sps.battery_flag != NO_BATTERY,
        percent,
        sps.ac_line == ON_AC,
    )
}

/// Running off AC on a machine that actually has a battery. Desktop PCs
/// report `NO_SYSTEM_BATTERY` and never qualify, so the power-saver toggle
/// stays harmless on them.
pub fn on_battery() -> bool {
    let (has_battery, _, on_ac) = power_status();
    has_battery && !on_ac
}

/// Current OS wallpaper path (HKCU\Control Panel\Desktop\WallPaper).
pub fn current_wallpaper_path() -> Option<String> {
    #[repr(C)]
    struct Rc {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut std::ffi::c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001;
    const RRF_RT_REG_SZ: u32 = 2;
    let sub = wide("Control Panel\\Desktop");
    let value = wide("WallPaper");
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            &mut size,
        )
    };
    if ok != 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Wallpaper-window WebView viewport, reported by the page for diagnostics.
pub fn set_wallpaper_viewport(w: u32, h: u32, dpr: f64) {
    if let Ok(mut g) = WALLPAPER_VIEWPORT.lock() {
        *g = (w, h, dpr);
    }
}

/// Sample the Win11 taskbar background color by printing the XAML layer
/// into a bitmap and taking the majority color of a horizontal scan line.
fn xaml_background_color(xaml: HWND) -> Option<u32> {
    extern "system" {
        fn PrintWindow(hwnd: HWND, hdc: *mut std::ffi::c_void, flags: u32) -> i32;
        fn CreateCompatibleDC(hdc: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn DeleteDC(hdc: *mut std::ffi::c_void) -> i32;
        fn CreateCompatibleBitmap(hdc: *mut std::ffi::c_void, w: i32, h: i32) -> HWND;
        fn DeleteObject(obj: HWND) -> i32;
        fn SelectObject(hdc: *mut std::ffi::c_void, obj: HWND) -> HWND;
        fn GetPixel(hdc: *mut std::ffi::c_void, x: i32, y: i32) -> u32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
        fn ReleaseDC(hwnd: HWND, hdc: *mut std::ffi::c_void) -> i32;
        fn GetDC(hwnd: HWND) -> *mut std::ffi::c_void;
    }
    const PW_RENDERFULLCONTENT: u32 = 2;
    let mut rc = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(xaml, &mut rc) } == 0 {
        return None;
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    unsafe {
        let screen_dc = GetDC(0);
        let mem = CreateCompatibleDC(screen_dc);
        if mem.is_null() {
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        let old = SelectObject(mem, bmp);
        let ok = PrintWindow(xaml, mem, PW_RENDERFULLCONTENT);
        let mut key: Option<u32> = None;
        if ok != 0 {
            // Majority color of a mid-height scan line = taskbar background.
            let y = h / 2;
            let mut counts: std::collections::HashMap<u32, usize> = Default::default();
            for x in (0..w).step_by(4) {
                let c = GetPixel(mem, x, y);
                *counts.entry(c & 0x00FF_FFFF).or_insert(0) += 1;
            }
            if let Some((c, _)) = counts.iter().max_by_key(|(_, n)| **n) {
                key = Some(*c);
            }
        }
        let _ = SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
        key
    }
}

/// Color-key transparency: clip the taskbar background color out of the XAML
/// layer while icon pixels (different colors) survive. Experimental.
pub fn taskbar_colorkey_set(on: bool) -> Result<String, String> {
    let Some(xaml) = (|| {
        let class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
        if tray == 0 {
            return None;
        }
        let mut found: Option<HWND> = None;
        unsafe {
            let _ = EnumChildWindows(
                tray,
                Some(enum_xaml_child),
                &mut found as *mut Option<HWND> as LPARAM,
            );
        }
        found
    })() else {
        return Err("未找到 Win11 XAML 任务栏层".into());
    };
    unsafe {
        let ex = GetWindowLongPtrW(xaml, GWL_EXSTYLE);
        if on {
            let new_ex = ex | WS_EX_LAYERED;
            SetWindowLongPtrW(xaml, GWL_EXSTYLE, new_ex);
            let Some(key) = xaml_background_color(xaml) else {
                return Err("任务栏背景取色失败".into());
            };
            const LWA_COLORKEY: u32 = 1;
            extern "system" {
                fn SetLayeredWindowAttributes(
                    hwnd: HWND,
                    cr_key: u32,
                    b_alpha: u8,
                    dw_flags: u32,
                ) -> i32;
            }
            let ok = SetLayeredWindowAttributes(xaml, key, 0, LWA_COLORKEY);
            if ok == 0 {
                return Err(format!("色键设置失败(key=0x{key:06X})"));
            }
            Ok(format!(
                "色键透明已应用(背景色 0x{key:06X} 已抠出;图标应保留)"
            ))
        } else {
            SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
            Ok("色键透明已关闭".into())
        }
    }
}

/// Toggle the Windows taskbar auto-hide (ABM_SETAUTOHIDEBAR). Best-effort:
/// returns Err with the API result so callers can log it.
pub fn taskbar_autohide_set(on: bool) -> Result<(), String> {
    #[repr(C)]
    struct AppBarData {
        cb_size: u32,
        hwnd: HWND,
        u_callback_message: u32,
        u_edge: u32,
        rc: Rect,
        l_param: LPARAM,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHAppBarMessage(msg: u32, data: *mut AppBarData) -> usize;
    }
    const ABM_SETAUTOHIDEBAR: u32 = 0x0A;
    const ABE_BOTTOM: u32 = 3;
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return Err("未找到任务栏窗口".into());
    }
    let mut data = AppBarData {
        cb_size: std::mem::size_of::<AppBarData>() as u32,
        hwnd: tray,
        u_callback_message: 0,
        u_edge: ABE_BOTTOM,
        rc: Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        l_param: if on { 1 } else { 0 },
    };
    let ok = unsafe { SHAppBarMessage(ABM_SETAUTOHIDEBAR, &mut data) };
    if ok == 0 {
        return Err("系统拒绝了任务栏自动隐藏设置(可手动:设置→个性化→任务栏)".into());
    }
    Ok(())
}

/// Ground truth for the "seams" mystery: wallpaper window rect vs screen.
pub fn wallpaper_rect_debug(app: &AppHandle) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let (pw, ph) = physical_display();
    if let Some(window) = app.get_webview_window("wallpaper") {
        if let Some(hwnd) = hwnd_to_tauri(&window) {
            #[repr(C)]
            struct Rc {
                left: i32,
                top: i32,
                right: i32,
                bottom: i32,
            }
            extern "system" {
                fn GetWindowRect(hwnd: HWND, rect: *mut Rc) -> i32;
                fn GetDpiForWindow(hwnd: HWND) -> u32;
            }
            let mut rc = Rc {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let got = unsafe { GetWindowRect(hwnd, &mut rc) };
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            let _ = write!(
                out,
                "window rect=({},{})-({},{}) got={} dpi={} | screen={}x{} | w×h={}×{}",
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                got,
                dpi,
                pw,
                ph,
                rc.right - rc.left,
                rc.bottom - rc.top
            );
            if let Ok(g) = WALLPAPER_VIEWPORT.lock() {
                let (vw, vh, dpr) = *g;
                let _ = write!(out, " | viewport={}x{} dpr={}", vw, vh, dpr);
            }
        } else {
            let _ = write!(out, "wallpaper hwnd unavailable");
        }
    } else {
        let _ = write!(out, "wallpaper window not created");
    }
    // Dock window rect — for the "narrow dock / double border" diagnosis.
    if let Some(win) = app.get_webview_window("dock") {
        if let Some(hwnd) = win.hwnd().ok().map(|h| h.0 as isize) {
            extern "system" {
                fn GetWindowRect(h2: isize, rect: *mut Rect) -> i32;
                fn GetDpiForWindow(h2: isize) -> u32;
            }
            let mut rc = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 {
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let _ = write!(
                    out,
                    " | dock rect=({},{})-({},{}) w={} h={} dpi={}",
                    rc.left,
                    rc.top,
                    rc.right,
                    rc.bottom,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    dpi
                );
            }
        }
    }
    out
}

// --- Taskbar translucency (TranslucentTB-style) ---

const ACCENT_ENABLE_TRANSPARENTGRADIENT: u32 = 2;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
const ACCENT_DISABLED: u32 = 0;
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_FLAG_DRAW_ALL: u32 = 0x20 | 0x40 | 0x80 | 0x100;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    data: *mut std::ffi::c_void,
    size_of_data: usize,
}

#[link(name = "user32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HWND;
    fn GetProcAddress(module: HWND, name: *const u8) -> isize;
    fn GetLastError() -> u32;
    fn InvalidateRect(hwnd: HWND, rect: *const std::ffi::c_void, erase: i32) -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
}

/// Wallpaper-window WebView viewport, reported by the page for diagnostics.
static WALLPAPER_VIEWPORT: std::sync::Mutex<(u32, u32, f64)> =
    std::sync::Mutex::new((0, 0, 0.0));

static TASKBAR_MODE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static TASKBAR_THREAD: std::sync::Once = std::sync::Once::new();

type SetWCA = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

fn resolve_wca() -> Option<SetWCA> {
    let mod_name = wide("user32.dll");
    let module = unsafe { GetModuleHandleW(mod_name.as_ptr()) };
    if module == 0 {
        return None;
    }
    let proc_name = b"SetWindowCompositionAttribute\0";
    let addr = unsafe { GetProcAddress(module, proc_name.as_ptr()) };
    if addr == 0 {
        return None;
    }
    Some(unsafe { std::mem::transmute(addr) })
}

/// Apply the wanted accent to the taskbar. Returns false when the call is
/// rejected (some builds refuse TRANSPARENTGRADIENT — try blur/acrylic).
/// Idempotent: repeating the SAME state does not flicker.
fn apply_taskbar(tray: HWND, set_wca: SetWCA, mode: &str) -> bool {
    let state = match mode {
        "clear" => ACCENT_ENABLE_TRANSPARENTGRADIENT,
        "blur" => ACCENT_ENABLE_BLURBEHIND,
        "acrylic" => ACCENT_ENABLE_ACRYLICBLURBEHIND,
        _ => ACCENT_DISABLED,
    };
    let apply = |state: u32| -> i32 {
        let mut policy = AccentPolicy {
            accent_state: state,
            // TranslucentTB always draws with the full border-flag set.
            accent_flags: if state == ACCENT_DISABLED { 0 } else { ACCENT_FLAG_DRAW_ALL },
            // ABGR: 0x00000000 = fully transparent; blur/acrylic ignore it.
            gradient_color: 0x00000000,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            data: &mut policy as *mut AccentPolicy as *mut std::ffi::c_void,
            size_of_data: std::mem::size_of::<AccentPolicy>(),
        };
        unsafe { set_wca(tray, &mut data) }
    };
    if apply(state) != 0 {
        return true;
    }
    if state == ACCENT_ENABLE_TRANSPARENTGRADIENT {
        return apply(ACCENT_ENABLE_BLURBEHIND) != 0 || apply(ACCENT_ENABLE_ACRYLICBLURBEHIND) != 0;
    }
    false
}

/// Keep re-applying the accent: Win11's taskbar rebuilds itself and resets
/// composition attributes every few seconds — a one-shot call is silently
/// reverted, which is exactly why "it never looked transparent".
/// Apply (or clear) whole-window layered alpha on the taskbar — the only
/// in-process way to get "icons kept, background see-through" on Win11
/// without explorer injection.
fn taskbar_apply_alpha(tray: HWND, alpha: u8, enable: bool) -> bool {
    extern "system" {
        fn SetLayeredWindowAttributes(
            hwnd: HWND,
            cr_key: u32,
            b_alpha: u8,
            dw_flags: u32,
        ) -> i32;
    }
    const LWA_ALPHA: u32 = 2;
    unsafe {
        let ex = GetWindowLongPtrW(tray, GWL_EXSTYLE);
        let new_ex = if enable {
            ex | WS_EX_LAYERED
        } else {
            ex & !WS_EX_LAYERED
        };
        if new_ex != ex {
            SetWindowLongPtrW(tray, GWL_EXSTYLE, new_ex);
        }
        let a = if enable { alpha } else { 255 };
        SetLayeredWindowAttributes(tray, 0, a, LWA_ALPHA) != 0
    }
}

fn taskbar_reapply_loop() {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mode = match TASKBAR_MODE.lock() {
            Ok(g) => g.clone().unwrap_or_else(|| "off".into()),
            Err(_) => continue,
        };
        if mode == "off" {
            continue;
        }
        let class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
        if tray == 0 {
            continue;
        }
        if mode == "hidden" || mode == "clear" {
            let _ = taskbar_xaml_set_visible(false);
            let _ = set_plain_accent("clear");
            continue;
        }
        if let Some(rest) = mode.strip_prefix("alpha:") {
            let alpha: u8 = rest.parse().unwrap_or(150);
            let class = wide("Shell_TrayWnd");
            let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
            if tray != 0 {
                taskbar_apply_alpha(tray, alpha, true);
            }
            continue;
        }
        if mode == "blur" || mode == "acrylic" {
            let _ = taskbar_xaml_set_visible(false);
        }
        if let Some(set_wca) = resolve_wca() {
            let _ = apply_taskbar(tray, set_wca, &mode);
        }
    }
}

// --- Win11 XAML taskbar layer (DesktopWindowContentBridge) ---

unsafe extern "system" fn enum_xaml_child(hwnd: HWND, lp: LPARAM) -> BOOL {
    if class_name(hwnd) == "Windows.UI.Composition.DesktopWindowContentBridge" {
        let slot = lp as *mut Option<HWND>;
        if !slot.is_null() {
            *slot = Some(hwnd);
            return 0;
        }
    }
    1
}

/// Show/hide the Win11 XAML taskbar surface. Hidden, the wallpaper shows
/// through the whole strip (icons included in it disappear with it).
pub fn taskbar_xaml_set_visible(visible: bool) -> bool {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return false;
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumChildWindows(
            tray,
            Some(enum_xaml_child),
            &mut found as *mut Option<HWND> as LPARAM,
        );
    }
    let Some(xaml) = found else {
        return false;
    };
    unsafe {
        if visible {
            SetWindowRgn(xaml, std::ptr::null_mut(), 1);
        } else {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            SetWindowRgn(xaml, rgn, 1);
        }
    }
    true
}

/// Plain accent (no flags experiments): transparent gradient on the tray.
fn set_plain_accent(mode: &str) -> bool {
    let Some(set_wca) = resolve_wca() else {
        return false;
    };
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return false;
    }
    apply_taskbar(tray, set_wca, mode)
}

/// `mode`: "clear"/"hidden" (wallpaper through), "blur", "acrylic", "off".
/// Win11 fact (user-verified): everything visible requires the XAML layer
/// (DesktopWindowContentBridge) clipped away — the tray container itself is
/// transparent. TRANSPARENTGRADIENT alone does nothing on Win11.
pub fn taskbar_accent_set(mode: &str) -> Result<String, String> {
    // Color-key: clip the XAML layer's background color — icons survive.
    if mode == "colorkey" {
        let msg = taskbar_colorkey_set(true)?;
        {
            let mut g = TASKBAR_MODE
                .lock()
                .map_err(|_| "任务栏状态锁不可用".to_string())?;
            *g = Some("colorkey".into());
        }
        start_taskbar_thread();
        return Ok(msg);
    }
    // Whole-window layered alpha — icons and tray stay, wallpaper shows
    // through. Mode format: "alpha:NNN" (NNN = 0..255).
    if let Some(rest) = mode.strip_prefix("alpha:") {
        let alpha: u8 = rest.parse().map_err(|_| format!("非法透明度: {rest}"))?;
        {
            let mut g = TASKBAR_MODE
                .lock()
                .map_err(|_| "任务栏状态锁不可用".to_string())?;
            *g = Some(mode.to_string());
        }
        start_taskbar_thread();
        let class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
        if tray == 0 {
            return Err("未找到任务栏窗口".into());
        }
        let ok = taskbar_apply_alpha(tray, alpha, true);
        return Ok(if ok {
            format!("任务栏已半透明({}/255,图标保留)", alpha)
        } else {
            "已设置(系统暂未接受,后台持续重试中)".into()
        });
    }
    let effective = match mode {
        "clear" => "hidden", // Win11 has no plain-transparent state
        other => other,
    };
    if effective == "hidden" {
        if !taskbar_xaml_set_visible(false) {
            return Err("未找到 Win11 XAML 任务栏层(DesktopWindowContentBridge)".into());
        }
        let _ = set_plain_accent("clear");
        {
            let mut g = TASKBAR_MODE
                .lock()
                .map_err(|_| "任务栏状态锁不可用".to_string())?;
            *g = Some("hidden".into());
        }
        start_taskbar_thread();
        return Ok(match mode {
            "clear" => "任务栏已全透明(壁纸穿透)".into(),
            _ => "任务栏已隐形(壁纸穿透;选「默认」恢复)".into(),
        });
    }
    if mode == "blur" || mode == "acrylic" {
        // Blur/acrylic are only visible when the XAML layer is clipped.
        let _ = taskbar_xaml_set_visible(false);
    }
    if mode == "off" {
        let _ = taskbar_xaml_set_visible(true);
        let _ = taskbar_colorkey_set(false);
        // Undo layered alpha if a previous mode set it.
        let class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
        if tray != 0 {
            taskbar_apply_alpha(tray, 255, false);
        }
    }
    if mode != "off" && resolve_wca().is_none() {
        return Err("系统不支持 SetWindowCompositionAttribute".into());
    }
    {
        let mut g = TASKBAR_MODE
            .lock()
            .map_err(|_| "任务栏状态锁不可用".to_string())?;
        *g = Some(mode.to_string());
    }
    fn start_taskbar_thread() {
        TASKBAR_THREAD.call_once(|| {
            std::thread::Builder::new()
                .name("nexdesk-taskbar".into())
                .spawn(taskbar_reapply_loop)
                .ok();
        });
    }
    // Immediate feedback; the loop keeps it alive afterwards.
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    let ok = if tray != 0 {
        resolve_wca().map(|set_wca| apply_taskbar(tray, set_wca, mode)).unwrap_or(false)
    } else {
        false
    };
    Ok(match mode {
        "clear" if ok => "任务栏已全透明(后台持续保持)".into(),
        "blur" if ok => "任务栏已模糊(后台持续保持)".into(),
        "acrylic" if ok => "任务栏已亚克力(后台持续保持)".into(),
        "off" => "任务栏已恢复默认".into(),
        _ => "已设置(系统暂未接受,后台持续重试中)".into(),
    })
}

pub(crate) fn place_wallpaper_bottom(app: &AppHandle, window: &WebviewWindow) {
    // Full virtual desktop = the bounding box of every display, so a second
    // monitor gets engine wallpaper instead of black. The rain layer now sits
    // in the NORMAL band (HWND_TOP), so the topmost band (taskbar) always
    // stays above it — no more taskbar burial, and the engine window covers
    // the whole screen with the same cover-scaling the OS wallpaper uses.
    //
    // OVERFLOW: the red-seam test proved the WebView2 content lags the window
    // rect by a few px at left/bottom (SPI desktop leaks through and keeps
    // showing the FIRST wallpaper). Grow the window in every direction — the
    // overflow is off-screen, and the leak is covered.
    let (vx, vy, vw, vh) = virtual_display();
    let (px, py, pw2, ph2) = (vx - 48, vy - 48, vw + 96, vh + 96);
    let _ = app;
    if let Some(hwnd) = hwnd_to_tauri(window) {
        disable_round_corners(hwnd);
        // Toolwindow: keeps the fullscreen wallpaper layer out of Alt+Tab /
        // Task View so users never see a stray "Tauri App" window.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW);
        }
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                px,
                py,
                pw2,
                ph2,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    } else {
        // Fallback: framework APIs (rare — hwnd available on Windows).
        let _ = window.set_size(tauri::PhysicalSize::new(pw2, ph2));
        let _ = window.set_position(tauri::PhysicalPosition::new(px, py));
        let _ = window.show();
    }
    let _ = window.set_always_on_bottom(true);
    let _ = window.set_always_on_top(false);
    let _ = window.set_ignore_cursor_events(true);
    raise_taskbar();
}

/// Strip the Win11 DWM accent border + keep the window out of Alt+Tab.
/// Without this every topmost window shows a white theme-colored outline.
pub fn strip_window_chrome(hwnd: isize) {
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *const u32,
            size: u32,
        ) -> i32;
    }
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    unsafe {
        let no_border = DWMWA_COLOR_NONE;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &no_border as *const u32,
            4,
        );
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW);
    }
}

pub fn set_window_pos_topmost(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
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

/// Show wallpaper only. Weather FX is drawn inside wallpaper + control preview.
pub fn show_surface_windows(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    let system_mode = {
        let spike = state.spike.lock().unwrap();
        spike.system_wallpaper
    };

    if system_mode {
        if crate::platform::is_enabled() {
            // Boxes layer lives inside the engine wallpaper window — never
            // hide it, even while the OS wallpaper is also set.
            if let Some(w) = app.get_webview_window("wallpaper") {
                place_wallpaper_bottom(app, &w);
            }
        } else {
            // Keep engine wallpaper hidden so icons stay visible.
            if let Some(w) = app.get_webview_window("wallpaper") {
                let _ = w.hide();
            }
        }
        if let Some(w) = app.get_webview_window("fx") {
            let _ = w.hide();
        }
        let mut spike = state.spike.lock().unwrap();
        spike.parent_kind = "system_wallpaper".into();
        spike.wallpaper_hwnd = None;
        spike.fx_hwnd = None;
        if !spike.message.contains("系统壁纸") {
            spike.message =
                "系统壁纸模式：引擎窗口已隐藏，图标/任务栏可见；雨效见控制面板预览。".into();
        }
        return Ok(());
    }

    if let Some(w) = app.get_webview_window("wallpaper") {
        place_wallpaper_bottom(app, &w);
    }
    // Fullscreen FX overlay stays hidden.
    if let Some(w) = app.get_webview_window("fx") {
        let _ = w.hide();
        if let Some(hwnd) = hwnd_to_tauri(&w) {
            apply_click_through(hwnd, true);
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    // No focus_main_window here: this runs on every wallpaper/FX change and
    // used to steal the foreground from whatever the user was working in.

    let mut spike = state.spike.lock().unwrap();
    spike.attached = false;
    spike.parent_kind = "toplevel_workarea".into();
    spike.wallpaper_hwnd = app
        .get_webview_window("wallpaper")
        .as_ref()
        .and_then(hwnd_to_tauri);
    spike.fx_hwnd = None;
    spike.message = if let Some((x, y, w, h)) = work_area() {
        format!(
            "引擎壁纸窗口=工作区({x},{y},{w}x{h}) 置底。注意：普通窗口会挡住桌面图标；图片请用系统壁纸模式。"
        )
    } else {
        "引擎壁纸窗口置底（工作区探测失败）。可能挡住桌面图标。".into()
    };
    Ok(())
}

pub fn bring_main_to_front(app: &AppHandle) {
    focus_main_window(app);
}

pub fn hide_surface_windows(app: &AppHandle, _state: &State<'_, AppState>) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("wallpaper") {
        w.hide().map_err(|e| e.to_string())?;
    }
    if let Some(w) = app.get_webview_window("fx") {
        let _ = w.hide();
    }
    Ok(())
}

/// EXPERIMENTAL: parent wallpaper to Progman/WorkerW.
/// WebView2 often fails to paint as a desktop child — use only for research.
pub fn attach_desktop(app: &AppHandle, state: &State<'_, AppState>) {
    // Default safe path: show normal windows. Experimental SetParent behind flag.
    let experimental = std::env::var("NEXDESK_EXPERIMENTAL_DESKTOP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if !experimental {
        let _ = show_surface_windows(app, state);
        return;
    }

    let wallpaper = app.get_webview_window("wallpaper");
    let fx = app.get_webview_window("fx");

    if let Some(win) = wallpaper.as_ref() {
        fit_window_to_primary(app, win);
        let _ = win.show();
    }
    if let Some(win) = fx.as_ref() {
        fit_window_to_primary(app, win);
        let _ = win.show();
    }

    let (parent_kind, parent) = resolve_desktop_parent();
    let mut spike = state.spike.lock().unwrap();
    spike.parent_kind = parent_kind.to_string();
    spike.wallpaper_hwnd = wallpaper.as_ref().and_then(hwnd_to_tauri);
    spike.fx_hwnd = fx.as_ref().and_then(hwnd_to_tauri);

    if let (Some(win), Some(parent)) = (wallpaper.as_ref(), parent) {
        if let Some(whwnd) = hwnd_to_tauri(win) {
            unsafe {
                let prev = SetParent(whwnd, parent);
                spike.message = format!(
                    "实验模式：SetParent({parent_kind}) parent={parent} prev={prev} class={}",
                    class_name(parent)
                );
                spike.attached = prev != 0 || !class_name(parent).is_empty();
                if let Some(defview) = find_shell_defview(parent) {
                    let _ = SetWindowPos(
                        whwnd,
                        defview,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                let _ = ShowWindow(whwnd, SW_SHOW);
            }
        }
    } else {
        spike.message = format!("实验模式：parent={parent:?}");
        spike.attached = false;
    }

    if let Some(win) = fx.as_ref() {
        if let Some(fhwnd) = hwnd_to_tauri(win) {
            let _ = win.set_ignore_cursor_events(true);
            apply_click_through(fhwnd, true);
            unsafe {
                let _ = SetWindowPos(
                    fhwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    focus_main_window(app);
}

pub fn detach_desktop(app: &AppHandle, _state: &State<'_, AppState>) {
    if let Some(win) = app.get_webview_window("wallpaper") {
        if let Some(hwnd) = hwnd_to_tauri(&win) {
            unsafe {
                let _ = SetParent(hwnd, 0);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        let _ = win.hide();
    }
    if let Some(win) = app.get_webview_window("fx") {
        if let Some(hwnd) = hwnd_to_tauri(&win) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        let _ = win.hide();
    }

    if let Some(state) = app.try_state::<AppState>() {
        let mut spike = state.spike.lock().unwrap();
        spike.attached = false;
        spike.parent_kind = "none".into();
        spike.message = "已卸载".into();
        spike.wallpaper_hwnd = None;
        spike.fx_hwnd = None;
        spike.system_wallpaper = false;
    }
}

/// Wallpaper layer: system wallpaper only (no weather compositing).
pub fn apply_image_as_system_wallpaper(
    app: &AppHandle,
    state: &State<'_, AppState>,
    path: &str,
) -> Result<String, String> {
    // Cheap flag clear — full disk scan on every switch was a freeze source.
    cleanup_temp_wallpapers_quick();
    state.compositor.lock().unwrap().stop();

    // Fast path: SPI with original image path (no PowerShell / BMP convert).
    let applied = set_system_wallpaper(path)?;

    if let Some(w) = app.get_webview_window("wallpaper") {
        let _ = w.hide();
    }
    if let Some(w) = app.get_webview_window("fx") {
        let _ = w.hide();
    }

    let mut spike = state.spike.lock().unwrap();
    spike.system_wallpaper = true;
    spike.attached = true;
    spike.parent_kind = "layer:wallpaper_system".into();
    spike.wallpaper_hwnd = None;
    spike.message = format!("壁纸层=系统壁纸 Fill | {applied} | 天气层独立未合成");
    // Do not steal focus here — that raced the SPI broadcast and stuck the cursor.
    Ok(spike.message.clone())
}

/// Weather layer = independent transparent WebView canvas (NOT composited into wallpaper).
/// Same renderer as the control-panel preview (GPU/WebView, much faster than GDI ULW).
pub fn weather_layer_start(
    _app: &AppHandle,
    state: &State<'_, AppState>,
    res_key: &str,
) -> Result<String, String> {
    // Hide WebView FX — on Windows it often paints an opaque white window.
    if let Some(w) = _app.get_webview_window("fx") {
        let _ = w.hide();
    }
    state.rain.lock().unwrap().stop();
    state.compositor.lock().unwrap().stop();

    let (vx, vy, vw, vh) = virtual_display();
    let (rw, rh) = match res_key {
        "720p" => (1280, 720),
        "1080p" => (1920, 1080),
        // "native" = one buffer pixel per screen pixel of the whole desk
        // (all monitors), which is what the overlay gets stretched to.
        "native" => (vw.max(1) as usize, vh.max(1) as usize),
        _ => (1280, 720), // default: light buffer, scaled to screen
    };

    let params = {
        let cfg = state.fx.lock().unwrap().config.clone();
        super::rain_native::RainParams {
            preset: super::rain_native::RainPreset::parse(&cfg.preset),
            intensity: cfg.intensity.max(0.7) as f32,
            wind_deg: cfg.wind_deg as f32,
            wind_kmh: cfg.wind_speed_kmh as f32,
            paused: false,
            immersive: cfg.overlay_mode == "immersive",
        }
    };

    let mut rain = state.rain.lock().unwrap();
    rain.set_params(params);
    // Native layered window: transparent + click-through, stretched to screen
    let msg = rain.start_overlay((vx, vy, vw, vh), (rw, rh), "NexDesk Weather")?;
    // The rain layer is topmost and created after the taskbar — re-assert.
    raise_taskbar();

    let mut spike = state.spike.lock().unwrap();
    spike.parent_kind = "layer:weather_native".into();
    spike.fx_hwnd = rain.hwnd();
    spike.message = format!("天气层=原生透明层（非 WebView） {msg}");
    Ok(spike.message.clone())
}

fn cfg_clear(p: &str) -> bool {
    p == "clear" || p.is_empty()
}

/// Z-order walk occluder sampler for immersive rain.
///
/// Windows overlap in 2D with true front/back Z-order:
/// - always-on-top (WS_EX_TOPMOST)
/// - focused window (comes to front)
/// - normal stacked windows
/// Using GetTopWindow → GW_HWNDNEXT gives the real front→back list.
/// Top/bottom splash edges are clipped against all windows *in front*.
pub fn weather_occluders() -> (Vec<serde_json::Value>, i64) {
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn IsIconic(hwnd: HWND) -> i32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rc) -> i32;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rc {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOPMOST: isize = 0x0008_0000;
    const WS_EX_TRANSPARENT: isize = 0x0000_0020;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;

    fn skip_class(cls: &str) -> bool {
        matches!(
            cls,
            "Progman"
                | "WorkerW"
                | "SHELLDLL_DefView"
                | "Shell_TrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "MultitaskingViewFrame"
                | "Windows.Internal.Shell.TabProxyWindow"
        ) || cls.starts_with("NexDesk")
    }

    fn read_rect(hwnd: HWND) -> Option<Rc> {
        let mut rc = Rc {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
            return None;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w < 80 || h < 60 {
            return None;
        }
        // skip only TRUE desktop-covering ghosts (≥95% of the display the
        // window actually sits on). The old 2000x1000 heuristic also
        // swallowed maximized windows on 2560x1440 — the most common case
        // for edge splash; comparing against the primary alone would do the
        // same thing to a full-screen window on a second monitor.
        let center = super::monitors::from_point(
            rc.left + w / 2,
            rc.top + h / 2,
        )
        .unwrap_or_else(super::monitors::primary);
        if (w as i64) * (h as i64) * 100
            >= (center.width as i64) * (center.height as i64) * 95
        {
            return None;
        }
        Some(rc)
    }

    fn usable(hwnd: HWND, self_pid: u32) -> Option<Rc> {
        if hwnd == 0 {
            return None;
        }
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == self_pid {
            return None;
        }
        let cls = class_name(hwnd);
        if skip_class(&cls) {
            return None;
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        // click-through / no-activate overlays are not real UI surfaces
        if ex & WS_EX_TRANSPARENT != 0 && ex & WS_EX_NOACTIVATE != 0 {
            return None;
        }
        // skip pure toolwindows (thumbnails, shells) unless huge
        if ex & WS_EX_TOOLWINDOW != 0 {
            if let Some(rc) = read_rect(hwnd) {
                if (rc.right - rc.left) < 800 {
                    return None;
                }
            }
        }
        read_rect(hwnd)
    }

    struct Item {
        hwnd: HWND,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        topmost: bool,
        focused: bool,
    }

    struct Ctx {
        self_pid: u32,
        items: Vec<Item>,
    }

    // EnumWindows instead of a GetTopWindow→GW_HWNDNEXT walk: on some
    // environments the top-window chain breaks after the first IME helper
    // window and yields nothing. EnumWindows also walks front→back.
    unsafe extern "system" fn enum_occluder(hwnd: HWND, lp: LPARAM) -> BOOL {
        if hwnd == 0 {
            return 1;
        }
        let ctx = unsafe { &mut *(lp as *mut Ctx) };
        let Some(rc) = usable(hwnd, ctx.self_pid) else {
            return 1;
        };
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        ctx.items.push(Item {
            hwnd,
            x: rc.left as i64,
            y: rc.top as i64,
            w: (rc.right - rc.left) as i64,
            h: (rc.bottom - rc.top) as i64,
            topmost: ex & WS_EX_TOPMOST != 0,
            focused: false,
        });
        1
    }

    let self_pid = std::process::id();
    let fg = unsafe { GetForegroundWindow() };

    let mut ctx = Ctx {
        self_pid,
        items: Vec::new(),
    };
    unsafe {
        EnumWindows(
            Some(enum_occluder),
            &mut ctx as *mut Ctx as LPARAM,
        );
    }
    let mut items: Vec<Item> = ctx.items;
    // EnumWindows returns windows front→back, topmost band first. Group
    // topmost ahead of normal (stable keeps Z order inside each band).
    items.sort_by_key(|it| !it.topmost);

    // Mark + pin the focused window to the front of the list if present
    // (z-order can race with the foreground).
    if items.iter().any(|it| it.hwnd == fg) {
        for it in items.iter_mut() {
            it.focused = it.hwnd == fg;
        }
        if let Some(i) = items.iter().position(|it| it.focused) {
            let it = items.remove(i);
            items.insert(0, it);
        }
    }

    // Clip each window's top/bottom edges against all windows in front of it.
    fn clip_segs(
        start: i64,
        end: i64,
        edge_y: i64,
        front: &[Item],
    ) -> Vec<(i64, i64)> {
        let mut segs = vec![(start, end)];
        for f in front.iter() {
            // Does this front window cover the edge point y?
            if !(f.y <= edge_y && f.y + f.h >= edge_y) {
                continue;
            }
            let b0 = f.x;
            let b1 = f.x + f.w;
            let mut next = Vec::new();
            for (s0, s1) in segs.iter().copied() {
                if b1 <= s0 || b0 >= s1 {
                    next.push((s0, s1));
                    continue;
                }
                if s0 < b0 {
                    next.push((s0, b0));
                }
                if b1 < s1 {
                    next.push((b1, s1));
                }
            }
            segs = next;
        }
        segs.retain(|(a, b)| b - a > 4);
        segs
    }

    let mut windows_out = Vec::new();
    for i in 0..items.len() {
        let it = &items[i];
        let front = &items[..i];
        let top = clip_segs(it.x, it.x + it.w, it.y, front);
        let bot = clip_segs(it.x, it.x + it.w, it.y + it.h, front);
        if top.is_empty() && bot.is_empty() {
            continue;
        }
        windows_out.push(serde_json::json!({
            "x": it.x,
            "y": it.y,
            "w": it.w,
            "h": it.h,
            "kind": "window",
            "topmost": it.topmost,
            "focused": it.focused,
            "topEdges": top.iter().map(|(a,b)| serde_json::json!({"x1": a, "x2": b})).collect::<Vec<_>>(),
            "bottomEdges": bot.iter().map(|(a,b)| serde_json::json!({"x1": a, "x2": b})).collect::<Vec<_>>(),
        }));
        if windows_out.len() >= 12 {
            break;
        }
    }

    // Physical width: cached GetSystemMetrics — NEVER spawn PowerShell in hot path.
    let phys_w = physical_display().0 as i64;

    let mut taskbar_h = 48i64;
    let tray = wide("Shell_TrayWnd");
    let tray_hwnd = unsafe { FindWindowExW(0, 0, tray.as_ptr(), std::ptr::null()) };
    if tray_hwnd != 0 {
        if let Some(rc) = read_rect(tray_hwnd) {
            let h = (rc.bottom - rc.top) as i64;
            if h > 10 && h < 200 {
                taskbar_h = h;
            }
        }
    }

    let mut json = windows_out;
    json.push(serde_json::json!({
        "x": 0, "y": 0, "w": phys_w, "h": 0, "kind": "meta"
    }));
    (json, taskbar_h)
}

/// Diagnostic dump of the occluder walk — why did each top-level window
/// get skipped? Used by --selftest only.
pub fn weather_occluders_debug() -> String {
    extern "system" {
        fn GetTopWindow(hwnd: HWND) -> HWND;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn IsIconic(hwnd: HWND) -> i32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rc) -> i32;
        fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
        fn GetWindow(hwnd: HWND, ucmd: u32) -> HWND;
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rc {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    use std::fmt::Write as _;

    let self_pid = std::process::id();
    let mut out = String::new();
    let mut hwnd = unsafe { GetTopWindow(0) };
    let _ = writeln!(out, "first hwnd = {hwnd:#x}, self_pid = {self_pid}");
    let mut guard = 0i32;
    let mut seen = 0usize;
    while hwnd != 0 && guard < 400 {
        guard += 1;
        seen += 1;
        if seen <= 25 {
            let cls = class_name(hwnd);
            let visible = unsafe { IsWindowVisible(hwnd) };
            let iconic = unsafe { IsIconic(hwnd) };
            let mut rc = Rc {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let got = unsafe { GetWindowRect(hwnd, &mut rc) };
            let ex = unsafe { GetWindowLongPtrW(hwnd, -20) };
            let _ = writeln!(
                out,
                "#{seen} hwnd={hwnd:#x} class='{cls}' visible={visible} iconic={iconic} rect=({},{},{},{}) got={got} ex={ex:#x}",
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top
            );
        }
        hwnd = unsafe { GetWindow(hwnd, 5) };
    }
    let _ = writeln!(out, "walked {seen} windows in {guard} iterations");
    out
}

pub fn weather_layer_stop(_app: &AppHandle, state: &State<'_, AppState>) -> Result<String, String> {    state.rain.lock().unwrap().stop();
    state.compositor.lock().unwrap().stop();
    if let Some(w) = _app.get_webview_window("fx") {
        let _ = w.hide();
    }
    let mut spike = state.spike.lock().unwrap();
    spike.fx_hwnd = None;
    spike.message = "天气层已关闭".into();
    Ok(spike.message.clone())
}

fn physical_display() -> (i32, i32) {
    let m = super::monitors::primary();
    (m.width, m.height)
}

/// Bounding box of every display: (x, y, width, height) in physical px.
/// The wallpaper window spans this so a second screen is covered too.
pub fn virtual_display() -> (i32, i32, i32, i32) {
    super::monitors::virtual_bounds()
}

fn work_area_rect() -> (i32, i32, i32, i32) {
    let m = super::monitors::primary();
    (m.work_x, m.work_y, m.work_width, m.work_height)
}

/// Delete leftover wallpaper BMPs to keep disk usage low.
pub fn cleanup_temp_wallpapers() {
    cleanup_temp_wallpapers_quick();
}

/// Non-blocking-ish cleanup: only removes our own known prefixes, no recursion.
fn cleanup_temp_wallpapers_quick() {
    // Only the user's temp dir — never a developer's checkout path.
    let dirs = [std::env::temp_dir()];
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten().take(64) {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("nexdesk_wallpaper") || name.starts_with("nexdesk_live_") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

const SPI_SETDESKWALLPAPER: u32 = 0x0014;
const SPIF_UPDATEINIFILE: u32 = 0x01;
const SPIF_SENDCHANGE: u32 = 0x02;

/// Serialized wallpaper SPI worker — every set goes through one OS thread so
/// rapid switches never pile up blocking calls onto the UI or each other.
fn spi_set_async(path: String) {
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::sync::{Mutex, Once};
    static TX: Mutex<Option<SyncSender<String>>> = Mutex::new(None);
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let (tx, rx) = sync_channel::<String>(4);
        std::thread::spawn(move || {
            while let Ok(path) = rx.recv() {
                // Drain to the newest request.
                let mut latest = path;
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                let _ = spi_set_blocking(&latest);
            }
        });
        if let Ok(mut g) = TX.lock() {
            *g = Some(tx);
        }
    });
    if let Ok(g) = TX.lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.try_send(path);
        }
    }
}

fn spi_set_blocking(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(format!("文件不存在: {path}"));
    }
    let abs = p.canonicalize().map_err(|e| e.to_string())?;
    let mut abs_str = abs.to_string_lossy().to_string();
    if let Some(stripped) = abs_str.strip_prefix(r"\\?\") {
        abs_str = stripped.to_string();
    }

    set_wallpaper_style_fill_cached();

    let wide: Vec<u16> = abs_str
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_ptr() as *mut u8 as *mut std::ffi::c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if ok == 0 {
        return Err(format!(
            "SPI_SETDESKWALLPAPER 失败: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(abs_str)
}

/// Set wallpaper using the **original image path** (no BMP convert).
/// Returns immediately; the actual SPI runs on a dedicated serialized thread.
pub fn set_system_wallpaper(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(format!("文件不存在: {path}"));
    }
    // Validate + canonicalize on the caller, then hand off SPI.
    let abs = p.canonicalize().map_err(|e| e.to_string())?;
    let mut abs_str = abs.to_string_lossy().to_string();
    if let Some(stripped) = abs_str.strip_prefix(r"\\?\") {
        abs_str = stripped.to_string();
    }
    spi_set_async(abs_str.clone());
    Ok(abs_str)
}

fn set_wallpaper_style_fill_cached() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let cfg = crate::config::load();
        apply_wallpaper_fill(&cfg.wallpaper_fill);
    });
}

/// Write HKCU\Control Panel\Desktop WallpaperStyle / TileWallpaper without
/// spawning PowerShell (that blocked the UI/mouse on every wallpaper switch).
pub fn set_wallpaper_style_registry(style: &str, tile: &str) {
    #[cfg(windows)]
    {
        #[link(name = "advapi32")]
        extern "system" {
            fn RegOpenKeyExW(
                hkey: isize,
                lp_sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut isize,
            ) -> i32;
            fn RegSetValueExW(
                hkey: isize,
                lp_value_name: *const u16,
                reserved: u32,
                dw_type: u32,
                lp_data: *const u8,
                cb_data: u32,
            ) -> i32;
            fn RegCloseKey(hkey: isize) -> i32;
        }
        const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
        const KEY_SET_VALUE: u32 = 0x0002;
        const REG_SZ: u32 = 1;

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }
        unsafe {
            let mut hkey: isize = 0;
            let sub = wide(r"Control Panel\Desktop");
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            ) == 0
            {
                for (name, val) in [("WallpaperStyle", style), ("TileWallpaper", tile)] {
                    let n = wide(name);
                    let mut data = wide(val);
                    let bytes = (data.len() * 2) as u32;
                    let _ = RegSetValueExW(
                        hkey,
                        n.as_ptr(),
                        0,
                        REG_SZ,
                        data.as_mut_ptr() as *const u8,
                        bytes,
                    );
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (style, tile);
    }
}

/// Registry WallpaperStyle / TileWallpaper for fill modes.
pub fn apply_wallpaper_fill(fill: &str) {
    // Win10/11: 10=Fill, 6=Fit, 2=Stretch, 0=Center, 0+Tile=Tile
    let (style, tile) = match fill {
        "fit" => ("6", "0"),
        "stretch" => ("2", "0"),
        "center" => ("0", "0"),
        "tile" => ("0", "1"),
        _ => ("10", "0"), // fill
    };
    set_wallpaper_style_registry(style, tile);
}

/// Show engine wallpaper window (video/gradient). May cover icons.
pub fn show_engine_wallpaper(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    {
        let mut spike = state.spike.lock().unwrap();
        spike.system_wallpaper = false;
        spike.parent_kind = "layer:wallpaper_engine".into();
        spike.message = "壁纸层=引擎窗口（可能挡图标）；天气层需单独开启".into();
    }
    state.compositor.lock().unwrap().stop();
    show_surface_windows(app, state)
}

pub fn rain_debug_toplevel(state: &State<'_, AppState>) -> Result<String, String> {
    let cfg = {
        let fx = state.fx.lock().unwrap();
        fx.config.clone()
    };
    let params = super::rain_native::RainParams {
        preset: super::rain_native::RainPreset::parse(&cfg.preset),
        intensity: cfg.intensity.max(0.8) as f32,
        wind_deg: cfg.wind_deg as f32,
        wind_kmh: cfg.wind_speed_kmh as f32,
        paused: false,
            immersive: false,
    };
    let mut rain = state.rain.lock().unwrap();
    rain.set_params(params);
    let (vx, vy, vw, vh) = virtual_display();
    let msg = rain.start_overlay((vx, vy, vw, vh), (1280, 720), "NexDesk GDI Debug")?;
    Ok(format!("{msg} | {}", rain.status()))
}

pub fn rain_desktop_remount(state: &State<'_, AppState>) -> Result<String, String> {
    let cfg = {
        let fx = state.fx.lock().unwrap();
        fx.config.clone()
    };
    let params = super::rain_native::RainParams {
        preset: super::rain_native::RainPreset::parse(&cfg.preset),
        intensity: cfg.intensity.max(0.7) as f32,
        wind_deg: cfg.wind_deg as f32,
        wind_kmh: cfg.wind_speed_kmh as f32,
        paused: false,
            immersive: false,
    };
    let mut rain = state.rain.lock().unwrap();
    rain.set_params(params);
    let msg = rain.start_desktop()?;
    Ok(format!("{msg} | {}", rain.status()))
}
