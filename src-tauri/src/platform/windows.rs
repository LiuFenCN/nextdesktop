//! Windows desktop-layer helpers.
//!
//! IMPORTANT: WebView2 child-of-desktop (SetParent Progman/WorkerW) often does
//! NOT paint and can freeze the UI, so the engine never reparents its windows:
//! the wallpaper surface is a normal top-level kept at the bottom of the Z-order
//! and images go to the OS through SystemParametersInfoW.

use std::sync::atomic::{AtomicU32, Ordering};

use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::AppState;
use crate::win32::{
    CreateCompatibleDC, DeleteDC, DeleteObject, DwmSetWindowAttribute, GetDC, RegSetValueExW,
    ReleaseDC, SelectObject, SetWindowRgn,
};

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const HWND_BOTTOM: HWND = 1;
const HWND_TOPMOST: HWND = -1;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_LAYERED: isize = 0x0008_0000;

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
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut std::ffi::c_void;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn hwnd_to_tauri(window: &WebviewWindow) -> Option<HWND> {
    window.hwnd().ok().map(|h| h.0 as HWND)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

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

/// Park the panel just above the taskbar at the left edge of the primary work
/// area — that is where the hot corner that opens it lives. Only called when
/// the window is first built, so a position the user drags to is kept.
pub fn place_panel(window: &WebviewWindow) {
    let Some((x, y, w, h)) = work_area() else {
        return;
    };
    let (w, h) = (w as i32, h as i32);
    let (pw, ph) = match window.outer_size() {
        Ok(s) => (s.width as i32, s.height as i32),
        Err(_) => return,
    };
    if pw >= w || ph >= h {
        return;
    }
    let _ = window.set_position(tauri::PhysicalPosition::new(x + 16, y + h - ph - 16));
}

// Win11 rounds top-level window corners by default — the wallpaper layer
// must reach the screen corners.
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_DONOTROUND: u32 = 1;

fn disable_round_corners(hwnd: HWND) {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_DONOTROUND as *const u32 as *const std::ffi::c_void,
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
        fn CreateCompatibleBitmap(hdc: *mut std::ffi::c_void, w: i32, h: i32) -> HWND;
        fn GetPixel(hdc: *mut std::ffi::c_void, x: i32, y: i32) -> u32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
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

/// The colour-key currently live on the taskbar's XAML layer, or `NO_KEY`.
/// Cached because reading the background needs a `PrintWindow` capture and the
/// re-apply loop runs 5×/s. Re-sampling while a key is live is also actively
/// unsafe: the capture can read back keyed pixels instead of the real
/// background, and keying *that* colour would blank the icons.
const NO_KEY: u32 = u32::MAX;
static TASKBAR_KEY: AtomicU32 = AtomicU32::new(NO_KEY);

/// The Win11 XAML taskbar surface (`DesktopWindowContentBridge` inside
/// `Shell_TrayWnd`): the window that actually paints the strip *and* the icons.
fn taskbar_xaml() -> Option<HWND> {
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
}

/// Colour-key the strip's own background out of the XAML layer: pixels that
/// match the sampled background colour go fully transparent, every other pixel
/// — icons, clock, tray glyphs — keeps its original strength. On Win11 this is
/// the only in-process trick that leaves the icons untouched: whole-window
/// layered alpha dimmed them together with the background, and clipping the XAML
/// layer removed them along with it.
fn taskbar_key_enable(resample: bool) -> Result<String, String> {
    let xaml = taskbar_xaml().ok_or("未找到 Win11 XAML 任务栏层(DesktopWindowContentBridge)")?;
    let cached = TASKBAR_KEY.load(Ordering::Relaxed);
    let key = if resample || cached == NO_KEY {
        match xaml_background_color(xaml) {
            Some(c) => c,
            None => return Err("任务栏背景取色失败 — 未改动任务栏样式".into()),
        }
    } else {
        cached
    };
    extern "system" {
        fn SetLayeredWindowAttributes(
            hwnd: HWND,
            cr_key: u32,
            b_alpha: u8,
            dw_flags: u32,
        ) -> i32;
    }
    const LWA_COLORKEY: u32 = 1;
    unsafe {
        let ex = GetWindowLongPtrW(xaml, GWL_EXSTYLE);
        // A `WS_EX_LAYERED` window with no layered attributes yet renders
        // nothing, so the two calls are only safe as a pair — if the attributes
        // fail, the style bit goes back or the taskbar vanishes.
        SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex | WS_EX_LAYERED);
        if GetWindowLongPtrW(xaml, GWL_EXSTYLE) & WS_EX_LAYERED == 0 {
            return Err("任务栏样式被外壳拒绝，无法加 WS_EX_LAYERED — 未做任何改动".into());
        }
        if SetLayeredWindowAttributes(xaml, key, 0, LWA_COLORKEY) == 0 {
            SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex);
            return Err(format!(
                "色键设置失败(key=0x{key:06X})，已还原原来的任务栏样式"
            ));
        }
    }
    TASKBAR_KEY.store(key, Ordering::Relaxed);
    Ok(format!("背景色 0x{key:06X} 已抠出"))
}

fn taskbar_key_disable() {
    if let Some(xaml) = taskbar_xaml() {
        unsafe {
            let ex = GetWindowLongPtrW(xaml, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED != 0 {
                SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
            }
        }
    }
    TASKBAR_KEY.store(NO_KEY, Ordering::Relaxed);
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

/// Apply the wanted accent to the taskbar container. Returns false when the
/// call is rejected; a refusal only falls back to another state that would
/// still deliver what the caller promised.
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
    if state == ACCENT_DISABLED {
        return false;
    }
    // Builds differ in which states they honour, so a refusal tries an
    // alternative — but only an honest one. Falling back from blur to a plain
    // transparent gradient would let the caller claim 毛玻璃 while showing none;
    // acrylic and blur are at least the same "frosted" family.
    let alts: &[u32] = match state {
        ACCENT_ENABLE_BLURBEHIND => &[ACCENT_ENABLE_ACRYLICBLURBEHIND],
        ACCENT_ENABLE_ACRYLICBLURBEHIND => &[ACCENT_ENABLE_BLURBEHIND],
        ACCENT_ENABLE_TRANSPARENTGRADIENT => &[
            ACCENT_ENABLE_BLURBEHIND,
            ACCENT_ENABLE_ACRYLICBLURBEHIND,
        ],
        _ => &[],
    };
    alts.iter().any(|alt| apply(*alt) != 0)
}

/// Undo a whole-window layered alpha left on `Shell_TrayWnd` by the old
/// `alpha:` modes. Those dimmed the icons together with the background, which is
/// exactly what the user rejected, so nothing sets them any more.
fn taskbar_alpha_disable(tray: HWND) {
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
        if ex & WS_EX_LAYERED == 0 {
            return;
        }
        let _ = SetLayeredWindowAttributes(tray, 0, 255, LWA_ALPHA);
        SetWindowLongPtrW(tray, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
    }
}

/// Win11 rebuilds the taskbar every few seconds and resets its composition
/// attributes, so a one-shot call is silently reverted — which is exactly why
/// "it never looked transparent". This loop re-asserts whatever mode is current.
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
        if mode == "hidden" {
            let _ = taskbar_xaml_set_visible(false);
            if let Some(set_wca) = resolve_wca() {
                let _ = apply_taskbar(tray, set_wca, "clear");
            }
            continue;
        }
        // "key" and "keyblur" leave the XAML layer visible so the icons keep
        // painting at full strength; only the background colour is keyed out.
        let Some(set_wca) = resolve_wca() else { continue };
        if mode == "key" || mode == "keyblur" {
            let _ = taskbar_xaml_set_visible(true);
            let _ = taskbar_key_enable(false);
            let _ = apply_taskbar(tray, set_wca, if mode == "keyblur" { "blur" } else { "off" });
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
            SetWindowRgn(xaml, 0, 1);
        } else {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            SetWindowRgn(xaml, rgn as isize, 1);
        }
    }
    true
}

/// The taskbar container window.
fn taskbar_tray() -> Option<HWND> {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    (tray != 0).then_some(tray)
}

fn start_taskbar_thread() {
    TASKBAR_THREAD.call_once(|| {
        std::thread::Builder::new()
            .name("nexdesk-taskbar".into())
            .spawn(taskbar_reapply_loop)
            .ok();
    });
}

fn set_taskbar_mode(mode: &str) -> Result<(), String> {
    let mut g = TASKBAR_MODE.lock().map_err(|_| "任务栏状态锁不可用".to_string())?;
    *g = Some(mode.to_string());
    Ok(())
}

/// `mode`: "off" | "key" | "keyblur" | "hidden".
///
/// Win11 paints the strip — background *and* icons — inside the XAML
/// `DesktopWindowContentBridge` layer, and accent policies set on the container
/// are largely ignored there. So the only two outcomes we can reach in-process
/// without injecting into explorer are:
/// - `key` / `keyblur`: colour-key just that layer's background. The icon pixels
///   are a different colour and keep their original strength. `keyblur` also
///   asks the container for a blurred backdrop, which some builds honour and
///   some refuse — when refused it degrades to `key`, still icons + transparent.
/// - `hidden`: clip the whole layer. That gives the cleanest wallpaper-through
///   strip and takes the icons with it, so the label has to say so.
///
/// Legacy names stay accepted because they are already in users' configs:
/// "clear"/"colorkey" → `key`, "blur"/"acrylic" → `keyblur`, `alpha:NNN` → `off`
/// (whole-window layered alpha dimmed the icons along with the background, which
/// is exactly what was complained about).
fn normalize_mode(mode: &str) -> Result<&str, String> {
    match mode {
        "clear" | "colorkey" => Ok("key"),
        "blur" | "acrylic" => Ok("keyblur"),
        "off" | "key" | "keyblur" | "hidden" => Ok(mode),
        other if other.starts_with("alpha:") => Ok("off"),
        other => Err(format!("未知任务栏模式: {other}")),
    }
}

pub fn taskbar_accent_set(mode: &str) -> Result<String, String> {
    let mode = normalize_mode(mode)?;
    let tray = taskbar_tray().ok_or("未找到任务栏窗口")?;
    start_taskbar_thread();

    if mode == "off" {
        let _ = taskbar_xaml_set_visible(true);
        taskbar_key_disable();
        taskbar_alpha_disable(tray);
        if let Some(set_wca) = resolve_wca() {
            let _ = apply_taskbar(tray, set_wca, "off");
        }
        set_taskbar_mode("off")?;
        return Ok("任务栏已恢复默认".into());
    }

    if mode == "hidden" {
        if !taskbar_xaml_set_visible(false) {
            return Err("未找到 Win11 XAML 任务栏层(DesktopWindowContentBridge)".into());
        }
        taskbar_key_disable();
        if let Some(set_wca) = resolve_wca() {
            let _ = apply_taskbar(tray, set_wca, "clear");
        }
        set_taskbar_mode("hidden")?;
        return Ok("任务栏已整条隐形（图标会一起消失；选「默认」恢复）".into());
    }

    // key / keyblur. Drop any live key before re-reading the background: a
    // capture of an already-keyed strip can report the keyed colour, and keying
    // that would blank the icons instead of the background.
    taskbar_key_disable();
    let sampled = taskbar_key_enable(true)?;
    let _ = taskbar_xaml_set_visible(true);
    taskbar_alpha_disable(tray);
    let blur_wanted = mode == "keyblur";
    let blur_ok = match resolve_wca() {
        Some(set_wca) => apply_taskbar(tray, set_wca, if blur_wanted { "blur" } else { "off" }),
        None => !blur_wanted,
    };
    set_taskbar_mode(mode)?;
    Ok(match (blur_wanted, blur_ok) {
        (false, _) => format!("任务栏全透明，图标不受影响（{sampled}）"),
        (true, true) => format!("任务栏毛玻璃，图标不受影响（{sampled}）"),
        (true, false) => format!("系统不接受模糊背景，已退成全透明（{sampled}）"),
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
        let mut spike = state.spike.lock().unwrap();
        spike.parent_kind = "system_wallpaper".into();
        spike.wallpaper_hwnd = None;
        spike.weather_layer_hwnd = None;
        if !spike.message.contains("系统壁纸") {
            spike.message =
                "系统壁纸模式：引擎窗口已隐藏，图标/任务栏可见；雨效见控制面板预览。".into();
        }
        return Ok(());
    }

    if let Some(w) = app.get_webview_window("wallpaper") {
        place_wallpaper_bottom(app, &w);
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
    spike.weather_layer_hwnd = None;
    spike.message = if let Some((x, y, w, h)) = work_area() {
        format!(
            "引擎壁纸窗口=工作区({x},{y},{w}x{h}) 置底。注意：普通窗口会挡住桌面图标；图片请用系统壁纸模式。"
        )
    } else {
        "引擎壁纸窗口置底（工作区探测失败）。可能挡住桌面图标。".into()
    };
    Ok(())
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

    if let Some(state) = app.try_state::<AppState>() {
        let mut spike = state.spike.lock().unwrap();
        spike.attached = false;
        spike.parent_kind = "none".into();
        spike.message = "已卸载".into();
        spike.wallpaper_hwnd = None;
        spike.weather_layer_hwnd = None;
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

    let mut spike = state.spike.lock().unwrap();
    spike.system_wallpaper = true;
    spike.attached = true;
    spike.parent_kind = "layer:wallpaper_system".into();
    spike.wallpaper_hwnd = None;
    spike.message = format!("壁纸层=系统壁纸 Fill | {applied} | 天气层独立未合成");
    // Do not steal focus here — that raced the SPI broadcast and stuck the cursor.
    Ok(spike.message.clone())
}

/// Weather layer = native layered window (rain_native), NOT a WebView: on Windows
/// a transparent FX WebView often paints an opaque white rectangle. The 0.7
/// intensity floor here is deliberate — the user just asked to see weather FX,
/// and `clear`/`paused` still short-circuit inside the overlay thread.
pub fn weather_layer_start(
    _app: &AppHandle,
    state: &State<'_, AppState>,
    res_key: &str,
) -> Result<String, String> {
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
            // No floor here any more: `max(0.7)` overrode whatever the caller had
            // just stored, so a light drizzle started as a downpour and a `clear`
            // sky at intensity 0 still looked like the preview it claimed to
            // replace.
            intensity: cfg.intensity.clamp(0.0, 1.0) as f32,
            wind_deg: cfg.wind_deg as f32,
            wind_kmh: cfg.wind_speed_kmh as f32,
            paused: cfg.is_paused(),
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
    spike.weather_layer_hwnd = rain.hwnd();
    spike.message = format!("天气层=原生透明层（非 WebView） {msg}");
    Ok(spike.message.clone())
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
        let rc = read_rect(hwnd)?;
        let w = (rc.right - rc.left) as i64;
        let h = (rc.bottom - rc.top) as i64;
        // Desktop-covering *ghosts* (the shell's invisible ink / island
        // overlays) are not UI surfaces. Requiring click-through is the whole
        // point: a maximized app covers 97-98% of its display and must still
        // count as an occluder, which is exactly what the earlier area-only
        // rule got wrong. Compared against the display the window sits on, so
        // a full-screen window on a second monitor is judged by that monitor.
        let center = super::monitors::from_point(rc.left + (w / 2) as i32, rc.top + (h / 2) as i32)
            .unwrap_or_else(super::monitors::primary);
        let ghost = ex & WS_EX_TRANSPARENT != 0
            && w * h * 100 >= (center.width as i64) * (center.height as i64) * 95;
        if ghost {
            return None;
        }
        Some(rc)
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
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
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
    let mut covering = 0usize;
    while hwnd != 0 && guard < 400 {
        guard += 1;
        seen += 1;
        if seen <= 40 {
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
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            // Same display-relative ratio the sampler's "desktop ghost" rule
            // uses, so a maximized app that gets swallowed is visible here.
            let ratio = if got != 0 && w > 0 && h > 0 {
                let m = super::monitors::from_point(rc.left + w / 2, rc.top + h / 2)
                    .unwrap_or_else(super::monitors::primary);
                let pct =
                    (w as i64 * h as i64 * 100) / (m.width as i64 * m.height as i64).max(1);
                if pct >= 95 {
                    covering += 1;
                }
                pct
            } else {
                -1
            };
            let _ = writeln!(
                out,
                "#{seen} hwnd={hwnd:#x} class='{cls}' pid_self={} visible={visible} iconic={iconic} rect=({},{},{},{}) cover={ratio}% ex={ex:#x}",
                unsafe {
                    let mut p = 0u32;
                    GetWindowThreadProcessId(hwnd, &mut p);
                    p == self_pid
                },
                rc.left,
                rc.top,
                w,
                h
            );
        }
        // GW_HWNDNEXT (2) walks the top-level Z-order. The old 5 = GW_OWNER
        // stopped after the first window, which made this dump look like the
        // enumeration itself was broken.
        hwnd = unsafe { GetWindow(hwnd, 2) };
    }
    let _ = writeln!(
        out,
        "walked {seen} windows in {guard} iterations, {covering} cover >=95% of their display (sampler skips those)"
    );
    out
}

pub fn weather_layer_stop(_app: &AppHandle, state: &State<'_, AppState>) -> Result<String, String> {
    state.rain.lock().unwrap().stop();
    state.compositor.lock().unwrap().stop();
    let mut spike = state.spike.lock().unwrap();
    spike.weather_layer_hwnd = None;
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

/// Restore path. Unlike the runtime setter this must NOT hand off to the
/// detached SPI worker: on `RunEvent::Exit` the closure returns and the process
/// dies almost immediately, so a fire-and-forget `try_send` either never gets
/// drained or is dropped on a full queue — which is exactly why the wallpaper
/// was left as NexDesk's image after a clean quit. Restore runs once, at the
/// very end, so it blocks the caller until the OS has actually taken it.
pub fn set_system_wallpaper_blocking(path: &str) -> Result<String, String> {
    spi_set_blocking(path)
}

/// The stock Windows wallpaper, used as the restore target when NexDesk never
/// captured a real original (the registry was already one of our own images by
/// the time we first looked). Returns the first candidate that exists so exit
/// still puts the desktop back to a clean OS state instead of leaving a random
/// NexDesk picture up.
pub fn windows_default_wallpaper() -> Option<String> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    [
        format!(r"{root}\Web\Wallpaper\Windows\img0.jpg"),
        format!(r"{root}\Web\Wallpaper\img0.jpg"),
        format!(r"{root}\Web\Wallpapers\Windows\img0.jpg"),
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists())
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
        use crate::win32::{RegCloseKey, RegOpenKeyExW};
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

#[cfg(test)]
mod taskbar_mode_tests {
    use super::normalize_mode;

    #[test]
    fn legacy_modes_map_to_the_icon_safe_ones() {
        // These names are already written into users' configs, so they must keep
        // resolving instead of erroring out on the next start.
        for (old, new) in [
            ("clear", "key"),
            ("colorkey", "key"),
            ("blur", "keyblur"),
            ("acrylic", "keyblur"),
            ("alpha:150", "off"),
            ("alpha:90", "off"),
        ] {
            assert_eq!(normalize_mode(old).as_deref(), Ok(new), "{old}");
        }
        for same in ["off", "key", "keyblur", "hidden"] {
            assert_eq!(normalize_mode(same).as_deref(), Ok(same), "{same}");
        }
        assert!(normalize_mode("plugin-window").is_err());
    }
}
