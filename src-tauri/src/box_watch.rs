//! Kernel folder notifications for the boxes layer.
//!
//! The boxes UI used to re-list every mapped folder on a 5 s `setInterval` in
//! the WebView: N IPC round-trips plus a disk walk per tick, forever, and an
//! Explorer drop still took up to 5 s to show up. `FindFirstChangeNotificationW`
//! delivers the same coarse signal from the kernel for free — one object per
//! folder, wait on them all, emit `nexdesk://boxes-refresh` when one fires, so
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
/// The handle set is rebuilt this often even when nothing fires — that is how
/// a box added from the panel, a renamed folder or a deleted box is picked up.
/// Rebuilding is one `exists()` plus one kernel call per folder, not a listing.
const REBUILD_EVERY: Duration = Duration::from_millis(2000);
/// Copying 200 photos signals once per file; one refresh per second is enough.
const EMIT_DEBOUNCE: Duration = Duration::from_millis(700);

#[link(name = "kernel32")]
extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> Handle;
    fn FindNextChangeNotification(handle: Handle) -> i32;
    fn FindCloseChangeNotification(handle: Handle) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const Handle, wait_all: i32, ms: u32) -> u32;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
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
        let _ = app.emit("nexdesk://boxes-refresh", ());
    }
}

pub fn start() {
    std::thread::spawn(|| {
        let mut last_emit = Instant::now() - EMIT_DEBOUNCE;
        loop {
            let handles = open_notifications(&box_folders());
            if handles.is_empty() {
                std::thread::sleep(REBUILD_EVERY);
                continue;
            }
            loop {
                let wait = unsafe {
                    WaitForMultipleObjects(
                        handles.len() as u32,
                        handles.as_ptr(),
                        0,
                        REBUILD_EVERY.as_millis() as u32,
                    )
                };
                if wait == WAIT_TIMEOUT {
                    break;
                }
                if wait < WAIT_OBJECT_0 + handles.len() as u32 {
                    unsafe { FindNextChangeNotification(handles[wait as usize]) };
                    emit_refresh(&mut last_emit);
                } else {
                    // WAIT_FAILED / abandoned handle: drop the set and rebuild.
                    break;
                }
            }
            for h in handles {
                unsafe { FindCloseChangeNotification(h) };
            }
        }
    });
}

/// Read-only probe for `--selftest`: arm a notification on `dir`, write a file
/// into it, and report whether the kernel signals within 2 s. This is the only
/// way to check the mechanism without launching the engine (which would change
/// the live desktop).
pub fn probe(dir: &std::path::Path) -> String {
    let handles = open_notifications(&[dir.to_string_lossy().to_string()]);
    let Some(&h) = handles.first() else {
        return "FindFirstChangeNotificationW failed (bad path?)".to_string();
    };
    let file = dir.join("nexdesk-watch-probe.txt");
    let wrote = std::fs::write(&file, b"1").is_ok();
    let wait = unsafe { WaitForSingleObject(h, 2000) };
    unsafe { FindCloseChangeNotification(h) };
    let _ = std::fs::remove_file(&file);
    format!("write={wrote} wait={wait} signalled={}", wait == WAIT_OBJECT_0)
}
