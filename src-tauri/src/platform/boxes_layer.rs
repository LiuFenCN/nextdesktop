//! Interactive-boxes hit testing.
//!
//! The boxes UI renders inside the (bottom-most, click-through) wallpaper
//! window. A background thread polls the cursor and toggles the window's
//! WS_EX_TRANSPARENT style so that:
//! - cursor over a box     → the wallpaper window receives mouse input
//! - cursor outside boxes  → clicks fall through to the desktop/icons
//! This is how we get DeskBox-style "boxes on the wallpaper" without a
//! second (transparent WebView) window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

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

pub fn set_enabled(enabled: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.enabled = enabled;
    }
}

pub fn is_enabled() -> bool {
    HIT.lock().map(|g| g.enabled).unwrap_or(false)
}

pub fn set_rects(rects: Vec<HitRect>) {
    if let Ok(mut g) = HIT.lock() {
        g.rects = rects;
    }
}

/// Hold interactivity during box move/resize drags (cursor may leave the box).
pub fn set_override(on: bool) {
    if let Ok(mut g) = HIT.lock() {
        g.force_interactive = on;
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use tauri::Manager;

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

    pub fn start() {
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::Builder::new()
            .name("nexdesk-boxes-hit".into())
            .spawn(poll_loop)
            .ok();
    }

    fn poll_loop() {
        let mut last_interactive: Option<bool> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(40));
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
                continue;
            }
            let interactive = force || cursor_inside(&window, &rects);
            if last_interactive != Some(interactive) {
                let _ = window.set_ignore_cursor_events(!interactive);
                last_interactive = Some(interactive);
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
}

#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
pub use other::*;
