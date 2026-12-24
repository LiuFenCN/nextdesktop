//! Interactive-boxes hit testing.
//!
//! The boxes UI renders inside the (bottom-most, click-through) wallpaper
//! window. A background thread toggles the window's WS_EX_TRANSPARENT style
//! so that:
//! - cursor over a box     → the wallpaper window receives mouse input
//! - cursor outside boxes  → clicks fall through to the desktop/icons
//! This is how we get DeskBox-style "boxes on the wallpaper" without a
//! second (transparent WebView) window.
//!
//! Hit-test wakes come from the process-wide WH_MOUSE_LL hook in
//! `desktop_shell` instead of a fixed-interval poll, so an idle cursor costs
//! nothing; the hook only signals a channel and never touches window state (a
//! low-level hook proc must return immediately or Windows times it out and
//! silently unbinds it). `recv_timeout` keeps a 1 s safety tick for changes no
//! mouse event reports (box moved, resolution change) and falls back to the
//! old 40 ms poll while no mouse event has ever arrived.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Mutex, OnceLock};

/// Rect in CSS px relative to the wallpaper window (top-left origin).
#[derive(Debug, Clone, Copy)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Default)]
pub struct HitState {
    /// Interactive boxes layer on/off.
    pub enabled: bool,
    /// Widgets layer on/off. The wallpaper window is interactive when *either*
    /// layer wants the mouse, so the two rect sets are evaluated as a union.
    pub widgets_enabled: bool,
    pub force_interactive: bool,
    /// A box/widget context menu is open. A popup menu is positioned at the
    /// cursor and routinely extends past the panel it belongs to; the window
    /// must stay interactive for the whole screen while it is up, otherwise
    /// every item outside the panel rect is painted but unclickable (the hit
    /// test would hand those pixels to the desktop).
    pub menu_open: bool,
    pub rects: Vec<HitRect>,
    /// Desktop widget rects. Kept separate from `rects` because each layer
    /// reports on its own schedule and one must not wipe the other's rects.
    pub widget_rects: Vec<HitRect>,
    /// Window origin + scale, refreshed by the hit-test loop. Caching them
    /// lets `point_in_box` answer with plain atomics — it is called from the
    /// desktop shell's click worker, where a Tauri IPC round trip is not an
    /// option.
    pub origin: (f64, f64),
    pub scale: f64,
}

pub static HIT: Mutex<HitState> = Mutex::new(HitState {
    enabled: false,
    widgets_enabled: false,
    force_interactive: false,
    menu_open: false,
    rects: Vec::new(),
    widget_rects: Vec::new(),
    origin: (0.0, 0.0),
    scale: 1.0,
});

static RUNNING: AtomicBool = AtomicBool::new(false);

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;

#[repr(C)]
struct WRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowRect(hwnd: HWND, out: *mut WRect) -> BOOL;
    fn IsWindow(hwnd: HWND) -> BOOL;
}

/// Read a window's screen rect without going through tao.
///
/// `WebviewWindow::outer_position` **panics** — it `expect`s a failing
/// `GetWindowRect` — and the adopted wallpaper surface is a child of Explorer's
/// `SHELLDLL_DefView`, so an Explorer restart destroys it underneath us. This
/// loop polls geometry, so it is the first thing to hit the dead handle; doing
/// the read here turns a process-killing panic into a `None`.
fn win_rect(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rc = WRect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return None;
    }
    Some((rc.left, rc.top))
}

fn hwnd_alive(hwnd: HWND) -> bool {
    hwnd != 0 && unsafe { IsWindow(hwnd) } != 0
}

static NOTIFY: OnceLock<SyncSender<()>> = OnceLock::new();

/// Wake the hit-test worker. `try_send` on a full 1-slot channel means an
/// evaluation is already pending, so dropping is the correct coalescing.
fn poke() {
    if let Some(tx) = NOTIFY.get() {
        let _ = tx.try_send(());
    }
}

pub fn set_enabled(enabled: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.enabled = enabled;
    }
    poke();
}

pub fn is_enabled() -> bool {
    HIT.lock().map(|g| g.enabled).unwrap_or(false)
}

pub fn set_rects(rects: Vec<HitRect>) {
    if let Ok(mut g) = HIT.lock() {
        g.rects = rects;
    }
    poke();
}

/// Widget layer on/off. The desktop wants the mouse back only when neither
/// layer is interactive, so this is tracked separately from the boxes flag.
pub fn set_widgets_enabled(enabled: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.widgets_enabled = enabled;
    }
    poke();
}

pub fn set_widget_rects(rects: Vec<HitRect>) {
    if let Ok(mut g) = HIT.lock() {
        g.widget_rects = rects;
    }
    poke();
}

/// Any layer currently owning the wallpaper window's input?
pub fn any_enabled() -> bool {
    HIT.lock()
        .map(|g| g.enabled || g.widgets_enabled)
        .unwrap_or(false)
}

/// Hold interactivity during box move/resize drags (cursor may leave the box).
pub fn set_override(on: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.force_interactive = on;
    }
    poke();
}

/// Keep the whole layer interactive while one of its popups is open.
pub fn set_menu_open(on: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.menu_open = on;
    }
    poke();
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::mpsc::Receiver;
    use std::time::{Duration, Instant};
    use tauri::Manager;

    /// Upper bound on the hit-test rate while the cursor sweeps; also caps the
    /// window-rect queries a burst of mouse events would otherwise cause.
    const MIN_INTERVAL: Duration = Duration::from_millis(15);
    /// Safety tick once `desktop_shell`'s shared mouse hook is feeding us.
    const HOOKED_TICK: Duration = Duration::from_millis(1000);
    /// Fallback cadence if no mouse event has ever arrived (hook unavailable).
    const POLLED_TICK: Duration = Duration::from_millis(40);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(lppoint: *mut Point) -> i32;
    }

    static CURSOR_EVENT: AtomicBool = AtomicBool::new(false);

    pub fn start() {
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let _ = NOTIFY.set(tx);
        std::thread::Builder::new()
            .name("nextdesktop-boxes-hit".into())
            .spawn(move || eval_loop(rx))
            .ok();
    }

    /// Fed by the process-wide WH_MOUSE_LL hook in `desktop_shell`.
    pub fn notify_cursor_moved() {
        CURSOR_EVENT.store(true, Ordering::SeqCst);
        poke();
    }

    fn eval_loop(rx: Receiver<()>) {
        let mut last_interactive: Option<bool> = None;
        loop {
            let wait = if CURSOR_EVENT.load(Ordering::SeqCst) {
                HOOKED_TICK
            } else {
                POLLED_TICK
            };
            match rx.recv_timeout(wait) {
                Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let t0 = Instant::now();
            let Some(app) = super::super::current_app() else {
                continue;
            };
            let (enabled, widgets, force, menu, rects, widget_rects) = match HIT.lock() {
                Ok(g) => (
                    g.enabled,
                    g.widgets_enabled,
                    g.force_interactive,
                    g.menu_open,
                    g.rects.clone(),
                    g.widget_rects.clone(),
                ),
                Err(_) => continue,
            };
            let Some(window) = app.get_webview_window("wallpaper") else {
                last_interactive = None;
                continue;
            };
            // A destroyed handle must not reach any tao getter: several of them
            // unwrap their Win32 call and aborts the process (see `win_rect`).
            let hwnd = match window.hwnd() {
                Ok(h) => h.0 as HWND,
                Err(_) => {
                    last_interactive = None;
                    continue;
                }
            };
            if !hwnd_alive(hwnd) {
                last_interactive = None;
                continue;
            }
            // Cache the window geometry for `point_in_box`, which has to stay
            // allocation- and IPC-free.
            if let (Some((wx, wy)), Ok(scale)) = (win_rect(hwnd), window.scale_factor()) {
                if let Ok(mut g) = HIT.lock() {
                    g.origin = (wx as f64, wy as f64);
                    g.scale = scale;
                }
            }
            if !enabled && !widgets {
                if last_interactive != Some(false) {
                    let _ = window.set_ignore_cursor_events(true);
                    last_interactive = Some(false);
                }
            } else {
                let interactive = force
                    || menu
                    || (enabled && cursor_inside(&rects))
                    || (widgets && cursor_inside(&widget_rects));
                if last_interactive != Some(interactive) {
                    let _ = window.set_ignore_cursor_events(!interactive);
                    last_interactive = Some(interactive);
                }
            }
            if let Some(rest) = MIN_INTERVAL.checked_sub(t0.elapsed()) {
                std::thread::sleep(rest);
            }
            // A sweep produced many events; one re-evaluation covers them all.
            // The cursor never moved since the previous pass, so the answer
            // cannot have changed either.
            if t0.elapsed() < MIN_INTERVAL {
                while rx.try_recv().is_ok() {}
            }
        }
    }

    fn cursor_inside(rects: &[HitRect]) -> bool {
        let mut cur = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut cur) } == 0 {
            return false;
        }
        screen_inside(rects, cur.x, cur.y)
    }

    /// Resolve a screen point against the box rects using the geometry cached
    /// at the top of the loop. Deliberately never touches the `WebviewWindow`:
    /// its getters panic on a destroyed handle.
    fn screen_inside(rects: &[HitRect], cx: i32, cy: i32) -> bool {
        let Ok(g) = HIT.lock() else {
            return false;
        };
        let (ox, oy) = g.origin;
        let scale = g.scale;
        drop(g);
        let (cx, cy) = (cx as f64, cy as f64);
        for r in rects {
            let x0 = ox + r.x * scale;
            let y0 = oy + r.y * scale;
            let x1 = x0 + r.w * scale;
            let y1 = y0 + r.h * scale;
            if cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1 {
                return true;
            }
        }
        false
    }

    /// Whether a screen-space point is over an interactive box. Used by the
    /// desktop click workers (double-click icon toggle, right-click desktop
    /// menu): the click-through wallpaper window may be the window under the
    /// cursor, but a click over a box belongs to the box, not the desktop.
    ///
    /// Runs on the shell worker, so it takes the cached geometry only — no
    /// window handle lookups, no IPC.
    pub fn point_in_box(cx: i32, cy: i32) -> bool {
        let (enabled, widgets, rects, widget_rects, origin, scale) = match HIT.lock() {
            Ok(g) => (
                g.enabled,
                g.widgets_enabled,
                g.rects.clone(),
                g.widget_rects.clone(),
                g.origin,
                g.scale,
            ),
            Err(_) => return false,
        };
        if (!enabled && !widgets) || scale <= 0.0 {
            return false;
        }
        let (cx, cy) = (cx as f64, cy as f64);
        let hit = |r: &HitRect| {
            let x0 = origin.0 + r.x * scale;
            let y0 = origin.1 + r.y * scale;
            cx >= x0 && cx <= x0 + r.w * scale && cy >= y0 && cy <= y0 + r.h * scale
        };
        // Union: a click on a widget also belongs to the layer, not the desktop,
        // otherwise the desktop double-click hook would hide content underneath
        // the widget.
        rects.iter().any(hit) || widget_rects.iter().any(hit)
    }
}

#[cfg(not(windows))]
mod other {
    use super::*;
    pub fn start() {
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        // Non-Windows: no click-through dance needed yet; the wallpaper
        // window keeps normal input handling.
    }

    pub fn notify_cursor_moved() {}

    pub fn set_widgets_enabled(_enabled: bool) {}

    pub fn set_widget_rects(_rects: Vec<HitRect>) {}

    pub fn any_enabled() -> bool {
        is_enabled()
    }

    pub fn point_in_box(_cx: i32, _cy: i32) -> bool {
        false
    }
}

#[cfg(not(windows))]
pub use other::*;
#[cfg(windows)]
pub use win::*;
