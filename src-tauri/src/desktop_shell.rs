//! Desktop icons toggle + hotkey/hotcorner.
//!
//! CRITICAL: low-level mouse hook MUST stay cheap — never spawn processes,
//! never lock long. Hook only sets a flag; a worker thread does the work.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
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
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TRANSPARENT: isize = 0x0000_0020;
const WS_EX_LAYERED: isize = 0x0008_0000;
/// `SetWindowPos` flags for a style-only refresh: no move/size/z/activation.
const SWP_STYLE_REFRESH: u32 = 0x0002 | 0x0001 | 0x0004 | 0x0010 | 0x0020;
/// `RedrawWindow`: invalidate + erase + all children + update now.
const RDW_REFRESH: u32 = 0x0001 | 0x0004 | 0x0080 | 0x0100;
/// `GetWindow` direction: the window immediately below in Z-order.
const GW_HWNDNEXT: u32 = 2;
/// `GetAncestor` relationship: the root owner of a child window. `GA_PARENT`
/// is 1 and answers with the desktop window for any top-level, which reads as
/// "this is the desktop" for every foreign app window.
const GA_ROOT: u32 = 2;
/// LVM_FIRST(0x1000)+50. Takes no pointer args, so — unlike LVM_HITTEST, which
/// hands a struct across by pointer and silently fails cross-process — this is
/// safe to SendMessage to Explorer's list view. We only need "did the first
/// click land on an icon", and Explorer answers that with the selected count.
///
/// 0x100E is LVM_FINDITEM (takes an LVFINDINFO pointer) and crashed Explorer in
/// comctl32.dll when sent cross-process from the double-click worker.
const LVM_GETSELECTEDCOUNT: u32 = 0x1032;
/// `LVM_FIRST`+57: hit-test the icon list. Its `lParam` is a pointer to an
/// `LVHITTESTINFO` that *Explorer* dereferences, so the struct has to be copied
/// into Explorer's address space first (see `icon_index_at`).
const LVM_SUBITEMHITTEST: u32 = 0x1039;
/// `LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON`.
const LVHT_ONITEM: u32 = 0x0002 | 0x0004 | 0x0008;
/// `SendMessageTimeout` flags: give up on a hung Explorer, and never count a
/// timeout against a thread that is merely busy.
const SMTO_ABORTIFHUNG: u32 = 0x0002;
const SMTO_NOTIMEOUTIFNOTHUNG: u32 = 0x0008;
/// If two left-button downs land within this many pixels, it's a double-click
/// on the same spot, not a drag.
const DBLCLICK_SLOP: i32 = 8;
/// A right-click request older than this is dropped instead of shown. The
/// worker normally drains it in a few milliseconds; anything slower means a
/// menu was already open or the thread was blocked, and popping the desktop
/// menu that late looks like it appeared by itself.
const RCLICK_MAX_AGE_MS: u64 = 1000;

/// Safety ticks: long once the hook is proven to fire, short if it never did.
const HOOKED_TICK: Duration = Duration::from_millis(5000);
const POLLED_TICK: Duration = Duration::from_millis(250);
/// Fullscreen / battery re-evaluation. Cheap (a handful of Win32 calls) and it
/// rides this worker's wakes, so it never needs a thread of its own.
const SUSPEND_INTERVAL: Duration = Duration::from_millis(500);

static ICONS_HIDDEN: AtomicBool = AtomicBool::new(false);
/// The boxes layer is showing. Distinct from `ICONS_HIDDEN`: the desktop content
/// lives in our own boxes now, so double-clicking blank wallpaper has to hide
/// *that*, not Explorer's icon list.
static CONTENT_HIDDEN: AtomicBool = AtomicBool::new(false);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static DBLCLICK_PENDING: AtomicBool = AtomicBool::new(false);
static DBLCLICK_XY: AtomicU64 = AtomicU64::new(0);
static RCLICK_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Where the right-button came up. The hook decides with the live
/// `WS_EX_TRANSPARENT` state, but that flag is flipped by the hit-test thread
/// up to one evaluation late; the worker re-checks the rect map so a fast
/// cursor landing on a box cannot slip a desktop menu through.
static RCLICK_XY: AtomicU64 = AtomicU64::new(0);
/// When that right-click happened. A request the worker only gets around to
/// much later is stale — the user has moved on and showing a menu then reads
/// as a menu appearing out of nowhere.
static RCLICK_MS: AtomicU64 = AtomicU64::new(0);
static MOUSE_EVENT_SEEN: AtomicBool = AtomicBool::new(false);
static LAST_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
/// Same debounce, kept apart from the icon toggle's stamp: the hook fires a
/// burst of double-clicks for one gesture, and the two toggles must not eat
/// each other's timestamps.
static LAST_CONTENT_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
/// Last time [`reassert_icons_hidden`] ran. The worker ticks twice a second;
/// two `FindWindowEx` walks per tick for a check that only matters after a
/// shell event is wasteful, so it runs on its own 2s cadence.
static LAST_REASSERT_MS: AtomicU64 = AtomicU64::new(0);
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
    fn GetWindowTextW(hwnd: HWND, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn WindowFromPoint(point: Point) -> HWND;
    fn GetParent(hwnd: HWND) -> HWND;
    fn GetAncestor(hwnd: HWND, ga_flags: u32) -> HWND;
    fn GetWindow(hwnd: HWND, u_cmd: u32) -> HWND;
    fn GetWindowRect(hwnd: HWND, lp_rect: *mut Rect) -> BOOL;
    fn GetDesktopWindow() -> HWND;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn SetWindowPos(
        hwnd: HWND,
        hwnd_insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> BOOL;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn SetWindowsHookExW(
        id_hook: i32,
        lpfn: Option<unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>,
        hmod: isize,
        thread_id: u32,
    ) -> isize;
    fn CallNextHookEx(hhk: isize, n_code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn RegisterHotKey(hwnd: HWND, id: i32, modifiers: u32, vk: u32) -> BOOL;
    fn GetDoubleClickTime() -> u32;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
    fn RedrawWindow(hwnd: HWND, lprc_update: *const Rect, hrgn_update: isize, flags: u32) -> BOOL;
    fn ScreenToClient(hwnd: HWND, lp_point: *mut Point) -> BOOL;
    /// The other direction, needed once Explorer hands back an item position:
    /// those are list-view client coordinates, and the click is judged in screen
    /// coordinates.
    fn ClientToScreen(hwnd: HWND, lp_point: *mut Point) -> BOOL;
    /// Used instead of `SendMessage` everywhere this module talks to Explorer:
    /// a synchronous send parks the calling thread for as long as Explorer's UI
    /// thread is busy, and the dblclick worker is the only thing that drains the
    /// double-click queue — once it stalls, later gestures are silently dropped.
    fn SendMessageTimeoutW(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> LRESULT;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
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

#[repr(C)]
#[derive(Clone, Copy)]
struct LvHitTestInfo {
    pt: Point,
    flags: u32,
    i_item: i32,
    i_subitem: i32,
    /// Present since comctl32 6; the desktop view reads it, so the struct has
    /// to be the full 24 bytes rather than the pre-Vista 16.
    i_group: i32,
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

/// Cached window title.
///
/// For a window owned by another process this sends `WM_GETTEXT` and waits, so
/// a hung app would park the caller — `IsHungAppWindow` answers from kernel
/// data and lets us give up on those instead.
fn title_of(hwnd: HWND) -> String {
    if hwnd == 0 {
        return String::new();
    }
    extern "system" {
        fn IsHungAppWindow(hwnd: HWND) -> BOOL;
    }
    if !is_own_process(hwnd) && unsafe { IsHungAppWindow(hwnd) } != 0 {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// True when `hwnd` is owned by this process. `GetWindowThreadProcessId` reads
/// kernel window data, so it is safe on any window.
fn is_own_process(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid == std::process::id()
}

/// True when `hwnd` really is the shell's desktop — not merely something that
/// happens to use one of the desktop's window classes.
///
/// `SHELLDLL_DefView` and `SysListView32` are not desktop-only: a File Explorer
/// folder window hosts its item list with the *same* class names, so an
/// ancestor-chain match called every Explorer window "the desktop" and a
/// double-click inside one toggled the icons. Only the top-level owner is
/// trusted — `Progman` and `WorkerW` are the two surfaces the shell paints the
/// desktop on, and no app window is ever one of those.
fn is_desktop_hwnd(hwnd: HWND) -> bool {
    if hwnd == 0 {
        return false;
    }
    if hwnd == unsafe { GetDesktopWindow() } {
        return true;
    }
    let root = root_window(hwnd);
    let cls = class_of(root);
    cls == "Progman" || cls == "WorkerW"
}

/// Top-level owner of a child window (stop at the first parentless ancestor).
fn root_window(hwnd: HWND) -> HWND {
    let mut cur = hwnd;
    for _ in 0..8 {
        let parent = unsafe { GetParent(cur) };
        if parent == 0 {
            break;
        }
        cur = parent;
    }
    cur
}

/// True when `hwnd` is our own click-through wallpaper layer. Blank desktop
/// areas are covered by that window, so `WindowFromPoint` returns it instead of
/// `Progman`; without this check a desktop double-click never reaches the icon
/// toggle. Interactive boxes and the dock/start menu are not transparent, so
/// their clicks still belong to them.
fn is_own_clickthrough(hwnd: HWND) -> bool {
    if hwnd == 0 {
        return false;
    }
    let root = root_window(hwnd);
    if !is_own_process(root) {
        return false;
    }
    unsafe { GetWindowLongPtrW(root, GWL_EXSTYLE) & WS_EX_TRANSPARENT != 0 }
}

/// Our full-screen wallpaper window, by the title set in `ensure_window`.
/// Boxes render inside it, so a double-click over a box still reaches this and
/// the worker decides whether that box owns the click.
///
/// Only windows this process owns are read: `GetWindowTextW` on a foreign
/// window sends `WM_GETTEXT` and waits for that thread, which is exactly what
/// must never happen on the paths that answer a click.
fn is_wallpaper_window(hwnd: HWND) -> bool {
    if hwnd == 0 {
        return false;
    }
    let root = root_window(hwnd);
    if root == 0 || !is_own_process(root) {
        return false;
    }
    title_of(root).starts_with("NextDesktop Wallpaper")
}

fn covers_point(hwnd: HWND, pt: Point) -> bool {
    let mut r = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return false;
    }
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    visible
        && pt.x >= r.left
        && pt.x < r.right
        && pt.y >= r.top
        && pt.y < r.bottom
}

/// The window that would actually *receive* a click at `pt`.
///
/// `WindowFromPoint` answers with the topmost window containing the point —
/// including our own full-screen click-through layers, which mouse input
/// passes straight through. Taking that answer at face value made a
/// right-click inside Explorer look like a desktop right-click, so the native
/// menu popped up over another app's window. Skips every transparent layer
/// until it reaches a window that really has something under the cursor.
fn click_target_at(pt: Point) -> HWND {
    let first = unsafe { WindowFromPoint(pt) };
    if first == 0 {
        return 0;
    }
    let mut cur = unsafe { GetAncestor(first, GA_ROOT) };
    if cur == 0 {
        cur = first;
    }
    for _ in 0..32 {
        if cur == 0 {
            return first;
        }
        if !is_own_clickthrough(cur) {
            return cur;
        }
        let mut next = unsafe { GetWindow(cur, GW_HWNDNEXT) };
        while next != 0 && !covers_point(next, pt) {
            next = unsafe { GetWindow(next, GW_HWNDNEXT) };
        }
        cur = next;
    }
    first
}

/// Strict desktop test used by the worker before it shows any UI. Also covers
/// the adopted wallpaper surface, which lives *inside* `WorkerW` and therefore
/// is not one of our own roots.
fn click_lands_on_desktop(pt: Point) -> bool {
    let hwnd = click_target_at(pt);
    is_desktop_hwnd(hwnd) || is_wallpaper_window(hwnd) || is_own_clickthrough(hwnd)
}

/// True when the click under the cursor is going to *our own* UI right now.
///
/// Runs inside the mouse hook, so it only uses calls that read kernel window
/// data — no `GetWindowTextW`, no `SendMessage`. The wallpaper layer is the
/// subtle case: it stops being click-through the moment the cursor enters a box
/// (`platform::boxes_layer` flips `WS_EX_TRANSPARENT`), and then the box — or
/// its context menu — owns the click. Without this guard a right-click on a box
/// opened *both* the box menu and the native desktop menu on top of it.
fn owns_interactive_ui(hwnd: HWND) -> bool {
    if hwnd == 0 {
        return false;
    }
    let root = root_window(hwnd);
    if !is_own_process(root) {
        return false;
    }
    unsafe { GetWindowLongPtrW(root, GWL_EXSTYLE) & WS_EX_TRANSPARENT == 0 }
}

/// Pack a cursor point into one AtomicU64 so the hook compares it with a
/// single swap. Coordinates are i32, so the high bits are the y as a u32
/// bit pattern; subtraction happens on the decoded i32, not the raw words.
fn pack_pt(pt: Point) -> u64 {
    (pt.x as u32 as u64) | ((pt.y as u32 as u64) << 32)
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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

/// True while the desktop's own content (the boxes) is hidden by the double
/// click. Read by `boxes_get` so a reloaded page comes back in the right state.
pub fn content_hidden() -> bool {
    CONTENT_HIDDEN.load(Ordering::SeqCst)
}

/// Hide or show the desktop's content — the boxes layer.
///
/// Double-clicking blank wallpaper used to toggle Explorer's *icon* layer.
/// Measured against the now-box-organized desktop that does the wrong thing
/// twice: it hides items the boxes already collected, and showing Explorer's
/// icons requires the wallpaper page to drop its own background, which leaves
/// the desktop black wherever the engine paints (reported as "双击桌面后桌面
/// 是黑色的"). Toggling the content layer keeps the wallpaper painted — only
/// the boxes go away, which is what "hide the desktop content" means once the
/// content is the boxes.
pub fn toggle_desktop_content() -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_CONTENT_TOGGLE_MS.swap(now, Ordering::SeqCst);
    if now.saturating_sub(last) < 500 {
        return CONTENT_HIDDEN.load(Ordering::SeqCst);
    }
    let hidden = !CONTENT_HIDDEN.load(Ordering::SeqCst);
    CONTENT_HIDDEN.store(hidden, Ordering::SeqCst);
    // The hit-test geometry still describes boxes that are no longer on screen.
    // Drop it while the content is away (the wallpaper window goes click-through
    // everywhere, so the next double-click reaches the desktop), and hand the
    // layer its interactivity back when it returns — it re-reports its rects on
    // remount.
    if hidden {
        crate::platform::set_enabled(false);
        crate::platform::set_rects(Vec::new());
        // Widgets share the same surface: hide their rects too, or a
        // double-click over a widget would stop reaching the desktop.
        crate::platform::set_widgets_enabled(false);
        crate::platform::set_widget_rects(Vec::new());
    } else {
        crate::platform::set_enabled(true);
        crate::platform::set_widgets_enabled(crate::widgets::layer_enabled());
    }
    crate::platform::emit_desktop_content_event(hidden);
    hidden
}

/// Diagnostic only — deliberately does **not** touch the icon layer's styles.
///
/// This used to clear `WS_EX_LAYERED` from `SHELLDLL_DefView` to unstick icons
/// that "never got layered attributes". On Windows 11 that window is layered
/// *by design* and clearing the bit stops Explorer painting altogether: the
/// desktop went solid black — no wallpaper, no icons — with `DefView`
/// `visible=true` and `SysListView32` still reporting 666 items. Reproduced
/// 2026-11-18 23:23 (log: "cleared leftover WS_EX_LAYERED on icon layer"
/// immediately followed by a black desktop), fixed by explorer restart only.
/// So the bit stays exactly as Explorer left it; this function just records
/// what it saw.
fn unlayer_icon_window(hwnd: HWND) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ex & WS_EX_LAYERED != 0 {
            crate::blog("desktop_shell: icon layer is layered (left alone)");
        }
    }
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
    // Explorer keeps the actual items in `SysListView32`. Hiding the parent
    // is enough to hide them, but another actor (the fullscreen game, an
    // Explorer context-menu toggle) can clear the child's own WS_VISIBLE.
    // Showing only `SHELLDLL_DefView` then leaves a visible parent with a
    // hidden list: wallpaper back, icons still gone. Keep both in sync.
    let list_c = wide("SysListView32");
    let list = unsafe { FindWindowExW(def, 0, list_c.as_ptr(), std::ptr::null()) };
    let cmd = if hidden { SW_HIDE } else { SW_SHOW };
    // Hide only the item list, never `SHELLDLL_DefView` itself.
    //
    // Measured 2026-11-19: double-clicking the wallpaper (which hides the icons)
    // turned the whole desktop black — wallpaper gone, boxes and widgets still
    // drawn, because those are our own windows. On Windows 11 `SHELLDLL_DefView`
    // is the composition surface that draws *both* the wallpaper and the icons
    // (that is why Explorer keeps it layered), so `ShowWindow(def, SW_HIDE)`
    // removes the wallpaper as well. Hiding `SysListView32` alone leaves the
    // parent alive and painting, which is exactly the Coodesker arrangement and
    // the only one that keeps the sky on screen.
    let adopt = crate::platform::adopt_active();
    let _ = adopt;
    unsafe {
        if list != 0 {
            let _ = ShowWindow(list, cmd);
        } else {
            crate::blog("desktop_shell: SysListView32 not found — icons untouched");
        }
        // Showing is safe and needs both: measured 2026-11-19 that
        // `ShowWindow(list, SW_SHOW)` alone left the list hidden (DefView
        // visible, 666 items, `vis=False`, desktop bare). Explorer re-applies
        // its own visibility when the view is shown, so show the parent too —
        // unlike hiding, showing cannot take the wallpaper away.
        if !hidden {
            let _ = ShowWindow(def, SW_SHOW);
        }
    }
    if !hidden {
        // Showing is also the restore path (exit / dirty-exit repair). Undo any
        // leftover layered bit so the icons actually paint again.
        unlayer_icon_window(def);
        unlayer_icon_window(list);
    }
    reg_clear_hideicons();
    if !hidden {
        // Showing is also the restore path (exit / dirty-exit repair). Clear the
        // persisted view flag too, or the next Explorer start hides them again.
        reg_clear_view_noicons();
    }
    ICONS_HIDDEN.store(hidden, Ordering::SeqCst);
    // The engine wallpaper window sits above Explorer's icon layer. Showing
    // the icons alone leaves them covered by an opaque wallpaper `<img>`; the
    // wallpaper page listens to this event and drops its background to
    // transparent while icons are visible, so they show through (boxes stay).
    crate::platform::emit_desktop_icons_event(hidden);
    Ok(())
}

/// At logon Explorer's `SHELLDLL_DefView` can register a beat after our
/// autostart launches; the one-shot hide then finds nothing and leaves the
/// desktop icons on screen. Poll for the icon layer until it appears, then
/// hide. Runs on a worker thread, gives up after ~20 s.
pub fn spawn_icon_hide_retry() {
    std::thread::spawn(|| {
        for attempt in 1..=20u32 {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            match set_desktop_icons_hidden(true) {
                Ok(()) => {
                    crate::blog(&format!("icon hide retry: succeeded on attempt {attempt}"));
                    return;
                }
                Err(e) => crate::blog(&format!("icon hide retry {attempt}: {e}")),
            }
        }
        crate::blog("icon hide retry: gave up after 20s");
    });
}

/// Companion process that outlives the app: `NextDesktop.exe --restore-guard <pid>`.
///
/// Nothing of ours runs when the process is killed, and that is exactly the
/// case that left the desktop icon-less ("软件自己死了，怎么不显示我原本的桌面").
/// The guard holds a synchronize handle on the app, blocks on it, and the
/// moment it goes away — crash, Task Manager, logoff — puts the desktop back
/// and brings the app up again unless the quit was a clean one.
///
/// The brake against a startup crash loop is the run marker: it stores when
/// this run began, so a death within [`GUARD_MIN_UPTIME`] means the app never
/// got far enough to be worth restarting.
pub fn restore_guard(parent: u32) {
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
        fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = u32::MAX;
    /// Shorter than this and the app is crash-looping: one restart of a
    /// two-second crash only doubles the crash.
    const GUARD_MIN_UPTIME: std::time::Duration = std::time::Duration::from_secs(60);

    let began = std::time::Instant::now();
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, parent) };
    if handle == 0 {
        // Already gone before we attached — restore, then treat it as dirty.
        crate::blog("restore guard: parent already gone on attach");
        restore_desktop_icons();
        reg_clear_hideicons();
        return;
    }
    unsafe {
        WaitForSingleObject(handle, INFINITE);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(handle, &mut code);
        let _ = CloseHandle(handle);
        crate::blog(&format!(
            "restore guard: parent {parent} exited code={code} after {}s",
            began.elapsed().as_secs()
        ));
        // Clean quit: the app deletes the marker itself and exits 0.
        let marker = crate::config::read_run_marker();
        let clean = code == 0 && marker.is_none();
        if clean {
            restore_desktop_icons();
            reg_clear_hideicons();
        } else {
            // A death, not a quit: put the desktop back the way it was before
            // NextDesktop touched it — original wallpaper, icons, stock taskbar.
            crate::restore_system_state("restore guard");
        }
        crate::blog("restore guard: desktop handed back");
        if clean {
            return;
        }
        let ran = marker
            .map(|m| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                std::time::Duration::from_millis(now.saturating_sub(m.started_ms))
            })
            .unwrap_or_else(|| began.elapsed());
        if ran < GUARD_MIN_UPTIME {
            crate::blog(&format!(
                "restore guard: app ran only {}s — not restarting it",
                ran.as_secs()
            ));
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            crate::blog(&format!("restore guard: restarting {}", exe.display()));
            let _ = std::process::Command::new(exe)
                .current_dir(crate::paths::root())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
}

/// Hand the icon layer back to whoever owns it: quit / dirty-exit repair, the
/// launch-time reset, and turning the boxes layer off.
///
/// Unlike the interactive toggle this must not fight a third-party desktop
/// manager. Coodesker parks its own surface (`_cls_desk_`) inside
/// `SHELLDLL_DefView` and keeps Explorer's `SysListView32` hidden while it draws
/// the icons itself. Force-showing the list and clearing `HideIcons` here (what
/// the plain toggle does) clobbers that manager and leaves the desktop blank
/// after quit — the "desktop doesn't restore" report. When such a surface is
/// present, hand the icon layer back untouched; only undo a leftover layered
/// bit and ask for a repaint.
pub fn restore_desktop_icons() {
    // Registry first, and unconditionally: both forms outlive a shell restart,
    // so undoing only the window state leaves the desktop blank the next time
    // Explorer starts (measured 2026-11-17: three restarts came back empty).
    reg_clear_hideicons();
    reg_clear_view_noicons();
    let progman_c = wide("Progman");
    let progman = unsafe { FindWindowExW(0, 0, progman_c.as_ptr(), std::ptr::null()) };
    let def_c = wide("SHELLDLL_DefView");
    let mut def = if progman != 0 {
        unsafe { FindWindowExW(progman, 0, def_c.as_ptr(), std::ptr::null()) }
    } else {
        0
    };
    if def == 0 {
        // Walk every WorkerW, not just the first one. Explorer can park the icon
        // layer under a later WorkerW (a wallpaper engine, a secondary-monitor
        // host), and stopping at the first one is why the restore silently gave
        // up and left the desktop icon-less after a crash.
        let worker_c = wide("WorkerW");
        let mut worker: HWND = 0;
        loop {
            worker = unsafe { FindWindowExW(0, worker, worker_c.as_ptr(), std::ptr::null()) };
            if worker == 0 {
                break;
            }
            let found = unsafe { FindWindowExW(worker, 0, def_c.as_ptr(), std::ptr::null()) };
            if found != 0 {
                def = found;
                break;
            }
        }
    }
    if def == 0 {
        crate::blog("restore: SHELLDLL_DefView not found — icon layer untouched");
        ICONS_HIDDEN.store(false, Ordering::SeqCst);
        return;
    }
    let list_c = wide("SysListView32");
    let list = unsafe { FindWindowExW(def, 0, list_c.as_ptr(), std::ptr::null()) };
    unlayer_icon_window(def);
    unlayer_icon_window(list);
    // Show *both*. Hiding only `SysListView32` (what the toggle does) leaves a
    // visible parent with a hidden list, and a third-party desk manager owning
    // `_cls_desk_` used to make this function return early with just the parent
    // re-shown — the exact "图标没回来" state. Showing the list is idempotent.
    unsafe {
        if list != 0 {
            let _ = ShowWindow(list, SW_SHOW);
        }
        let _ = ShowWindow(def, SW_SHOW);
        let _ = RedrawWindow(def, std::ptr::null(), 0, RDW_REFRESH);
    }
    ICONS_HIDDEN.store(false, Ordering::SeqCst);
    crate::platform::emit_desktop_icons_event(false);
    crate::blog("restore: desktop icons shown");
}

pub fn icons_hidden() -> bool {
    ICONS_HIDDEN.load(Ordering::SeqCst)
}

/// Re-apply the hidden state if something put the icon layer back.
///
/// Explorer rebuilds `SHELLDLL_DefView` on a shell restart, a display change or
/// a wallpaper/DWM switch, and the rebuilt window is visible again — the icons
/// "suddenly come back" with no user action. Keeping the flag and the window in
/// sync here means any such event self-heals on the next tick instead of
/// leaving a desktop covered in icons until the next double-click.
pub fn reassert_icons_hidden() {
    if !ICONS_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if now.saturating_sub(LAST_REASSERT_MS.load(Ordering::SeqCst)) < 2000 {
        return;
    }
    LAST_REASSERT_MS.store(now, Ordering::SeqCst);
    extern "system" {
        fn IsWindowVisible(hwnd: HWND) -> BOOL;
    }
    let def = find_folder_view();
    if def == 0 {
        // Layer is gone entirely (explorer restarting) — nothing to do until it
        // exists again; do not clear the flag, or the re-hide would be lost.
        return;
    }
    if unsafe { IsWindowVisible(def) } != 0 {
        crate::blog("desktop_shell: icon layer came back on its own — re-hiding");
        let _ = set_desktop_icons_hidden(true);
    }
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

/// Fallback for [`icon_index_at`]: true when an icon is currently selected.
/// Telling "the double-click landed on an icon" from "it landed on blank
/// wallpaper" this way only works *after* Explorer has processed the click: a
/// click on empty space clears the selection, a click on an icon sets it.
/// Reading it while the mouse message is still on its way returns the selection
/// left over from before the gesture, which is why the caller waits first.
/// Conservative: an unreachable view reports "selected" so a stray probe never
/// hides icons the user was trying to double-click onto.
fn click_has_selection() -> bool {
    let list = find_folder_view();
    if list == 0 || unsafe { IsWindowVisible(list) } == 0 {
        return true;
    }
    let mut result = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            list,
            LVM_GETSELECTEDCOUNT,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
            200,
            &mut result,
        )
    };
    if ok == 0 {
        return true;
    }
    result > 0
}

/// Where the last [`icon_index_at`] gave up. The double-click worker only needs
/// "no answer", but a probe that silently always answers "no" is indistinguishable
/// from a working one — and `--iconprobe` is how the probe gets checked, in a
/// process whose `blog` target and console are both unusable.
static LAST_PROBE_WHERE: AtomicU8 = AtomicU8::new(0);
/// Win32 error and target pid behind `LAST_PROBE_WHERE`: "OpenProcess failed"
/// is only actionable once the code says *why* (5 = rights, 87 = bad pid).
static LAST_PROBE_ERR: AtomicU32 = AtomicU32::new(0);
static LAST_PROBE_PID: AtomicU32 = AtomicU32::new(0);
const WHERE_NO_VIEW: u8 = 1;
const WHERE_NO_PID: u8 = 2;
const WHERE_SCREEN_TO_CLIENT: u8 = 3;
const WHERE_OPEN_PROCESS: u8 = 4;
const WHERE_ALLOC: u8 = 5;
const WHERE_WRITE: u8 = 6;
const WHERE_SEND: u8 = 7;
const WHERE_READ: u8 = 8;

fn probe_where_name(code: u8) -> &'static str {
    match code {
        WHERE_NO_VIEW => "no-view",
        WHERE_NO_PID => "no-pid",
        WHERE_SCREEN_TO_CLIENT => "ScreenToClient",
        WHERE_OPEN_PROCESS => "OpenProcess",
        WHERE_ALLOC => "VirtualAllocEx",
        WHERE_WRITE => "WriteProcessMemory",
        WHERE_SEND => "SendMessageTimeout",
        WHERE_READ => "ReadProcessMemory",
        _ => "unknown",
    }
}

fn probe_failed(where_step: u8, err: u32) -> Option<i32> {
    LAST_PROBE_WHERE.store(where_step, Ordering::SeqCst);
    LAST_PROBE_ERR.store(err, Ordering::SeqCst);
    crate::blog(&format!(
        "desktop_shell: icon hit-test failed at {} err={err} pid={}",
        probe_where_name(where_step),
        LAST_PROBE_PID.load(Ordering::SeqCst)
    ));
    None
}

/// Explorer's remote scratch block, kept for the life of the process it belongs
/// to, plus the Win32 entry points that touch it.
///
/// The block is committed once per Explorer pid and reused by every hit test.
/// Allocating and releasing it per point churns the target's address space, and
/// the *next* `VirtualAllocEx` — with a `NULL` hint, which is precisely what
/// asks Windows to hunt through that churned space — then fails outright. The
/// probe would report that as an Explorer hit-test failure, when it is a
/// bookkeeping failure of our own.
struct RemoteScratch {
    proc: isize,
    block: *mut u8,
    pid: u32,
}

// Raw pointers are not `Send`, but this one is only ever handed out while the
// `SCRATCH` lock is held, from the double-click worker and the probe CLI.
unsafe impl Send for RemoteScratch {}

const SCRATCH_BYTES: usize = 4096;
static SCRATCH: Mutex<Option<RemoteScratch>> = Mutex::new(None);

/// `PROCESS_QUERY_LIMITED_INFORMATION | VM_OPERATION | VM_READ | VM_WRITE`
const PROCESS_RW: u32 = 0x1000 | 0x0008 | 0x0010 | 0x0020;
const MEM_COMMIT_RESERVE: u32 = 0x1000 | 0x2000;
const MEM_RELEASE: u32 = 0x4000;
const PAGE_READWRITE: u32 = 0x04;

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn VirtualAllocEx(
        proc: isize,
        addr: *const u8,
        size: usize,
        alloc_type: u32,
        protect: u32,
    ) -> *mut u8;
    fn VirtualFreeEx(proc: isize, addr: *mut u8, size: usize, free_type: u32) -> i32;
    fn WriteProcessMemory(
        proc: isize,
        base: *mut u8,
        buf: *const u8,
        size: usize,
        written: *mut usize,
    ) -> i32;
    fn ReadProcessMemory(
        proc: isize,
        base: *const u8,
        buf: *mut u8,
        size: usize,
        read: *mut usize,
    ) -> i32;
}

fn release_scratch(old: RemoteScratch) {
    unsafe {
        VirtualFreeEx(old.proc, old.block, 0, MEM_RELEASE);
        CloseHandle(old.proc);
    }
}

/// Discard the cached block: after any failure the handle or the memory behind
/// it is the suspect, and the next probe should start from a clean one.
fn forget_scratch() {
    if let Some(old) = SCRATCH
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    {
        release_scratch(old);
    }
}

fn remote_scratch(pid: u32) -> Result<(isize, *mut u8), (u8, u32)> {
    let mut guard = SCRATCH.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(r) = guard.as_ref() {
        if r.pid == pid {
            return Ok((r.proc, r.block));
        }
    }
    if let Some(old) = guard.take() {
        release_scratch(old);
    }
    let proc = unsafe { OpenProcess(PROCESS_RW, 0, pid) };
    if proc == 0 {
        return Err((WHERE_OPEN_PROCESS, last_error()));
    }
    let block = unsafe {
        VirtualAllocEx(
            proc,
            std::ptr::null(),
            SCRATCH_BYTES,
            MEM_COMMIT_RESERVE,
            PAGE_READWRITE,
        )
    };
    if block.is_null() {
        let err = last_error();
        unsafe { CloseHandle(proc) };
        return Err((WHERE_ALLOC, err));
    }
    *guard = Some(RemoteScratch { proc, block, pid });
    Ok((proc, block))
}

/// Which desktop icon, if any, covers a screen point.
///
/// `Some(i >= 0)` is an icon, `Some(-1)` is blank wallpaper, and `None` means
/// the probe could not run or Explorer did not answer — the caller then falls
/// back to [`click_has_selection`], which infers the same thing from the
/// selection the click left behind and needs a settle delay to be accurate.
///
/// Pure geometry: a hidden icon layer still answers, because the items are
/// where they always were. Visibility is the caller's policy, not part of the
/// answer.
///
/// The answer comes from `LVM_SUBITEMHITTEST`, whose `lParam` is a pointer to
/// an `LVHITTESTINFO` that *Explorer* reads and writes. Handing it the address
/// of one of our own structs would make Explorer dereference that address in
/// its own address space — garbage, or a crash in comctl32. So the struct is
/// allocated in Explorer, the point copied in, the message sent, and the answer
/// copied back out. The allocations talk to the kernel, not Explorer's UI
/// thread, so only the message itself can be slow, and that is capped.
fn icon_index_at(pt_screen: Point) -> Option<i32> {
    // Cleared first: the reason code only describes *this* probe.
    LAST_PROBE_WHERE.store(0, Ordering::SeqCst);
    let list = find_folder_view();
    if list == 0 {
        return probe_failed(WHERE_NO_VIEW, last_error());
    }
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(list, &mut pid) } == 0 || pid == 0 {
        return probe_failed(WHERE_NO_PID, last_error());
    }
    LAST_PROBE_PID.store(pid, Ordering::SeqCst);
    let mut probe = LvHitTestInfo {
        pt: pt_screen,
        flags: 0,
        i_item: -1,
        i_subitem: 0,
        i_group: 0,
    };
    // The hit test works in the list view's client coordinates.
    if unsafe { ScreenToClient(list, &mut probe.pt) } == 0 {
        return probe_failed(WHERE_SCREEN_TO_CLIENT, last_error());
    }

    let size = std::mem::size_of::<LvHitTestInfo>();
    let (proc, remote) = match remote_scratch(pid) {
        Ok(pair) => pair,
        Err((where_step, err)) => return probe_failed(where_step, err),
    };
    let mut answer = probe;
    let res: Result<i32, (u8, u32)> = unsafe {
        let mut written = 0usize;
        let wrote = WriteProcessMemory(
            proc,
            remote,
            &probe as *const LvHitTestInfo as *const u8,
            size,
            &mut written,
        ) != 0
            && written == size;
        let wrote_err = last_error();
        // The message's own return value is only the item index, and "no item
        // here" also reports an index (the one above the point), so the flags
        // Explorer wrote back into the struct are what make the answer
        // conclusive — hence the read-back before anything is trusted.
        let out = if !wrote {
            Err((WHERE_WRITE, wrote_err))
        } else if SendMessageTimeoutW(
            list,
            LVM_SUBITEMHITTEST,
            0,
            remote as isize,
            SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
            200,
            std::ptr::null_mut(),
        ) == 0
        {
            Err((WHERE_SEND, last_error()))
        } else {
            let read = ReadProcessMemory(
                proc,
                remote,
                &mut answer as *mut LvHitTestInfo as *mut u8,
                size,
                std::ptr::null_mut(),
            ) != 0;
            let read_err = last_error();
            if !read {
                Err((WHERE_READ, read_err))
            } else {
                Ok(if answer.flags & LVHT_ONITEM != 0 {
                    answer.i_item
                } else {
                    -1
                })
            }
        };
        out
    };
    match res {
        Ok(item) => Some(item),
        // A failed write or read makes the cached block (and the handle behind
        // it) the suspect, so the next probe rebuilds it. A failed *send* is not
        // about our bookkeeping: either Explorer's UI thread was too busy to
        // answer within the cap — a re-layout of hundreds of icons does that —
        // or the list view we just looked up has gone away. Releasing the block
        // then only adds a second reason for every following probe to fail.
        Err((where_step, err)) => {
            if where_step != WHERE_SEND {
                forget_scratch();
            }
            probe_failed(where_step, err)
        }
    }
}

/// `LVM_GETITEMPOSITION` (WM_USER+16) and `LVM_FINDITEMW` (WM_USER+83). The
/// values matter more than the names suggest: WM_USER+0 is `LVM_GETBKCOLOR`, so
/// a "position" probe built on it answers with the *back colour* — `0,0` — and
/// the caller reads that as a real icon position. Cross-checked against the
/// `windows` crate constants (4112 and 4179), not memory.
const LVM_GETITEMPOSITION: u32 = 0x1010;
const LVM_FINDITEMW: u32 = 0x1053;
/// `LVFI_STRING`: match the item's display text. `0x0001` is `LVFI_PARAM`, which
/// compares the `lParam` we deliberately left at zero — every icon with no
/// lParam would match, and item 0 would come back as "our" marker.
const LVFI_STRING: u32 = 0x0002;

/// `LVFINDINFOW`. `repr(C)` puts the `LPARAM` where commctl32 reads it: the
/// 32-bit `flags` is followed by padding, then the pointer, then the pointer-
/// sized param. comctl32 6 also reads `pt` and `vkDirection` off the end (they
/// drive the directional search), so the struct has to be the full 40 bytes —
/// a 24-byte one leaves Explorer reading whatever was last in our scratch block
/// for the fields it was told to look at. A hand-packed 4-byte layout would be
/// worse still: the text pointer would land in the padding and a name plainly
/// on the desktop would come back "not found".
#[repr(C)]
struct LvFindInfoW {
    flags: u32,
    psz_text: *const u16,
    l_param: isize,
    pt: Point,
    vk_direction: u32,
}

/// Offsets inside the remote scratch block: the name first, then the structs.
const REMOTE_TEXT: usize = 0;
const REMOTE_FIND: usize = 1024;
const REMOTE_POINT: usize = 2048;

/// Reports the failure exactly like [`probe_failed`] but answers with this
/// function's own value type, so a step that produced no index still leaves one
/// reason in the log.
fn probe_failed_no_index(where_step: u8, err: u32) -> Option<(i32, Point)> {
    probe_failed(where_step, err);
    None
}

/// Where a *named* desktop icon is, according to Explorer itself.
///
/// Returns `(index, screen point of the icon's top-left)`, or `None` when the
/// name is not on the desktop or Explorer would not answer.
///
/// This exists because a hit test answers with the item's **rank**, not its
/// identity: the cell under a pixel reports "index 188", and which file that is
/// depends on how the view is sorted. So a test that wants to click one specific
/// icon — and nothing else — cannot find it by diffing layouts; it has to ask
/// `LVM_FINDITEMW` for the index of that name, then `LVM_GETITEMPOSITION` for
/// where Explorer put it.
fn icon_position_of_name(name: &str) -> Option<(i32, Point)> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    if wide.len() * 2 > REMOTE_FIND {
        crate::blog("desktop_shell: icon name too long for the probe scratch block");
        return None;
    }
    let list = find_folder_view();
    if list == 0 {
        return probe_failed_no_index(WHERE_NO_VIEW, last_error());
    }
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(list, &mut pid) } == 0 || pid == 0 {
        return probe_failed_no_index(WHERE_NO_PID, last_error());
    }
    LAST_PROBE_PID.store(pid, Ordering::SeqCst);
    let (proc, block) = match remote_scratch(pid) {
        Ok(pair) => pair,
        Err((where_step, err)) => return probe_failed_no_index(where_step, err),
    };
    // Zero the whole 24 bytes before filling the fields. `repr(C)` leaves 4
    // bytes of padding after `flags`, and the write sends those bytes to
    // Explorer verbatim — where a newer commctl32 reads its group filter. Stack
    // garbage there can quietly retarget the search, so the block crosses the
    // process boundary with every byte decided.
    let mut find: LvFindInfoW = unsafe { std::mem::zeroed() };
    find.flags = LVFI_STRING;
    find.psz_text = unsafe { block.add(REMOTE_TEXT) as *const u16 };
    let res: Result<(i32, Point), (u8, u32)> = unsafe {
        let mut written = 0usize;
        let text_ok = WriteProcessMemory(
            proc,
            block.add(REMOTE_TEXT),
            wide.as_ptr() as *const u8,
            wide.len() * 2,
            &mut written,
        ) != 0
            && written == wide.len() * 2;
        let mut find_ok = false;
        if text_ok {
            let mut w2 = 0usize;
            find_ok = WriteProcessMemory(
                proc,
                block.add(REMOTE_FIND),
                &find as *const LvFindInfoW as *const u8,
                std::mem::size_of::<LvFindInfoW>(),
                &mut w2,
            ) != 0
                && w2 == std::mem::size_of::<LvFindInfoW>();
        }
        let text_err = last_error();
        if !text_ok || !find_ok {
            Err((WHERE_WRITE, text_err))
        } else {
            let mut result: usize = 0;
            // -1 = "search from the first item". Index 0 would mean "start after
            // item 0" and quietly leave the top-left icon unfindable.
            if SendMessageTimeoutW(
                list,
                LVM_FINDITEMW,
                (-1isize) as WPARAM,
                block.add(REMOTE_FIND) as isize,
                SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
                2000,
                &mut result,
            ) == 0
            {
                Err((WHERE_SEND, last_error()))
            } else {
                let index = result as i32;
                if index < 0 {
                    Ok((index, Point { x: 0, y: 0 }))
                } else if SendMessageTimeoutW(
                    list,
                    LVM_GETITEMPOSITION,
                    index as WPARAM,
                    block.add(REMOTE_POINT) as isize,
                    SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
                    2000,
                    std::ptr::null_mut(),
                ) == 0
                {
                    Err((WHERE_SEND, last_error()))
                } else {
                    let mut pos = Point { x: 0, y: 0 };
                    let mut read = 0usize;
                    if ReadProcessMemory(
                        proc,
                        block.add(REMOTE_POINT),
                        &mut pos as *mut Point as *mut u8,
                        std::mem::size_of::<Point>(),
                        &mut read,
                    ) == 0
                        || read != std::mem::size_of::<Point>()
                    {
                        Err((WHERE_READ, last_error()))
                    } else {
                        // Item positions are in the list view's client coordinates,
                        // which is not the screen the click arrives on.
                        if ClientToScreen(list, &mut pos) == 0 {
                            Err((WHERE_SCREEN_TO_CLIENT, last_error()))
                        } else {
                            Ok((index, pos))
                        }
                    }
                }
            }
        }
    };
    match res {
        Ok(pair) => Some(pair),
        Err((where_step, err)) => {
            if where_step != WHERE_SEND {
                forget_scratch();
            }
            probe_failed_no_index(where_step, err)
        }
    }
}

/// `LVM_SETITEMPOSITION` (WM_USER+15 = 4111, checked against the `windows` crate
/// bindings rather than recalled). Its `lParam` is a `MAKEPOINT` **value**, not a
/// pointer, so unlike every other probe here it needs no remote scratch.
const LVM_SETITEMPOSITION: u32 = 0x100F;

/// Move a *named* desktop icon to a screen point, probe-only.
///
/// A test that wants to double-click one specific icon has to be able to put that
/// icon somewhere it can reach: on a 679-item desktop the shell is free to drop a
/// new folder past the last column, and a fresh marker at `x=2563` on a 2560-wide
/// screen is not clickable no matter how accurately the probe reports where it is.
/// Returns the icon's new screen position, so the caller can confirm the move stuck
/// (with auto-arrange on, Explorer immediately puts it back).
fn move_icon_to_screen(name: &str, target_screen: Point) -> Option<(i32, Point)> {
    let (index, _) = icon_position_of_name(name)?;
    if index < 0 {
        crate::blog("desktop_shell: move target is not on the desktop");
        return None;
    }
    let list = find_folder_view();
    if list == 0 {
        return probe_failed_no_index(WHERE_NO_VIEW, last_error());
    }
    // The message works in the list view's client coordinates.
    let mut client = target_screen;
    if unsafe { ScreenToClient(list, &mut client) } == 0 {
        return probe_failed_no_index(WHERE_SCREEN_TO_CLIENT, last_error());
    }
    let packed = ((client.y as LPARAM) << 16) | ((client.x as LPARAM) & 0xFFFF);
    let ok = unsafe {
        SendMessageTimeoutW(
            list,
            LVM_SETITEMPOSITION,
            index as WPARAM,
            packed,
            SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
            2000,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return probe_failed_no_index(WHERE_SEND, last_error());
    }
    icon_position_of_name(name)
}

/// Primary monitor size in physical pixels. The probe needs it because Explorer
/// keeps laying desktop icons past the edge of the screen, and a hit test answers
/// for those coordinates like any other.
fn primary_screen_size() -> (i32, i32) {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    unsafe { (GetSystemMetrics(0), GetSystemMetrics(1)) }
}

/// `NextDesktop.exe --iconprobe [x,y ...]`: ask Explorer which desktop icon covers
/// each point and write the answer to `%TEMP%\nextdesktop-iconprobe.log`. A
/// GUI-subsystem exe has no console to talk to, so the file is the transcript
/// (the `icon_probe` example is a console build of the same code).
///
/// Without arguments it walks a grid, which is how a gap is found on a desktop
/// whose icons cover every pixel — and each line also carries the worker's own
/// "is this really the desktop" verdict, so a gap can be picked that an
/// injected double-click cannot land inside another app.
pub fn icon_probe_cli() {
    // A POSIX shell hands a native process `TEMP=/tmp`, which is *relative*
    // there, so a transcript written under it lands next to nothing and the run
    // looks like it never happened. Fall back to the exe's own folder.
    let mut dir = std::env::temp_dir();
    if !dir.is_absolute() {
        dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf()))
            .unwrap_or(dir);
    }
    let path = dir.join("nextdesktop-iconprobe.log");
    let _ = std::fs::write(&path, "iconprobe start\n");
    {
        // A panic here would otherwise vanish: the release exe has no console,
        // so the default hook's message goes nowhere and the run looks like it
        // never happened. Record it in the transcript instead.
        let hook_path = path.clone();
        std::panic::set_hook(Box::new(move |info| {
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&hook_path) {
                use std::io::Write as _;
                let _ = writeln!(f, "panic: {info}");
            }
        }));
    }
    let mut out = Probe {
        lines: Vec::new(),
        path: path.clone(),
    };
    out.say(format!("iconprobe transcript={}", path.display()));
    let list = find_folder_view();
    out.say(format!(
        "iconprobe view={list:#x} listVisible={}",
        list != 0 && unsafe { IsWindowVisible(list) } != 0
    ));
    probe_access_ladder(list, &mut out);
    let argv: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--iconprobe")
        .collect();
    // `move:<name>,<screenX>,<screenY>` first, so a following `find:` reports where
    // the icon ended up rather than where it was before.
    for a in &argv {
        let Some(spec) = a.strip_prefix("move:") else {
            continue;
        };
        let mut parts = spec.splitn(3, ',');
        let (Some(name), Some(x), Some(y)) = (parts.next(), parts.next(), parts.next()) else {
            out.say(format!("iconprobe move=\"{spec}\" bad-spec"));
            continue;
        };
        let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>()) else {
            out.say(format!("iconprobe move=\"{spec}\" bad-coords"));
            continue;
        };
        match move_icon_to_screen(name, Point { x, y }) {
            Some((index, pos)) => out.say(format!(
                "iconprobe move=\"{name}\" -> index={index} now={},{}",
                pos.x, pos.y
            )),
            None => out.say(format!("iconprobe move=\"{name}\" probe-failed")),
        }
    }
    // `find:<name>`: where Explorer itself puts that icon. One line per name, with
    // a `clickable=` point the hit test confirms belongs to the *same* index — a
    // script that clicks the item position alone would be clicking the label area,
    // and a click that misses the icon is not a proof of anything.
    let (screen_w, screen_h) = primary_screen_size();
    for a in &argv {
        let Some(name) = a.strip_prefix("find:") else {
            continue;
        };
        match icon_position_of_name(name) {
            Some((-1, _)) => out.say(format!("iconprobe find=\"{name}\" index=NOT-FOUND")),
            Some((index, pos)) => {
                let mut clickable = String::from("none");
                'near: for dy in (0..=72).step_by(8) {
                    for dx in (0..=72).step_by(8) {
                        let p = Point {
                            x: pos.x + dx,
                            y: pos.y + dy,
                        };
                        // The hit test happily answers for pixels that are not on
                        // any monitor — a desktop with hundreds of icons runs
                        // columns past the right edge — and a point there is not
                        // something a script can click.
                        if p.x < 0 || p.y < 0 || p.x >= screen_w || p.y >= screen_h {
                            continue;
                        }
                        if icon_index_at(p) == Some(index) {
                            clickable = format!("{},{}", p.x, p.y);
                            break 'near;
                        }
                    }
                }
                out.say(format!(
                    "iconprobe find=\"{name}\" index={index} pos={},{} clickable={clickable}",
                    pos.x, pos.y
                ));
            }
            None => out.say(format!("iconprobe find=\"{name}\" probe-failed")),
        }
    }
    let asked: Vec<Point> = argv
        .iter()
        .filter(|a| !a.starts_with("find:") && !a.starts_with("move:"))
        .filter_map(|a| {
            let (x, y) = a.split_once(',')?;
            Some(Point {
                x: x.trim().parse().ok()?,
                y: y.trim().parse().ok()?,
            })
        })
        .collect();

    let mut blanks = 0usize;
    if asked.is_empty() && argv.is_empty() {
        let (w, h) = primary_screen_size();
        out.say(format!("iconprobe screen={w}x{h} grid=48"));
        'grid: for y in (12..h).step_by(48) {
            for x in (12..w).step_by(48) {
                let p = Point { x, y };
                let hit = icon_index_at(p);
                if hit.is_none() {
                    out.say(out_line(&p, hit));
                    break 'grid;
                }
                // Every gap is worth reporting (one becomes the click target);
                // icon hits only need a few, as proof the probe tells them
                // apart from gaps.
                if hit == Some(-1) {
                    blanks += 1;
                    out.say(out_line(&p, hit));
                    // Stopping early keeps the probe well inside the shell
                    // worker's 2 s re-assert tick.
                    if blanks >= 10 {
                        break 'grid;
                    }
                } else if blanks == 0 {
                    out.say(out_line(&p, hit));
                }
            }
        }
    } else {
        for p in &asked {
            let hit = icon_index_at(*p);
            if hit == Some(-1) {
                blanks += 1;
            }
            out.say(out_line(p, hit));
        }
    }
    out.say(format!("iconprobe probed blank={blanks}"));
}

/// One transcript line for a point: the hit-test answer — including which step
/// gave up, when it gave up — plus the worker's own "is this the desktop"
/// verdict for the same point, so a reported gap is a gap an injected
/// double-click will not land inside another app. The box rects are
/// deliberately not reported: they live in the running app's process, and a
/// fresh CLI process would answer "not in a box" for every point.
fn out_line(p: &Point, hit: Option<i32>) -> String {
    let what = match hit {
        Some(-1) => "blank".to_string(),
        Some(i) => format!("item {i}"),
        None => format!(
            "inconclusive/{}(err {} on pid {})",
            probe_where_name(LAST_PROBE_WHERE.load(Ordering::SeqCst)),
            LAST_PROBE_ERR.load(Ordering::SeqCst),
            LAST_PROBE_PID.load(Ordering::SeqCst)
        ),
    };
    format!(
        "({}, {}) hit={what} desktop={}",
        p.x,
        p.y,
        click_lands_on_desktop(*p)
    )
}

struct Probe {
    lines: Vec<String>,
    path: std::path::PathBuf,
}

impl Probe {
    /// Written through on every line, so a probe that dies halfway still leaves
    /// the answers it did get.
    fn say(&mut self, line: String) {
        use std::io::Write as _;
        self.lines.push(line.clone());
        let _ = std::fs::write(&self.path, self.lines.join("\n"));
        let _ = writeln!(std::io::stdout(), "{line}");
    }
}

/// Why `icon_index_at` cannot open the shell process from *this* process: the
/// hit test needs `PROCESS_VM_READ | WRITE | OPERATION`, and an access check
/// failure looks identical to "the probe is broken" in the log. Each mask is
/// reported separately so a UIPI/integrity denial (query allowed, VM denied) is
/// distinguishable from a blanket one.
fn probe_access_ladder(list: HWND, out: &mut Probe) {
    if list == 0 {
        return;
    }
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(list, &mut pid) } == 0 || pid == 0 {
        out.say("iconprobe access-ladder: no pid".into());
        return;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
    }
    const MASKS: [(&str, u32); 5] = [
        ("QUERY_LIMITED", 0x1000),
        ("VM_READ", 0x0010),
        ("VM_WRITE", 0x0020),
        ("VM_OPERATION", 0x0008),
        ("ALL(0x1038)", 0x1038),
    ];
    let mut line = format!("iconprobe access-ladder pid={pid}");
    {
        use std::fmt::Write as _;
        for (name, mask) in MASKS {
            let h = unsafe { OpenProcess(mask, 0, pid) };
            let err = last_error();
            if h != 0 {
                let _ = write!(line, " {name}=ok");
                unsafe { CloseHandle(h) };
            } else {
                let _ = write!(line, " {name}=ERR{err}");
            }
        }
    }
    out.say(line);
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
            // A box / box menu / panel under the cursor is our own interactive
            // UI: it draws its own menu, so the desktop menu must stay shut.
            //
            // Beyond that the hook refuses nothing. Deciding "is this the
            // desktop?" needs a Z-order walk — our own click-through layers
            // are what `WindowFromPoint` hands back even over another app's
            // window — so the worker does it, and a `try_send` per right-click
            // is cheap.
            let own_ui = owns_interactive_ui(unsafe { WindowFromPoint(pt) });
            if !own_ui {
                RCLICK_XY.store(pack_pt(pt), Ordering::SeqCst);
                RCLICK_MS.store(now_ms(), Ordering::SeqCst);
                RCLICK_PENDING.store(true, Ordering::SeqCst);
                wake_worker();
            }
        }
    }
    if n_code == HC_ACTION && wparam as u32 == WM_LBUTTONDOWN {
        // WH_MOUSE_LL never reports WM_LBUTTONDBLCLK — the OS coalesces the
        // second down into it *after* our hook. Synthesise it here: two downs
        // within GetDoubleClickTime() and DBLCLICK_SLOP pixels is a
        // double-click. Everything left in this branch is atomics, so the hook
        // still does no allocation, locking, window query, or process spawn.
        let hook = lparam as *const MsllHook;
        if !hook.is_null() {
            let time = (*hook).time;
            let pt = (*hook).pt;
            let last_time = LAST_DOWN_TIME.swap(time, Ordering::SeqCst);
            let last_xy = LAST_DOWN_XY.swap(pack_pt(pt), Ordering::SeqCst);
            let near = unpack_x(last_xy).saturating_sub(pt.x).abs() <= DBLCLICK_SLOP
                && unpack_y(last_xy).saturating_sub(pt.y).abs() <= DBLCLICK_SLOP;
            if time.saturating_sub(last_time) <= DBLCLICK_MS.load(Ordering::Relaxed) && near {
                // Queue every candidate and let the worker decide. Deciding in
                // the hook needs the window's title, and `GetWindowTextW` sends
                // `WM_GETTEXT` to a foreign window: one busy app then stalls the
                // hook past `LowLevelHooksTimeout`, Windows unbinds it silently,
                // and desktop double-clicks stop working for the rest of the run
                // with nothing in the log to say so. A `try_send` is cheap.
                DBLCLICK_XY.store(pack_pt(pt), Ordering::SeqCst);
                DBLCLICK_PENDING.store(true, Ordering::SeqCst);
                wake_worker();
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
        crate::blog(&format!(
            "desktop_shell: WH_MOUSE_LL installed ({hook:#010x})"
        ));
    }
    // Worker consumes pending flags — keeps hook free.
    std::thread::Builder::new()
        .name("nextdesktop-shell-worker".into())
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

/// Wakes on hook events instead of polling. The tick is the safety net for a
/// low-level hook that never installed (or was unbound by Windows after a
/// timeout).
fn shell_worker(rx: Receiver<()>) {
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
            // ask Explorer what is under the point. This runs on the worker,
            // never in the hook.
            let pt = DBLCLICK_XY.load(Ordering::SeqCst);
            let (x, y) = (unpack_x(pt), unpack_y(pt));
            // The hook queues every double-click, so this is the only decision.
            // It has to be strict: the weather overlay is a full-screen
            // `WS_EX_TRANSPARENT` window that `WindowFromPoint` hands back over
            // every other app, so a plain hit-test made a double-click inside
            // Qoder look like a desktop double-click whenever rain was up.
            // Same re-check the right-click path makes before it shows any UI —
            // it walks the Z-order past our transparent layers.
            let on_desktop = click_lands_on_desktop(Point { x, y });
            // While the content is hidden there are no boxes on screen, whatever
            // the cached geometry still says — a stale rect must not swallow the
            // click that brings the desktop content back.
            let on_box = !content_hidden() && crate::platform::point_in_box(x, y);
            // "Did it hit an icon?" is answered by Explorer's own hit test,
            // which needs no timing guess. Only when that probe cannot run does
            // the worker fall back to the selection the click left behind — and
            // that inference is only valid *after* Explorer has processed the
            // click, because a click on blank wallpaper clears a selection that
            // was already there. The hook runs before Explorer sees the message,
            // so reading the count at wake time returned what was selected
            // *before* the gesture, and a stale selection then refused every
            // blank-desktop double-click. Only this branch can still toggle, so
            // only it pays for the settle.
            let hit = if on_desktop && !on_box && !icons_hidden() {
                icon_index_at(Point { x, y })
            } else {
                None
            };
            let landed_on_icon = match hit {
                Some(idx) => idx >= 0,
                None => {
                    if on_desktop && !on_box && !icons_hidden() {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        click_has_selection()
                    } else {
                        false
                    }
                }
            };
            let raw = unsafe { WindowFromPoint(Point { x, y }) };
            let target = click_target_at(Point { x, y });
            let verdict = if !on_desktop {
                "belongs to another window"
            } else if on_box {
                "landed on a box"
            } else if landed_on_icon {
                "landed on an icon"
            } else {
                "blank wallpaper"
            };
            // The probe reason only means something for a probe that actually
            // ran. `LAST_PROBE_WHERE` is cleared on entry to `icon_index_at`, so
            // a click that never asked Explorer (icons hidden, a box under the
            // point) would otherwise print whatever the *previous* click left
            // there — and a reader has no way to tell that from a fresh failure.
            let probe_note = match hit {
                Some(_) => "ok".to_string(),
                None => {
                    if on_desktop && !on_box && !icons_hidden() {
                        format!(
                            "failed:{}",
                            probe_where_name(LAST_PROBE_WHERE.load(Ordering::SeqCst))
                        )
                    } else {
                        "not-asked".to_string()
                    }
                }
            };
            crate::blog(&format!(
                "desktop_shell: dblclick at ({x},{y}) hidden={} hit={hit:?} probe={probe_note} -> {verdict} | raw={raw:#x}:'{}' target={target:#x}:'{}' \"{}\"",
                icons_hidden(),
                class_of(raw),
                class_of(target),
                title_of(target)
            ));
            if verdict == "blank wallpaper" {
                // Boxes and widgets are windows of their own now, floating
                // above Explorer's icon list, so hiding the icons keeps both
                // of them (and the weather layer) painted — the Wallpaper
                // Engine gesture the user asked for. The old "hide the content
                // layer" branch only existed because a full-screen surface used
                // to paint the boxes *and* cover the icons at the same time.
                if let Ok(hidden) = toggle_desktop_icons() {
                    crate::blog(&format!(
                        "desktop_shell: dblclick toggled desktop icons -> {} (boxes/widgets kept)",
                        if hidden { "hidden" } else { "shown" }
                    ));
                    crate::platform::emit_desktop_icons_event(hidden);
                } else {
                    crate::blog("desktop_shell: dblclick toggle failed — icon layer missing");
                }
            }
        }
        if RCLICK_PENDING.swap(false, Ordering::SeqCst) {
            // Belt and braces: the hook already refused when our window was
            // interactive, but the hit-test thread may not have flipped the
            // style yet. A point inside a box rect is never the desktop.
            let pt = RCLICK_XY.swap(0, Ordering::SeqCst);
            let age_ms = now_ms().saturating_sub(RCLICK_MS.swap(0, Ordering::SeqCst));
            let (rx, ry) = (unpack_x(pt), unpack_y(pt));
            let raw = unsafe { WindowFromPoint(Point { x: rx, y: ry }) };
            let target = click_target_at(Point { x: rx, y: ry });
            crate::blog(&format!(
                "desktop_shell: rclick ({rx},{ry}) age={age_ms}ms raw={raw:#x}:'{}' target={target:#x}:'{}'",
                class_of(raw),
                class_of(target)
            ));
            let inside_box = !content_hidden() && crate::platform::point_in_box(rx, ry);
            // The hook only refuses our own interactive UI, so a request from
            // anywhere else arrives — and our click-through wallpaper layer
            // makes another app's pixel look like the desktop to a plain
            // `WindowFromPoint`. Decide against the window that would really
            // take the click, and drop requests that only surfaced long after
            // the button came up.
            let stale = age_ms > RCLICK_MAX_AGE_MS;
            let on_desktop = click_lands_on_desktop(Point { x: rx, y: ry });
            if inside_box {
                crate::blog("desktop_shell: rclick inside a box — desktop menu suppressed");
            } else if stale || !on_desktop {
                crate::blog(&format!(
                    "desktop_shell: desktop menu refused (stale={stale} on_desktop={on_desktop})"
                ));
            } else {
                // Forward to the hotkey window thread — TrackPopupMenu must run
                // on a thread with a message pump. The click point travels in
                // the lparam so the menu opens where the button came up, never
                // wherever the cursor happens to be later.
                extern "system" {
                    fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
                    fn PostMessageW(h: isize, msg: u32, wp: usize, lp: isize) -> i32;
                }
                let cls = wide("NextDesktopHotkeys");
                let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd, WM_APP_MENU, 0, pt as isize);
                    }
                }
            }
        }
        if Instant::now() >= next_suspend {
            next_suspend = Instant::now() + SUSPEND_INTERVAL;
            crate::platform::suspend::evaluate();
            // Same cadence: cheap enough (two FindWindowEx) and it closes the
            // "icons reappeared after X" window before the user notices.
            reassert_icons_hidden();
            // A child window dies with its parent, so an Explorer restart takes
            // the adopted wallpaper surface down too. Same tick repairs it.
            crate::platform::ensure_desktop_adopted();
        }
    }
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
        }
        return 0;
    }
    if msg == WM_APP_MENU {
        show_desktop_menu(hwnd, lparam as u64);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Custom desktop right-click menu, drawn in the same glass as the dock's
/// panels — see `platform::open_menu`.
///
/// `at` is the packed point the mouse hook recorded. Positioning from the live
/// cursor instead would drop the menu wherever the pointer had wandered by the
/// time the worker got round to this call.
fn show_desktop_menu(_hwnd: HWND, at: u64) {
    extern "system" {
        fn GetCursorPos(pt: *mut Point) -> i32;
    }
    let entries: [(u32, &str); 6] = [
        (1, "新建快捷盒子"),
        (2, "创建映射盒子…"),
        (0, ""),
        (3, "显示/隐藏桌面图标"),
        (4, "设置中心"),
        (5, "刷新壁纸"),
    ];
    let items: Vec<crate::platform::MenuEntry> = entries
        .iter()
        .map(|(id, label)| crate::platform::MenuEntry {
            id: *id,
            label: (*label).to_string(),
            checked: false,
            danger: false,
        })
        .collect();
    let json = serde_json::to_string(&items).unwrap_or_default();
    let mut pt = Point {
        x: unpack_x(at),
        y: unpack_y(at),
    };
    if at == 0 {
        // No recorded point (menu invoked programmatically) — fall back to the
        // live cursor, which is the best guess in that case.
        unsafe { GetCursorPos(&mut pt) };
    }
    crate::blog(&format!(
        "desktop_shell: desktop menu at ({},{})",
        pt.x, pt.y
    ));
    crate::platform::open_menu("desktop", &json, pt.x, pt.y);
}
/// One row of the desktop menu, reported back by the glass page that drew it.
pub fn handle_menu_choice(chosen: u32) {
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
            let class = wide("NextDesktopHotkeys");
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
            // Ctrl+Alt+D toggles the desktop icons. A rejection (1409 = another
            // app already owns it) has to reach the log.
            // MOD_CONTROL|MOD_ALT = 0x0003. This was 0x0006 (Ctrl+Shift) — a
            // typo that made the *old* panel shortcut Ctrl+Shift+F, which then
            // fired over fullscreen games. The panel itself is gone.
            if RegisterHotKey(hwnd, 1, 0x0003, 0x44) == 0 {
                let gle = last_error();
                crate::blog(&format!(
                    "desktop_shell: Ctrl+Alt+D not registered (GLE={gle})"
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

/// Clear Explorer's `HideIcons` value — and never write it.
///
/// Hiding the icon layer is a *live-window* state of this app, not a preference
/// of the shell. Writing `HideIcons` made it persistent: on 2026-11-17 the
/// process died while the boxes layer owned the desktop, `HideIcons` stayed at
/// `1`, and the desktop came up with no icons at all ("软件死了，怎么不显示我
/// 原本的桌面"). Registry is also read by every *future* Explorer session, so a
/// crash could blank the desktop across reboots. The value is therefore only
/// ever deleted here — Explorer's startup default is "icons visible", which is
/// exactly the state a quit or a crash should leave behind.
fn reg_clear_hideicons() {
    use crate::win32::{RegCloseKey, RegOpenKeyExW};
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteValueW(h: isize, name: *const u16) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    unsafe {
        let mut hk = 0isize;
        let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hk) != 0 || hk == 0
        {
            crate::blog("desktop_shell: cannot open Explorer\\Advanced — HideIcons left as is");
            return;
        }
        let name = wide("HideIcons");
        let r = RegDeleteValueW(hk, name.as_ptr());
        // 2 = ERROR_FILE_NOT_FOUND: nothing to clear, which is the good case.
        if r != 0 && r != 2 {
            crate::blog(&format!("desktop_shell: HideIcons clear failed ({r})"));
        }
        RegCloseKey(hk);
    }
}

/// Clear the shell's *persisted* "no icons" view flag.
///
/// `HideIcons` is only half of it. Explorer mirrors the desktop view's
/// `FWF_NOICONS` bit into `Shell\Bags\<n>\Desktop` → `FFlags`, and that DWORD is
/// what survives a shell restart. Measured 2026-11-17 after a clean quit: the
/// icon windows had been shown again, yet the desktop stayed empty across three
/// Explorer restarts, `FFlags` read `0x40201224` (NOICONS set) every time, and
/// each `HideIcons=0` was rewritten back to `1` by the view that still carried
/// the bit. Deleting the value alone can never fix that, so the bit is cleared
/// here — and on every bag, because the desktop can be saved under any index.
fn reg_clear_view_noicons() {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW};
    #[link(name = "advapi32")]
    extern "system" {
        fn RegEnumKeyExW(
            h: isize,
            i: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *const u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write: *mut u64,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const KEY_ENUMERATE_SUB_KEYS: u32 = 0x0008;
    const REG_DWORD: u32 = 4;
    /// `FWF_NOICONS`, the folder-view flag behind "show desktop icons = off".
    const FWF_NOICONS: u32 = 0x0000_1000;
    unsafe {
        let mut bags = 0isize;
        let bags_sub = wide("Software\\Microsoft\\Windows\\Shell\\Bags");
        if RegOpenKeyExW(HKEY_CURRENT_USER, bags_sub.as_ptr(), 0, KEY_ENUMERATE_SUB_KEYS, &mut bags)
            != 0
            || bags == 0
        {
            crate::blog("desktop_shell: cannot open Shell\\Bags — view flag left as is");
            return;
        }
        let mut cleared = 0usize;
        for i in 0..64u32 {
            let mut name = [0u16; 64];
            let mut name_len = name.len() as u32;
            let r = RegEnumKeyExW(
                bags,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if r != 0 {
                break;
            }
            let bag: String = name[..name_len as usize]
                .iter()
                .map(|&c| char::from_u32(c as u32).unwrap_or('?'))
                .collect();
            let path = wide(&format!(
                "Software\\Microsoft\\Windows\\Shell\\Bags\\{bag}\\Desktop"
            ));
            let mut key = 0isize;
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                &mut key,
            ) != 0
                || key == 0
            {
                continue;
            }
            let val_name = wide("FFlags");
            let mut ty = 0u32;
            let mut data = [0u8; 4];
            let mut len = 4u32;
            let q = RegQueryValueExW(
                key,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                data.as_mut_ptr(),
                &mut len,
            );
            if q == 0 && ty == REG_DWORD && len >= 4 {
                let mut v = u32::from_le_bytes(data);
                if v & FWF_NOICONS != 0 {
                    v &= !FWF_NOICONS;
                    let bytes = v.to_le_bytes();
                    if RegSetValueExW(key, val_name.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) == 0 {
                        cleared += 1;
                    }
                }
            }
            RegCloseKey(key);
        }
        RegCloseKey(bags);
        if cleared > 0 {
            crate::blog(&format!(
                "desktop_shell: cleared FWF_NOICONS in {cleared} desktop view bag(s)"
            ));
        }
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
            REG_SZ => "HideIcons=REG_SZ — WRONG TYPE, Explorer ignores it (left by an older build)"
                .to_string(),
            other => format!("HideIcons=type {other} — Explorer expects REG_DWORD"),
        }
    }
}
