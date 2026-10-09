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
    pub enabled: bool,
    pub force_interactive: bool,
    pub rects: Vec<HitRect>,
}

pub static HIT: Mutex<HitState> = Mutex::new(HitState {
    enabled: false,
    force_interactive: false,
    rects: Vec::new(),
});

static RUNNING: AtomicBool = AtomicBool::new(false);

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

/// Hold interactivity during box move/resize drags (cursor may leave the box).
pub fn set_override(on: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.force_interactive = on;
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
            .name("nexdesk-boxes-hit".into())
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
            let (enabled, force, rects) = match HIT.lock() {
                Ok(g) => (g.enabled, g.force_interactive, g.rects.clone()),
                Err(_) => continue,
            };
            let Some(window) = app.get_webview_window("wallpaper") else {
                last_interactive = None;
                continue;
            };
            if !enabled {
                if last_interactive != Some(false) {
                    let _ = window.set_ignore_cursor_events(true);
                    last_interactive = Some(false);
                }
            } else {
                let interactive = force || cursor_inside(&window, &rects);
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

    fn cursor_inside(
        window: &tauri::WebviewWindow,
        rects: &[HitRect],
    ) -> bool {
        let Ok(pos) = window.outer_position() else {
            return false;
        };
        let Ok(scale) = window.scale_factor() else {
            return false;
        };
        let mut cur = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut cur) } == 0 {
            return false;
        }
        let (cx, cy) = (cur.x as f64, cur.y as f64);
        for r in rects {
            let x0 = pos.x as f64 + r.x * scale;
            let y0 = pos.y as f64 + r.y * scale;
            let x1 = x0 + r.w * scale;
            let y1 = y0 + r.h * scale;
            if cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1 {
                return true;
            }
        }
        false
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
}

#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
pub use other::*;
