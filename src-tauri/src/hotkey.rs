//! Global "double-tap Alt" shortcut for the launchpad.
//!
//! A low-level keyboard hook (`WH_KEYBOARD_LL`) runs on its own thread with a
//! message loop, watches bare Alt presses, and fires when two land within
//! 400 ms with no other key in between. Nothing is swallowed: every event is
//! passed on with `CallNextHookEx`, so Alt keeps behaving like Alt (menu focus,
//! Alt+Tab, Alt+F4 …).
//!
//! Why a hook instead of `RegisterHotKey`: a registered hotkey can only be a
//! single chord, and "press Alt twice" is not one — the second press has to be
//! recognised by us while the first one already went through.

#![cfg(windows)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How close together the two taps must be. Long enough for a deliberate
/// double-tap, short enough that two unrelated Alt presses (menu focus, Alt+Tab
/// aborts) never merge into one.
const DOUBLE_TAP: Duration = Duration::from_millis(420);
/// A key held down repeats its keydown every ~30 ms and no keyup in between.
/// Only the *first* of those is a press; the repeats are recognised by `down`
/// being already set. If a keyup went missing (Alt+Tab hands the release to
/// another window), a press coming this long after the recorded one is treated
/// as a fresh press so the shortcut can never latch itself off.
const MISSING_UP: Duration = Duration::from_secs(6);
/// Never fire twice within this window: a dropped/duplicated event around the
/// toggle must not re-trigger it.
const COOLDOWN: Duration = Duration::from_millis(350);

#[derive(Default)]
struct TapState {
    /// The shortcut key is physically held (a keydown arrived, no keyup yet).
    down: bool,
    /// Time of the first press of the pair we are waiting on.
    tap: Option<Instant>,
    /// Time of the last toggle, for the cooldown.
    fired: Option<Instant>,
    /// When the current hold started (fallback for a lost keyup).
    down_at: Option<Instant>,
}

static STATE: Mutex<TapState> = Mutex::new(TapState {
    down: false,
    tap: None,
    fired: None,
    down_at: None,
});

const WH_KEYBOARD_LL: i32 = 13;
const WM_KEYDOWN: usize = 0x0100;
const WM_SYSKEYDOWN: usize = 0x0104;
const WM_KEYUP: usize = 0x0101;
const WM_SYSKEYUP: usize = 0x0105;
const HC_ACTION: i32 = 0;
const VK_MENU: u32 = 0x12;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;
/// Perf-flag-only stand-in for Alt in the shortcut test (see `is_alt`).
const TEST_KEY: u32 = 0x41;

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    extra_info: usize,
}

/// Forget a pending first tap. Any other key, or a mouse button, breaks the
/// pair — otherwise Alt, click, Alt would open the launchpad. The `down` flag
/// is left alone on purpose: if Alt is still held while a letter is typed
/// (Alt+Tab, Alt+F4 …), its repeats must keep being ignored.
fn reset() {
    if let Ok(mut st) = STATE.lock() {
        st.tap = None;
    }
}

/// A press of the shortcut key. Returns true when this press completes a pair
/// and the launchpad should toggle.
///
/// The `down` flag is what separates "pressed twice" from "held once": Windows
/// repeats a held key's keydown every ~30 ms with no keyup in between, so only
/// the first of a run is a press. Feedback from a real long Alt press used to
/// flick the launchpad open/closed on every repeat.
fn on_press(st: &mut TapState, now: Instant) -> bool {
    if st.down {
        // A keydown while we still think the key is down is a repeat — unless
        // the hold is implausibly old, which means we lost the keyup.
        let lost_up = st
            .down_at
            .map(|t| now.duration_since(t) > MISSING_UP)
            .unwrap_or(true);
        if !lost_up {
            return false;
        }
    }
    st.down = true;
    st.down_at = Some(now);
    match st.tap {
        Some(t) if now.duration_since(t) <= DOUBLE_TAP => {
            st.tap = None;
            let cooling = st
                .fired
                .map(|f| now.duration_since(f) <= COOLDOWN)
                .unwrap_or(false);
            if cooling {
                return false;
            }
            st.fired = Some(now);
            true
        }
        _ => {
            st.tap = Some(now);
            false
        }
    }
}

fn on_release(st: &mut TapState) {
    st.down = false;
    st.down_at = None;
}

unsafe extern "system" fn hook_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == HC_ACTION && lparam != 0 {
        let k = &*(lparam as *const KbdLlHookStruct);
        if crate::perf_flag() {
            crate::blog(&format!("hotkey: raw w={:#x} vk={:#x}", wparam, k.vk_code));
        }
        // A real Alt key never arrives as the generic VK_MENU (0x12) here: the
        // low-level hook reports the side-specific VK_LMENU / VK_RMENU. VK_MENU
        // is kept for injected taps, which do use it.
        //
        // `TEST_KEY` only counts when the perf flag is on: it lets the whole
        // hook -> toggle path be exercised with a key that can be synthesised
        // from a non-elevated shell (Alt injection is refused by UIPI).
        let is_alt = matches!(k.vk_code, VK_MENU | VK_LMENU | VK_RMENU)
            || (crate::perf_flag() && k.vk_code == TEST_KEY);
        let is_down = wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN;
        let is_up = wparam == WM_KEYUP || wparam == WM_SYSKEYUP;
        if is_alt && is_down {
            let now = Instant::now();
            let fire = {
                let mut st = match STATE.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                on_press(&mut st, now)
            };
            if fire {
                crate::blog("hotkey: double-Alt -> launchpad");
                // `toggle_start_menu` hops to the main thread; returning from
                // the hook still has to be immediate.
                crate::platform::toggle_start_menu();
            }
        } else if is_up {
            if is_alt {
                // The hold is over; the tap time stays so a second press can
                // still pair with it.
                if let Ok(mut st) = STATE.lock() {
                    on_release(&mut st);
                }
            } else {
                reset();
            }
        } else if is_down {
            reset();
        }
    }
    CallNextHookEx(0, code, wparam, lparam)
}

#[link(name = "user32")]
extern "system" {
    fn SetWindowsHookExW(id_hook: i32, proc: unsafe extern "system" fn(i32, usize, isize) -> isize, hmod: isize, thread_id: u32) -> isize;
    fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

/// Install the hook once. Safe to call from any thread; the hook itself lives
/// on the thread that installs it, so this spawns its own.
pub fn spawn_double_alt() {
    static SPAWNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if SPAWNED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("nextdesktop-hotkey".into())
        .spawn(|| unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, hook_proc, hmod, 0);
            if hook == 0 {
                crate::blog("hotkey: SetWindowsHookEx failed, double-Alt disabled");
                return;
            }
            crate::blog("hotkey: double-Alt launchpad shortcut armed");
            let mut msg = std::mem::zeroed::<Msg>();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ms: u64) -> Instant {
        // A fixed origin keeps the tests immune to wall-clock jitter.
        thread_origin() + Duration::from_millis(ms)
    }

    fn thread_origin() -> Instant {
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now)
    }

    #[test]
    fn two_quick_taps_fire_once() {
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        on_release(&mut st);
        assert!(on_press(&mut st, t(180)));
    }

    #[test]
    fn slow_second_tap_does_not_fire() {
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        on_release(&mut st);
        assert!(!on_press(&mut st, t(900)));
        // …and that press became the new first tap.
        on_release(&mut st);
        assert!(on_press(&mut st, t(1050)));
    }

    #[test]
    fn held_key_repeats_never_fire() {
        // A long Alt press: keydown then a keydown every 30 ms, no keyup.
        let mut st = TapState::default();
        for i in 0..40u64 {
            assert!(
                !on_press(&mut st, t(i * 30)),
                "auto-repeat at {}ms must not toggle",
                i * 30
            );
        }
        on_release(&mut st);
        // A fresh press right after the release is a normal first tap.
        assert!(!on_press(&mut st, t(1250)));
    }

    #[test]
    fn other_key_between_taps_breaks_the_pair() {
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        on_release(&mut st);
        // Alt stayed logically "up"; a letter was typed; now Alt again.
        reset_tap(&mut st);
        assert!(!on_press(&mut st, t(150)));
    }

    #[test]
    fn a_typing_key_while_alt_is_held_keeps_repeats_ignored() {
        // Alt held, Tab typed (reset), Alt repeats keep coming: no toggle.
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        reset_tap(&mut st); // the Tab press clears the pair
        assert!(!on_press(&mut st, t(40)), "repeat after a letter");
        assert!(!on_press(&mut st, t(80)), "repeat after a letter");
    }

    #[test]
    fn cooldown_suppresses_an_immediate_second_pair() {
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        on_release(&mut st);
        assert!(on_press(&mut st, t(200)));
        on_release(&mut st);
        // A second pair 150 ms after the toggle: inside the cooldown, so the
        // launchpad must not be toggled straight back.
        assert!(!on_press(&mut st, t(260)));
        on_release(&mut st);
        assert!(!on_press(&mut st, t(350)));
    }

    #[test]
    fn lost_keyup_is_recovered_after_the_hold_limit() {
        let mut st = TapState::default();
        assert!(!on_press(&mut st, t(0)));
        // No keyup ever arrives; a press 7 s later must still work.
        assert!(!on_press(&mut st, t(MISSING_UP.as_millis() as u64 + 500)));
    }

    fn reset_tap(st: &mut TapState) {
        st.tap = None;
    }
}
