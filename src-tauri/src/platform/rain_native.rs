//! Lightweight native weather overlay (no WebView).
//!
//! Performance rules:
//! - max ~350 particles, 30fps
//! - never full-screen CPU flash fills
//! - immersive mode: ONLY window-edge splashes + bottom drips + taskbar puddle
//! - occluders sampled every 400ms (cheap), not per-frame

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type LRESULT = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;
#[allow(non_camel_case_types)]
type HDC = isize;
#[allow(non_camel_case_types)]
type HINSTANCE = isize;
#[allow(non_camel_case_types)]
type HICON = isize;
#[allow(non_camel_case_types)]
type HBRUSH = isize;
#[allow(non_camel_case_types)]
type HCURSOR = isize;
#[allow(non_camel_case_types)]
type HMENU = isize;
#[allow(non_camel_case_types)]
type HBITMAP = isize;
#[allow(non_camel_case_types)]
type HGDIOBJ = isize;

const GWL_EXSTYLE: i32 = -20;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SW_SHOW: i32 = 5;
const SW_HIDE: i32 = 0;
/// Show without activating — the overlay is `WS_EX_NOACTIVATE`, and stealing
/// focus from a fullscreen app on resume would be the worst possible timing.
const SW_SHOWNA: i32 = 8;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
// HWND_TOP (0), NOT TOPMOST: rain must cover normal windows but sit BELOW
// the topmost band (taskbar). A fullscreen topmost layer is what buried the
// taskbar — normal-band top keeps the taskbar visible above the rain.
const HWND_TOP: HWND = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    cx: i32,
    cy: i32,
}
#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}
#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}
#[repr(C)]
struct BitmapInfo {
    bmi_header: BitmapInfoHeader,
    bmi_colors: [u32; 1],
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: HWND,
        hwnd_child_after: HWND,
        lpsz_class: *const u16,
        lpsz_window: *const u16,
    ) -> HWND;
    fn GetWindowRect(hwnd: HWND, rect: *mut R) -> BOOL;
    fn GetWindow(hwnd: HWND, ucmd: u32) -> HWND;
    fn GetTopWindow(hwnd: HWND) -> HWND;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, n_index: i32, v: isize) -> isize;
    fn SetWindowPos(
        hwnd: HWND,
        after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> BOOL;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
    fn RegisterClassW(wc: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        hinstance: HINSTANCE,
        param: *mut std::ffi::c_void,
    ) -> HWND;
    fn DestroyWindow(hwnd: HWND) -> BOOL;
    fn UpdateLayeredWindow(
        hwnd: HWND,
        dst_dc: HDC,
        dst_pt: *const Point,
        size: *const Size,
        src_dc: HDC,
        src_pt: *const Point,
        key: u32,
        blend: *const BlendFunction,
        flags: u32,
    ) -> BOOL;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn PeekMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    fn TranslateMessage(msg: *const Msg) -> BOOL;
    fn DispatchMessageW(msg: *const Msg) -> LRESULT;
}

const PM_REMOVE: u32 = 0x0001;

#[repr(C)]
#[derive(Clone, Copy)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn DeleteDC(hdc: HDC) -> BOOL;
    fn CreateDIBSection(
        hdc: HDC,
        bmi: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut u8,
        section: isize,
        offset: u32,
    ) -> HBITMAP;
    fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(obj: HGDIOBJ) -> BOOL;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct R {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct WndClass {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, usize, isize) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[allow(non_camel_case_types)]
type WPARAM = usize;

unsafe extern "system" fn wnd_proc(_h: HWND, _m: u32, _w: WPARAM, _l: isize) -> LRESULT {
    0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RainPreset {
    Clear,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Shower,
    SnowShower,
    Thunder,
    Hail,
    Sandstorm,
    Wind,
    Rainbow,
    Leaves,
    Fireflies,
    Aurora,
    Frost,
}

impl RainPreset {
    pub fn parse(s: &str) -> Self {
        match s {
            "clear" => Self::Clear,
            "cloudy" => Self::Cloudy,
            "fog" => Self::Fog,
            "drizzle" => Self::Drizzle,
            "snow" => Self::Snow,
            "shower" => Self::Shower,
            "snow_shower" => Self::SnowShower,
            "thunder" => Self::Thunder,
            "hail" => Self::Hail,
            "sandstorm" => Self::Sandstorm,
            "wind" => Self::Wind,
            "rainbow" => Self::Rainbow,
            "leaves" => Self::Leaves,
            "fireflies" => Self::Fireflies,
            "aurora" => Self::Aurora,
            "frost" => Self::Frost,
            _ => Self::Rain,
        }
    }
}

#[derive(Clone, Copy)]
pub struct RainParams {
    pub preset: RainPreset,
    pub intensity: f32,
    pub wind_deg: f32,
    pub wind_kmh: f32,
    pub paused: bool,
    /// true = immersive (edge effects only, no full-screen rain)
    pub immersive: bool,
}

impl Default for RainParams {
    fn default() -> Self {
        Self {
            preset: RainPreset::Rain,
            intensity: 0.8,
            wind_deg: 200.0,
            wind_kmh: 12.0,
            paused: false,
            immersive: false,
        }
    }
}

pub struct RainOverlay {
    running: Arc<AtomicBool>,
    params: Arc<Mutex<RainParams>>,
    handle: Option<JoinHandle<()>>,
    hwnd: Option<HWND>,
    last_msg: String,
    /// Buffer resolution of the live overlay — the display watcher replays it
    /// against new desktop bounds instead of guessing a quality level.
    last_render: Option<(usize, usize)>,
}

impl Default for RainOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl RainOverlay {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            params: Arc::new(Mutex::new(RainParams::default())),
            handle: None,
            hwnd: None,
            last_msg: "off".into(),
            last_render: None,
        }
    }

    pub fn set_params(&self, p: RainParams) {
        if let Ok(mut g) = self.params.lock() {
            *g = p;
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn hwnd(&self) -> Option<isize> {
        self.hwnd
    }

    pub fn status(&self) -> String {
        format!(
            "native_weather running={} hwnd={:?} last={}",
            self.running.load(Ordering::SeqCst),
            self.hwnd,
            self.last_msg
        )
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // Detach — join on a blocked paint/GetMessage thread freezes the UI.
        let _ = self.handle.take();
        if let Some(h) = self.hwnd.take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
        self.hwnd = None;
        self.last_render = None;
        self.last_msg = "stopped".into();
    }

    pub fn start_overlay(
        &mut self,
        window: (i32, i32, i32, i32),
        render: (usize, usize),
        _label: &str,
    ) -> Result<String, String> {
        self.stop();
        let (x, y, w, h) = window;
        let (rw, rh) = (render.0.clamp(320, 1920), render.1.clamp(240, 1080));
        self.last_render = Some((rw, rh));
        let params = self.params.clone();
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);

        // CreateWindowEx + UpdateLayeredWindow MUST share one thread.
        // Creating on the command thread and painting on a worker made the
        // layered window never show (weather "invisible").
        let (tx, rx) = std::sync::mpsc::channel::<Result<(HWND, String), String>>();
        self.handle = Some(std::thread::spawn(move || {
            let class = wide("STATIC");
            let title = wide("NexDeskWeather");
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    x,
                    y,
                    w,
                    h,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if hwnd == 0 {
                let _ = tx.send(Err("CreateWindowExW failed".into()));
                return;
            }
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE;
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let msg = format!("overlay {w}x{h} buf {rw}x{rh}");
            let _ = tx.send(Ok((hwnd, msg.clone())));
            rain_loop(hwnd, x, y, w, h, rw, rh, running, params);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }));

        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok((hwnd, msg))) => {
                self.hwnd = Some(hwnd);
                self.last_msg = msg.clone();
                Ok(msg)
            }
            Ok(Err(e)) => {
                self.last_msg = e.clone();
                Err(e)
            }
            Err(_) => {
                self.last_msg = "天气层启动超时".into();
                Err(self.last_msg.clone())
            }
        }
    }

    pub fn start_desktop(&mut self) -> Result<String, String> {
        let (x, y, w, h) = super::monitors::virtual_bounds();
        self.start_overlay((x, y, w, h), (960, 540), "desktop")
    }

    /// Re-mount the live overlay at `window` (the new virtual desktop bounds),
    /// keeping the buffer resolution it started with. Only meaningful while
    /// running — callers check `is_running()` first.
    pub fn rematch_display(&mut self, window: (i32, i32, i32, i32)) -> Result<String, String> {
        let render = self.last_render.ok_or("weather overlay not running")?;
        self.start_overlay(window, render, "rematch")
    }
}

struct Drop {
    x: f32,
    y: f32,
    z: f32,
    vx: f32,
    vy: f32,
}

fn collect_occluders() -> Vec<R> {
    let mut out = Vec::new();
    let mut hwnd = unsafe { GetTopWindow(0) };
    let mut guard = 0i32;
    let self_pid = std::process::id();
    while hwnd != 0 && guard < 80 {
        guard += 1;
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if pid != self_pid {
                let mut rc = R {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 {
                    let w = rc.right - rc.left;
                    let h = rc.bottom - rc.top;
                    if w > 80 && h > 60 && !(w > 1800 && h > 900 && rc.left <= 0 && rc.top <= 0) {
                        out.push(rc);
                    }
                }
            }
        }
        hwnd = unsafe { GetWindow(hwnd, 5) }; // GW_HWNDNEXT
    }
    out
}

fn rain_loop(
    hwnd: HWND,
    ox: i32,
    oy: i32,
    win_w: i32,
    win_h: i32,
    buf_w: usize,
    buf_h: usize,
    running: Arc<AtomicBool>,
    params: Arc<Mutex<RainParams>>,
) {
    let screen_dc = unsafe { GetDC(0) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };

    let make_dib = |w: usize, h: usize, bits: *mut *mut u8| -> HBITMAP {
        let bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w as i32,
                bi_height: -(h as i32),
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: BI_RGB,
                bi_size_image: (w * h * 4) as u32,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        unsafe { CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, bits, 0, 0) }
    };

    let mut buf_bits: *mut u8 = std::ptr::null_mut();
    let buf_dib = make_dib(buf_w, buf_h, &mut buf_bits);
    let mut dst_bits: *mut u8 = std::ptr::null_mut();
    let dst_w = win_w.max(1) as usize;
    let dst_h = win_h.max(1) as usize;
    let dst_dib = make_dib(dst_w, dst_h, &mut dst_bits);
    if buf_dib == 0 || dst_dib == 0 || buf_bits.is_null() || dst_bits.is_null() {
        unsafe {
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
        }
        return;
    }
    let old = unsafe { SelectObject(mem_dc, buf_dib) };

    let mut particles: Vec<Drop> = Vec::new();
    let mut drips: Vec<Drop> = Vec::new();
    let mut last = Instant::now();
    let mut tick = 0.0f32;
    let mut water = 0.0f32;
    let mut occluders = collect_occluders();
    let mut last_occ = Instant::now();
    let mut hidden = false;

    while running.load(Ordering::SeqCst) {
        // Pump messages on THIS thread so the layered window stays alive.
        unsafe {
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
                let _ = DispatchMessageW(&msg);
            }
        }

        // Suspended (fullscreen app on top, or battery saver): hide the layer
        // once and idle. Painting rain nobody can see was the whole cost.
        if crate::platform::suspend::is_suspended() != hidden {
            hidden = !hidden;
            unsafe {
                let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNA });
            }
        }
        if hidden {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }

        let now = Instant::now();
        let dt = (now - last).as_secs_f32().min(0.06);
        last = now;
        tick += dt;

        if now.duration_since(last_occ) > Duration::from_millis(400) {
            occluders = collect_occluders();
            last_occ = now;
        }

        let cfg = *params.lock().unwrap();
        let intensity = cfg.intensity.clamp(0.0, 1.0);

        // clear buffer (fast)
        unsafe {
            std::ptr::write_bytes(buf_bits, 0, buf_w * buf_h * 4);
        }

        let w = buf_w as f32;
        let h = buf_h as f32;
        // scale from window px → buffer px
        let sx = w / dst_w as f32;
        let sy = h / dst_h as f32;

        let active = !cfg.paused && intensity > 0.03 && cfg.preset != RainPreset::Clear;

        // Puddle (taskbar-ish bottom band), capped
        if active && cfg.immersive {
            water = (water + dt * intensity * 0.08).min(1.0);
        } else {
            water = (water - dt * 0.03).max(0.0);
        }
        if water > 0.02 {
            let max_h = (h * 0.10).min(48.0);
            let ph = water * max_h;
            let y0 = h - ph;
            for y in y0 as i32..h as i32 {
                for x in (0..buf_w as i32).step_by(3) {
                    let a = 40.0 + 80.0 * (1.0 - (y as f32 - y0) / ph.max(1.0));
                    put(buf_bits, buf_w, buf_h, x, y, 80, 120, 200, a as u8);
                }
            }
        }

        if active {
            if cfg.immersive {
                // Edge-only: splashes + drips, NO full-screen fall
                for r in occluders.iter().take(12) {
                    let (rx, ry, rw, rh) = (
                        (r.left as f32 * sx),
                        (r.top as f32 * sy),
                        (r.right - r.left) as f32 * sx,
                        (r.bottom - r.top) as f32 * sy,
                    );
                    if rw < 8.0 || rh < 8.0 {
                        continue;
                    }
                    // top edge spark
                    if rand() < dt * intensity * 3.0 {
                        let x = rx + rand() * rw;
                        let y = ry;
                        for i in 0..3 {
                            put(
                                buf_bits,
                                buf_w,
                                buf_h,
                                x as i32 + i,
                                y as i32 - i,
                                220,
                                235,
                                255,
                                180,
                            );
                        }
                    }
                    // bottom drips
                    if drips.len() < 80 && rand() < dt * intensity * 4.0 {
                        drips.push(Drop {
                            x: rx + rand() * rw,
                            y: ry + rh,
                            z: 0.5,
                            vx: 0.0,
                            vy: 80.0 + rand() * 120.0,
                        });
                    }
                }
                for d in drips.iter_mut() {
                    d.vy += 420.0 * dt;
                    d.y += d.vy * dt;
                    if d.y < h + 10.0 {
                        put(
                            buf_bits,
                            buf_w,
                            buf_h,
                            d.x as i32,
                            d.y as i32,
                            180,
                            210,
                            255,
                            200,
                        );
                    }
                }
                drips.retain(|d| d.y < h + 20.0);
            } else {
                // wallpaper mode: light free-fall
                let target = match cfg.preset {
                    RainPreset::Snow | RainPreset::SnowShower => 320,
                    RainPreset::Drizzle => 220,
                    _ => 480,
                };
                while particles.len() < target {
                    particles.push(Drop {
                        x: rand() * w,
                        y: rand() * h,
                        z: rand(),
                        vx: 0.0,
                        vy: 0.0,
                    });
                }
                let is_snow = matches!(cfg.preset, RainPreset::Snow | RainPreset::SnowShower);
                for p in particles.iter_mut() {
                    if is_snow {
                        p.vy = 50.0 * (0.5 + p.z);
                        p.vx = 10.0 * (tick + p.z).sin();
                    } else {
                        p.vy = 700.0 * (0.7 + p.z * 0.5);
                        p.vx = 40.0 * (cfg.wind_kmh / 20.0);
                    }
                    p.x += p.vx * dt;
                    p.y += p.vy * dt;
                    if p.y > h {
                        p.y = -8.0;
                        p.x = rand() * w;
                    }
                    if is_snow {
                        put(buf_bits, buf_w, buf_h, p.x as i32, p.y as i32, 240, 245, 255, 180);
                    } else {
                        let len = (14.0 + p.z * 22.0) as i32;
                        for i in 0..len {
                            put(
                                buf_bits,
                                buf_w,
                                buf_h,
                                p.x as i32,
                                p.y as i32 - i,
                                190,
                                215,
                                255,
                                210,
                            );
                        }
                    }
                }
            }
        }

        // scale buffer → window (nearest)
        scale_nearest(buf_bits, buf_w, buf_h, dst_bits, dst_w, dst_h);

        let dst = Point { x: ox, y: oy };
        let src = Point { x: 0, y: 0 };
        let size = Size {
            cx: dst_w as i32,
            cy: dst_h as i32,
        };
        let blend = BlendFunction {
            blend_op: AC_SRC_OVER,
            blend_flags: 0,
            source_constant_alpha: 255,
            alpha_format: AC_SRC_ALPHA,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                &dst,
                &size,
                mem_dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            );
        }

        // ~30 fps
        std::thread::sleep(Duration::from_millis(33));
    }

    unsafe {
        SelectObject(mem_dc, old);
        DeleteObject(buf_dib);
        DeleteObject(dst_dib);
        DeleteDC(mem_dc);
        ReleaseDC(0, screen_dc);
    }
}

fn put(bits: *mut u8, w: usize, h: usize, x: i32, y: i32, b: u8, g: u8, r: u8, a: u8) {
    if x < 0 || y < 0 || x as usize >= w || y as usize >= h || a == 0 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    unsafe {
        let p = bits.add(idx);
        *p = ((b as u16 * a as u16) / 255) as u8;
        *p.add(1) = ((g as u16 * a as u16) / 255) as u8;
        *p.add(2) = ((r as u16 * a as u16) / 255) as u8;
        *p.add(3) = a;
    }
}

fn scale_nearest(src: *const u8, sw: usize, sh: usize, dst: *mut u8, dw: usize, dh: usize) {
    unsafe {
        if sw == dw && sh == dh {
            std::ptr::copy_nonoverlapping(src, dst, sw * sh * 4);
            return;
        }
        for y in 0..dh {
            let sy = y * sh / dh;
            for x in 0..dw {
                let sx = x * sw / dw;
                let sp = (sy * sw + sx) * 4;
                let dp = (y * dw + x) * 4;
                *dst.add(dp) = *src.add(sp);
                *dst.add(dp + 1) = *src.add(sp + 1);
                *dst.add(dp + 2) = *src.add(sp + 2);
                *dst.add(dp + 3) = *src.add(sp + 3);
            }
        }
    }
}

fn rand() -> f32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static S: AtomicU64 = AtomicU64::new(0x9e3779b97f4a7c15);
    let mut x = S.fetch_add(0x9e3779b97f4a7c15, Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    (x % 1000) as f32 / 1000.0
}

pub fn describe_desktop() -> String {
    "native_weather".into()
}

pub fn rand_f() -> f32 {
    rand()
}
