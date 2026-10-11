//! Desktop icons toggle + hotkey/hotcorner.
//!
//! CRITICAL: low-level mouse hook MUST stay cheap — never spawn processes,
//! never lock long. Hook only sets a flag; a worker thread does the work.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type LRESULT = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;
#[allow(non_camel_case_types)]
type WPARAM = usize;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WH_MOUSE_LL: i32 = 14;
const WM_APP_MENU: u32 = 0x8000 + 7; // WM_APP+n
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSEMOVE: u32 = 0x0200;
const HC_ACTION: i32 = 0;
const WM_HOTKEY: u32 = 0x0312;
/// LVM_FIRST(0x1000)+14. Takes no pointer args, so — unlike LVM_HITTEST, which
/// hands a struct across by pointer and silently fails cross-process — this is
/// safe to SendMessage to Explorer's list view. We only need "did the first
/// click land on an icon", and Explorer answers that with the selected count.
const LVM_GETSELECTEDCOUNT: u32 = 0x100E;
/// If two left-button downs land within this many pixels, it's a double-click
/// on the same spot, not a drag.
const DBLCLICK_SLOP: i32 = 8;

/// Hot-corner re-read rate while mouse events stream in.
const CORNER_INTERVAL: Duration = Duration::from_millis(80);
/// How long the pointer has to sit in the corner before the panel toggles. The
/// corner overlaps the Win11 Start button, so passing through it on the way to
/// Start must not count as a request.
const CORNER_DWELL: Duration = Duration::from_millis(500);
/// Safety ticks: long once the hook is proven to fire, short if it never did.
const HOOKED_TICK: Duration = Duration::from_millis(5000);
const POLLED_TICK: Duration = Duration::from_millis(250);
/// Fullscreen / battery re-evaluation. Cheap (a handful of Win32 calls) and it
/// rides this worker's wakes, so it never needs a thread of its own.
const SUSPEND_INTERVAL: Duration = Duration::from_millis(500);

static ICONS_HIDDEN: AtomicBool = AtomicBool::new(false);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static DBLCLICK_PENDING: AtomicBool = AtomicBool::new(false);
static RCLICK_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MOUSE_EVENT_SEEN: AtomicBool = AtomicBool::new(false);
static LAST_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
/// Double-click window, read from the system once at hook install so the hook
/// itself never calls GetDoubleClickTime on every click.
static DBLCLICK_MS: AtomicU32 = AtomicU32::new(500);
/// Last left-button down, for synthesising the double-click a low-level hook
/// never reports (WH_MOUSE_LL sees BUTTONDOWN/UP only; the OS coalesces the
/// second down into WM_LBUTTONDBLCLK *after* our hook).
static LAST_DOWN_TIME: AtomicU32 = AtomicU32::new(0);
static LAST_DOWN_XY: AtomicU64 = AtomicU64::new(0);

static WORKER_TX: OnceLock<SyncSender<()>> = OnceLock::new();

/// `try_send` on a 1-slot channel: a queued token already means "wake up",
/// so a full channel is coalescing, not a dropped event.
fn wake_worker() {
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.try_send(());
    }
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: HWND,
        hwnd_child_after: HWND,
        lpsz_class: *const u16,
        lpsz_window: *const u16,
    ) -> HWND;
    fn ShowWindow(hwnd: HWND, n_cmd_show: i32) -> BOOL;
    fn GetClassNameW(hwnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn GetCursorPos(pt: *mut Point) -> BOOL;
    fn WindowFromPoint(point: Point) -> HWND;
    fn GetParent(hwnd: HWND) -> HWND;
    fn GetDesktopWindow() -> HWND;
    fn SetWindowsHookExW(
        id_hook: i32,
        lpfn: Option<unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>,
        hmod: isize,
        thread_id: u32,
    ) -> isize;
    fn CallNextHookEx(hhk: isize, n_code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn RegisterHotKey(hwnd: HWND, id: i32, modifiers: u32, vk: u32) -> BOOL;
    fn GetDoubleClickTime() -> u32;
    fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MsllHook {
    pt: Point,
    mouse_data: u32,
    flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
struct WndClass {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn is_desktop_hwnd(hwnd: HWND) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut cur = hwnd;
    for _ in 0..3 {
        let cls = class_of(cur);
        if cls == "Progman"
            || cls == "WorkerW"
            || cls == "SHELLDLL_DefView"
            || cls == "SysListView32"
        {
            return true;
        }
        let parent = unsafe { GetParent(cur) };
        if parent == 0 {
            break;
        }
        cur = parent;
    }
    let desktop = unsafe { GetDesktopWindow() };
    hwnd == desktop
}

/// Pack a cursor point into one AtomicU64 so the hook compares it with a
/// single swap. Coordinates are i32, so the high bits are the y as a u32
/// bit pattern; subtraction happens on the decoded i32, not the raw words.
fn pack_pt(pt: Point) -> u64 {
    (pt.x as u32 as u64) | ((pt.y as u32 as u64) << 32)
}
fn unpack_x(v: u64) -> i32 {
    v as u32 as i32
}
fn unpack_y(v: u64) -> i32 {
    (v >> 32) as u32 as i32
}

/// Toggle icons. Safe to call from UI thread (not from mouse hook).
pub fn toggle_desktop_icons() -> Result<bool, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_TOGGLE_MS.swap(now, Ordering::SeqCst);
    if now.saturating_sub(last) < 500 {
        return Ok(ICONS_HIDDEN.load(Ordering::SeqCst));
    }
    let hidden = !ICONS_HIDDEN.load(Ordering::SeqCst);
    set_desktop_icons_hidden(hidden)?;
    Ok(hidden)
}

/// Hide or show Explorer's icon layer.
///
/// `Err` means *nothing was changed*: the icon layer could not be found. The
/// state flag and the registry are deliberately left alone in that case —
/// flipping `ICONS_HIDDEN` on a no-op would desynchronise it from the real
/// desktop, and then every later toggle moves in the wrong direction, which is
/// exactly the "button stopped responding" symptom.
pub fn set_desktop_icons_hidden(hidden: bool) -> Result<(), String> {
    let progman_c = wide("Progman");
    let progman = unsafe { FindWindowExW(0, 0, progman_c.as_ptr(), std::ptr::null()) };
    let def_c = wide("SHELLDLL_DefView");
    let mut def = if progman != 0 {
        unsafe { FindWindowExW(progman, 0, def_c.as_ptr(), std::ptr::null()) }
    } else {
        0
    };
    if def == 0 {
        let worker_c = wide("WorkerW");
        let worker = unsafe { FindWindowExW(0, 0, worker_c.as_ptr(), std::ptr::null()) };
        if worker != 0 {
            def = unsafe { FindWindowExW(worker, 0, def_c.as_ptr(), std::ptr::null()) };
        }
    }
    if def == 0 {
        crate::blog("desktop_shell: SHELLDLL_DefView not found — icon state untouched");
        return Err("没找到桌面图标层（SHELLDLL_DefView），图标状态未改变".into());
    }
    unsafe {
        let _ = ShowWindow(def, if hidden { SW_HIDE } else { SW_SHOW });
    }
    reg_write_hideicons(hidden);
    ICONS_HIDDEN.store(hidden, Ordering::SeqCst);
    Ok(())
}

pub fn icons_hidden() -> bool {
    ICONS_HIDDEN.load(Ordering::SeqCst)
}

/// Explorer's desktop list view (`SysListView32` under `SHELLDLL_DefView`).
/// Walks Progman first, then WorkerW, mirroring `set_desktop_icons_hidden`.
fn find_folder_view() -> HWND {
    let progman_c = wide("Progman");
    let progman = unsafe { FindWindowExW(0, 0, progman_c.as_ptr(), std::ptr::null()) };
    let def_c = wide("SHELLDLL_DefView");
    let list_c = wide("SysListView32");
    let mut def = if progman != 0 {
        unsafe { FindWindowExW(progman, 0, def_c.as_ptr(), std::ptr::null()) }
    } else {
        0
    };
    if def == 0 {
        let worker_c = wide("WorkerW");
        let worker = unsafe { FindWindowExW(0, 0, worker_c.as_ptr(), std::ptr::null()) };
        if worker != 0 {
            def = unsafe { FindWindowExW(worker, 0, def_c.as_ptr(), std::ptr::null()) };
        }
    }
    if def == 0 {
        return 0;
    }
    unsafe { FindWindowExW(def, 0, list_c.as_ptr(), std::ptr::null()) }
}

/// True when an icon is currently selected, i.e. the double-click landed on
/// one rather than on blank wallpaper. `LVM_GETSELECTEDCOUNT` takes only
/// integer args, so it is safe to `SendMessage` cross-process (unlike
/// `LVM_HITTEST`, which passes a struct by pointer and silently fails).
/// Conservative: an unreachable view reports "selected" so a stray probe never
/// hides icons the user was trying to double-click onto.
fn click_has_selection() -> bool {
    let list = find_folder_view();
    if list == 0 || unsafe { IsWindowVisible(list) } == 0 {
        return true;
    }
    let n = unsafe { SendMessageW(list, LVM_GETSELECTEDCOUNT, 0, 0) };
    n > 0
}

/// Mouse hook: ONLY sets a flag. Work happens on worker thread.
unsafe extern "system" fn mouse_proc(n_code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if n_code == HC_ACTION && wparam as u32 == WM_MOUSEMOVE {
        // One wake feeds the hot corner here and the boxes hit-test in
        // `platform::boxes_layer`; both rate-limit their own real work.
        MOUSE_EVENT_SEEN.store(true, Ordering::SeqCst);
        wake_worker();
        crate::platform::notify_cursor_moved();
    }
    if n_code == HC_ACTION && wparam as u32 == WM_RBUTTONUP {
        let hook = lparam as *const MsllHook;
        if !hook.is_null() {
            let pt = (*hook).pt;
            let hwnd = WindowFromPoint(pt);
            if is_desktop_hwnd(hwnd) {
                RCLICK_PENDING.store(true, Ordering::SeqCst);
                wake_worker();
            }
        }
    }
    if n_code == HC_ACTION && wparam as u32 == WM_LBUTTONDOWN {
        // WH_MOUSE_LL never reports WM_LBUTTONDBLCLK — the OS coalesces the
        // second down into it *after* our hook. Synthesise it here: two downs
        // within GetDoubleClickTime() and DBLCLICK_SLOP pixels is a
        // double-click. Everything is atomics + one cheap WindowFromPoint, so
        // the hook still does no allocation, locking, or process spawn.
        let hook = lparam as *const MsllHook;
        if !hook.is_null() {
            let time = (*hook).time;
            let pt = (*hook).pt;
            let last_time = LAST_DOWN_TIME.swap(time, Ordering::SeqCst);
            let last_xy = LAST_DOWN_XY.swap(pack_pt(pt), Ordering::SeqCst);
            let near = unpack_x(last_xy).saturating_sub(pt.x).abs() <= DBLCLICK_SLOP
                && unpack_y(last_xy).saturating_sub(pt.y).abs() <= DBLCLICK_SLOP;
            if time.saturating_sub(last_time) <= DBLCLICK_MS.load(Ordering::Relaxed) && near {
                // cheap hwnd check; no process spawn, no locks
                if is_desktop_hwnd(WindowFromPoint(pt)) {
                    DBLCLICK_PENDING.store(true, Ordering::SeqCst);
                    wake_worker();
                }
            }
        }
    }
    CallNextHookEx(0, n_code, wparam, lparam)
}

pub fn install_desktop_dblclick_hook() {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    // Cache the double-click interval once so the hook never calls
    // GetDoubleClickTime per click. A zero (API failure) would make every
    // single click look like a double-click, so clamp to a sane default.
    let ms = unsafe { GetDoubleClickTime() };
    DBLCLICK_MS.store(if ms == 0 { 500 } else { ms }, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    let _ = WORKER_TX.set(tx);
    // A rejected install used to be discarded with `let _ =`, so the run log
    // still said the hook was in place while double-click/right-click on the
    // desktop silently stopped working. The worker's polling tick keeps the
    // hot corner alive either way, which is exactly why the failure is
    // invisible without a line here.
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), 0, 0) };
    if hook == 0 {
        let gle = last_error();
        crate::blog(&format!(
            "desktop_shell: WH_MOUSE_LL install failed (GLE={gle}) — dblclick/right-click off, hot corner polling at 250ms"
        ));
    } else {
        crate::blog(&format!("desktop_shell: WH_MOUSE_LL installed ({hook:#010x})"));
    }
    // Worker consumes pending flags — keeps hook free.
    std::thread::Builder::new()
        .name("nexdesk-shell-worker".into())
        .spawn(move || shell_worker(rx))
        .ok();
}

/// Win32 error tail after a failed call. Nothing else may run between the
/// failure and this, or the code belongs to some other call.
fn last_error() -> u32 {
    extern "system" {
        fn GetLastError() -> u32;
    }
    unsafe { GetLastError() }
}

/// Wakes on hook events instead of polling. The tick only exists so the hot
/// corner keeps working if the low-level hook is never installed (or is
/// unbound by Windows after a timeout).
fn shell_worker(rx: Receiver<()>) {
    let mut inside = false;
    let mut corner_since = Instant::now();
    let mut corner_fired = false;
    let mut next_corner = Instant::now();
    let mut next_suspend = Instant::now();
    crate::platform::suspend::evaluate();
    loop {
        let tick = if MOUSE_EVENT_SEEN.load(Ordering::SeqCst) {
            HOOKED_TICK
        } else {
            POLLED_TICK
        };
        match rx.recv_timeout(tick) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if DBLCLICK_PENDING.swap(false, Ordering::SeqCst) {
            // Only a double-click on *blank* wallpaper toggles the icons.
            // A double-click that landed on an icon selects it — leave it to
            // Explorer. When icons are already hidden there is nothing to hit,
            // so any desktop double-click means "show them again"; otherwise
            // probe the selection. This runs on the worker, never in the hook.
            let landed_on_icon = !icons_hidden() && click_has_selection();
            if landed_on_icon {
                crate::blog("desktop_shell: dblclick landed on an icon — not a hide/show");
            } else if let Ok(hidden) = toggle_desktop_icons() {
                crate::platform::emit_desktop_icons_event(hidden);
            }
        }
        if RCLICK_PENDING.swap(false, Ordering::SeqCst) {
            // Forward to the hotkey window thread — TrackPopupMenu must run
            // on a thread with a message pump.
            extern "system" {
                fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
                fn PostMessageW(h: isize, msg: u32, wp: usize, lp: isize) -> i32;
            }
            let cls = wide("NexDeskHotkeys");
            let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
            if hwnd != 0 {
                unsafe {
                    PostMessageW(hwnd, WM_APP_MENU, 0, 0);
                }
            }
        }
        if Instant::now() >= next_corner {
            next_corner = Instant::now() + CORNER_INTERVAL;
            let now = cursor_in_hot_corner();
            if now {
                if !inside {
                    inside = true;
                    corner_since = Instant::now();
                } else if !corner_fired && corner_since.elapsed() >= CORNER_DWELL {
                    corner_fired = true;
                    crate::platform::toggle_panel();
                }
            } else {
                inside = false;
                corner_fired = false;
            }
        }
        if Instant::now() >= next_suspend {
            next_suspend = Instant::now() + SUSPEND_INTERVAL;
            crate::platform::suspend::evaluate();
        }
    }
}

pub fn cursor_in_hot_corner() -> bool {
    let mut pt = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return false;
    }
    let sm_cy = {
        extern "system" {
            fn GetSystemMetrics(n_index: i32) -> i32;
        }
        unsafe { GetSystemMetrics(1) }
    };
    pt.x >= 0 && pt.x <= 28 && pt.y >= sm_cy - 28 && pt.y <= sm_cy + 8
}

unsafe extern "system" fn hotkey_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    extern "system" {
        fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    }
    if msg == WM_HOTKEY {
        let id = wparam as i32;
        if id == 1 {
            if let Ok(h) = toggle_desktop_icons() {
                crate::platform::emit_desktop_icons_event(h);
            }
        } else if id == 2 {
            crate::platform::show_panel();
        }
        return 0;
    }
    if msg == WM_APP_MENU {
        show_desktop_menu(hwnd);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Custom desktop right-click menu (native, TrackPopupMenu).
fn show_desktop_menu(hwnd: HWND) {
    extern "system" {
        fn CreatePopupMenu() -> HWND;
        fn PostMessageW(h: isize, msg: u32, wp: usize, lp: isize) -> i32;
        fn AppendMenuW(menu: HWND, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: HWND,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: HWND,
            rect: *const std::ffi::c_void,
        ) -> i32;
        fn DestroyMenu(menu: HWND) -> i32;
        fn SetForegroundWindow(hwnd: HWND) -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
    }
    const MF_STRING: u32 = 0x0;
    const MF_SEPARATOR: u32 = 0x800;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    let menu = unsafe { CreatePopupMenu() };
    if menu == 0 {
        return;
    }
    let entries: [(usize, &str); 6] = [
        (1, "➕ 新建快捷盒子"),
        (2, "📁 创建映射盒子…"),
        (0, ""),
        (3, "👁 显示/隐藏桌面图标"),
        (4, "⚙ 设置中心"),
        (5, "🔄 刷新壁纸"),
    ];
    for (id, text) in entries.iter() {
        if *id == 0 {
            unsafe {
                AppendMenuW(menu, MF_SEPARATOR, 0, wide("").as_ptr());
            }
        } else {
            let t = wide(text);
            unsafe {
                AppendMenuW(menu, MF_STRING, *id, t.as_ptr());
            }
        }
    }
    let mut pt = Point { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
    }
    let chosen = unsafe {
        TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null())
    };
    // KB135788: the menu only receives outside clicks to dismiss itself when
    // the owner thread settles back into the background afterwards.
    unsafe {
        PostMessageW(hwnd, 0, 0, 0); // WM_NULL
    }
    unsafe {
        DestroyMenu(menu);
    }
    match chosen {
        1 => {
            match crate::desktop_boxes::quick_create_box() {
                Ok(name) => crate::blog(&format!("desktop menu: quick box created: {name}")),
                Err(e) => crate::blog(&format!("desktop menu: quick box failed: {e}")),
            };
        }
        2 => {
            if let Some(app) = crate::platform::current_app() {
                use tauri::Emitter;
                let _ = app.emit("desktop://request-mapped-box", serde_json::json!({}));
            }
        }
        3 => {
            if let Ok(hidden) = toggle_desktop_icons() {
                crate::platform::emit_desktop_icons_event(hidden);
            }
        }
        4 => crate::platform::open_settings_panel(),
        5 => {
            if let Some(app) = crate::platform::current_app() {
                use tauri::Emitter;
                let _ = app.emit("desktop://refresh-wallpaper", serde_json::json!({}));
            }
        }
        _ => {}
    }
}

pub fn spawn_hotkey_thread() {
    std::thread::spawn(|| {
        extern "system" {
            fn CreateWindowExW(
                dw_ex_style: u32,
                lp_class_name: *const u16,
                lp_window_name: *const u16,
                dw_style: u32,
                x: i32,
                y: i32,
                n_width: i32,
                n_height: i32,
                hWnd_parent: HWND,
                h_menu: isize,
                h_instance: isize,
                lp_param: *mut std::ffi::c_void,
            ) -> HWND;
            fn RegisterClassW(lp_wnd_class: *const WndClass) -> u16;
            fn GetMessageW(lp_msg: *mut Msg, hwnd: HWND, min: u32, max: u32) -> BOOL;
            fn TranslateMessage(lp_msg: *const Msg) -> BOOL;
            fn DispatchMessageW(lp_msg: *const Msg) -> LRESULT;
            fn GetModuleHandleW(name: *const u16) -> isize;
        }
        #[repr(C)]
        struct Msg {
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            time: u32,
            pt: Point,
        }
        unsafe {
            let class = wide("NexDeskHotkeys");
            let wc = WndClass {
                style: 0,
                lpfn_wnd_proc: Some(hotkey_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: GetModuleHandleW(std::ptr::null()),
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class.as_ptr(),
            };
            let _ = RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
            );
            // Both shortcuts are advertised by the panel, so a rejection (1409
            // = another app already owns it) has to reach the log.
            if RegisterHotKey(hwnd, 1, 0x0006, 0x44) == 0 {
                let gle = last_error();
                crate::blog(&format!(
                    "desktop_shell: Ctrl+Alt+D not registered (GLE={gle}) — panel still lists it"
                ));
            }
            if RegisterHotKey(hwnd, 2, 0x0006, 0x46) == 0 {
                let gle = last_error();
                crate::blog(&format!(
                    "desktop_shell: Ctrl+Alt+F not registered (GLE={gle}) — panel still lists it"
                ));
            }
            let mut msg = Msg {
                hwnd: 0,
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                pt: Point { x: 0, y: 0 },
            };
            while GetMessageW(&mut msg, 0, 0, 0) != 0 {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
        }
    });
}

/// Write Explorer's HideIcons value directly — spawning powershell per
/// toggle cost a cold ~1-2s burst on every startup/toggle.
///
/// It has to be REG_DWORD: Explorer reads `HideIcons` as a DWORD, so the REG_SZ
/// `"1"`/`"0"` written here before was accepted by the API and ignored by the
/// shell, and the hidden-icons choice silently did not survive an Explorer
/// restart. `RegSetValueExW` replaces the entry *including its type*, so this
/// also repairs the bad REG_SZ that earlier builds left behind.
fn reg_write_hideicons(hidden: bool) {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegSetValueExW};
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_DWORD: u32 = 4;
    unsafe {
        let mut hk = 0isize;
        let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hk) != 0
            || hk == 0
        {
            crate::blog("desktop_shell: cannot open Explorer\\Advanced — icon choice will not persist");
            return;
        }
        let name = wide("HideIcons");
        let data: u32 = u32::from(hidden);
        if RegSetValueExW(
            hk,
            name.as_ptr(),
            0,
            REG_DWORD,
            &data as *const u32 as *const u8,
            4,
        ) != 0
        {
            crate::blog("desktop_shell: HideIcons write failed — icon choice will not persist");
        }
        RegCloseKey(hk);
    }
}

/// Read-only view of `HideIcons` for `--selftest`. A successful write proves
/// nothing here — the API takes any type, while Explorer only honours a DWORD,
/// so this reports what the shell will actually see without needing an Explorer
/// restart to find out.
pub fn hideicons_probe() -> String {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW};
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const REG_SZ: u32 = 1;
    const REG_DWORD: u32 = 4;
    const ERROR_SUCCESS: i32 = 0;

    unsafe {
        let mut hk = 0isize;
        let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hk)
            != ERROR_SUCCESS
            || hk == 0
        {
            return "Explorer\\Advanced unreadable".to_string();
        }
        let name = wide("HideIcons");
        let mut kind = 0u32;
        let mut buf = [0u8; 64];
        let mut len = buf.len() as u32;
        let rc = RegQueryValueExW(
            hk,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind as *mut u32,
            buf.as_mut_ptr(),
            &mut len,
        );
        RegCloseKey(hk);
        if rc != ERROR_SUCCESS {
            return format!("HideIcons absent (rc={rc})");
        }
        match kind {
            REG_DWORD => {
                let v = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                format!("HideIcons=REG_DWORD({v}) — correct type, Explorer honours it")
            }
            REG_SZ => "HideIcons=REG_SZ — WRONG TYPE, Explorer ignores it (left by an older build)".to_string(),
            other => format!("HideIcons=type {other} — Explorer expects REG_DWORD"),
        }
    }
}
