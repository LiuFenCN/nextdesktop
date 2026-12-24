//! Auto-suspend: stop paying for pixels nobody can see.
//!
//! A fullscreen game already covers the wallpaper layers, and a laptop on
//! battery should not burn a 20 fps frame loop on decoration. Everything
//! expensive reads one atomic (`is_suspended`): the rain overlay, the SPI
//! compositor and the wallpaper rotation thread.
//!
//! This module deliberately owns no thread and no timer. `evaluate()` is
//! called from the shell worker, which already wakes on every mouse event, so
//! a fullscreen transition is noticed on the next click and, with the mouse
//! perfectly still, within the worker's safety tick.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[cfg(windows)]
type HWND = isize;

/// NextDesktop is standing down — decoration loops must idle.
static SUSPENDED: AtomicBool = AtomicBool::new(false);
/// Why we are suspended: 0 none, 1 fullscreen window, 2 on battery.
static REASON: AtomicU32 = AtomicU32::new(0);
/// User intent, mirrored from `AppConfig` so `evaluate()` never touches disk.
static WANT_FULLSCREEN: AtomicBool = AtomicBool::new(true);
static WANT_BATTERY: AtomicBool = AtomicBool::new(false);

pub const REASON_NONE: u32 = 0;
pub const REASON_FULLSCREEN: u32 = 1;
pub const REASON_BATTERY: u32 = 2;

pub fn is_suspended() -> bool {
    SUSPENDED.load(Ordering::SeqCst)
}

pub fn reason() -> u32 {
    REASON.load(Ordering::SeqCst)
}

/// Prime the intent flags from the persisted config at startup, and again
/// whenever the user flips either toggle, so the running loops react without
/// re-reading the config from disk.
pub fn configure(pause_on_fullscreen: bool, pause_on_battery: bool) {
    WANT_FULLSCREEN.store(pause_on_fullscreen, Ordering::SeqCst);
    WANT_BATTERY.store(pause_on_battery, Ordering::SeqCst);
    evaluate();
}

/// Recompute the suspension state from the live signals.
/// Called on every shell-worker wake; cheap and lock-free.
pub fn evaluate() {
    #[cfg(windows)]
    {
        let fullscreen = WANT_FULLSCREEN.load(Ordering::SeqCst) && foreground_fullscreen();
        let battery =
            !fullscreen && WANT_BATTERY.load(Ordering::SeqCst) && super::windows::on_battery();
        settle(fullscreen, battery);
    }
    #[cfg(not(windows))]
    {
        settle(false, false);
    }
}

/// Pure decision, split out so the state machine is testable without pulling
/// the notify path (and with it the whole Tauri AppHandle) into the test
/// binary — which failed to load at run time.
fn decide(fullscreen: bool, battery: bool) -> (bool, u32) {
    (
        fullscreen || battery,
        if fullscreen {
            REASON_FULLSCREEN
        } else if battery {
            REASON_BATTERY
        } else {
            REASON_NONE
        },
    )
}

fn settle(fullscreen: bool, battery: bool) {
    let (want, reason) = decide(fullscreen, battery);
    REASON.store(reason, Ordering::SeqCst);
    if SUSPENDED.swap(want, Ordering::SeqCst) == want {
        return;
    }
    let name = reason_name(reason);
    crate::blog(&format!(
        "suspend: decoration {} ({name})",
        if want { "paused" } else { "resumed" }
    ));
    #[cfg(windows)]
    {
        use tauri::Emitter;
        if let Some(app) = crate::platform::current_app() {
            let _ = app.emit(
                "panel://suspend",
                serde_json::json!({ "suspended": want, "reason": name }),
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = name;
    }
}

pub fn reason_name(reason: u32) -> &'static str {
    match reason {
        REASON_FULLSCREEN => "fullscreen",
        REASON_BATTERY => "battery",
        _ => "none",
    }
}

/// True while the window the user is actually looking at covers its whole
/// monitor. Maximized windows are excluded on purpose: `GetWindowRect` reports
/// their frame outside the monitor bounds, so they would otherwise read as
/// fullscreen and hide the weather whenever a window is maximized.
#[cfg(windows)]
fn foreground_fullscreen() -> bool {
    // `#[link]` matters: a bare block binds against the default import lib
    // (kernel32), and these are user32 exports.
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn GetShellWindow() -> HWND;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetClassNameW(hwnd: HWND, class_name: *mut u16, max_count: i32) -> i32;
        fn GetWindowRect(hwnd: HWND, rect: *mut WinRect) -> i32;
        fn GetWindowPlacement(hwnd: HWND, placement: *mut WindowPlacement) -> i32;
    }
    #[repr(C)]
    struct WinRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct WinPoint {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct WindowPlacement {
        length: u32,
        flags: u32,
        show_cmd: u32,
        min_position: WinPoint,
        max_position: WinPoint,
        normal_position: WinRect,
    }
    const SW_SHOWMAXIMIZED: u32 = 3;

    let fg = unsafe { GetForegroundWindow() };
    if fg == 0 || fg == unsafe { GetShellWindow() } || unsafe { IsWindowVisible(fg) } == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, &mut pid) };
    if pid == std::process::id() {
        return false;
    }
    let mut buffer = [0u16; 64];
    let written = unsafe { GetClassNameW(fg, buffer.as_mut_ptr(), 63) };
    let class = String::from_utf16_lossy(&buffer[..written.max(0) as usize]);
    if class.starts_with("NextDesktop") || SHELL_CLASS.contains(&class.as_str()) {
        return false;
    }

    let mut placement = WindowPlacement {
        length: std::mem::size_of::<WindowPlacement>() as u32,
        flags: 0,
        show_cmd: 0,
        min_position: WinPoint { x: 0, y: 0 },
        max_position: WinPoint { x: 0, y: 0 },
        normal_position: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    };
    if unsafe { GetWindowPlacement(fg, &mut placement) } == 0
        || placement.show_cmd == SW_SHOWMAXIMIZED
    {
        return false;
    }

    let mut rect = WinRect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(fg, &mut rect) } == 0 {
        return false;
    }
    let Some(monitor) = super::monitors::from_hwnd(fg) else {
        return false;
    };
    // Two pixels of slack: borderless fullscreen apps routinely sit one pixel
    // off the monitor edge, which is still "covering the whole screen".
    rect.left <= monitor.x + 2
        && rect.top <= monitor.y + 2
        && rect.right >= monitor.x + monitor.width - 2
        && rect.bottom >= monitor.y + monitor.height - 2
}

/// Window classes that are the desktop or the shell, never a fullscreen app.
#[cfg(windows)]
const SHELL_CLASS: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "ApplicationWindowUpDown",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspension_decision_table() {
        assert_eq!(decide(false, false), (false, REASON_NONE));
        assert_eq!(decide(true, false), (true, REASON_FULLSCREEN));
        assert_eq!(decide(false, true), (true, REASON_BATTERY));

        // Still fullscreen, now also on battery: the reason the user acted on
        // wins, and the state must not flicker between the two signals.
        assert_eq!(decide(true, true), (true, REASON_FULLSCREEN));
    }

    #[test]
    fn reason_names_are_the_ones_the_panel_shows() {
        assert_eq!(reason_name(REASON_NONE), "none");
        assert_eq!(reason_name(REASON_FULLSCREEN), "fullscreen");
        assert_eq!(reason_name(REASON_BATTERY), "battery");
        assert_eq!(reason_name(99), "none");
    }
}
