//! Kernel folder notifications for the boxes layer.
//!
//! The boxes UI used to re-list every mapped folder on a 5 s `setInterval` in
//! the WebView: N IPC round-trips plus a disk walk per tick, forever, and an
//! Explorer drop still took up to 5 s to show up. `FindFirstChangeNotificationW`
//! delivers the same coarse signal from the kernel for free — one object per
//! folder, wait on them all, emit `nextdesktop://boxes-refresh` when one fires, so
//! the layer re-reads only at the moment something actually changed.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt as _;
use std::time::{Duration, Instant};

type Handle = *mut c_void;

const INVALID: Handle = -1isize as Handle;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0000_0001;
const FILE_NOTIFY_CHANGE_CREATION: u32 = 0x0000_0002;
const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0000_0004;
const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0000_0020;
const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x0000_0200;
const NOTIFY_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_CREATION
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE
    | FILE_NOTIFY_CHANGE_DIR_NAME;

/// `WaitForMultipleObjects` accepts at most 63 handles; keep a margin.
const MAX_FOLDERS: usize = 60;
/// Safety net only: a save/repair that happens while no notification and no
/// `request_rebuild()` lands would otherwise never be picked up. Rebuilding is
/// one `exists()` plus one kernel call per folder, not a listing.
const FALLBACK_REBUILD: Duration = Duration::from_millis(20_000);
/// Copying 200 photos signals once per file; one refresh per second is enough.
const EMIT_DEBOUNCE: Duration = Duration::from_millis(700);
/// Realtime arrange: let a burst of desktop arrivals settle before tidying.
const AUTO_DEBOUNCE: Duration = Duration::from_millis(1200);
/// Idle re-check cadence for the auto-organize thread, so toggling the setting
/// (or editing rules) takes effect without waiting for a file event.
const AUTO_POLL: Duration = Duration::from_millis(2000);

#[link(name = "kernel32")]
extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> Handle;
    fn FindNextChangeNotification(handle: Handle) -> i32;
    fn FindCloseChangeNotification(handle: Handle) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const Handle, wait_all: i32, ms: u32) -> u32;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn CreateEventW(sa: *mut c_void, manual_reset: i32, initial: i32, name: *const u16) -> Handle;
    fn SetEvent(handle: Handle) -> i32;
}

/// Auto-reset event carried in the same wait set as the folder handles, so
/// `boxes_save` can make the thread re-arm immediately instead of the loop
/// re-reading the boxes config on a timer. Stored as isize so the static stays
/// `Sync` (a raw pointer is not).
static WAKE: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

fn wake_handle() -> Handle {
    let raw = *WAKE.get_or_init(|| {
        let h = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) } as isize;
        if h == 0 || h == -1 {
            crate::blog("box_watch: CreateEventW failed — rebuild falls back to the 20s timer");
        }
        h
    });
    raw as Handle
}

/// Called after every successful boxes-config write.
pub fn request_rebuild() {
    let h = wake_handle();
    if !h.is_null() && h != INVALID {
        unsafe { SetEvent(h) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Every folder the boxes render: the active folder plus each tab's folder, so
/// a drop into a hidden tab also wakes the layer.
fn box_folders() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for b in crate::desktop_boxes::load_boxes().boxes {
        for f in std::iter::once(b.folder).chain(b.tabs.iter().map(|t| t.folder.clone())) {
            if !f.is_empty() && !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out.truncate(MAX_FOLDERS);
    out
}

fn open_notifications(folders: &[String]) -> Vec<Handle> {
    folders
        .iter()
        .filter_map(|f| {
            let name = wide(f);
            // Watch direct children only: a box lists exactly that level, and
            // recursing into a Pictures folder would signal on every subfolder.
            let h = unsafe { FindFirstChangeNotificationW(name.as_ptr(), 0, NOTIFY_FILTER) };
            (h != INVALID).then_some(h)
        })
        .collect()
}

fn emit_refresh(last: &mut Instant) {
    if last.elapsed() < EMIT_DEBOUNCE {
        return;
    }
    *last = Instant::now();
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("nextdesktop://boxes-refresh", ());
    }
}

pub fn start() {
    spawn_auto_organize();
    std::thread::spawn(|| {
        let wake = wake_handle();
        let wake_usable = !wake.is_null() && wake != INVALID;
        let mut last_emit = Instant::now() - EMIT_DEBOUNCE;
        loop {
            let mut handles = open_notifications(&box_folders());
            let folders = handles.len();
            if wake_usable {
                handles.push(wake);
            }
            if handles.is_empty() {
                std::thread::sleep(FALLBACK_REBUILD);
                continue;
            }
            loop {
                let wait = unsafe {
                    WaitForMultipleObjects(
                        handles.len() as u32,
                        handles.as_ptr(),
                        0,
                        FALLBACK_REBUILD.as_millis() as u32,
                    )
                } as usize;
                if wait == WAIT_TIMEOUT as usize {
                    break; // fallback re-read
                }
                if wake_usable && wait == handles.len() - 1 {
                    break; // boxes_save: re-arm on the new folder set now
                }
                if wait < folders {
                    unsafe { FindNextChangeNotification(handles[wait]) };
                    emit_refresh(&mut last_emit);
                } else {
                    // WAIT_FAILED / abandoned handle: drop the set and rebuild.
                    break;
                }
            }
            // The wake event outlives the round; only folder handles are closed.
            for h in handles.drain(..folders) {
                unsafe { FindCloseChangeNotification(h) };
            }
        }
    });
}

/// Coodesker-style realtime arrange. A separate thread (not the refresh loop
/// above) watches the desktop itself: when a file lands and `auto_organize` is
/// on, tidy the whole desktop once after a short debounce. `organize_by_rules`
/// scans every desktop file, so a burst of arrivals is handled in one pass.
/// The handle is closed before moving files, so our own move-out never
/// re-triggers the watcher.
fn spawn_auto_organize() {
    std::thread::spawn(|| loop {
        let file = crate::desktop_boxes::load_boxes();
        if !file.auto_organize || file.organize_rules.is_empty() {
            std::thread::sleep(AUTO_POLL);
            continue;
        }
        let desktop = crate::shell_ops::known_desktop_dir();
        let name = wide(&desktop);
        let h = unsafe {
            FindFirstChangeNotificationW(
                name.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_CREATION,
            )
        };
        if h == INVALID {
            std::thread::sleep(AUTO_POLL);
            continue;
        }
        let mut triggered = false;
        loop {
            let w = unsafe { WaitForSingleObject(h, AUTO_POLL.as_millis() as u32) };
            if w == WAIT_OBJECT_0 {
                unsafe { FindNextChangeNotification(h) };
                triggered = true;
                break;
            }
            // Timeout: re-read config so a toggle-off stops us promptly.
            // WAIT_FAILED: drop the handle and rebuild next round.
            if w != WAIT_TIMEOUT {
                break;
            }
            let cur = crate::desktop_boxes::load_boxes();
            if !cur.auto_organize || cur.organize_rules.is_empty() {
                break;
            }
        }
        unsafe { FindCloseChangeNotification(h) };
        if triggered {
            std::thread::sleep(AUTO_DEBOUNCE);
            match crate::desktop_boxes::organize_by_rules() {
                Ok((moved, _, failed)) if moved > 0 || failed > 0 => {
                    crate::blog(&format!("auto-organize: moved {moved}, failed {failed}"));
                }
                Err(e) => crate::blog(&format!("auto-organize: {e}")),
                _ => {}
            }
        }
    });
}

/// Read-only probe for `--selftest`: arm a notification on `dir`, write a file
/// into it, and report whether the kernel signals within 2 s. Also checks that
/// the rebuild event can be created and set — `--selftest` returns before
/// `setup()`, so the watch thread itself never runs here. This is the only way
/// to check the mechanism without launching the engine (which would change the
/// live desktop).
pub fn probe(dir: &std::path::Path) -> String {
    let handles = open_notifications(&[dir.to_string_lossy().to_string()]);
    let Some(&h) = handles.first() else {
        return "FindFirstChangeNotificationW failed (bad path?)".to_string();
    };
    let file = dir.join("nextdesktop-watch-probe.txt");
    let wrote = std::fs::write(&file, b"1").is_ok();
    let wait = unsafe { WaitForSingleObject(h, 2000) };
    unsafe { FindCloseChangeNotification(h) };
    let _ = std::fs::remove_file(&file);
    let wake = wake_handle();
    let wake_ok = !wake.is_null()
        && wake != INVALID
        && unsafe { SetEvent(wake) } != 0
        && unsafe { WaitForSingleObject(wake, 0) } == WAIT_OBJECT_0;
    format!(
        "write={wrote} wait={wait} signalled={} wake_event={wake_ok}",
        wait == WAIT_OBJECT_0
    )
}
