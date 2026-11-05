// NexDesk native dock — M2: pinned apps + running windows + hover preview.
//
// Architecture:
// - Dock strip: pure Win32 ULW window, software-rasterized (BGRA canvas).
// - Hover preview: SEPARATE non-layered window hosting a live DWM
//   thumbnail (DwmRegisterThumbnail). DWM thumbnails refuse layered
//   destinations — the previous in-dock preview crashed ntdll for exactly
//   that reason.
// - Config sync: the dock-mutating commands post WM_APP_RELOAD, so the dock
//   thread re-reads the manager card's config on demand (nothing polls disk).
// - Running apps: a WinEvent hook flags window create/destroy/show/hide, so
//   the strip reacts immediately instead of waiting for a fixed-interval walk.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::Mutex;

type HWND = isize;
type LPARAM = isize;
type WPARAM = usize;
type BOOL = i32;
const TRUE: i32 = 1;

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: isize = 0x0008_0000;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_TOPMOST: isize = 0x0000_0008;
/// Lets OLE hand us a file drag as WM_DROPFILES — how an Explorer icon (or a
/// desktop shortcut) gets pinned onto the dock.
const WS_EX_ACCEPTFILES: isize = 0x0000_0010;
const WM_DROPFILES: u32 = 0x0233;
const WM_CLOSE: u32 = 0x0010;
const WM_PAINT: u32 = 0x000F;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_DESTROY: u32 = 0x0002;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A2;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
/// Empty message — used only to wake the owner after a modal menu loop.
const WM_NCHITTEST: u32 = 0x0084;
/// Broadcast when the resolution or monitor topology changes.
const WM_DISPLAYCHANGE: u32 = 0x007E;
/// Per-monitor DPI change (sent to the window that is moving/scaling).
const WM_DPICHANGED: u32 = 0x02E0;
/// Posted by the dock commands: reload the config from disk. Kept on the dock
/// thread because a layered window must only be moved/painted by its own
/// thread, and the caller may already be holding SHARED.
const WM_APP_RELOAD: u32 = 0x8000 + 3;
/// Posted by the glass context menu's page: wParam is the command id. Same
/// reason as `WM_APP_RELOAD` — the pick arrives on an IPC thread.
const WM_APP_MENU: u32 = 0x8000 + 7;
const HTCLIENT: isize = 1;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_SHOWWINDOW: u32 = 0x40;
const ULW_ALPHA: u32 = 2;
const AC_SRC_OVER: u8 = 0;
const AC_SRC_ALPHA: u8 = 1;
const IDC_ARROW: u16 = 32512;
const CS_HREDRAW: u32 = 2;
const CS_VREDRAW: u32 = 1;
const PM_REMOVE: u32 = 1;

const CLASS_NAME: &str = "NexDeskDockNative";
const PREVIEW_CLASS: &str = "NexDeskDockPreview";

/// Design values at 100% scale — see [`dpix`] for the per-display DPI factor.
const PAD: i32 = 16;
const SEP_W: i32 = 12;
const DOCK_H: i32 = 84;
/// Capsule hugs the icons; the window band above it stays transparent so
/// hover-swelled icons can pop out of the capsule.
const CAP_H: i32 = 64;
const CAP_MARGIN: i32 = 4;
const PREVIEW_W: i32 = 230;
const PREVIEW_H: i32 = 170;
/// Live-thumbnail window (sits inside the card): DWM picture area plus a
/// GDI-painted title strip at the bottom.
const THUMB_W: i32 = 218;
const THUMB_H: i32 = 132;
const THUMB_STRIP: i32 = 26;
const PREVIEW_MARGIN: i32 = 6;
const SWELL_SIGMA: f32 = 52.0;
const SWELL_AMP: f32 = 0.40;
/// Dwell time on a running icon before the preview popup appears.
const PREVIEW_DWELL_MS: u64 = 300;
/// How close to the work-area bottom the pointer has to go to win the strip
/// back after it tucked itself away.
const AUTOHIDE_EDGE_PX: i32 = 4;
/// Grace period before a strip the pointer just walked away from tucks again.
const AUTOHIDE_LEAVE_MS: u64 = 500;
/// A window that only reaches the transparent air above the capsule is not
/// covering the dock; it has to bite this far into the capsule band.
const AUTOHIDE_GRACE_PX: i32 = 8;
/// While the strip is armed to tuck, poll the pointer this often (ms). The
/// paint cadence idles at 250ms, which a pointer flick to the screen edge
/// should not have to wait out.
const AUTOHIDE_POLL_MS: u64 = 50;

use crate::win32::{
    BlendFunction, Bmi, BmiHeader, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    DrawTextW, DwmSetWindowAttribute, GetDC, InvalidateRect, Point, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, UpdateLayeredWindow,
};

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
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    h_brush_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

pub(crate) fn get_module_handle_wptr() -> isize {
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }
    let name: Vec<u16> = std::iter::once(0).collect();
    unsafe { GetModuleHandleW(name.as_ptr()) }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Work area of the display `hwnd` sits on. `hwnd == 0` (before the window
/// exists) resolves through the persisted `settings.monitor`.
fn work_area_of(hwnd: isize) -> Rect {
    let m = if hwnd != 0 {
        crate::platform::monitors::from_hwnd(hwnd)
            .unwrap_or_else(crate::platform::monitors::primary)
    } else {
        crate::platform::monitors::at(crate::dock::load().settings.monitor)
    };
    work_rect(&m)
}

/// A display's work area in screen-absolute px (a monitor left of the primary
/// has negative bounds).
fn work_rect(m: &crate::platform::monitors::Monitor) -> Rect {
    Rect {
        left: m.work_x,
        top: m.work_y,
        right: m.work_x + m.work_width,
        bottom: m.work_y + m.work_height,
    }
}

/// Design geometry is specified for a 100% display; every fixed constant is
/// multiplied by the anchor display's effective DPI so a 150%/200% panel gets
/// a proportionally larger capsule instead of a postage stamp.
#[inline]
fn dpix(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

/// Envelope a whole-dock drag may move in: every display's work area, so the
/// dock can be dragged onto a second screen and snap there.
fn drag_envelope() -> Rect {
    let (x, y, w, h) = crate::platform::monitors::work_union();
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Clamp a dragged edge into `env` without ever calling `i32::clamp` with
/// min > max — that panics, and this runs on the dock thread. It happens as
/// soon as the envelope is smaller than the strip (a tiny or merged work area,
/// the 800x600 fallback monitor), where `right - width` falls below `left`.
fn clamp_into_env(desired: i32, min: i32, max_edge: i32, size: i32) -> i32 {
    desired.clamp(min, (max_edge - size).max(min))
}

/// Begin dragging the whole strip. `x` is the press point in window-relative
/// px (only used for the hit-test that decided to start the drag); both drag
/// references are captured from `GetCursorPos` in screen space so the moving
/// window never feeds back into the delta. Returns false when the window
/// geometry cannot be read.
fn begin_dock_move(sh: &mut SharedDock, _x: i32) -> bool {
    let mut wr = Rect::default();
    if unsafe { GetWindowRect(sh.hwnd, &mut wr) } == 0 {
        return false;
    }
    let mut my = Point { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut my);
    }
    if let Ok(mut mv) = DOCK_MOVE.lock() {
        *mv = Some(DockMoveState {
            start_mouse_x: my.x,
            start_win_x: wr.left,
            start_mouse_y: my.y,
            start_win_y: wr.top,
            last_move_ms: 0,
        });
    }
    crate::blog("dock: window drag started");
    true
}

pub(crate) fn dock_scale(hwnd: isize) -> f32 {
    if hwnd != 0 {
        return crate::platform::monitors::from_hwnd(hwnd)
            .unwrap_or_else(crate::platform::monitors::primary)
            .scale();
    }
    crate::platform::monitors::at(crate::dock::load().settings.monitor).scale()
}

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct NativeItem {
    name: String,
    path: String,
    /// BGRA, ICON_SIZE square.
    icon: Vec<u8>,
}

#[derive(Clone)]
struct NativeRun {
    hwnd: isize,
    title: String,
    /// BGRA, 64px square.
    icon: Vec<u8>,
    /// Executable path — the identity used for blocking.
    exe: String,
    /// Some(until) while this app asked for attention (a new message). Painted
    /// as a green blinking dot under the icon; cleared early once the window
    /// comes to the foreground.
    flash_until: Option<std::time::Instant>,
}

struct SharedDock {
    items: Vec<NativeItem>,
    running: Vec<NativeRun>,
    /// Attention state for the pinned row, parallel to `items`. An app that
    /// hides itself to the tray — the usual state of an IM client waiting for
    /// messages — has no entry in `running`, so its blink has to land on the
    /// icon the user actually pinned. Kept off `NativeItem` because that is
    /// reloaded from config, and a reload must not cancel a live notification.
    pinned_flash: Vec<Option<std::time::Instant>>,
    /// Attention for the tray chevron: a notification came in on an app that
    /// has no icon on the strip at all (it lives in the notification area), so
    /// the only place the dock can report it is the key that opens that area.
    tray_flash: Option<std::time::Instant>,
    /// Persisted free-drag x (screen-absolute px) when align == "custom" (-1 = unset).
    custom_x: i32,
    hover_x: Option<i32>,
    width: i32,
    height: i32,
    win_top: i32,
    hwnd: HWND,
    run_hover: Option<usize>,
    preview_run: Option<usize>,
    /// Pinned icon whose name label is currently shown, plus the separate
    /// dwell timer — sharing `hover_dwell` with the running preview would
    /// make the two branches cancel each other out.
    preview_pin: Option<usize>,
    pin_dwell: Option<std::time::Instant>,
    /// Exponentially smoothed hover position / swell strength — the swell
    /// animates instead of snapping.
    swell_x: f32,
    swell_amp: f32,
    fg_hwnd: HWND,
    /// Layout inputs, already multiplied by [`scale`] — the dock's own px space.
    icon_size: i32,
    spacing: i32,
    radius: i32,
    align: String,
    y_off: i32,
    /// DPI factor of the anchor display (96dpi = 1.0).
    scale: f32,
    /// Index of the anchor display (-1 = primary).
    monitor: i32,
    /// Pinned-icon drag: (press x, source index, moved?).
    drag: Option<(i32, usize, bool)>,
    hover_dwell: Option<std::time::Instant>,
    last_clicked: Option<isize>,
    /// Clock/battery system area. `clock_mask`/`date_mask` are glyph coverage
    /// buffers rendered at 2x canvas px by [`refresh_clock_text`] — the paint
    /// path runs at up to 60fps and must not call GDI, so it only blends them.
    show_clock: bool,
    clock_seconds: bool,
    clock_date: bool,
    clock_mask: Option<(Vec<u8>, i32, i32)>,
    date_mask: Option<(Vec<u8>, i32, i32)>,
    /// `Some((percent, on_ac))` only on a machine with a battery.
    battery: Option<(u8, bool)>,
    /// Width of the clock column in device px, measured from the current
    /// format by `sys_col_w` at layout time. Everything to its left is
    /// positioned off it, so dead air here becomes dead air between the tray
    /// and the clock.
    sys_w: i32,
    /// Input-method label and its pre-rendered glyph ("中" / "英" / "EN").
    tray_ime: String,
    tray_ime_mask: Option<(Vec<u8>, i32, i32)>,
    /// Network link kind and master volume, re-probed on the once-a-second
    /// tick (each with its own cache window — see [`refresh_tray_status`]).
    tray_net: crate::platform::tray_probe::NetKind,
    tray_vol: Option<(u8, bool)>,
    /// When the network / volume probes last ran.
    net_probe_at: Option<std::time::Instant>,
    vol_probe_at: Option<std::time::Instant>,
    /// Bumped whenever a pre-rendered glyph or a tray reading changes. The
    /// frame loop folds it into the visual fingerprint: the 2x rasterizer only
    /// runs for a frame that would actually look different.
    tray_rev: u64,
    clock_rev: u64,
    /// Source strings behind the clock/date/weather masks. A mask is rebuilt
    /// only when its string changes, so the once-a-second tick costs no GDI on
    /// a steady clock (the second only moves the string once a minute unless
    /// seconds are on).
    clock_key: String,
    date_key: String,
    weather_key: Option<(String, String)>,
    /// Weekday half of the date line, drawn in the accent tint.
    date_wd_mask: Option<(Vec<u8>, i32, i32)>,
    /// Work area and display bottom of the anchor display. Cached: the autohide
    /// state machine asks for them on every frame (~20 Hz even when idle), and
    /// each miss is a `MonitorFromWindow` + `GetMonitorInfoW` pair.
    wa: Rect,
    mon_bottom: i32,
    /// Fingerprint of the last composited frame. Equal to the current one means
    /// this frame would be pixel-identical, so it is skipped entirely.
    last_stamp: Option<u64>,
    /// Tray/clock tooltip: which slot owns the visible tip and since when the
    /// pointer has been resting on it.
    tip_slot: Option<u8>,
    tip_at: Option<std::time::Instant>,
    /// Weather column, pushed in by the refresh task via [`native_set_weather`]
    /// as `(temperature, condition, when)`; the masks follow the same rule as
    /// the clock — rendered once a second by `refresh_clock_text`, never in the
    /// paint path.
    show_weather: bool,
    weather: Option<(String, String, std::time::Instant)>,
    weather_temp_mask: Option<(Vec<u8>, i32, i32)>,
    weather_cond_mask: Option<(Vec<u8>, i32, i32)>,
    /// Media transport block. `media_label` is the last title the mask was
    /// rendered from, so a re-probe that returns the same string costs no GDI.
    show_media: bool,
    media_label: Option<String>,
    media_mask: Option<(Vec<u8>, i32, i32)>,
    /// When the title probe last ran. `EnumWindows` is cheap but not free, and
    /// the pump calls the refresher once a second.
    media_probe_at: Option<std::time::Instant>,
    /// 自动收起: mirror of `DockSettings::auto_hide`.
    auto_hide: bool,
    /// Whether something other than us owns the strip's band right now.
    occluded: bool,
    /// The pointer has claimed the strip — hold it out until it lets go.
    reveal_held: bool,
    /// When the pointer left the strip while it was being held out.
    left_at: Option<std::time::Instant>,
    /// Slide animation: where the strip is, where it wants to be, and what the
    /// window was last actually moved to. All three differ mid-animation.
    slide: i32,
    slide_target: i32,
    slide_applied: i32,
    /// Reused 2x/1x DIB pair for the strip. GDI handles are isize, so this
    /// keeps `SharedDock: Send` without hand-written unsafe impls.
    paint: PaintSurface,
}

static SHARED: Mutex<Option<SharedDock>> = Mutex::new(None);
static THREAD_ALIVE: AtomicBool = AtomicBool::new(false);
/// Mirror of `SHARED.hwnd` for callers that must not touch SHARED — re-locking
/// it on a thread that already holds it deadlocks the dock and then the app.
static DOCK_HWND: AtomicIsize = AtomicIsize::new(0);
/// Set by the WinEvent hook whenever a top-level window appeared, vanished,
/// minimized or reordered; the dock thread consumes it.
static RUNNING_DIRTY: AtomicBool = AtomicBool::new(false);
/// A config reload was requested; consumed once per frame after the message
/// queue drains, so a burst of slider ticks does one reload, not N.
static RELOAD_DIRTY: AtomicBool = AtomicBool::new(false);
/// Mirror of `SharedDock::auto_hide`. The frame loop sizes its idle sleep from
/// it (an armed strip has to notice the pointer reaching the screen edge
/// within ~50 ms) and doing that through SHARED would add a lock per frame.
static AUTOHIDE_ARMED: AtomicBool = AtomicBool::new(true);
/// Day/night, from the same wallpaper luma the webview pages read
/// (`theme_luma`). The dock's satellite windows are painted, not laid out, so
/// they cannot pick up a CSS token — this is where the tone reaches them.
static TONE_LIGHT: AtomicBool = AtomicBool::new(false);

/// The pages flip to the light plate at the same number; keep it here too so
/// the preview card and the flyout never disagree about which half of the
/// wallpaper they are answering to.
pub const TONE_LIGHT_LUMA: u8 = 138;

pub fn set_tone(light: bool) {
    // Deliberately no repaint here: the card belongs to the dock's own thread
    // and a second `UpdateLayeredWindow` from the IPC thread tears it. The next
    // hover repaints it with the new tone, which is soon enough.
    TONE_LIGHT.store(light, Ordering::SeqCst);
}

pub fn tone_light() -> bool {
    tone_pin().unwrap_or_else(|| TONE_LIGHT.load(Ordering::SeqCst))
}

/// `NEXDESK_TONE=light|dark` pins the painted surfaces to one palette. A
/// night-dark wallpaper makes the day variant of the preview card, the tooltip
/// and the scroll thumb otherwise unreachable for a screenshot.
fn tone_pin() -> Option<bool> {
    static PIN: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *PIN.get_or_init(|| {
        match std::env::var("NEXDESK_TONE").ok().as_deref() {
            Some("light") => Some(true),
            Some("dark") => Some(false),
            _ => None,
        }
    })
}
static WEVENT_HOOKS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WINEVENT_SKIPOWNPROCESS: u32 = 2;

type WinEventProc = unsafe extern "system" fn(usize, u32, HWND, i32, i32, u32, u32);

extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod: usize,
        pfn: Option<WinEventProc>,
        id_process: u32,
        id_thread: u32,
        flags: u32,
    ) -> usize;
    fn UnhookWinEvent(hook: usize) -> BOOL;
}

/// Runs on the dock thread from inside its message pump: flag only, no locks,
/// no allocation — the refresh itself happens in the frame loop.
unsafe extern "system" fn wevent_proc(
    _hook: usize,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW || id_child != CHILDID_SELF || hwnd == 0 {
        return;
    }
    RUNNING_DIRTY.store(true, Ordering::Relaxed);
}

fn wevent_install() {
    unsafe {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        ];
        for (slot, (min, max)) in WEVENT_HOOKS.iter().zip(ranges) {
            if slot.load(Ordering::SeqCst) != 0 {
                continue;
            }
            slot.store(
                SetWinEventHook(min, max, 0, Some(wevent_proc), 0, 0, flags),
                Ordering::SeqCst,
            );
        }
    }
}

fn wevent_remove() {
    for slot in WEVENT_HOOKS.iter() {
        let h = slot.swap(0, Ordering::SeqCst);
        if h != 0 {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// The unread count a title advertises: `"(2) 微信"`, `"微信(3)"`, `"【1】"`.
/// Zero when it carries none. Apps that only update the title and never ask
/// the OS to blink (older IM clients, some Electron builds) still land here.
fn title_unread_count(title: &str) -> u32 {
    const OPEN: [char; 3] = ['(', '（', '【'];
    const CLOSE: [char; 3] = [')', '）', '】'];
    let cs: Vec<char> = title.chars().collect();
    let mut best = 0u32;
    let mut i = 0;
    while i < cs.len() {
        let Some(kind) = OPEN.iter().position(|o| *o == cs[i]) else {
            i += 1;
            continue;
        };
        let mut n = 0u32;
        let mut digits = 0usize;
        let mut j = i + 1;
        while j < cs.len() && cs[j].is_ascii_digit() && digits < 4 {
            n = n * 10 + (cs[j] as u8 - b'0') as u32;
            digits += 1;
            j += 1;
        }
        if digits > 0 && j < cs.len() && cs[j] == CLOSE[kind] {
            best = best.max(n);
            i = j + 1;
            continue;
        }
        i += 1;
    }
    best
}

/// Whether a title change reads as "something arrived" rather than the window
/// renaming itself (a browser retitling on navigation is not a notification).
fn title_asks_attention(old: &str, new: &str) -> bool {
    if title_unread_count(new) > title_unread_count(old) {
        return true;
    }
    ["新消息", "未读", "unread"]
        .iter()
        .any(|k| new.contains(k) && !old.contains(k))
}

fn exe_name_of_path(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim_end_matches(".lnk")
        .to_lowercase()
}

/// Tray icons that repainted since the frame loop last looked, oldest first.
/// Filled by [`tray_watch`] on its own thread; the loop turns each name into a
/// blinking dot on whichever icon the name belongs to.
static TRAY_HITS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Called by the tray watcher when a notification-area icon changed its pixels.
pub fn tray_attention(name: &str) {
    let name = name.trim().to_lowercase();
    // Single characters match half the window titles on this machine.
    if name.chars().count() < 2 {
        return;
    }
    if let Ok(mut v) = TRAY_HITS.lock() {
        // A chatty app (an animated icon) must not grow this without bound.
        if v.len() < 16 {
            v.push(name);
        }
    }
}

/// Fold the watcher's hits into the strip: an exact title match wins, then a
/// pinned label, and anything left over is an app with no icon here at all.
fn route_tray_hits(sh: &mut SharedDock, now: std::time::Instant) {
    let hits = TRAY_HITS
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    if hits.is_empty() {
        return;
    }
    let until = now + std::time::Duration::from_millis(6000);
    for name in &hits {
        let mut landed = false;
        for r in sh.running.iter_mut() {
            let title = r.title.trim().to_lowercase();
            if !title.is_empty() && (title == *name || title.starts_with(name) || name.starts_with(&title)) {
                r.flash_until = Some(until);
                landed = true;
            }
        }
        if !landed {
            for (i, it) in sh.items.iter().enumerate() {
                if it.name.trim().to_lowercase() == *name {
                    sh.pinned_flash[i] = Some(until);
                    landed = true;
                }
            }
        }
        if !landed {
            sh.tray_flash = Some(until);
        }
    }
    crate::blog(&format!("dock: tray attention {hits:?}"));
}

#[derive(Clone, Copy)]
struct DockMoveState {
    start_mouse_x: i32,
    start_win_x: i32,
    start_mouse_y: i32,
    start_win_y: i32,
    /// WM_MOUSEMOVE throttle (SetWindowPos at most ~80Hz).
    last_move_ms: u32,
}

static DOCK_MOVE: std::sync::Mutex<Option<DockMoveState>> = std::sync::Mutex::new(None);
static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

fn load_native_items() -> Vec<NativeItem> {
    let cfg = crate::dock::load();
    let mut out = Vec::new();
    for it in &cfg.items {
        if let Some(bgra) = crate::dock::icon_png_bgra(&it.icon) {
            out.push(NativeItem {
                name: it.name.clone(),
                path: it.path.clone(),
                icon: bgra,
            });
        }
    }
    out
}

/// First-seen sequence number per window — dock positions stay stable
/// regardless of which window the user focuses (z-order would reshuffle).
///
/// Keyed by `(hwnd, exe)` rather than the handle alone: Windows recycles HWND
/// values, so a bare-hwnd entry hands a closed window's slot to whatever lands
/// on that handle next — the newcomer shows up in the middle of the row and
/// never moves. Same handle + same exe is still "the app that was there",
/// which is what a taskbar does when you reopen something.
static RUN_ORDER_NEXT: Mutex<u64> = Mutex::new(1);
static RUN_ORDER_MAP: std::sync::LazyLock<Mutex<std::collections::HashMap<(isize, String), u64>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

fn run_order_assign(hwnd: isize, exe: &str) -> u64 {
    let mut map = RUN_ORDER_MAP.lock().unwrap();
    let mut next = RUN_ORDER_NEXT.lock().unwrap();
    *map.entry((hwnd, exe.to_string())).or_insert_with(|| {
        let v = *next;
        *next += 1;
        v
    })
}

/// Forget slots that are no longer owned by the window that took them. Without
/// this the map grows for the whole session *and* a recycled handle keeps its
/// dead owner's position. A handle that is still a live window but missing
/// from this pass keeps its slot: that is a cloaked or suspended window coming
/// back, and making it jump to the end of the row is user-visible churn.
fn run_order_prune(alive: &std::collections::HashMap<isize, String>) {
    #[link(name = "user32")]
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
    }
    let mut map = RUN_ORDER_MAP.lock().unwrap();
    map.retain(|(hwnd, exe), _| match alive.get(hwnd) {
        Some(owner) => owner == exe,
        None => unsafe { IsWindow(*hwnd) != 0 },
    });
}

/// Decoded 64px BGRA tile for a cached icon PNG. The PNG→BGRA decode (with a
/// Lanczos resize) lives in `dock::icon_png_bgra_sized`, which memoizes per
/// `(path, size)` — this is the same icon the pinned strip uses at 48px, so a
/// window refresh now reuses the decode instead of redoing it.
fn run_icon_bgra(icon_path: &str) -> Option<Vec<u8>> {
    crate::dock::icon_png_bgra_sized(icon_path, 64)
}

fn load_running_native() -> Vec<NativeRun> {
    let mut out: Vec<(u64, NativeRun)> = Vec::new();
    let apps = crate::dock::running_apps();
    // Every handle seen this pass and who owns it. Windows the icon load below
    // skips still belong here — pruning them would cost them their dock slot
    // for one failed icon read.
    let mut alive = std::collections::HashMap::new();
    for app in &apps {
        alive.insert(app.hwnd, app.exe.clone());
    }
    run_order_prune(&alive);
    for app in apps {
        // Load generous 64px sources; painting scales them per settings.
        let Some(icon) = run_icon_bgra(&app.icon) else {
            continue;
        };
        let order = run_order_assign(app.hwnd, &app.exe);
        out.push((
            order,
            NativeRun {
                hwnd: app.hwnd,
                title: app.title,
                icon,
                exe: app.exe,
                flash_until: None,
            },
        ));
    }
    out.sort_by_key(|(order, _)| *order);
    out.into_iter().map(|(_, r)| r).collect()
}

// ---------------------------------------------------------------------------
// Layout / hit testing
// ---------------------------------------------------------------------------

const START_W: i32 = 52;
/// Insets inside the clock column (design px): the text keeps this much air
/// from either end of its own column, so the neighbouring key never touches it.
const SYS_INSET: i32 = 6;
/// Battery pill and the gap that separates it from the text column.
const BATT_W: i32 = 26;
const BATT_GAP: i32 = 8;
/// One tray key. Windows sizes a taskbar tray button 32×32 design px around a
/// 16px glyph; this bar is 84 tall with 48px app icons, so the same proportion
/// lands on 32 wide with a 20px glyph box. The old 24px cell left the glyphs
/// touching both cell edges, which is why the block read as a cramped pile.
const TRAY_KEY_W: i32 = 32;
/// Tray key count — hit testing, painting and the tooltip all step by this, so
/// adding a key here is the only place that needs touching. Order follows the
/// Windows 11 tray: hidden-icon chevron, input method, network, volume.
const TRAY_KEYS: i32 = 4;
/// Hidden-icon chevron, input method, network and volume (design px).
const TRAY_W: i32 = TRAY_KEY_W * TRAY_KEYS;
/// Extra system-area width for the weather column (design px at 100% scale).
const WEATHER_W: i32 = 58;
/// Media transport block: three keys plus a one-line title guess (design px).
const MEDIA_W: i32 = 132;

// Context-menu command ids (the glass menu reports them as `flyout_menu_pick`).
const MENU_PIN_REMOVE: u32 = 101;
const MENU_RUN_BLOCK: u32 = 103;
const MENU_RUN_CLOSE: u32 = 104;
const MENU_BLANK_SETTINGS: u32 = 106;
const MENU_PIN_REVEAL: u32 = 107;
const MENU_RUN_PIN: u32 = 108;
const MENU_TASKMGR: u32 = 110;
const MENU_DEVMGMT: u32 = 111;
const MENU_DISKMGMT: u32 = 112;
const MENU_EXPLORER: u32 = 113;
const MENU_RUN_DIALOG: u32 = 114;
const MENU_SETTINGS: u32 = 115;
const MENU_SHUTDOWN: u32 = 116;
const MENU_REBOOT: u32 = 117;
const MENU_LOCK: u32 = 118;
const MENU_SYS_HIDE: u32 = 120;
const MENU_SYS_SECONDS: u32 = 121;
const MENU_SYS_DATE: u32 = 122;
const MENU_SYS_TIMEDATE: u32 = 123;
const MENU_SYS_WEATHER: u32 = 124;
const MENU_SYS_MEDIA: u32 = 125;
/// 自动收起 toggle, on the strip's own menus (start button and blank band).
const MENU_DOCK_AUTOHIDE: u32 = 126;
const MENU_WIN_TASKBAR_SETTINGS: u32 = 127;
/// Tray key context actions (network / volume keys).
const MENU_NET_SETTINGS: u32 = 128;
const MENU_SOUND_SETTINGS: u32 = 129;
/// Kill the process behind a running-app window (Task Manager's "End task").
const MENU_RUN_KILL: u32 = 131;

/// Context menu payload (segment + index), set right before the menu opens and
/// consumed by the command it selects — the id alone does not say which key it
/// was drawn for.
static MENU_CTX: Mutex<Option<(Segment, usize)>> = Mutex::new(None);

fn pin_cell(sh: &SharedDock) -> i32 {
    sh.icon_size + sh.spacing
}

fn run_icon_px(sh: &SharedDock) -> i32 {
    sh.icon_size * 2 / 3
}

fn run_cell(sh: &SharedDock) -> i32 {
    run_icon_px(sh) + sh.spacing
}

fn compute_width(
    icon_size: i32,
    spacing: i32,
    pins: usize,
    runs: usize,
    scale: f32,
    sys_block: i32,
    media: bool,
) -> i32 {
    let run_w = if runs == 0 {
        0
    } else {
        dpix(SEP_W, scale) + runs as i32 * (icon_size * 2 / 3 + spacing)
    };
    // Its own separator, so the block reads as a third column even with the
    // clock hidden.
    let media_w = if media {
        dpix(SEP_W + MEDIA_W, scale)
    } else {
        0
    };
    (dpix(START_W, scale)
        + pins as i32 * (icon_size + spacing)
        + dpix(PAD + 12, scale)
        + run_w
        + sys_block
        + media_w)
        .max(dpix(320, scale))
}

/// Width of `text` in device px, rendered at `font_px` canvas size.
fn text_w_px(text: &str, font_px: i32) -> i32 {
    text_mask(text, font_px).map(|(_, w, _)| w).unwrap_or(0) / 2
}

/// Reserved width of the clock column, in device px.
///
/// Measured from the widest string the current format can produce instead of
/// the old fixed SYS_W = 118, which was sized for battery + date + seconds and
/// left the difference as dead air between the volume key and the time. On a
/// desktop with no battery that was ~40px, which is exactly why the clock
/// looked stranded from the tray. Sample strings are all-digit / widest
/// weekday, so a real reading is never wider than the reservation.
fn sys_col_w(scale: f32, seconds: bool, date: bool, battery: bool) -> i32 {
    let time = if seconds { "00:00:00" } else { "00:00" };
    let mut w = text_w_px(time, dpix(16, scale) * 2);
    if date {
        let line = text_w_px("00月00日", dpix(11, scale) * 2)
            + dpix(4, scale)
            + text_w_px("周三", dpix(11, scale) * 2);
        w = w.max(line);
    }
    2 * dpix(SYS_INSET, scale) + w + if battery { dpix(BATT_W + BATT_GAP, scale) } else { 0 }
}

/// Whether this machine reports a battery at all — decides whether the clock
/// column reserves room for the pill.
pub(crate) fn sys_has_battery() -> bool {
    battery_now().is_some()
}

/// Diagnostics for `--selftest`, all in device px: (reserved clock column,
/// widest text line, tray-to-text gap). Measured through the same GDI path the
/// live bar uses, so a font-metric surprise shows up in the log instead of on
/// screen.
pub(crate) fn sys_metrics(scale: f32, seconds: bool, date: bool, battery: bool) -> (i32, i32, i32) {
    let col = sys_col_w(scale, seconds, date, battery);
    let chrome = 2 * dpix(SYS_INSET, scale)
        + if battery {
            dpix(BATT_W + BATT_GAP, scale)
        } else {
            0
        };
    (
        col,
        col - chrome,
        dpix(SEP_W, scale) + dpix(SYS_INSET, scale),
    )
}

/// Whole right-hand block in device px: separator + tray keys + clock column
/// (+ weather column). Zero when the clock is hidden, which is also when the
/// tray and the media block are dropped.
fn sys_block_w(scale: f32, show_clock: bool, show_weather: bool, clock_col: i32) -> i32 {
    if !show_clock {
        return 0;
    }
    dpix(SEP_W + TRAY_W, scale)
        + clock_col
        + if show_weather {
            dpix(WEATHER_W, scale)
        } else {
            0
        }
}

/// Horizontal placement per the alignment setting, inside `wa` (the anchor
/// display's work area — screen-absolute, so a secondary display left of the
/// primary has negative bounds).
fn align_x(align: &str, wa: &Rect, width: i32, custom_x: i32) -> i32 {
    match align {
        "left" => wa.left + 8,
        "right" => wa.right - width - 8,
        // Clamp into the anchor display: a stale custom_x from an unplugged
        // monitor would otherwise park the dock off-screen forever.
        "custom" => custom_x.clamp(wa.left, (wa.right - width).max(wa.left)),
        _ => (wa.right - wa.left - width) / 2 + wa.left,
    }
}

/// Push the manager card's settings into the shared state, converted to the
/// anchor display's px. Called at startup, on a settings change, and when the
/// display topology or DPI changes.
fn apply_layout(sh: &mut SharedDock, st: &crate::dock::DockSettings, scale: f32) {
    sh.scale = scale;
    sh.monitor = st.monitor;
    sh.align = st.align.clone();
    sh.custom_x = st.custom_x;
    sh.icon_size = dpix(st.icon_size, scale);
    sh.spacing = dpix(st.icon_spacing, scale);
    sh.radius = dpix(st.corner_radius, scale);
    sh.y_off = dpix(st.y_offset, scale);
    sh.height = dpix(DOCK_H, scale);
    sh.show_clock = st.show_clock;
    sh.clock_seconds = st.clock_seconds;
    sh.clock_date = st.clock_date;
    sh.show_weather = st.show_weather;
    sh.show_media = st.show_media;
    sh.auto_hide = st.auto_hide;
    AUTOHIDE_ARMED.store(st.auto_hide, Ordering::SeqCst);
    if !st.auto_hide {
        // Turning the feature off mid-tuck must bring the strip all the way
        // back, not leave it parked below the display with no state machine
        // left to move it.
        sh.occluded = false;
        sh.reveal_held = false;
        sh.left_at = None;
        sh.slide = 0;
        sh.slide_target = 0;
        sh.slide_applied = 0;
    }
    sh.sys_w = sys_col_w(scale, sh.clock_seconds, sh.clock_date, battery_now().is_some());
    sh.width = compute_width(
        sh.icon_size,
        sh.spacing,
        sh.items.len(),
        sh.running.len(),
        scale,
        sys_block_w(scale, sh.show_clock, sh.show_weather, sh.sys_w),
        sh.show_media,
    );
    // The masks are sized in this display's px, so a DPI change invalidates
    // them along with the layout.
    refresh_display(sh);
    refresh_clock_text(sh);
    refresh_media_text(sh, true);
}

/// Where the dock belongs right now: (x, y, w, h) in screen-absolute px on the
/// display it sits on. Uses the cached work area — this runs inside the
/// autohide tick on every frame.
fn dock_rect(sh: &SharedDock) -> (i32, i32, i32, i32) {
    dock_rect_for(
        &sh.wa,
        &sh.align,
        sh.custom_x,
        sh.width,
        sh.height,
        sh.y_off,
        sh.scale,
    )
}

/// Re-read the anchor display's work area and bottom edge into the shared
/// state. Called at startup, on config reload and on DISPLAYCHANGE/DPICHANGED —
/// never from the frame loop, which is exactly what makes `dock_rect` cheap.
fn refresh_display(sh: &mut SharedDock) {
    let m = if sh.hwnd != 0 {
        crate::platform::monitors::from_hwnd(sh.hwnd)
    } else {
        None
    }
    .unwrap_or_else(|| crate::platform::monitors::at(crate::dock::load().settings.monitor));
    sh.wa = work_rect(&m);
    sh.mon_bottom = m.y + m.height;
}

/// The placement rule, split out from the live window so `--selftest` can
/// predict where the dock would land on every display.
fn dock_rect_for(
    wa: &Rect,
    align: &str,
    custom_x: i32,
    width: i32,
    height: i32,
    y_off: i32,
    scale: f32,
) -> (i32, i32, i32, i32) {
    let x = align_x(align, wa, width, custom_x);
    let y = wa.bottom - height - dpix(4, scale) - y_off;
    (x, y, width, height)
}

/// Where the dock would sit on `m` for the current settings, without touching
/// a window. `pins`/`runs` are the icon counts the strip would draw.
pub(crate) fn dock_preview(
    m: &crate::platform::monitors::Monitor,
    st: &crate::dock::DockSettings,
    pins: usize,
    runs: usize,
) -> (i32, i32, i32, i32) {
    let scale = m.scale();
    let icon_size = dpix(st.icon_size, scale);
    let spacing = dpix(st.icon_spacing, scale);
    let clock_col = sys_col_w(scale, st.clock_seconds, st.clock_date, battery_now().is_some());
    let width = compute_width(
        icon_size,
        spacing,
        pins,
        runs,
        scale,
        sys_block_w(scale, st.show_clock, st.show_weather, clock_col),
        st.show_media,
    );
    dock_rect_for(
        &work_rect(m),
        &st.align,
        st.custom_x,
        width,
        dpix(DOCK_H, scale),
        dpix(st.y_offset, scale),
        scale,
    )
}

/// Re-place the live window after a settings or display change. Skipped while
/// the user is mid-drag, so a resolution switch can't yank the dock away.
fn dock_reposition(sh: &mut SharedDock) {
    if sh.hwnd == 0 {
        return;
    }
    let dragging = DOCK_MOVE.lock().map(|m| m.is_some()).unwrap_or(false);
    if dragging {
        return;
    }
    let (x, y, w, h) = dock_rect(sh);
    // The slide is part of where the strip actually is: a running-list
    // reposition must not yank a tucked strip back into view.
    let y = y + sh.slide;
    sh.win_top = y;
    sh.slide_applied = sh.slide;
    unsafe {
        let _ = SetWindowPos(sh.hwnd, 0, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    paint_dock(sh);
}

/// Reload settings and re-place the dock for the current display topology.
/// Must NOT be called while SHARED is already held (same-thread re-entry
/// deadlocks the dock thread).
pub fn dock_refresh_from_config() {
    if let Ok(mut g) = SHARED.lock() {
        if let Some(sh) = g.as_mut() {
            let st = crate::dock::load().settings;
            apply_layout(sh, &st, dock_scale(sh.hwnd));
            dock_reposition(sh);
        }
    }
}

// ---------------------------------------------------------------------------
// 自动收起 — tuck the strip away while another app owns its band
// ---------------------------------------------------------------------------

extern "system" {
    fn GetShellWindow() -> HWND;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
}

/// How far down the strip has to move to be fully out of the way. Measured to
/// the *display* edge, not the work area: with the system bar hidden the two
/// coincide, but with it shown a work-area tuck would leave the strip painted
/// across the taskbar.
fn tuck_offset(mon_bottom: i32, rest_y: i32, height: i32, margin: i32) -> i32 {
    (mon_bottom - rest_y + margin).max(height)
}

fn dock_tuck_offset(sh: &SharedDock, rest_y: i32) -> i32 {
    tuck_offset(sh.mon_bottom, rest_y, sh.height, dpix(8, sh.scale))
}

/// Pure half of the occlusion test: does `win` reach far enough into the band
/// to be *using* it? `cap_top` is the capsule's top edge in screen px — the
/// transparent air above it belongs to nobody, and tucking because some
/// window's border grazed it would look like a glitch.
fn band_in_use(win: &Rect, band: (i32, i32, i32, i32), cap_top: i32, grace: i32) -> bool {
    let (dx, dy, dw, dh) = band;
    if win.right <= dx || win.left >= dx + dw || win.top >= dy + dh {
        return false;
    }
    win.bottom >= cap_top + grace
}

/// Does the window the user is actually working in claim the band the strip
/// lives in?
///
/// Only the foreground window is asked, on purpose. Walking every visible
/// rect is the same `EnumWindows` storm this thread already pays for the
/// running list, and a *background* window that happens to reach the bottom of
/// the screen is not what the user is looking at. Full-screen games and
/// maximized editors both land here — the latter because NexDesk hides the
/// system bar, so a maximized window's client area runs straight into the
/// strip.
fn foreground_owns_band(sh: &SharedDock, rest: (i32, i32, i32, i32)) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg == 0 || fg == sh.hwnd || fg == unsafe { GetShellWindow() } {
        return false;
    }
    if unsafe { IsWindowVisible(fg) } == 0 || unsafe { IsIconic(fg) } != 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, &mut pid) };
    // Our own surfaces — wallpaper, boxes, rain, hover preview — cover the
    // screen by design and are never "the app the user is working in".
    if pid == std::process::id() {
        return false;
    }
    let mut rc = Rect::default();
    if unsafe { GetWindowRect(fg, &mut rc) } == 0 {
        return false;
    }
    let cap_top = rest.1 + rest.3 - dpix(CAP_H + CAP_MARGIN, sh.scale);
    band_in_use(&rc, rest, cap_top, dpix(AUTOHIDE_GRACE_PX, sh.scale))
}

/// One step of the tuck/reveal state machine, run every frame with the live
/// cursor and the work area of the anchor display.
///
/// Tucking waits for the band to stay claimed (`AUTOHIDE_LEAVE_MS` of
/// persistence is what keeps a quick Alt+Tab from blinking the strip), the
/// pointer taking the edge wins it back immediately.
fn dock_autohide_tick(sh: &mut SharedDock, cursor: Point, wa: &Rect, dragging: bool) {
    if sh.hwnd == 0 || dragging {
        // Mid-drag the pointer owns the window position; a tuck animating
        // against it would fight the gesture.
        return;
    }
    if !sh.auto_hide {
        sh.occluded = false;
        sh.reveal_held = false;
        sh.left_at = None;
        // Walk it home rather than zeroing `slide`/`slide_applied`: that would
        // strand a strip already tucked below the display with nothing left to
        // move it back.
        sh.slide_target = 0;
    } else {
        let rest = dock_rect(sh);
        let owned = foreground_owns_band(sh, rest);
        if owned != sh.occluded {
            crate::blog(&format!(
                "dock autohide: band {} (slide {} -> {})",
                if owned { "claimed" } else { "free" },
                sh.slide,
                if owned { "tuck" } else { "home" }
            ));
            sh.occluded = owned;
        }
        let edge = dpix(AUTOHIDE_EDGE_PX, sh.scale);
        // The whole bottom edge wins it back — aiming at a tucked-away 84px
        // band at the very screen edge is not a gesture anyone can hit.
        if sh.hover_x.is_some() || (sh.occluded && cursor.y >= wa.bottom - edge) {
            sh.reveal_held = true;
            sh.left_at = None;
        } else if sh.reveal_held {
            let at = *sh.left_at.get_or_insert_with(std::time::Instant::now);
            if at.elapsed() >= std::time::Duration::from_millis(AUTOHIDE_LEAVE_MS) {
                sh.reveal_held = false;
                sh.left_at = None;
            }
        }
        sh.slide_target = if !sh.occluded || sh.reveal_held {
            0
        } else {
            dock_tuck_offset(sh, rest.1)
        };
    }
    if sh.slide != sh.slide_target {
        let diff = sh.slide_target - sh.slide;
        let step = (diff.abs() / 4).max(2).min(diff.abs());
        sh.slide += if diff > 0 { step } else { -step };
    }
    if sh.slide != sh.slide_applied {
        let mut rc = Rect::default();
        if unsafe { GetWindowRect(sh.hwnd, &mut rc) } != 0 {
            let dy = sh.slide - sh.slide_applied;
            unsafe {
                let _ = SetWindowPos(
                    sh.hwnd,
                    0,
                    rc.left,
                    rc.top + dy,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOACTIVATE,
                );
            }
            sh.win_top = rc.top + dy;
            sh.slide_applied = sh.slide;
        }
    }
}

fn start_span(shared: &SharedDock) -> (i32, i32) {
    (dpix(PAD, shared.scale), dpix(PAD + START_W, shared.scale))
}
fn pinned_span(shared: &SharedDock) -> (i32, i32) {
    let x0 = dpix(PAD + START_W, shared.scale);
    (x0, x0 + shared.items.len() as i32 * pin_cell(shared))
}

fn running_span(shared: &SharedDock) -> (i32, i32) {
    let (_, pin_end) = pinned_span(shared);
    let x0 = pin_end + dpix(SEP_W, shared.scale);
    (x0, x0 + shared.running.len() as i32 * run_cell(shared))
}

fn run_icon_center(shared: &SharedDock, i: usize) -> i32 {
    let (x0, _) = running_span(shared);
    x0 + i as i32 * run_cell(shared) + run_cell(shared) / 2
}

fn pin_icon_center(shared: &SharedDock, i: usize) -> i32 {
    let (x0, _) = pinned_span(shared);
    x0 + i as i32 * pin_cell(shared) + pin_cell(shared) / 2
}

/// Clock/battery block, pinned to the right end of the capsule. `None` when
/// the user hid it, so layout, hit-testing and painting all agree.
fn sys_span(shared: &SharedDock) -> Option<(i32, i32)> {
    if !shared.show_clock {
        return None;
    }
    let w = shared.sys_w
        + if shared.show_weather {
            dpix(WEATHER_W, shared.scale)
        } else {
            0
        };
    let x1 = shared.width - dpix(14, shared.scale);
    Some((x1 - w, x1))
}

/// System-tray block: hidden-icon chevron, network and input method. It sits
/// between the media keys and the clock and disappears with the clock.
fn tray_span(shared: &SharedDock) -> Option<(i32, i32)> {
    if !shared.show_clock {
        return None;
    }
    let (s0, _) = sys_span(shared)?;
    let right = s0 - dpix(SEP_W, shared.scale);
    Some((right - dpix(TRAY_W, shared.scale), right))
}

/// Media block: right-anchored just left of the system area, so hiding the
/// clock moves it but never overlaps the icons.
fn media_span(shared: &SharedDock) -> Option<(i32, i32)> {
    if !shared.show_media {
        return None;
    }
    let right = match tray_span(shared) {
        Some((t0, _)) => t0 - dpix(SEP_W, shared.scale),
        None => match sys_span(shared) {
            Some((s0, _)) => s0 - dpix(SEP_W, shared.scale),
            None => shared.width - dpix(14, shared.scale),
        },
    };
    Some((right - dpix(MEDIA_W, shared.scale), right))
}

/// Tooltip text for one tray key. Kept next to the spans so the key order
/// (chevron / input method / network / volume) lives in one place.
fn tray_tip_text(sh: &SharedDock, i: usize) -> String {
    match i {
        0 => "隐藏的图标".to_string(),
        1 => match sh.tray_ime.as_str() {
            "中" => "输入法：中文".to_string(),
            "英" => "输入法：英文".to_string(),
            other if other.is_empty() => "输入法".to_string(),
            other => format!("输入法：{other}"),
        },
        2 => sh.tray_net.label().to_string(),
        _ => match sh.tray_vol {
            Some((_, true)) => "静音".to_string(),
            Some((pct, false)) => format!("音量 {pct}%"),
            None => "音量不可用".to_string(),
        },
    }
}

fn hit_test(shared: &SharedDock, x: i32) -> Option<(Segment, usize)> {
    let (s0, s1) = start_span(shared);
    if x >= s0 && x < s1 {
        return Some((Segment::Start, 0));
    }
    let (p0, p1) = pinned_span(shared);
    if x >= p0 && x < p1 {
        let i = ((x - p0) / pin_cell(shared)) as usize;
        if i < shared.items.len() {
            return Some((Segment::Pinned, i));
        }
        return None;
    }
    let (r0, r1) = running_span(shared);
    if !shared.running.is_empty() && x >= r0 && x < r1 {
        let i = ((x - r0) / run_cell(shared)) as usize;
        if i < shared.running.len() {
            return Some((Segment::Running, i));
        }
    }
    if let Some((m0, m1)) = media_span(shared) {
        if x >= m0 && x < m1 {
            let cell = ((m1 - m0) / 3).max(1);
            return Some((Segment::Media, ((x - m0) / cell).min(2) as usize));
        }
    }
    if let Some((t0, t1)) = tray_span(shared) {
        if x >= t0 && x < t1 {
            let cell = ((t1 - t0) / TRAY_KEYS).max(1);
            return Some((
                Segment::Tray,
                ((x - t0) / cell).min(TRAY_KEYS - 1) as usize,
            ));
        }
    }
    if let Some((s0, s1)) = sys_span(shared) {
        if x >= s0 && x < s1 {
            return Some((Segment::System, 0));
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Segment {
    Start,
    Pinned,
    Running,
    /// Clock / battery block at the right end of the capsule.
    System,
    /// Tray keys: 0 = hidden icons, 1 = network, 2 = volume, 3 = input method.
    Tray,
    /// Transport keys: 0 = previous, 1 = play/pause, 2 = next.
    Media,
}

// ---------------------------------------------------------------------------
// Software rasterizer (BGRA canvas, straight alpha)
// ---------------------------------------------------------------------------

fn blend_pixel(dst: &mut [u8], r: u8, g: u8, b: u8, a: u8) {
    // Canvas byte order is BGRA — callers pass RGB.
    if a == 0 {
        return;
    }
    let sa = a as u32;
    let da = dst[3] as u32;
    let out_a = sa + da * (255 - sa) / 255;
    if out_a == 0 {
        dst[..4].fill(0);
        return;
    }
    for (i, c) in [b, g, r].iter().enumerate() {
        let v = (*c as u32 * sa + dst[i] as u32 * da * (255 - sa) / 255) / out_a;
        dst[i] = v.clamp(0, 255) as u8;
    }
    dst[3] = out_a.clamp(0, 255) as u8;
}

fn in_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    if px < x || px >= x + w || py < y || py >= y + h {
        return false;
    }
    let inner_x = px >= x + r && px <= x + w - r;
    let inner_y = py >= y + r && py <= y + h - r;
    if inner_x || inner_y {
        return true;
    }
    let cx = if px < x + r { x + r } else { x + w - r };
    let cy = if py < y + r { y + r } else { y + h - r };
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= r * r
}

#[allow(clippy::too_many_arguments)]
fn blend_icon_scaled(
    dst: &mut [u8],
    dw: i32,
    dh: i32,
    icon: &[u8],
    src_size: i32,
    out_px: i32,
    cx: i32,
    base_y: i32,
) {
    let out = out_px.max(1);
    // An icon that failed to decode has zero pixels: `src_size - 1` would be -1
    // and clamp(0, -1) panics (min > max) right on the dock's paint path.
    if src_size < 1 || icon.len() < (src_size as usize) * (src_size as usize) * 4 {
        return;
    }
    let x0 = cx - out / 2;
    let y0 = base_y - out;
    for oy in 0..out {
        for ox in 0..out {
            let px = x0 + ox;
            let py = y0 + oy;
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let sx = (ox * src_size / out).clamp(0, src_size - 1) as usize;
            let sy = (oy * src_size / out).clamp(0, src_size - 1) as usize;
            let si = (sy * src_size as usize + sx) * 4;
            let di = (py as usize * dw as usize + px as usize) * 4;
            let (b, g, r, a) = (icon[si], icon[si + 1], icon[si + 2], icon[si + 3]);
            blend_pixel(&mut dst[di..di + 4], r, g, b, a);
        }
    }
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

/// `DrawTextW` writes RGB only, and a layered window needs per-pixel alpha, so
/// dock text is drawn white-on-black into a scratch DIB and its luma becomes
/// the coverage mask blended into the capsule by hand (same trick as
/// `paint_preview_frame`). Returns `(coverage, w, h)` in the requested px.
fn text_mask(text: &str, font_px: i32) -> Option<(Vec<u8>, i32, i32)> {
    #[repr(C)]
    struct Size {
        cx: i32,
        cy: i32,
    }
    extern "system" {
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: i32,
            underline: i32,
            strike: i32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_family: u32,
            face: *const u16,
        ) -> HWND;
        fn GetTextExtentPoint32W(
            hdc: *mut std::ffi::c_void,
            text: *const u16,
            len: i32,
            size: *mut Size,
        ) -> i32;
    }
    const DT_SINGLELINE: u32 = 0x20;
    const DT_LEFT: u32 = 0;
    const DT_TOP: u32 = 0x200;
    // DEFAULT_CHARSET: the dock shows CJK dates, and the face must fall back
    // the same way the shell's own clock does.
    const DEFAULT_CHARSET: u32 = 1;
    const CLEARTYPE_QUALITY: u32 = 5;
    const VARIABLE_PITCH_FF: u32 = 0x20;

    if font_px <= 0 {
        return None;
    }
    let wtext = wide(text);
    let face = wide("Segoe UI");
    let screen = unsafe { GetDC(0) };
    if screen.is_null() {
        return None;
    }
    let mem = unsafe { CreateCompatibleDC(screen) };
    let font = unsafe {
        CreateFontW(
            font_px,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            VARIABLE_PITCH_FF,
            face.as_ptr(),
        )
    };
    if mem.is_null() || font == 0 {
        unsafe {
            if mem != std::ptr::null_mut() {
                let _ = DeleteDC(mem);
            }
            ReleaseDC(0, screen);
        }
        return None;
    }
    let old_font = unsafe { SelectObject(mem, font) };
    let mut ext = Size { cx: 0, cy: 0 };
    let measured =
        unsafe { GetTextExtentPoint32W(mem, wtext.as_ptr(), wtext.len() as i32, &mut ext) };
    let (tw, th) = (ext.cx.max(1), ext.cy.max(1));
    let mut out = None;
    if measured != 0 {
        let bmi = Bmi {
            bmi_header: BmiHeader {
                bi_size: std::mem::size_of::<BmiHeader>() as u32,
                bi_width: tw,
                bi_height: -th,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: (tw * th * 4) as u32,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits: *mut u8 = std::ptr::null_mut();
        let bmp = unsafe { CreateDIBSection(mem, &bmi, 0, &mut bits, 0, 0) };
        if bmp != 0 && !bits.is_null() {
            let old_bmp = unsafe { SelectObject(mem, bmp) };
            unsafe {
                // CreateDIBSection memory is uninitialized — zero it (black).
                std::ptr::write_bytes(bits, 0, (tw * th * 4) as usize);
                SetBkMode(mem, 1);
                SetTextColor(mem, 0x00FFFFFF);
                let mut rc = Rect {
                    left: 0,
                    top: 0,
                    right: tw,
                    bottom: th,
                };
                DrawTextW(
                    mem,
                    wtext.as_ptr(),
                    wtext.len() as i32,
                    &mut rc as *mut Rect as *mut std::ffi::c_void,
                    DT_SINGLELINE | DT_LEFT | DT_TOP,
                );
            }
            let data = unsafe { std::slice::from_raw_parts(bits, (tw * th * 4) as usize) };
            let mut cov = vec![0u8; (tw * th) as usize];
            for (i, c) in cov.iter_mut().enumerate() {
                let px = &data[i * 4..i * 4 + 4];
                *c = px[0].max(px[1]).max(px[2]);
            }
            out = Some((cov, tw, th));
            unsafe {
                let _ = SelectObject(mem, old_bmp);
                let _ = DeleteObject(bmp);
            }
        }
    }
    unsafe {
        let _ = SelectObject(mem, old_font);
        let _ = DeleteObject(font);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen);
    }
    out
}

/// Blend a coverage mask into the dock canvas at (x0, y0), clipped to the
/// capsule so a tall date line can never bleed into the transparent band.
#[allow(clippy::too_many_arguments)]
fn blend_mask(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    mask: &[u8],
    mw: i32,
    mh: i32,
    x0: i32,
    y0: i32,
    r: u8,
    g: u8,
    b: u8,
    strength: u8,
) {
    for my in 0..mh {
        let py = y0 + my;
        if py < 0 || py >= dh {
            continue;
        }
        for mx in 0..mw {
            let px = x0 + mx;
            if px < 0 || px >= dw {
                continue;
            }
            let cov = mask[(my * mw + mx) as usize];
            if cov == 0 {
                continue;
            }
            let a = (cov as u32 * strength as u32 / 255) as u8;
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

/// Clock / date / battery text lines for the system area. Runs on the dock
/// thread, once a second — never from the paint path.
/// Clock lines for the system area: (time, date, weekday). Split so the
/// weekday can be painted in the accent tint instead of sharing one flat
/// grey with the date — the two lines are the dock's only always-on text, and
/// a single-colour block reads as a placeholder.
fn clock_lines(sh: &SharedDock) -> (String, String, String) {
    let now = chrono::Local::now();
    let time = if sh.clock_seconds {
        now.format("%H:%M:%S").to_string()
    } else {
        now.format("%H:%M").to_string()
    };
    if !sh.clock_date {
        return (time, String::new(), String::new());
    }
    use chrono::Datelike;
    const WD: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
    // 0=Monday, which lines up with WD above.
    let wd = WD[now.weekday().num_days_from_monday() as usize % 7];
    (time, format!("{}月{}日", now.month(), now.day()), format!("周{wd}"))
}

/// Full date line for the clock tooltip (year and weekday spelled out).
fn clock_tooltip() -> String {
    let now = chrono::Local::now();
    use chrono::Datelike;
    const WD: [&str; 7] = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"];
    let wd = WD[now.weekday().num_days_from_monday() as usize % 7];
    format!(
        "{}年{}月{}日 {wd}",
        now.year(),
        now.month(),
        now.day()
    )
}

/// `Some((percent, on_ac))` only on a machine that reports a battery.
fn battery_now() -> Option<(u8, bool)> {
    let (available, percent, ac) = crate::platform::power_status();
    available.then_some((percent, ac))
}

fn tray_ime_label() -> String {
    extern "system" {
        fn GetKeyboardLayout(thread: u32) -> isize;
        fn GetForegroundWindow() -> HWND;
        fn SendMessageTimeoutW(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            flags: u32,
            timeout: u32,
            result: *mut usize,
        ) -> isize;
    }
    #[link(name = "imm32")]
    extern "system" {
        fn ImmGetDefaultIMEWnd(hwnd: HWND) -> HWND;
    }
    const WM_IME_CONTROL: u32 = 0x0283;
    const IMC_GETOPENSTATUS: usize = 0x0005;
    // SMTO_ABORTIFHUNG | SMTO_BLOCK: the IME window belongs to whatever app is
    // in front. A plain `SendMessageW` is a cross-process rendezvous — one
    // busy foreground process (an installer, a hung game) parked the dock
    // thread inside this probe, which froze the whole strip, not just the
    // badge. A 40 ms ceiling with the hung-window bail-out keeps the badge
    // stale instead.
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const SMTO_BLOCK: u32 = 0x0001;

    // Primary language id 0x04 is Chinese; everything else gets a compact EN.
    let lang = unsafe { GetKeyboardLayout(0) as u32 & 0xFFFF };
    if lang & 0xFF != 0x04 {
        return "EN".to_string();
    }
    let fg = unsafe { GetForegroundWindow() };
    let ime = unsafe { ImmGetDefaultIMEWnd(fg) };
    if ime == 0 {
        return "中".to_string();
    }
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            ime,
            WM_IME_CONTROL,
            IMC_GETOPENSTATUS,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            40,
            &mut result,
        )
    };
    if ok == 0 {
        // Timed out or the target window died: `result` was never written, so
        // report the language default instead of a stale reading.
        return "中".to_string();
    }
    if result != 0 { "中" } else { "英" }.to_string()
}

/// Refresh the tray readings without putting GDI, IME or network probes in the
/// paint path. Runs from the same once-a-second tick as the clock, but each
/// reading keeps its own cache window: the IME label is a cheap registry-free
/// check, while a WLAN handle open and a Core Audio activation are not.
fn refresh_tray_status(sh: &mut SharedDock) {
    let ime = tray_ime_label();
    if ime != sh.tray_ime {
        sh.tray_ime = ime;
        // 11 design px inside the chip's 22×17 box: the character used to be a
        // bare 13px glyph floating among the icons, which read as oversized.
        // Inside a bound box the same optical size now sits level with them.
        sh.tray_ime_mask = text_mask(&sh.tray_ime, dpix(11, sh.scale) * 2);
        sh.tray_rev += 1;
    }
    let now = std::time::Instant::now();
    // 5 s: a Wi-Fi association/drop is the slowest thing this block shows, and
    // the probe opens a WLAN handle plus a COM apartment.
    if sh
        .net_probe_at
        .map(|t| now.duration_since(t) >= std::time::Duration::from_secs(5))
        .unwrap_or(true)
    {
        sh.net_probe_at = Some(now);
        let kind = crate::platform::tray_probe::net_kind();
        if kind != sh.tray_net {
            sh.tray_net = kind;
            sh.tray_rev += 1;
        }
    }
    // 2 s: the level can be moved from the keyboard, the shell mixer or a
    // headset's own buttons, and none of those reach us as an event.
    if sh
        .vol_probe_at
        .map(|t| now.duration_since(t) >= std::time::Duration::from_secs(2))
        .unwrap_or(true)
    {
        sh.vol_probe_at = Some(now);
        let vol = crate::platform::tray_probe::volume();
        // A silent endpoint reports `Some((0, true))`, a machine with no
        // endpoint at all `None` — different glyphs, so compare the whole tuple.
        if vol != sh.tray_vol {
            sh.tray_vol = vol;
            sh.tray_rev += 1;
        }
    }
}

/// Re-render the clock/date glyph masks and re-probe the battery. Runs on the
/// dock thread once a second (frame pump) and on every layout change �� never
/// from `paint_dock`, which would create two fonts and two DIBs per frame.
///
/// Each mask is keyed by the string it was rendered from: at 4 Hz idle the old
/// version rebuilt three TextOut DIBs every second even though the clock only
/// changes its minute once in sixty.
fn refresh_clock_text(sh: &mut SharedDock) {
    if !sh.show_clock {
        return;
    }
    let (time, date, wd) = clock_lines(sh);
    if sh.clock_key != time {
        sh.clock_key = time.clone();
        // 2x canvas px, matching paint_dock's supersampling factor.
        sh.clock_mask = text_mask(&time, dpix(16, sh.scale) * 2);
        sh.clock_rev += 1;
    }
    let date_key = format!("{date}|{wd}");
    if sh.date_key != date_key {
        sh.date_key = date_key;
        if sh.clock_date && !date.is_empty() {
            sh.date_mask = text_mask(&date, dpix(11, sh.scale) * 2);
            sh.date_wd_mask = if wd.is_empty() {
                None
            } else {
                text_mask(&wd, dpix(11, sh.scale) * 2)
            };
        } else {
            sh.date_mask = None;
            sh.date_wd_mask = None;
        }
        sh.clock_rev += 1;
    }
    let b = battery_now();
    if b != sh.battery {
        sh.battery = b;
        sh.clock_rev += 1;
    }
    // Weather strings arrive from the refresh task on another thread; glyph
    // rendering stays here so the paint path never touches GDI. A reading
    // older than this predates the next API refresh even on a healthy
    // network, so drop it instead of pinning a stale temperature to the bar.
    if sh.show_weather {
        let fresh = sh
            .weather
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < std::time::Duration::from_secs(6 * 3600))
            .map(|(temp, cond, _)| (temp.clone(), cond.clone()));
        if sh.weather_key != fresh {
            sh.weather_key = fresh.clone();
            match fresh {
                Some((temp, cond)) => {
                    sh.weather_temp_mask = text_mask(&temp, dpix(16, sh.scale) * 2);
                    sh.weather_cond_mask = text_mask(&cond, dpix(10, sh.scale) * 2);
                }
                None => {
                    sh.weather_temp_mask = None;
                    sh.weather_cond_mask = None;
                }
            }
            sh.clock_rev += 1;
        }
    } else {
        // Bitwise or on purpose: every stale piece has to be cleared, and `||`
        // would short-circuit past the rest once one of them is present.
        let had = sh.weather_key.take().is_some()
            | sh.weather_temp_mask.take().is_some()
            | sh.weather_cond_mask.take().is_some();
        if had {
            sh.clock_rev += 1;
        }
    }
    refresh_tray_status(sh);
}

/// Re-probe the playing-media title and re-render its glyph mask. `force`
/// skips the two-second throttle — used right after a layout change or a
/// transport key press, where waiting would look like the click did nothing.
fn refresh_media_text(sh: &mut SharedDock, force: bool) {
    if !sh.show_media {
        sh.media_label = None;
        sh.media_mask = None;
        return;
    }
    let now = std::time::Instant::now();
    if !force
        && sh
            .media_probe_at
            .map(|t| now.duration_since(t) < std::time::Duration::from_secs(2))
            .unwrap_or(false)
    {
        return;
    }
    sh.media_probe_at = Some(now);
    let label = crate::platform::now_playing().map(|(title, _app)| title);
    if !force && label == sh.media_label {
        return;
    }
    sh.media_label = label.clone();
    let Some(text) = label else {
        sh.media_mask = None;
        return;
    };
    // Canvas px budget: the block minus its left/right inset.
    let avail = (dpix(MEDIA_W, sh.scale) - dpix(10, sh.scale)) * 2;
    let font = dpix(10, sh.scale) * 2;
    let mut shown: String = text.chars().take(28).collect();
    let mut mask = text_mask(&shown, font);
    // Cut the tail until it fits, then mark the cut — a title that overflows
    // the capsule and gets clipped mid-glyph reads as a rendering bug.
    while let Some((_, w, _)) = &mask {
        if *w <= avail {
            break;
        }
        let mut chars: Vec<char> = shown.chars().collect();
        if chars.len() <= 4 {
            break;
        }
        chars.truncate(chars.len() - 3);
        shown = chars.iter().collect::<String>();
        shown.push('…');
        mask = text_mask(&shown, font);
    }
    sh.media_mask = mask;
}

/// Paint the clock / date / battery block into the supersampled canvas.
/// `cap_y`/`cap_h` are the capsule rect in canvas px, `shared` supplies the
/// pre-rendered text lines (the paint path does no syscalls).
fn paint_sys_area(surface: &mut [u8], dw: i32, dh: i32, cap_y: i32, cap_h: i32, sh: &SharedDock) {
    let Some((sx0, sx1)) = sys_span(sh) else {
        return;
    };
    // Canvas is 2x the window (see `paint_dock`'s SS).
    let u = |v: i32| dpix(v, sh.scale) * 2;
    let right = sx1 * 2 - u(SYS_INSET);
    let gap = u(4);

    // Same hover plate as the tray keys: Windows 11 lights the whole clock cell,
    // and without it the block looked like static text glued to the bar.
    if sh
        .hover_x
        .map(|x| x >= sx0 && x < sx1)
        .unwrap_or(false)
    {
        let bx = sx0 * 2 + u(4);
        let bw = (sx1 - sx0) * 2 - u(8);
        let by = cap_y + u(11);
        let bh = cap_h - u(22);
        for py in by..by + bh {
            for px in bx..bx + bw {
                if px < 0 || px >= dw || py < 0 || py >= dh {
                    continue;
                }
                if in_round_rect(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    bx as f32,
                    by as f32,
                    bw as f32,
                    bh as f32,
                    u(7) as f32,
                ) {
                    let di = (py as usize * dw as usize + px as usize) * 4;
                    blend_pixel(&mut surface[di..di + 4], 200, 210, 224, 26);
                }
            }
        }
    }

    // Battery first: it owns the right end of the column, and the column was
    // measured to leave exactly `BATT_W + BATT_GAP` for it.
    if let Some((percent, ac)) = sh.battery {
        let bw = u(BATT_W);
        let bh = u(13);
        let bx = right - bw;
        let by = cap_y + (cap_h - bh) / 2;
        let border = u(2).max(1);
        let low = percent <= 20 && !ac;
        let (lr, lg, lb) = if low {
            (255, 122, 106)
        } else {
            (222, 231, 244)
        };
        let (fr, fg, fb) = if low {
            (255, 118, 100)
        } else {
            (116, 214, 142)
        };
        for py in by..by + bh {
            for px in bx..bx + bw {
                if px < 0 || px >= dw || py < 0 || py >= dh {
                    continue;
                }
                let di = (py as usize * dw as usize + px as usize) * 4;
                let outer = in_round_rect(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    bx as f32,
                    by as f32,
                    bw as f32,
                    bh as f32,
                    (u(3)) as f32,
                );
                if !outer {
                    continue;
                }
                let inner = in_round_rect(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    (bx + border) as f32,
                    (by + border) as f32,
                    (bw - border * 2) as f32,
                    (bh - border * 2) as f32,
                    (u(2)) as f32,
                );
                if inner {
                    let fill_w = (bw - border * 2) as f32 * (percent.min(100) as f32 / 100.0);
                    if (px - bx - border) as f32 <= fill_w {
                        blend_pixel(
                            &mut surface[di..di + 4],
                            fr,
                            fg,
                            fb,
                            if low { 240 } else { 215 },
                        );
                    }
                } else {
                    blend_pixel(&mut surface[di..di + 4], lr, lg, lb, 210);
                }
            }
        }
        // Terminal nub, so the shape reads as a battery and not a rectangle.
        let nw = u(2).max(1);
        for py in by + bh / 4..by + bh - bh / 4 {
            for px in bx + bw..bx + bw + nw {
                if px < 0 || px >= dw || py < 0 || py >= dh {
                    continue;
                }
                let di = (py as usize * dw as usize + px as usize) * 4;
                blend_pixel(&mut surface[di..di + 4], lr, lg, lb, 210);
            }
        }
    }

    // Text column: left-aligned at the start of the clock column, the way the
    // Windows 11 clock stacks its two lines. Right-aligning put the shorter
    // time line's left edge ~30px inside the column, which is what read as a
    // gap between the volume key and the clock — the space was there all
    // along, it just sat on the wrong side of the text.
    let col_x0 = sx0
        + if sh.show_weather {
            dpix(WEATHER_W, sh.scale)
        } else {
            0
        };
    let text_x0 = col_x0 * 2 + u(SYS_INSET);

    let block_h = match (&sh.clock_mask, &sh.date_mask) {
        (Some((_, _, th)), Some((_, _, dh2))) => *th + gap + *dh2,
        (Some((_, _, th)), None) => *th,
        _ => 0,
    };
    if block_h == 0 {
        return;
    }
    let mut y = cap_y + (cap_h - block_h) / 2;
    if let Some((cov, tw, th)) = &sh.clock_mask {
        blend_mask(
            surface,
            dw,
            dh,
            cov,
            *tw,
            *th,
            text_x0,
            y,
            245,
            249,
            255,
            240,
        );
        y += th + gap;
    }
    if let Some((cov, tw, th)) = &sh.date_mask {
        // The weekday sits right of the date in the accent tint. One flat grey
        // across the whole line made the block read as a placeholder word, and
        // splitting it costs one extra 11px mask that is cached with the date.
        let wd_w = sh.date_wd_mask.as_ref().map(|(_, w, _)| *w).unwrap_or(0);
        let wd_gap = if wd_w > 0 { gap } else { 0 };
        let dx = text_x0;
        blend_mask(surface, dw, dh, cov, *tw, *th, dx, y, 196, 208, 226, 220);
        if let Some((wcov, ww, wh)) = &sh.date_wd_mask {
            blend_mask(
                surface,
                dw,
                dh,
                wcov,
                *ww,
                *wh,
                dx + tw + wd_gap,
                y,
                150,
                206,
                255,
                238,
            );
        }
    }

    // Weather column: temperature big, condition small — the same two-line
    // rhythm as the clock, but left-aligned at the start of the system area so
    // the two columns can't collide (WEATHER_W plus the measured clock column
    // is their combined budget, and each label is short enough for its half).
    if sh.show_weather {
        let wx = sx0 * 2 + u(10);
        let wh = match (&sh.weather_temp_mask, &sh.weather_cond_mask) {
            (Some((_, _, th)), Some((_, _, dh2))) => *th + gap + *dh2,
            (Some((_, _, th)), None) => *th,
            _ => 0,
        };
        if wh > 0 {
            let mut wy = cap_y + (cap_h - wh) / 2;
            if let Some((cov, tw, th)) = &sh.weather_temp_mask {
                blend_mask(surface, dw, dh, cov, *tw, *th, wx, wy, 255, 216, 132, 245);
                wy += th + gap;
            }
            if let Some((cov, tw, th)) = &sh.weather_cond_mask {
                blend_mask(surface, dw, dh, cov, *tw, *th, wx, wy, 196, 208, 226, 220);
            }
        }
    }

    // Hairline separating the system area from the icons.
    let sep = sx0 * 2 - u(6);
    if sep > 0 && sep < dw {
        for py in cap_y + u(10)..cap_y + cap_h - u(10) {
            let di = (py as usize * dw as usize + sep as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], 96, 106, 126, 120);
        }
    }
}

/// Flat vertical bar, used for the key "bars" (|◀ ▶| and the pause half of ⏯).
fn draw_line(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    width: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    let half = width.max(1) / 2;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = x0 + ((x1 - x0) as f32 * t) as i32;
        let py = y0 + ((y1 - y0) as f32 * t) as i32;
        for yy in py - half..=py + half {
            for xx in px - half..=px + half {
                if xx < 0 || xx >= dw || yy < 0 || yy >= dh {
                    continue;
                }
                let di = (yy as usize * dw as usize + xx as usize) * 4;
                blend_pixel(&mut surface[di..di + 4], r, g, b, a);
            }
        }
    }
}

/// Filled annulus sector. Angles are radians with y pointing down, so the
/// upward fan of a Wi-Fi glyph is -3π/4 … -π/4.
#[allow(clippy::too_many_arguments)]
fn fill_arc(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: i32,
    cy: i32,
    r_in: i32,
    r_out: i32,
    a0: f32,
    a1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if r_out <= r_in || r_in < 0 {
        return;
    }
    // One column per canvas px along the outer radius keeps the arc solid at
    // every DPI instead of dotting it.
    let steps = (((a1 - a0).abs() * r_out as f32).max(8.0)) as i32;
    for i in 0..=steps {
        let t = a0 + (a1 - a0) * (i as f32 / steps as f32);
        let (s, c) = (t.sin(), t.cos());
        for rad in r_in..=r_out {
            let px = cx + (c * rad as f32) as i32;
            let py = cy + (s * rad as f32) as i32;
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

/// Disc of radius `rad` — the Wi-Fi apex dot.
fn fill_disc(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: i32,
    cy: i32,
    rad: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let rr = rad * rad;
    for dy in -rad..=rad {
        for dx in -rad..=rad {
            if dx * dx + dy * dy > rr {
                continue;
            }
            let px = cx + dx;
            let py = cy + dy;
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

/// Network key glyph. `k` is the canvas size of one design pixel. Wi-Fi gets
/// the three-arc fan, a wired link the shell's monitor-and-cable mark, and no
/// link the grey globe with a slash — the same three readings Windows' own tray
/// uses, so the dock does not need a tooltip to say which one it is.
fn paint_net_glyph(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: i32,
    cy: i32,
    k: i32,
    kind: crate::platform::tray_probe::NetKind,
) {
    use crate::platform::tray_probe::NetKind;
    let live = kind != NetKind::Offline;
    // One tone for the whole row: the chevron, the chip and the speaker are all
    // neutral white, and a blue fan next to them read as a second accent colour.
    let (cr, cg, cb, ca) = if live {
        (232u8, 240u8, 252u8, 238u8)
    } else {
        (144u8, 152u8, 166u8, 210u8)
    };
    match kind {
        NetKind::Wifi => {
            // Centre sits low so the fan opens upward from a small apex dot.
            // Radii stop at 10 design px: a 20px box inside the 32px key, the
            // same optical size as the other two glyphs (the old 12px outer
            // radius spanned the whole cell and touched its neighbours).
            let base = cy + k * 5;
            for (ri, ro) in [(k * 2, k * 4), (k * 5, k * 7), (k * 8, k * 10)] {
                // -3π/4 … -π/4 with y down is the upward 90° fan.
                fill_arc(
                    surface,
                    dw,
                    dh,
                    cx,
                    base,
                    ri,
                    ro,
                    -2.356,
                    -0.785,
                    cr,
                    cg,
                    cb,
                    ca,
                );
            }
            fill_disc(surface, dw, dh, cx, base, (k * 2).max(1), cr, cg, cb, ca);
        }
        // A wired link is a machine on a LAN, and that is what the shell draws:
        // a monitor with a cable. Reusing the globe here made Ethernet look
        // like "no link at all", which is exactly how the user read it.
        NetKind::Wired => {
            // Monitor shell: outer rounded rect minus the inner one = stroke.
            let mw = k * 17;
            let mh = k * 11;
            let mx = cx - mw / 2;
            let my = cy - k * 8;
            for py in my..my + mh {
                for px in mx..mx + mw {
                    if px < 0 || px >= dw || py < 0 || py >= dh {
                        continue;
                    }
                    let f = (px as f32 + 0.5, py as f32 + 0.5);
                    if !in_round_rect(f.0, f.1, mx as f32, my as f32, mw as f32, mh as f32, (k * 2) as f32)
                    {
                        continue;
                    }
                    if in_round_rect(
                        f.0,
                        f.1,
                        (mx + k) as f32,
                        (my + k) as f32,
                        (mw - 2 * k) as f32,
                        (mh - 2 * k) as f32,
                        k as f32,
                    ) {
                        continue;
                    }
                    let di = (py as usize * dw as usize + px as usize) * 4;
                    blend_pixel(&mut surface[di..di + 4], cr, cg, cb, ca);
                }
            }
            // Stem + foot, then the cable falling from the right edge.
            fill_vbar(surface, dw, dh, cx, my + mh, my + mh + k * 2, k * 2, cr, cg, cb, ca);
            draw_line(
                surface, dw, dh,
                cx - k * 4, my + mh + k * 3,
                cx + k * 4, my + mh + k * 3,
                k * 2, cr, cg, cb, ca,
            );
            draw_line(
                surface, dw, dh,
                cx + mw / 2 - k, my + mh - k * 3,
                cx + mw / 2 + k, my + mh + k * 4,
                k, cr, cg, cb, ca,
            );
        }
        // Nothing reachable: the shell's globe-with-slash. The volume key keeps
        // its own slash, so the tray can show two — a grey globe alone was
        // indistinguishable from a live Ethernet link.
        NetKind::Offline => {
            // Globe: outer ring, equator, and a meridian.
            let r = k * 8;
            fill_arc(
                surface,
                dw,
                dh,
                cx,
                cy,
                r - k,
                r,
                0.0,
                std::f32::consts::TAU,
                cr,
                cg,
                cb,
                ca,
            );
            draw_line(surface, dw, dh, cx - r, cy, cx + r, cy, k, cr, cg, cb, ca);
            draw_line(surface, dw, dh, cx, cy - r, cx, cy + r, k, cr, cg, cb, ca);
            draw_line(
                surface,
                dw,
                dh,
                cx - r - k,
                cy + r + k,
                cx + r + k,
                cy - r - k,
                k + k / 2,
                cr,
                cg,
                cb,
                ca,
            );
        }
    }
}

/// Volume key glyph: speaker cone plus a wave count that tracks the level, and
/// a slash while muted. `None` (no render endpoint) draws the bare speaker.
fn paint_volume_glyph(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: i32,
    cy: i32,
    k: i32,
    vol: Option<(u8, bool)>,
) {
    let (pct, muted) = match vol {
        Some((p, m)) => (p, m),
        // No endpoint at all: show the speaker, claim nothing about the level.
        None => (0u8, false),
    };
    // Muting keeps the normal tone: the slash already carries the state, and
    // a grey speaker under a grey slash just read as a smudge. Only "no audio
    // endpoint at all" greys out, because then the level is genuinely unknown.
    let (cr, cg, cb, ca) = if vol.is_none() {
        (150u8, 158u8, 172u8, 215u8)
    } else {
        (232u8, 240u8, 252u8, 238u8)
    };
    // Cone: apex left, base right, then the cabinet bar behind it.
    fill_tri(
        surface,
        dw,
        dh,
        cx - k * 9,
        cx - k * 3,
        cy,
        k * 7,
        cr,
        cg,
        cb,
        ca,
    );
    fill_vbar(
        surface,
        dw,
        dh,
        cx - k * 10,
        cy - k * 4,
        cy + k * 4,
        k * 3,
        cr,
        cg,
        cb,
        ca,
    );
    if muted {
        // A slash across the cone merged with it into an arrow, because the
        // cone already widens along that diagonal. An × where the waves would
        // be stays legible at 20px and reads as "no output" rather than "muted
        // arrow".
        let xx = cx + k * 5;
        let xr = k * 3;
        for (ax, ay, bx, by) in [
            (xx - xr, cy - xr, xx + xr, cy + xr),
            (xx + xr, cy - xr, xx - xr, cy + xr),
        ] {
            draw_line(
                surface,
                dw,
                dh,
                ax,
                ay,
                bx,
                by,
                (k * 3 / 2).max(1),
                218,
                228,
                244,
                225,
            );
        }
        return;
    }
    if vol.is_none() {
        return;
    }
    // Three wave arcs; how many are lit is the level.
    let waves = if pct == 0 {
        0
    } else if pct <= 33 {
        1
    } else if pct <= 66 {
        2
    } else {
        3
    };
    // Origin just inside the cone tip, 2px-thick arcs, 3px of air between them:
    // at the old radii the first arc hugged the cone and the pair read as "|)".
    for (idx, (ri, ro)) in [(k * 4, k * 6), (k * 7, k * 9), (k * 10, k * 12)]
        .into_iter()
        .enumerate()
    {
        if idx as i32 >= waves {
            break;
        }
        fill_arc(
            surface,
            dw,
            dh,
            cx - k,
            cy,
            ri,
            ro,
            -1.1,
            1.1,
            232,
            240,
            252,
            235,
        );
    }
}

/// Input-method chip: a thin bordered rounded box holding 中 / 英 / EN.
///
/// Bare text at icon size floated between the glyphs and read as a stray
/// character rather than a status key. A bound box gives the state a defined
/// size, so the eye reads it as one more button in the row instead of a letter
/// that happens to sit there.
fn paint_ime_chip(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: i32,
    cy: i32,
    k: i32,
    mask: Option<&(Vec<u8>, i32, i32)>,
) {
    let bw = k * 22;
    let bh = k * 17;
    let bx = cx - bw / 2;
    let by = cy - bh / 2;
    let border = k.max(1);
    for py in by..by + bh {
        for px in bx..bx + bw {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            if !in_round_rect(
                fx,
                fy,
                bx as f32,
                by as f32,
                bw as f32,
                bh as f32,
                (k * 4) as f32,
            ) {
                continue;
            }
            // Only the ring: the inner rect is left transparent so the dock's
            // gradient shows through and the chip stays as light as the glyphs.
            if in_round_rect(
                fx,
                fy,
                (bx + border) as f32,
                (by + border) as f32,
                (bw - border * 2) as f32,
                (bh - border * 2) as f32,
                (k * 3) as f32,
            ) {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], 216, 224, 234, 135);
        }
    }
    if let Some((cov, tw, th)) = mask {
        blend_mask(
            surface,
            dw,
            dh,
            cov,
            *tw,
            *th,
            cx - tw / 2,
            cy - th / 2,
            234,
            242,
            253,
            242,
        );
    }
}

/// Tray keys in Windows 11 order: hidden-icon chevron, input method, network,
/// volume. Uses only pre-rendered masks and flat primitives so a hover frame
/// never touches GDI.
fn paint_tray_area(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cap_y: i32,
    cap_h: i32,
    sh: &SharedDock,
) {
    let Some((t0, t1)) = tray_span(sh) else {
        return;
    };
    let u = |v: i32| dpix(v, sh.scale) * 2;
    let x0 = t0 * 2;
    let x1 = t1 * 2;
    let cell = ((x1 - x0) / TRAY_KEYS).max(1);
    let cy = cap_y + cap_h / 2;
    let hx = sh.hover_x.map(|x| x * 2);
    let k = u(1).max(1);

    for i in 0..TRAY_KEYS {
        let c0 = x0 + cell * i;
        let cx = c0 + cell / 2;
        if hx.map(|x| x >= c0 && x < c0 + cell).unwrap_or(false) {
            // Windows 11's hover plate: a rounded square inset from the key,
            // not the full-height bar the app icons use.
            let bx = c0 + u(3);
            let bw = cell - u(6);
            let bh = bw;
            let by = cy - bh / 2;
            for py in by..by + bh {
                for px in bx..bx + bw {
                    if px < 0 || px >= dw || py < 0 || py >= dh {
                        continue;
                    }
                    if in_round_rect(
                        px as f32 + 0.5,
                        py as f32 + 0.5,
                        bx as f32,
                        by as f32,
                        bw as f32,
                        bh as f32,
                        u(7) as f32,
                    ) {
                        let di = (py as usize * dw as usize + px as usize) * 4;
                        blend_pixel(&mut surface[di..di + 4], 200, 210, 224, 26);
                    }
                }
            }
        }
        match i {
            0 => {
                // Chevron: 12 wide, 7 tall, 2px stroke. Windows never draws the
                // old wide caret — it is the same weight as the status glyphs.
                let half = u(5);
                draw_line(
                    surface,
                    dw,
                    dh,
                    cx - half,
                    cy + u(2),
                    cx,
                    cy - u(3),
                    u(2),
                    228,
                    236,
                    250,
                    210,
                );
                draw_line(
                    surface,
                    dw,
                    dh,
                    cx,
                    cy - u(3),
                    cx + half,
                    cy + u(2),
                    u(2),
                    228,
                    236,
                    250,
                    210,
                );
            }
            1 => paint_ime_chip(surface, dw, dh, cx, cy, k, sh.tray_ime_mask.as_ref()),
            2 => paint_net_glyph(surface, dw, dh, cx, cy, k, sh.tray_net),
            _ => paint_volume_glyph(surface, dw, dh, cx, cy, k, sh.tray_vol),
        }
        // A tray app asked for attention and has no icon of its own on the
        // strip, so the key that opens the notification area carries the dot.
        if i == 0 && sh.tray_flash.is_some() {
            let a = if dot_is_lit() { 240u8 } else { 60u8 };
            draw_dot(
                surface,
                dw,
                dh,
                cx,
                cy + u(12),
                u(2),
                (72, 220, 130),
                a,
            );
        }
    }
}

fn fill_vbar(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    x: i32,
    y0: i32,
    y1: i32,
    w: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    for px in x..x + w.max(1) {
        for py in y0..=y1 {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

/// Filled triangle with its apex at `ax` and its base at `bx`, centered on `cy`.
/// `ax < bx` points left (previous), `ax > bx` points right (next / play).
fn fill_tri(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    ax: i32,
    bx: i32,
    cy: i32,
    h: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let (lo, hi) = (ax.min(bx), ax.max(bx));
    let span = (hi - lo).max(1) as f32;
    for px in lo..=hi {
        let t = (px - lo) as f32 / span;
        let half = if ax < bx {
            h as f32 * t
        } else {
            h as f32 * (1.0 - t)
        };
        for py in (cy - half as i32)..=(cy + half as i32) {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

/// Paint the media transport keys and the title line. Same contract as the
/// clock: blend pre-rendered masks and fill flat shapes — the paint path runs
/// at up to 60fps and must not call GDI or probe a window.
fn paint_media_area(surface: &mut [u8], dw: i32, dh: i32, cap_y: i32, cap_h: i32, sh: &SharedDock) {
    let Some((m0, m1)) = media_span(sh) else {
        return;
    };
    let u = |v: i32| dpix(v, sh.scale) * 2;
    let x0 = m0 * 2;
    let cell = ((m1 - m0) * 2 / 3).max(1);
    let cy = cap_y + cap_h * 32 / 100;
    let half = u(7);
    let (r, g, b, a) = (232u8, 240u8, 252u8, 235u8);

    for i in 0..3i32 {
        // Inner box of this key, inset a third of a cell so keys never touch.
        let ib0 = x0 + cell * i + cell / 6;
        let ib1 = x0 + cell * i + cell - cell / 6;
        let bar = u(2).max(1);
        match i {
            // |◀
            0 => {
                fill_vbar(surface, dw, dh, ib0, cy - half, cy + half, bar, r, g, b, a);
                fill_tri(surface, dw, dh, ib0 + bar + u(2), ib1, cy, half, r, g, b, a);
            }
            // ⏯ — a play triangle plus the pause bars it toggles between. The
            // play state is unknown without WinRT SMTC, so the key shows both.
            1 => {
                let split = ib0 + (ib1 - ib0) * 3 / 5;
                fill_tri(surface, dw, dh, split, ib0, cy, half, r, g, b, a);
                fill_vbar(
                    surface,
                    dw,
                    dh,
                    split + u(3),
                    cy - half,
                    cy + half,
                    bar,
                    r,
                    g,
                    b,
                    a,
                );
                fill_vbar(
                    surface,
                    dw,
                    dh,
                    ib1 - bar,
                    cy - half,
                    cy + half,
                    bar,
                    r,
                    g,
                    b,
                    a,
                );
            }
            // ▶|
            _ => {
                fill_tri(surface, dw, dh, ib0, ib1 - bar - u(2), cy, half, r, g, b, a);
                fill_vbar(
                    surface,
                    dw,
                    dh,
                    ib1 - bar,
                    cy - half,
                    cy + half,
                    bar,
                    r,
                    g,
                    b,
                    a,
                );
            }
        }
    }

    // Title line, left-aligned under the keys and already cut to fit by
    // `refresh_media_text`. No mask means no recognizable player — the keys
    // still work (the command falls back to a broadcast), they just have no
    // label to show.
    if let Some((cov, tw, th)) = &sh.media_mask {
        let ty = cap_y + cap_h * 62 / 100;
        blend_mask(
            surface,
            dw,
            dh,
            cov,
            *tw,
            *th,
            x0 + u(5),
            ty.min(cap_y + cap_h - th - u(2)),
            196,
            208,
            226,
            225,
        );
    }

    // Divider, matching the one the system area draws.
    let sep = x0 - u(6);
    if sep > 0 && sep < dw {
        for py in cap_y + u(10)..cap_y + cap_h - u(10) {
            let di = (py as usize * dw as usize + sep as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], 96, 106, 126, 120);
        }
    }
}

/// Scratch GDI surface for the dock strip, kept for the life of the dock
/// thread. Every hover frame used to create (and delete) a mem DC plus two
/// DIBSections — a 2x canvas around 1.5 MB at 1080p — 60 times a second. The
/// dimensions only change on a DPI/monitor switch, so the handles are reused
/// and just the pixels are cleared per frame.
#[derive(Default)]
struct PaintSurface {
    w: i32,
    h: i32,
    w0: i32,
    h0: i32,
    dc: isize,
    old_bmp: isize,
    bmp: isize,
    bits: usize,
    bmp1: isize,
    bits1: usize,
}

impl PaintSurface {
    fn release(&mut self) {
        unsafe {
            if self.dc != 0 {
                let dc = self.dc as *mut std::ffi::c_void;
                if self.old_bmp != 0 {
                    let _ = SelectObject(dc, self.old_bmp);
                }
                if self.bmp != 0 {
                    let _ = DeleteObject(self.bmp);
                }
                if self.bmp1 != 0 {
                    let _ = DeleteObject(self.bmp1);
                }
                let _ = DeleteDC(dc);
            }
        }
        // Reset fields in place: assigning `*self = Self::default()` would
        // drop the old value and recurse through `Drop` until the stack
        // overflows on the first frame.
        self.w = 0;
        self.h = 0;
        self.w0 = 0;
        self.h0 = 0;
        self.dc = 0;
        self.old_bmp = 0;
        self.bmp = 0;
        self.bits = 0;
        self.bmp1 = 0;
        self.bits1 = 0;
    }

    fn ensure(&mut self, w: i32, h: i32, w0: i32, h0: i32) -> bool {
        if self.dc != 0 && (self.w, self.h, self.w0, self.h0) == (w, h, w0, h0) {
            return true;
        }
        self.release();
        let screen = unsafe { GetDC(0) };
        if screen.is_null() {
            return false;
        }
        let dc = unsafe { CreateCompatibleDC(screen) };
        if dc.is_null() {
            unsafe {
                ReleaseDC(0, screen);
            }
            return false;
        }
        let Some((bmp, bits)) = create_dib(dc, w, h) else {
            unsafe {
                let _ = DeleteDC(dc);
                ReleaseDC(0, screen);
            }
            return false;
        };
        let Some((bmp1, bits1)) = create_dib(dc, w0, h0) else {
            unsafe {
                let _ = DeleteObject(bmp);
                let _ = DeleteDC(dc);
                ReleaseDC(0, screen);
            }
            return false;
        };
        let old_bmp = unsafe { SelectObject(dc, bmp) };
        unsafe {
            ReleaseDC(0, screen);
        }
        self.w = w;
        self.h = h;
        self.w0 = w0;
        self.h0 = h0;
        self.dc = dc as isize;
        self.old_bmp = old_bmp;
        self.bmp = bmp;
        self.bits = bits;
        self.bmp1 = bmp1;
        self.bits1 = bits1;
        true
    }
}

impl Drop for PaintSurface {
    fn drop(&mut self) {
        self.release();
    }
}

fn create_dib(dc: *mut std::ffi::c_void, w: i32, h: i32) -> Option<(isize, usize)> {
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: w,
            bi_height: -h,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (w * h * 4) as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    let mut bits: *mut u8 = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(dc, &bmi, 0, &mut bits, 0, 0) };
    if bmp == 0 || bits.is_null() {
        if bmp != 0 {
            unsafe {
                let _ = DeleteObject(bmp);
            }
        }
        return None;
    }
    Some((bmp, bits as usize))
}

/// Fingerprint of every input `paint_dock` reads that can change between
/// frames. Two equal stamps mean the composited image would be pixel-identical
/// — the only reason an idle strip can skip the 2x rasterizer instead of
/// running it at 4 Hz forever. The `*_rev` counters stand in for the mask
/// buffers, whose pointer identity is not stable across reallocation.
fn visual_stamp(sh: &SharedDock) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sh.hover_x.hash(&mut h);
    // Quantized so float noise in the easing stops counting as a change.
    ((sh.swell_x * 4.0) as i32).hash(&mut h);
    ((sh.swell_amp * 200.0) as i32).hash(&mut h);
    sh.slide.hash(&mut h);
    sh.fg_hwnd.hash(&mut h);
    sh.items.len().hash(&mut h);
    sh.running.len().hash(&mut h);
    sh.width.hash(&mut h);
    sh.height.hash(&mut h);
    sh.radius.hash(&mut h);
    sh.tray_rev.hash(&mut h);
    sh.clock_rev.hash(&mut h);
    sh.media_label.hash(&mut h);
    sh.battery.hash(&mut h);
    sh.occluded.hash(&mut h);
    (sh.running.iter().any(|r| r.flash_until.is_some())
        || sh.pinned_flash.iter().any(|f| f.is_some())
        || sh.tray_flash.is_some())
    .hash(&mut h);
    h.finish()
}

/// Square-wave blink phase for the attention dot (~1.7 Hz, matching the
/// interval the dot is dimmed on rather than hidden — a dot that vanishes
/// reads as a rendering glitch).
fn dot_is_lit() -> bool {
    extern "system" {
        fn GetTickCount() -> u32;
    }
    unsafe { GetTickCount() % 580 < 290 }
}

/// The small status disc under an icon. Both rows draw through here so a
/// notification cannot look different depending on which half of the strip it
/// lands on.
fn draw_dot(
    surface: &mut [u8],
    w: i32,
    h: i32,
    cx: i32,
    cy: i32,
    rr: i32,
    rgb: (u8, u8, u8),
    a: u8,
) {
    for ddx in -rr..=rr {
        for ddy in -rr..=rr {
            if ddx * ddx + ddy * ddy > rr * rr {
                continue;
            }
            let px = cx + ddx;
            let py = cy + ddy;
            if px < 0 || px >= w || py < 0 || py >= h {
                continue;
            }
            let di = (py as usize * w as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], rgb.0, rgb.1, rgb.2, a);
        }
    }
}

fn paint_dock(shared: &mut SharedDock) {
    // 2x supersampling: draw at double size into a BGRA canvas, box-filter
    // down to a 1x DIB, and hand that DIB to UpdateLayeredWindow — its psize
    // and the selected bitmap must agree, otherwise it composites only the
    // bitmap's top-left crop (which rendered the whole dock transparent).
    const SS: i32 = 2;
    let ss = SS as f32;
    let (w0, h0) = (shared.width, shared.height);
    let (w, h) = (w0 * SS, h0 * SS);
    if w <= 0 || h <= 0 {
        return;
    }
    if !shared.paint.ensure(w, h, w0, h0) {
        return;
    }
    let mem = shared.paint.dc as *mut std::ffi::c_void;
    let bmp = shared.paint.bmp;
    let bmp1 = shared.paint.bmp1;
    let bits = shared.paint.bits as *mut u8;
    let bits1 = shared.paint.bits1 as *mut u8;
    let screen_dc = unsafe { GetDC(0) };
    if screen_dc.is_null() {
        return;
    }
    let surface = unsafe { std::slice::from_raw_parts_mut(bits, (w * h * 4) as usize) };
    surface.fill(0);

    // Smoothed hover state drives the swell; layout helpers are 1x px on this
    // display — scale into the supersampled canvas.
    let mx = Some((shared.swell_x * SS as f32) as i32);
    let swell_a = shared.swell_amp;
    let dpi = shared.scale;
    // 100%-scale design px -> canvas px for this display.
    let u = |v: i32| dpix(v, dpi) * SS;
    let cap_h = u(CAP_H);
    let cap_y = h - cap_h - u(CAP_MARGIN);

    // Capsule. Each row only needs its two rounded-corner insets, not a
    // per-pixel `in_round_rect` test: the fill is a flat colour per row, so the
    // row span is the whole shape. The old loop ran a sqrt per pixel over the
    // 2x surface (~400k of them on a 1920-wide strip) on every hover frame.
    let cap_x = u(4);
    let cap_w = w - cap_x * 2;
    let radius = shared.radius as f32 * ss;
    for py in cap_y..cap_y + cap_h {
        let ycen = py as f32 + 0.5;
        let dy = (ycen - cap_y as f32).min((cap_y + cap_h) as f32 - ycen);
        let (mut lo, mut hi) = (cap_x, cap_x + cap_w);
        if dy < radius {
            let s = (radius * radius - (radius - dy) * (radius - dy))
                .max(0.0)
                .sqrt();
            lo = ((cap_x as f32 + radius) - s - 0.5).ceil() as i32;
            hi = ((cap_x + cap_w) as f32 - radius + s - 0.5).floor() as i32 + 1;
            lo = lo.max(cap_x);
            hi = hi.min(cap_x + cap_w);
        }
        let t = (py - cap_y) as f32 / cap_h as f32;
        let base = 26.0 + 14.0 * t;
        let row = py as usize * w as usize;
        for px in lo..hi {
            let di = (row + px as usize) * 4;
            // Keep the ramp near-neutral. It used to run +8 green / +22 blue
            // per row, and a screen measured the body at RGB(33,41,55) — that
            // +22 was the "why is the dock blue" the user kept seeing. Graphite
            // with a couple of steps of cool, so a warm wallpaper still doesn't
            // make it look brown.
            blend_pixel(
                &mut surface[di..di + 4],
                base as u8,
                (base + 3.0) as u8,
                (base + 8.0) as u8,
                205,
            );
        }
    }

    // Start button: translucent rounded base (also the click target — ULW
    // transparent pixels pass clicks through, so the button needs paint) +
    // a 2x2 rounded-squares logo.
    {
        let (s0, s1) = start_span(shared);
        let scx = ((s0 + s1) / 2) * SS;
        let scy = cap_y + cap_h / 2;
        let bw = u(START_W - 8);
        let bh = u(CAP_H - 24);
        let br = 10.0 * dpi * ss;
        for py in scy - bh / 2..scy + bh / 2 {
            for px in scx - bw / 2..scx + bw / 2 {
                if px < 0 || px >= w || py < 0 || py >= h {
                    continue;
                }
                if in_round_rect(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    (scx - bw / 2) as f32,
                    (scy - bh / 2) as f32,
                    bw as f32,
                    bh as f32,
                    br,
                ) {
                    let di = (py as usize * w as usize + px as usize) * 4;
                    blend_pixel(&mut surface[di..di + 4], 94, 110, 130, 90);
                }
            }
        }
        // 3×3 rounded squares — the launchpad mark, not the old 2×2 grid.
        let sq = u(6);
        let gap = u(2);
        let r = u(2);
        for gy in -1i32..=1 {
            for gx in -1i32..=1 {
                let cx2 = scx + gx * (sq + gap);
                let cy2 = scy + gy * (sq + gap);
                for py in cy2 - sq / 2..cy2 + sq / 2 {
                    for px in cx2 - sq / 2..cx2 + sq / 2 {
                        if px < 0 || px >= w || py < 0 || py >= h {
                            continue;
                        }
                        if in_round_rect(
                            px as f32 + 0.5,
                            py as f32 + 0.5,
                            (cx2 - sq / 2) as f32,
                            (cy2 - sq / 2) as f32,
                            sq as f32,
                            sq as f32,
                            r as f32,
                        ) {
                            let di = (py as usize * w as usize + px as usize) * 4;
                            blend_pixel(&mut surface[di..di + 4], 235, 242, 255, 230);
                        }
                    }
                }
            }
        }
    }

    // Pinned icons with swell.
    let (p0, _) = pinned_span(shared);
    let cell = pin_cell(shared) * SS;
    let base_y = cap_y + cap_h - u(12);
    let sigma = SWELL_SIGMA * dpi * ss;
    for (idx, item) in shared.items.iter().enumerate() {
        let cx = p0 * SS + idx as i32 * cell + cell / 2;
        let scale = 1.0
            + SWELL_AMP
                * swell_a
                * mx.map(|mx| {
                    let d = (mx - cx) as f32;
                    (-d * d / (2.0 * sigma * sigma)).exp()
                })
                .unwrap_or(0.0);
        let src = (item.icon.len() as i32 / 4).isqrt() as i32;
        blend_icon_scaled(
            &mut surface[..],
            w,
            h,
            &item.icon,
            src,
            (shared.icon_size as f32 * scale * ss) as i32,
            cx,
            base_y,
        );
        // A tray-only app blinks on the icon it was pinned from.
        if shared
            .pinned_flash
            .get(idx)
            .copied()
            .flatten()
            .map(|until| until > std::time::Instant::now())
            .unwrap_or(false)
        {
            let a = if dot_is_lit() { 240u8 } else { 60u8 };
            draw_dot(&mut surface[..], w, h, cx, base_y + u(5), u(3), (72, 220, 130), a);
        }
    }

    // Separator.
    let (r0, _) = running_span(shared);
    if !shared.running.is_empty() {
        let sx = (r0 - dpix(SEP_W / 2, dpi)) * SS;
        for dy in -u(20)..=u(20) {
            let py = base_y - u(24) + dy;
            if py <= 0 || py >= h {
                continue;
            }
            let di = (py as usize * w as usize + sx as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], 90, 100, 120, 150);
        }
    }

    // Running icons. A dot below marks the foreground window, or blinks green
    // while that app is asking for attention.
    let hover_run = shared.run_hover;
    let rip = run_icon_px(shared) * SS;
    for (i, r) in shared.running.iter().enumerate() {
        let cx = run_icon_center(shared, i) * SS;
        let hover = hover_run == Some(i);
        let scale = 1.0 + 0.12 * swell_a * if hover { 1.0 } else { 0.0 };
        let src = (r.icon.len() as i32 / 4).isqrt() as i32;
        blend_icon_scaled(
            &mut surface[..],
            w,
            h,
            &r.icon,
            src,
            (rip as f32 * scale) as i32,
            cx,
            base_y - u(2),
        );
        // Attention dot: the same dot that marks the foreground window, turned
        // green and blinking while the app asks for attention. The old version
        // painted a blue glow behind the whole icon, which read as a broken
        // selection ring rather than a notification.
        let attention = r
            .flash_until
            .map(|until| until > std::time::Instant::now())
            .unwrap_or(false);
        if attention || r.hwnd == shared.fg_hwnd {
            let (rgb, a) = if attention {
                let a = if dot_is_lit() { 240u8 } else { 60u8 };
                ((72u8, 220u8, 130u8), a)
            } else {
                ((235u8, 242u8, 255u8), 235u8)
            };
            draw_dot(&mut surface[..], w, h, cx, base_y + u(5), u(3), rgb, a);
        }
    }

    // Media transport block first, then the clock + battery block: both are
    // blended into the capsule before the downscale so their antialiasing
    // survives the 2x -> 1x box filter.
    paint_media_area(surface, w, h, cap_y, cap_h, shared);
    paint_tray_area(surface, w, h, cap_y, cap_h, shared);
    paint_sys_area(surface, w, h, cap_y, cap_h, shared);

    // Box-filter 2x -> 1x, select the 1x DIB, then composite. psize equals
    // this DIB's size, which is what UpdateLayeredWindow requires.
    let row2 = w as usize * 4;
    let out = unsafe { std::slice::from_raw_parts_mut(bits1, (w0 * h0 * 4) as usize) };
    let surface = unsafe { std::slice::from_raw_parts(surface.as_ptr(), (w * h * 4) as usize) };
    for y in 0..h0 as usize {
        for x in 0..w0 as usize {
            let si = y * 2 * row2 + x * 2 * 4;
            let di = (y * w0 as usize + x) * 4;
            for c in 0..4 {
                out[di + c] = ((surface[si + c] as u32
                    + surface[si + 4 + c] as u32
                    + surface[si + row2 + c] as u32
                    + surface[si + row2 + 4 + c] as u32)
                    / 4) as u8;
            }
        }
    }
    unsafe {
        let _ = SelectObject(mem, bmp1);
    }
    let pt_src = Point { x: 0, y: 0 };
    let size = Point { x: w0, y: h0 };
    let blend = BlendFunction {
        blend_op: AC_SRC_OVER,
        blend_flags: 0,
        source_constant_alpha: 255,
        alpha_format: AC_SRC_ALPHA,
    };
    let ulw = unsafe {
        UpdateLayeredWindow(
            shared.hwnd,
            screen_dc,
            std::ptr::null(),
            &size,
            mem,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        )
    };
    unsafe {
        // Leave the scratch canvas selected for the next frame (UpdateLayered
        // Window has already copied from the 1x DIB by now).
        let _ = SelectObject(mem, bmp);
        ReleaseDC(0, screen_dc);
    }
    static FIRST_PAINT: AtomicBool = AtomicBool::new(false);
    if !FIRST_PAINT.swap(true, Ordering::SeqCst) || ulw == 0 {
        crate::blog(&format!(
            "native dock paint: win={w0}x{h0} canvas={w}x{h} pins={} runs={} ulw={ulw}",
            shared.items.len(),
            shared.running.len()
        ));
    }
}

// ---------------------------------------------------------------------------
// Window proc (dock)
// ---------------------------------------------------------------------------

unsafe extern "system" fn dock_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    {
        static MSG_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = MSG_N.fetch_add(1, Ordering::Relaxed);
        if n < 6 {
            crate::blog(&format!(
                "dock wndproc msg#{n}: msg=0x{msg:X} wp={wp:X} lp={lp:X}"
            ));
        }
    }
    match msg {
        WM_MOUSELEAVE => {
            // Belt-and-suspenders: hover is polled per frame, so this only
            // ever races it to None.
            if let Ok(mut g) = SHARED.lock() {
                if let Some(sh) = g.as_mut() {
                    sh.hover_x = None;
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as u16 as i16 as i32;
            crate::blog(&format!("dock: lbtn down x={x} hit={:?}", hit_test_sh(x)));
            if let Ok(mut g) = SHARED.lock() {
                if let Some(sh) = g.as_mut() {
                    match hit_test(sh, x) {
                        Some((Segment::Pinned, i)) => {
                            sh.drag = Some((x, i, false));
                            unsafe {
                                SetCapture(hwnd);
                            }
                        }
                        // Blank capsule area: drag the whole dock.
                        None => {
                            if begin_dock_move(sh, x) {
                                sh.hover_x = None;
                                unsafe {
                                    SetCapture(hwnd);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as u16 as i16 as i32;
            if let Ok(mut g) = SHARED.lock() {
                if let Some(sh) = g.as_mut() {
                    let drag = sh.drag.as_mut().map(|(sx, idx, m)| (*sx, *idx, *m));
                    if drag.is_none() {
                        // Whole-dock move in progress: follow the cursor on both
                        // axes while dragging. Only the horizontal choice survives
                        // the release — dock_rect re-anchors the strip to the
                        // work-area bottom band.
                        if let Ok(mut mv) = DOCK_MOVE.lock() {
                            if let Some(mut st) = *mv {
                                extern "system" {
                                    fn GetTickCount() -> u32;
                                }
                                let now_ms = unsafe { GetTickCount() };
                                if now_ms.wrapping_sub(st.last_move_ms) >= 12 {
                                    st.last_move_ms = now_ms;
                                    let mut my = Point { x: 0, y: 0 };
                                    unsafe {
                                        GetCursorPos(&mut my);
                                    }
                                    let env = drag_envelope();
                                    // Both axes from the screen cursor delta
                                    // against the screen origin captured at press.
                                    // X used to be driven from the window-relative
                                    // `x`, which is measured against the window
                                    // *while it moves* — that feedback, plus the
                                    // 12 ms throttle and re-baselining only
                                    // `start_win_x`, made the strip jitter
                                    // horizontally under the cursor.
                                    let nx = clamp_into_env(
                                        st.start_win_x + (my.x - st.start_mouse_x),
                                        env.left,
                                        env.right,
                                        sh.width,
                                    );
                                    let ny = clamp_into_env(
                                        st.start_win_y + (my.y - st.start_mouse_y),
                                        env.top,
                                        env.bottom,
                                        sh.height,
                                    );
                                    unsafe {
                                        SetWindowPos(
                                            sh.hwnd,
                                            0,
                                            nx,
                                            ny,
                                            sh.width,
                                            sh.height,
                                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                        );
                                    }
                                    *mv = Some(st);
                                }
                            }
                        }
                    }
                    if let Some((sx, idx, moved)) = drag {
                        let y = ((lp >> 16) & 0xFFFF) as u16 as i16 as i32;
                        // Pulling a pin *out of the strip* means "move the dock",
                        // not "reorder" — reordering only happens sideways. It is
                        // also the only draggable affordance anyone finds by
                        // accident: the capsule's blank ring is ~16px wide.
                        let cap_top =
                            sh.height - dpix(CAP_H, sh.scale) - dpix(CAP_MARGIN, sh.scale);
                        if !moved && y < cap_top - dpix(6, sh.scale) && begin_dock_move(sh, x) {
                            sh.drag = None;
                            return 0;
                        }
                        let moved = moved || (x - sx).abs() > 6;
                        if moved {
                            let cell = pin_cell(sh);
                            let (p0, _) = pinned_span(sh);
                            let target = (((x - p0).max(0) / cell) as usize)
                                .min(sh.items.len().saturating_sub(1));
                            if target != idx {
                                let item = sh.items.remove(idx);
                                sh.items.insert(target, item);
                                sh.drag = Some((sx, target, true));
                            } else {
                                sh.drag = Some((sx, idx, true));
                            }
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lp & 0xFFFF) as u16 as i16 as i32;
            crate::blog(&format!("dock: lbtn up x={x} hit={:?}", hit_test_sh(x)));
            unsafe {
                ReleaseCapture();
            }
            // End whole-dock drag: snap to nearest third and persist.
            if let Ok(mut mv) = DOCK_MOVE.lock() {
                if mv.take().is_some() {
                    if let Ok(mut g) = SHARED.lock() {
                        if let Some(sh) = g.as_mut() {
                            let mut wr = Rect::default();
                            if unsafe { GetWindowRect(sh.hwnd, &mut wr) } != 0 {
                                // The display the dock landed on becomes its anchor;
                                // that display's work area drives the snap thresholds.
                                let mut anchor = crate::platform::monitors::from_point(
                                    (wr.left + wr.right) / 2,
                                    (wr.top + wr.bottom) / 2,
                                )
                                .unwrap_or_else(crate::platform::monitors::primary);
                                // -1 = "follow where the user dropped it". A
                                // pinned display (settings picker) wins, so the
                                // dock snaps back to its own screen.
                                let pinned = crate::dock::load().settings.monitor;
                                if pinned >= 0 && pinned as usize != anchor.index {
                                    anchor = crate::platform::monitors::at(pinned);
                                }
                                sh.monitor = anchor.index as i32;
                                sh.scale = anchor.scale();
                                let wa = Rect {
                                    left: anchor.work_x,
                                    top: anchor.work_y,
                                    right: anchor.work_x + anchor.work_width,
                                    bottom: anchor.work_y + anchor.work_height,
                                };
                                let span = wa.right - wa.left;
                                let cx = (wr.left + wr.right) / 2;
                                let center = wa.left + span / 2;
                                let new_align: &str;
                                let mut custom_x = -1i32;
                                if (cx - center).abs() <= dpix(90, sh.scale) {
                                    new_align = "center";
                                } else if cx < wa.left + dpix(140, sh.scale) {
                                    new_align = "left";
                                } else if cx > wa.right - dpix(140, sh.scale) {
                                    new_align = "right";
                                } else {
                                    new_align = "custom";
                                    custom_x =
                                        wr.left.clamp(wa.left, (wa.right - sh.width).max(wa.left));
                                }
                                if let Err(e) =
                                    crate::dock::save_align_x(&new_align, custom_x, sh.monitor)
                                {
                                    crate::blog(&format!("dock: save_align failed: {e}"));
                                }
                                let mut st = crate::dock::load().settings;
                                st.align = new_align.to_string();
                                st.custom_x = custom_x;
                                st.monitor = sh.monitor;
                                // Different display can mean different DPI, so the
                                // whole layout is recomputed in the new px space.
                                apply_layout(sh, &st, sh.scale);
                                dock_reposition(sh);
                                crate::blog(&format!(
                                    "dock: drag ended, align={new_align} x={custom_x} monitor={} scale={:.2}",
                                    sh.monitor, sh.scale
                                ));
                            }
                        }
                    }
                    return 0;
                }
            }
            if let Ok(mut g) = SHARED.lock() {
                if let Some(sh) = g.as_mut() {
                    if let Some((_, _, moved)) = sh.drag.take() {
                        if moved {
                            let order: Vec<(String, String)> = sh
                                .items
                                .iter()
                                .map(|i| (i.name.clone(), i.path.clone()))
                                .collect();
                            let _ = crate::dock::reorder_items(&order);
                            return 0;
                        }
                    }
                    if let Some((Segment::Start, _)) = hit_test(sh, x) {
                        dock_preview_hide();
                        sh.preview_run = None;
                        sh.preview_pin = None;
                        sh.hover_dwell = None;
                        crate::platform::toggle_start_menu();
                        return 0;
                    }
                    if let Some((Segment::System, _)) = hit_test(sh, x) {
                        // Match the shell clock: notifications / calendar, not
                        // the Settings date page.
                        send_win_key(0x4E);
                        return 0;
                    }
                    if let Some((Segment::Tray, i)) = hit_test(sh, x) {
                        // Same order the block paints: chevron, input method,
                        // network, volume.
                        match i {
                            0 => {
                                // Opening the area is reading it.
                                sh.tray_flash = None;
                                // Our own panel, not the shell's light-acrylic
                                // popup in the corner of the screen. Reading the
                                // hidden list costs one trip through the shell
                                // flyout, so only take it when the cache is old.
                                let (ax, ay) = tray_key_anchor(sh, 0);
                                crate::tray_watch::refresh_if_stale(std::time::Duration::from_secs(120));
                                crate::platform::open_flyout("tray", ax, ay);
                            }
                            1 => send_win_key(0x20),
                            2 => {
                                // Our own panel, not the shell's. `ms-availablenetworks:`
                                // only ever listed Wi-Fi access points — on a cabled box
                                // the click looked broken because the flyout showed a
                                // Wi-Fi page while the glyph said "cabled" — and it
                                // dropped a Windows flyout in the middle of our glass.
                                let (ax, ay) = tray_key_anchor(sh, 2);
                                crate::platform::open_flyout("net", ax, ay);
                            }
                            _ => {
                                // The mixer, not a mute toggle: a click on the
                                // speaker asks "what is making noise", and the
                                // panel has the master mute inside it. Same
                                // entry point as EarTrumpet's tray click.
                                let (ax, ay) = tray_key_anchor(sh, 3);
                                crate::platform::open_flyout("mixer", ax, ay);
                            }
                        }
                        return 0;
                    }
                    if let Some((Segment::Media, i)) = hit_test(sh, x) {
                        // 0 prev / 1 toggle / 2 next, straight from hit_test.
                        let cmd = ["prev", "toggle", "next"][i.min(2)];
                        if let Err(e) = crate::platform::media_command(cmd) {
                            crate::blog(&format!("dock: media {cmd} failed: {e}"));
                        }
                        // Re-probe now: waiting for the pump's next round makes a
                        // track change look like a lost click.
                        refresh_media_text(sh, true);
                        return 0;
                    }
                    if let Some((Segment::Pinned, i)) = hit_test(sh, x) {
                        if let Some(item) = sh.items.get(i) {
                            // The launchpad is topmost; leaving it open would
                            // cover the app that was just launched.
                            crate::platform::hide_start_menu();
                            dock_preview_hide();
                            sh.preview_run = None;
                            sh.preview_pin = None;
                            sh.hover_dwell = None;
                            crate::blog(&format!("dock: click pinned {i} -> {}", item.path));
                            shell_open(&item.path);
                        }
                    } else if let Some((Segment::Running, i)) = hit_test(sh, x) {
                        if let Some(r) = sh.running.get(i) {
                            crate::platform::hide_start_menu();
                            dock_preview_hide();
                            sh.preview_run = None;
                            sh.preview_pin = None;
                            sh.hover_dwell = None;
                            crate::blog(&format!(
                                "dock: click running {i} hwnd={} last={:?}",
                                r.hwnd, sh.last_clicked
                            ));
                            if sh.last_clicked == Some(r.hwnd) {
                                extern "system" {
                                    fn ShowWindowAsync(hwnd: HWND, cmd: i32) -> i32;
                                }
                                const SW_MINIMIZE: i32 = 6;
                                unsafe {
                                    ShowWindowAsync(r.hwnd, SW_MINIMIZE);
                                }
                                crate::blog("dock: running click -> minimize");
                                sh.last_clicked = None;
                            } else {
                                match crate::dock::focus_window(r.hwnd) {
                                    Ok(()) => crate::blog("dock: running click -> focus ok"),
                                    Err(e) => {
                                        crate::blog(&format!("dock: running focus failed: {e}"))
                                    }
                                }
                                sh.last_clicked = Some(r.hwnd);
                            }
                        }
                    }
                }
            }
            0
        }
        WM_RBUTTONUP => {
            let x = (lp & 0xFFFF) as u16 as i16 as i32;
            show_context_menu(hwnd, x, (lp >> 16) as u16 as i16 as i32);
            0
        }
        WM_MOUSEWHEEL => {
            // Wheel over the volume key nudges the level. Windows only routes
            // this to an unfocused window when "scroll inactive windows" is on,
            // so treat it as a bonus on top of the click action, never as the
            // only way to change the volume. lParam is in screen coordinates.
            let delta = ((wp >> 16) & 0xFFFF) as u16 as i16 as i32;
            let mut pt = Point {
                x: (lp & 0xFFFF) as u16 as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as u16 as i16 as i32,
            };
            let on_volume = {
                let mut hit = false;
                if let Ok(g) = SHARED.lock() {
                    if let Some(sh) = g.as_ref() {
                        if sh.hwnd != 0 && ScreenToClient(sh.hwnd, &mut pt) != 0 {
                            // Volume is the last key in the block.
                            hit = matches!(hit_test(sh, pt.x), Some((Segment::Tray, 3)));
                        }
                    }
                }
                hit
            };
            if on_volume {
                // 2 points per notch matches the shell's own 2% step.
                crate::platform::tray_probe::nudge_volume(if delta > 0 { 2 } else { -2 });
                let fresh = crate::platform::tray_probe::volume();
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        if fresh != sh.tray_vol {
                            sh.tray_vol = fresh;
                            sh.tray_rev += 1;
                        }
                        sh.vol_probe_at = None;
                    }
                }
            }
            0
        }
        WM_NCHITTEST => HTCLIENT,
        WM_APP_RELOAD => {
            // Flag only: several posts (a slider drag fires one per tick) used
            // to run a full reload each inside the message drain. The frame
            // loop consumes the flag once, after the queue is empty.
            RELOAD_DIRTY.store(true, Ordering::SeqCst);
            0
        }
        WM_APP_MENU => {
            handle_menu_command(wp as u32);
            0
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            // Geometry changed under us — re-derive the anchor display, its DPI
            // and the capsule layout. Safe to lock SHARED here: the frame loop
            // pumps messages outside its own lock.
            crate::platform::monitors::invalidate();
            dock_refresh_from_config();
            0
        }
        WM_DROPFILES => {
            // A file dropped on the capsule pins it. Explorer's drag hands the
            // HDROP to any WS_EX_ACCEPTFILES window, so no OLE drop target of
            // our own is needed.
            let files = take_dropped_files(wp as isize);
            if !files.is_empty() {
                crate::blog(&format!("dock: drop n={}", files.len()));
                if crate::dock::add_items(&files).is_ok() {
                    dock_reload_config();
                }
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// File list of an HDROP as absolute paths, then release the handle (OLE owns
/// nothing once we've been handed it). `idx == !0` asks for the count.
fn take_dropped_files(hdrop: isize) -> Vec<String> {
    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(h: isize, idx: u32, buf: *mut u16, max: u32) -> u32;
        fn DragFinish(h: isize);
    }
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0) };
    let mut out = Vec::new();
    for i in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0) } as usize;
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len + 1];
        let got = unsafe { DragQueryFileW(hdrop, i, buf.as_mut_ptr(), (len + 1) as u32) } as usize;
        if got == 0 || got > len {
            continue;
        }
        buf.truncate(got);
        out.push(String::from_utf16_lossy(&buf));
    }
    unsafe {
        let _ = DragFinish(hdrop);
    }
    out
}

extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex: u32,
        cls: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: isize,
        instance: isize,
        param: *mut std::ffi::c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize;
    fn PeekMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> BOOL;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, w: i32, h: i32, flags: u32) -> BOOL;
    fn LoadCursorW(instance: isize, name: u16) -> isize;
    fn GetCursorPos(pt: *mut Point) -> BOOL;
    fn GetLastError() -> u32;
    fn ScreenToClient(hwnd: HWND, pt: *mut Point) -> BOOL;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> BOOL;

    fn ShellExecuteW(
        hwnd: HWND,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// Context menus (right-click) — drawn by the flyout glass, like the panels.
// `TrackPopupMenu` dropped an OS-grey rectangle onto a desktop we paint
// ourselves, and its modal loop ran on the dock's only thread: a menu orphaned
// by a fullscreen game used to freeze the bar.
// ---------------------------------------------------------------------------

/// A destructive row, judged by command rather than by wording so the labels
/// can be rephrased without the red following them.
fn menu_is_danger(id: u32) -> bool {
    matches!(id, MENU_RUN_KILL | MENU_RUN_BLOCK | MENU_SHUTDOWN)
}

fn menu_append(items: &mut Vec<crate::platform::MenuEntry>, flags: u32, id: u32, text: &str) {
    items.push(crate::platform::MenuEntry {
        id,
        label: text.to_string(),
        checked: flags & MF_CHECKED != 0,
        danger: menu_is_danger(id),
    });
}

const MF_STRING: u32 = 0x0;
const MF_SEPARATOR: u32 = 0x800;
const MF_CHECKED: u32 = 0x0010;

/// Show the context menu for a right-click at client (x, y).
fn show_context_menu(_hwnd: HWND, x: i32, _y: i32) {
    let (hit, secs_on, date_on, weather_on, media_on, auto_hide_on) = {
        let Ok(g) = SHARED.lock() else {
            return;
        };
        let sh = g.as_ref().unwrap();
        (
            hit_test(sh, x),
            sh.clock_seconds,
            sh.clock_date,
            sh.show_weather,
            sh.show_media,
            sh.auto_hide,
        )
    };
    let mut menu: Vec<crate::platform::MenuEntry> = Vec::new();
    match hit {
        Some((Segment::Start, _)) => {
            menu_append(&mut menu, MF_STRING, MENU_TASKMGR, "任务管理器");
            menu_append(&mut menu, MF_STRING, MENU_DEVMGMT, "设备管理器");
            menu_append(&mut menu, MF_STRING, MENU_DISKMGMT, "磁盘管理");
            menu_append(&mut menu, MF_STRING, MENU_EXPLORER, "文件资源管理器");
            menu_append(&mut menu, MF_SEPARATOR, 0, "");
            menu_append(&mut menu, MF_STRING, MENU_RUN_DIALOG, "运行…");
            menu_append(&mut menu, MF_STRING, MENU_SETTINGS, "设置");
            menu_append(
                &mut menu,
                if auto_hide_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_DOCK_AUTOHIDE,
                "被窗口占用时自动收起",
            );
            menu_append(&mut menu, MF_SEPARATOR, 0, "");
            menu_append(&mut menu, MF_STRING, MENU_LOCK, "锁定");
            menu_append(&mut menu, MF_STRING, MENU_REBOOT, "重启");
            menu_append(&mut menu, MF_STRING, MENU_SHUTDOWN, "关机");
        }
        Some((Segment::Pinned, i)) => {
            menu_append(&mut menu, MF_STRING, MENU_PIN_REVEAL, "打开文件位置");
            menu_append(&mut menu, MF_STRING, MENU_PIN_REMOVE, "从 Dock 移除");
            if let Ok(mut g) = MENU_CTX.lock() {
                *g = Some((Segment::Pinned, i));
            }
        }
        Some((Segment::Running, i)) => {
            menu_append(&mut menu, MF_STRING, MENU_RUN_PIN, "固定到 Dock");
            menu_append(&mut menu, MF_STRING, MENU_RUN_CLOSE, "关闭窗口");
            menu_append(&mut menu, MF_STRING, MENU_RUN_KILL, "结束任务");
            menu_append(&mut menu, MF_STRING, MENU_RUN_BLOCK, "屏蔽此应用");
            if let Ok(mut g) = MENU_CTX.lock() {
                *g = Some((Segment::Running, i));
            }
        }
        Some((Segment::System, _)) => {
            menu_append(
                &mut menu,
                if secs_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_SYS_SECONDS,
                "显示秒",
            );
            menu_append(
                &mut menu,
                if date_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_SYS_DATE,
                "显示日期",
            );
            menu_append(
                &mut menu,
                if weather_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_SYS_WEATHER,
                "显示天气",
            );
            menu_append(
                &mut menu,
                if media_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_SYS_MEDIA,
                "显示媒体控制",
            );
            menu_append(&mut menu, MF_SEPARATOR, 0, "");
            menu_append(&mut menu, MF_STRING, MENU_SYS_TIMEDATE, "时间和日期设置…");
            menu_append(&mut menu, MF_STRING, MENU_SYS_HIDE, "隐藏时钟");
        }
        // The transport block has no per-key menu: right-clicking it is a
        // mistake, and the only useful action is the same show/hide toggle.
        Some((Segment::Media, _)) => {
            menu_append(
                &mut menu,
                if media_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_SYS_MEDIA,
                "显示媒体控制",
            );
            menu_append(&mut menu, MF_SEPARATOR, 0, "");
            menu_append(&mut menu, MF_STRING, MENU_BLANK_SETTINGS, "打开设置…");
        }
        Some((Segment::Tray, i)) => {
            // Key order: 0 chevron, 1 input method, 2 network, 3 volume.
            match i {
                2 => menu_append(&mut menu, MF_STRING, MENU_NET_SETTINGS, "网络和 Internet 设置…"),
                3 => menu_append(&mut menu, MF_STRING, MENU_SOUND_SETTINGS, "声音设置…"),
                _ => {}
            }
            menu_append(&mut menu, MF_STRING, MENU_WIN_TASKBAR_SETTINGS, "任务栏设置…");
        }
        None => {
            menu_append(
                &mut menu,
                if auto_hide_on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                MENU_DOCK_AUTOHIDE,
                "被窗口占用时自动收起",
            );
            menu_append(&mut menu, MF_SEPARATOR, 0, "");
            menu_append(&mut menu, MF_STRING, MENU_BLANK_SETTINGS, "打开设置…");
        }
    }
    let cursor = {
        let mut p = Point { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut p);
        }
        p
    };
    let json = serde_json::to_string(&menu).unwrap_or_default();
    crate::blog(&format!(
        "dock: context menu {} rows @({},{})",
        menu.len(),
        cursor.x,
        cursor.y
    ));
    crate::platform::open_menu("dock", &json, cursor.x, cursor.y);
}

/// The glass menu reports its row on a Tauri IPC thread. Everything below
/// `handle_menu_command` touches `SHARED`, which belongs to the dock's own
/// thread, so post the id instead of running it here.
pub fn menu_pick(id: u32) {
    let h = DOCK_HWND.load(Ordering::SeqCst);
    if h == 0 {
        crate::blog("menu pick: no dock window to answer");
        return;
    }
    unsafe {
        PostMessageW(h, WM_APP_MENU, id as WPARAM, 0);
    }
}

/// Send a Win+<key> chord without changing the dock's focus. Win+N is the
/// shell notification/calendar flyout; Win+Space cycles the input method.
fn send_win_key(vk: u8) {
    extern "system" {
        fn keybd_event(bvk: u8, scan: u8, flags: u32, extra: usize);
    }
    const KEYEVENTF_KEYUP: u32 = 2;
    const VK_LWIN: u8 = 0x5B;
    unsafe {
        keybd_event(VK_LWIN, 0, 0, 0);
        keybd_event(vk, 0, 0, 0);
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// Open the real Windows hidden-icons flyout and park it above the dock.
///
/// Win11's tray is XAML: its overflow window only materialises after the
/// taskbar's content bridge is shown and the chevron is invoked through UIA.
/// PowerShell is used as a small UIA helper on a worker thread, so a slow
/// accessibility call can never stall the dock's message loop. The bridge is
/// restored to its previous visibility as soon as the flyout exists.
/// The screen point a tray key's flyout anchors to: the key's centre x and the
/// dock's top edge, so the panel opens above the glyph that was clicked. The
/// first build centred it on the whole bar, and on a wide dock it drifted away
/// from the key and read as a stray panel.
fn tray_key_anchor(sh: &SharedDock, key: i32) -> (i32, i32) {
    let (x, y, _w, _h) = dock_rect(sh);
    let cx = match tray_span(sh) {
        Some((t0, _)) => x + t0 + dpix(TRAY_KEY_W * key + TRAY_KEY_W / 2, sh.scale),
        None => x,
    };
    (cx, y)
}

/// Launch through the shell on a worker thread.
///
/// `ShellExecuteW` can block for seconds (or forever) while Explorer/Settings
/// is unhealthy — and this is called from the dock's UI thread on every click.
/// A click on the clock used to freeze the whole bar until Windows declared
/// the process unresponsive. The shell call does not need the UI thread.
fn shell_open(what: &str) {
    let what = what.to_owned();
    std::thread::spawn(move || {
        let w = wide(&what);
        let verb = wide("open");
        unsafe {
            ShellExecuteW(
                0,
                verb.as_ptr(),
                w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
        }
    });
}

/// hit_test wrapper usable before SHARED is locked.
fn hit_test_sh(x: i32) -> Option<(Segment, usize)> {
    let Ok(g) = SHARED.lock() else {
        return None;
    };
    let sh = g.as_ref().unwrap();
    hit_test(sh, x)
}

/// Execute a context-menu command.
fn handle_menu_command(id: u32) {
    let ctx = MENU_CTX.lock().ok().and_then(|g| *g);
    match id {
        MENU_PIN_REMOVE => {
            if let Some((Segment::Pinned, i)) = ctx {
                let _ = crate::dock::remove_item(i);
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        if i < sh.items.len() {
                            sh.items.remove(i);
                        }
                    }
                }
            }
        }
        MENU_RUN_CLOSE => {
            if let Some((Segment::Running, i)) = ctx {
                if let Ok(g) = SHARED.lock() {
                    if let Some(sh) = g.as_ref() {
                        if let Some(r) = sh.running.get(i) {
                            let _ = crate::dock::close_window(r.hwnd);
                        }
                    }
                }
            }
        }
        MENU_RUN_KILL => {
            if let Some((Segment::Running, i)) = ctx {
                if let Ok(g) = SHARED.lock() {
                    if let Some(sh) = g.as_ref() {
                        if let Some(r) = sh.running.get(i) {
                            let _ = crate::dock::terminate_window(r.hwnd);
                        }
                    }
                }
            }
        }
        MENU_RUN_BLOCK => {
            if let Some((Segment::Running, i)) = ctx {
                let exe = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.running.get(i))
                        .map(|r| r.exe.clone())
                };
                if let Some(exe) = exe {
                    let _ = crate::dock::block_app(&exe);
                    if let Ok(mut g) = SHARED.lock() {
                        if let Some(sh) = g.as_mut() {
                            sh.running.retain(|r| r.exe != exe);
                        }
                    }
                }
            }
        }
        MENU_BLANK_SETTINGS | MENU_SETTINGS => {
            crate::platform::open_settings_panel();
        }
        MENU_TASKMGR => shell_open("taskmgr"),
        MENU_DEVMGMT => shell_open("devmgmt.msc"),
        MENU_DISKMGMT => shell_open("diskmgmt.msc"),
        MENU_EXPLORER => shell_open("explorer"),
        MENU_RUN_DIALOG => shell_open("::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
        MENU_SHUTDOWN => {
            let _ = std::process::Command::new("shutdown")
                .args(["/s", "/t", "0"])
                .spawn();
        }
        MENU_REBOOT => {
            let _ = std::process::Command::new("shutdown")
                .args(["/r", "/t", "0"])
                .spawn();
        }
        MENU_LOCK => {
            extern "system" {
                fn LockWorkStation() -> BOOL;
            }
            unsafe {
                LockWorkStation();
            }
        }
        MENU_PIN_REVEAL => {
            if let Some((Segment::Pinned, i)) = ctx {
                let path = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.items.get(i))
                        .map(|it| it.path.clone())
                };
                if let Some(path) = path {
                    let _ = crate::shell_ops::reveal_in_explorer(&path);
                }
            }
        }
        MENU_RUN_PIN => {
            if let Some((Segment::Running, i)) = ctx {
                let exe = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.running.get(i))
                        .map(|r| r.exe.clone())
                };
                if let Some(exe) = exe {
                    if crate::dock::add_items(&[exe]).is_ok() {
                        dock_reload_config();
                    }
                }
            }
        }
        MENU_SYS_SECONDS | MENU_SYS_DATE => {
            // Read the flags back from disk rather than trusting what the menu
            // showed — a panel save could have landed in between.
            let st = crate::dock::load().settings;
            let seconds = (id == MENU_SYS_SECONDS).then_some(!st.clock_seconds);
            let date = (id == MENU_SYS_DATE).then_some(!st.clock_date);
            if crate::dock::set_clock_flags(None, seconds, date, None, None).is_ok() {
                dock_reload_config();
            }
        }
        MENU_SYS_WEATHER => {
            let on = !crate::dock::load().settings.show_weather;
            if crate::dock::set_clock_flags(None, None, None, Some(on), None).is_ok() {
                dock_reload_config();
            }
        }
        MENU_SYS_MEDIA => {
            let on = !crate::dock::load().settings.show_media;
            if crate::dock::set_clock_flags(None, None, None, None, Some(on)).is_ok() {
                dock_reload_config();
            }
        }
        MENU_SYS_HIDE => {
            if crate::dock::set_clock_flags(Some(false), None, None, None, None).is_ok() {
                dock_reload_config();
            }
        }
        MENU_SYS_TIMEDATE => shell_open("ms-settings:datetime"),
        MENU_WIN_TASKBAR_SETTINGS => shell_open("ms-settings:taskbar"),
        MENU_NET_SETTINGS => shell_open("ms-settings:network"),
        MENU_SOUND_SETTINGS => shell_open("ms-settings:sound"),
        MENU_DOCK_AUTOHIDE => {
            let on = !crate::dock::load().settings.auto_hide;
            if crate::dock::set_auto_hide(on).is_ok() {
                dock_reload_config();
            }
        }
        _ => {}
    }
}

// Lifecycle
// ---------------------------------------------------------------------------

fn dock_thread(on: bool) {
    CLOSE_REQUESTED.store(false, Ordering::SeqCst);
    if !on {
        // Ask any existing window to close.
        let cls = wide(CLASS_NAME);
        extern "system" {
            fn FindWindowW(cls: *const u16, title: *const u16) -> HWND;
        }
        let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        THREAD_ALIVE.store(false, Ordering::SeqCst);
        return;
    }

    let items = load_native_items();
    let running = load_running_native();
    let cfg = crate::dock::load();
    let st = cfg.settings.clone();
    let scale = dock_scale(0);
    let icon_size = dpix(st.icon_size, scale);
    let spacing = dpix(st.icon_spacing, scale);
    let sys_w = sys_col_w(scale, st.clock_seconds, st.clock_date, battery_now().is_some());
    let width = compute_width(
        icon_size,
        spacing,
        items.len(),
        running.len(),
        scale,
        sys_block_w(scale, st.show_clock, st.show_weather, sys_w),
        st.show_media,
    );
    let height = dpix(DOCK_H, scale);
    let wa = work_area_of(0);
    // Display bottom, not work-area bottom: the tuck offset has to clear the
    // system bar when the user keeps it visible.
    let mon = crate::platform::monitors::at(st.monitor);
    let mon_bottom = mon.y + mon.height;
    let x = align_x(&st.align, &wa, width, st.custom_x);
    let y = wa.bottom - height - dpix(4, scale) - dpix(st.y_offset, scale);

    {
        let mut g = SHARED.lock().unwrap();
        *g = Some(SharedDock {
            items,
            running,
            pinned_flash: Vec::new(),
            tray_flash: None,
            custom_x: st.custom_x,
            icon_size,
            spacing,
            radius: dpix(st.corner_radius, scale),
            align: st.align.clone(),
            y_off: dpix(st.y_offset, scale),
            scale,
            monitor: st.monitor,
            hover_x: None,
            width,
            height,
            win_top: y,
            hwnd: 0,
            run_hover: None,
            preview_run: None,
            preview_pin: None,
            pin_dwell: None,
            swell_x: 0.0,
            swell_amp: 0.0,
            fg_hwnd: 0,
            drag: None,
            hover_dwell: None,
            last_clicked: None,
            show_clock: st.show_clock,
            clock_seconds: st.clock_seconds,
            clock_date: st.clock_date,
            clock_mask: None,
            date_mask: None,
            battery: None,
            sys_w,
            tray_ime: String::new(),
            tray_ime_mask: None,
            tray_net: crate::platform::tray_probe::NetKind::Offline,
            tray_vol: None,
            net_probe_at: None,
            vol_probe_at: None,
            tray_rev: 0,
            clock_rev: 0,
            clock_key: String::new(),
            date_key: String::new(),
            weather_key: None,
            date_wd_mask: None,
            wa,
            mon_bottom,
            last_stamp: None,
            tip_slot: None,
            tip_at: None,
            show_weather: st.show_weather,
            weather: None,
            weather_temp_mask: None,
            weather_cond_mask: None,
            show_media: st.show_media,
            media_label: None,
            media_mask: None,
            media_probe_at: None,
            auto_hide: st.auto_hide,
            occluded: false,
            reveal_held: false,
            left_at: None,
            slide: 0,
            slide_target: 0,
            slide_applied: 0,
            paint: PaintSurface::default(),
        });
    }
    AUTOHIDE_ARMED.store(st.auto_hide, Ordering::SeqCst);
    // Prime the system area so the very first frame already shows a clock
    // instead of an empty capsule end for up to a second.
    if let Ok(mut g) = SHARED.lock() {
        if let Some(sh) = g.as_mut() {
            refresh_clock_text(sh);
            refresh_media_text(sh, true);
        }
    }

    unsafe {
        let h_instance = get_module_handle_wptr();
        let cls = wide(CLASS_NAME);
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfn_wnd_proc: Some(dock_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: 0,
            h_cursor: LoadCursorW(0, IDC_ARROW),
            h_brush_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls.as_ptr(),
            h_icon_sm: 0,
        };
        let cls_atom = RegisterClassExW(&wc);
        if cls_atom == 0 {
            crate::blog(&format!(
                "native dock: RegisterClassExW failed err={}",
                GetLastError()
            ));
        }
        let title = wide("NexDesk Dock");
        let hwnd = CreateWindowExW(
            (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_ACCEPTFILES) as u32,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            0,
            0,
            h_instance,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            let err = GetLastError();
            let mut msg = [0u16; 256];
            #[link(name = "kernel32")]
            extern "system" {
                fn FormatMessageW(
                    flags: u32,
                    src: *const std::ffi::c_void,
                    id: u32,
                    lang: u32,
                    buf: *mut u16,
                    size: u32,
                    args: *const std::ffi::c_void,
                ) -> u32;
            }
            FormatMessageW(
                0x1000,
                std::ptr::null(),
                err,
                0,
                msg.as_mut_ptr(),
                256,
                std::ptr::null(),
            );
            crate::blog(&format!(
                "native dock: CreateWindowExW FAILED err={err} {} w={width} h={height} x={x} y={y}",
                String::from_utf16_lossy(&msg).trim_end()
            ));
            THREAD_ALIVE.store(false, Ordering::SeqCst);
            return;
        }
        crate::blog(&format!("native dock: hwnd={hwnd}"));
        DOCK_HWND.store(hwnd, Ordering::SeqCst);
        // Out-of-context WinEvent hooks are delivered to this thread's queue,
        // so install them here, where the pump runs.
        wevent_install();
        if let Ok(mut g) = SHARED.lock() {
            if let Some(sh) = g.as_mut() {
                sh.hwnd = hwnd;
                sh.win_top = y;
                // Now that the window exists, resolve the anchor display
                // properly instead of falling back to the persisted index.
                refresh_display(sh);
            }
        }
        SetWindowPos(
            hwnd,
            0,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        ShowWindow(hwnd, 1);

        // ULW windows don't render via WM_PAINT: pump messages and composite
        // a frame on a fixed cadence (same model as the rain overlay).
        let mut frame_last = std::time::Instant::now();
        // Safety net for the change-driven painting below: a layered window's
        // contents live in the DWM, but a driver reset or a lost surface should
        // never leave a blank strip up until the next hover. One forced frame
        // every 30 s costs nothing and makes that self-healing.
        let mut force_last = std::time::Instant::now();
        // The dock surface is software-rasterized at 2x. Hovering used to
        // repaint it at 60fps even after the swell had settled, which kept a
        // core busy while the pointer merely rested on an icon. 30fps is
        // indistinguishable for the eased swell and halves the CPU cost.
        let frame_dt = std::time::Duration::from_millis(33);
        let mut run_last = std::time::Instant::now();
        let run_dt = std::time::Duration::from_millis(4000);
        let run_min = std::time::Duration::from_millis(120);
        let mut next_clock = std::time::Instant::now();
        loop {
            let mut msg = Msg {
                hwnd: 0,
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                pt: Point { x: 0, y: 0 },
            };
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if CLOSE_REQUESTED.load(Ordering::SeqCst) {
                // The popup windows are pumped by this loop — a visible one
                // left behind when the thread returns would freeze on screen.
                dock_preview_hide();
                tip_hide();
                break;
            }
            if RELOAD_DIRTY.swap(false, Ordering::SeqCst) {
                dock_reload_config();
            }
            // Hover preview popup (dwell -> DWM thumbnail popup). NOTE:
            // everything called from inside this SHARED lock must NOT
            // re-lock SHARED — same-thread re-entry deadlocks the dock
            // thread and, via lock starvation, the whole app.
            if let Ok(mut g) = SHARED.lock() {
                if let Some(sh) = g.as_mut() {
                    // Whole-dock drag in progress: no hover swell, no preview.
                    if DOCK_MOVE.lock().map(|m| m.is_some()).unwrap_or(false) {
                        sh.hover_x = None;
                        sh.run_hover = None;
                        sh.pin_dwell = None;
                        if sh.preview_pin.take().is_some() {
                            tip_hide();
                        }
                        if sh.preview_run.take().is_some() {
                            dock_preview_hide();
                        }
                    }
                    // Poll the real cursor every frame instead of tracking
                    // WM_MOUSEMOVE: the dock re-centers itself whenever the
                    // running set changes, and a window sliding out from
                    // under a stationary pointer never generates a leave
                    // message — hover state used to stick forever.
                    let mut cur = Point { x: 0, y: 0 };
                    let mut screen_cur = Point { x: 0, y: 0 };
                    let mut in_capsule = false;
                    if sh.hwnd != 0 && GetCursorPos(&mut cur) != 0 {
                        // Screen-absolute copy: `ScreenToClient` rewrites `cur`
                        // in place, and the tuck decision needs the real edge.
                        screen_cur = cur;
                        if ScreenToClient(sh.hwnd, &mut cur) != 0 {
                            in_capsule = cur.y >= sh.height - dpix(CAP_H + CAP_MARGIN, sh.scale)
                                && cur.y < sh.height - dpix(CAP_MARGIN, sh.scale);
                        }
                    }
                    sh.hover_x = if in_capsule { Some(cur.x) } else { None };
                    sh.run_hover = sh
                        .hover_x
                        .and_then(|hx| hit_test(sh, hx).map(|(seg, i)| (seg, i)))
                        .and_then(|(seg, i)| match seg {
                            Segment::Running => Some(i),
                            _ => None,
                        });
                    sh.fg_hwnd = GetForegroundWindow();
                    {
                        sh.pinned_flash.resize(sh.items.len(), None);
                        let now = std::time::Instant::now();
                        for slot in sh.pinned_flash.iter_mut() {
                            if slot.map(|until| until <= now).unwrap_or(false) {
                                *slot = None;
                            }
                        }
                        if sh.tray_flash.map(|until| until <= now).unwrap_or(false) {
                            sh.tray_flash = None;
                        }
                        route_tray_hits(sh, now);
                        // Reading the message is the end of the interruption.
                        if sh.fg_hwnd != 0 {
                            let mut fg_exe = String::new();
                            for r in sh.running.iter_mut() {
                                if r.hwnd == sh.fg_hwnd {
                                    r.flash_until = None;
                                    fg_exe = exe_name_of_path(&r.exe);
                                }
                            }
                            if !fg_exe.is_empty() {
                                for (i, it) in sh.items.iter().enumerate() {
                                    if exe_name_of_path(&it.path) == fg_exe {
                                        sh.pinned_flash[i] = None;
                                    }
                                }
                            }
                        }
                    }
                    // 自动收起: decide whether this band is ours right now and
                    // ease the strip toward that answer. Runs off the same
                    // already-polled cursor, so it costs no extra user32 reads
                    // beyond the four the occlusion probe needs.
                    {
                        let dragging = DOCK_MOVE.lock().map(|m| m.is_some()).unwrap_or(false);
                        // Cached copy: this runs on every frame (~20 Hz idle),
                        // and `work_area_of` is a MonitorFromWindow +
                        // GetMonitorInfoW pair each time.
                        let wa = sh.wa;
                        dock_autohide_tick(sh, screen_cur, &wa, dragging);
                    }
                    // Ease the swell toward its target (hover position and
                    // in/out strength) — frame-rate independent smoothing.
                    let target_x = sh.hover_x.unwrap_or(0) as f32;
                    let target_amp = if sh.hover_x.is_some() { 1.0 } else { 0.0 };
                    let k = 0.22f32;
                    sh.swell_x += (target_x - sh.swell_x) * k;
                    sh.swell_amp += (target_amp - sh.swell_amp) * k;
                    if sh.hover_x.is_none() && sh.swell_amp < 0.01 {
                        sh.swell_x = 0.0;
                        sh.swell_amp = 0.0;
                    }
                    // Hover preview: dwell on a running icon, then show a
                    // live DWM-thumbnail popup above the dock.
                    if let Some(i) = sh.run_hover {
                        // Same index, different window (list re-sorted after
                        // a click, or the window closed) -> the painted
                        // thumbnail is stale; drop it and re-dwell.
                        if sh.preview_run == Some(i) {
                            let live_hwnd = sh.running.get(i).map(|r| r.hwnd);
                            if live_hwnd
                                != Some(PREVIEW_SRC_HWND.load(Ordering::SeqCst))
                            {
                                dock_preview_hide();
                                sh.preview_run = None;
                                sh.hover_dwell = Some(std::time::Instant::now());
                            }
                        }
                        if sh.preview_run != Some(i) {
                            if sh.preview_run.take().is_some() {
                                dock_preview_hide();
                            }
                            match sh.hover_dwell {
                                Some(t)
                                    if t.elapsed()
                                        >= std::time::Duration::from_millis(PREVIEW_DWELL_MS) =>
                                {
                                    sh.hover_dwell = None;
                                    sh.preview_run = Some(i);
                                    crate::blog("dock preview: dwell fired");
                                    if let Some(run) = sh.running.get(i).cloned() {
                                        let mut rc = Rect::default();
                                        if GetWindowRect(sh.hwnd, &mut rc) != 0 {
                                            // Anchor on the REST position, not
                                            // the live rect: the strip slides
                                            // down by `slide_applied` while
                                            // tucked, and a preview placed off
                                            // a mid-tuck rect sank on top of
                                            // the dock (the "预览小窗错位").
                                            dock_preview_show(
                                                &run,
                                                rc.left + run_icon_center(sh, i),
                                                rc.top - sh.slide_applied,
                                                &sh.wa,
                                            );
                                        }
                                    }
                                }
                                Some(_) => {}
                                None => sh.hover_dwell = Some(std::time::Instant::now()),
                            }
                        }
                    } else if sh.preview_run.take().is_some() {
                        dock_preview_hide();
                        sh.hover_dwell = None;
                    }
                    // Pinned icon: dwell, then show just its name — a pinned
                    // app that isn't running has no window to thumbnail.
                    let pin_hover = sh
                        .hover_x
                        .filter(|_| sh.drag.is_none())
                        .and_then(|hx| hit_test(sh, hx))
                        .and_then(|(seg, i)| match seg {
                            Segment::Pinned => Some(i),
                            _ => None,
                        });
                    if let Some(i) = pin_hover {
                        if sh.preview_pin != Some(i) {
                            if sh.preview_pin.take().is_some() {
                                tip_hide();
                            }
                            match sh.pin_dwell {
                                Some(t)
                                    if t.elapsed()
                                        >= std::time::Duration::from_millis(TIP_DWELL_MS) =>
                                {
                                    sh.pin_dwell = None;
                                    if let Some(item) = sh.items.get(i).cloned() {
                                        sh.preview_pin = Some(i);
                                        // The tip window is shared with the
                                        // tray/clock tooltips — claim it here so
                                        // their "pointer left my slot" branch
                                        // does not tear this one down.
                                        sh.tip_slot = None;
                                        sh.tip_at = None;
                                        let mut rc = Rect::default();
                                        if GetWindowRect(sh.hwnd, &mut rc) != 0 {
                                            tip_show(
                                                &item.name,
                                                rc.left + pin_icon_center(sh, i),
                                                rc.top - sh.slide_applied,
                                                &sh.wa,
                                                sh.scale,
                                            );
                                        }
                                    }
                                }
                                Some(_) => {}
                                None => sh.pin_dwell = Some(std::time::Instant::now()),
                            }
                        }
                    } else if sh.preview_pin.take().is_some() {
                        tip_hide();
                        sh.pin_dwell = None;
                    }
                    // Tray / clock tooltips. Same dwell rule as the pinned
                    // labels, but keyed on the slot: sliding along the tray
                    // re-arms the timer instead of keeping the previous key's
                    // text, and the clock slot (id == TRAY_KEYS) spells out
                    // the full date the two-line block can only abbreviate.
                    let tip_want: Option<(u8, String, i32)> = match sh
                        .hover_x
                        .filter(|_| !crate::platform::flyout_showing())
                    {
                        Some(hx) => match hit_test(sh, hx) {
                            Some((Segment::Tray, i)) => {
                                let span = tray_span(sh);
                                let text = tray_tip_text(sh, i);
                                span.map(|(t0, t1)| {
                                    let cell = ((t1 - t0) / TRAY_KEYS).max(1);
                                    (i as u8, text, t0 + cell * i as i32 + cell / 2)
                                })
                            }
                            Some((Segment::System, _)) => {
                                let span = sys_span(sh);
                                let text = clock_tooltip();
                                span.map(|(s0, s1)| (TRAY_KEYS as u8, text, (s0 + s1) / 2))
                            }
                            _ => None,
                        },
                        None => None,
                    };
                    match tip_want {
                        Some((slot, text, cx)) => {
                            if sh.tip_slot != Some(slot) {
                                if sh.tip_slot.take().is_some() {
                                    tip_hide();
                                }
                                sh.tip_slot = Some(slot);
                                sh.tip_at = Some(std::time::Instant::now());
                            } else if sh
                                .tip_at
                                .map(|t| {
                                    t.elapsed() >= std::time::Duration::from_millis(TIP_DWELL_MS)
                                })
                                .unwrap_or(false)
                            {
                                // Fire once — clearing the timer keeps the tip
                                // up without rebuilding the window each frame.
                                sh.tip_at = None;
                                let mut rc = Rect::default();
                                if GetWindowRect(sh.hwnd, &mut rc) != 0 {
                                    tip_show(&text, rc.left + cx, rc.top, &sh.wa, sh.scale);
                                }
                            }
                        }
                        None => {
                            if sh.tip_slot.take().is_some() {
                                tip_hide();
                                sh.tip_at = None;
                            }
                        }
                    }
                }
            }
            // Running-window freshness: the WinEvent hook flags real changes,
            // so a launch/close/minimize shows up on the next frame instead of
            // after a fixed interval. The 4s tick is the safety net for
            // z-order moves no hooked event reports. Rate-limited because a
            // busy desktop (dragging windows, installers) would otherwise turn
            // this into a per-frame EnumWindows.
            let run_elapsed = run_last.elapsed();
            if run_elapsed >= run_min
                && (RUNNING_DIRTY.swap(false, Ordering::SeqCst) || run_elapsed >= run_dt)
            {
                run_last = std::time::Instant::now();
                let mut fresh = load_running_native();
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        let changed = sh.running.len() != fresh.len()
                            || sh
                                .running
                                .iter()
                                .zip(fresh.iter())
                                .any(|(a, b)| a.hwnd != b.hwnd);
                        // Attention by title, carried forward whether or not
                        // the window list moved. Used to live inside the
                        // `changed` branch, so a pure title change — the only
                        // thing an incoming message produces — was dropped
                        // along with the flash.
                        let now = std::time::Instant::now();
                        let mut title_moved = false;
                        for nr in fresh.iter_mut() {
                            if let Some(old_run) = sh.running.iter().find(|o| o.hwnd == nr.hwnd) {
                                if old_run.title != nr.title {
                                    title_moved = true;
                                    if title_asks_attention(&old_run.title, &nr.title) {
                                        nr.flash_until =
                                            Some(now + std::time::Duration::from_millis(6000));
                                    } else {
                                        nr.flash_until =
                                            old_run.flash_until.filter(|until| *until > now);
                                    }
                                } else {
                                    nr.flash_until =
                                        old_run.flash_until.filter(|until| *until > now);
                                }
                            }
                        }
                        if changed || title_moved {
                            sh.running = fresh;
                        }
                        if changed {
                            sh.width = compute_width(
                                sh.icon_size,
                                sh.spacing,
                                sh.items.len(),
                                sh.running.len(),
                                sh.scale,
                                sys_block_w(sh.scale, sh.show_clock, sh.show_weather, sh.sys_w),
                                sh.show_media,
                            );
                            dock_reposition(sh);
                        }
                    }
                }
            }
            // Clock / battery: one second between probes, and the paint path
            // never calls GetLocalTime or GetSystemPowerStatus itself. Idle
            // repaint already runs at 4Hz, so a minute flip shows up at once.
            if std::time::Instant::now() >= next_clock {
                next_clock = std::time::Instant::now() + std::time::Duration::from_millis(1000);
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        refresh_clock_text(sh);
                        // Throttles itself to one EnumWindows per two seconds.
                        refresh_media_text(sh, false);
                    }
                }
            }
            // Frame-rate governor: 30fps only while something actually
            // animates. A pointer merely resting on an icon keeps
            // `swell_amp` at 1.0 forever, so testing "swell is non-zero"
            // repainted the whole 2x surface at 30fps for no visual change.
            // Test whether the smoothed value is still moving instead.
            let now = std::time::Instant::now();
            let busy = DOCK_MOVE.lock().map(|m| m.is_some()).unwrap_or(false)
                || SHARED
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|sh| {
                            let target_x = sh.hover_x.unwrap_or(0) as f32;
                            let target_amp = if sh.hover_x.is_some() { 1.0 } else { 0.0 };
                            (sh.swell_x - target_x).abs() > 0.5
                                || (sh.swell_amp - target_amp).abs() > 0.01
                                || sh.drag.is_some()
                                || sh.slide != sh.slide_target
                                || sh.slide != sh.slide_applied
                                || sh
                                    .running
                                    .iter()
                                    .any(|r| r.flash_until.map(|u| u > now).unwrap_or(false))
                                || sh.pinned_flash.iter().any(|f| f.is_some())
                                || sh.tray_flash.is_some()
                        })
                    })
                    .unwrap_or(false);
            // Idle gap: the strip is not animated, so nothing can look stale
            // faster than this. It only decides how soon a *change* that the
            // tick above missed gets picked up; the paint itself is skipped
            // unless the visual fingerprint moved (see `visual_stamp`).
            let idle_dt = std::time::Duration::from_millis(250);
            let dt_now = if busy { frame_dt } else { idle_dt };
            let elapsed = frame_last.elapsed();
            if elapsed >= dt_now {
                frame_last = std::time::Instant::now();
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        let stamp = visual_stamp(sh);
                        // The 2x software rasterizer is the single most
                        // expensive thing this thread does; running it for a
                        // frame that would be pixel-identical is pure waste.
                        let stale = force_last.elapsed() >= std::time::Duration::from_secs(30);
                        if busy || stale || sh.last_stamp != Some(stamp) {
                            sh.last_stamp = Some(stamp);
                            if stale {
                                force_last = std::time::Instant::now();
                            }
                            paint_dock(sh);
                        }
                    }
                }
            } else {
                // elapsed < dt_now holds here — sleeping the remainder is
                // always positive (a naive min() chain went negative when a
                // 250ms idle frame followed a 16ms busy frame, panicking the
                // dock thread). Capped at the tuck poll so an armed strip
                // still notices a pointer reaching for the screen edge inside
                // ~50ms instead of waiting out the whole idle paint gap.
                let cap = if AUTOHIDE_ARMED.load(Ordering::SeqCst) {
                    std::time::Duration::from_millis(AUTOHIDE_POLL_MS)
                } else {
                    idle_dt
                };
                let remain = (dt_now - elapsed).min(cap);
                std::thread::sleep(remain);
            }
        }
        dock_preview_hide();
        DOCK_HWND.store(0, Ordering::SeqCst);
        wevent_remove();
        THREAD_ALIVE.store(false, Ordering::SeqCst);
    }
}

/// Show/hide the native dock. Safe to call repeatedly.
pub fn native_set_enabled(on: bool) -> Result<String, String> {
    if on {
        if THREAD_ALIVE.load(Ordering::SeqCst) {
            return Ok("Dock 已显示".into());
        }
        std::thread::Builder::new()
            .name("nexdesk-dock-native".into())
            .spawn(move || dock_thread(true))
            .map_err(|e| e.to_string())?;
        crate::blog("native dock: thread spawned");
        Ok("原生 Dock 已显示".into())
    } else {
        if !THREAD_ALIVE.load(Ordering::SeqCst) {
            return Ok("Dock 已隐藏".into());
        }
        CLOSE_REQUESTED.store(true, Ordering::SeqCst);
        let cls = wide(CLASS_NAME);
        extern "system" {
            fn FindWindowW(cls: *const u16, title: *const u16) -> HWND;
        }
        let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        THREAD_ALIVE.store(false, Ordering::SeqCst);
        Ok("原生 Dock 已隐藏".into())
    }
}

// ---------------------------------------------------------------------------
// Hover preview popup: a plain (non-layered) top-level window hosting a LIVE
// DWM thumbnail of the hovered window. DWM thumbnails refuse layered
// destinations — the dock itself is ULW, so the popup is a separate normal
// window. No PrintWindow / GDI capture anywhere: that chain crashed ntdll.
// ---------------------------------------------------------------------------

static PREVIEW_FRAME_HWND: Mutex<Option<isize>> = Mutex::new(None);
static PREVIEW_THUMB_HWND: Mutex<Option<isize>> = Mutex::new(None);
static PREVIEW_TITLE: Mutex<Option<String>> = Mutex::new(None);
static PREVIEW_THUMB: Mutex<Option<isize>> = Mutex::new(None);
/// The window the live thumbnail is actually registered to. The running
/// list re-sorts the moment focus changes — a click without moving the
/// mouse can leave index `i` pointing at a different window than the one
/// still painted in the popup ("点击后不挪动鼠标,预览内容出错").
static PREVIEW_SRC_HWND: AtomicIsize = AtomicIsize::new(0);

const DWM_TNP_RECT_DESTINATION: u32 = 0x1;
const DWM_TNP_VISIBLE: u32 = 0x8;
const DWM_TNP_SOURCE_CLIENT_AREA_ONLY: u32 = 0x10;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_DONOTROUND: u32 = 1;
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attribute: u32,
    data: *mut AccentPolicy,
    size: usize,
}

const HTTRANSPARENT: isize = -1;

#[repr(C)]
struct DwmThumbnailProps {
    dw_flags: u32,
    rc_destination: [i32; 4],
    rc_source: [i32; 4],
    opacity: f32,
    f_visible: BOOL,
    f_source_client_area_only: BOOL,
}

// ---------------------------------------------------------------------------
// Hover preview, two-window design:
// - frame: a ULW layered window, software-rasterized rounded translucent
//   card (same rasterizer as the dock) with the window title on the bottom
//   strip. Rounded corners and translucency via per-pixel alpha.
// - thumb: a plain NON-layered top-level window holding the live DWM
//   thumbnail — DWM refuses layered destinations, so the thumbnail cannot
//   target the frame itself.
// No PrintWindow / GDI capture anywhere: that chain crashed ntdll.
// ---------------------------------------------------------------------------

unsafe extern "system" fn preview_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        // Clicks fall through the popup to whatever is underneath.
        WM_NCHITTEST => HTTRANSPARENT,
        WM_PAINT => {
            // The thumb window's upper part is covered by the DWM thumbnail;
            // the bottom strip is painted here with the window title (plain
            // GDI — deterministic). The ULW frame never paints through here.
            extern "system" {
                fn BeginPaint(hwnd: isize, ps: *mut std::ffi::c_void) -> isize;
                fn EndPaint(hwnd: isize, ps: *const std::ffi::c_void) -> i32;
                fn FillRect(hdc: isize, rc: *mut std::ffi::c_void, brush: isize) -> i32;
                fn CreateSolidBrush(color: u32) -> isize;
                fn GetStockObject(obj: i32) -> isize;
            }
            const DT_SINGLELINE: u32 = 0x20;
            const DT_CENTER: u32 = 0x1;
            const DT_VCENTER: u32 = 0x4;
            // BKMODE: TRANSPARENT=1, OPAQUE=2 — reversed, DrawTextW paints
            // an opaque white box behind every glyph.
            const TRANSPARENT: i32 = 1;
            const DEFAULT_GUI_FONT: i32 = 17;
            // Mirrors PAINTSTRUCT x64: HDC, BOOL fErase, 4 bytes padding,
            // RECT rcPaint, RECT rcUpdate, 2x BOOL, BYTE rgbReserved[32].
            #[repr(C)]
            struct Ps {
                hdc: *mut std::ffi::c_void,
                f_erase: i32,
                _pad: i32,
                rc: Rect,
                rc2: Rect,
                r1: i32,
                r2: i32,
                reserved: [u8; 32],
            }
            let mut ps = std::mem::zeroed::<Ps>();
            let hdc = BeginPaint(hwnd, &mut ps as *mut Ps as *mut std::ffi::c_void);
            // COLORREF 0x00BBGGRR — the card's own base, so the strip under the
            // thumbnail is the same piece of glass as the card around it.
            let bg = CreateSolidBrush(if tone_light() { 0x00FDFBFA } else { 0x001F1916 });
            let full = Rect {
                left: 0,
                top: 0,
                right: THUMB_W,
                bottom: THUMB_H + THUMB_STRIP,
            };
            FillRect(hdc, &full as *const Rect as *mut std::ffi::c_void, bg);
            let _ = DeleteObject(bg);
            if let Ok(g) = PREVIEW_TITLE.lock() {
                if let Some(title) = g.as_ref() {
                    let text = wide(title);
                    let font = GetStockObject(DEFAULT_GUI_FONT);
                    let old_font = SelectObject(hdc as *mut std::ffi::c_void, font);
                    SetBkMode(hdc as *mut std::ffi::c_void, TRANSPARENT);
                    SetTextColor(hdc as *mut std::ffi::c_void, 0x00F0F4EE);
                    let tr = Rect {
                        left: 8,
                        top: THUMB_H,
                        right: THUMB_W - 8,
                        bottom: THUMB_H + THUMB_STRIP,
                    };
                    DrawTextW(
                        hdc as *mut std::ffi::c_void,
                        text.as_ptr(),
                        text.len() as i32,
                        &tr as *const Rect as *mut std::ffi::c_void,
                        DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                    );
                    SelectObject(hdc as *mut std::ffi::c_void, old_font);
                }
            }
            EndPaint(hwnd, &ps as *const Ps as *const std::ffi::c_void);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Create both preview windows (hidden) on the calling thread. The dock
/// thread's message pump services their WM_PAINT, so no dedicated thread.
fn preview_window_create() {
    unsafe {
        let h_instance = get_module_handle_wptr();
        let cls = wide(PREVIEW_CLASS);
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfn_wnd_proc: Some(preview_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: 0,
            h_cursor: LoadCursorW(0, IDC_ARROW),
            h_brush_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls.as_ptr(),
            h_icon_sm: 0,
        };
        RegisterClassExW(&wc);
        let title = wide("NexDesk Dock Preview");
        let frame = CreateWindowExW(
            (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as u32,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            PREVIEW_W,
            PREVIEW_H,
            0,
            0,
            h_instance,
            std::ptr::null_mut(),
        );
        let thumb = CreateWindowExW(
            (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as u32,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            THUMB_W,
            THUMB_H + THUMB_STRIP,
            0,
            0,
            h_instance,
            std::ptr::null_mut(),
        );
        if thumb != 0 {
            preview_corners_off(thumb);
            // Clip the thumb window to the picture area: the title strip
            // region shows the translucent frame card behind it instead of
            // an opaque GDI fill. Inset by 1px so the region's hard (1-bit)
            // arc hides under the card's ring — the card is drawn at radius
            // 14 with a 6px border, so the matching inner arc is 8, and 7 of
            // it survives the inset.
            let rgn = CreateRoundRectRgn(1, 1, THUMB_W, THUMB_H, 14, 14);
            if rgn != 0 {
                SetWindowRgn(thumb, rgn, 1);
            }
        }
        if frame != 0 {
            apply_frame_blur(frame);
        }
        if let Ok(mut g) = PREVIEW_FRAME_HWND.lock() {
            *g = Some(frame);
        }
        if let Ok(mut g) = PREVIEW_THUMB_HWND.lock() {
            *g = Some(thumb);
        }
        crate::blog(&format!("dock preview: frame={frame} thumb={thumb}"));
    }
}

fn preview_ensure() {
    let has = PREVIEW_FRAME_HWND.lock().ok().and_then(|g| *g).unwrap_or(0) != 0;
    if !has {
        preview_window_create();
    }
}

extern "system" {
    fn DwmRegisterThumbnail(dst: HWND, src: HWND, thumb: *mut isize) -> i32;
    fn DwmUnregisterThumbnail(thumb: isize) -> i32;
    fn DwmUpdateThumbnailProperties(thumb: isize, props: *const DwmThumbnailProps) -> i32;
    fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
    fn GetForegroundWindow() -> HWND;
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, rw: i32, rh: i32) -> isize;
}

/// Frosted-glass backdrop attempt on the layered frame: where the card's
/// per-pixel alpha is below 255 the DWM backdrop (blur) shows through. If
/// the system ignores it the card simply stays translucent-without-blur.
fn apply_frame_blur(hwnd: HWND) {
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetProcAddress(module: isize, name: *const u8) -> isize;
    }
    let user32 = wide("user32.dll");
    let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
    if module == 0 {
        return;
    }
    let symbol = b"SetWindowCompositionAttribute ";
    let fn_ptr = unsafe { GetProcAddress(module, symbol.as_ptr()) };
    if fn_ptr == 0 {
        return;
    }
    let set_attr: unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL =
        unsafe { std::mem::transmute(fn_ptr) };
    let mut policy = AccentPolicy {
        accent_state: ACCENT_ENABLE_BLURBEHIND,
        accent_flags: 0,
        gradient_color: 0,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttribData {
        attribute: WCA_ACCENT_POLICY,
        data: &mut policy,
        size: std::mem::size_of::<AccentPolicy>(),
    };
    unsafe {
        set_attr(hwnd, &mut data);
    }
}

/// `DWMWA_WINDOW_CORNER_PREFERENCE` = DONOTROUND for the thumbnail window.
/// DWM rounding is only correct where DWM also owns the edge: on a window we
/// clip ourselves it *fills* the corner notch and paints its 1px window border,
/// which showed up as a light-grey right-angle band over the card's arc.
fn preview_corners_off(hwnd: HWND) {
    let pref: u32 = DWMWCP_DONOTROUND;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

fn register_thumbnail(dest: HWND, src: HWND) -> Option<isize> {
    let mut thumb: isize = 0;
    let hr = unsafe { DwmRegisterThumbnail(dest, src, &mut thumb) };
    if hr != 0 || thumb == 0 {
        crate::blog(&format!(
            "dock preview: DwmRegisterThumbnail hr={hr} src={src}"
        ));
        return None;
    }
    // The thumbnail covers the thumb window's whole client area; the frame
    // provides the rounded translucent border and the title strip.
    let props = DwmThumbnailProps {
        dw_flags: DWM_TNP_RECT_DESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCE_CLIENT_AREA_ONLY,
        rc_destination: [0, 0, THUMB_W, THUMB_H],
        rc_source: [0, 0, 0, 0],
        opacity: 1.0,
        f_visible: TRUE,
        f_source_client_area_only: 1,
    };
    if unsafe { DwmUpdateThumbnailProperties(thumb, &props) } != 0 {
        unsafe {
            let _ = DwmUnregisterThumbnail(thumb);
        }
        return None;
    }
    if let Ok(mut g) = PREVIEW_THUMB.lock() {
        *g = Some(thumb);
    }
    Some(thumb)
}

fn unregister_thumbnail() {
    if let Ok(mut g) = PREVIEW_THUMB.lock() {
        if let Some(thumb) = g.take() {
            unsafe {
                let _ = DwmUnregisterThumbnail(thumb);
            }
        }
    }
}

/// Render the window title white-on-black into a DIB; the caller maps
/// luminance to alpha when blending onto the translucent card.
fn render_title_dib(title: &str) -> (Vec<u8>, i32, i32) {
    let (tw, th) = (THUMB_W, 24i32);
    let mut out = vec![0u8; (tw * th * 4) as usize];
    extern "system" {
        fn GetStockObject(obj: i32) -> isize;
    }
    const DT_SINGLELINE: u32 = 0x20;
    const DT_CENTER: u32 = 0x1;
    const DT_VCENTER: u32 = 0x4;
    const BKMODE_TRANSPARENT: i32 = 1;
    const DEFAULT_GUI_FONT: i32 = 17;
    let screen_dc = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return (out, tw, th);
    }
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: tw,
            bi_height: -th,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (tw * th * 4) as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    let mut bits: *mut u8 = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(mem, &bmi, 0, &mut bits, 0, 0) };
    if bmp == 0 || bits.is_null() {
        unsafe {
            let _ = DeleteDC(mem);
            ReleaseDC(0, screen_dc);
        }
        return (out, tw, th);
    }
    unsafe {
        let _ = SelectObject(mem, bmp);
        // CreateDIBSection memory is uninitialized — zero it (black).
        std::ptr::write_bytes(bits, 0, (tw * th * 4) as usize);
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let old_font = SelectObject(mem, font);
        SetBkMode(mem, BKMODE_TRANSPARENT);
        SetTextColor(mem, 0x00FFFFFF);
        let text = wide(title);
        let tr = Rect {
            left: 0,
            top: 0,
            right: tw,
            bottom: th,
        };
        DrawTextW(
            mem,
            text.as_ptr(),
            text.len() as i32,
            &tr as *const Rect as *mut std::ffi::c_void,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
        SelectObject(mem, old_font);
    }
    let data = unsafe { std::slice::from_raw_parts(bits, (tw * th * 4) as usize) };
    for (di, px) in out.chunks_exact_mut(4).enumerate() {
        let si = di * 4;
        let luma = data[si].max(data[si + 1]).max(data[si + 2]);
        px[0] = 238; // B
        px[1] = 244; // G
        px[2] = 240; // R
        px[3] = luma;
    }
    unsafe {
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    (out, tw, th)
}

/// Rasterize the translucent rounded card and composite it onto the
/// layered frame window.
fn paint_preview_frame() {
    let Some(frame) = PREVIEW_FRAME_HWND.lock().ok().and_then(|g| *g) else {
        return;
    };
    let Some(title) = PREVIEW_TITLE.lock().ok().and_then(|g| g.clone()) else {
        return;
    };
    // 2x supersampling, same model as paint_dock.
    const SS: i32 = 2;
    let ss = SS as f32;
    let (w0, h0) = (PREVIEW_W, PREVIEW_H);
    let (w, h) = (w0 * SS, h0 * SS);
    if w <= 0 || h <= 0 {
        return;
    }
    let screen_dc = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return;
    }
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: w,
            bi_height: -h,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (w * h * 4) as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    let mut bits: *mut u8 = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(mem, &bmi, 0, &mut bits, 0, 0) };
    if bmp == 0 || bits.is_null() {
        unsafe {
            let _ = DeleteDC(mem);
            ReleaseDC(0, screen_dc);
        }
        return;
    }
    let old_bmp = unsafe { SelectObject(mem, bmp) };
    let surface = unsafe { std::slice::from_raw_parts_mut(bits, (w * h * 4) as usize) };
    surface.fill(0);

    // Rounded translucent card filling the window.
    let radius = 14.0 * ss;
    // The same neutral stack as `--glass-tint`, and its day twin: this card was
    // a fixed blue-grey (40,48,66) that matched nothing else on the screen and
    // stayed dark over a white wallpaper.
    let light = tone_light();
    let (t0, t1) = if light {
        ([250.0f32, 251.0, 253.0], [222.0f32, 229.0, 240.0])
    } else {
        ([58.0f32, 62.0, 70.0], [10.0f32, 12.0, 16.0])
    };
    let card_alpha = if light { 208 } else { 185 };
    for py in 0..h {
        for px in 0..w {
            if in_round_rect(
                px as f32 + 0.5,
                py as f32 + 0.5,
                0.0,
                0.0,
                w as f32,
                h as f32,
                radius,
            ) {
                let di = (py as usize * w as usize + px as usize) * 4;
                let t = py as f32 / h as f32;
                let sheen = (-((t - 0.18) * 5.0).powi(2)).exp() * 24.0 * if light { -0.4 } else { 1.0 };
                let ch = |i: usize, gain: f32| {
                    (t0[i] + (t1[i] - t0[i]) * t + sheen * gain).clamp(0.0, 255.0) as u8
                };
                blend_pixel(
                    &mut surface[di..di + 4],
                    ch(0, 0.55),
                    ch(1, 0.65),
                    ch(2, 0.8),
                    card_alpha,
                );
            }
        }
    }

    // Box-filter 2x -> 1x.
    let bmi1 = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: w0,
            bi_height: -h0,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (w0 * h0 * 4) as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    let mut bits1: *mut u8 = std::ptr::null_mut();
    let bmp1 = unsafe { CreateDIBSection(mem, &bmi1, 0, &mut bits1, 0, 0) };
    if bmp1 == 0 || bits1.is_null() {
        unsafe {
            let _ = SelectObject(mem, old_bmp);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
            ReleaseDC(0, screen_dc);
        }
        return;
    }
    let row2 = w as usize * 4;
    let out = unsafe { std::slice::from_raw_parts_mut(bits1, (w0 * h0 * 4) as usize) };
    let surface = unsafe { std::slice::from_raw_parts(surface.as_ptr(), (w * h * 4) as usize) };
    for y in 0..h0 as usize {
        for x in 0..w0 as usize {
            let si = y * 2 * row2 + x * 2 * 4;
            let di = (y * w0 as usize + x) * 4;
            for c in 0..4 {
                out[di + c] = ((surface[si + c] as u32
                    + surface[si + 4 + c] as u32
                    + surface[si + row2 + c] as u32
                    + surface[si + row2 + 4 + c] as u32)
                    / 4) as u8;
            }
        }
    }

    // Title glyphs (white-on-black DIB, luminance as alpha) blended onto
    // the translucent strip.
    let (title_px, tw, th) = render_title_dib(&title);
    let tx = PREVIEW_MARGIN;
    let ty = PREVIEW_H - 6 - th;
    for y in 0..th {
        for x in 0..tw {
            let si = (y as usize * tw as usize + x as usize) * 4;
            let a = title_px[si + 3];
            if a == 0 {
                continue;
            }
            let px = tx + x;
            let py = ty + y;
            if px < 0 || px >= w0 || py < 0 || py >= h0 {
                continue;
            }
            let di = (py as usize * w0 as usize + px as usize) * 4;
            // The DIB carries the glyphs as white-on-black with their luminance
            // as alpha, so its own channels are always the light ink. Take the
            // colour from the tone instead and keep only the alpha.
            let (ir, ig, ib) = if light { (23, 33, 51) } else { (238, 244, 252) };
            blend_pixel(&mut out[di..di + 4], ir, ig, ib, a);
        }
    }

    unsafe {
        let _ = SelectObject(mem, bmp1);
    }
    let pt_src = Point { x: 0, y: 0 };
    let size = Point { x: w0, y: h0 };
    let blend = BlendFunction {
        blend_op: AC_SRC_OVER,
        blend_flags: 0,
        source_constant_alpha: 255,
        alpha_format: AC_SRC_ALPHA,
    };
    let ulw = unsafe {
        UpdateLayeredWindow(
            frame,
            screen_dc,
            std::ptr::null(),
            &size,
            mem,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        )
    };
    unsafe {
        let _ = SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteObject(bmp1);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    if ulw == 0 {
        crate::blog("dock preview: frame ULW failed");
    }
}

/// Show the preview: position frame + thumb, composite the card, register
/// the live thumbnail. `dock_cx` is the screen x of the hovered icon and
/// `wa` the dock's anchor display work area (the card must not spill onto a
/// neighbouring screen).
fn dock_preview_show(run: &NativeRun, dock_cx: i32, dock_top: i32, wa: &Rect) {
    crate::blog(&format!("dock preview: show src={}", run.hwnd));
    preview_ensure();
    let frame = PREVIEW_FRAME_HWND.lock().ok().and_then(|g| *g).unwrap_or(0);
    let thumb_win = PREVIEW_THUMB_HWND.lock().ok().and_then(|g| *g).unwrap_or(0);
    if frame == 0 || thumb_win == 0 {
        crate::blog("dock preview: windows missing");
        return;
    }
    if let Ok(mut g) = PREVIEW_TITLE.lock() {
        *g = Some(run.title.clone());
    }
    paint_preview_frame();
    let x =
        (dock_cx - PREVIEW_W / 2).clamp(wa.left + 4, (wa.right - PREVIEW_W - 4).max(wa.left + 4));
    // dock_top is passed in by the caller: the dwell handler already runs
    // inside SHARED.lock(), and re-locking it here is a same-thread
    // std::sync::Mutex re-entry — a permanent deadlock that froze the whole
    // app on the first hover preview.
    let y = dock_top + 12 - PREVIEW_H;
    unsafe {
        SetWindowPos(
            frame,
            0,
            x,
            y + 14,
            PREVIEW_W,
            PREVIEW_H,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetWindowPos(
            thumb_win,
            0,
            x + PREVIEW_MARGIN,
            y + PREVIEW_MARGIN + 14,
            THUMB_W,
            THUMB_H + THUMB_STRIP,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    unsafe {
        // Title may have changed — repaint the strip.
        InvalidateRect(thumb_win, std::ptr::null(), 1);
    }
    unregister_thumbnail();
    register_thumbnail(thumb_win, run.hwnd);
    PREVIEW_SRC_HWND.store(run.hwnd, Ordering::SeqCst);
    crate::blog("dock preview: settled at final position");
}

fn dock_preview_hide() {
    unregister_thumbnail();
    PREVIEW_SRC_HWND.store(0, Ordering::SeqCst);
    let frame = PREVIEW_FRAME_HWND.lock().ok().and_then(|g| *g).unwrap_or(0);
    let thumb_win = PREVIEW_THUMB_HWND.lock().ok().and_then(|g| *g).unwrap_or(0);
    unsafe {
        if frame != 0 {
            ShowWindow(frame, 0);
        }
        if thumb_win != 0 {
            ShowWindow(thumb_win, 0);
        }
    }
    tip_hide();
}

// ---------------------------------------------------------------------------
// Pinned-item hover label
// ---------------------------------------------------------------------------

/// A pinned app that isn't running has no window to thumbnail, so hovering it
/// shows only its name in a bubble above the dock.
const TIP_CLASS: &str = "NexDeskDockTip";
const TIP_H: i32 = 24;
const TIP_PAD_X: i32 = 10;
const TIP_DWELL_MS: u64 = 350;

static TIP_HWND: Mutex<Option<isize>> = Mutex::new(None);

unsafe extern "system" fn tip_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        // The bubble must never take a click meant for the desktop.
        WM_NCHITTEST => HTTRANSPARENT,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn tip_ensure() -> isize {
    if let Some(h) = TIP_HWND.lock().ok().and_then(|g| *g) {
        if h != 0 {
            return h;
        }
    }
    let h_instance = get_module_handle_wptr();
    let cls = wide(TIP_CLASS);
    let title = wide("NexDesk Dock Label");
    let wc = WndClassExW {
        cb_size: std::mem::size_of::<WndClassExW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfn_wnd_proc: Some(tip_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance,
        h_icon: 0,
        h_cursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        h_brush_background: 0,
        lpsz_menu_name: std::ptr::null(),
        lpsz_class_name: cls.as_ptr(),
        h_icon_sm: 0,
    };
    let hwnd = unsafe {
        RegisterClassExW(&wc);
        CreateWindowExW(
            (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as u32,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            0,
            0,
            h_instance,
            std::ptr::null_mut(),
        )
    };
    if let Ok(mut g) = TIP_HWND.lock() {
        *g = Some(hwnd);
    }
    hwnd
}

fn tip_hide() {
    if let Some(h) = TIP_HWND.lock().ok().and_then(|g| *g) {
        if h != 0 {
            unsafe {
                ShowWindow(h, 0);
            }
        }
    }
}

/// Composite and place the bubble over the icon at screen x `cx`. `dock_top`
/// is the dock window's top edge and `wa` its display's work area, so the
/// label stays on the same screen as the dock.
fn tip_show(text: &str, cx: i32, dock_top: i32, wa: &Rect, scale: f32) {
    let hwnd = tip_ensure();
    if hwnd == 0 {
        return;
    }
    let label: String = text.chars().take(40).collect();
    let Some((mask, mw, mh)) = text_mask(&label, dpix(13, scale) * 2) else {
        tip_hide();
        return;
    };
    // 2x supersampled, then box-filtered — the capsule's own pipeline, so the
    // label's text weight matches the clock's.
    let w0 = mw / 2 + dpix(TIP_PAD_X, scale) * 2;
    let h0 = dpix(TIP_H, scale);
    let (w, h) = (w0 * 2, h0 * 2);
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    let radius = dpix(7, scale) * 2;
    for py in 0..h {
        for px in 0..w {
            if in_round_rect(
                px as f32 + 0.5,
                py as f32 + 0.5,
                0.0,
                0.0,
                w as f32,
                h as f32,
                radius as f32,
            ) {
                let di = (py as usize * w as usize + px as usize) * 4;
                blend_pixel(
                    &mut canvas[di..di + 4],
                    if tone_light() { 250 } else { 22 },
                    if tone_light() { 251 } else { 25 },
                    if tone_light() { 253 } else { 31 },
                    232,
                );
            }
        }
    }
    let (ir, ig, ib) = if tone_light() { (23, 33, 51) } else { (238, 244, 252) };
    blend_mask(
        &mut canvas,
        w,
        h,
        &mask,
        mw,
        mh,
        (w - mw) / 2,
        (h - mh) / 2,
        ir,
        ig,
        ib,
        255,
    );
    let one = box_filter_2x(&canvas, w, h);
    if !ulw_composite(hwnd, &one, w0, h0) {
        return;
    }
    let x = (cx - w0 / 2).clamp(wa.left + 4, (wa.right - w0 - 4).max(wa.left + 4));
    let y = dock_top - h0 - dpix(6, scale);
    unsafe {
        SetWindowPos(hwnd, 0, x, y, w0, h0, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// 2x2 box filter: the supersampled canvas down to the window's 1x size.
fn box_filter_2x(src: &[u8], w2: i32, h2: i32) -> Vec<u8> {
    let (w, h) = (w2 / 2, h2 / 2);
    let row2 = w2 as usize * 4;
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let si = y * 2 * row2 + x * 2 * 4;
            let di = (y * w as usize + x) * 4;
            for c in 0..4 {
                out[di + c] = ((src[si + c] as u32
                    + src[si + 4 + c] as u32
                    + src[si + row2 + c] as u32
                    + src[si + row2 + 4 + c] as u32)
                    / 4) as u8;
            }
        }
    }
    out
}

/// Hand a 1x BGRA buffer to UpdateLayeredWindow through a DIB section. `src`
/// must be exactly w*h*4 bytes — ULW composites that many pixels and no more.
fn ulw_composite(hwnd: isize, src: &[u8], w: i32, h: i32) -> bool {
    if w <= 0 || h <= 0 || src.len() < (w * h * 4) as usize {
        return false;
    }
    let screen_dc = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return false;
    }
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: w,
            bi_height: -h,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (w * h * 4) as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    let mut bits: *mut u8 = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(mem, &bmi, 0, &mut bits, 0, 0) };
    if bmp == 0 || bits.is_null() {
        unsafe {
            let _ = DeleteDC(mem);
            ReleaseDC(0, screen_dc);
        }
        return false;
    }
    let old_bmp = unsafe { SelectObject(mem, bmp) };
    let dst = unsafe { std::slice::from_raw_parts_mut(bits, (w * h * 4) as usize) };
    dst.copy_from_slice(&src[..(w * h * 4) as usize]);
    let blend = BlendFunction {
        blend_op: AC_SRC_OVER,
        blend_flags: 0,
        source_constant_alpha: 255,
        alpha_format: AC_SRC_ALPHA,
    };
    let size = Point { x: w, y: h };
    let pt_src = Point { x: 0, y: 0 };
    let ok = unsafe {
        UpdateLayeredWindow(
            hwnd,
            screen_dc,
            std::ptr::null(),
            &size,
            mem,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        )
    };
    unsafe {
        let _ = SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    ok != 0
}
/// Reload items/layout from the on-disk config. Only ever runs on the dock
/// thread (WM_APP_RELOAD): a layered window must not be moved or painted from
/// another thread.
fn dock_reload_config() {
    let cfg = crate::dock::load();
    if let Ok(mut g) = SHARED.lock() {
        if let Some(sh) = g.as_mut() {
            // Settings-only reloads (the appearance sliders) don't touch the
            // pinned list. Rebuilding it means decoding every icon on the
            // strip, which is pure waste for a corner-radius tick.
            let same_items = sh.items.len() == cfg.items.len()
                && sh
                    .items
                    .iter()
                    .zip(cfg.items.iter())
                    .all(|(a, b)| a.path == b.path && a.name == b.name);
            if !same_items {
                sh.items = load_native_items();
            }
            apply_layout(sh, &cfg.settings, dock_scale(sh.hwnd));
            dock_reposition(sh);
        }
    }
    // The blocked list and the pinned set both feed the running strip.
    RUNNING_DIRTY.store(true, Ordering::Relaxed);
}

/// Queue a config reload on the dock thread. Safe to call from any thread and
/// while SHARED is held: it only posts a message.
pub fn native_request_config_reload() {
    let hwnd = DOCK_HWND.load(Ordering::SeqCst);
    if hwnd == 0 || !THREAD_ALIVE.load(Ordering::SeqCst) {
        return;
    }
    unsafe {
        let _ = PostMessageW(hwnd, WM_APP_RELOAD, 0, 0);
    }
}

/// Push the latest weather reading into the dock's system area. Called from
/// the refresh task on a Tauri worker thread, so it only touches SHARED — the
/// frame pump picks the strings up on its next second and renders the glyphs
/// itself. The arrival time is the stamp used for staleness, so a network that
/// died hours ago leaves the column empty rather than a frozen temperature.
pub fn native_set_weather(temperature: String, condition: String) {
    if let Ok(mut g) = SHARED.lock() {
        if let Some(sh) = g.as_mut() {
            sh.weather = Some((temperature, condition, std::time::Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        align_x, band_in_use, clamp_into_env, dock_preview, dock_rect_for, dpix, tuck_offset,
        PaintSurface, Rect, CAP_H, CAP_MARGIN, DOCK_H,
    };
    use crate::dock::DockSettings;
    use crate::platform::monitors::Monitor;

    fn wa(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn monitor(x: i32, y: i32, w: i32, h: i32, work_h: i32, dpi: u32) -> Monitor {
        Monitor {
            name: String::from(r"\\.\DISPLAY1"),
            x,
            y,
            width: w,
            height: h,
            work_x: x,
            work_y: y,
            work_width: w,
            work_height: work_h,
            dpi,
            is_primary: false,
            index: 0,
        }
    }

    /// A display placed left of the primary has negative screen coordinates;
    /// the dock must stay in that display's own space, not snap to x>=0.
    #[test]
    fn centered_dock_on_a_left_monitor_keeps_negative_x() {
        let rect = dock_rect_for(&wa(-1920, 0, 0, 1040), "center", -1, 600, 64, 0, 1.0);
        assert_eq!(rect, (-1260, 972, 600, 64));
    }

    /// 8px inset from the work-area edge — and the work area, not the full
    /// screen, is what the taskbar shrinks.
    #[test]
    fn right_align_insets_from_the_work_area() {
        let (x, y, ..) = dock_rect_for(&wa(0, 0, 1920, 1040), "right", -1, 600, 64, 0, 1.0);
        assert_eq!(x, 1920 - 600 - 8);
        assert_eq!(y, 1040 - 64 - 4);
        let (_, y_off_by_setting, ..) =
            dock_rect_for(&wa(0, 0, 1920, 1040), "right", -1, 600, 64, 30, 1.0);
        assert_eq!(y_off_by_setting, y - 30);
    }

    #[test]
    fn left_align_offsets_from_the_work_area_origin() {
        let (x, ..) = dock_rect_for(&wa(2560, 0, 4480, 1440), "left", -1, 600, 64, 0, 1.0);
        assert_eq!(x, 2568);
    }

    /// align == "custom" trusts a dragged x, but a stale value from an
    /// unplugged display must not park the dock off-screen.
    #[test]
    fn stale_custom_x_is_clamped_into_the_anchor_display() {
        let right = wa(1920, 0, 3840, 1080);
        assert_eq!(
            dock_rect_for(&right, "custom", 100, 600, 64, 0, 1.0).0,
            1920
        );
        assert_eq!(
            dock_rect_for(&right, "custom", 9999, 600, 64, 0, 1.0).0,
            3840 - 600
        );
        assert_eq!(align_x("custom", &right, 600, 2200), 2200);
    }

    /// The preview is what `--selftest` prints per display, so it has to agree
    /// with the live placement path on size and work-area anchoring.
    #[test]
    fn preview_scales_the_strip_with_the_display_dpi() {
        let st = DockSettings::default();
        let full = monitor(0, 0, 1920, 1080, 1040, 96);
        let hidpi = monitor(0, 0, 1920, 1080, 1040, 144);
        let (x1, y1, w1, h1) = dock_preview(&full, &st, 6, 2);
        let (x2, y2, w2, h2) = dock_preview(&hidpi, &st, 6, 2);
        assert_eq!(h1, DOCK_H);
        assert_eq!(h2, dpix(DOCK_H, 1.5));
        assert!(w2 > w1, "150% DPI must widen the capsule");
        // Bottom-anchored: the taller strip starts higher, staying inside the
        // work area of both displays.
        assert!(y2 < y1);
        assert!(x1 >= 0 && x2 >= 0);
        assert!(x1 + w1 <= 1920 && x2 + w2 <= 1920);
    }

    #[test]
    fn preview_widens_with_more_icons_and_system_areas() {
        let st = DockSettings::default();
        let m = monitor(0, 0, 1920, 1080, 1040, 96);
        let base = dock_preview(&m, &st, 3, 0).2;
        assert!(dock_preview(&m, &st, 6, 0).2 > base);
        assert!(dock_preview(&m, &st, 6, 4).2 > dock_preview(&m, &st, 6, 0).2);
        let mut clock_off = st.clone();
        clock_off.show_clock = false;
        assert!(dock_preview(&m, &clock_off, 3, 0).2 < base);
        let mut weather = st.clone();
        weather.show_weather = true;
        assert!(dock_preview(&m, &weather, 3, 0).2 > base);
    }

    #[test]
    fn drag_clamp_keeps_the_strip_inside_the_envelope() {
        // Normal case: a 600px strip in a 1920-wide union stops at 1320.
        assert_eq!(clamp_into_env(1500, 0, 1920, 600), 1320);
        assert_eq!(clamp_into_env(-50, 0, 1920, 600), 0);
        // Left-hand monitor: the envelope legitimately starts at -1920. A strip
        // fully inside a screen that ends at x=0 must stop at -600, not -500.
        assert_eq!(clamp_into_env(-2000, -1920, 0, 600), -1920);
        assert_eq!(clamp_into_env(-500, -1920, 0, 600), -600);
    }

    #[test]
    fn drag_clamp_survives_an_envelope_smaller_than_the_dock() {
        // 800x600 fallback display with a strip wider than the work area:
        // `right - width` is below `left`, and `i32::clamp` panics on min > max.
        assert_eq!(clamp_into_env(500, 0, 400, 600), 0);
        assert_eq!(clamp_into_env(-10, 0, 400, 600), 0);
        // Same for the short axis — the dock never leaves the visible band.
        assert_eq!(clamp_into_env(900, 900, 960, 100), 900);
    }

    /// Windows recycles HWND values. Pruning against *this pass* (and keying by
    /// exe) means a handle inherited from a closed window takes a fresh slot
    /// instead of wearing the dead app's position forever.
    #[test]
    fn a_recycled_hwnd_does_not_inherit_the_dead_windows_slot() {
        use super::{run_order_assign, run_order_prune};
        let hwnd = 0x5150_0001_isize;
        let chrome = run_order_assign(hwnd, r"C:\chrome.exe");
        assert_eq!(run_order_assign(hwnd, r"C:\chrome.exe"), chrome);

        // Chrome is gone: the handle is neither in this pass nor a live window.
        run_order_prune(&std::collections::HashMap::new());
        assert_ne!(run_order_assign(hwnd, r"C:\code.exe"), chrome);
    }

    /// The other half: a window that is merely *absent* from one pass (DWM
    /// cloaks a suspended app) must keep its slot, or it jumps to the end of
    /// the row when it comes back.
    #[test]
    fn a_live_window_missing_from_this_pass_keeps_its_slot() {
        #[link(name = "user32")]
        extern "system" {
            fn GetShellWindow() -> isize;
        }
        use super::{run_order_assign, run_order_prune};
        let shell = unsafe { GetShellWindow() };
        if shell == 0 {
            eprintln!("no shell window in this session — nothing is provably live, skipping");
            return;
        }
        let first = run_order_assign(shell, "shell");
        run_order_prune(&std::collections::HashMap::new());
        assert_eq!(run_order_assign(shell, "shell"), first);
    }

    /// The tuck has to clear the *display*, and it can never be shorter than
    /// the strip itself — a half-moved dock is worse than either end state.
    #[test]
    fn tucking_clears_the_display_bottom_and_never_undershoots() {
        assert_eq!(tuck_offset(1080, 988, 84, 8), 100);
        assert!(988 + tuck_offset(1080, 988, 84, 8) > 1080);
        // A strip already sitting 4px from the edge still moves its own height.
        assert_eq!(tuck_offset(1080, 1076, 84, 8), 84);
    }

    /// What counts as "another app is using this band". The transparent air
    /// above the capsule is free; the capsule itself is not.
    #[test]
    fn only_a_window_reaching_the_capsule_claims_the_band() {
        // Resting strip: x 500..900, y 988..1072, capsule top at 1004.
        let band = (500, 988, 400, 84);
        let cap_top = 988 + 84 - (CAP_H + CAP_MARGIN);
        let grace = 8;
        let win = |l: i32, t: i32, r: i32, b: i32| Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        };

        // A maximized editor: covers the whole screen, so it owns the band —
        // this is exactly the case the user complained about.
        assert!(band_in_use(&win(0, 0, 1920, 1080), band, cap_top, grace));
        // Stopping in the air above the capsule leaves the icons alone.
        assert!(!band_in_use(
            &win(0, 0, 1920, cap_top),
            band,
            cap_top,
            grace
        ));
        // …and grazing the capsule by less than the grace margin is noise.
        assert!(!band_in_use(
            &win(0, 0, 1920, cap_top + grace - 1),
            band,
            cap_top,
            grace
        ));
        // Sideways misses never tuck the strip.
        assert!(!band_in_use(&win(0, 0, 500, 1080), band, cap_top, grace));
        assert!(!band_in_use(&win(900, 0, 1920, 1080), band, cap_top, grace));
        // A minimized window reports a rect far outside the desktop.
        assert!(!band_in_use(
            &win(-32000, -32000, -31840, -31920),
            band,
            cap_top,
            grace
        ));
        // Partial horizontal overlap is still overlap.
        assert!(band_in_use(&win(700, 0, 1920, 1080), band, cap_top, grace));
    }

    /// A reset must not assign `Self::default()`: that drops the old value,
    /// re-enters `Drop`, and overflows the stack on the first paint.
    #[test]
    fn releasing_the_paint_surface_clears_every_field() {
        let mut paint = PaintSurface {
            w: 10,
            h: 20,
            w0: 5,
            h0: 10,
            bits: 1,
            bits1: 2,
            ..PaintSurface::default()
        };
        paint.release();
        assert_eq!(
            (
                paint.w,
                paint.h,
                paint.w0,
                paint.h0,
                paint.bits,
                paint.bits1
            ),
            (0, 0, 0, 0, 0, 0)
        );
    }
}
