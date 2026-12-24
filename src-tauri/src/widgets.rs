//! Desktop widgets: free-floating info panels on the wallpaper surface.
//!
//! Same surface as the boxes layer (see `desktop_boxes` and
//! `platform/boxes_layer`): widgets render inside the engine wallpaper window
//! and only the pixels covered by a widget capture the mouse. That is why a
//! widget is a plain rect + kind + options bundle — Rust owns persistence and
//! hit geometry, the WebView owns the visuals.
//!
//! Widget set follows what Rainmeter/Windows widget suites actually ship:
//! clock, weather, system monitor, calendar, quick note, media/volume,
//! countdown, launcher. Each is one `options` object so a new kind does not
//! need a schema bump; unknown keys survive a round trip.

use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static WIDGETS_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| crate::paths::root());
    let _ = std::fs::create_dir_all(&dir);
    let _ = WIDGETS_PATH.set(dir.join("nextdesktop-widgets.json"));
}

fn widgets_path() -> PathBuf {
    WIDGETS_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| crate::paths::root().join("nextdesktop-widgets.json"))
}

/// Widget-layer theme. Mirrors `BoxThemeSettings` so the panel can offer the
/// same two knobs (glass opacity / backdrop blur) plus widget-only behaviours.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetTheme {
    /// Glass darkness 0.0-1.0 (higher = more opaque).
    pub opacity: f64,
    /// backdrop-filter blur radius in px (0 = off).
    pub blur: f64,
    /// Drop shadow under each panel (Rainmeter-style separation from wallpaper).
    pub shadow: bool,
    /// Snap to a 8 px grid / screen edges while dragging.
    pub snap: bool,
    /// Show a small kind caption above each widget when hovering.
    pub labels: bool,
}

impl Default for WidgetTheme {
    fn default() -> Self {
        Self {
            opacity: 0.68,
            blur: 16.0,
            shadow: true,
            snap: true,
            labels: true,
        }
    }
}

/// One desktop widget. Geometry is CSS px in wallpaper-window coordinates,
/// exactly like `DesktopBoxDto`, so the existing hit-test scale math applies.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetDto {
    pub id: String,
    /// "clock" | "weather" | "sysmon" | "calendar" | "note" | "media" |
    /// "countdown" | "launcher"
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// "" = theme default (#RRGGBB).
    pub accent: String,
    /// Design language: "glass" | "swiss" | "hud" | "press" | "moss". The
    /// page maps the older ids ("plate", "bare", "capsule", "ring",
    /// "hairline", "lcd") onto these, so a file written by an earlier build
    /// keeps its look instead of jumping to the default.
    pub style: String,
    pub visible: bool,
    /// Pinned: drag/resize handles are disabled in the layer.
    pub locked: bool,
    /// Mouse-transparent: painted, but never part of the hit rects.
    pub click_through: bool,
    /// Per-widget glass opacity override. 0 = follow the theme.
    pub opacity: f64,
    /// Kind-specific settings (note text, launcher paths, countdown target...).
    pub options: Value,
}

impl Default for WidgetDto {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "clock".into(),
            x: 40.0,
            y: 40.0,
            w: 300.0,
            h: 160.0,
            accent: String::new(),
            style: "glass".into(),
            visible: true,
            locked: false,
            click_through: false,
            opacity: 0.0,
            options: json!({}),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetsFile {
    pub layer_enabled: bool,
    #[serde(default)]
    pub settings: WidgetTheme,
    pub widgets: Vec<WidgetDto>,
}

impl Default for WidgetsFile {
    fn default() -> Self {
        Self {
            layer_enabled: false,
            settings: WidgetTheme::default(),
            widgets: Vec::new(),
        }
    }
}

pub fn load_widgets() -> WidgetsFile {
    std::fs::read_to_string(widgets_path())
        .ok()
        // Tolerate a UTF-8 BOM (Notepad / PowerShell) like the boxes file.
        .map(|s| s.trim_start_matches('\u{feff}').to_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_widgets(file: &WidgetsFile) -> Result<(), String> {
    let s = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    if let Some(parent) = widgets_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(widgets_path(), s).map_err(|e| e.to_string())
}

pub fn widgets_json() -> Value {
    serde_json::to_value(load_widgets()).unwrap_or_else(|_| json!({ "widgets": [] }))
}

pub fn layer_enabled() -> bool {
    load_widgets().layer_enabled
}

pub fn set_layer_enabled(enabled: bool) -> Result<(), String> {
    let mut file = load_widgets();
    file.layer_enabled = enabled;
    save_widgets(&file)
}

/// First enable: one clock. Weather has its own layer, and playback / CPU /
/// disk belong to the dock, so seeding a column of widgets would only put
/// information on the desk twice.
pub fn ensure_starter_widgets() -> bool {
    let mut file = load_widgets();
    if !file.widgets.is_empty() {
        return false;
    }
    file.widgets = vec![WidgetDto {
        id: "w-clock".into(),
        kind: "clock".into(),
        x: 60.0,
        y: 60.0,
        w: 430.0,
        h: 212.0,
        style: "swiss".into(),
        options: json!({ "seconds": false, "date": true, "format": "24h" }),
        ..Default::default()
    }];
    let _ = save_widgets(&file);
    true
}

/// Pull stranded widgets back on screen after a resolution / monitor change.
/// Returns the number moved, same contract as `desktop_boxes::clamp_to_desktop`.
pub fn clamp_to_desktop(width: f64, height: f64) -> usize {
    if width < 200.0 || height < 200.0 {
        return 0;
    }
    let mut file = load_widgets();
    let mut moved = 0usize;
    for w in file.widgets.iter_mut() {
        let nx = w.x.clamp(0.0, (width - w.w).max(0.0));
        let ny = w.y.clamp(0.0, (height - w.h).max(0.0));
        if (nx - w.x).abs() > 0.5 || (ny - w.y).abs() > 0.5 {
            w.x = nx;
            w.y = ny;
            moved += 1;
        }
    }
    if moved > 0 {
        let _ = save_widgets(&file);
    }
    moved
}

// ---------------------------------------------------------------------------
// Live data: system monitor + media. Kept in this module because both are
// widget-only read paths (the dock draws its own native copies).
// ---------------------------------------------------------------------------

/// CPU load needs two samples; this remembers the previous idle/total pair.
static CPU_SAMPLE: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn cpu_percent() -> f64 {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }
    fn ticks(t: FileTime) -> u64 {
        ((t.high as u64) << 32) | t.low as u64
    }

    let mut idle = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return 0.0;
    }
    // kernel already contains idle on Windows.
    let total = ticks(kernel) + ticks(user);
    let idle_ticks = ticks(idle);
    let prev = CPU_SAMPLE.lock().ok().and_then(|g| *g);
    let _ = CPU_SAMPLE.lock().map(|mut g| *g = Some((idle_ticks, total)));
    let Some((prev_idle, prev_total)) = prev else {
        return 0.0;
    };
    let dt = total.saturating_sub(prev_total) as f64;
    if dt <= 0.0 {
        return 0.0;
    }
    let di = idle_ticks.saturating_sub(prev_idle) as f64;
    (((dt - di) / dt) * 100.0).clamp(0.0, 100.0)
}

#[cfg(windows)]
fn memory() -> (u64, u64) {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0, 0);
    }
    (m.total_phys, m.total_phys.saturating_sub(m.avail_phys))
}

#[cfg(windows)]
fn disk_c() -> (u64, u64) {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let drive = format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
    let wide: Vec<u16> = drive.encode_utf16().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    if unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            &mut total,
            &mut total_free,
        )
    } == 0
    {
        return (0, 0);
    }
    (total, total.saturating_sub(total_free))
}

#[cfg(windows)]
fn uptime_secs() -> u64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetTickCount64() -> u64;
    }
    unsafe { GetTickCount64() / 1000 }
}

#[cfg(not(windows))]
fn cpu_percent() -> f64 {
    0.0
}
#[cfg(not(windows))]
fn memory() -> (u64, u64) {
    (0, 0)
}
#[cfg(not(windows))]
fn disk_c() -> (u64, u64) {
    (0, 0)
}
#[cfg(not(windows))]
fn uptime_secs() -> u64 {
    0
}

fn gb(bytes: u64) -> f64 {
    (bytes as f64 / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0
}

fn pct(used: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    ((used as f64 / total as f64) * 1000.0).round() / 10.0
}

/// Everything the sysmon widget paints, in one round trip. Deliberately small
/// pieces (two FFI calls + one battery read) so a 1.5 s poll is free.
pub fn system_stats() -> Value {
    let (mem_total, mem_used) = memory();
    let (disk_total, disk_used) = disk_c();
    let (has_battery, battery_percent, on_ac) = crate::platform::power_status();
    json!({
        "cpuPercent": (cpu_percent() * 10.0).round() / 10.0,
        "cpuCount": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        "memUsedGb": gb(mem_used),
        "memTotalGb": gb(mem_total),
        "memPercent": pct(mem_used, mem_total),
        "diskUsedGb": gb(disk_used),
        "diskTotalGb": gb(disk_total),
        "diskPercent": pct(disk_used, disk_total),
        "uptimeSec": uptime_secs(),
        "battery": {
            "has": has_battery,
            "percent": battery_percent,
            "onAc": on_ac,
        },
    })
}

/// Every fixed volume, worst-filled first. The dock draws one micro bar per
/// volume, so a four-drive desktop reads at a glance instead of being collapsed
/// into one average nobody can act on.
#[cfg(windows)]
pub fn disk_volumes() -> Vec<(String, f64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        // DRIVE_FIXED only: card readers and network mounts come and go, and a
        // bar that appears and vanishes is worse than no bar.
        if unsafe { GetDriveTypeW(wide.as_ptr()) } != 3 {
            continue;
        }
        let (mut free, mut total, mut ftotal) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut ftotal) } == 0 {
            continue;
        }
        if total == 0 {
            continue;
        }
        out.push((root, pct(total.saturating_sub(free), total)));
    }
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}

#[cfg(not(windows))]
pub fn disk_volumes() -> Vec<(String, f64)> {
    Vec::new()
}

/// GPU utilisation from NVML (the driver library, no process spawn). `None`
/// when the machine has no NVIDIA driver — the dock then simply omits the bar
/// instead of drawing a permenantly empty one.
#[cfg(windows)]
pub fn gpu_percent() -> Option<f64> {
    #[repr(C)]
    struct Util {
        gpu: u32,
        memory: u32,
    }
    type InitFn = unsafe extern "system" fn() -> i32;
    type HandleFn = unsafe extern "system" fn(u32, *mut *mut core::ffi::c_void) -> i32;
    type UtilFn = unsafe extern "system" fn(*mut core::ffi::c_void, *mut Util) -> i32;

    struct Nvml {
        device: *mut core::ffi::c_void,
        util: UtilFn,
    }
    // The handle is an opaque driver pointer; it is only ever touched through
    // NVML's own thread-safe calls.
    unsafe impl Send for Nvml {}
    unsafe impl Sync for Nvml {}

    static NVML: std::sync::OnceLock<Option<Nvml>> = std::sync::OnceLock::new();

    let nv = NVML.get_or_init(|| {
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryW(name: *const u16) -> isize;
            fn GetProcAddress(module: isize, name: *const u8) -> isize;
        }
        unsafe {
            let path: Vec<u16> = "nvml.dll"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let lib = LoadLibraryW(path.as_ptr());
            if lib == 0 {
                return None;
            }
            let p_init = GetProcAddress(lib, b"nvmlInit_v2\0".as_ptr() as *const u8);
            let p_index = GetProcAddress(lib, b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr() as *const u8);
            let p_util = GetProcAddress(lib, b"nvmlDeviceGetUtilizationRates\0".as_ptr() as *const u8);
            if p_init == 0 || p_index == 0 || p_util == 0 {
                return None;
            }
            let init: InitFn = std::mem::transmute(p_init);
            let by_index: HandleFn = std::mem::transmute(p_index);
            let util: UtilFn = std::mem::transmute(p_util);
            if init() != 0 {
                return None;
            }
            let mut device: *mut core::ffi::c_void = std::ptr::null_mut();
            if by_index(0, &mut device) != 0 {
                return None;
            }
            Some(Nvml { device, util })
        }
    });

    let n = nv.as_ref()?;
    let mut u = Util { gpu: 0, memory: 0 };
    if unsafe { (n.util)(n.device, &mut u) } != 0 {
        return None;
    }
    Some(u.gpu as f64)
}

#[cfg(not(windows))]
pub fn gpu_percent() -> Option<f64> {
    None
}
