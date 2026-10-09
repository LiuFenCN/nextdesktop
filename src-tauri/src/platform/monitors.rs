//! Physical display geometry: every monitor, its work area and its DPI.
//!
//! The crate used to ask `GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)` for
//! "the screen" — that is the *primary* monitor only, DPI-virtualized on a
//! mixed-DPI desk, and in several places cached in a `OnceLock` so a
//! resolution change never took effect. Everything here is live and per
//! monitor: `EnumDisplayMonitors` + `GetMonitorInfoW` give real physical
//! rects, `GetDpiForMonitor` gives the scale each display needs.
//!
//! Coordinates are physical because the app runs DPI-aware (wry/tao sets the
//! process context before any window exists), so Win32 reports raw pixels.

use std::sync::Mutex;

#[repr(C)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MonitorInfoEx {
    cb_size: u32,
    rc_monitor: WinRect,
    rc_work: WinRect,
    dw_flags: u32,
    sz_device_name: [u16; 32],
}

const MONITORINFOF_PRIMARY: u32 = 1;
const MONITOR_DEFAULTTONEAREST: u32 = 0;
const MDT_EFFECTIVE_DPI: i32 = 0;

#[link(name = "user32")]
extern "system" {
    fn EnumDisplayMonitors(
        dc: isize,
        clip: *const WinRect,
        callback: Option<unsafe extern "system" fn(isize, isize, *mut WinRect, isize) -> i32>,
        data: isize,
    ) -> i32;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfoEx) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetDpiForSystem() -> u32;
    fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
    fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
}

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(
        monitor: isize,
        dpi_type: i32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;
}

/// One physical display, in screen coordinates (top-left origin, x grows
/// right, so a monitor left of the primary has negative `x`).
#[derive(Clone, Debug)]
pub struct Monitor {
    /// `\.\DISPLAY1` style device name — stable across a session, useful in logs.
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Work area = monitor minus taskbar and appbars.
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    /// Effective DPI (96 = 100%).
    pub dpi: u32,
    pub is_primary: bool,
    /// Index into the current enumeration.
    pub index: usize,
}

impl Monitor {
    pub fn scale(&self) -> f32 {
        (self.dpi.max(96) as f32) / 96.0
    }
}

static CACHE: Mutex<Option<Vec<Monitor>>> = Mutex::new(None);

unsafe extern "system" fn collect(
    hmonitor: isize,
    _dc: isize,
    _rect: *mut WinRect,
    data: isize,
) -> i32 {
    let out = &mut *(data as *mut Vec<Monitor>);
    let mut info = MonitorInfoEx {
        cb_size: std::mem::size_of::<MonitorInfoEx>() as u32,
        rc_monitor: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rc_work: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dw_flags: 0,
        sz_device_name: [0; 32],
    };
    if GetMonitorInfoW(hmonitor, &mut info) == 0 {
        return 1;
    }
    let mut dpi = 0u32;
    let mut dpi_y = 0u32;
    if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0 || dpi == 0 {
        dpi = GetDpiForSystem();
    }
    let name = {
        let end = info
            .sz_device_name
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(info.sz_device_name.len());
        String::from_utf16_lossy(&info.sz_device_name[..end])
    };
    out.push(Monitor {
        name,
        x: info.rc_monitor.left,
        y: info.rc_monitor.top,
        width: info.rc_monitor.right - info.rc_monitor.left,
        height: info.rc_monitor.bottom - info.rc_monitor.top,
        work_x: info.rc_work.left,
        work_y: info.rc_work.top,
        work_width: info.rc_work.right - info.rc_work.left,
        work_height: info.rc_work.bottom - info.rc_work.top,
        dpi,
        is_primary: info.dw_flags & MONITORINFOF_PRIMARY != 0,
        index: out.len(),
    });
    1
}

fn enumerate() -> Vec<Monitor> {
    let mut out: Vec<Monitor> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            0,
            std::ptr::null(),
            Some(collect),
            &mut out as *mut Vec<Monitor> as isize,
        )
    };
    if ok == 0 || out.is_empty() {
        // No display (session 0, headless RDP edge case): a sane primary
        // keeps every consumer arithmetic valid instead of dividing by 0.
        let w = unsafe { GetSystemMetrics(0) }.max(800);
        let h = unsafe { GetSystemMetrics(1) }.max(600);
        let dpi = unsafe { GetDpiForSystem() };
        let work_h = (h - 48).max(1);
        out.push(Monitor {
            name: "synthetic".into(),
            x: 0,
            y: 0,
            width: w,
            height: h,
            work_x: 0,
            work_y: 0,
            work_width: w,
            work_height: work_h,
            dpi: if dpi == 0 { 96 } else { dpi },
            is_primary: true,
            index: 0,
        });
    }
    out
}

/// Every display, in enumeration order. Cached — call [`invalidate`] when the
/// display topology changes (WM_DISPLAYCHANGE) so the next read re-queries.
pub fn all() -> Vec<Monitor> {
    if let Ok(g) = CACHE.lock() {
        if let Some(list) = g.as_ref() {
            return list.clone();
        }
    }
    let list = enumerate();
    if let Ok(mut g) = CACHE.lock() {
        *g = Some(list.clone());
    }
    list
}

/// Drop the cache. Safe to call from a broadcast/window-proc context.
pub fn invalidate() {
    if let Ok(mut g) = CACHE.lock() {
        *g = None;
    }
}

pub fn primary() -> Monitor {
    let list = all();
    list.iter()
        .find(|m| m.is_primary)
        .cloned()
        .unwrap_or_else(|| list[0].clone())
}

/// The display at `index`; any out-of-range or negative index (a config
/// written when a monitor was attached, read after it was unplugged) falls
/// back to the primary rather than panicking.
pub fn at(index: i32) -> Monitor {
    let list = all();
    if index >= 0 && (index as usize) < list.len() {
        return list[index as usize].clone();
    }
    primary()
}

/// Bounding box covering every display — what one wallpaper window has to
/// span to be visible on all of them.
pub fn virtual_bounds() -> (i32, i32, i32, i32) {
    let list = all();
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in &list {
        l = l.min(m.x);
        t = t.min(m.y);
        r = r.max(m.x + m.width);
        b = b.max(m.y + m.height);
    }
    if l > r || t > b {
        let p = primary();
        return (p.x, p.y, p.width, p.height);
    }
    (l, t, r - l, b - t)
}

pub fn from_hwnd(hwnd: isize) -> Option<Monitor> {
    if hwnd == 0 {
        return None;
    }
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon == 0 {
        return None;
    }
    let mut info = MonitorInfoEx {
        cb_size: std::mem::size_of::<MonitorInfoEx>() as u32,
        rc_monitor: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rc_work: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dw_flags: 0,
        sz_device_name: [0; 32],
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) } == 0 {
        return None;
    }
    // Match on the rect we were given — the cached list is the same
    // enumeration the handle came from.
    all().into_iter().find(|m| {
        m.x == info.rc_monitor.left
            && m.y == info.rc_monitor.top
            && m.width == info.rc_monitor.right - info.rc_monitor.left
            && m.height == info.rc_monitor.bottom - info.rc_monitor.top
    })
}

pub fn from_point(x: i32, y: i32) -> Option<Monitor> {
    let hmon = unsafe {
        MonitorFromPoint(
            Point { x, y },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    if hmon == 0 {
        return None;
    }
    let mut info = MonitorInfoEx {
        cb_size: std::mem::size_of::<MonitorInfoEx>() as u32,
        rc_monitor: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rc_work: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dw_flags: 0,
        sz_device_name: [0; 32],
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) } == 0 {
        return None;
    }
    all().into_iter().find(|m| {
        m.x == info.rc_monitor.left
            && m.y == info.rc_monitor.top
            && m.width == info.rc_monitor.right - info.rc_monitor.left
            && m.height == info.rc_monitor.bottom - info.rc_monitor.top
    })
}

/// Union of every display's work area — the envelope a draggable window may
/// be moved in (smaller than [`virtual_bounds`], because it excludes the
/// taskbar strip on each screen).
pub fn work_union() -> (i32, i32, i32, i32) {
    let list = all();
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in &list {
        l = l.min(m.work_x);
        t = t.min(m.work_y);
        r = r.max(m.work_x + m.work_width);
        b = b.max(m.work_y + m.work_height);
    }
    if l > r || t > b {
        let p = primary();
        return (p.work_x, p.work_y, p.work_width, p.work_height);
    }
    (l, t, r - l, b - t)
}

/// Human-readable topology for logs and the diagnostics panel.
pub fn summary() -> String {
    let list = all();
    let (vx, vy, vw, vh) = virtual_bounds();
    let mut out = format!("displays={} virtual={}x{}+{}+{}", list.len(), vw, vh, vx, vy);
    for m in &list {
        out.push_str(&format!(
            " | [{}] {} {}x{}+{}+{} work={}x{}+{}+{} dpi={}",
            m.index,
            if m.is_primary { "primary" } else { "second" },
            m.width,
            m.height,
            m.x,
            m.y,
            m.work_width,
            m.work_height,
            m.work_x,
            m.work_y,
            m.dpi
        ));
    }
    out
}
