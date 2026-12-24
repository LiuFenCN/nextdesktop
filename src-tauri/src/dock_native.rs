// NextDesktop native dock — M2: pinned apps + running windows + hover preview.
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
use std::sync::{Arc, Mutex, Weak};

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

const CLASS_NAME: &str = "NextDesktopDockNative";
const PREVIEW_CLASS: &str = "NextDesktopDockPreview";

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
/// Picture box of the live-thumbnail window (DWM paints only the picture; the
/// title lives on the card's own glass, not on an opaque GDI strip under it).
const THUMB_W: i32 = 218;
const THUMB_H: i32 = 132;
/// Bottom band under the picture that carries the window title.
const THUMB_STRIP: i32 = 26;
/// Air between the picture/icon and the card edge. The card is one piece of
/// glass around its content, so the inset reads as padding rather than a frame.
const PREVIEW_MARGIN: i32 = 8;
/// Smallest picture box: the hole's corner arc needs room, and a card
/// narrower than this stops reading as a card.
const MIN_PIC: f32 = 24.0;
/// Icon tile shown for a minimized window. The dock's icon cache is 64px, so
/// drawing it at 64 is the only crisp size — the old 96 upscaled it 1.5x and
/// every tile looked soft.
const PREVIEW_ICON_BOX: i32 = 64;
/// Corner arc of the whole card (design px). Shared with the CSS token table.
const PREVIEW_RADIUS: f32 = crate::theme::PREVIEW_RADIUS;
/// Corner arc of the picture inside the card.
const PREVIEW_HOLE_R: f32 = crate::theme::PREVIEW_HOLE_RADIUS;
/// Title band under an icon tile (the live card uses `THUMB_STRIP`).
const PREVIEW_ICON_STRIP: i32 = 22;
/// Narrowest icon card. The tile is 64px and the title needs room to breathe,
/// so an icon card is never narrower than this — the icon centres in it.
const PREVIEW_ICON_CARD_W: i32 = 132;
/// Inset of the title text from the card's side edges.
const PREVIEW_PAD_X: i32 = 12;
/// Clear air between the card's bottom edge and the dock capsule top.
const PREVIEW_GAP: i32 = 6;
const SWELL_SIGMA: f32 = 52.0;
const SWELL_AMP: f32 = 0.40;
/// Dwell time on a running icon before the preview popup appears.
const PREVIEW_DWELL_MS: u64 = 300;
/// How close to the display bottom the pointer has to go to win the strip back
/// after it tucked itself away. Only the last few px of the *display* count —
/// with the system bar showing, the strip's home sits above the bar, and the
/// band above the bar belongs to whatever window is underneath.
const AUTOHIDE_EDGE_PX: i32 = 4;
/// A window that only reaches the transparent air above the capsule is not
/// covering the dock; it has to bite this far into the capsule band.
const AUTOHIDE_GRACE_PX: i32 = 8;
/// While the strip is armed to tuck, poll the pointer this often (ms). The
/// paint cadence idles at 250ms, which a pointer flick to the screen edge
/// should not have to wait out.
const AUTOHIDE_POLL_MS: u64 = 50;
/// A tick that shows up later than this means the pump was parked (session
/// locked, machine asleep, thread starved): the slide jumps straight to its
/// target instead of easing from wherever it froze. This is what used to leave
/// the strip half-way down, painted across the system bar.
const AUTOHIDE_SNAP_MS: u64 = 200;
/// How often the cached work area is re-read while the strip is armed. The
/// system bar can appear or vanish behind our back; a stale work area parks the
/// strip on top of the taskbar until the next settings reload.
const AUTOHIDE_WORKAREA_MS: u64 = 1000;

use crate::win32::{
    BitBlt, BlendFunction, Bmi, BmiHeader, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, DrawTextW, DwmSetWindowAttribute, GetDC, InvalidateRect, Point, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, UpdateLayeredWindow,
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

/// A decoded animated icon (GIF): BGRA frames at the pinned icon size, per-frame
/// delays in ms, and the playback cursor. `start` anchors the loop so frames
/// advance by wall-clock rather than frame count — the paint loop runs at a
/// variable cadence (30fps busy / 4fps idle).
#[derive(Clone)]
struct Anim {
    frames: Vec<Vec<u8>>,
    delays: Vec<u32>,
    start: std::time::Instant,
    last_idx: usize,
}

#[derive(Clone)]
struct NativeItem {
    name: String,
    path: String,
    /// BGRA, ICON_SIZE square.
    icon: Vec<u8>,
    /// Some when the user picked an animated (GIF) custom icon; `icon` then holds
    /// the current frame and is swapped in place by the paint loop.
    anim: Option<Anim>,
    /// The raw custom-icon override path (empty = auto-extracted icon). Kept so
    /// `dock_reload_config` can detect an icon-only change (path+name unchanged)
    /// and so the menu can offer "恢复默认图标" without a config disk read.
    custom_icon: String,
}

#[derive(Clone)]
struct NativeRun {
    hwnd: isize,
    title: String,
    /// BGRA, 64px square.
    icon: Vec<u8>,
    /// Executable path — the identity used for blocking.
    exe: String,
    /// Window class; with `exe` it identifies one window of a multi-window app,
    /// so a block can name the lyric layer and leave the player alone.
    cls: String,
    /// Some(until) while this app asked for attention (a new message). Painted
    /// as a green blinking dot under the icon; cleared early once the window
    /// comes to the foreground.
    flash_until: Option<std::time::Instant>,
}

/// CPU / memory / GPU / per-drive readings behind the four gauge groups in the
/// system column. `gpu` is `None` when the machine has no NVML, and a desktop
/// with no fixed drives simply draws no cluster.
#[derive(Clone, PartialEq)]
struct Gauges {
    cpu: f32,
    mem: f32,
    gpu: Option<f32>,
    disks: Vec<(String, f32)>,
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
    /// CPU / memory / disk percentages, refreshed every couple of seconds.
    /// None until the first probe lands.
    gauges: Option<Gauges>,
    /// Bluetooth peripherals snapshot from the background WinRT probe. Only
    /// link state is guaranteed; `battery` is `None` where the device does not
    /// expose a standard battery level.
    bt: Vec<crate::platform::BtDevice>,
    /// Sub-index cycling devices while the BT page is on screen.
    bt_idx: usize,
    /// Which face the system column is showing: 0 clock, 1 CPU, 2 memory,
    /// 3 GPU, 4 disks. A rolling preview instead of four cramped columns.
    sys_page: u8,
    page_at: Option<std::time::Instant>,
    page_label: Option<(Vec<u8>, i32, i32)>,
    page_value: Option<(Vec<u8>, i32, i32)>,
    page_key: String,
    /// Width of the widest value string the metric pages can produce, so the
    /// icon never shifts when a number goes from 9% to 14% to 100%.
    page_val_w: i32,
    gauge_at: Option<std::time::Instant>,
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
    /// Bumped whenever an animated custom icon advances to a new frame. Folded
    /// into the visual fingerprint so the rasterizer repaints on frame changes
    /// even when nothing else on the strip moved.
    anim_rev: u64,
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
    /// How long the band must stay claimed before the strip tucks (ms), and
    /// how long the pointer must rest on the edge before it comes back (ms),
    /// from the settings card.
    hide_delay_ms: u64,
    reveal_delay_ms: u64,
    /// Since when the pointer has been resting in the bottom edge strip while
    /// the strip is tucked. Cleared the moment it leaves, so a pass-through
    /// never counts as "asking for the dock".
    edge_since: Option<std::time::Instant>,
    /// False when the pointer was already parked on the edge at the moment the
    /// strip tucked itself away. A mouse left resting on the screen bottom is
    /// not asking for the dock — without this it summoned the strip back over
    /// every maximized window and left it there. Re-armed once it leaves.
    edge_armed: bool,
    /// Whether something other than us owns the strip's band right now.
    occluded: bool,
    /// Since when the foreground has claimed the band without a reveal gesture.
    tuck_since: Option<std::time::Instant>,
    /// Last moment the pointer actually asked for the strip (edge dwell, or a
    /// hover over the capsule itself). This is the *only* thing that brings
    /// the strip out under autohide; without it, "the band is free" was read
    /// as an invitation and every popup dialog that did not reach the bottom
    /// of the screen summoned the dock.
    ask_at: Option<std::time::Instant>,
    /// One log line per reveal attempt that was refused, so "the dock never
    /// appears" can be answered from the log instead of guessing.
    block_logged: bool,
    /// Slide animation: where the strip is, where it wants to be, and what the
    /// window was last actually moved to. All three differ mid-animation.
    slide: i32,
    slide_target: i32,
    slide_applied: i32,
    /// When the tuck tick last ran. A long gap means the pump was parked, and
    /// the next tick snaps the slide rather than easing it.
    tick_at: Option<std::time::Instant>,
    /// When `wa`/`mon_bottom` were last re-read from the system, so a taskbar
    /// that appears while we run does not leave the strip on top of it.
    wa_at: Option<std::time::Instant>,
    /// Reused 2x/1x DIB pair for the strip. GDI handles are isize, so this
    /// keeps `SharedDock: Send` without hand-written unsafe impls.
    paint: PaintSurface,
}

static SHARED: Mutex<Option<SharedDock>> = Mutex::new(None);
// Only the requested worker holds a strong reference. Failed starts naturally
// expire; disabling cancels just that worker (including before HWND creation).
static REQUESTED_WORKER: Mutex<Weak<AtomicBool>> = Mutex::new(Weak::new());
static DOCK_OWNER: Mutex<()> = Mutex::new(());
/// Mirror of `SHARED.hwnd` for callers that must not touch SHARED — re-locking
/// it on a thread that already holds it deadlocks the dock and then the app.
static DOCK_HWND: AtomicIsize = AtomicIsize::new(0);
/// Set by the WinEvent hook whenever a top-level window appeared, vanished,
/// minimized or reordered; the dock thread consumes it.
/// Opt-in counters (`NEXDESK_PERF=1`) that answer "where does the idle CPU go"
/// without a profiler: how many paints, how long they took, and how often the
/// four-second running-app enumeration actually ran.
static PERF_PAINT: AtomicUsize = AtomicUsize::new(0);
static PERF_PAINT_US: AtomicUsize = AtomicUsize::new(0);
static PERF_RUNNING: AtomicUsize = AtomicUsize::new(0);
static PERF_RUNNING_US: AtomicUsize = AtomicUsize::new(0);
static RUNNING_DIRTY: AtomicBool = AtomicBool::new(false);
/// A repaint that the visual fingerprint cannot request on its own — the
/// appearance preset changed under a still picture.
static PAINT_DIRTY: AtomicBool = AtomicBool::new(false);
/// A config reload was requested; consumed once per frame after the message
/// queue drains, so a burst of slider ticks does one reload, not N.
static RELOAD_DIRTY: AtomicBool = AtomicBool::new(false);
static DISPLAY_DIRTY: AtomicBool = AtomicBool::new(false);
/// Mirror of `SharedDock::auto_hide`. The frame loop sizes its idle sleep from
/// it (an armed strip has to notice the pointer reaching the screen edge
/// within ~50 ms) and doing that through SHARED would add a lock per frame.
static AUTOHIDE_ARMED: AtomicBool = AtomicBool::new(true);
/// Day/night, from the same wallpaper luma the webview pages read
/// (`theme_luma`). Every native surface (capsule, preview card, label bubble)
/// now paints one graphite glass independent of the wallpaper, which is what
/// makes them read as the same material; the flag stays because the shell
/// still publishes it and a future surface may want the light plate again.
static TONE_LIGHT: AtomicBool = AtomicBool::new(false);

/// The pages flip to the light plate at the same number; keep it here too so
/// the native surfaces and the flyout never disagree about which half of the
/// wallpaper they are answering to.
pub const TONE_LIGHT_LUMA: u8 = 138;

pub fn set_tone(light: bool) {
    // Deliberately no repaint here: the card belongs to the dock's own thread
    // and a second `UpdateLayeredWindow` from the IPC thread tears it. The next
    // hover repaints it with the new tone, which is soon enough.
    TONE_LIGHT.store(light, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn tone_light() -> bool {
    tone_pin().unwrap_or_else(|| TONE_LIGHT.load(Ordering::SeqCst))
}

/// `NEXDESK_TONE=light|dark` pins the painted surfaces to one palette. A
/// night-dark wallpaper makes the day variant of the preview card, the tooltip
/// and the scroll thumb otherwise unreachable for a screenshot.
#[allow(dead_code)]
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

// ---------------------------------------------------------------------------
// Taskbar-flash attention (HSHELL_FLASH)
// ---------------------------------------------------------------------------
// A new message makes QQ/WeChat call FlashWindowEx: the taskbar button blinks
// but the window title often never changes, so `title_asks_attention` sees
// nothing and the dock dot stayed dark. Explorer's taskbar learns of the flash
// through the shell hook; registering for the same notification is the
// ground-truth signal, independent of title text or tray pixels.
const HSHELL_HIGHBIT: u32 = 0x8000;
const HSHELL_REDRAW: u32 = 6;
/// The bindings expose only the two parts; the shell defines FLASH as their
/// union (0x8006). wParam carries this code, lParam the flashed HWND.
const HSHELL_FLASH: u32 = HSHELL_HIGHBIT | HSHELL_REDRAW;
/// Registered id of the "SHELLHOOK" message; 0 until the dock window registers.
static SHELLHOOK_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

extern "system" {
    fn RegisterShellHookWindow(hwnd: HWND) -> BOOL;
    fn DeregisterShellHookWindow(hwnd: HWND) -> BOOL;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
}

/// Register the dock window for shell-hook notifications, on the dock thread
/// right after the window exists (same place as the WinEvent hook).
fn shellhook_install(hwnd: HWND) {
    let name = wide("SHELLHOOK");
    let id = unsafe { RegisterWindowMessageW(name.as_ptr()) };
    SHELLHOOK_MSG.store(id, Ordering::SeqCst);
    let ok = unsafe { RegisterShellHookWindow(hwnd) };
    crate::blog(&format!("dock: shell hook msg={id} registered={ok}"));
}

fn shellhook_remove(hwnd: HWND) {
    if SHELLHOOK_MSG.load(Ordering::SeqCst) != 0 {
        unsafe {
            let _ = DeregisterShellHookWindow(hwnd);
        }
    }
}

/// Executable path of the process owning `hwnd`, for the pinned-icon fallback
/// (a tray-hidden client flashes a window the running list filters out).
fn exe_of_hwnd(hwnd: isize) -> String {
    extern "system" {
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return String::new();
    }
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h == 0 {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..size as usize])
}

/// Fold a taskbar flash into the strip: the running row whose HWND flashed
/// wins; else the pinned icon for the same exe; else the tray chevron. Returns
/// where it landed (for the log). Pure over the collections so the routing is
/// testable without a live shell.
fn apply_flash(
    running: &mut [NativeRun],
    items: &[NativeItem],
    pinned_flash: &mut [Option<std::time::Instant>],
    tray_flash: &mut Option<std::time::Instant>,
    hwnd: isize,
    exe: &str,
    until: std::time::Instant,
) -> &'static str {
    if let Some(r) = running.iter_mut().find(|r| r.hwnd == hwnd) {
        r.flash_until = Some(until);
        return "running";
    }
    let want = exe_name_of_path(exe);
    if !want.is_empty() {
        let mut hit = false;
        for (i, it) in items.iter().enumerate() {
            if exe_name_of_path(&it.path) == want {
                if let Some(slot) = pinned_flash.get_mut(i) {
                    *slot = Some(until);
                    hit = true;
                }
            }
        }
        if hit {
            return "pinned";
        }
    }
    *tray_flash = Some(until);
    "tray"
}

/// HSHELL_FLASH arrived on the dock thread during the message pump (outside the
/// frame loop's SHARED lock, so locking here is safe). The next frame paints the
/// dot because `busy` already tests flash_until / pinned_flash / tray_flash.
fn handle_shell_flash(flashed: isize) {
    if flashed == 0 {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_millis(6000);
    let exe = exe_of_hwnd(flashed);
    let landed = if let Ok(mut g) = SHARED.lock() {
        if let Some(sh) = g.as_mut() {
            apply_flash(
                &mut sh.running,
                &sh.items,
                &mut sh.pinned_flash,
                &mut sh.tray_flash,
                flashed,
                &exe,
                until,
            )
        } else {
            "no-dock"
        }
    } else {
        "locked"
    };
    crate::blog(&format!("dock: flash hwnd={flashed} exe={exe} -> {landed}"));
}

// ---------------------------------------------------------------------------
// --flash-probe: ground-truth pin for the composed HSHELL_FLASH constant
// ---------------------------------------------------------------------------
// Creates a message-only shell-hook listener plus a throwaway test window,
// flashes the test window's taskbar button, and records which shell-hook codes
// arrive. Touches none of the user's windows: the target is shown minimized
// without activating and destroyed after ~1.5 s. Confirms FlashWindowEx really
// raises HSHELL_FLASH (0x8006) with the flashed HWND in lParam.
#[repr(C)]
struct FlashWInfo {
    cb_size: u32,
    hwnd: HWND,
    flags: u32,
    count: u32,
    timeout: u32,
}

extern "system" {
    fn FlashWindowEx(info: *const FlashWInfo) -> BOOL;
    fn DestroyWindow(hwnd: HWND) -> BOOL;
}

static PROBE_HITS: Mutex<Vec<(u32, isize)>> = Mutex::new(Vec::new());

unsafe extern "system" fn probe_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    let sh = SHELLHOOK_MSG.load(Ordering::SeqCst);
    if sh != 0 && msg == sh {
        if let Ok(mut v) = PROBE_HITS.lock() {
            v.push((wp as u32, lp as isize));
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub fn flash_probe() {
    const FLASHW_TRAY: u32 = 2;
    const FLASHW_STOP: u32 = 0;
    const HWND_MESSAGE: HWND = -3;
    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    const SW_SHOWMINNOACTIVE: i32 = 7;
    let log_path = std::env::temp_dir().join("nextdesktop-flash-probe.log");
    let hinst = get_module_handle_wptr();
    let cls = wide("NextDesktopFlashProbe");
    let wc = WndClassExW {
        cb_size: std::mem::size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: Some(probe_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: 0,
        h_cursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        h_brush_background: 0,
        lpsz_menu_name: std::ptr::null(),
        lpsz_class_name: cls.as_ptr(),
        h_icon_sm: 0,
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    let mut report = format!("flash-probe: class atom={atom}\n");
    if atom == 0 {
        report.push_str("RegisterClassExW FAILED\n");
        let _ = std::fs::write(&log_path, report);
        return;
    }
    let mtitle = wide("probe-listener");
    let listener = unsafe {
        CreateWindowExW(
            0, cls.as_ptr(), mtitle.as_ptr(), 0, 0, 0, 0, 0,
            HWND_MESSAGE, 0, hinst, std::ptr::null_mut(),
        )
    };
    let ttitle = wide("probe-target");
    let target = unsafe {
        CreateWindowExW(
            0, cls.as_ptr(), ttitle.as_ptr(), WS_OVERLAPPEDWINDOW, 0, 0, 320, 200,
            0, 0, hinst, std::ptr::null_mut(),
        )
    };
    unsafe { ShowWindow(target, SW_SHOWMINNOACTIVE) };
    let shname = wide("SHELLHOOK");
    let shid = unsafe { RegisterWindowMessageW(shname.as_ptr()) };
    SHELLHOOK_MSG.store(shid, Ordering::SeqCst);
    let reg = unsafe { RegisterShellHookWindow(listener) };
    report.push_str(&format!(
        "listener={listener} target={target} shellhook_msg={shid} registered={reg}\n"
    ));
    let fi = FlashWInfo {
        cb_size: std::mem::size_of::<FlashWInfo>() as u32,
        hwnd: target,
        flags: FLASHW_TRAY,
        count: 3,
        timeout: 0,
    };
    let flashed = unsafe { FlashWindowEx(&fi) };
    report.push_str(&format!("FlashWindowEx(TRAY,count=3)={flashed}\n"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while std::time::Instant::now() < deadline {
        let mut msg = Msg {
            hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, pt: Point { x: 0, y: 0 },
        };
        while unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let stop = FlashWInfo {
        cb_size: std::mem::size_of::<FlashWInfo>() as u32,
        hwnd: target,
        flags: FLASHW_STOP,
        count: 0,
        timeout: 0,
    };
    unsafe { FlashWindowEx(&stop) };
    let hits = PROBE_HITS.lock().map(|v| v.clone()).unwrap_or_default();
    let saw_flash = hits.iter().any(|(c, h)| *c == HSHELL_FLASH && *h == target);
    let saw_redraw = hits.iter().any(|(c, _)| *c == HSHELL_REDRAW);
    report.push_str(&format!("shell-hook hits (code,lParam): {hits:?}\n"));
    report.push_str(&format!("HSHELL_FLASH(0x{HSHELL_FLASH:X}) for target = {saw_flash}\n"));
    report.push_str(&format!("HSHELL_REDRAW(0x{HSHELL_REDRAW:X}) seen = {saw_redraw}\n"));
    report.push_str(if saw_flash {
        "RESULT: PASS - flash signal confirmed\n"
    } else {
        "RESULT: FAIL - no HSHELL_FLASH for target\n"
    });
    unsafe {
        DeregisterShellHookWindow(listener);
        DestroyWindow(target);
        DestroyWindow(listener);
    }
    let _ = std::fs::write(&log_path, &report);
    println!("{report}");
    crate::blog(&format!("flash-probe done: pass={saw_flash}"));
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

/// Does a tray icon's tooltip name this app?
///
/// The notification-area tooltip is not an app name. QQ puts its account
/// number in it ("QQ: 123456789"), WeChat appends state, and some entries
/// carry the owning window in parentheses. Comparing that raw string against
/// a window title or a pinned label never matched, so every QQ message landed
/// on the tray chevron and QQ's own icon stayed dark — the dot was there, just
/// on the wrong icon. Cut at the first separator, drop a trailing `.exe`, and
/// let either side prefix the other once both are long enough to mean
/// something.
fn tray_names_app(tooltip: &str, candidate: &str) -> bool {
    let norm = |s: &str| -> String {
        let head = s
            .split([':', '：', '(', '（', '|'])
            .next()
            .unwrap_or(s);
        let head = head.trim().to_lowercase();
        head.strip_suffix(".exe").unwrap_or(&head).trim().to_string()
    };
    let (a, b) = (norm(tooltip), norm(candidate));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    // One-character names ("Q") match half the strip; demand two.
    if a.chars().count() < 2 || b.chars().count() < 2 {
        return a == b;
    }
    a == b || a.starts_with(&b) || b.starts_with(&a)
}

/// Fold the watcher's hits into the strip: a title match wins, then the
/// exe behind a running window, then a pinned label or its exe, and anything
/// left over is an app with no icon here at all (the chevron takes it).
fn route_tray_hits(sh: &mut SharedDock, now: std::time::Instant) {
    let hits = TRAY_HITS
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    if hits.is_empty() {
        return;
    }
    // Tray icons repaint in bursts, not on a fixed beat, so the dot has to stay
    // up long enough to be seen between two bursts.
    let until = now + std::time::Duration::from_millis(9000);
    for name in &hits {
        let mut landed = false;
        for r in sh.running.iter_mut() {
            let exe = exe_name_of_path(&r.exe);
            if tray_names_app(name, &r.title) || tray_names_app(name, &exe) {
                r.flash_until = Some(until);
                landed = true;
            }
        }
        if !landed {
            for (i, it) in sh.items.iter().enumerate() {
                let exe = exe_name_of_path(&it.path);
                if tray_names_app(name, &it.name) || tray_names_app(name, &exe) {
                    sh.pinned_flash[i] = Some(until);
                    landed = true;
                }
            }
        }
        if !landed {
            sh.tray_flash = Some(until);
        }
        crate::blog(&format!("dock: tray attention {name:?} -> {}", if landed { "icon" } else { "chevron" }));
    }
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

fn load_native_items() -> Vec<NativeItem> {
    let cfg = crate::dock::load();
    let mut out = Vec::new();
    for it in &cfg.items {
        let has_custom =
            !it.custom_icon.is_empty() && std::path::Path::new(&it.custom_icon).exists();
        let src = crate::dock::item_icon_path(it);
        // An animated custom icon (multi-frame GIF) wins over a still tile.
        if has_custom {
            if let Some((frames, delays)) = crate::dock::custom_icon_anim(src) {
                out.push(NativeItem {
                    name: it.name.clone(),
                    path: it.path.clone(),
                    icon: frames[0].clone(),
                    anim: Some(Anim {
                        frames,
                        delays,
                        start: std::time::Instant::now(),
                        last_idx: 0,
                    }),
                    custom_icon: it.custom_icon.clone(),
                });
                continue;
            }
        }
        let bgra = if has_custom {
            crate::dock::custom_icon_tile(src).or_else(|| crate::dock::icon_png_bgra(&it.icon))
        } else {
            crate::dock::icon_png_bgra(&it.icon)
        };
        if let Some(bgra) = bgra {
            out.push(NativeItem {
                name: it.name.clone(),
                path: it.path.clone(),
                icon: bgra,
                anim: None,
                custom_icon: it.custom_icon.clone(),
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
    let perf = crate::perf_flag();
    let t_apps = std::time::Instant::now();
    let apps = crate::dock::running_apps();
    let apps_len = apps.len();
    let apps_us = t_apps.elapsed().as_micros() as usize;
    // Every handle seen this pass and who owns it. Windows the icon load below
    // skips still belong here — pruning them would cost them their dock slot
    // for one failed icon read.
    let mut alive = std::collections::HashMap::new();
    for app in &apps {
        alive.insert(app.hwnd, app.exe.clone());
    }
    run_order_prune(&alive);
    // One line per change: which window the strip was offered, the exe path it
    // was resolved to, and the cache file that path's icon came from. UWP tiles
    // are hosted by ApplicationFrameHost, so a wrong exe resolution or a stale
    // cache entry is only visible by naming both here.
    let base = |s: &str| {
        std::path::Path::new(s)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let summary = {
        // Sorted: the enumeration order is z-order and reshuffles on its own, so
        // an unsorted join logged a "list changed" line every few seconds for a
        // list that had not changed at all.
        let mut parts = apps
            .iter()
            .map(|a| format!("{}>{}", base(&a.exe), base(&a.icon)))
            .collect::<Vec<_>>();
        parts.sort();
        parts.join(" ")
    };
    static LAST_LIST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    if let Ok(mut g) = LAST_LIST.lock() {
        if g.as_deref() != Some(summary.as_str()) {
            crate::blog(&format!("dock: running[{}] {}", apps.len(), summary));
            *g = Some(summary);
        }
    }
    for app in apps {
        // Load generous 64px sources; painting scales them per settings.
        let Some(icon) = run_icon_bgra(&app.icon) else {
            // A tile with no decodable picture is dropped, which is how an app
            // "disappears from the dock" gets reported. Say which one and where
            // its icon was supposed to come from.
            crate::blog(&format!("dock: no icon for {} (path={})", app.exe, app.icon));
            continue;
        };
        let order = run_order_assign(app.hwnd, &app.exe);
        out.push((
            order,
            NativeRun {
                hwnd: app.hwnd,
                title: app.title,
                icon,
                exe: app.exe.clone(),
                cls: app.cls.clone(),
                flash_until: None,
            },
        ));
    }
    out.sort_by_key(|(order, _)| *order);
    if perf {
        crate::blog(&format!(
            "[perf] enum: windows={} apps={} list={}ms icons={}ms",
            apps_len,
            out.len(),
            apps_us / 1000,
            (t_apps.elapsed().as_micros() as usize).saturating_sub(apps_us) / 1000
        ));
    }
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
/// Mini CPU / memory / disk bars at the head of the system column: three 4px
/// bars, two 3px gaps and a little air either side. The clock text and the
/// column width both shift right by exactly this much.
const GAUGE_W: i32 = 6;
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
/// Pinned-icon custom icon: pick a still/animated image, or clear the override.
const MENU_PIN_ICON: u32 = 132;
const MENU_PIN_ICON_RESET: u32 = 133;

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
    2 * dpix(SYS_INSET, scale)
        + dpix(GAUGE_W, scale)
        + w
        // Air for the pill's right cap: the rounded end was eating the last
        // glyph of the weekday ("周四" lost its right half).
        + dpix(12, scale)
        + if battery {
            dpix(BATT_W + BATT_GAP, scale)
        } else {
            0
        }
}

/// Where the dock *belongs*, in screen-absolute px: (x, y, w, h) of the rest
/// position, regardless of whether the strip is currently tucked away.
///
/// Anything that anchors itself to the dock (the launchpad, flyouts) must use
/// this, not the live window rect: while the strip is tucked the HWND sits one
/// full slide below its home, off the bottom of the display, and a popup placed
/// above *that* lands on the taskbar at the very bottom of the screen.
pub(crate) fn rest_rect() -> Option<(i32, i32, i32, i32)> {
    let guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let sh = guard.as_ref()?;
    if sh.hwnd == 0 {
        return None;
    }
    Some(dock_rect(sh))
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
    sh.hide_delay_ms = st.hide_delay_ms.clamp(200, 5_000);
    sh.reveal_delay_ms = st.reveal_delay_ms.min(3_000);
    AUTOHIDE_ARMED.store(st.auto_hide, Ordering::SeqCst);
    if !st.auto_hide {
        // Turning the feature off mid-tuck must bring the strip all the way
        // back, not leave it parked below the display with no state machine
        // left to move it.
        sh.occluded = false;
        sh.tuck_since = None;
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
    if unsafe { SetWindowPos(sh.hwnd, 0, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) } != 0 {
        sh.win_top = y;
        sh.slide_applied = sh.slide;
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
/// maximized editors both land here — the latter because NextDesktop hides the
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
    if band_in_use(&rc, rest, cap_top, dpix(AUTOHIDE_GRACE_PX, sh.scale)) {
        return true;
    }
    fills_display(&rc, &sh.wa, sh.scale)
}

/// Does `win` fill the display it sits on?
///
/// The bite test alone was one or two pixels short of the truth on a maximized
/// window: with the system bar showing, a maximized window's bottom lands on
/// the *work-area* bottom (above the bar) while the strip rests a few px above
/// that — and Chromium's invisible borders shift the rect again. The result
/// was a full-screen browser with the strip still out. "Nearly the whole width
/// and down to the work-area floor" describes maximized-to-the-desktop for
/// every frame style, which is the case the autohide exists for.
fn fills_display(win: &Rect, wa: &Rect, scale: f32) -> bool {
    let wa_w = (wa.right - wa.left).max(1) as f32;
    let wide = (win.right - win.left) as f32 >= wa_w * 0.9;
    wide
        // It has to *start* at the top: the shell's taskbar is 2560px wide and
        // touches the work-area floor, and tucking for the taskbar would hide
        // the strip permanently on a plain desktop.
        && win.top <= wa.top + dpix(16, scale)
        && win.left <= wa.left + dpix(16, scale)
        && win.right >= wa.right - dpix(16, scale)
        && win.bottom >= wa.bottom - dpix(24, scale)
}

/// Is the foreground window a true full-screen one — a game, a video player, a
/// presentation — rather than merely maximized?
///
/// The difference is where the bottom edge lands: maximized stops on the
/// work-area floor, full screen runs over the system bar to the display's last
/// pixel. A full-screen window is *never* interrupted, not even by a deliberate
/// pointer gesture: someone gaming or presenting has the pointer down there all
/// the time, and a strip sliding over their screen is the intrusion.
fn foreground_fullscreen(sh: &SharedDock) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg == 0 || fg == sh.hwnd || fg == unsafe { GetShellWindow() } {
        return false;
    }
    if unsafe { IsWindowVisible(fg) } == 0 || unsafe { IsIconic(fg) } != 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, &mut pid) };
    if pid == std::process::id() {
        return false;
    }
    let mut rc = Rect::default();
    if unsafe { GetWindowRect(fg, &mut rc) } == 0 {
        return false;
    }
    let slack = dpix(3, sh.scale);
    let wa_w = (sh.wa.right - sh.wa.left).max(1) as f32;
    (rc.right - rc.left) as f32 >= wa_w * 0.98
        && rc.top <= sh.wa.top + slack
        && rc.left <= sh.wa.left + slack
        && rc.right >= sh.wa.right - slack
        && rc.bottom >= sh.mon_bottom - slack
}

/// Is anything other than us sitting on the capsule's own footprint right now?
///
/// `WindowFromPoint` is the honest answer to "if the strip came out here, would
/// it be painted on top of somebody else's window?" — ask it at three points
/// across the capsule band. Our own surfaces (wallpaper, boxes, previews, this
/// strip) and the shell's desktop/taskbar layer do not count.
fn strip_covered(sh: &SharedDock, rest: (i32, i32, i32, i32)) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn WindowFromPoint(pt: Point) -> HWND;
        fn GetAncestor(hwnd: HWND, flags: u32) -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetClassNameW(hwnd: HWND, buf: *mut u16, n: i32) -> i32;
    }
    const GA_ROOT: u32 = 2;
    let (x, y, w, h) = rest;
    let band_top = y + h - dpix(CAP_H + CAP_MARGIN, sh.scale);
    let probe_y = band_top + dpix(CAP_H / 2, sh.scale);
    let me = std::process::id();
    for fx in [0.25f32, 0.5, 0.75] {
        let probe_x = x + (w as f32 * fx) as i32;
        let hit = unsafe { GetAncestor(WindowFromPoint(Point { x: probe_x, y: probe_y }), GA_ROOT) };
        if hit == 0 || hit == sh.hwnd {
            continue;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hit, &mut pid) };
        if pid == 0 || pid == me {
            continue;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(hit, buf.as_mut_ptr(), buf.len() as i32) };
        let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
        ) {
            continue;
        }
        return true;
    }
    false
}

/// `after_ms` is the "how long must this hold" window: the claim has to survive
/// it before the strip moves, so an Alt+Tab or a pointer passing through the
/// bottom of the screen never blinks the strip.
fn should_tuck(
    since: &mut Option<std::time::Instant>,
    claimed: bool,
    now: std::time::Instant,
    after_ms: u64,
) -> bool {
    if !claimed {
        *since = None;
        return false;
    }
    now.duration_since(*since.get_or_insert(now)) >= std::time::Duration::from_millis(after_ms)
}

/// Has the pointer rested long enough in the bottom edge strip to ask for the
/// strip back? `Some(false)` while it is still counting down.
fn edge_dwelt(since: &mut Option<std::time::Instant>, in_edge: bool, need_ms: u64, now: std::time::Instant) -> bool {
    if !in_edge {
        *since = None;
        return false;
    }
    now.duration_since(*since.get_or_insert(now)) >= std::time::Duration::from_millis(need_ms)
}

/// One easing step toward `target`.
///
/// `stalled` means the pump was away long enough that easing would be a visible
/// slow crawl from a stale position — the strip jumps instead, so it can never
/// be caught parked half-way down over the system bar.
fn slide_step(current: i32, target: i32, stalled: bool) -> i32 {
    if current == target || stalled {
        return target;
    }
    let diff = target - current;
    let step = (diff.abs() / 4).max(2).min(diff.abs());
    current + if diff > 0 { step } else { -step }
}

/// One step of the tuck/reveal state machine, run every frame with the live
/// cursor. The work area is re-read here at a slow cadence, so the strip
/// follows a taskbar that appears or hides while the app runs.
///
/// The rules, in priority order:
/// 1. A window that owns the band (maximized, full-screen, or one whose rect
///    runs into the strip) hides the strip outright — the pointer cannot pull
///    it back over that window's chrome.
/// 2. Otherwise the strip only comes out because the pointer asked for it
///    (edge dwell, or pointing at the capsule), and stays out while that ask is
///    fresh. A free band is never an invitation.
fn dock_autohide_tick(sh: &mut SharedDock, cursor: Point, dragging: bool) {
    if sh.hwnd == 0 || dragging {
        // Mid-drag the pointer owns the window position; a tuck animating
        // against it would fight the gesture.
        return;
    }
    let now = std::time::Instant::now();
    // A tick that arrives late means the pump was parked (session locked,
    // machine asleep, thread starved). Ease nothing from a stale position.
    let stalled = sh
        .tick_at
        .map(|t| now.duration_since(t).as_millis() as u64 > AUTOHIDE_SNAP_MS)
        .unwrap_or(false);
    sh.tick_at = Some(now);
    if !sh.auto_hide {
        sh.occluded = false;
        sh.tuck_since = None;
        // Walk it home rather than zeroing `slide`/`slide_applied`: that would
        // strand a strip already tucked below the display with nothing left to
        // move it back.
        sh.slide_target = 0;
    } else {
        // The system bar's grip on the bottom of the screen changes without
        // telling us (auto-hide toggled, bar resized, window snapped under
        // it). Re-read the anchor display now and then; a stale `wa` is what
        // parks the strip on top of the taskbar.
        let wa_stale = sh
            .wa_at
            .map(|t| now.duration_since(t).as_millis() as u64 >= AUTOHIDE_WORKAREA_MS)
            .unwrap_or(true);
        if wa_stale {
            sh.wa_at = Some(now);
            refresh_display(sh);
        }
        let rest = dock_rect(sh);
        let owned = foreground_owns_band(sh, rest);
        let target_before = sh.slide_target;
        let edge = dpix(AUTOHIDE_EDGE_PX, sh.scale);
        // Only the bottom band under the dock's own width wins it back. A
        // full-width edge reveal fired whenever the pointer touched any part
        // of the screen bottom (taskbar, other apps), not just the dock.
        let in_dock_x = cursor.x >= rest.0 && cursor.x <= rest.0 + rest.2;
        // And only the last few px of the *display*, never the band above it:
        // with the system bar showing, the strip's home sits above the bar, so
        // the air right above the bar belongs to the app underneath. Pointing
        // at the taskbar's icons must not summon the dock either.
        let in_edge = cursor.y >= sh.mon_bottom - edge
            && cursor.y < sh.mon_bottom
            && in_dock_x
            && sh.hover_x.is_none();
        // …and it has to rest there. Coming back instantly meant that every
        // pass on the way to the taskbar yanked the strip up under the
        // pointer; `revealDelayMs` is the wait that tells the two apart.
        // The edge only counts when it was armed: a mouse that was already
        // parked on the screen bottom when the strip left (the usual case —
        // it sits on the taskbar) must not summon it back.
        let asking_edge = in_edge && sh.edge_armed;
        let reveal = sh.hover_x.is_some()
            || edge_dwelt(&mut sh.edge_since, asking_edge, sh.reveal_delay_ms, now);
        // Once the strip is out, the pointer being anywhere in its footprint is
        // an ask in itself: `hover_x` only covers the capsule strip, so resting
        // on the plate above the icons (or in the few px of air around it) used
        // to start the hide countdown while the mouse was plainly on the dock.
        let out_now = sh.slide < dpix(24, sh.scale);
        let near = out_now
            && cursor.x >= rest.0
            && cursor.x <= rest.0 + rest.2
            && cursor.y >= rest.1
            && cursor.y <= rest.1 + rest.3;
        // A pointer sitting in the edge strip is asking for the dock, so never
        // *start* a tuck out from under it: the capsule would sweep straight
        // through the cursor and spring back, which reads as a glitch.
        let asking = reveal || asking_edge || near;
        if asking {
            sh.ask_at = Some(now);
        }
        // The strip only ever comes out because the pointer asked for it, and
        // it stays out only while that ask is fresh. Occlusion is a *veto*,
        // never an invitation: reading "the band is free" as "show the dock"
        // is what put it on screen every time some app raised a dialog that
        // did not reach the bottom of the display.
        let asked_recently = sh
            .ask_at
            .map(|t| now.duration_since(t) < std::time::Duration::from_millis(sh.hide_delay_ms))
            .unwrap_or(false);
        // The strip may only come out where nothing else is sitting, and a
        // full-screen app is never intruded on at all — no gesture overrides it.
        // Both are re-evaluated every frame, so a window that slides into the
        // strip's footprint mid-reveal cancels it instead of being painted over.
        //
        // Note what is *not* here: the loose "foreground owns the band" test.
        // A tall floating window whose bottom happens to reach the work-area
        // floor (a chat app, a browser restored almost full) is not covering the
        // strip, yet that test called it a claim and vetoed every reveal, which
        // read as "the dock never comes out". The pointwise probe below is the
        // honest answer.
        let fullscreen = foreground_fullscreen(sh);
        let covered = strip_covered(sh, rest);
        let blocked = fullscreen || covered;
        if blocked && asking && !sh.block_logged {
            sh.block_logged = true;
            crate::blog(&format!(
                "dock autohide: reveal blocked (full={} covered={})",
                fullscreen, covered
            ));
        } else if !asking {
            sh.block_logged = false;
        }
        let tuck = should_tuck(&mut sh.tuck_since, owned && !asking, now, sh.hide_delay_ms)
            || (!owned && !asking && !asked_recently)
            || blocked;
        if tuck {
            if in_edge {
                // It was already there when we left: that is a resting mouse,
                // not a request. Wait for it to leave and come back.
                sh.edge_armed = false;
            }
            // A dwell that begins while the strip is blocked must not count as
            // an ask once the window closes, is restored or moves away.
            sh.edge_since = None;
            sh.ask_at = None;
            sh.slide_target = dock_tuck_offset(sh, rest.1);
        } else if asking || asked_recently {
            sh.slide_target = 0;
        }
        // Otherwise leave `slide_target` alone: the strip keeps whatever state
        // it is in until someone asks for it or a window covers it.
        if sh.slide_target != target_before {
            // Log the actual decision, not the band state: "the band is free"
            // used to be printed as "-> home" and read as a summon it was not.
            crate::blog(&format!(
                "dock autohide: slide {} -> {} (owned={} full={} covered={} asking={} edge={} near={} ask={:?}ms)",
                target_before,
                sh.slide_target,
                owned,
                fullscreen,
                covered,
                asking,
                in_edge,
                near,
                sh.ask_at
                    .map(|t| now.duration_since(t).as_millis() as u64)
            ));
            sh.occluded = owned;
        } else if owned != sh.occluded {
            sh.occluded = owned;
        }
        // Walking away re-arms the edge, including a dock that never tucked.
        if !in_edge {
            sh.edge_armed = true;
        }
    }
    sh.slide = slide_step(sh.slide, sh.slide_target, stalled);
    // Re-place whenever the drawn position and the real window disagree: the
    // slide moved, the rest position moved (work area / width / alignment), or
    // something outside pushed the HWND. Absolute placement means a failed move
    // is retried next tick instead of being acknowledged.
    let (x, rest_y, w, h) = dock_rect(sh);
    let top = rest_y + sh.slide;
    if sh.slide != sh.slide_applied || sh.win_top != top {
        // Preserve the z-order.
        const SWP_NOZORDER: u32 = 0x0004;
        if unsafe { SetWindowPos(sh.hwnd, 0, x, top, w, h, SWP_NOACTIVATE | SWP_NOZORDER) } != 0 {
            sh.win_top = top;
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

/// Screen-point hit test for the flyout guard: a press on a tray key is a
/// panel toggle/switch that the dock's button-up handler owns, so the guard
/// must not treat it as a click-away and hide the panel first.
pub fn tray_key_at_screen(x: i32, y: i32) -> bool {
    extern "system" {
        fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
    }
    let Ok(g) = SHARED.lock() else { return false };
    let Some(sh) = g.as_ref() else { return false };
    let mut wr = Rect::default();
    if unsafe { GetWindowRect(sh.hwnd, &mut wr) } == 0 {
        return false;
    }
    if x < wr.left || x >= wr.right || y < wr.top || y >= wr.bottom {
        return false;
    }
    matches!(hit_test(sh, x - wr.left), Some((Segment::Tray, _)))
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

// ---------------------------------------------------------------------------
// One glass material for every native surface.
// ---------------------------------------------------------------------------

/// Graphite ramp shared by the dock capsule, the hover preview card and the
/// label bubbles. These are the numbers the capsule has always used; the
/// preview card had invented its own opaque ramp (58→10 at alpha 255) and read
/// as a black box sitting next to — not on top of — the same desktop.
///
/// The values live in [`crate::theme`] now, next to the CSS tokens they have to
/// agree with. Aliased here so painter code keeps its short names.
/// The base tone lives in [`crate::theme`] and is read per paint through
/// `theme::glass_top` / `glass_span`, which apply the appearance preset. These
/// aliases are kept only for the parity notes above.
#[allow(dead_code)]
const GLASS_TOP: f32 = crate::theme::GLASS_TOP;
#[allow(dead_code)]
const GLASS_SPAN: f32 = crate::theme::GLASS_SPAN;
/// Glass body opacity. Low enough that the wallpaper's light shows through,
/// high enough that white ink keeps its contrast on a bright backdrop.
/// Only the *base* value lives here — painters read [`glass_alpha`] instead,
/// which applies the appearance preset.
#[allow(dead_code)]
const GLASS_ALPHA: f32 = crate::theme::GLASS_ALPHA;
/// 1px lit rim inside the card's arc (white at ~13%). Base value; painters read
/// [`glass_rim`].
#[allow(dead_code)]
const GLASS_RIM_ALPHA: f32 = crate::theme::GLASS_RIM_ALPHA;

/// Body opacity for the current appearance preset. The painters call these two
/// instead of the bare constants so a material switch reaches the capsule, the
/// hover card and the bubbles without threading a parameter through them.
fn glass_alpha() -> f32 {
    crate::theme::glass_alpha()
}

fn glass_rim() -> f32 {
    crate::theme::glass_rim()
}

/// Ask the dock thread for one fresh frame (appearance preset changed).
pub fn native_force_repaint() {
    PAINT_DIRTY.store(true, Ordering::SeqCst);
}

/// Live dock strip bounds in physical screen pixels: `left, top, right, bottom`.
/// Read by the alignment snapping so a widget or box can line up with the strip.
/// `None` while the native dock is off (`native_set_enabled(false)`).
pub fn dock_window_rect() -> Option<(i32, i32, i32, i32)> {
    let hwnd = {
        let g = SHARED.lock().ok()?;
        g.as_ref()?.hwnd
    };
    if hwnd == 0 {
        return None;
    }
    let mut r = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return None;
    }
    Some((r.left, r.top, r.right, r.bottom))
}

/// Colour of the glass at `t` (0 = top of the surface, 1 = bottom), kept a
/// couple of steps cool so a warm wallpaper cannot tint it brown.
///
/// Tone and cool shift follow the appearance preset as well (`theme::glass_top`
/// / `glass_span` / `glass_cool_*`). Alpha and rim were preset-driven from the
/// start, which made 更实 / 更透 / 跟随壁纸 change how opaque the capsule was but
/// never what colour it read as — the one thing a material switch is for.
fn glass_tone(t: f32) -> (u8, u8, u8) {
    let base = crate::theme::glass_top() + crate::theme::glass_span() * t.clamp(0.0, 1.0);
    (
        base as u8,
        (base + crate::theme::glass_cool_g()) as u8,
        (base + crate::theme::glass_cool_b()) as u8,
    )
}

/// Signed distance to a rounded rect: negative inside, positive outside, 0 on
/// the arc. Both the AA coverage below and the card rim measure use it.
fn round_rect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w * 0.5).min(h * 0.5);
    let qx = (px - (x + w * 0.5)).abs() - (w * 0.5 - r);
    let qy = (py - (y + h * 0.5)).abs() - (h * 0.5 - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Fraction of a pixel covered by a rounded rect (0 outside, 1 inside), from
/// the analytic signed distance. Lets an arc fade over one supersample cell
/// instead of stepping, while the glass keeps one uniform alpha up to the arc.
fn round_rect_cover(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    (0.5 - round_rect_sdf(px, py, x, y, w, h, r)).clamp(0.0, 1.0)
}

// The caller multiplies this by the shape coverage. Signed distance is
// negative inside: only the perimeter catches light, never the whole face.
fn inner_rim(distance: f32, width: f32) -> f32 {
    (1.0 + distance / width).clamp(0.0, 1.0)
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

/// The active theme's ink, resolved per blend. Native text is a coverage mask,
/// so "text colour" is only the RGB the mask is multiplied into — one lookup
/// covers the clock, the gauge values, the media title and the tooltips.
fn ink() -> (u8, u8, u8) {
    crate::theme::ink()
}

/// Secondary ink (date line, labels, condition text).
fn ink_dim() -> (u8, u8, u8) {
    crate::theme::ink_dim()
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
    // Bluetooth snapshot is refreshed on its own background thread; this is a
    // cheap lock-only clone, so it rides the once-a-second tick.
    let bt = crate::platform::bt_devices();
    if bt != sh.bt {
        sh.bt_idx = sh.bt.get(sh.bt_idx)
            .and_then(|selected| bt.iter().position(|d| d.id == selected.id))
            .unwrap_or(0);
        sh.bt = bt;
        sh.clock_rev += 1;
    }
    // CPU / memory / disk: two FFI reads, so once every two seconds is plenty.
    // The revision only bumps when a percentage actually moved, so a steady
    // machine does not repaint the bar for nothing.
    if sh.gauge_at.map(|t| t.elapsed().as_secs() >= 2).unwrap_or(true) {
        sh.gauge_at = Some(std::time::Instant::now());
        let stats = crate::widgets::system_stats();
        let disks = crate::widgets::disk_volumes()
            .into_iter()
            .map(|(drive, percent)| (drive, percent as f32))
            .collect::<Vec<_>>();
        let next = Gauges {
            cpu: stats["cpuPercent"].as_f64().unwrap_or(0.0) as f32,
            mem: stats["memPercent"].as_f64().unwrap_or(0.0) as f32,
            gpu: crate::widgets::gpu_percent().map(|v| v as f32),
            disks,
        };
        if sh.gauges.as_ref() != Some(&next) {
            sh.gauges = Some(next);
            sh.clock_rev += 1;
        }
    }

    // The system column is a rolling preview: the clock face, then one metric
    // at a time (CPU / memory / GPU / disks), so each number gets room and can
    // carry an icon instead of being squeezed into a row of micro bars.
    let page = sh.sys_page;
    if (1..=4).contains(&page) {
        let text = match (page, &sh.gauges) {
            (1, Some(g)) => format!("{:.0}%", g.cpu),
            (2, Some(g)) => format!("{:.0}%", g.mem),
            (3, Some(g)) => format!("{:.0}%", g.gpu.unwrap_or(0.0)),
            (4, Some(g)) => format!(
                "{:.0}%",
                g.disks.first().map(|d| d.1).unwrap_or(0.0)
            ),
            _ => "--".to_string(),
        };
        let label = match page {
            1 => "CPU",
            2 => "MEM",
            3 => "GPU",
            4 => "DISK",
            _ => "",
        };
        let key = format!("{page}|{text}");
        if sh.page_key != key {
            sh.page_key = key;
            sh.page_label = text_mask(label, dpix(8, sh.scale) * 2);
            sh.page_value = text_mask(&text, dpix(22, sh.scale) * 2);
            // Measure the widest value once ("100%") and lay the block out
            // against that. Centring on the live width moved the icon sideways
            // every time a digit changed.
            if sh.page_val_w == 0 {
                sh.page_val_w = text_mask("100%", dpix(22, sh.scale) * 2)
                    .map(|(_, w, _)| w)
                    .unwrap_or(0);
            }
            sh.clock_rev += 1;
        }
    }

    // Bluetooth page: one peripheral at a time, cycling through the snapshot.
    // Battery shows only where the device exposes a standard level; otherwise
    // the value is the live link state.
    if page == 5 {
        let n = sh.bt.len();
        if n == 0 {
            let key = "5|none".to_string();
            if sh.page_key != key {
                sh.page_key = key;
                sh.page_label = text_mask("外设", dpix(8, sh.scale) * 2);
                sh.page_value = text_mask("--", dpix(22, sh.scale) * 2);
                sh.clock_rev += 1;
            }
        } else {
            if sh.bt_idx >= n {
                sh.bt_idx = 0;
            }
            let dev = &sh.bt[sh.bt_idx];
            let value = bt_value(dev);
            let key = format!("5|{}|{}|{value}|{}|{}", dev.id, dev.name, sh.sys_w, sh.scale);
            if sh.page_key != key {
                sh.page_key = key;
                if sh.tip_slot == Some(TRAY_KEYS as u8 + 1) {
                    sh.tip_slot = None;
                    tip_hide();
                }
                let font = dpix(10, sh.scale) * 2;
                let width = (sh.sys_w - dpix(2 * SYS_INSET + 26, sh.scale)).max(1) * 2;
                sh.page_label = bt_name_mask(&dev.name, font, width);
                sh.page_value = text_mask(&value, dpix(18, sh.scale) * 2);
                sh.clock_rev += 1;
            }
        }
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

fn bt_value(d: &crate::platform::BtDevice) -> String {
    if !d.connection_known { return "未知".into(); }
    if !d.connected { return "离线".into(); }
    if d.kind == crate::platform::BtKind::Receiver { return "已插入".into(); }
    match (d.battery, d.battery_source) {
        (Some(v), Some(crate::platform::BtBatterySource::WindowsCached)) => format!("≈{v}%"),
        (Some(v), Some(crate::platform::BtBatterySource::Gatt)) => format!("{v}%"),
        _ => "在线".into(),
    }
}

fn bt_name_mask(name: &str, font: i32, width: i32) -> Option<(Vec<u8>, i32, i32)> {
    let mut chars = name.chars();
    let mut s: String = chars.by_ref().take(40).collect();
    let mut truncated = chars.next().is_some();
    loop {
        let label = if truncated { format!("{s}…") } else { s.clone() };
        let mask = text_mask(&label, font)?;
        if mask.1 <= width { return Some(mask); }
        s.pop()?;
        truncated = true;
    }
}

/// Paint the clock / date / battery block into the supersampled canvas.
/// `cap_y`/`cap_h` are the capsule rect in canvas px, `shared` supplies the
/// pre-rendered text lines (the paint path does no syscalls).
/// Width the CPU / memory / disk bars take out of the clock column, in 2x
/// canvas px, including the gap to the text.
/// One metric face of the rolling preview: a small stroke icon, a caption and a
/// big number. Paging exists to buy room, so the number gets 15px instead of the
/// 11px it could claim inside a crowded row.
fn paint_metric_page(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cap_y: i32,
    cap_h: i32,
    gx0: i32,
    right: i32,
    sh: &SharedDock,
) {
    let u = |v: i32| dpix(v, sh.scale) * 2;
    let (cr, cg, cb) = match sh.sys_page {
        1 => (150u8, 206u8, 255u8),
        2 => (116, 214, 142),
        3 => (186, 160, 255),
        5 => {
            let connected = sh.bt.get(sh.bt_idx).map(|d| d.connected).unwrap_or(false);
            if connected {
                (116, 214, 142)
            } else {
                (120, 128, 140)
            }
        }
        _ => (255, 196, 120),
    };
    // Laid out as one unit and centred in the column: icon, then a caption over
    // a big number. Left-aligned, the number looked dropped beside the icon with
    // two thirds of the capsule left empty.
    let ib = u(16);
    let st = (u(1) as f32).max(1.5);
    let icon_w = if sh.sys_page == 4 {
        u(5) * 4 + u(3) * 3
    } else {
        ib
    };
    let cap_gap = u(6);
    let lh = sh.page_label.as_ref().map(|(_, _, h)| *h).unwrap_or(0);
    let vh = sh.page_value.as_ref().map(|(_, _, h)| *h).unwrap_or(0);
    let tw = sh
        .page_label
        .as_ref()
        .map(|(_, w, _)| *w)
        .unwrap_or(0)
        .max(sh.page_val_w)
        .max(sh.page_value.as_ref().map(|(_, w, _)| *w).unwrap_or(0));
    let block_w = icon_w + cap_gap + tw;
    let block_h = lh + u(2) + vh;
    let ix = (gx0 + ((right - gx0) - block_w) / 2).max(gx0 + u(2));
    let iy = cap_y + (cap_h - ib) / 2;
    let t = st.round() as i32;
    match sh.sys_page {
        1 => {
            // CPU package: square body, pin legs on all four sides. A bare
            // rectangle reads as "a box"; the legs are what makes it a chip.
            let (bx, by, bw2, bh2) = (ix + u(3), iy + u(4), ib - u(6), ib - u(8));
            stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, cr, cg, cb, 215);
            fill_rect_ic(surface, dw, dh, bx + u(3), by + u(3), bw2 - u(6), bh2 - u(6), cr, cg, cb, 60);
            for i in 0..3 {
                let px = bx + u(2) + i as i32 * u(3);
                fill_rect_ic(surface, dw, dh, px, iy + u(1), u(1), u(3), cr, cg, cb, 190);
                fill_rect_ic(surface, dw, dh, px, by + bh2, u(1), u(3), cr, cg, cb, 190);
            }
            let py = by + u(2);
            for _ in 0..2 {
                fill_rect_ic(surface, dw, dh, ix + u(1), py, u(2), u(1), cr, cg, cb, 190);
                fill_rect_ic(surface, dw, dh, bx + bw2, py, u(2), u(1), cr, cg, cb, 190);
            }
        }
        2 => {
            // DIMM stick: long low profile, row of chips, notch at the bottom.
            let (bx, by, bw2, bh2) = (ix, iy + u(5), ib, u(6));
            stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, cr, cg, cb, 210);
            for i in 0..3 {
                fill_rect_ic(surface, dw, dh, bx + u(2) + i as i32 * u(4), by + u(2), u(2), bh2 - u(4), cr, cg, cb, 150);
            }
            fill_rect_ic(surface, dw, dh, bx + bw2 / 2 - u(1), by + bh2 - t, u(2), t + 1, cr, cg, cb, 210);
        }
        3 => {
            // Expansion card: long slot body, metal bracket, one fan ring.
            let (bx, by, bw2, bh2) = (ix, iy + u(4), ib, u(9));
            stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, cr, cg, cb, 210);
            fill_rect_ic(surface, dw, dh, bx, by, t + 1, bh2, cr, cg, cb, 235);
            let (fcx, fcy) = (bx as f32 + u(6) as f32, by as f32 + bh2 as f32 / 2.0);
            ring_ellipse_ic(surface, dw, dh, fcx, fcy, u(3) as f32, u(3) as f32, 1.5, cr, cg, cb, 215);
            fill_rect_ic(surface, dw, dh, fcx as i32, fcy as i32, u(2), u(1), cr, cg, cb, 200);
        }
        5 => {
            // Bluetooth peripheral: a glyph matched to the device role, tinted
            // green when linked and gray when offline.
            let dev = sh.bt.get(sh.bt_idx);
            let connected = dev.map(|d| d.connected).unwrap_or(false);
            let kind = dev
                .map(|d| d.kind)
                .unwrap_or(crate::platform::BtKind::Other);
            let (r, g, b) = if connected { (116, 214, 142) } else { (120, 128, 140) };
            match kind {
                crate::platform::BtKind::Mouse => {
                    // Tall mouse body with a scroll wheel near the top.
                    let bx = ix + u(5);
                    let by = iy + u(2);
                    let bw2 = u(6);
                    let bh2 = ib - u(4);
                    stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, r, g, b, 210);
                    fill_rect_ic(surface, dw, dh, bx + bw2 / 2 - u(1), by + u(3), u(2), u(3), r, g, b, 200);
                    fill_rect_ic(surface, dw, dh, bx + bw2 / 2 - u(1), by + u(7), u(1), u(3), r, g, b, 140);
                }
                crate::platform::BtKind::Keyboard => {
                    // Low body with two rows of key caps.
                    let bx = ix + u(1);
                    let by = iy + u(4);
                    let bw2 = ib - u(2);
                    let bh2 = ib - u(8);
                    stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, r, g, b, 210);
                    for row in 0..2 {
                        let ky = by + u(2) + row * u(3);
                        for i in 0..3 {
                            let kx = bx + u(2) + i * u(3);
                            fill_rect_ic(surface, dw, dh, kx, ky, u(2), u(2), r, g, b, 170);
                        }
                    }
                }
                crate::platform::BtKind::Headset => {
                    // Headband arc over two ear cups.
                    let cx = ix + ib / 2;
                    let cy = iy + u(8);
                    ring_ellipse_ic(surface, dw, dh, cx as f32, cy as f32, u(6) as f32, u(5) as f32, 1.5, r, g, b, 215);
                    fill_rect_ic(surface, dw, dh, ix + u(1), cy - u(2), u(3), u(5), r, g, b, 215);
                    fill_rect_ic(surface, dw, dh, ix + ib - u(4), cy - u(2), u(3), u(5), r, g, b, 215);
                }
                crate::platform::BtKind::Receiver => {
                    // USB dongle: a small body with an antenna slash. It is
                    // deliberately distinct from a mouse — the dongle may serve
                    // either a mouse or a keyboard, and Windows cannot tell.
                    let bx = ix + u(3);
                    let by = iy + u(6);
                    stroke_rect_ic(surface, dw, dh, bx, by, u(10), u(7), t, r, g, b, 210);
                    fill_rect_ic(surface, dw, dh, bx + u(9), by - u(5), u(1), u(5), r, g, b, 210);
                    fill_rect_ic(surface, dw, dh, bx + u(2), by + u(2), u(2), u(2), r, g, b, 180);
                }
                crate::platform::BtKind::Controller => {
                    // Wide pad body with two lower grips and center buttons.
                    let bx = ix + u(2);
                    let by = iy + u(5);
                    let bw2 = ib - u(4);
                    let bh2 = u(6);
                    stroke_rect_ic(surface, dw, dh, bx, by, bw2, bh2, t, r, g, b, 210);
                    fill_rect_ic(surface, dw, dh, ix + u(1), iy + u(8), u(3), u(4), r, g, b, 200);
                    fill_rect_ic(surface, dw, dh, ix + ib - u(4), iy + u(8), u(3), u(4), r, g, b, 200);
                    fill_rect_ic(surface, dw, dh, bx + u(3), by + u(2), u(2), u(2), r, g, b, 180);
                    ring_ellipse_ic(surface, dw, dh, (bx + bw2 - u(3)) as f32, (by + u(3)) as f32, u(1) as f32, u(1) as f32, 1.2, r, g, b, 190);
                }
                crate::platform::BtKind::Other => {
                    // Generic peripheral: outline ring with a state dot.
                    let cx = ix + ib / 2;
                    let cy = iy + ib / 2;
                    ring_ellipse_ic(surface, dw, dh, cx as f32, cy as f32, u(3) as f32, u(3) as f32, 1.5, r, g, b, 220);
                    if connected {
                        fill_rect_ic(surface, dw, dh, cx - u(1), cy - u(1), u(2), u(2), r, g, b, 230);
                    }
                }
            }
        }
        _ => {
            // Disks: one micro bar per fixed volume, filled from the bottom, so
            // the disk face still shows *which* drives are full — the number
            // alone would be the worst one and nothing else.
            let n = sh.gauges.as_ref().map(|g| g.disks.len()).unwrap_or(0).min(4);
            let bw = u(5);
            let gapx = u(3);
            let bh = u(18);
            let by = cap_y + (cap_h - bh) / 2;
            for i in 0..n {
                let percent = sh
                    .gauges
                    .as_ref()
                    .and_then(|g| g.disks.get(i).map(|d| d.1))
                    .unwrap_or(0.0);
                let x = ix + i as i32 * (bw + gapx);
                let (r, gg, b) = if percent > 88.0 {
                    (255, 122, 106)
                } else {
                    (255, 196, 120)
                };
                fill_vbar(surface, dw, dh, x, by, by + bh, bw, 210, 220, 232, 30);
                let filled = ((bh as f32) * (percent.clamp(0.0, 100.0) / 100.0)).round() as i32;
                if filled > 0 {
                    fill_vbar(
                        surface,
                        dw,
                        dh,
                        x,
                        by + bh - filled,
                        by + bh,
                        bw,
                        r,
                        gg,
                        b,
                        230,
                    );
                }
            }
        }
    }

    let tx = ix + icon_w + cap_gap;
    let mut ty = cap_y + (cap_h - block_h) / 2;
    let (dr, dg, db) = ink_dim();
    let (ir, ig, ib) = ink();
    if let Some((cov, tw, th)) = &sh.page_label {
        blend_mask(surface, dw, dh, cov, *tw, *th, tx, ty, dr, dg, db, 225);
        ty += *th + u(2);
    }
    if let Some((cov, tw, th)) = &sh.page_value {
        blend_mask(surface, dw, dh, cov, *tw, *th, tx, ty, ir, ig, ib, 240);
    }
}

fn gauge_shift(sh: &SharedDock) -> i32 {
    dpix(GAUGE_W, sh.scale) * 2
}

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
    let text_x0 = col_x0 * 2 + u(SYS_INSET) + gauge_shift(sh);
    let gx0 = text_x0 - gauge_shift(sh);

    if sh.sys_page > 0 {
        paint_metric_page(surface, dw, dh, cap_y, cap_h, gx0, right, sh);
        return;
    }


    let block_h = match (&sh.clock_mask, &sh.date_mask) {
        (Some((_, _, th)), Some((_, _, dh2))) => *th + gap + *dh2,
        (Some((_, _, th)), None) => *th,
        _ => 0,
    };
    if block_h == 0 {
        return;
    }
    let mut y = cap_y + (cap_h - block_h) / 2;
    // Ink from the active theme: a light theme flips these to dark and the
    // coverage-mask blend does the rest — no painter branch needed.
    let (ir, ig, ib) = ink();
    let (dr, dg, db) = ink_dim();
    let (ar, ag, ab) = crate::theme::accent_soft_rgb();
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
            ir,
            ig,
            ib,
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
        // Right-align the date line to the column's right edge. Left-aligned it
        // ran under the pill's rounded cap and the last glyph ("周四") was half
        // eaten; the reserved width was right, only the anchor was wrong.
        let dx = sx1 * 2 - u(SYS_INSET + 12) - (tw + wd_gap + wd_w);
        blend_mask(surface, dw, dh, cov, *tw, *th, dx, y, dr, dg, db, 220);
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
                ar,
                ag,
                ab,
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
            let (wr, wg, wb) = crate::theme::warn_rgb();
            if let Some((cov, tw, th)) = &sh.weather_temp_mask {
                blend_mask(surface, dw, dh, cov, *tw, *th, wx, wy, wr, wg, wb, 245);
                wy += th + gap;
            }
            if let Some((cov, tw, th)) = &sh.weather_cond_mask {
                blend_mask(surface, dw, dh, cov, *tw, *th, wx, wy, dr, dg, db, 220);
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
        let (ir, ig, ib) = ink();
        blend_mask(
            surface,
            dw,
            dh,
            cov,
            *tw,
            *th,
            cx - tw / 2,
            cy - th / 2,
            ir,
            ig,
            ib,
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

/// Filled rectangle, clipped to the canvas. The dock's hardware glyphs are built
/// from these plus `stroke_rect` / `ring_ellipse`: at 15px a real silhouette
/// (pins, DIMM notch, fan ring, platter stack) still reads as hardware, while
/// stacked bars read as a bar chart.
fn fill_rect_ic(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    for px in x..x + w.max(1) {
        for py in y..y + h.max(1) {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let di = (py as usize * dw as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], r, g, b, a);
        }
    }
}

fn stroke_rect_ic(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    t: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    fill_rect_ic(surface, dw, dh, x, y, w, t, r, g, b, a);
    fill_rect_ic(surface, dw, dh, x, y + h - t, w, t, r, g, b, a);
    fill_rect_ic(surface, dw, dh, x, y, t, h, r, g, b, a);
    fill_rect_ic(surface, dw, dh, x + w - t, y, t, h, r, g, b, a);
}

fn ring_ellipse_ic(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    t: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let x0 = (cx - rx).floor() as i32;
    let x1 = (cx + rx).ceil() as i32;
    let y0 = (cy - ry).floor() as i32;
    let y1 = (cy + ry).ceil() as i32;
    let inner = 1.0 - t / rx.min(ry);
    for px in x0..=x1 {
        for py in y0..=y1 {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let nx = (px as f32 + 0.5 - cx) / rx;
            let ny = (py as f32 + 0.5 - cy) / ry;
            let d = (nx * nx + ny * ny).sqrt();
            if d <= 1.0 && d >= inner {
                let di = (py as usize * dw as usize + px as usize) * 4;
                blend_pixel(&mut surface[di..di + 4], r, g, b, a);
            }
        }
    }
}

/// Filled rounded rectangle, SDF-anti-aliased like the dock's other plates.
fn fill_round_rect(
    surface: &mut [u8],
    dw: i32,
    dh: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    rad: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    for py in y..y + h.max(1) {
        for px in x..x + w.max(1) {
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let cov = round_rect_cover(
                px as f32 + 0.5,
                py as f32 + 0.5,
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                rad as f32,
            );
            if cov > 0.0 {
                let di = (py as usize * dw as usize + px as usize) * 4;
                blend_pixel(&mut surface[di..di + 4], r, g, b, (a as f32 * cov).round() as u8);
            }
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
) {    for px in x..x + w.max(1) {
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
    let cy = cap_y + cap_h * 30 / 100;
    let (r, g, b, a) = (232u8, 240u8, 252u8, 235u8);

    for i in 0..3i32 {
        let kx0 = x0 + cell * i;
        let kx1 = x0 + cell * (i + 1);
        let kcx = (kx0 + kx1) / 2;
        // Rounded pill behind each key: groups the three controls instead of
        // leaving raw triangles floating in the strip.
        let pw = cell - u(8);
        let ph = u(20);
        let px0 = kcx - pw / 2;
        let py0 = cy - ph / 2;
        fill_round_rect(surface, dw, dh, px0, py0, pw, ph, u(6), 94, 110, 130, 56);
        let bar = u(2).max(1);
        match i {
            // |◀ previous
            0 => {
                fill_vbar(surface, dw, dh, kcx - u(8), cy - u(5), cy + u(5), bar, r, g, b, a);
                fill_tri(surface, dw, dh, kcx - u(4), kcx + u(4), cy, u(6), r, g, b, a);
            }
            // ❚❚ pause: two evenly spaced bars, no overlapping play glyph.
            1 => {
                fill_vbar(surface, dw, dh, kcx - u(3), cy - u(5), cy + u(5), bar, r, g, b, a);
                fill_vbar(surface, dw, dh, kcx + u(1), cy - u(5), cy + u(5), bar, r, g, b, a);
            }
            // ▶| next
            _ => {
                fill_tri(surface, dw, dh, kcx + u(4), kcx - u(4), cy, u(6), r, g, b, a);
                fill_vbar(surface, dw, dh, kcx + u(8) - bar, cy - u(5), cy + u(5), bar, r, g, b, a);
            }
        }
    }

    // Title line, left-aligned under the keys and already cut to fit by
    // `refresh_media_text`. No mask means no recognizable player — the keys
    // still work (the command falls back to a broadcast), they just have no
    // label to show.
    if let Some((cov, tw, th)) = &sh.media_mask {
        let ty = cap_y + cap_h * 62 / 100;
        let (dr, dg, db) = ink_dim();
        blend_mask(
            surface,
            dw,
            dh,
            cov,
            *tw,
            *th,
            x0 + u(5),
            ty.min(cap_y + cap_h - th - u(2)),
            dr,
            dg,
            db,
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
    // A slide moves the HWND, not its already-composited pixels.
    sh.fg_hwnd.hash(&mut h);
    sh.items.len().hash(&mut h);
    sh.running.len().hash(&mut h);
    sh.width.hash(&mut h);
    sh.height.hash(&mut h);
    sh.radius.hash(&mut h);
    sh.tray_rev.hash(&mut h);
    sh.clock_rev.hash(&mut h);
    sh.anim_rev.hash(&mut h);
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

    // Capsule. The fill is a flat colour per row, so the straight parts only
    // need the row's two ends — one sqrt per row instead of one per pixel
    // (~400k of them on a 1920-wide strip in the old `in_round_rect` loop).
    // Both ends carry their fractional coverage, and rows inside the corner
    // bands switch to the analytic round-rect coverage so the arc fades in
    // both axes: a per-row span alone still stepped by half a pixel per row
    // after the 2x box filter, which is the staircase the corners used to
    // show.
    let cap_x = u(4);
    let cap_w = w - cap_x * 2;
    let cap_alpha = glass_alpha();
    let radius = shared.radius as f32 * ss;
    let (cap_l, cap_r) = (cap_x as f32, (cap_x + cap_w) as f32);
    for py in cap_y..cap_y + cap_h {
        let ycen = py as f32 + 0.5;
        let dy = (ycen - cap_y as f32).min((cap_y + cap_h) as f32 - ycen);
        let (xl, xr) = if dy < radius {
            let s = (radius * radius - (radius - dy) * (radius - dy))
                .max(0.0)
                .sqrt();
            (cap_l + radius - s, cap_r - radius + s)
        } else {
            (cap_l, cap_r)
        };
        let t = (py - cap_y) as f32 / cap_h as f32;
        let (cr, cg, cb) = glass_tone(t);
        let row = py as usize * w as usize;
        // One pixel of slop on each end so the corner band also covers the
        // half-covered pixels the span rounds away.
        let lo = (xl.floor() as i32 - 1).max(cap_x);
        let hi = (xr.ceil() as i32 + 1).min(cap_x + cap_w);
        let corner = dy < radius + 1.0;
        for px in lo..hi {
            let cov = if corner {
                round_rect_cover(
                    px as f32 + 0.5,
                    ycen,
                    cap_l,
                    cap_y as f32,
                    cap_w as f32,
                    cap_h as f32,
                    radius,
                )
            } else {
                (xr.min(px as f32 + 1.0) - xl.max(px as f32)).clamp(0.0, 1.0)
            };
            if cov <= 0.0 {
                continue;
            }
            let di = (row + px as usize) * 4;
            // Graphite with a couple of steps of cool, so a warm wallpaper still
            // doesn't make it look brown.
            blend_pixel(
                &mut surface[di..di + 4],
                cr,
                cg,
                cb,
                (cap_alpha * cov).round() as u8,
            );
        }
    }

    // Start button: translucent rounded base (also the click target — ULW
    // transparent pixels pass clicks through, so the button needs paint) +
    // a 3×3 rounded-squares logo. Both are coverage-filled: the binary
    // `in_round_rect` test left their 10px arcs visibly stair-stepped.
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
                let cov = round_rect_cover(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    (scx - bw / 2) as f32,
                    (scy - bh / 2) as f32,
                    bw as f32,
                    bh as f32,
                    br,
                );
                if cov > 0.0 {
                    let di = (py as usize * w as usize + px as usize) * 4;
                    blend_pixel(
                        &mut surface[di..di + 4],
                        94,
                        110,
                        130,
                        (90.0 * cov).round() as u8,
                    );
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
                        let cov = round_rect_cover(
                            px as f32 + 0.5,
                            py as f32 + 0.5,
                            (cx2 - sq / 2) as f32,
                            (cy2 - sq / 2) as f32,
                            sq as f32,
                            sq as f32,
                            r as f32,
                        );
                        if cov > 0.0 {
                            let di = (py as usize * w as usize + px as usize) * 4;
                            blend_pixel(
                                &mut surface[di..di + 4],
                                235,
                                242,
                                255,
                                (230.0 * cov).round() as u8,
                            );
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
            let a = if dot_is_lit() { 240u8 } else { 130u8 };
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
                // A 3px dot blinking down to alpha 60 was effectively invisible
                // on a dark bar; keep the off phase faint-but-present.
                let a = if dot_is_lit() { 240u8 } else { 130u8 };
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
                                    let (target, w, h) = (sh.hwnd, sh.width, sh.height);
                                    *mv = Some(st);
                                    drop(mv);
                                    drop(g);
                                    unsafe {
                                        SetWindowPos(target, 0, nx, ny, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                                    }
                                    return 0;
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
            //
            // Take the drag state and DROP the guard before anything else.
            // The old code held `DOCK_MOVE` across the whole block, and the
            // block calls `dock_reposition`, which locks `DOCK_MOVE` again
            // (to skip re-placement mid-drag). `std::sync::Mutex` is not
            // reentrant, so that was a guaranteed self-deadlock on every
            // whole-dock drag — the app froze on the release, and Windows
            // logged `AppHangTransient` for NextDesktop.exe (measured 2026-11-19
            // 00:24, right after "dock: lbtn up"). It also avoided the
            // lock-order inversion with the paint thread, which takes
            // `SHARED` first and `DOCK_MOVE` second.
            let was_dragging = match DOCK_MOVE.lock() {
                Ok(mut mv) => mv.take().is_some(),
                Err(_) => false,
            };
            // Guide lines for the strip (boxes + widgets, not the dock itself).
            // Collected here, before the SHARED lock: `collect` reads the dock's
            // own rect through SHARED, and taking it twice on this thread would
            // be the same self-deadlock this branch was just fixed for.
            let dock_guides = if was_dragging {
                Some(crate::snap::collect(hwnd, "dock"))
            } else {
                None
            };
            if was_dragging {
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
                                // Magnet: if the strip's centre is within reach of
                                // a box or widget centre (or edge), line up with it
                                // instead of stopping wherever the finger let go.
                                if let Some(g) = dock_guides.as_ref() {
                                    if let Some(line) = g.nearest_v(cx) {
                                        custom_x = (line - sh.width / 2)
                                            .clamp(wa.left, (wa.right - sh.width).max(wa.left));
                                    }
                                }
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
                                // Our own panel, not the shell's light-acrylic
                                // popup in the corner of the screen. Reading the
                                // hidden list costs one trip through the shell
                                // flyout, and that trip lands on top of this
                                // panel — so the list is primed in the
                                // background (see `tray_watch::start`) and the
                                // click only ever shows what is already known.
                                sh.tray_flash = None;
                                let (ax, ay) = tray_key_anchor(sh, 0);
                                if crate::tray_watch::json().is_empty() {
                                    crate::tray_watch::refresh();
                                }
                                crate::platform::open_flyout("tray", ax, ay);
                            }
                            1 => {
                                // Our own switcher, not a silent Win+Space. Record
                                // the app in front before the flyout takes focus,
                                // so the panel marks — and switches — the right
                                // window's input method.
                                crate::ime::remember_foreground();
                                let (ax, ay) = tray_key_anchor(sh, 1);
                                crate::platform::open_flyout("ime", ax, ay);
                            }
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
            // Wheel over the system column flips its face instead of the
            // volume: the column is a rolling preview, and a wheel is the
            // fastest way to look at one metric without waiting for the timer.
            let mut over_sys = false;
            if !on_volume {
                if let Ok(mut g) = SHARED.lock() {
                    if let Some(sh) = g.as_mut() {
                        if let Some((sx0, sx1)) = sys_span(sh) {
                            let x = pt.x;
                            if x >= sx0 && x < sx1 {
                                over_sys = true;
                                let step: i32 = if delta > 0 { 1 } else { -1 };
                                let page = sh.sys_page as i32 + step;
                                sh.sys_page = if page < 0 {
                                    5
                                } else {
                                    (page % 6) as u8
                                };
                                // An empty Bluetooth column has nothing to show.
                                if sh.sys_page == 5 && sh.bt.is_empty() {
                                    sh.sys_page = 0;
                                }
                                sh.page_at = Some(std::time::Instant::now());
                                sh.clock_rev += 1;
                            }
                        }
                    }
                }
            }
            if over_sys {
                return 0;
            }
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
            // SetWindowPos 跨 DPI 移动时可同步进入这里；刷新布局不能在此重取 SHARED。
            DISPLAY_DIRTY.store(true, Ordering::SeqCst);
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
        m if m == SHELLHOOK_MSG.load(Ordering::SeqCst) && m != 0 => {
            if wp as u32 == HSHELL_FLASH {
                handle_shell_flash(lp);
            }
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
    fn GetCapture() -> HWND;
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
            menu_append(&mut menu, MF_STRING, MENU_PIN_ICON, "更换图标…");
            let has_custom = SHARED
                .lock()
                .ok()
                .and_then(|g| {
                    g.as_ref()
                        .and_then(|sh| sh.items.get(i))
                        .map(|it| !it.custom_icon.is_empty())
                })
                .unwrap_or(false);
            if has_custom {
                menu_append(&mut menu, MF_STRING, MENU_PIN_ICON_RESET, "恢复默认图标");
            }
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

/// OPENFILENAMEW field order verified against windows-sys 0.61.2
/// (Win32/UI/Controls/Dialogs). Handles are isize here (this crate's HWND alias),
/// pointer-sized on x64, so the repr(C) layout matches the binding's *mut c_void.
#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: isize,
    h_instance: isize,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *mut std::ffi::c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut std::ffi::c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pvreserved: *mut std::ffi::c_void, dwcoinit: u32) -> i32;
    fn CoUninitialize();
}

/// Open a native file picker on a dedicated STA worker thread — the modal dialog
/// would otherwise block the dock's message loop — and apply the chosen image as
/// the pinned item's custom icon (still or animated GIF). Mirrors `shell_open`.
fn pick_custom_icon(item_path: String) {
    std::thread::spawn(move || {
        // COINIT_APARTMENTTHREADED = 0x2: the Explorer-style dialog wants STA.
        let com_ok = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2) } >= 0;
        let picked = unsafe {
            let mut file = vec![0u16; 32768];
            // Filter is pairs of null-terminated strings, double-null terminated;
            // `wide` appends the final null after the literal's trailing one.
            let filter =
                wide("图片与 GIF\0*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp;*.ico\0所有文件\0*.*\0");
            let title = wide("选择 Dock 图标");
            let mut ofn = OpenFileNameW {
                l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
                hwnd_owner: 0,
                h_instance: 0,
                lpstr_filter: filter.as_ptr(),
                lpstr_custom_filter: std::ptr::null_mut(),
                n_max_cust_filter: 0,
                n_filter_index: 1,
                lpstr_file: file.as_mut_ptr(),
                n_max_file: file.len() as u32,
                lpstr_file_title: std::ptr::null_mut(),
                n_max_file_title: 0,
                lpstr_initial_dir: std::ptr::null(),
                lpstr_title: title.as_ptr(),
                // OFN_EXPLORER | FILEMUSTEXIST | PATHMUSTEXIST | NOCHANGEDIR | HIDEREADONLY
                flags: 0x0008_0000 | 0x0000_1000 | 0x0000_0800 | 0x0000_0008 | 0x0000_0004,
                n_file_offset: 0,
                n_file_extension: 0,
                lpstr_def_ext: std::ptr::null(),
                l_cust_data: 0,
                lpfn_hook: std::ptr::null_mut(),
                lp_template_name: std::ptr::null(),
                pv_reserved: std::ptr::null_mut(),
                dw_reserved: 0,
                flags_ex: 0,
            };
            if GetOpenFileNameW(&mut ofn) != 0 {
                let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
                Some(String::from_utf16_lossy(&file[..end]))
            } else {
                None
            }
        };
        if com_ok {
            unsafe { CoUninitialize() };
        }
        if let Some(src) = picked {
            if crate::dock::set_custom_icon(&item_path, &src).is_ok() {
                native_request_config_reload();
            }
        }
    });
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
                let hit = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.running.get(i))
                        .map(|r| (r.exe.clone(), r.cls.clone()))
                };
                if let Some((exe, cls)) = hit {
                    // One program can own several dock icons — a player and its
                    // desktop-lyric overlay are exactly that case. Blocking the
                    // lyric must not take the player with it, so a window entry
                    // is written whenever the exe has another window on the strip.
                    let multi = {
                        let Ok(g) = SHARED.lock() else { return };
                        g.as_ref()
                            .map(|sh| {
                                sh.running.iter().filter(|r| r.exe == exe).count() > 1
                            })
                            .unwrap_or(false)
                    };
                    if multi {
                        crate::blog(&format!("dock: block window {exe} [{cls}]"));
                        let _ = crate::dock::block_window(&exe, &cls);
                    } else {
                        crate::blog(&format!("dock: block app {exe}"));
                        let _ = crate::dock::block_app(&exe);
                    }
                    if let Ok(mut g) = SHARED.lock() {
                        if let Some(sh) = g.as_mut() {
                            if multi {
                                sh.running.retain(|r| !(r.exe == exe && r.cls == cls));
                            } else {
                                sh.running.retain(|r| r.exe != exe);
                            }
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
            let mut cmd = std::process::Command::new("shutdown");
            cmd.args(["/s", "/t", "0"]);
            crate::hide_console(&mut cmd);
            let _ = cmd.spawn();
        }
        MENU_REBOOT => {
            let mut cmd = std::process::Command::new("shutdown");
            cmd.args(["/r", "/t", "0"]);
            crate::hide_console(&mut cmd);
            let _ = cmd.spawn();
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
        MENU_PIN_ICON => {
            if let Some((Segment::Pinned, i)) = ctx {
                let path = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.items.get(i))
                        .map(|it| it.path.clone())
                };
                if let Some(path) = path {
                    pick_custom_icon(path);
                }
            }
        }
        MENU_PIN_ICON_RESET => {
            if let Some((Segment::Pinned, i)) = ctx {
                let path = {
                    let Ok(g) = SHARED.lock() else { return };
                    g.as_ref()
                        .and_then(|sh| sh.items.get(i))
                        .map(|it| it.path.clone())
                };
                if let Some(path) = path {
                    if crate::dock::set_custom_icon(&path, "").is_ok() {
                        native_request_config_reload();
                    }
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

fn dock_thread(cancelled: &AtomicBool) {
    let _owner = DOCK_OWNER.lock().unwrap_or_else(|p| p.into_inner());
    if cancelled.load(Ordering::Acquire) {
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
            anim_rev: 0,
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
    gauges: None,
    bt: Vec::new(),
    bt_idx: 0,
    sys_page: 0,
    page_at: None,
    page_label: None,
    page_value: None,
    page_key: String::new(),
    page_val_w: 0,
    gauge_at: None,
            media_mask: None,
            media_probe_at: None,
            auto_hide: st.auto_hide,
            hide_delay_ms: st.hide_delay_ms.clamp(200, 5_000),
            reveal_delay_ms: st.reveal_delay_ms.min(3_000),
            edge_since: None,
            edge_armed: true,
            occluded: false,
            tuck_since: None,
            ask_at: None,
            block_logged: false,
            slide: 0,
            slide_target: 0,
            slide_applied: 0,
            tick_at: None,
            wa_at: None,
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
        let title = wide("NextDesktop Dock");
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
            return;
        }
        crate::blog(&format!("native dock: hwnd={hwnd}"));
        DOCK_HWND.store(hwnd, Ordering::SeqCst);
        // Out-of-context WinEvent hooks are delivered to this thread's queue,
        // so install them here, where the pump runs.
        wevent_install();
        // Same thread, same reason: the shell posts HSHELL_FLASH here when any
        // window's taskbar button flashes (a new IM message).
        shellhook_install(hwnd);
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

        // Warm the flyout as soon as the bar is on screen — a hover can happen
        // from the second the dock is visible, and a panel whose page has not
        // loaded yet shows a black WebView surface for its first frames (read
        // as "第一次打开圆角发黑"). The 6s post-boot timer in
        // `schedule_flyout_prewarm` is a fallback; this is the real deadline.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(900));
            crate::platform::prewarm_flyout_now();
        });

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
        let run_min = std::time::Duration::from_millis(900);
        let mut next_clock = std::time::Instant::now();
        // Opt-in idle accounting (`NEXDESK_PERF=1`): five-second totals of paint
        // count/cost and running enumerations, so "the dock costs N% of a core"
        // can be split into causes instead of guessed at. The switch is read per
        // report, not here.
        let mut perf_last = std::time::Instant::now();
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
            if cancelled.load(Ordering::Acquire) {
                // The popup windows are pumped by this loop — a visible one
                // left behind when the thread returns would freeze on screen.
                dock_preview_hide();
                tip_hide();
                break;
            }
            let display_changed = DISPLAY_DIRTY.swap(false, Ordering::SeqCst);
            if display_changed {
                crate::platform::monitors::invalidate();
            }
            if RELOAD_DIRTY.swap(false, Ordering::SeqCst) {
                dock_reload_config();
            } else if display_changed {
                dock_refresh_from_config();
            }
            if perf_last.elapsed() >= std::time::Duration::from_secs(5) {
                let p = PERF_PAINT.swap(0, Ordering::Relaxed);
                let us = PERF_PAINT_US.swap(0, Ordering::Relaxed);
                let r = PERF_RUNNING.swap(0, Ordering::Relaxed);
                let rus = PERF_RUNNING_US.swap(0, Ordering::Relaxed);
                // Re-read the flag every window instead of trusting the value
                // cached at thread start: turning the switch on used to require
                // restarting the whole app before the strip printed anything.
                if crate::perf_flag() {
                    crate::blog(&format!(
                        "[perf] dock 5s: paints={p} ({}ms each, {}ms total) running-enum={r} ({}ms each, {}ms total)",
                        us / p.max(1) / 1000,
                        us / 1000,
                        rus / r.max(1) / 1000,
                        rus / 1000
                    ));
                }
                perf_last = std::time::Instant::now();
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
                    let mut screen_cur = None;
                    let mut in_capsule = false;
                    if sh.hwnd != 0 && GetCursorPos(&mut cur) != 0 {
                        // Screen-absolute copy: `ScreenToClient` rewrites `cur`
                        // in place, and the tuck decision needs the real edge.
                        screen_cur = Some(cur);
                        if ScreenToClient(sh.hwnd, &mut cur) != 0 {
                            in_capsule = cur.x >= 0 && cur.x < sh.width && cur.y >= sh.height - dpix(CAP_H + CAP_MARGIN, sh.scale)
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
                        // Advance animated custom icons by wall-clock. The frame
                        // clone is taken inside the closure so the `&mut anim`
                        // borrow ends before `it.icon` is reassigned; anim_rev is
                        // a disjoint field, bumped only on an actual frame change.
                        for it in sh.items.iter_mut() {
                            let next = it.anim.as_mut().and_then(|a| {
                                let total: u64 = a.delays.iter().map(|d| *d as u64).sum();
                                if total == 0 || a.frames.is_empty() {
                                    return None;
                                }
                                let elapsed =
                                    now.duration_since(a.start).as_millis() as u64 % total;
                                let mut acc = 0u64;
                                let mut idx = a.frames.len() - 1;
                                for (i, d) in a.delays.iter().enumerate() {
                                    acc += *d as u64;
                                    if elapsed < acc {
                                        idx = i;
                                        break;
                                    }
                                }
                                if idx != a.last_idx {
                                    a.last_idx = idx;
                                    Some(a.frames[idx].clone())
                                } else {
                                    None
                                }
                            });
                            if let Some(frame) = next {
                                it.icon = frame;
                                sh.anim_rev = sh.anim_rev.wrapping_add(1);
                            }
                        }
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
                        let dragging = DOCK_MOVE.lock().map(|mut m| {
                            if m.is_some() && GetCapture() != hwnd {
                                // Capture can be taken away without a button-up on this HWND.
                                *m = None;
                                RELOAD_DIRTY.store(true, Ordering::SeqCst);
                            }
                            m.is_some()
                        }).unwrap_or(false);
                        // The tick reads the work area itself (it re-reads it
                        // once a second), so a failed GetCursorPos no longer
                        // stops the state machine: a locked session left the
                        // strip frozen mid-slide over the taskbar.
                        let pt = screen_cur.unwrap_or(Point { x: -1, y: -1 });
                        dock_autohide_tick(sh, pt, dragging);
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
                                let bt = (sh.sys_page == 5).then(|| sh.bt.get(sh.bt_idx)).flatten();
                                let (slot, text) = match bt {
                                    Some(d) => {
                                        let source = match d.battery_source {
                                            Some(crate::platform::BtBatterySource::WindowsCached) => "系统缓存 · ",
                                            Some(crate::platform::BtBatterySource::Gatt) => "设备电量 · ",
                                            None => "",
                                        };
                                        let note = d.detail.as_deref().unwrap_or("");
                                        let text = if note.is_empty() {
                                            format!("{source}{} · {}", bt_value(d), d.name)
                                        } else {
                                            format!("{source}{} · {} · {note}", bt_value(d), d.name)
                                        };
                                        (TRAY_KEYS as u8 + 1, text)
                                    }
                                    None => (TRAY_KEYS as u8, clock_tooltip()),
                                };
                                span.map(|(s0, s1)| (slot, text, (s0 + s1) / 2))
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
                let t_run = std::time::Instant::now();
                let mut fresh = load_running_native();
                PERF_RUNNING_US
                    .fetch_add(t_run.elapsed().as_micros() as usize, Ordering::Relaxed);
                PERF_RUNNING.fetch_add(1, Ordering::Relaxed);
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
                        // Throttles itself to one EnumWindows per two seconds.
                        // Run it before the page turn so the rotation decision
                        // sees the current track state.
                        refresh_media_text(sh, false);
                        // Rolling preview: pause while a track is playing
                        // (the transport keys are the point then) and while the
                        // pointer rests on the column, so a wheel scroll does
                        // not fight the timer. The clock face keeps the longest
                        // dwell — a desktop clock that spends 80% of its life
                        // hidden is not a clock.
                        if sh.media_label.is_some() {
                            if sh.sys_page != 0 {
                                sh.sys_page = 0;
                                sh.page_at = Some(std::time::Instant::now());
                                sh.clock_rev += 1;
                            }
                        } else {
                            let dwell = if sh.sys_page == 0 { 8 } else { 3 };
                            let due = sh
                                .page_at
                                .map(|t| t.elapsed().as_secs() >= dwell)
                                .unwrap_or(true);
                            if due {
                                // On the Bluetooth page, cycle through the
                                // paired devices once, then move on to the next
                                // metric instead of looping here forever.
                                if sh.sys_page == 5 && sh.bt.len() > 1 {
                                    let next = (sh.bt_idx + 1) % sh.bt.len();
                                    sh.bt_idx = next;
                                    if next == 0 {
                                        sh.sys_page = (sh.sys_page + 1) % 6;
                                    }
                                } else {
                                    let mut next = (sh.sys_page + 1) % 6;
                                    // No paired peripheral: don't rotate onto
                                    // an empty Bluetooth tile.
                                    if next == 5 && sh.bt.is_empty() {
                                        next = 0;
                                    }
                                    sh.sys_page = next;
                                }
                                sh.page_at = Some(std::time::Instant::now());
                                sh.clock_rev += 1;
                            }
                        }
                        // Built after the turn, so the caption, the colour and
                        // the icon on screen always belong to the same page:
                        // refreshing first meant one second of "CPU" labels
                        // drawn over the memory glyph.
                        refresh_clock_text(sh);
                    }
                }
            }
            // Frame-rate governor: 30fps only while something actually
            // animates. A pointer merely resting on an icon keeps
            // `swell_amp` at 1.0 forever, so testing "swell is non-zero"
            // repainted the whole 2x surface at 30fps for no visual change.
            // Test whether the smoothed value is still moving instead.
            let now = std::time::Instant::now();
            let moving = DOCK_MOVE.lock().map(|m| m.is_some()).unwrap_or(false);
            let (pixels_animated, sliding) = SHARED
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|sh| {
                            let target_x = sh.hover_x.unwrap_or(0) as f32;
                            let target_amp = if sh.hover_x.is_some() { 1.0 } else { 0.0 };
                            let pixels = (sh.swell_x - target_x).abs() > 0.5
                                || (sh.swell_amp - target_amp).abs() > 0.01
                                || sh.drag.is_some()
                                || sh
                                    .running
                                    .iter()
                                    .any(|r| r.flash_until.map(|u| u > now).unwrap_or(false))
                                || sh.pinned_flash.iter().any(|f| f.is_some())
                                || sh.tray_flash.is_some()
                                || sh.items.iter().any(|it| it.anim.is_some());
                            (pixels, sh.slide != sh.slide_target || sh.slide != sh.slide_applied)
                        })
                    })
                    .unwrap_or((false, false));
            let busy = moving || pixels_animated || sliding;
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
                        // A theme change is the one thing the fingerprint cannot
                        // see, so it asks for a frame explicitly.
                        let stale = force_last.elapsed() >= std::time::Duration::from_secs(30)
                            || PAINT_DIRTY.swap(false, Ordering::SeqCst);
                        if pixels_animated || stale || sh.last_stamp != Some(stamp) {
                            sh.last_stamp = Some(stamp);
                            if stale {
                                force_last = std::time::Instant::now();
                            }
                            let t_paint = std::time::Instant::now();
                            paint_dock(sh);
                            PERF_PAINT.fetch_add(1, Ordering::Relaxed);
                            PERF_PAINT_US
                                .fetch_add(t_paint.elapsed().as_micros() as usize, Ordering::Relaxed);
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
        shellhook_remove(hwnd);
        DestroyWindow(hwnd);
        if let Ok(mut g) = SHARED.lock() {
            *g = None;
        }
    }
}

/// Serialize requests without blocking the UI on an old window's teardown.
pub fn native_set_enabled(on: bool) -> Result<String, String> {
    let mut requested = REQUESTED_WORKER.lock().map_err(|e| e.to_string())?;
    if !on {
        if let Some(cancelled) = std::mem::take(&mut *requested).upgrade() {
            cancelled.store(true, Ordering::Release);
        }
        return Ok("Dock 已请求隐藏".into());
    }
    if requested.upgrade().is_some() {
        return Ok("Dock 已启用".into());
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    *requested = Arc::downgrade(&cancelled);
    std::thread::Builder::new()
        .name("nextdesktop-dock-native".into())
        .spawn(move || dock_thread(&cancelled))
        .map_err(|e| e.to_string())?;
    spawn_snapshot_worker();
    spawn_minimize_watch();
    crate::blog("native dock: thread spawned");
    Ok("Dock 已请求显示".into())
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
/// The picture box the thumb window is sized to: DWM preserves aspect, so a
/// window shaped differently from the 218x132 destination would be letter- or
/// pillar-boxed inside it. Sizing the thumb window to the picture itself makes
/// the frame's rounded hole follow it exactly — no faint 90-degree picture
/// corner, no dark letterbox band. (w, h) in destination-relative px.
static PREVIEW_PIC: Mutex<(f32, f32)> = Mutex::new((THUMB_W as f32, THUMB_H as f32));
/// Card size for the current picture: picture box + margin on every side +
/// the title strip. It used to be a fixed 230x170, which turned a short
/// source into a thin strip of picture above a large empty glass band.
static PREVIEW_CARD: Mutex<(i32, i32)> = Mutex::new((PREVIEW_W, PREVIEW_H));
/// Top-left of the picture box inside the card, in 1x px. An icon tile centres
/// its icon in a card that is wider than the icon, so the painter and the thumb
/// window cannot assume `PREVIEW_MARGIN` on both axes.
static PREVIEW_PIC_XY: Mutex<(i32, i32)> = Mutex::new((PREVIEW_MARGIN, PREVIEW_MARGIN));
/// 64x64 BGRA icon for a minimized source. DWM keeps no surface for a
/// minimized window — measured on a live preview, the thumbnail comes back a
/// flat #171717 — so the card shows the app icon instead of an empty picture.
static PREVIEW_ICON: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static PREVIEW_ICONIZED: AtomicBool = AtomicBool::new(false);

/// Last-seen content of a window, captured while it was still on screen.
/// A minimized window has no DWM surface left to thumbnail (measured: flat
/// #171717 or a 160x28 sliver), and PrintWindow on an already-minimized window
/// returns nothing — so the snapshot has to be taken *before* the minimize,
/// periodically, while the window is still visible.
#[derive(Clone)]
struct PreviewSnap {
    w: u32,
    h: u32,
    /// BGRA, box-filtered down to at most 2x the preview picture box.
    px: Vec<u8>,
}
static PREVIEW_SNAPS: std::sync::LazyLock<
    Mutex<std::collections::HashMap<isize, (std::time::Instant, PreviewSnap)>>,
> = std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
/// The snapshot the currently shown preview card draws, if any.
static PREVIEW_SNAP: Mutex<Option<PreviewSnap>> = Mutex::new(None);
static SNAPSHOT_WORKER: AtomicBool = AtomicBool::new(false);
static MINIMIZE_WATCH: AtomicBool = AtomicBool::new(false);
/// Cap on concurrent minimize-moment bursts (Win+D minimizes everything at
/// once); GDI capture is the scarce resource, not the threads.
static MIN_BURSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Windows we already attempted an off-screen cold capture for this session, so
/// a window that refuses to render is not restored over and over.
static COLD_TRIED: std::sync::LazyLock<Mutex<std::collections::HashSet<isize>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

const DWM_TNP_RECT_DESTINATION: u32 = 0x1;
const DWM_TNP_VISIBLE: u32 = 0x8;
const DWM_TNP_SOURCE_CLIENT_AREA_ONLY: u32 = 0x10;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_DONOTROUND: u32 = 1;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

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
// - frame: a ULW layered window, software-rasterized rounded card (same
//   rasterizer as the dock) with the window title on the bottom strip. The
//   ring around the picture is opaque so no backdrop edge can show through
//   the corner notches; only the outer card arc fades via per-pixel alpha.
// - thumb: a plain NON-layered top-level window holding the live DWM
//   thumbnail — DWM refuses layered destinations, so the thumbnail cannot
//   target the frame itself.
// No PrintWindow / GDI capture on the live-thumbnail path: that chain crashed
// ntdll. The minimized-window snapshots below are the one exception, on their
// own thread and via PW_RENDERFULLCONTENT, which DWM renders from the window's
// current visual without a message round-trip to the app.
// ---------------------------------------------------------------------------

unsafe extern "system" fn preview_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        // Clicks fall through the popup to whatever is underneath.
        WM_NCHITTEST => HTTRANSPARENT,
        WM_PAINT => {
            // The thumb window is nothing but a host for the DWM thumbnail, and
            // the card's own glass (frame) sits above it. It used to paint an
            // opaque strip with the window title underneath the picture; that
            // band showed through the translucent card as a black rectangle and
            // is gone — the title is drawn on the card's glass now. The fill
            // here only keeps a late or missing thumbnail from flashing white.
            extern "system" {
                fn BeginPaint(hwnd: isize, ps: *mut std::ffi::c_void) -> isize;
                fn EndPaint(hwnd: isize, ps: *const std::ffi::c_void) -> i32;
                fn FillRect(hdc: isize, rc: *mut std::ffi::c_void, brush: isize) -> i32;
                fn CreateSolidBrush(color: u32) -> isize;
            }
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
            if hdc != 0 {
                // COLORREF 0x00BBGGRR — the bottom of the glass ramp.
                let bg = CreateSolidBrush(0x0019_191C);
                // FillRect dereferences the rect: handing it null faults inside
                // user32 on the first paint after a preview is shown.
                FillRect(hdc, &mut ps.rc as *mut Rect as *mut std::ffi::c_void, bg);
                let _ = DeleteObject(bg);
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
        let title = wide("NextDesktop Dock Preview");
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
            THUMB_H,
            0,
            0,
            h_instance,
            std::ptr::null_mut(),
        );
        if thumb != 0 {
            // The visible rounding is done by the window region applied on
            // every show in `dock_preview_show`; it clips the composited
            // thumbnail picture so the corner triangle reads as
            // glass-over-desktop, not as picture. The attribute call keeps the
            // window out of Win11's shadow-casting rounded frame and stops
            // DWM's 1px border from drawing a light band over the picture.
            preview_corners_round(thumb);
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
    fn GetClientRect(hwnd: HWND, rect: *mut Rect) -> i32;
    fn GetForegroundWindow() -> HWND;
}

/// Keep the thumbnail window out of Win11's rounded-frame treatment: opting
/// into `DWMWCP_ROUND` makes DWM cast a square drop shadow around the window
/// that `DWMWA_NCRENDERING_POLICY` cannot disable (measured on build 26300).
/// DONOTROUND removes the shadow; the visible rounding comes from the window
/// region and the frame's hole. `DWMWA_BORDER_COLOR` = NONE additionally stops
/// DWM painting a 1px light frame over the thumb window's edge.
fn preview_corners_round(hwnd: HWND) {
    let pref: u32 = DWMWCP_DONOTROUND;
    let none: u32 = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const u32 as *const std::ffi::c_void,
            4,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &none as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

fn register_thumbnail(dest: HWND, src: HWND, w: i32, h: i32) -> Option<isize> {
    let mut thumb: isize = 0;
    let hr = unsafe { DwmRegisterThumbnail(dest, src, &mut thumb) };
    if hr != 0 || thumb == 0 {
        crate::blog(&format!(
            "dock preview: DwmRegisterThumbnail hr={hr} src={src}"
        ));
        return None;
    }
    // The thumbnail fills the thumb window's content box (w x h); the frame
    // provides the rounded translucent border and the title strip below.
    let props = DwmThumbnailProps {
        dw_flags: DWM_TNP_RECT_DESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCE_CLIENT_AREA_ONLY,
        rc_destination: [0, 0, w, h],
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

/// Coverage mask of a card title: GDI draws the glyphs white-on-black into a
/// scratch DIB and its luminance becomes the alpha, so text can be blended
/// onto the card's translucent glass. Segoe UI semibold, ellipsized to
/// `width`. The card used to draw this with `DEFAULT_GUI_FONT` — the 1995
/// bitmap face — which is exactly why its label read as a cheap tooltip
/// instead of part of the dock.
fn title_mask(text: &str, width: i32, height: i32, font_px: i32) -> Option<(Vec<u8>, i32, i32)> {
    const DT_SINGLELINE: u32 = 0x20;
    const DT_CENTER: u32 = 0x1;
    const DT_VCENTER: u32 = 0x4;
    const DT_END_ELLIPSIS: u32 = 0x8000;
    const DT_NOPREFIX: u32 = 0x800;
    // DEFAULT_CHARSET: CJK titles must fall back the same way the dock's
    // own labels do.
    const DEFAULT_CHARSET: u32 = 1;
    // Grayscale AA, not ClearType: a subpixel-AA glyph comes back with a colour
    // fringe, and this mask is about to become pure alpha.
    const ANTIALIASED_QUALITY: u32 = 4;
    const VARIABLE_PITCH_FF: u32 = 0x20;
    const FW_SEMIBOLD: i32 = 600;
    const BKMODE_TRANSPARENT: i32 = 1;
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
        ) -> isize;
    }
    if font_px <= 0 {
        return None;
    }
    let (tw, th) = (width.max(1), height.max(1));
    let screen_dc = unsafe { GetDC(0) };
    if screen_dc.is_null() {
        return None;
    }
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return None;
    }
    let face = wide("Segoe UI");
    let font = unsafe {
        CreateFontW(
            font_px,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            ANTIALIASED_QUALITY,
            VARIABLE_PITCH_FF,
            face.as_ptr(),
        )
    };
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
    if bmp == 0 || bits.is_null() || font == 0 {
        unsafe {
            if bmp != 0 {
                let _ = DeleteObject(bmp);
            }
            if font != 0 {
                let _ = DeleteObject(font);
            }
            let _ = DeleteDC(mem);
            ReleaseDC(0, screen_dc);
        }
        return None;
    }
    unsafe {
        let _ = SelectObject(mem, bmp);
        // CreateDIBSection memory is uninitialized — zero it (black).
        std::ptr::write_bytes(bits, 0, (tw * th * 4) as usize);
        let old_font = SelectObject(mem, font);
        SetBkMode(mem, BKMODE_TRANSPARENT);
        SetTextColor(mem, 0x00FFFFFF);
        let text = wide(text);
        let mut tr = Rect {
            left: 0,
            top: 0,
            right: tw,
            bottom: th,
        };
        DrawTextW(
            mem,
            text.as_ptr(),
            text.len() as i32,
            &mut tr as *mut Rect as *mut std::ffi::c_void,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(mem, old_font);
    }
    let data = unsafe { std::slice::from_raw_parts(bits, (tw * th * 4) as usize) };
    let mut cov = vec![0u8; (tw * th) as usize];
    for (i, c) in cov.iter_mut().enumerate() {
        let px = &data[i * 4..i * 4 + 4];
        *c = px[0].max(px[1]).max(px[2]);
    }
    unsafe {
        let _ = DeleteObject(bmp);
        let _ = DeleteObject(font);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    Some((cov, tw, th))
}

/// Draw the 64x64 app icon into the card's picture box, bilinearly scaled to
/// Draw the app icon into the card's icon box at its native 64px size and cut
/// it to the same corner arc the card uses. `dst` is the finished 1x canvas:
/// the dock's icon cache is 64px, so a 1:1 blit is the only crisp option — the
/// old 96px tile upscaled every icon 1.5x and read as a smear.
fn paint_preview_icon_1x(
    dst: &mut [u8],
    dw: i32,
    dh: i32,
    x0: i32,
    y0: i32,
    side: i32,
    radius: f32,
    icon: &[u8],
) {
    const SRC: i32 = 64;
    if icon.len() < (SRC * SRC * 4) as usize || side < 1 {
        return;
    }
    for y in 0..side {
        for x in 0..side {
            let px = x0 + x;
            let py = y0 + y;
            if px < 0 || px >= dw || py < 0 || py >= dh {
                continue;
            }
            let cov = round_rect_cover(
                px as f32 + 0.5,
                py as f32 + 0.5,
                x0 as f32,
                y0 as f32,
                side as f32,
                side as f32,
                radius,
            );
            if cov <= 0.0 {
                continue;
            }
            // 1:1 when the box is 64; anything else samples nearest so a
            // mis-sized tile still lands on whole source pixels.
            let sx = (x * SRC / side).clamp(0, SRC - 1) as usize;
            let sy = (y * SRC / side).clamp(0, SRC - 1) as usize;
            let si = (sy * SRC as usize + sx) * 4;
            let alpha = (icon[si + 3] as f32 * cov).round().clamp(0.0, 255.0) as u8;
            let di = ((py as usize) * dw as usize + px as usize) * 4;
            blend_pixel(
                &mut dst[di..di + 4],
                icon[si + 2],
                icon[si + 1],
                icon[si],
                alpha,
            );
        }
    }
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
    // 3x supersampling: the card is one small surface that is only repainted
    // on hover, so the extra axis buys a genuinely smooth 16px arc. At 2x a
    // binary shape test left four coverage levels after the box filter, which
    // is the staircase every corner of this popup used to show.
    const SS: i32 = 3;
    let ss = SS as f32;
    let (w0, h0) = PREVIEW_CARD
        .lock()
        .ok()
        .map(|g| *g)
        .filter(|g| g.0 > 0 && g.1 > 0)
        .unwrap_or((PREVIEW_W, PREVIEW_H));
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
    let mut surface = unsafe { std::slice::from_raw_parts_mut(bits, (w * h * 4) as usize) };
    surface.fill(0);

    // One material: the card now runs the capsule's own graphite ramp at the
    // capsule's own opacity. It used to be a fixed opaque (58→10) gradient at
    // alpha 255 — a black slab next to the dock, and on a light wallpaper an
    // entirely different palette from every other surface in the app.
    let rs = crate::theme::radius_now();
    let radius = PREVIEW_RADIUS * ss * rs;
    // The band around the picture stays opaque: the thumb window's rounded
    // *region* is a hard, un-antialiased cut, so a photo edge would show a faint
    // right angle through translucent glass. The hole is inset by one css px
    // inside that cut, so this ring covers it, and it fades back to the card's
    // normal opacity after `RING_CSS` px.
    const HOLE_INSET_CSS: f32 = 1.0;
    const RING_CSS: f32 = 2.0;
    let (px0, py0) = PREVIEW_PIC_XY
        .lock()
        .ok()
        .map(|g| *g)
        .unwrap_or((PREVIEW_MARGIN, PREVIEW_MARGIN));
    let hx = (px0 * SS) as f32;
    let hy = (py0 * SS) as f32;
    let hole_r = PREVIEW_HOLE_R * ss * rs;
    let inset = HOLE_INSET_CSS * ss;
    let ring = RING_CSS * ss;
    // The thumb window (and the picture inside it) is the content box DWM
    // will actually paint, top-anchored and horizontally centred; the hole
    // follows the picture exactly, so there are no letterbox bands to mask and
    // all four picture corners are cut by the hole's arc.
    let (cw, chh) = PREVIEW_PIC
        .lock()
        .ok()
        .map(|g| *g)
        .filter(|g| g.0 > 1.0 && g.1 > 1.0)
        .unwrap_or((THUMB_W as f32, THUMB_H as f32));
    let bx = hx + inset;
    let by = hy + inset;
    let bw = cw * SS as f32 - 2.0 * inset;
    let bh = chh * SS as f32 - 2.0 * inset;
    let iconized = PREVIEW_ICONIZED.load(Ordering::SeqCst);
    let icon = if iconized {
        PREVIEW_ICON.lock().ok().and_then(|g| g.clone())
    } else {
        None
    };
    let body_alpha = glass_alpha();
    let rim_alpha = glass_rim();
    for py in 0..h {
        let pyf = py as f32 + 0.5;
        let t = py as f32 / h as f32;
        let sheen = (-((t - 0.18) * 5.0).powi(2)).exp() * 10.0;
        let (cr, cg, cb) = glass_tone(t);
        let row_color = ((cr as f32 + sheen * 0.55) as u8,
                         (cg as f32 + sheen * 0.65) as u8,
                         (cb as f32 + sheen * 0.8) as u8);
        // The DWM thumbnail's fully transparent core was already cleared.
        // Scan the two side bands only; leave a full sample of AA safety.
        let skip = if !iconized && pyf >= by + hole_r + 1.0 && pyf <= by + bh - hole_r - 1.0 {
            let l = ((bx + 1.0).ceil() as i32).clamp(0, w);
            let r = ((bx + bw - 1.0).floor() as i32).clamp(l, w);
            l..r
        } else { 0..0 };
        for px in (0..skip.start).chain(skip.end..w) {
            let pxf = px as f32 + 0.5;
            let d = round_rect_sdf(pxf, pyf, 0.0, 0.0, w as f32, h as f32, radius);
            let card_cov = (0.5 - d).clamp(0.0, 1.0);
            if card_cov <= 0.0 {
                continue;
            }
            let mut alpha = body_alpha;
            if !iconized {
                // The hole's edge fades over one cell so the picture's border
                // stays anti-aliased; just outside it the ring is fully opaque
                // over the thumbnail's hard region cut, then eases back to the
                // glass body.
                let hole_cov = round_rect_cover(pxf, pyf, bx, by, bw, bh, hole_r);
                if hole_cov >= 1.0 {
                    continue;
                }
                let ring_cov =
                    round_rect_cover(pxf, pyf, bx - ring, by - ring, bw + ring * 2.0, bh + ring * 2.0, hole_r + ring);
                alpha = (255.0 * (1.0 - hole_cov)) * ring_cov + body_alpha * (1.0 - ring_cov);
            }
            alpha *= card_cov;
            if alpha <= 0.0 {
                continue;
            }
            let di = (py as usize * w as usize + px as usize) * 4;
            blend_pixel(&mut surface[di..di + 4], row_color.0, row_color.1,
                        row_color.2, alpha.round() as u8);
            let rim = inner_rim(d, ss) * card_cov;
            if rim > 0.0 {
                blend_pixel(
                    &mut surface[di..di + 4],
                    255,
                    255,
                    255,
                    (rim_alpha * rim).round() as u8,
                );
            }
        }
    }

    // The last-seen snapshot is a picture, so it fills the hole here and gets
    // the hole's anti-aliasing from the same coverage field as the glass ring.
    if icon.is_none() {
        if let Ok(g) = PREVIEW_SNAP.lock() {
            if let Some(s) = g.as_ref() {
                paint_preview_snap(&mut surface, w as usize, bx, by, bw, bh, hole_r, s);
            }
        }
    }

    // Box-filter SS×SS -> 1x. Every AA edge above is continuous, so this only
    // has to average — no coverage quantisation survives it.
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
    let out = unsafe { std::slice::from_raw_parts_mut(bits1, (w0 * h0 * 4) as usize) };
    let surface = unsafe { std::slice::from_raw_parts(surface.as_ptr(), (w * h * 4) as usize) };
    let n = (SS * SS) as u32;
    for y in 0..h0 as usize {
        for x in 0..w0 as usize {
            let mut acc = [0u32; 4];
            for sy in 0..SS as usize {
                let base = ((y * SS as usize + sy) * w as usize + x * SS as usize) * 4;
                for sx in 0..SS as usize {
                    for c in 0..4 {
                        acc[c] += surface[base + sx * 4 + c] as u32;
                    }
                }
            }
            let di = (y * w0 as usize + x) * 4;
            for c in 0..4 {
                out[di + c] = (acc[c] / n) as u8;
            }
        }
    }

    // Icon tile: 1:1 on the finished canvas. Drawing it in the supersampled
    // pass would have resampled a 64px source through 3x and back, which is
    // what made the old card's icon look smeared.
    if let Some(icon) = icon {
        paint_preview_icon_1x(
            out,
            w0,
            h0,
            px0,
            py0,
            PREVIEW_ICON_BOX,
            PREVIEW_HOLE_R,
            &icon,
        );
    }

    // Title: the strip is whatever band is left under the picture/icon, and it
    // belongs to the card's glass — no opaque plate behind it.
    let pic_h = chh.round() as i32;
    let strip = (h0 - pic_h - PREVIEW_MARGIN * 2).max(16);
    let strip_top = h0 - PREVIEW_MARGIN - strip;
    let mask_w = (w0 - PREVIEW_PAD_X * 2).max(16);
    let mask_h = (strip - 4).max(12);
    let (cov, tw, th) = match title_mask(&title, mask_w, mask_h, 13) {
        Some(v) => v,
        None => (Vec::new(), 0, 0),
    };
    let tx = (w0 - tw) / 2;
    let ty = strip_top + (strip - th) / 2;
    for y in 0..th {
        for x in 0..tw {
            let a = cov[y as usize * tw as usize + x as usize];
            if a == 0 {
                continue;
            }
            let px = tx + x;
            let py = ty + y;
            if px < 0 || px >= w0 || py < 0 || py >= h0 {
                continue;
            }
            let di = (py as usize * w0 as usize + px as usize) * 4;
            // Light ink on the graphite glass, at a hair under full strength
            // so the title reads as a caption rather than a button label.
            let alpha = (a as f32 * 0.94).round() as u8;
            blend_pixel(&mut out[di..di + 4], 238, 244, 252, alpha);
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

/// Clip the thumb window to the same arc as the frame's hole (`PREVIEW_HOLE_R`,
/// the `hole_r` in `paint_preview_frame`). Measured on a live preview, the
/// region does clip the composited thumbnail picture as well as the window's
/// GDI paint and the shadow DWM casts around it, so the picture itself is
/// rounded rather than merely masked. The region's edge is a hard
/// (un-antialiased) cut; the frame's hole is inset one css px inside it so the
/// opaque ring covers that edge.
fn preview_thumb_round_region(hwnd: HWND, w: i32, h: i32) {
    extern "system" {
        fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, ew: i32, eh: i32) -> isize;
        fn SetWindowRgn(hwnd: HWND, rgn: isize, redraw: i32) -> i32;
        fn DeleteObject(obj: isize) -> i32;
    }
    if w < 1 || h < 1 {
        return;
    }
    unsafe {
        let hole = (PREVIEW_HOLE_R * crate::theme::radius_now()).round() as i32;
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, hole * 2, hole * 2);
        if rgn == 0 {
            return;
        }
        // On success the window owns the region; only free it when the call fails.
        if SetWindowRgn(hwnd, rgn, 1) == 0 {
            let _ = DeleteObject(rgn);
        }
    }
}

/// Size of the picture DWM will show for `hwnd`. A minimized window sits at
/// -32000 with a vestigial client area (Chromium parks its window at 160x28,
/// a plain Win32 window at 0x0), while its real geometry lives in the window
/// placement. Reading the minimized client size made the preview a 218x30
/// strip of the app stretched across a card — and, for a 0x0 client, a single
/// pixel. Use the restored bounds minus the standard frame instead.
fn preview_source_size(hwnd: HWND) -> (f32, f32) {
    #[repr(C)]
    struct WindowPlacement {
        length: u32,
        flags: u32,
        show_cmd: u32,
        pt_min: [i32; 2],
        pt_max: [i32; 2],
        rc_normal: Rect,
    }
    extern "system" {
        fn GetWindowPlacement(hwnd: HWND, wp: *mut WindowPlacement) -> i32;
    }
    let mut cr = Rect::default();
    let client = if unsafe { GetClientRect(hwnd, &mut cr) } != 0 {
        ((cr.right - cr.left) as f32, (cr.bottom - cr.top) as f32)
    } else {
        (0.0, 0.0)
    };
    if unsafe { IsIconic(hwnd) } == 0 && client.0 >= 64.0 && client.1 >= 64.0 {
        return client;
    }
    let mut wp: WindowPlacement = unsafe { std::mem::zeroed() };
    wp.length = std::mem::size_of::<WindowPlacement>() as u32;
    if unsafe { GetWindowPlacement(hwnd, &mut wp) } != 0 {
        let w = wp.rc_normal.right - wp.rc_normal.left - 16;
        let h = wp.rc_normal.bottom - wp.rc_normal.top - 39;
        if w >= 64 && h >= 64 {
            return (w as f32, h as f32);
        }
    }
    if client.0 >= 1.0 && client.1 >= 1.0 {
        return client;
    }
    (16.0, 9.0)
}

/// Whether the source has no live surface worth thumbnailing: minimized, or a
/// Chromium-style window parked off-screen with a vestigial client (measured
/// on WorkBuddy: 160x28 at -32000,-32000). DWM composites that sliver as a
/// thin band of content under an otherwise empty card, so these sources get
/// the icon tile instead.
fn preview_is_icon_tile(hwnd: HWND) -> bool {
    let mut cr = Rect::default();
    let (cw, ch) = if unsafe { GetClientRect(hwnd, &mut cr) } != 0 {
        ((cr.right - cr.left) as f32, (cr.bottom - cr.top) as f32)
    } else {
        (0.0, 0.0)
    };
    unsafe { IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 || cw < 32.0 || ch < 32.0 }
}

/// PW_RENDERFULLCONTENT: DWM renders the window's current visual itself, so a
/// hung or occluded app cannot stall the capture thread.
const PW_RENDERFULLCONTENT: u32 = 2;

fn capture_client_bgra(hwnd: HWND, cw: i32, ch: i32) -> Option<Vec<u8>> {
    extern "system" {
        fn PrintWindow(hwnd: HWND, hdc: *mut std::ffi::c_void, flags: u32) -> i32;
    }
    let screen_dc = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return None;
    }
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: cw,
            bi_height: -ch,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (cw * ch * 4) as u32,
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
        return None;
    }
    let old = unsafe { SelectObject(mem, bmp) };
    let ok = unsafe { PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT) };
    let out = if ok != 0 {
        Some(unsafe { std::slice::from_raw_parts(bits, (cw * ch * 4) as usize) }.to_vec())
    } else {
        None
    };
    unsafe {
        let _ = SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    out
}

/// Grab the window's on-screen rectangle straight from the composed screen.
///
/// GPU-rendered windows (Avalonia's Watt Toolkit, CEF's WeGame) hand
/// `PrintWindow` a blank surface — the content lives in a D3D swap chain GDI
/// cannot read — yet DWM has already composited it to the screen. A screen
/// blit of the window's rect recovers those pixels. Only used as a fallback
/// when `PrintWindow` comes back empty, and only while the window is visible,
/// so an occluding window can bleed in; a slightly overlapped picture still
/// beats an icon tile. The rect is clipped to the virtual screen so a window
/// hanging off an edge does not blit garbage.
fn capture_screen_window(hwnd: HWND) -> Option<(Vec<u8>, u32, u32)> {
    extern "system" {
        fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }
    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;
    const SRCCOPY: u32 = 0x00CC_0020;
    let mut wr = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) } == 0 {
        return None;
    }
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    let left = wr.left.max(vx);
    let top = wr.top.max(vy);
    let right = wr.right.min(vx + vw);
    let bottom = wr.bottom.min(vy + vh);
    let cw = right - left;
    let ch = bottom - top;
    if cw < 64 || ch < 64 {
        return None;
    }
    let screen_dc = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen_dc) };
    if mem.is_null() {
        unsafe {
            ReleaseDC(0, screen_dc);
        }
        return None;
    }
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: cw,
            bi_height: -ch,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: (cw * ch * 4) as u32,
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
        return None;
    }
    let old = unsafe { SelectObject(mem, bmp) };
    let ok = unsafe { BitBlt(mem, 0, 0, cw, ch, screen_dc, left, top, SRCCOPY) };
    let out = if ok != 0 {
        Some((
            unsafe { std::slice::from_raw_parts(bits, (cw * ch * 4) as usize) }.to_vec(),
            cw as u32,
            ch as u32,
        ))
    } else {
        None
    };
    unsafe {
        let _ = SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
    }
    out
}

/// Downscale a full BGRA frame to the preview box and keep it only if it has
/// real content. A blank or predominantly-black presentation is rejected so it
/// never overwrites a good last-seen frame.
fn thumb_from_full(full: &[u8], sw: u32, sh: u32) -> Option<PreviewSnap> {
    if sw < 1 || sh < 1 {
        return None;
    }
    let fit = (THUMB_W as f32 * 2.0 / sw as f32).min(THUMB_H as f32 * 2.0 / sh as f32);
    let tw = ((sw as f32 * fit).round() as u32).max(1);
    let th = ((sh as f32 * fit).round() as u32).max(1);
    let small = box_downscale(full, sw, sh, tw, th);
    let (std, mean, nonblack) = frame_quality(&small);
    // Variation alone lets a cleared GPU surface through: a tiny bright remnant
    // on pure black spikes std while the picture is useless. Reject predominantly
    // black frames so a degraded minimize-moment grab (Avalonia/CEF tear their
    // surface down as they minimize) never overwrites the good snapshot taken
    // while the window was still visible.
    if std < 6.0 || (nonblack < 0.12 && mean < 10.0) {
        return None;
    }
    Some(PreviewSnap { w: tw, h: th, px: small })
}

/// Area-average downscale; the snapshot is only ever shown at preview size, so
/// keeping the full-window pixels would cost memory for detail nobody sees.
fn box_downscale(src: &[u8], sw: u32, sh: u32, tw: u32, th: u32) -> Vec<u8> {
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        let y0 = (y as u64 * sh as u64 / th as u64) as u32;
        let y1 = (((y + 1) as u64 * sh as u64 / th as u64) as u32)
            .max(y0 + 1)
            .min(sh);
        for x in 0..tw {
            let x0 = (x as u64 * sw as u64 / tw as u64) as u32;
            let x1 = (((x + 1) as u64 * sw as u64 / tw as u64) as u32)
                .max(x0 + 1)
                .min(sw);
            let mut sum = [0u64; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = ((yy * sw + xx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += src[i + c] as u64;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            let di = ((y * tw + x) * 4) as usize;
            for c in 0..3 {
                out[di + c] = (sum[c] / n) as u8;
            }
            // The DIB's alpha is whatever the app presented; the card wants an
            // opaque picture.
            out[di + 3] = 255;
        }
    }
    out
}

/// Luma std-dev, mean and non-black fraction in one pass. The blackness metrics
/// catch a cleared GPU surface that the std gate alone would accept.
fn frame_quality(px: &[u8]) -> (f32, f32, f32) {
    let n = (px.len() / 4) as f32;
    if n < 1.0 {
        return (0.0, 0.0, 0.0);
    }
    let mut sum = 0.0f32;
    let mut sum2 = 0.0f32;
    let mut nonblack = 0.0f32;
    for p in px.chunks_exact(4) {
        let l = 0.299 * p[2] as f32 + 0.587 * p[1] as f32 + 0.114 * p[0] as f32;
        sum += l;
        sum2 += l * l;
        if p[0] > 8 || p[1] > 8 || p[2] > 8 {
            nonblack += 1.0;
        }
    }
    let mean = sum / n;
    let std = (sum2 / n - mean * mean).max(0.0).sqrt();
    (std, mean, nonblack / n)
}


fn snapshot_pass() {
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
    }
    /// A thumbnail older than this is re-captured. Nothing on the card is
    /// time-critical — the hover popup streams a live DWM thumbnail and the
    /// snapshot only fills in for windows we cannot stream.
    const SNAP_TTL: std::time::Duration = std::time::Duration::from_secs(120);
    /// Captures per pass. `PrintWindow` of a maximised window plus the
    /// thumbnail resize measured tens of milliseconds each, and the old pass did
    /// every visible window every five seconds — several percent of a core for
    /// images nobody had asked to see. Budgeting two per pass keeps the cache
    /// warm on a rotating basis instead.
    const CAP_PER_PASS: usize = 2;
    let apps = crate::dock::running_apps_loose();
    // Prune dead/stale entries under a brief lock. The capture sweep below must
    // NOT hold the cache lock: PrintWindow on a GPU window can block for many
    // seconds, and holding the lock that long freezes every hover preview
    // (snap_take waits on it) so the card never appears.
    if let Ok(mut cache) = PREVIEW_SNAPS.lock() {
        cache.retain(|h, (at, _)| unsafe { IsWindow(*h) } != 0 && at.elapsed().as_secs() < 600);
    }
    // Which of them actually need a new frame: under the lock, decision only.
    let mut stale: Vec<(isize, i32, i32)> = Vec::new();
    for app in &apps {
        let hwnd = app.hwnd;
        if unsafe { IsIconic(hwnd) } != 0 || unsafe { IsWindowVisible(hwnd) } == 0 {
            continue;
        }
        let mut cr = Rect::default();
        if unsafe { GetClientRect(hwnd, &mut cr) } == 0 {
            continue;
        }
        let (cw, ch) = (cr.right - cr.left, cr.bottom - cr.top);
        if cw < 64 || ch < 64 || cw > 3840 || ch > 2160 {
            continue;
        }
        let fresh = PREVIEW_SNAPS
            .lock()
            .ok()
            .and_then(|c| c.get(&hwnd).map(|(at, _)| at.elapsed() < SNAP_TTL))
            .unwrap_or(false);
        if !fresh {
            stale.push((hwnd, cw, ch));
        }
    }
    for (hwnd, cw, ch) in stale.into_iter().take(CAP_PER_PASS) {
        // PrintWindow first — it reads the window's own surface, so an
        // occluded app still snapshots cleanly. A GPU-rendered window
        // (Avalonia, CEF) hands it a blank frame; the composed screen fallback
        // recovers those pixels so the cache holds content, not an icon tile.
        let snap = capture_client_bgra(hwnd, cw, ch)
            .and_then(|full| thumb_from_full(&full, cw as u32, ch as u32))
            .or_else(|| {
                let s = capture_screen_window(hwnd)
                    .and_then(|(full, sw, sh)| thumb_from_full(&full, sw, sh))?;
                crate::blog(&format!(
                    "preview: screen-fallback src={hwnd} {}x{}",
                    s.w, s.h
                ));
                Some(s)
            });
        if let Some(s) = snap {
            if let Ok(mut cache) = PREVIEW_SNAPS.lock() {
                cache.insert(hwnd, (std::time::Instant::now(), s));
            }
        }
    }
    // Cold capture is deliberately gone. It restored a minimized window
    // off-screen for 600 ms in order to snapshot it, then minimized it again —
    // which is exactly what "软件一启动就把我的窗口放大又缩小" was: every
    // minimized app flashed, animated and vanished, repeatedly. A minimized
    // window we never saw now just shows its icon tile until it is restored
    // normally. Never touch another application's window state for a thumbnail.
    if let Ok(mut tried) = COLD_TRIED.lock() {
        // Bookkeeping kept for the snapshots that already exist; nothing is
        // restored any more.
        tried.clear();
    }
    if let Ok(mut cache) = PREVIEW_SNAPS.lock() {
        while cache.len() > 32 {
            let oldest = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(h, _)| *h);
            match oldest {
                Some(h) => {
                    cache.remove(&h);
                }
                None => break,
            }
        }
    }
}

fn spawn_snapshot_worker() {
    if SNAPSHOT_WORKER.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("nextdesktop-preview-snaps".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            loop {
                snapshot_pass();
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        })
        .ok();
}

/// Watch for visible→minimized transitions and grab a frame during the
/// minimize animation, while the window still has a renderable surface. The
/// 5 s snapshot pass only sees windows that are still up; an app minimized
/// between passes would otherwise fall back to an icon tile until restored.
fn spawn_minimize_watch() {
    if MINIMIZE_WATCH.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("nextdesktop-preview-minwatch".into())
        .spawn(|| {
            extern "system" {
                fn IsWindow(hwnd: isize) -> i32;
                fn IsIconic(hwnd: isize) -> i32;
            }
            let mut prev: std::collections::HashMap<isize, bool> = std::collections::HashMap::new();
            // Last client size seen while the window was still visible. Once a
            // window is iconic GetClientRect returns 0x0, so the capture must
            // reuse the size we recorded before the minimize, not query it after.
            let mut sizes: std::collections::HashMap<isize, (i32, i32)> =
                std::collections::HashMap::new();
            let mut list: Vec<isize> = Vec::new();
            let mut refreshed = std::time::Instant::now() - std::time::Duration::from_secs(2);
            loop {
                std::thread::sleep(std::time::Duration::from_millis(25));
                // The full running-apps walk (exe paths, UWP children) is too
                // costly for a 40 Hz tick; refresh the watch list at 1 Hz and
                // only call the cheap IsIconic in between.
                if refreshed.elapsed() >= std::time::Duration::from_secs(1) {
                    list = crate::dock::running_apps_loose()
                        .iter()
                        .map(|a| a.hwnd)
                        .collect();
                    refreshed = std::time::Instant::now();
                }
                for &hwnd in &list {
                    if unsafe { IsWindow(hwnd) } == 0 {
                        continue;
                    }
                    let iconic = unsafe { IsIconic(hwnd) } != 0;
                    if !iconic {
                        let mut cr = Rect::default();
                        if unsafe { GetClientRect(hwnd, &mut cr) } != 0 {
                            let cw = cr.right - cr.left;
                            let ch = cr.bottom - cr.top;
                            if cw >= 64 && ch >= 64 {
                                sizes.insert(hwnd, (cw, ch));
                            }
                        }
                    }
                    let was = prev.insert(hwnd, iconic).unwrap_or(iconic);
                    if iconic && !was && MIN_BURSTS.load(Ordering::SeqCst) < 3 {
                        let sz = sizes.get(&hwnd).copied();
                        MIN_BURSTS.fetch_add(1, Ordering::SeqCst);
                        std::thread::spawn(move || {
                            capture_minimize_moment(hwnd, sz);
                            MIN_BURSTS.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                }
                prev.retain(|h, _| unsafe { IsWindow(*h) } != 0);
                sizes.retain(|h, _| unsafe { IsWindow(*h) } != 0);
            }
        })
        .ok();
}

/// Burst-capture a window that just started minimizing. `sz` is the client size
/// recorded while the window was still visible — an iconic window reports a 0x0
/// client rect, so we must print into the remembered size. `PrintWindow` renders
/// the window's own content even when minimized. The first frame with real
/// content wins; later frames shrink and fade as the animation runs.
fn capture_minimize_moment(hwnd: isize, sz: Option<(i32, i32)>) {
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
    }
    let (cw, ch) = match sz {
        Some((w, h)) if w >= 64 && h >= 64 && w <= 3840 && h <= 2160 => (w, h),
        _ => {
            let mut cr = Rect::default();
            if unsafe { GetClientRect(hwnd, &mut cr) } == 0 {
                return;
            }
            (cr.right - cr.left, cr.bottom - cr.top)
        }
    };
    if cw < 64 || ch < 64 || cw > 3840 || ch > 2160 {
        return;
    }
    crate::blog(&format!("preview: minimize-moment trigger src={hwnd} {cw}x{ch}"));
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(400) {
        if unsafe { IsWindow(hwnd) } == 0 {
            return;
        }
        let snap = capture_client_bgra(hwnd, cw, ch)
            .and_then(|full| thumb_from_full(&full, cw as u32, ch as u32))
            .or_else(|| {
                capture_screen_window(hwnd)
                    .and_then(|(full, sw, sh)| thumb_from_full(&full, sw, sh))
            });
        if let Some(s) = snap {
            let (tw, th) = (s.w, s.h);
            if let Ok(mut cache) = PREVIEW_SNAPS.lock() {
                cache.insert(hwnd, (std::time::Instant::now(), s));
            }
            crate::blog(&format!(
                "preview: minimize-moment captured src={hwnd} {tw}x{th}"
            ));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    crate::blog(&format!("preview: minimize-moment blank src={hwnd} (no content frame)"));
}

fn snap_take(hwnd: isize) -> Option<PreviewSnap> {
    let cache = PREVIEW_SNAPS.lock().ok()?;
    let (at, snap) = cache.get(&hwnd)?;
    // A snapshot older than this is dropped, so a window minimized long ago
    // falls back to the icon tile instead of a stale picture.
    if at.elapsed().as_secs() >= 600 {
        return None;
    }
    Some(snap.clone())
}

/// Blit the last-seen snapshot into the card's rounded hole, bilinearly scaled
/// and cut to the same arc the live picture uses. `surface` is the
/// supersampled BGRA canvas of `paint_preview_frame`.
fn paint_preview_snap(
    surface: &mut [u8],
    w: usize,
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
    hole_r: f32,
    snap: &PreviewSnap,
) {
    if bw < 1.0 || bh < 1.0 || snap.px.len() < (snap.w * snap.h * 4) as usize {
        return;
    }
    let sw = snap.w as f32;
    let sh = snap.h as f32;
    let sample = |x: usize, y: usize, c: usize| snap.px[(y * snap.w as usize + x) * 4 + c] as f32;
    let ox = bx as usize;
    let oy = by as usize;
    let mut yy = 0usize;
    while (yy as f32) < bh {
        let mut xx = 0usize;
        while (xx as f32) < bw {
            let cover = round_rect_cover(bx + xx as f32 + 0.5, by + yy as f32 + 0.5, bx, by, bw, bh, hole_r);
            if cover <= 0.0 {
                xx += 1;
                continue;
            }
            let u = ((xx as f32 + 0.5) / bw) * sw - 0.5;
            let v = ((yy as f32 + 0.5) / bh) * sh - 0.5;
            let fx = u - u.floor();
            let fy = v - v.floor();
            let x0 = u.floor().clamp(0.0, sw - 1.0) as usize;
            let x1 = (u.floor() + 1.0).clamp(0.0, sw - 1.0) as usize;
            let y0 = v.floor().clamp(0.0, sh - 1.0) as usize;
            let y1 = (v.floor() + 1.0).clamp(0.0, sh - 1.0) as usize;
            let mut px = [0u8; 4];
            for c in 0..4 {
                let top = sample(x0, y0, c) * (1.0 - fx) + sample(x1, y0, c) * fx;
                let bot = sample(x0, y1, c) * (1.0 - fx) + sample(x1, y1, c) * fx;
                px[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
            let alpha = (255.0 * cover).round().clamp(0.0, 255.0) as u8;
            let di = ((oy + yy) * w + ox + xx) * 4;
            blend_pixel(&mut surface[di..di + 4], px[2], px[1], px[0], alpha);
            xx += 1;
        }
        yy += 1;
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
    // DWM fits the source into the destination preserving aspect. Make the
    // thumb window exactly that content box (top-anchored, horizontally
    // centred) so the picture fills it edge-to-edge: the frame's rounded hole
    // then follows the same box, and the corner notches are part of the
    // frame's dense ring (no opaque sliver, no letterbox band).
    // A minimized window — or one parked off-screen with a vestigial
    // client — has no surface worth thumbnailing, so its card is drawn from
    // the last-seen snapshot, or an icon tile sized to PREVIEW_ICON_BOX when
    // the window was never seen on screen.
    let iconic = preview_is_icon_tile(run.hwnd);
    // A minimized window with a last-seen snapshot gets a picture card drawn
    // from the cache; only a window we never saw on screen falls back to the
    // icon tile.
    let snap = if iconic { snap_take(run.hwnd) } else { None };
    let icon_tile = iconic && snap.is_none();
    PREVIEW_ICONIZED.store(icon_tile, Ordering::SeqCst);
    if let Ok(mut g) = PREVIEW_ICON.lock() {
        *g = if icon_tile { Some(run.icon.clone()) } else { None };
    }
    if let Ok(mut g) = PREVIEW_SNAP.lock() {
        *g = snap.clone();
    }
    let (cw, ch) = if icon_tile {
        (PREVIEW_ICON_BOX as f32, PREVIEW_ICON_BOX as f32)
    } else {
        let (aw, ah) = match &snap {
            Some(s) => (s.w as f32, s.h as f32),
            None => preview_source_size(run.hwnd),
        };
        let fit = (THUMB_W as f32 / aw).min(THUMB_H as f32 / ah);
        (
            (aw * fit).clamp(MIN_PIC, THUMB_W as f32),
            (ah * fit).clamp(MIN_PIC, THUMB_H as f32),
        )
    };
    if let Ok(mut g) = PREVIEW_PIC.lock() {
        *g = (cw, ch);
    }
    let tw = cw.round() as i32;
    let th = ch.round() as i32;
    // A picture card hugs its picture; an icon card is at least
    // `PREVIEW_ICON_CARD_W` so the window title is not ellipsized to "LM St…",
    // and the icon centres in whatever width that leaves.
    let card_w = if icon_tile {
        (tw + PREVIEW_MARGIN * 2).max(PREVIEW_ICON_CARD_W)
    } else {
        tw + PREVIEW_MARGIN * 2
    };
    // The title band is part of the card's glass, so it is sized here and the
    // painter reads it back out of the card height.
    let strip = if icon_tile { PREVIEW_ICON_STRIP } else { THUMB_STRIP };
    let card_h = th + strip + PREVIEW_MARGIN * 2;
    let pic_x = (card_w - tw) / 2;
    let pic_y = PREVIEW_MARGIN;
    if let Ok(mut g) = PREVIEW_PIC_XY.lock() {
        *g = (pic_x, pic_y);
    }
    if let Ok(mut g) = PREVIEW_CARD.lock() {
        *g = (card_w, card_h);
    }
    let x = (dock_cx - card_w / 2).clamp(wa.left + 4, (wa.right - card_w - 4).max(wa.left + 4));
    // dock_top is passed in by the caller: the dwell handler already runs
    // inside SHARED.lock(), and re-locking it here is a same-thread
    // std::sync::Mutex re-entry — a permanent deadlock that froze the whole
    // app on the first hover preview.
    let y = dock_top - PREVIEW_GAP - card_h;
    unsafe {
        if iconic {
            // Nothing to thumbnail; a visible thumb window would paint an
            // empty picture over the icon tile.
            ShowWindow(thumb_win, 0);
        } else {
            // Thumb first, frame last: both are topmost and HWND_TOP(0) raises
            // the last one positioned, so the frame ends up ABOVE the thumb.
            // Its rounded hole lets the picture through while the corner
            // notches mask the thumbnail's square corners.
            SetWindowPos(
                thumb_win,
                0,
                x + pic_x,
                y + pic_y,
                tw,
                th,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            // Clip the picture to the hole's own arc; the frame's hole is inset
            // one px so the dense ring hides this hard region edge. The window
            // itself must stay DONOTROUND (see `preview_corners_round`) or DWM
            // casts a square shadow.
            preview_thumb_round_region(thumb_win, tw, th);
        }
        SetWindowPos(
            frame,
            0,
            x,
            y,
            card_w,
            card_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    // Paint after the frame has its final size: ULW carries the surface size.
    paint_preview_frame();
    unsafe {
        // Repaint the thumb pane: it is only a backdrop for the live picture,
        // and the title it used to carry now lives on the card's glass.
        InvalidateRect(thumb_win, std::ptr::null(), 1);
    }
    unregister_thumbnail();
    if !iconic {
        register_thumbnail(thumb_win, run.hwnd, tw, th);
    }
    PREVIEW_SRC_HWND.store(run.hwnd, Ordering::SeqCst);
    crate::blog("dock preview: settled at final position");
}

fn dock_preview_hide() {
    unregister_thumbnail();
    PREVIEW_SRC_HWND.store(0, Ordering::SeqCst);
    if let Ok(mut g) = PREVIEW_SNAP.lock() {
        *g = None;
    }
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
const TIP_CLASS: &str = "NextDesktopDockTip";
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
    let title = wide("NextDesktop Dock Label");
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
    // Same material as the capsule and the preview card, and coverage-filled:
    // a binary rounded-rect test here left the corners visibly stepped.
    let radius = dpix(9, scale) * 2;
    let rim_px = 2.0 * scale;
    let alpha = glass_alpha();
    let rim_alpha = glass_rim();
    for py in 0..h {
        let yf = py as f32 + 0.5;
        let (cr, cg, cb) = glass_tone(yf / h as f32);
        for px in 0..w {
            let xf = px as f32 + 0.5;
            let d = round_rect_sdf(xf, yf, 0.0, 0.0, w as f32, h as f32, radius as f32);
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let di = (py as usize * w as usize + px as usize) * 4;
            blend_pixel(
                &mut canvas[di..di + 4],
                cr,
                cg,
                cb,
                (alpha * cov).round() as u8,
            );
            let rim = inner_rim(d, rim_px) * cov;
            if rim > 0.0 {
                blend_pixel(
                    &mut canvas[di..di + 4],
                    255,
                    255,
                    255,
                    (rim_alpha * rim).round() as u8,
                );
            }
        }
    }
    let (ir, ig, ib) = ink();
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
                    .all(|(a, b)| {
                        a.path == b.path && a.name == b.name && a.custom_icon == b.custom_icon
                    });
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
    if hwnd == 0 {
        // Covers a settings edit between the initial config read and HWND creation.
        RELOAD_DIRTY.store(true, Ordering::SeqCst);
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
    #[test]
    fn only_tuck_after_continuous_occlusion() {
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let later = |ms| t + Duration::from_millis(ms);
        let mut since = None;
        let need = 1200;
        assert!(!super::should_tuck(&mut since, true, t, need));
        assert!(!super::should_tuck(&mut since, true, later(1199), need));
        assert!(super::should_tuck(&mut since, true, later(1200), need));
        assert!(!super::should_tuck(&mut since, false, later(1201), need));
        assert!(!super::should_tuck(&mut since, true, later(1202), need));
        assert!(!super::should_tuck(&mut since, false, later(2390), need));
        assert!(!super::should_tuck(&mut since, true, later(2402), need));
        // A shorter window from the settings card is honoured the same way.
        let mut quick = None;
        assert!(!super::should_tuck(&mut quick, true, later(3000), 300));
        assert!(super::should_tuck(&mut quick, true, later(3300), 300));
    }

    /// The edge reveal has to wait, and a pointer that just passes through the
    /// bottom strip must not count as asking for the dock.
    #[test]
    fn the_edge_reveal_waits_for_the_pointer_to_rest() {
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let later = |ms| t + Duration::from_millis(ms);
        let mut since = None;
        assert!(!super::edge_dwelt(&mut since, true, 350, t));
        assert!(!super::edge_dwelt(&mut since, true, 350, later(349)));
        assert!(super::edge_dwelt(&mut since, true, 350, later(350)));
        // Leaving the strip cancels the wait: a pass-through never fires.
        assert!(!super::edge_dwelt(&mut since, false, 350, later(351)));
        assert!(!super::edge_dwelt(&mut since, true, 350, later(352)));
        assert!(!super::edge_dwelt(&mut since, true, 350, later(700)));
        assert!(super::edge_dwelt(&mut since, true, 350, later(703)));
        // Zero means "no wait" (the setting allows it).
        let mut off = None;
        assert!(super::edge_dwelt(&mut off, true, 0, later(1000)));
    }

    /// The strip may ease, but it must never be left parked between "home" and
    /// "tucked": that is the state that painted it across the system bar.
    #[test]
    fn the_slide_eases_but_always_lands_on_the_target() {
        // Easing walks all the way in a couple of dozen frames without
        // overshooting…
        let mut v = 0;
        let mut steps = 0;
        while v != 142 {
            v = super::slide_step(v, 142, false);
            steps += 1;
            assert!(v <= 142, "the slide overshot its target");
            assert!(steps < 40, "the slide never landed on its target");
        }
        // …and it is fast enough that a tuck is not a visible crawl.
        assert!(steps < 20, "easing took {steps} frames");
        // …never moves less than 2px (a 1px crawl looks frozen)…
        assert_eq!(super::slide_step(140, 142, false), 142);
        // …and snaps after a stalled tick instead of resuming from the stale
        // position over several hundred ms.
        assert_eq!(super::slide_step(61, 142, true), 142);
        assert_eq!(super::slide_step(61, 0, true), 0);
        assert_eq!(super::slide_step(0, 0, true), 0);
    }

    /// A maximized window's bottom lands on the work-area bottom, which can sit
    /// below the capsule top — or, with a visible taskbar, a couple of px above
    /// it. Either way it is "the whole desktop" and must own the band.
    #[test]
    fn a_maximized_window_owns_the_band_even_when_its_bottom_lands_short() {
        let work = wa(0, 0, 2560, 1408);
        // Plain maximize to the work area.
        assert!(super::fills_display(&wa(0, 0, 2560, 1408), &work, 1.0));
        // Chromium's invisible borders hang past the display edges.
        assert!(super::fills_display(&wa(-8, -8, 2568, 1416), &work, 1.0));
        // A restored window that is merely large is not maximized.
        assert!(!super::fills_display(&wa(271, 144, 2478, 1344), &work, 1.0));
        // Nor is a tall window that only covers the left half.
        assert!(!super::fills_display(&wa(0, 0, 1200, 1408), &work, 1.0));
        // A window that stops well above the work-area floor is not filling it.
        assert!(!super::fills_display(&wa(0, 0, 2560, 1200), &work, 1.0));
        // The shell's taskbar spans the width and touches the floor, but it
        // does not start at the top — tucking for it would hide the strip on a
        // plain desktop forever.
        assert!(!super::fills_display(&wa(0, 1408, 2560, 1440), &work, 1.0));
        // A vertical taskbar on the left edge is not filling the display either.
        assert!(!super::fills_display(&wa(0, 0, 32, 1408), &work, 1.0));
    }

    #[test]
    fn glass_rim_does_not_whiten_the_interior() {
        for width in [1.0, 2.0, 3.0, 4.0] {
            assert_eq!(super::inner_rim(0.0, width), 1.0);
            assert_eq!(super::inner_rim(-width / 2.0, width), 0.5);
            assert_eq!(super::inner_rim(-width, width), 0.0);
            assert_eq!(super::inner_rim(-50.0, width), 0.0);
        }
    }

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

    fn run_row(hwnd: isize, exe: &str) -> super::NativeRun {
        super::NativeRun {
            hwnd,
            title: String::new(),
            icon: Vec::new(),
            exe: exe.to_string(),
            cls: String::new(),
            flash_until: None,
        }
    }

    fn pin_item(name: &str, path: &str) -> super::NativeItem {
        super::NativeItem {
            name: name.to_string(),
            path: path.to_string(),
            icon: Vec::new(),
            anim: None,
            custom_icon: String::new(),
        }
    }

    /// A tray icon's tooltip is not a label. QQ reports itself as
    /// "QQ: 123456789", which never equals a window title or a pinned name —
    /// every message then lit the chevron and QQ's own icon stayed dark.
    #[test]
    fn tray_tooltip_matches_the_app_it_belongs_to() {
        // QQ's real tooltip, as the watcher reports it.
        assert!(super::tray_names_app("qq: 123456789", "QQ"));
        assert!(super::tray_names_app("qq: 123456789", "qq.exe"));
        // Full-width separator and a parenthesised owner.
        assert!(super::tray_names_app("WeChat：新消息 2", "WeChat.exe"));
        assert!(super::tray_names_app("微信 (2)", "微信"));
        // Prefix relations in both directions, once the names are long enough.
        assert!(super::tray_names_app("NVIDIA GPU Activity", "nvidia"));
        assert!(super::tray_names_app("Spotify", "spotify free"));
        // A one-character name would match half the strip.
        assert!(!super::tray_names_app("QQ", "Q"));
        assert!(!super::tray_names_app("qq: 123456789", "WeChat"));
        assert!(!super::tray_names_app("", "QQ"));
    }

    /// A taskbar flash lands on the running row with the same HWND — the QQ
    /// case: a visible window whose title never changes.
    #[test]
    fn flash_routes_to_running_by_hwnd() {
        let until = std::time::Instant::now();
        let mut running = vec![run_row(11, "C:/QQ.exe"), run_row(22, "C:/WeChat.exe")];
        let items = vec![pin_item("QQ", "C:/QQ.exe")];
        let mut pinned = vec![None];
        let mut tray = None;
        let landed = super::apply_flash(
            &mut running, &items, &mut pinned, &mut tray, 22, "C:/WeChat.exe", until,
        );
        assert_eq!(landed, "running");
        assert_eq!(running[1].flash_until, Some(until));
        assert_eq!(running[0].flash_until, None);
        assert_eq!(pinned[0], None);
        assert_eq!(tray, None);
    }

    /// A tray-hidden client flashes a window the running list filters out: the
    /// dot falls back to the pinned icon for the same exe.
    #[test]
    fn flash_falls_back_to_pinned_by_exe() {
        let until = std::time::Instant::now();
        let mut running = vec![run_row(11, "C:/Other.exe")];
        let items = vec![
            pin_item("QQ", "C:/Program Files/Tencent/QQ.exe"),
            pin_item("Music", "C:/music.exe"),
        ];
        let mut pinned = vec![None, None];
        let mut tray = None;
        let landed = super::apply_flash(
            &mut running, &items, &mut pinned, &mut tray, 99,
            "C:/Program Files/Tencent/QQ.exe", until,
        );
        assert_eq!(landed, "pinned");
        assert_eq!(pinned[0], Some(until));
        assert_eq!(pinned[1], None);
        assert_eq!(tray, None);
    }

    /// No running row and no pinned icon: the tray chevron carries the blink.
    #[test]
    fn flash_falls_back_to_tray() {
        let until = std::time::Instant::now();
        let mut running = vec![run_row(11, "C:/Other.exe")];
        let items = vec![pin_item("Music", "C:/music.exe")];
        let mut pinned = vec![None];
        let mut tray = None;
        let landed = super::apply_flash(
            &mut running, &items, &mut pinned, &mut tray, 99, "C:/Unknown.exe", until,
        );
        assert_eq!(landed, "tray");
        assert_eq!(tray, Some(until));
        assert_eq!(pinned[0], None);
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
