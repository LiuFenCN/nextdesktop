//! Lightweight native weather overlay (no WebView).
//!
//! Performance rules:
//! - max ~480 particles (drizzle 220 / snow 320 / rain 480), 30fps
//! - never full-screen CPU flash fills
//! - immersive adds window-edge splashes, bottom drips and a taskbar puddle on
//!   top of the fall — the fall itself is drawn in both modes, because this
//!   overlay is the only rain painter while the OS wallpaper is showing
//! - occluders sampled every 400ms (cheap), not per-frame

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LRESULT = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;
#[allow(non_camel_case_types)]
type HINSTANCE = isize;
#[allow(non_camel_case_types)]
type HMENU = isize;
#[allow(non_camel_case_types)]
type HBITMAP = isize;

const GWL_EXSTYLE: i32 = -20;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
/// 0x8, not 0x80000 (that is LAYERED). Needed *at creation*: see the long note
/// on `HWND_TOP` below — a background process may not raise a window past the
/// foreground one, but a window created topmost is put in that band by the
/// window manager before anyone can object.
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOPMOST_ISIZE: isize = 0x0000_0008;
const SW_SHOW: i32 = 5;
const SW_HIDE: i32 = 0;
/// Show without activating — the overlay is `WS_EX_NOACTIVATE`, and stealing
/// focus from a fullscreen app on resume would be the worst possible timing.
const SW_SHOWNA: i32 = 8;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_SHOWWINDOW: u32 = 0x0040;
const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
// Z-order. The old note here said "HWND_TOP, not TOPMOST: rain must cover
// normal windows but sit BELOW the topmost band (taskbar)". It was wrong about
// what the normal band can do: measured with the layer at 450 ms re-raise, its
// index in the z-order stayed at 61..82 — the raise was simply *refused*. A
// background process may not move its window above the foreground one, so
// every app the user clicked buried the rain and the layer was visible on the
// bare desktop only ("开了就没了", "雨只有桌面那几条缝里有").
// Creating the window topmost is the one form of that request Windows honours:
// it happens before anyone can post an input event, and the topmost band is
// never covered by a normal window again. The cost is that the layer now sits
// above the taskbar and the Dock, which is why the sky/ground pass clips the
// taskbar strip as well as every app window (see `collect_occluders`).
const HWND_TOPMOST: HWND = -1;
/// Top of the *normal* band — where 壁纸层 belongs.
const HWND_TOP: HWND = 0;

use crate::win32::{
    BlendFunction, Bmi, BmiHeader, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDC, Point, ReleaseDC, SelectObject, UpdateLayeredWindow,
};

#[link(name = "user32")]
extern "system" {
    fn GetWindowRect(hwnd: HWND, rect: *mut R) -> BOOL;
    fn GetWindow(hwnd: HWND, ucmd: u32) -> HWND;
    fn GetTopWindow(hwnd: HWND) -> HWND;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
    fn IsWindow(hwnd: HWND) -> BOOL;
    fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> BOOL;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn GetForegroundWindow() -> HWND;
    fn GetLastError() -> u32;
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, n_index: i32, v: isize) -> isize;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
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
    fn PeekMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    fn TranslateMessage(msg: *const Msg) -> BOOL;
    fn DispatchMessageW(msg: *const Msg) -> LRESULT;
    fn GetClassNameW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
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

#[derive(Clone)]
struct R {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    /// Handle this rect came from. `#[repr(C)]` puts it *after* the four
    /// LONG fields, so `GetWindowRect` (which writes exactly those four) is
    /// still safe to call on this struct.
    hwnd: isize,
    /// Visible top / bottom edge segments after clipping against windows in
    /// front. Physical px; empty = whole window width.
    top_segs: Vec<(i32, i32)>,
    bot_segs: Vec<(i32, i32)>,
}

/// Do these window rectangles cover the whole layer?
///
/// The 沉浸 layer paints *underneath* the application windows, so once those
/// windows tile the layer not a single pixel of it reaches the screen — and
/// drawing plus presenting a full-screen surface for that is the most expensive
/// thing the loop does (measured 20 ms draw + 13 ms present per frame at
/// 2560×1440, i.e. ~55% of a core while the user is working in a maximized
/// browser).
///
/// Sweep over the band edges: a handful of windows and a handful of bands, so
/// this costs microseconds. The comparison runs against the layer *above the
/// system bar* (`work_bottom`): with a visible taskbar, the strip below the
/// work area belongs to the bar, which is opaque and never a place the effect
/// can be seen — counting it against the windows would leave the optimized
/// case (maximized browser + taskbar showing) just short of the threshold on
/// every single frame. 99% is then generous on purpose: a rounded corner or a
/// 1 px border gap is not worth another frame.
fn rects_cover(rects: &[R], ox: i32, oy: i32, w: i32, h: i32, work_bottom: i32) -> bool {
    if w <= 0 || h <= 0 {
        return false;
    }
    let (x0, y0) = (ox, oy);
    let (x1, y1) = (ox + w, oy + h);
    // Only the part above the system bar can show the effect.
    let y1 = y1.min(work_bottom.max(y0));
    if y1 <= y0 {
        return true;
    }
    let area = (x1 - x0) as i64 * (y1 - y0) as i64;
    let mut clipped: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(rects.len());
    for r in rects {
        let l = r.left.max(x0);
        let t = r.top.max(y0);
        let rr = r.right.min(x1);
        let b = r.bottom.min(y1);
        if rr > l && b > t {
            clipped.push((l, t, rr, b));
        }
    }
    if clipped.is_empty() {
        return false;
    }
    let mut ys: Vec<i32> = Vec::with_capacity(clipped.len() * 2);
    for (_, t, _, b) in &clipped {
        ys.push(*t);
        ys.push(*b);
    }
    ys.sort_unstable();
    ys.dedup();
    let mut covered: i64 = 0;
    for band in ys.windows(2) {
        let (bt, bb) = (band[0], band[1]);
        if bb <= bt {
            continue;
        }
        let mut spans: Vec<(i32, i32)> = clipped
            .iter()
            .filter(|(_, t, _, b)| *t <= bt && *b >= bb)
            .map(|(l, _, r, _)| (*l, *r))
            .collect();
        if spans.is_empty() {
            continue;
        }
        spans.sort_unstable();
        let mut reach = i32::MIN;
        let mut run: i64 = 0;
        for (l, r) in spans {
            if l > reach {
                run += (r - l) as i64;
                reach = r;
            } else if r > reach {
                run += (r - reach) as i64;
                reach = r;
            }
        }
        covered += run * (bb - bt) as i64;
    }
    covered as f64 >= area as f64 * 0.99
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Put the weather layer in its one correct slot: **directly above the desktop**
/// (`Progman`) and below every application window.
///
/// Returns `true` when the window was *not* in that slot and had to be moved —
/// that is the signal the loop logs as a repair.
fn place_above_desktop(hwnd: HWND) -> bool {
    let desk = unsafe { FindWindowW(wide("Progman").as_ptr(), std::ptr::null()) };
    if desk == 0 || hwnd == 0 {
        return false;
    }
    // `GetWindow(desk, GW_HWNDPREV)` = the window currently sitting directly
    // above the desktop, i.e. exactly the slot this layer occupies.
    let prev = unsafe { GetWindow(desk, 3 /* GW_HWNDPREV */) };
    if prev == hwnd {
        // Already correct. Re-issuing `SetWindowPos` here was a bug of its own:
        // `after` used to fall back to `desk` (meaning "put me *below* the
        // desktop"), so every 450 ms the layer dropped behind the wallpaper
        // for one placement call and came back on the next tick.
        return false;
    }
    let after = if prev != 0 { prev } else { desk };
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        let _ = SetWindowPos(
            hwnd,
            after,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
    }
    true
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
            // 落叶 / 雨后彩虹 dropped on the user's request; an old config that
            // still says so falls back to plain rain instead of an empty sky.
            "rainbow" | "leaves" => Self::Rain,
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
    /// true = also draw window-edge splashes, drips and the taskbar puddle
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

    /// Re-assert the live layer without destroying it: show it if something
    /// hid it, and put it back directly above the desktop. Called from the
    /// settings panel when 叠加模式 changes, so 壁纸层 ↔ 沉浸 is visible at
    /// once instead of needing the weather switched off and on again.
    /// `None` = nothing is running (caller decides whether to restart it).
    pub fn reassert(&self) -> Option<String> {
        let hwnd = self.hwnd?;
        if !self.is_running() {
            return None;
        }
        let moved = place_above_desktop(hwnd);
        Some(if moved {
            "re-placed above desktop".into()
        } else {
            "already in place".into()
        })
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
        // A fresh generation flag per start. `stop()` flips this bool and then
        // detaches the thread; while it was a single shared Arc, a quick restart
        // flipped it back to true before the old frame loop noticed, so the old
        // thread kept painting a destroyed hwnd forever while the brand-new
        // window sat empty — that is exactly "沉浸什么都看不到".
        let running = Arc::new(AtomicBool::new(true));
        self.running = running.clone();

        // CreateWindowEx + UpdateLayeredWindow MUST share one thread.
        // Creating on the command thread and painting on a worker made the
        // layered window never show (weather "invisible").
        let (tx, rx) = std::sync::mpsc::channel::<Result<(HWND, String), String>>();
        self.handle = Some(std::thread::spawn(move || {
            let class = wide("STATIC");
            let title = wide("NextDesktopWeather");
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
                // Headless capture mode (`NEXDESK_WEATHER_DUMP`) never shows the
                // window: the frames are written to PNGs instead, so verifying
                // the effect no longer means putting an overlay on top of
                // whatever the user is doing.
                if dump_target().is_none() {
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
                    // Immediately, not 450 ms later: a window created at the top
                    // of the normal band is *in front of* every app for its first
                    // frames, so the rain flashed across the windows and then
                    // disappeared once the loop put it back under them. That flash
                    // is what the user kept reading as "开一秒就没了".
                    place_above_desktop(hwnd);
                }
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
    /// Per-particle phase so flakes and gusts never share one clock.
    phase: f32,
}

/// A near-camera snowflake: large enough that a six-armed crystal actually reads
/// as a crystal rather than as a dot. Far flakes stay dots — that is what
/// distance does — but if *every* flake is a dot the preset looks like TV static.
struct BigFlake {
    x: f32,
    y: f32,
    r: f32,
    /// Spin, in radians, drifting slowly so the arms catch the light.
    rot: f32,
    vx: f32,
    vy: f32,
    phase: f32,
}

/// Draw one six-armed snowflake: a main arm with two pairs of side branches per
/// arm, a small hex core, and a soft 1px halo so it sits in the scene instead of
/// floating like a sprite.
fn draw_flake(bits: *mut u8, w: usize, h: usize, fl: &BigFlake) {
    let arm_len = fl.r;
    let cos_a = |a: f32| a.cos();
    let sin_a = |a: f32| a.sin();

    // Halo first: a very cheap radial tint, low alpha, so edges are not razor
    // sharp against a busy wallpaper.
    let halo = ((arm_len * 0.65) as i32).max(1);
    let cx = fl.x as i32;
    let cy = fl.y as i32;
    for dy in -halo..=halo {
        for dx in -halo..=halo {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 > (halo * halo) as f32 {
                continue;
            }
            let t = 1.0 - (d2.sqrt() / halo as f32);
            put(
                bits, w, h, cx + dx, cy + dy, 226, 236, 252, (26.0 * t) as u8,
            );
        }
    }

    let a_main = 232u8;
    // Thicker pen for the near flakes: a 1px arm at 30 px radius is a hairline
    // that disappears against a photo wallpaper.
    let pen = if fl.r > 15.0 { 2i32 } else { 1i32 };
    for arm in 0..6 {
        let base = fl.rot + arm as f32 * std::f32::consts::PI / 3.0;
        // Main arm, drawn as a chain of dots.
        let steps = (arm_len * 2.6) as i32;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let x = fl.x + cos_a(base) * arm_len * t;
            let y = fl.y + sin_a(base) * arm_len * t;
            for ox in 0..pen {
                for oy in 0..pen {
                    put(bits, w, h, x as i32 + ox, y as i32 + oy, 255, 255, 255, a_main);
                }
            }
        }
        // Two pairs of side branches, like a real dendrite: shorter and
        // shallower near the tip.
        for (at, blen, bdeg) in [(0.46f32, 0.34f32, 34.0f32), (0.72, 0.22, 30.0)] {
            for sgn in [-1.0f32, 1.0] {
                let b = base + sgn * bdeg * std::f32::consts::PI / 180.0;
                let sx = fl.x + cos_a(base) * arm_len * at;
                let sy = fl.y + sin_a(base) * arm_len * at;
                let bs = (arm_len * blen * 2.0) as i32;
                for i in 1..=bs {
                    let t = i as f32 / bs as f32;
                    let x = sx + cos_a(b) * arm_len * blen * t;
                    let y = sy + sin_a(b) * arm_len * blen * t;
                    put(bits, w, h, x as i32, y as i32, 248, 252, 255, 200);
                }
            }
        }
    }
    // Hex core: a filled 3px centre keeps the arms from looking detached.
    for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1)] {
        put(bits, w, h, cx + dx, cy + dy, 255, 255, 255, 250);
    }
}

/// A landing splash, alive for half a second: a water sheet along the surface,
/// a bright core and a crown of jets flying out and fading.
///
/// It used to be a 1 px dot plus five 2 px sparks, which on a dark window read
/// as dust — "顶部水花看不见 / 再大一些" twice. `power` (0.55..1.35) makes one
/// impact land big and the next one small, so the edge does not look stencilled.
struct Splash {
    x: f32,
    y: f32,
    age: f32,
    power: f32,
    /// Per-impact random seed, so every splash spreads droplets at
    /// different angles / reaches instead of a stencilled symmetric crown.
    seed: f32,
    /// Visible segment bounds in buffer x: the film and droplets stay inside.
    lo: f32,
    hi: f32,
    /// Own lifetime in seconds, jittered per impact. A fixed 0.62 s life made
    /// every splash born on the same frame spread and fade in lockstep, so
    /// several windows' edges read as one synchronized ripple.
    life: f32,
}

/// Water hanging under a window's bottom edge: grows while it rains, runs
/// out of drips from its own lip, and dies when the window moves away.
/// This is the "先有一点积水,再滴水" the wall used to lack — before it, drops
/// simply appeared under the edge with nothing to come *from*.
struct Band {
    left: f32,
    right: f32,
    /// The glass edge, in buffer pixels.
    y: f32,
    /// Current thickness below the edge, in buffer pixels.
    level: f32,
    /// Seconds since a window last matched this band (dropped past 0.8 s).
    seen: f32,
    phase: f32,
}

/// What the current preset actually draws. Before this every preset fell
/// through to the same 480-drop rain, so "fog", "cloudy" and "thunder" all
/// looked like a drizzle.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Rain,
    Drizzle,
    Snow,
    Hail,
    Sand,
    Wind,
    Fog,
    Cloudy,
    /// Rain + a dark cloud bank + a lightning bolt. Separate from `Rain`
    /// because "雷雨" without 乌云 and 闪电 was indistinguishable from 小雨.
    Thunder,
    Fireflies,
    Aurora,
    Frost,
}

impl Mood {
    /// Any preset that paints a cloud deck over the fall.
    fn clouded(self) -> bool {
        matches!(
            self,
            Mood::Cloudy | Mood::Rain | Mood::Drizzle | Mood::Thunder | Mood::Snow | Mood::Hail
        )
    }

    /// Presets that actually throw water at the screen. Only these may splash
    /// on window tops or land in a puddle: snow, sand, wind, fog, cloud,
    /// fireflies, aurora and frost have no water to splash with, yet the old
    /// code queued water sparks along every window edge for them too.
    fn water(self) -> bool {
        matches!(self, Mood::Rain | Mood::Drizzle | Mood::Hail | Mood::Thunder)
    }
}

fn collect_occluders() -> Vec<R> {
    #[cfg(windows)]
    {
        // Delegate to the shared EnumWindows sampler: the old GetTopWindow →
        // GW_HWNDNEXT walk breaks after the first IME helper window on some
        // machines and misses nearly every real app, so immersive splashes had
        // no targets. The shared sampler also keeps maximized real windows
        // (it drops only click-through ghosts), which the local size heuristic
        // used to throw away.
        let (rects, taskbar_h) = crate::platform::windows::weather_occluders();
        let mut out = Vec::new();
        for v in &rects {
            let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("window");
            if kind == "meta" || kind == "taskbar" {
                continue;
            }
            let (Some(x), Some(y), Some(w), Some(h)) = (
                v.get("x").and_then(|n| n.as_i64()),
                v.get("y").and_then(|n| n.as_i64()),
                v.get("w").and_then(|n| n.as_i64()),
                v.get("h").and_then(|n| n.as_i64()),
            ) else {
                continue;
            };
            if w < 80 || h < 60 {
                continue;
            }
            let parse_segs = |v: &serde_json::Value, key: &str| -> Vec<(i32, i32)> {
                v.get(key)
                    .and_then(|e| e.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|e| {
                                let a = e["x1"].as_i64()?;
                                let b = e["x2"].as_i64()?;
                                if b - a > 4 { Some((a as i32, b as i32)) } else { None }
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            out.push(R {
                left: x as i32,
                top: y as i32,
                right: (x + w) as i32,
                bottom: (y + h) as i32,
                hwnd: v.get("hwnd").and_then(|n| n.as_i64()).unwrap_or(0) as isize,
                top_segs: parse_segs(v, "topEdges"),
                bot_segs: parse_segs(v, "bottomEdges"),
            });
        }
        // Only real app windows: the edge effects are "雨打在窗口上沿 / 从窗口下沿滴下来".
        // The taskbar is not one of them — it is drawn on top of this layer anyway.
        let _ = taskbar_h;
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Human-readable identity of an occluder hwnd for the debug rect line:
/// pid / exstyle / class / title. A stray band that leaked past the sampler
/// exclusions (a self ghost, a snap flyout, an overlay host) shows up here
/// instead of only as a bare hwnd.
fn describe_occ(hwnd: HWND) -> String {
    if hwnd == 0 {
        return "hwnd=0".into();
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let mut cb = [0u16; 256];
    let cn = unsafe { GetClassNameW(hwnd, cb.as_mut_ptr(), 256) };
    let cls = String::from_utf16_lossy(&cb[..cn.max(0) as usize]);
    let mut tb = [0u16; 256];
    let tn = unsafe { GetWindowTextW(hwnd, tb.as_mut_ptr(), 256) };
    let title = String::from_utf16_lossy(&tb[..tn.max(0) as usize]);
    format!("pid={pid} ex=0x{ex:X} cls={cls} title={title}")
}

/// Flat puddles scattered along the bottom of the frame, weighted so they stay
/// clear of the taskbar: (cx, cy, rx, ry).
fn build_puddles(w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for i in 0..8 {
        let rx = w * (0.045 + rand() * 0.075);
        let ry = rx * (0.16 + rand() * 0.10);
        let cx = w * (0.06 + 0.88 * ((i as f32 + rand()) / 8.0));
        let cy = h - ry - rand() * h * 0.035;
        out.push((cx, cy, rx, ry));
    }
    out
}

/// Crest profile for the settled snow bank: a slow, smoothed mix of three
/// frequencies plus a little noise, normalised to 0.28..1.00. Generated once per
/// session, so the heap keeps its shape while it grows.
fn build_snow_profile(w: usize) -> Vec<f32> {
    let mut p = vec![0.6f32; w];
    let mut smooth = 0.6f32;
    for i in 0..w {
        let x = i as f32;
        let target = 0.62
            + 0.24 * (x * 0.0061).sin()
            + 0.13 * (x * 0.0219 + 1.7).sin()
            + 0.07 * (x * 0.0847 + 4.1).sin()
            + (rand() - 0.5) * 0.10;
        smooth = smooth * 0.86 + target * 0.14;
        p[i] = smooth.clamp(0.28, 1.0);
    }
    p
}

/// `NEXDESK_WEATHER_DUMP=<dir>` turns the overlay into a headless renderer:
/// frames are written to PNG and the window is never shown. Diagnostic only —
/// the shipped app never sets it.
fn dump_target() -> Option<String> {
    std::env::var("NEXDESK_WEATHER_DUMP")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Composite the premultiplied BGRA buffer over a flat background and save it.
fn write_frame(path: &str, bits: *const u8, w: usize, h: usize, bg: (u8, u8, u8)) {
    let mut rgb = Vec::with_capacity(w * h * 3);
    unsafe {
        for i in 0..w * h {
            let p = bits.add(i * 4);
            let a = *p.add(3) as u32;
            let inv = 255 - a;
            let b = *p as u32;
            let g = *p.add(1) as u32;
            let r = *p.add(2) as u32;
            rgb.push((r + bg.0 as u32 * inv / 255).min(255) as u8);
            rgb.push((g + bg.1 as u32 * inv / 255).min(255) as u8);
            rgb.push((b + bg.2 as u32 * inv / 255).min(255) as u8);
        }
    }
    let _ = image::save_buffer(
        path,
        &rgb,
        w as u32,
        h as u32,
        image::ColorType::Rgb8,
    );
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
        let bmi = Bmi {
            bmi_header: BmiHeader {
                bi_size: std::mem::size_of::<BmiHeader>() as u32,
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
    // The DIB that UpdateLayeredWindow reads must be the one selected into the
    // memory DC. This used to select `buf_dib` (960x540, only the downscaled
    // source) and then ask for a 2560x1440 blit, so GDI read past the end of
    // that bitmap: the layer came up effectively blank, which is what "the
    // weather layer does nothing" looked like from the outside. Paint into
    // `buf_bits`/`dst_bits` directly (they need no selection) and keep the
    // full-size DIB selected.
    let old = unsafe { SelectObject(mem_dc, dst_dib) };

    let mut particles: Vec<Drop> = Vec::new();
    // Near-camera crystal flakes: the layer that actually shows a snowflake.
    let mut big_flakes: Vec<BigFlake> = Vec::new();
    let snow_profile = build_snow_profile(buf_w);
    let _puddles = build_puddles(buf_w as f32, buf_h as f32);
    let mut drips: Vec<Drop> = Vec::new();
    let mut splashes: Vec<Splash> = Vec::new();
    /// Water hanging under each window's bottom edge (沉浸 only).
    let mut bands: Vec<Band> = Vec::new();
    /// Decaying thunder flicker, 0..1.
    let mut flash = 0.0f32;
    /// Phase of the channel currently on screen, so the bolt keeps its shape
    /// while the flash decays instead of re-jittering every frame.
    let mut bolt_phase = 0.0f32;
    /// Edge frost mask for the 霜冻 preset: built once, cheap to blend every
    /// frame. Regenerated only when the buffer size changes.
    let frost = build_frost(buf_w, buf_h);
    let mut cloud_tex: Option<(bool, Vec<u8>, Vec<u8>)> = None;
    /// Composited cloud deck, rebuilt at ~12 Hz (see the call site).
    let mut cloud_layer: Option<(u64, Vec<u8>)> = None;
    let mut cloud_at = Instant::now() - Duration::from_secs(1);
    // Reused quarter-resolution buffer for the aurora glow (allocated once).
    let mut aur_scratch: Vec<u8> = Vec::new();
    let mut last = Instant::now();
    let mut tick = 0.0f32;
    // Headless capture starts with the accumulation already settled, otherwise
    // a 3-second dump only shows a two-pixel sliver of snow/water. Seeded per
    // preset, so a rain dump is not covered by a snow bank.
    let dump_mode = dump_target().is_some();
    let seed_preset = *params.lock().unwrap();
    let mut water = if dump_mode && matches!(seed_preset.preset, RainPreset::Rain | RainPreset::Drizzle | RainPreset::Hail) { 1.0f32 } else { 0.0f32 };
    /// Settled snow bank, 0..1.
    let mut snow_cover = if dump_mode && seed_preset.preset == RainPreset::Snow { 1.0f32 } else { 0.0f32 };
    let mut occluders = collect_occluders();
    let mut last_occ = Instant::now();
    // Bottom of the anchor display's work area, re-read once a second. Until
    // then the layer bottom is the best guess (no taskbar accounted for).
    let mut work_bottom = oy + win_h;
    let mut last_work = Instant::now() - Duration::from_secs(5);
    let mut last_z = Instant::now();
    let mut last_immersive = false;
    let mut hidden = false;
    // Parked = the frame loop is asleep because there is literally nothing to
    // paint (see the check before the buffer clear).
    let mut parked = false;
    let dump = dump_target();
    // Opt-in: the `[occ-debug]` summary below writes four or five lines every
    // 1.5 s *forever*, which is both log growth and disk churn on an idle
    // desktop. Set `NEXDESK_OCC_DEBUG=1` when chasing a drop/occluder problem.
    // The weather layer's own drop summary rides the dock's switch
    // (`%TEMP%\nextdesktop-perf.on`), so idle accounting can be turned on at
    // runtime instead of with an environment variable that self-elevation
    // would lose.
    let occ_debug = std::env::var("NEXDESK_OCC_DEBUG").is_ok() || crate::perf_flag();
    let dump_max: u32 = std::env::var("NEXDESK_WEATHER_DUMP_FRAMES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let mut dump_i = 0u32;
    let mut last_alive = Instant::now();
    let mut z_dbg = 0u32;
    let mut repairs = 0u32;
    // Diagnostic: `NEXDESK_WEATHER_DEBUG_OCC=1` prints once a second how many
    // drops are still inside / under an occluder rect (they should all have
    // been spent), plus the rects the loop is holding.
    let mut last_dbg = Instant::now();
    let mut dbg_tested = 0u32;
    let mut dbg_flat = 0u32;
    let mut dbg_spent = 0u32;
    let mut dbg_frames = 0u32;
    let mut dbg_maxgap = Duration::ZERO;
    let mut last_frame = Instant::now();
    let mut dbg_occ_max = 0.0f32;
    let mut dbg_refresh_max = 0.0f32;
    let mut dbg_present_max = 0.0f32;
    let mut dbg_pump_max = 0.0f32;
    let mut dbg_zcheck_max = 0.0f32;
    let mut dbg_draw_max = 0.0f32;
    let mut dbg_lock_max = 0.0f32;
    let mut dbg_scale_max = 0.0f32;
    // Per-section frame cost, accumulated behind the perf switch: the max is a
    // spike, the average is what actually costs a core. Sections: ground
    // (standing water / snow), sky (cloud deck, mist, lightning), precipitation
    // (drop physics + streaks + splashes), frost.
    let mut sec_ground = 0.0f32;
    let mut sec_sky = 0.0f32;
    let mut sec_cloud = 0.0f32;
    let mut sec_prec = 0.0f32;
    let mut sec_frost = 0.0f32;
    let mut dbg_draw_sum = 0.0f32;
    let mut dbg_scale_sum = 0.0f32;
    let mut dbg_pres_sum = 0.0f32;
    // Slot clock for the frame pacer: the period is 33 ms *including* the
    // work, so a frame that costs 12 ms must sleep 21 ms, not 33.
    let mut next_slot = Instant::now();
    // Stall snapshot: a frame gap over this threshold is written to the debug
    // log (not stderr), throttled, so a real "drag hold freezes the rain" can
    // be tied to a stale occluder rect, a lock stall or suspension.
    let mut last_stall = Instant::now() - Duration::from_secs(1);
    const STALL_GAP_MS: u128 = 250;
    let stage = Arc::new(AtomicU32::new(0));
    let hb = Arc::new(AtomicU64::new(0));
    let start_instant = Instant::now();
    // Always-on watchdog: a stall snapshot only names the stage the thread woke
    // up in, so it cannot tell which stage actually blocked. This thread samples
    // the live stage while the rain loop is hung, throttled to one line per 500 ms.
    {
        let stage_w = stage.clone();
        let hb_w = hb.clone();
        std::thread::spawn(move || {
            let mut last_alert = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(120));
                let n = start_instant.elapsed().as_millis() as u64;
                let last = hb_w.load(Ordering::SeqCst);
                let gap = n.saturating_sub(last);
                if gap > 350 && last_alert.elapsed() > Duration::from_millis(500) {
                    last_alert = Instant::now();
                    crate::blog(&format!(
                        "[watchdog] stalled stage={} gap={}ms",
                        stage_w.load(Ordering::SeqCst),
                        gap
                    ));
                }
            }
        });
    }

    while running.load(Ordering::SeqCst) {
        // Pump messages on THIS thread so the layered window stays alive.
        let t_pump = Instant::now();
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
        let e_pump = t_pump.elapsed().as_secs_f32() * 1000.0;
        if e_pump > dbg_pump_max {
            dbg_pump_max = e_pump;
        }
        stage.store(2, Ordering::SeqCst);
        let t_lock = Instant::now();
        let cfg = *params.lock().unwrap();
        let e_lock = t_lock.elapsed().as_secs_f32() * 1000.0;
        if e_lock > dbg_lock_max {
            dbg_lock_max = e_lock;
        }
        stage.store(3, Ordering::SeqCst);
        // Suspended (fullscreen app on top, or battery saver): hide the layer
        // once and idle. Painting rain nobody can see was the whole cost. Skipped
        // entirely in headless capture mode, which has no window on screen.
        // In 沉浸 the layer is *meant* to sit in front of the fullscreen app —
        // that is the whole point of the mode — so fullscreen does not hide it.
        if dump.is_none() {
            let suspended = crate::platform::suspend::is_suspended() && !cfg.immersive;
            if suspended != hidden {
                hidden = !hidden;
                unsafe {
                    let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNA });
                }
            }
            if hidden {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        }

        let now = Instant::now();
        hb.store(start_instant.elapsed().as_millis() as u64, Ordering::SeqCst);
        stage.store(1, Ordering::SeqCst);
        let raw_gap = now.duration_since(last_frame);
        last_frame = now;
        dbg_frames += 1;
        if raw_gap > dbg_maxgap {
            dbg_maxgap = raw_gap;
        }
        // Stall trace to the file (stderr is detached after boot, so the old
        // watchdog messages were phantom). Throttled to one snapshot per 400ms.
        // A parked loop sleeps 250 ms on purpose — that is not a stall.
        if dump.is_none()
            && !parked
            && raw_gap.as_millis() > STALL_GAP_MS
            && now.duration_since(last_stall) > Duration::from_millis(400)
        {
            last_stall = now;
            let rects: Vec<String> = occluders
                .iter()
                .map(|r| format!("({},{},{},{})", r.left, r.top, r.right, r.bottom))
                .collect();
            crate::blog(&format!(
                "rain stall: gap={}ms stage={} occ={} parts={} suspended={} rects=[{}]",
                raw_gap.as_millis(),
                stage.load(Ordering::SeqCst),
                occluders.len(),
                particles.len(),
                crate::platform::suspend::is_suspended(),
                rects.join(", ")
            ));
        }
        // Self-heal: if this loop's window is already gone (a restart destroyed
        // it before this thread noticed), quit instead of painting a dead hwnd
        // forever. One IsWindow call per second is free.
        if now.duration_since(last_alive) > Duration::from_millis(1000) {
            last_alive = now;
            if dump.is_none() && unsafe { IsWindow(hwnd) } == 0 {
                break;
            }
        }
        stage.store(4, Ordering::SeqCst);
        let dt = (now - last).as_secs_f32().min(0.06);
        last = now;
        tick += dt;

        // Headless capture: no desktop windows are relevant, but the window
        // rectangles still are (the edge effects are drawn from them).
        if dump.is_none() && now.duration_since(last_occ) > Duration::from_millis(150) {
            stage.store(5, Ordering::SeqCst);
            let t_occ = Instant::now();
            occluders = collect_occluders();
            let e_occ = t_occ.elapsed().as_secs_f32() * 1000.0;
            if e_occ > dbg_occ_max {
                dbg_occ_max = e_occ;
            }
            last_occ = now;
        }
        // Bottom of the work area once a second: with the system bar showing,
        // the strip below it belongs to the bar, not to us, and the coverage
        // test must not count it against the windows (see `rects_cover`).
        if dump.is_none() && now.duration_since(last_work) > Duration::from_millis(1000) {
            last_work = now;
            if let Some(m) = crate::platform::monitors::from_hwnd(hwnd) {
                work_bottom = m.work_y + m.work_height;
            }
        }
        // Bottom of the work area once a second: with the system bar showing,
        // the strip below it is the bar's, not ours, and the coverage test must
        // not count it against the windows (see `rects_cover`).
        if dump.is_none() && now.duration_since(last_work) > Duration::from_millis(1000) {
            last_work = now;
            if let Some(m) = crate::platform::monitors::from_hwnd(hwnd) {
                work_bottom = m.work_y + m.work_height;
            }
        }
        // Every frame, cheaply: pull the rect of each occluder we already know.
        // EnumWindows (the 400 ms sample) answers "which windows exist"; this
        // answers "where are they now". Dragging a window moves it ~50-100 px
        // between two samples, and in that gap the drop test below was using a
        // stale rect — the drops it should have stopped sailed straight past
        // the window's new position, which is exactly what "移动窗口后雨又开
        // 始下了" looked like. Four GetWindowRect calls are a few µs.
        let t_ref = Instant::now();
        stage.store(6, Ordering::SeqCst);
        if dump.is_none() {
            let mut kept: Vec<R> = Vec::with_capacity(occluders.len());
            for mut o in occluders.drain(..) {
                if o.hwnd == 0 {
                    continue;
                }
                let mut rc = (0i32, 0i32, 0i32, 0i32);
                let rp: *mut i32 = &mut rc.0;
                let ok = unsafe { IsWindow(o.hwnd) != 0 }
                    && unsafe { IsWindowVisible(o.hwnd) != 0 }
                    && unsafe { GetWindowRect(o.hwnd, rp as *mut _) } != 0
                    && rc.2 - rc.0 >= 80
                    && rc.3 - rc.1 >= 60;
                if ok {
                    o.left = rc.0;
                    o.top = rc.1;
                    o.right = rc.2;
                    o.bottom = rc.3;
                    kept.push(o);
                }
                // else gone / hidden / shrunken: drop the stale rectangle instead
                // of keeping it — an old rect left on the wallpaper draws a
                // stray edge/line where the window used to be.
            }
            occluders = kept;
        }
        let e_ref = t_ref.elapsed().as_secs_f32() * 1000.0;
        if e_ref > dbg_refresh_max {
            dbg_refresh_max = e_ref;
        }

        // Always-on light summary (1.5 s): how many drops are still under /
        // inside an occluder rect, plus the held rects. A stale dragged-window
        // rect shows up as `inside` > 0 that never drains; a dry strip shows
        // up as normal counts but a gap in reseeding.
        if occ_debug && now.duration_since(last_dbg) > Duration::from_millis(1500) {
            last_dbg = now;
            let kb = buf_w as f32 / win_w as f32;
            let ky = buf_h as f32 / win_h as f32;
            let mut below_top = 0usize;
            let mut inside = 0usize;
            for p in &particles {
                let gx = p.x / kb;
                let gy = p.y / ky;
                for r in &occluders {
                    if gx >= r.left as f32
                        && gx <= r.right as f32
                        && gy >= r.top as f32
                    {
                        below_top += 1;
                        if gy <= r.bottom as f32 {
                            inside += 1;
                        }
                        break;
                    }
                }
            }
            crate::blog(&format!(
                "[occ-debug] occ={} below_top={below_top} inside={inside} parts={} immersive={} tested={dbg_tested} flat={dbg_flat} spent={dbg_spent} frames={dbg_frames} maxgap={}ms occmax={}ms refmax={}ms scalemax={}ms presmax={}ms pumpmax={}ms zmax={}ms lockmax={}ms drawmax={}ms",
                occluders.len(),
                particles.len(),
                cfg.immersive,
                dbg_maxgap.as_secs_f32() * 1000.0,
                dbg_occ_max,
                dbg_refresh_max,
                dbg_scale_max,
                dbg_present_max,
                dbg_pump_max,
                dbg_zcheck_max,
                dbg_lock_max,
                dbg_draw_max
            ));
            if occ_debug {
                let n = dbg_frames.max(1) as f32;
                crate::blog(&format!(
                    "[fx-perf] frames={} ground={:.1} sky={:.1} cloud={:.1} prec={:.1} frost={:.1} draw={:.1} scale={:.1} present={:.1}ms (avg per frame)",
                    dbg_frames,
                    sec_ground / n,
                    sec_sky / n,
                    sec_cloud / n,
                    sec_prec / n,
                    sec_frost / n,
                    dbg_draw_sum / n,
                    dbg_scale_sum / n,
                    dbg_pres_sum / n
                ));
            }
            sec_ground = 0.0;
            sec_sky = 0.0;
            sec_cloud = 0.0;
            sec_prec = 0.0;
            sec_frost = 0.0;
            dbg_draw_sum = 0.0;
            dbg_scale_sum = 0.0;
            dbg_pres_sum = 0.0;
            dbg_tested = 0;
            dbg_flat = 0;
            dbg_spent = 0;
            dbg_frames = 0;
            dbg_maxgap = Duration::ZERO;
            dbg_occ_max = 0.0;
            dbg_refresh_max = 0.0;
            dbg_scale_max = 0.0;
            dbg_present_max = 0.0;
            dbg_pump_max = 0.0;
            dbg_zcheck_max = 0.0;
            dbg_lock_max = 0.0;
            dbg_draw_max = 0.0;
            for r in &occluders {
                crate::blog(&format!(
                    "  rect=({},{},{},{}) hwnd={:#x} {}",
                    r.left, r.top, r.right, r.bottom, r.hwnd,
                    describe_occ(r.hwnd)
                ));
            }
        }

        stage.store(7, Ordering::SeqCst);
        let cfg = *params.lock().unwrap();
        let intensity = cfg.intensity.clamp(0.0, 1.0);
        // No mask, in either mode. The weather layer lives *underneath* the
        // application windows — they are painted over it by the compositor, so
        // nothing this layer draws can ever reach a window's own pixels, and
        // there is nothing to compute or clip. That is also why 沉浸 needs no
        // special depth handling: it only *reads* the window rectangles and puts
        // a splash just above each top edge and a drip just below each bottom
        // edge, on the wallpaper strip that is actually visible.
        let sky_mask: Option<&[u8]> = None;

        // Both modes sit above the desktop and below every app, so there is one
        // placement rule and only a mode switch to re-assert it (the edge
        // effects come and go with the flag, the band never changes).
        if dump.is_none() && cfg.immersive != last_immersive {
            last_immersive = cfg.immersive;
            last_z = now - Duration::from_secs(10);
        }
        if dump.is_none()
            && now.duration_since(last_z) > Duration::from_millis(450)
        {
            stage.store(8, Ordering::SeqCst);
            last_z = now;
            let t_z = Instant::now();
            {
                // One rule for both modes: *above the desktop, below every app*.
                // The weather layer is the depth the rain falls in — the apps are
                // in front of it and paint over it, which is why nothing here has
                // to know about their rectangles except the edge effects.
                //
                // `SetWindowPos(hwnd, progman, …)` looked like "tuck it behind
                // the wallpaper": hWndInsertAfter means "put me *below* this
                // handle". The slot that is actually right is under the window
                // currently sitting directly above the desktop — above the
                // wallpaper, below every app.
                //
                // Self-healing: this also runs after a mode switch (the timer is
                // reset when `immersive` flips) and re-asserts the slot if
                // anything ended up in front of the layer, so 壁纸层 ↔ 沉浸 no
                // longer needs the weather to be switched off and on again to
                // become visible.
                if place_above_desktop(hwnd) && repairs < 6 {
                    repairs += 1;
                    crate::blog(&format!(
                        "z-desk repair: hwnd=0x{hwnd:X} immersive={}",
                        cfg.immersive
                    ));
                }
                if z_dbg == 0 {
                    let mut idx = -1i32;
                    let mut walk = unsafe { GetTopWindow(0) };
                    let mut n = 0i32;
                    while walk != 0 && n < 600 {
                        if walk == hwnd {
                            idx = n;
                            break;
                        }
                        walk = unsafe { GetWindow(walk, 2) };
                        n += 1;
                    }
                    crate::blog(&format!(
                        "z-desk: hwnd=0x{hwnd:X} idx={idx} immersive={}",
                        cfg.immersive
                    ));
                    z_dbg = 1;
                }
            }
            let e_z = t_z.elapsed().as_secs_f32() * 1000.0;
            if e_z > dbg_zcheck_max {
                dbg_zcheck_max = e_z;
            }
        }

        // Nothing to paint: 晴 / 强度 0 / 暂停, and the standing water and snow
        // bank have already drained. One frame still renders — it clears, scales
        // and presents an empty surface, which is what takes the last puddle off
        // the screen — and every frame after that sleeps instead.
        //
        // Before this the loop painted at a fixed 30 fps regardless: a 1920×1080
        // buffer clear, a full-frame nearest scale to 2560×1440 and an
        // `UpdateLayeredWindow` of the same size, ~31 MB of memory traffic every
        // 33 ms for a completely empty layer. Measured 28% of a core on an idle
        // desktop with 晴 and intensity 0 set, i.e. pure waste.
        let active = !cfg.paused && intensity > 0.03 && cfg.preset != RainPreset::Clear;
        let dried = water <= 0.002 && snow_cover <= 0.002;
        // 沉浸 mode paints under the app windows: if those windows already
        // tile the layer, nothing this loop draws can be seen. Skip the whole
        // frame (draw + present) until something uncovers it. The occlusion
        // sample is refreshed every 150 ms, and this branch sleeps 80 ms, so a
        // window that goes away is picked up well inside a frame or two.
        let hidden_behind_windows = dump.is_none()
            && cfg.immersive
            && !occluders.is_empty()
            && rects_cover(&occluders, ox, oy, win_w, win_h, work_bottom);
        // A Remote Desktop session gets every presented frame captured and
        // encoded; an ambient layer is pure bandwidth there. Park it, and let
        // the pointer/window side resume it when the session goes local.
        let remote = dump.is_none() && crate::platform::session_is_remote();
        if dump.is_none() && ((!active && dried) || hidden_behind_windows || remote) {
            if parked {
                let nap = if hidden_behind_windows || remote { 80 } else { 250 };
                std::thread::sleep(Duration::from_millis(nap));
                continue;
            }
            parked = true;
            crate::blog(if remote {
                "rain: parked (remote session)"
            } else if hidden_behind_windows {
                "rain: parked (covered by windows)"
            } else {
                "rain: parked (nothing to paint)"
            });
        } else if parked {
            parked = false;
            crate::blog("rain: resumed");
        }

        // clear buffer (fast)
        unsafe {
            std::ptr::write_bytes(buf_bits, 0, buf_w * buf_h * 4);
        }

        let w = buf_w as f32;
        let h = buf_h as f32;
        // scale from window px → buffer px
        let sx = w / dst_w as f32;
        let sy = h / dst_h as f32;

        stage.store(9, Ordering::SeqCst);
        let t_draw = Instant::now();

        let mood = match cfg.preset {
            RainPreset::Fog => Mood::Fog,
            RainPreset::Cloudy => Mood::Cloudy,
            RainPreset::Snow | RainPreset::SnowShower => Mood::Snow,
            RainPreset::Drizzle => Mood::Drizzle,
            RainPreset::Hail => Mood::Hail,
            RainPreset::Sandstorm => Mood::Sand,
            RainPreset::Wind => Mood::Wind,
            RainPreset::Thunder => Mood::Thunder,
            RainPreset::Fireflies => Mood::Fireflies,
            RainPreset::Aurora => Mood::Aurora,
            RainPreset::Frost => Mood::Frost,
            _ => Mood::Rain,
        };

        // Standing water: grows while it rains, dries out otherwise. It used to
        // appear only in "immersive" mode, so the default wallpaper mode never
        // showed any accumulation at all.
        let water_wanted =
            active && mood.water();
        if water_wanted {
            let rate = if mood == Mood::Hail { 0.14 } else { 0.09 };
            water = (water + dt * intensity * rate).min(1.0);
        } else {
            water = (water - dt * 0.05).max(0.0);
        }
        // Snow settles into a soft white bank; it melts when the weather turns.
        if active && mood == Mood::Snow {
            snow_cover = (snow_cover + dt * intensity * 0.11).min(1.0);
        } else {
            snow_cover = (snow_cover - dt * 0.05).max(0.0);
        }

        // --- near-camera snowflakes -------------------------------------------
        // Distance layers of dots read as static; a handful of big, slow,
        // six-armed crystals is what makes "snow" unmistakable. They fall
        // slower and sway more than the dot layer, which sells their nearness.
        if active && mood == Mood::Snow {
            let want = (4.0 + 6.0 * intensity) as usize;
            while big_flakes.len() < want {
                big_flakes.push(BigFlake {
                    x: rand() * w,
                    y: rand() * h - h,
                    r: h * (0.018 + rand() * 0.012),
                    rot: rand() * std::f32::consts::PI,
                    vx: 0.0,
                    vy: 0.0,
                    phase: rand() * 6.28,
                });
            }
            for fl in big_flakes.iter_mut() {
                let sway = (tick * 0.9 + fl.phase).sin() * (0.8 + fl.r * 0.12);
                fl.vx = sway * 6.0
                    + (cfg.wind_kmh * 0.15) * if cfg.wind_deg <= 180.0 { 1.0 } else { -1.0 };
                fl.vy = 14.0 + fl.r * 1.9;
                fl.x += fl.vx * dt;
                fl.y += fl.vy * dt;
                // Slow spin, a few degrees a second: a completely static crystal
                // looks like a decal pasted on the screen.
                fl.rot += dt * (0.25 + 0.15 * (fl.phase).sin());
                if fl.y > h + fl.r * 2.0 {
                    fl.y = -fl.r * 2.0 - rand() * h * 0.25;
                    fl.x = rand() * w;
                    fl.r = h * (0.018 + rand() * 0.012);
                    fl.phase = rand() * 6.28;
                }
                if fl.x < -fl.r || fl.x > w + fl.r {
                    fl.x = rand() * w;
                }
            }
        } else if !big_flakes.is_empty() {
            big_flakes.clear();
        }

        let t_ground = Instant::now();
        if snow_cover > 0.02 {
            // Ground snow as *frosting*, not as a white bar. A solid, hard-edged
            // strip glued to the bottom of the screen always reads as a UI panel:
            // there is no ground plane behind it to justify the shape. What does
            // read is a low, dithered dusting that fades upward — the eye sees the
            // bottom of the screen go cold and white, not a rectangle.
            let max_h = (h * 0.15).min(84.0);
            let depth = snow_cover * max_h;
            for x in 0..buf_w as i32 {
                let lump = 0.42 + 0.58 * snow_profile[x as usize];
                let crest = h - depth * lump;
                for y in crest as i32..h as i32 {
                    let t = ((y as f32 - crest) / depth.max(1.0)).clamp(0.0, 1.0);
                    // Per-pixel dither: integer hash, no banding, no gradient
                    // "airbrush". This is the difference between dusting and a
                    // tinted rectangle.
                    let nz = ((x as u32).wrapping_mul(73856093)
                        ^ (y as u32).wrapping_mul(19349663))
                        % 1000;
                    let n = nz as f32 / 1000.0;
                    let a = (148.0 * t * t * (0.75 + 0.45 * n)) as u8;
                    if a > 2 {
                        put(buf_bits, buf_w, buf_h, x, y, 252, 253, 255, a);
                    }
                }
            }
            // A thin colder rim right at the very bottom edge, so the dusting has
            // a floor instead of dissolving into nothing.
            for x in 0..buf_w as i32 {
                for y in (h as i32 - 3)..h as i32 {
                    put(buf_bits, buf_w, buf_h, x, y, 236, 244, 255, 200);
                }
            }
        }

        // Crystals go on top of the ground snow, so they never get buried by it.
        for fl in big_flakes.iter() {
            draw_flake(buf_bits, buf_w, buf_h, fl);
        }

        if water > 0.02 {
            // Standing water as a damp band, not as puddle decals. Drawn ellipses
            // read as stickers; a cool tint that gets stronger toward the bottom
            // edge, dithered, reads as "the ground is wet" without drawing a
            // single hard shape.
            let max_h = (h * 0.05).min(34.0);
            let band = max_h * water;
            for x in 0..buf_w as i32 {
                for y in (h as i32 - band as i32)..h as i32 {
                    let t = ((y as f32 - (h - band)) / band.max(1.0)).clamp(0.0, 1.0);
                    let nz = ((x as u32).wrapping_mul(83492791)
                        ^ (y as u32).wrapping_mul(29063457))
                        % 1000;
                    let n = nz as f32 / 1000.0;
                    // put takes (b, g, r): a cool blue-grey tint.
                    let a = (92.0 * t * t * (0.7 + 0.5 * n)) as u8;
                    if a > 2 {
                        put(buf_bits, buf_w, buf_h, x, y, 226, 198, 176, a);
                    }
                }
            }
            // Rings where drops land in the damp band: the only thing in the
            // band with a shape, and they live for a heartbeat.
            if rand() < dt * intensity * 22.0 {
                let x = rand() * w;
                let y = h - 2.0 - rand() * band.min(26.0);
                for i in 0..5 {
                    let rr = 1.0 + i as f32 * 0.8;
                    put(
                        buf_bits,
                        buf_w,
                        buf_h,
                        x as i32 + rr as i32,
                        y as i32,
                        210,
                        232,
                        255,
                        (120.0 - i as f32 * 18.0) as u8,
                    );
                    put(
                        buf_bits,
                        buf_w,
                        buf_h,
                        x as i32 - rr as i32,
                        y as i32,
                        210,
                        232,
                        255,
                        (120.0 - i as f32 * 18.0) as u8,
                    );
                }
            }
        }

        sec_ground += t_ground.elapsed().as_secs_f32() * 1000.0;
        let t_sky = Instant::now();
        if active {
            if cfg.immersive {
                // Immersive extra: top-edge splashes only. The bottom band /
                // drip effects were removed on request. Splashes are water:
                // non-water moods (snow, sand, wind, fog, cloud, fireflies,
                // aurora, frost) must not paint sparks along window tops.
                if mood.water() {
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
                    // Edge segments are already clipped against windows in
                    // front (sampler's topEdges / bottomEdges). Convert them to
                    // buffer x; fall back to the full width when absent.
                    let top_segs: Vec<(f32, f32)> = if r.top_segs.is_empty() {
                        vec![(rx, rx + rw)]
                    } else {
                        r.top_segs
                            .iter()
                            .map(|(a, b)| (*a as f32 * sx, *b as f32 * sx))
                            .collect()
                    };
                    // Top edge splashes — queued, not drawn here: the window
                    // rect is wiped clean later in the frame, so a spark
                    // painted now would be erased with the streaks behind it.
                    for &(ax, bx) in &top_segs {
                        let seg_w = bx - ax;
                        if seg_w < 6.0 {
                            continue;
                        }
                        let jitter = occ_jitter(r.hwnd);
                        if splashes.len() < 160 && rand() < dt * intensity * (11.0 + seg_w * 0.025) * jitter {
                            let x = ax + rand() * seg_w;
                            splashes.push(Splash {
                                x,
                                y: ry - 1.0,
                                age: 0.0,
                                power: 0.95 + rand() * 0.65,
                                seed: rand() * 6.2832,
                                lo: ax,
                                hi: bx,
                                life: 0.46 + rand() * 0.26,
                            });
                        }
                    }
                }
                } else if !splashes.is_empty() {
                    // Switching from a water preset to a dry one: drop any
                    // sparks still lingering from the rain that just stopped.
                    splashes.clear();
                }
                // Bottom band / drip effects were removed on request: only
                // top-edge splashes remain. Drop any stale water from earlier.
                if !bands.is_empty() {
                    bands.clear();
                }
                if !drips.is_empty() {
                    drips.clear();
                }
            } else {
                // 壁纸层 has no edge effects at all: no bands, so switching back
                // and forth cannot leave a stale puddle behind.
                if !bands.is_empty() {
                    bands.clear();
                }
                if !drips.is_empty() {
                    drips.clear();
                }
                if !splashes.is_empty() {
                    splashes.clear();
                }
            }

            if mood == Mood::Cloudy {
                // Cloud = a row of overlapping bright puffs of varying size, flat
                // at the bottom, bumpy on top, plus a thin grey underside. The
                // puffs must overlap generously: any gap lets the background
                // through and the cloud reads as a ring or a hollow blob.
                // Overcast veil: a very soft, wide wash across the top of the
                // frame, so the preset always reads as "cloudy" even when a
                // cloud happens to be off-screen.
                soft_blob(
                    buf_bits,
                    buf_w,
                    buf_h,
                    w * 0.5,
                    h * 0.09,
                    w * 1.25,
                    h * 0.16,
                    206,
                    214,
                    232,
                    (34.0 * intensity) as u8,
                );
                for i in 0..5 {
                    let seed = i as f32 * 3.7;
                    let r = h * (0.26 + 0.06 * (seed * 1.3).sin().abs());
                    let span = w + r * 5.0;
                    let speed = 3.0 + i as f32 * 2.5;
                    let cx = ((tick * speed + seed * span / 5.0) % span) - r * 2.5;
                    let cy = h * (0.10 + 0.075 * i as f32);
                    let bob = r * 0.03 * (tick * 0.3 + seed).sin();

                    // White body first, shading last and kept strictly inside the
                    // silhouette. An outline drawn slightly larger than the body
                    // turns into a grey ring around the cloud — it stops looking
                    // like cloud and starts looking like a sticker.
                    let body_a = (150.0 * intensity) as u8;
                    let lumps = [
                        (-0.86f32, 0.34f32, 0.16f32),
                        (-0.52, 0.52, 0.34),
                        (-0.16, 0.62, 0.46),
                        (0.22, 0.48, 0.30),
                        (0.58, 0.58, 0.40),
                        (0.88, 0.30, 0.14),
                    ];
                    // Pass 1: white bodies.
                    soft_blob(
                        buf_bits, buf_w, buf_h, cx, cy + r * 0.02 + bob, r * 1.22, r * 0.26,
                        240, 244, 252, body_a,
                    );
                    for &(dx, dr, rise) in lumps.iter() {
                        let pulse = 0.90 + 0.10 * (tick * 0.45 + seed + dx * 4.0).sin();
                        soft_blob(
                            buf_bits,
                            buf_w,
                            buf_h,
                            cx + r * dx,
                            cy + bob - r * rise,
                            r * dr * 1.12,
                            r * dr * 0.88,
                            242,
                            245,
                            252,
                            ((body_a as f32) * pulse) as u8,
                        );
                    }
                    // Pass 3: sun-lit cap on the tallest bump.
                    soft_blob(
                        buf_bits,
                        buf_w,
                        buf_h,
                        cx - r * 0.22,
                        cy + bob - r * 0.60,
                        r * 0.44,
                        r * 0.30,
                        255,
                        255,
                        255,
                        (56.0 * intensity) as u8,
                    );
                }
            }

            // Weather linkage: every rainy / snowy preset now carries a cloud
            // deck whose density follows the intensity and whose drift follows
            // the wind. Rain with a clear sky is the tell that the layers are
            // unrelated pictures rather than one weather state.
            if active && mood.clouded() && mood != Mood::Cloudy {
                let dark = mood == Mood::Thunder;
                let drift = (cfg.wind_kmh * 0.55).min(30.0) * dir_sign(cfg.wind_deg);
                // Built on first use and cached: two noise textures cost a few
                // hundred milliseconds, which must not land on layer startup.
                if cloud_tex.as_ref().map(|(d, _, _)| *d) != Some(dark) {
                    cloud_tex = Some((
                        dark,
                        build_cloud_tex(buf_w, buf_h, dark, 7),
                        build_cloud_tex(buf_w, buf_h, dark, 91),
                    ));
                }
                if let Some((_, ta, tb)) = cloud_tex.as_ref() {
                    // The deck is a *cached* composite. Two 960×540 noise layers
                    // blended every frame measured ~4 ms per frame on this box,
                    // while the deck only drifts with the wind (≈19 px/s) and its
                    // alpha follows a slider that nobody moves mid-frame. So the
                    // blend lands in `cloud_layer` at most ~12× per second (≈1.5 %
                    // of a core, down from ~11 %) and every frame just copies it.
                    // Pixel-identical: the frame buffer is cleared to zero before
                    // this block, so blending onto it and copying a blend of the
                    // very same zeroes produce the same bytes.
                    let key = (dark as u64) ^ (((intensity * 40.0) as u64) << 1);
                    let t_c = Instant::now();
                    let stale = match cloud_layer.as_ref() {
                        Some((k, _)) => *k != key,
                        None => true,
                    };
                    if stale || cloud_at.elapsed() > Duration::from_millis(84) {
                        let mut layer = match cloud_layer.take() {
                            Some((_, b)) if b.len() == buf_w * buf_h * 4 => b,
                            _ => vec![0u8; buf_w * buf_h * 4],
                        };
                        unsafe {
                            std::ptr::write_bytes(layer.as_mut_ptr(), 0, layer.len());
                        }
                        draw_cloud_deck(
                            layer.as_mut_ptr(),
                            buf_w,
                            buf_h,
                            w,
                            h,
                            tick,
                            ta,
                            tb,
                            dark,
                            intensity,
                            drift,
                            sky_mask,
                        );
                        cloud_layer = Some((key, layer));
                        cloud_at = Instant::now();
                    }
                    if let Some((_, layer)) = cloud_layer.as_ref() {
                        let rows = ((buf_h as f32) * 0.62) as usize;
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                layer.as_ptr(),
                                buf_bits,
                                rows * buf_w * 4,
                        );
                        }
                    }
                    sec_cloud += t_c.elapsed().as_secs_f32() * 1000.0;
                }
            }

            if mood == Mood::Aurora {
                draw_aurora(
                    buf_bits,
                    buf_w,
                    buf_h,
                    w,
                    h,
                    tick,
                    intensity,
                    sky_mask,
                    &mut aur_scratch,
                );
            }

            // 雷雨: deck → strike out of its base → drops. The precipitation pass
            // below runs last, so the channel ends up behind the rain, which is
            // where it belongs; drawn here it is also masked along with the rest
            // of the sky in immersive mode.
            if active && mood == Mood::Thunder {
                // Headless capture: strike on a fixed cadence so a dumped frame
                // can actually be checked for the channel and its depth order.
                if dump.is_some() && dump_i % 45 == 6 {
                    flash = 1.0;
                    bolt_phase = 2.1;
                }
                if flash <= 0.0 && rand() < dt * 0.55 {
                    flash = 1.0;
                    bolt_phase = rand() * 6.28;
                }
                flash = (flash - dt * 1.6).max(0.0);
                if flash > 0.02 {
                    draw_lightning(buf_bits, buf_w, buf_h, w, h, flash, bolt_phase);
                }
            }

            if mood == Mood::Fog {
                // Ground mist: lower, rounder, slower.
                let count = 8;
                for i in 0..count {
                    let seed = i as f32 * 1.7;
                    let rx = w * (0.20 + 0.09 * (seed * 0.7).sin().abs());
                    let ry = h * (0.075 + 0.035 * (seed * 1.3).sin().abs());
                    let speed = 5.0 + 4.0 * (seed * 2.1).sin().abs();
                    let span = w + rx * 2.0;
                    let cx = ((tick * speed + seed * span / count as f32) % span) - rx;
                    let cy = h * (0.10 + 0.75 * (i as f32 / count as f32))
                        + h * 0.02 * (tick * 0.3 + seed).sin();
                    let pulse = 0.72 + 0.28 * (tick * 0.35 + seed * 2.0).sin();
                    soft_blob(
                        buf_bits,
                        buf_w,
                        buf_h,
                        cx,
                        cy,
                        rx,
                        ry,
                        212,
                        222,
                        238,
                        (62.0 * intensity * pulse) as u8,
                    );
                }
            }

            if mood == Mood::Sand {
                // Dust veil: the streaks alone read as "wind", not as sand.
                for i in 0..4 {
                    let seed = i as f32 * 2.3;
                    let rx = w * (0.22 + 0.10 * (seed).sin().abs());
                    let ry = h * (0.10 + 0.04 * (seed * 1.4).cos().abs());
                    let span = w + rx * 2.0;
                    let cx = ((tick * 26.0 + seed * span / 4.0) % span) - rx;
                    let cy = h * (0.30 + 0.55 * (i as f32 / 4.0));
                    let pulse = 0.7 + 0.3 * (tick * 0.5 + seed).sin();
                    soft_blob(
                        buf_bits,
                        buf_w,
                        buf_h,
                        cx,
                        cy,
                        rx,
                        ry,
                        206,
                        178,
                        136,
                        (24.0 * intensity * pulse) as u8,
                    );
                }
            }

            // Occlusion: everything painted so far is the *sky* and the
            // ground — both are physically behind every application window,
            // while this layer floats in front of them in immersive mode. Wiping
            // the window rects here, before the precipitation pass, is what
            // gives the correct depth: a cloud bank no longer paints over an
            // editor, yet the drops still splash on the windows in front of it.
            if let Some(m) = sky_mask {
                for i in 0..buf_w * buf_h {
                    if m[i] != 0 {
                        unsafe {
                            std::ptr::write_bytes(buf_bits.add(i * 4), 0, 4);
                        }
                    }
                }
            }
            sec_sky += t_sky.elapsed().as_secs_f32() * 1000.0;
            let t_prec = Instant::now();
            {
                // Free-fall runs in both modes: this overlay only paints in
                // system-wallpaper mode, where it is the ONLY painter, so an
                // immersive pass without a curtain read as "the rain stopped".
                let (target, _is_snow) = match mood {
                    Mood::Snow => (
                        if cfg.preset == RainPreset::SnowShower {
                            300
                        } else {
                            430
                        },
                        true,
                    ),
                    Mood::Drizzle => (400, false),
                    Mood::Hail => (450, false),
                    Mood::Sand => (300, false),
                    Mood::Wind => (170, false),
                    Mood::Thunder => (1000, false),
                    Mood::Fireflies => (96, false),
                    Mood::Aurora | Mood::Frost => (0, false),
                    Mood::Fog | Mood::Cloudy => (0, false),
                    _ => (900, false),
                };
                while particles.len() < target {
                    particles.push(Drop {
                        x: rand() * w,
                        y: rand() * h,
                        z: rand(),
                        vx: 0.0,
                        vy: 0.0,
                        phase: rand() * 6.28,
                    });
                }
                if particles.len() > target {
                    particles.truncate(target);
                }

                // One gust clock for the whole curtain: a constant sideways
                // speed made every drop move in lockstep, which is the tell that
                // "this is a particle system".
                let gust = (0.55 + 0.45 * (tick * 0.45).sin() + 0.12 * (tick * 1.6 + 1.2).sin())
                    .clamp(0.05, 1.2);
                let dir = if cfg.wind_deg <= 180.0 { 1.0 } else { -1.0 };
                let wind = (cfg.wind_kmh * 1.7).clamp(3.0, 42.0) * gust * dir;

                for p in particles.iter_mut() {
                    match mood {
                        Mood::Snow => {
                            p.vy = 46.0 * (0.55 + p.z);
                            p.vx = 7.0 * (tick * 1.1 + p.phase).sin()
                                + p.z * 4.0 * (tick * 1.9 + p.phase * 2.0).cos()
                                + wind * 0.25;
                        }
                        Mood::Hail => {
                            p.vy = 880.0 * (0.8 + p.z * 0.4);
                            p.vx = wind * 0.8;
                        }
                        Mood::Sand => {
                            p.vy = 22.0 * (0.4 + p.z);
                            p.vx = (wind.abs() * 0.9 + 90.0) * dir;
                        }
                        Mood::Wind => {
                            p.vy = 6.0 * (0.2 + p.z);
                            p.vx = (wind.abs() * 1.4 + 150.0) * dir;
                        }
                        Mood::Drizzle | Mood::Fog | Mood::Cloudy => {
                            p.vy = 420.0 * (0.7 + p.z * 0.5);
                            p.vx = wind * 0.75;
                        }
                        Mood::Fireflies => {
                            p.vy = 12.0 * (tick * 0.55 + p.phase * 1.7).sin();
                            p.vx = 16.0 * (tick * 0.37 + p.phase).cos() + wind * 0.18;
                        }
                        _ => {
                            p.vy = 660.0 * (0.72 + p.z * 0.5);
                            p.vx = wind;
                        }
                    }
                    let prev_y = p.y;
                    p.x += p.vx * dt;
                    p.y += p.vy * dt;
                    // 沉浸: a window is an obstacle *in the rain's own depth*,
                    // so a drop never gets past its top edge — it splashes there
                    // and is spent. Anything that is already below that edge
                    // (a drop that drifted in sideways, or one that was seeded
                    // there) is spent silently, because otherwise the column
                    // under the window would keep raining: the window cannot hide
                    // what is *under* it, only what is behind it.
                    if cfg.immersive && !occluders.is_empty() {
                        dbg_tested += 1;
                        // A drop inside a window's column (x-range, at/below its
                        // top) is spent whether it is still falling or has been
                        // slowed sideways by wind: gating on `p.y > prev_y` let
                        // flat / sideways drops sail through the freshly
                        // covered area after a window was dragged.
                        let kb = w / win_w as f32;
                        let ky = h / win_h as f32;
                        let gx = p.x / kb;
                        let gy = p.y / ky;
                        let prev_gy = prev_y / ky;
                        let mut spent = false;
                        for r in occluders.iter() {
                            if gx < r.left as f32 || gx > r.right as f32 {
                                continue;
                            }
                            let top = r.top as f32;
                            let bottom = r.bottom as f32;
                            if gy < top || gy > bottom {
                                continue;
                            }
                            // No splash for an edge at the very top of the
                            // screen: that is the sky the rain falls *in* from,
                            // not a window sill, and with a fullscreen window it
                            // would paint a solid line of sparks along y=0.
                            if prev_gy < top
                                && top > 2.0
                                && mood.water()
                                && splashes.len() < 160
                                && rand() < 0.8
                            {
                                splashes.push(Splash {
                                    x: gx * kb,
                                    // *into* buffer space, not the other way
                                    // round: (top - 2) / ky put the splash ~85 px
                                    // inside the window, i.e. behind it — that is
                                    // exactly why the top splash read as missing.
                                    y: (top - 2.0) * ky,
                                    age: 0.0,
                                    power: 0.95 + rand() * 0.65,
                                    seed: rand() * 6.2832,
                                    lo: r.left as f32 * kb,
                                    hi: r.right as f32 * kb,
                                    life: 0.46 + rand() * 0.26,
                                });
                            }
                            spent = true;
                            dbg_spent += 1;
                            break;
                        }
                        if spent {
                            // Reseed staggered across the top ~15% of the
                            // screen instead of a tight y=-10 band: a dragged
                            // window sweeps through and spends many drops at
                            // once, and a tight reseed line came back as one
                            // synchronized "rain wave from the top".
                            p.y = rand() * h * 0.15 - 10.0;
                            p.x = rand() * w;
                        }
                    } else if cfg.immersive && !occluders.is_empty() {
                        dbg_flat += 1;
                    }
                    if p.x < -20.0 {
                        p.x = w + 10.0;
                    } else if p.x > w + 20.0 {
                        p.x = -10.0;
                    }
                    if p.y > h {
                        // Landing splash: only near drops, only for water and
                        // hail, and only while the pool has room.
                        if splashes.len() < 52
                            && p.z > 0.38
                            && mood.water()
                            && rand() < 0.35
                        {
                            splashes.push(Splash {
                                x: p.x,
                                y: h - 2.0,
                                age: 0.0,
                                power: 0.55 + rand() * 0.4,
                                seed: rand() * 6.2832,
                                lo: 0.0,
                                hi: w,
                                life: 0.34 + rand() * 0.18,
                            });
                        }
                        p.y = if mood == Mood::Fireflies {
                            rand() * h
                        } else {
                            -10.0 - rand() * 20.0
                        };
                        p.x = rand() * w;
                    }

                    match mood {
                        Mood::Snow => {
                            // Cel-shaded flake: a flat white disc with one cool
                            // pixel on the lower rim. Airbrushed soft circles read
                            // as dust; anime snow is hard-edged.
                            let rr = 1.6 + p.z * 3.2;
                            let (cx, cy) = (p.x as i32, p.y as i32);
                            let reach = (rr + 0.6).ceil() as i32;
                            for dy in -reach..=reach {
                                for dx in -reach..=reach {
                                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                                    if d > rr {
                                        continue;
                                    }
                                    // Rim on the bottom-right side, bright fill.
                                    let rim = (dx + dy) as f32 > rr * 0.55;
                                    if rim {
                                        put(buf_bits, buf_w, buf_h, cx + dx, cy + dy, 206, 222, 244, 210);
                                    } else {
                                        put(buf_bits, buf_w, buf_h, cx + dx, cy + dy, 255, 255, 255, 240);
                                    }
                                }
                            }
                        }
                        Mood::Hail => {
                            let n = p.vx.hypot(p.vy);
                            let (ux, uy) = (p.vx / n, p.vy / n);
                            streak(
                                buf_bits, buf_w, buf_h, p.x, p.y, ux, uy, 8, 2, 235, 245, 255, 235,
                            );
                            // Bright core so hail reads as ice, not as rain.
                            put(
                                buf_bits,
                                buf_w,
                                buf_h,
                                p.x as i32,
                                p.y as i32,
                                255,
                                255,
                                255,
                                250,
                            );
                        }
                        Mood::Sand => {
                            let n = p.vx.hypot(p.vy);
                            let (ux, uy) = (p.vx / n, p.vy / n);
                            let len = (8.0 + p.z * 14.0) as i32;
                            let a = (60.0 + p.z * 90.0) as u8;
                            // Amber dust: r 232 / g 196 / b 150 — the streak
                            // helper takes (r,g,b), `put` stores BGRA.
                            streak(
                                buf_bits, buf_w, buf_h, p.x, p.y, ux, uy, len, 1, 232, 196, 150, a,
                            );
                        }
                        Mood::Wind => {
                            let n = p.vx.hypot(p.vy + 0.01);
                            let (ux, uy) = (p.vx / n, (p.vy) / n);
                            let len = (12.0 + p.z * 16.0) as i32;
                            streak(
                                buf_bits, buf_w, buf_h, p.x, p.y, ux, uy, len, 1, 210, 228, 244, 60,
                            );
                        }
                        Mood::Fireflies => {
                            // Warm light, not a lamp: a soft halo with one
                            // brighter core, pulsing on its own phase.
                            let pulse = 0.35 + 0.65 * (tick * 1.1 + p.phase * 2.0).sin().abs();
                            let r = 4.0 + p.z * 7.0;
                            soft_blob(
                                buf_bits,
                                buf_w,
                                buf_h,
                                p.x,
                                p.y,
                                r,
                                r,
                                255,
                                226,
                                128,
                                (72.0 * pulse) as u8,
                            );
                            put(
                                buf_bits,
                                buf_w,
                                buf_h,
                                p.x as i32,
                                p.y as i32,
                                255,
                                246,
                                200,
                                (210.0 * pulse) as u8,
                            );
                        }
                        _ => {
                            let n = p.vx.hypot(p.vy);
                            let (ux, uy) = (p.vx / n, p.vy / n);
                            let len = match mood {
                                Mood::Drizzle | Mood::Fog | Mood::Cloudy => (6.0 + p.z * 9.0) as i32,
                                _ => (9.0 + p.z * 15.0) as i32,
                            };
                            let width = if p.z > 0.86 { 2 } else { 1 };
                            let head = match mood {
                                Mood::Drizzle | Mood::Fog | Mood::Cloudy => 120,
                                _ => 240,
                            };
                            streak(
                                buf_bits, buf_w, buf_h, p.x, p.y, ux, uy, len, width, 205, 228,
                                255, head,
                            );
                        }
                    }
                }

                // No wipe here: the layer is underneath the windows, so the
                // compositor already hides every drop that would have fallen
                // "on" one. Nothing to compute, nothing to clip.

                // 雷雨 lightning is drawn in the sky pass above (draw_lightning):
                // it has to sit *behind* the precipitation and *out of* the cloud
                // deck, which the old placement here (after the drops, from y=0)
                // got exactly backwards.
                // Landing ripples: two dots running out from the impact and
                // fading. Thirty lines of code for the one cue that makes rain
                // read as "hitting something" rather than "falling forever".
                // 窗底积水: the water that has collected on the bottom edge, drawn
                // before the drips so a drop leaves *from* the band. A wobbly
                // lower lip, a bright line against the glass and a few beads —
                // a flat rectangle of alpha reads as a translucent bar, not water.
                for b in bands.iter() {
                    if b.level < 1.2 {
                        continue;
                    }
                    let y0 = b.y.round() as i32;
                    let x0 = b.left.floor().max(0.0) as i32;
                    let x1 = b.right.ceil().min(w) as i32;
                    if x1 <= x0 {
                        continue;
                    }
                    // Pool film: a thin glossy rim hugging the edge over a
                    // translucent cool-blue body that fades downward. The wide
                    // grey wash and scratch-like flow dashes are gone — they
                    // read as a painted stripe, not water.
                    for x in x0..x1 {
                        let wob = ((x as f32 * 0.013 + b.phase * 2.0).sin() * 0.5 + 0.5) * 0.55
                            + ((x as f32 * 0.072 + b.phase).sin() * 0.5 + 0.5) * 0.35
                            + 0.25;
                        let depth = (b.level * wob * 1.2).max(1.0);
                        let rows = depth.ceil() as i32;
                        // glossy rim against the glass
                        put(buf_bits, buf_w, buf_h, x, y0, 255, 248, 238, 190);
                        for i in 1..=rows {
                            let k = i as f32 / rows as f32;
                            let noise =
                                ((x as f32 * 0.7 + i as f32 * 3.1).sin() * 0.5 + 0.5) * 0.35 + 0.65;
                            let a = (95.0 * (1.0 - k).powf(1.4) * noise) as u8;
                            if a > 4 {
                                put(buf_bits, buf_w, buf_h, x, y0 + i, 226, 214, 196, a);
                            }
                        }
                    }
                    // Beads clinging to the lip: a round head with a narrow
                    // tail, like droplets about to run off the edge.
                    let beads = ((b.right - b.left) / 64.0).max(1.0) as i32;
                    for i in 0..beads {
                        let bx = b.left
                            + (i as f32 + 0.5) / beads as f32 * (b.right - b.left)
                            + (i as f32 * 2.3 + b.phase).sin() * 12.0;
                        let by = b.y + 1.0;
                        let scale = (b.level / (9.0 * sy.max(0.25))).clamp(0.35, 1.0);
                        let r = (1.4 + 2.6 * ((i as f32 * 1.3 + b.phase).sin().abs())) * scale
                            * 1.6;
                        let ri = r.ceil() as i32;
                        for dy in 0..=ri {
                            for dx in -ri..=ri {
                                let d = ((dx * dx + dy * dy) as f32).sqrt();
                                if d > r {
                                    continue;
                                }
                                let a = (180.0 * (1.0 - d / r).max(0.0) * 1.3).min(220.0) as u8;
                                if a > 4 {
                                    put(buf_bits, buf_w, buf_h, bx as i32 + dx, by as i32 + dy, 255, 236, 214, a);
                                }
                            }
                        }
                        // narrow tail below the head
                        let tail = (r * 1.4).ceil() as i32;
                        for ty in 1..=tail {
                            let ta = (150.0 * (1.0 - ty as f32 / tail as f32).max(0.0)) as u8;
                            if ta > 4 {
                                let tyi = (by + ri as f32 + ty as f32) as i32;
                                put(buf_bits, buf_w, buf_h, bx as i32, tyi, 255, 236, 214, ta);
                            }
                        }
                    }
                }

                // 上沿水花: water hitting a sill. A real impact on a ledge
                // spreads a low film sideways and kicks up a few irregular
                // droplets that arc and fall back — NOT a symmetric radial
                // crown, which read as a firework / starburst.
                splashes.retain_mut(|s| {
                    s.age += dt;
                    s.age < s.life
                });
                for s in splashes.iter() {
                    let t = (s.age / s.life).min(1.0);
                    let fade = (1.0 - t).powf(1.0);
                    if fade <= 0.04 {
                        continue;
                    }
                    let pw = s.power;
                    let (lo, hi) = (s.lo, s.hi);
                    // Film half-width at this age. The impact point is pulled
                    // inward by that much on either side, so the film / mist
                    // blob never bleeds past the window's side edge onto the
                    // wallpaper. On a segment too narrow to hold two pads the
                    // impact sits at its midpoint instead.
                    let film_rx = (4.0 + 11.0 * t) * pw;
                    let pad = film_rx.max(5.0);
                    let cx = if hi - lo > pad * 2.0 {
                        s.x.clamp(lo + pad, hi - pad)
                    } else {
                        (lo + hi) * 0.5
                    };
                    let cy = s.y;
                    // 1. low water film spreading along the edge — wide and
                    //    flat; the bulk stays on the sill, it does not balloon
                    //    upward into a dome.
                    soft_blob(
                        buf_bits,
                        buf_w,
                        buf_h,
                        cx,
                        cy + 0.5,
                        film_rx,
                        (1.3 + 2.0 * t) * pw,
                        198,
                        230,
                        255,
                        (120.0 * fade) as u8,
                    );
                    // 2. small mist dome right at the contact, kept low.
                    soft_blob(
                        buf_bits,
                        buf_w,
                        buf_h,
                        cx,
                        cy - (1.5 + 2.0 * t) * pw,
                        (2.2 + 3.5 * t) * pw,
                        (1.6 + 3.0 * t) * pw,
                        206,
                        234,
                        255,
                        (95.0 * fade) as u8,
                    );
                    // 3. irregular spray: 2..4 droplets per impact, each its
                    //    own side, elevation and reach, ballistic — rise,
                    //    then fall back onto the film.
                    let n = 2 + ((s.seed * 1.7).abs().floor() as i32 % 3);
                    for k in 0..n {
                        let kf = k as f32;
                        let side = if (s.seed + kf * 1.3).sin() > 0.0 { 1.0 } else { -1.0 };
                        let elev = (0.42
                            + 0.55 * (s.seed * (kf + 1.0) * 1.7).abs().fract())
                            * std::f32::consts::FRAC_PI_2;
                        let ux = side * elev.cos();
                        let uy = -elev.sin();
                        let reach = (3.0 + 9.0 * pw)
                            * (0.6 + 0.4 * (s.seed + kf * 3.3).sin().abs());
                        let grav = reach * 0.35;
                        let aa = (150.0 * fade) as u8;
                        if aa < 5 {
                            continue;
                        }
                        for step in 0..3i32 {
                            let kk = (step as f32 / 2.0) * t;
                            let px = cx + ux * reach * kk;
                            let py = cy + uy * reach * kk + grav * kk * kk;
                            if px < lo || px > hi {
                                continue;
                            }
                            let a2 = (aa as f32 * (1.0 - 0.25 * step as f32)) as u8;
                            if a2 > 4 {
                                put(buf_bits, buf_w, buf_h, px as i32, py as i32, 255, 232, 200, a2);
                            }
                        }
                    }
                    // 4. impact bead
                    put(buf_bits, buf_w, buf_h, cx as i32, cy as i32, 255, 253, 248, (235.0 * fade) as u8);
                    put(buf_bits, buf_w, buf_h, cx as i32 - 1, cy as i32, 255, 246, 230, (190.0 * fade) as u8);
                    put(buf_bits, buf_w, buf_h, cx as i32 + 1, cy as i32, 255, 246, 230, (190.0 * fade) as u8);
                }
                // 下沿滴水: a bead with a tapering tail, leaving the water band and
                // falling a few centimetres before it fades. Drawn after the wipe,
                // or the window face erases it; `z` carries the spawn height so
                // the fade is measured from the lip, not from the bottom of the
                // screen (at 215 * (1 - y/h) a drip off a tall window was already
                // down to alpha 20 by the time it left the glass).
                for d in drips.iter() {
                    let fallen = (d.y - d.z).max(0.0);
                    let fade = (1.0 - fallen / 70.0).clamp(0.0, 1.0);
                    if fade <= 0.05 {
                        continue;
                    }
                    let hx = d.x as i32;
                    let hy = d.y as i32;
                    let head = (238.0 * fade) as u8;
                    put(buf_bits, buf_w, buf_h, hx, hy, 255, 248, 236, head);
                    put(buf_bits, buf_w, buf_h, hx, hy - 1, 255, 242, 224, (head as f32 * 0.72) as u8);
                    put(buf_bits, buf_w, buf_h, hx + 1, hy, 255, 236, 210, (head as f32 * 0.45) as u8);
                    for i in 2..5i32 {
                        let aa = (head as f32 * (1.0 - i as f32 / 5.0) * 0.6) as u8;
                        if aa > 4 {
                            put(buf_bits, buf_w, buf_h, hx, hy - i, 255, 232, 206, aa);
                        }
                    }
                }
            }
            sec_prec += t_prec.elapsed().as_secs_f32() * 1000.0;
        }

        let t_frost = Instant::now();
        if mood == Mood::Frost && active {
            // Frost is an atmospheric sheet in the same depth as the rain — it
            // goes last so it sits over the cloud deck and the drops.
            draw_frost(buf_bits, buf_w, buf_h, &frost, intensity);
        }
        sec_frost += t_frost.elapsed().as_secs_f32() * 1000.0;

        if let Some(dir) = dump.as_ref() {
            if dump_i < dump_max {
                let path = format!(
                    "{dir}{sep}frame-{dump_i:03}.png",
                    sep = std::path::MAIN_SEPARATOR
                );
                // Two backgrounds: a bright one shows rain/snow against a light
                // wallpaper, the dark one shows mist and clouds, which vanish on
                // white.
                write_frame(&path, buf_bits, buf_w, buf_h, (24, 27, 33));
            }
            dump_i += 1;
            if dump_i >= dump_max {
                break;
            }
            std::thread::sleep(Duration::from_millis(33));
            continue;
        }

        let e_draw = t_draw.elapsed().as_secs_f32() * 1000.0;
        dbg_draw_sum += e_draw;
        if e_draw > dbg_draw_max {
            dbg_draw_max = e_draw;
        }
        // scale buffer → window (nearest)
        stage.store(10, Ordering::SeqCst);
        let t_scale = Instant::now();
        scale_nearest(buf_bits, buf_w, buf_h, dst_bits, dst_w, dst_h);
        let e_scale = t_scale.elapsed().as_secs_f32() * 1000.0;
        dbg_scale_sum += e_scale;
        if e_scale > dbg_scale_max {
            dbg_scale_max = e_scale;
        }
        let t_pres = Instant::now();

        let dst = Point { x: ox, y: oy };
        let src = Point { x: 0, y: 0 };
        let size = Point {
            x: dst_w as i32,
            y: dst_h as i32,
        };
        let blend = BlendFunction {
            blend_op: AC_SRC_OVER,
            blend_flags: 0,
            source_constant_alpha: 255,
            alpha_format: AC_SRC_ALPHA,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd, screen_dc, &dst, &size, mem_dc, &src, 0, &blend, ULW_ALPHA,
            );
        }
        let e_pres = t_pres.elapsed().as_secs_f32() * 1000.0;
        dbg_pres_sum += e_pres;
        if e_pres > dbg_present_max {
            dbg_present_max = e_pres;
        }

        // ~30 fps, paced against the slot clock rather than sleeping a flat
        // 33 ms after the work. The old form made the real period 33 ms +
        // draw + scale + present (≈45 ms once the box was busy), so the layer
        // sat nearer 22 fps *and* spent more wall-clock per frame. Giving the
        // work its budget back keeps the glass smooth without painting more
        // often than 30 Hz.
        stage.store(11, Ordering::SeqCst);
        next_slot += Duration::from_millis(33);
        let now = Instant::now();
        if next_slot > now {
            std::thread::sleep(next_slot - now);
        } else if now.duration_since(next_slot) > Duration::from_millis(200) {
            // Long gap (resume from sleep, a heavy window move): resync the
            // clock instead of firing a burst of catch-up frames.
            next_slot = now;
        }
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
        // Source-over onto what is already in the buffer, not a blind write.
        // Overwriting was invisible while every layer touched its own pixels,
        // but the snow bank and the flakes share the bottom band, and a blind
        // write there punched translucent square holes into the snow.
        //
        // Float, not `u32 / 255`: this is the innermost pixel writer of the
        // whole layer (every blob, streak, puddle ring and flake goes through it,
        // ~250 k calls per frame in immersive rain). Four integer divisions per
        // pixel were the single biggest draw cost after the cloud blend; a
        // multiply by 1/255 rounds identically at this precision.
        let sa = a as f32 * (1.0 / 255.0);
        let inv = 1.0 - sa;
        *p = (b as f32 * sa + (*p) as f32 * inv) as u8;
        *p.add(1) = (g as f32 * sa + (*p.add(1)) as f32 * inv) as u8;
        *p.add(2) = (r as f32 * sa + (*p.add(2)) as f32 * inv) as u8;
        *p.add(3) = (a as f32 + (*p.add(3)) as f32 * inv) as u8;
    }
}

/// A streak drawn **along the velocity vector**, not straight up: `(ux, uy)` is
/// the unit direction of travel and the tail trails behind the head, fading.
/// `width` walks perpendicular to the motion so the line thickens without
/// doubling its length.
#[allow(clippy::too_many_arguments)]
fn streak(
    bits: *mut u8,
    buf_w: usize,
    buf_h: usize,
    x: f32,
    y: f32,
    ux: f32,
    uy: f32,
    len: i32,
    width: i32,
    r: u8,
    g: u8,
    b: u8,
    head: u8,
) {
    let len = len.max(1);
    for i in 0..len {
        let t = i as f32 / len as f32;
        let a = (head as f32 * (1.0 - t).powf(1.4)) as u8;
        let px = (x - ux * i as f32) as i32;
        let py = (y - uy * i as f32) as i32;
        for o in 0..width.max(1) {
            let ox = (-uy * o as f32) as i32;
            let oy = (ux * o as f32) as i32;
            put(bits, buf_w, buf_h, px + ox, py + oy, b, g, r, a);
        }
    }
}

/// Soft elliptical wash with a quadratic falloff — mist and cloud veils.
#[allow(clippy::too_many_arguments)]
fn soft_blob(
    bits: *mut u8,
    buf_w: usize,
    buf_h: usize,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    soft_blob_m(bits, buf_w, buf_h, cx, cy, rx, ry, r, g, b, a, None);
}

/// `soft_blob` that respects an occluder mask: pixels covered by somebody's
/// window are left alone, so a cloud bank never paints across an app.
#[allow(clippy::too_many_arguments)]
fn soft_blob_m(
    bits: *mut u8,
    buf_w: usize,
    buf_h: usize,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    mask: Option<&[u8]>,
) {
    if rx < 1.0 || ry < 1.0 || a == 0 {
        return;
    }
    let x0 = (cx - rx).floor().max(0.0) as usize;
    let x1 = ((cx + rx).ceil() as usize).min(buf_w.saturating_sub(1));
    let y0 = (cy - ry).floor().max(0.0) as usize;
    let y1 = ((cy + ry).ceil() as usize).min(buf_h.saturating_sub(1));
    for py in y0..=y1 {
        let ny = (py as f32 - cy) / ry;
        let row = py * buf_w;
        for px in x0..=x1 {
            if let Some(m) = mask {
                if m[row + px] != 0 {
                    continue;
                }
            }
            let nx = (px as f32 - cx) / rx;
            let d = nx * nx + ny * ny;
            if d >= 1.0 {
                continue;
            }
            let fall = 1.0 - d;
            let a_px = (a as f32 * fall * fall) as u8;
            if a_px == 0 {
                continue;
            }
            put(bits, buf_w, buf_h, px as i32, py as i32, b, g, r, a_px);
        }
    }
}

/// Additive pixel. Emissive layers (aurora curtains, lightning) have to *add*
/// light — source-over only replaces the wallpaper with a duller colour, which
/// is why the aurora body read as grey smoke instead of glowing air.
fn add_px(bits: *mut u8, w: usize, h: usize, x: i32, y: i32, r: u8, g: u8, b: u8, amt: f32) {
    if x < 0 || y < 0 || x as usize >= w || y as usize >= h || amt <= 0.0 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    unsafe {
        let p = bits.add(idx);
        let k = amt.clamp(0.0, 1.0);
        let add = |c: u8, d: u8| -> u8 { (c as f32 * k + d as f32).min(255.0) as u8 };
        *p = add(b, *p);
        *p.add(1) = add(g, *p.add(1));
        *p.add(2) = add(r, *p.add(2));
        *p.add(3) = (*p.add(3) as f32 + 255.0 * k * 0.62).min(255.0) as u8;
    }
}

/// `soft_blob` in additive mode, for glows.
#[allow(clippy::too_many_arguments)]
fn soft_blob_add(
    bits: *mut u8,
    buf_w: usize,
    buf_h: usize,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if rx < 1.0 || ry < 1.0 || a == 0 {
        return;
    }
    let x0 = (cx - rx).floor().max(0.0) as usize;
    let x1 = ((cx + rx).ceil() as usize).min(buf_w.saturating_sub(1));
    let y0 = (cy - ry).floor().max(0.0) as usize;
    let y1 = ((cy + ry).ceil() as usize).min(buf_h.saturating_sub(1));
    for py in y0..=y1 {
        let ny = (py as f32 - cy) / ry;
        for px in x0..=x1 {
            let nx = (px as f32 - cx) / rx;
            let d = nx * nx + ny * ny;
            if d >= 1.0 {
                continue;
            }
            let fall = 1.0 - d;
            let amt = (a as f32 * fall * fall) / 255.0;
            add_px(bits, buf_w, buf_h, px as i32, py as i32, r, g, b, amt);
        }
    }
}

/// Nearest-neighbour upscale from the paint buffer (960×540) to the window
/// surface (2560×1440). This is the single hottest loop in the layer: it runs
/// over 3.7 M destination pixels *every frame* (30 fps), and the old form
/// recomputed `x * sw / dw` and `y * sh / dh` per pixel and copied four
/// separate bytes — two integer divisions plus eight byte accesses per pixel,
/// i.e. tens of milliseconds of pure index arithmetic on one core. That alone
/// measured ~60 % of a core with the rain on.
///
/// The two mappings do not depend on the frame, so they are built once per
/// size and then the inner loop is one load + one store of a whole BGRA pixel.
fn scale_nearest(src: *const u8, sw: usize, sh: usize, dst: *mut u8, dw: usize, dh: usize) {
    unsafe {
        if sw == dw && sh == dh {
            std::ptr::copy_nonoverlapping(src, dst, sw * sh * 4);
            return;
        }
        // Column offsets into the source row (bytes), and row base offsets.
        let xoff: Vec<usize> = (0..dw).map(|x| (x * sw / dw) * 4).collect();
        for y in 0..dh {
            let srow = src.add((y * sh / dh) * sw * 4);
            let mut d = dst.add(y * dw * 4);
            for &off in &xoff {
                let v = (srow.add(off) as *const u32).read_unaligned();
                (d as *mut u32).write_unaligned(v);
                d = d.add(4);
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

/// Stable per-window splash-density factor (0.72..1.28), hashed from the
/// window handle. Without it every edge rolls the same probability each
/// frame and several windows fill their splashes on the same cadence.
fn occ_jitter(hwnd: isize) -> f32 {
    let mut x = (hwnd as u64).wrapping_mul(0x9e3779b97f4a7c15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    0.72 + (x % 1000) as f32 / 1000.0 * 0.56
}

pub fn rand_f() -> f32 {
    rand()
}

/// Which way the wind pushes across the screen. Same convention as the rain
/// slant: degrees <= 180 blow to the right.
fn dir_sign(deg: f32) -> f32 {
    if deg <= 180.0 {
        1.0
    } else {
        -1.0
    }
}

/// 雷雨 lightning: the sky lift plus the bolt itself.
///
/// It used to be painted *after* the rain pass and from y=0, so the channel
/// started at the top edge of the screen — above the cloud deck, i.e. visibly
/// in front of it — and then sat on top of every falling drop. Both are wrong
/// depth cues: a bolt comes *out of* the cloud base and the rain in front of
/// it hides part of it. This is now called from the sky pass (before the
/// precipitation pass and before the window mask), and the channel begins
/// inside the cloud deck.
fn draw_lightning(bits: *mut u8, bw: usize, bh: usize, w: f32, h: f32, flash: f32, phase: f32) {
    // Sky lift as soft washes instead of a stepped dot grid: a step-3 dither is
    // visible as a mesh, and cutting it at 0.55h left a hard horizontal seam.
    let a = (flash * 74.0) as u8;
    soft_blob(
        bits,
        bw,
        bh,
        w * 0.5,
        h * 0.04,
        w * 0.95,
        h * 0.26,
        198,
        214,
        255,
        a,
    );
    soft_blob(
        bits,
        bw,
        bh,
        w * 0.22,
        h * 0.26,
        w * 0.55,
        h * 0.24,
        206,
        220,
        255,
        (a as u16 * 3 / 5) as u8,
    );
    soft_blob(
        bits,
        bw,
        bh,
        w * 0.78,
        h * 0.30,
        w * 0.55,
        h * 0.22,
        206,
        220,
        255,
        (a as u16 * 3 / 5) as u8,
    );

    if flash <= 0.30 {
        return;
    }
    let bx = w * (0.32 + 0.36 * phase.sin().abs());
    // Start inside the storm deck: the upper part of a real strike is hidden by
    // the cloud it came out of.
    let y0 = h * (0.19 + 0.05 * (phase * 1.7).sin().abs());
    let (ex, ey) = (bx + w * 0.035, h * 0.70);
    let lift = ((flash - 0.30) * 110.0) as u8;

    // Broad halo around the channel. Additive: it is light, not paint.
    soft_blob_add(
        bits,
        bw,
        bh,
        (bx + ex) / 2.0,
        (y0 + ey) / 2.0,
        w * 0.09,
        (ey - y0) * 0.62,
        214,
        226,
        255,
        lift,
    );

    // The channel is built as a polyline with *irregular* node spacing: real
    // strikes step at varying heights and jump sideways unpredictably, while an
    // evenly divided sine produces the sawtooth that looked like a graph line.
    let seg = 44;
    let mut hsh = (phase * 91.0).fract();
    let mut px = bx;
    let mut py = y0;
    let mut nodes: Vec<(f32, f32)> = Vec::with_capacity(seg + 1);
    nodes.push((bx, y0));
    for i in 1..=seg {
        let t = i as f32 / seg as f32;
        hsh = (hsh * 1.618_034 + 0.31).fract();
        let dy = (ey - y0) / seg as f32 * (0.45 + 1.15 * hsh);
        hsh = (hsh * 1.618_034 + 0.31).fract();
        // Lateral amplitude is largest near the cloud exit and tightens toward
        // the ground, which is how a real channel behaves.
        let amp = w * 0.019 * (0.30 + 0.95 * (1.0 - t).powf(0.55));
        // No segment may travel sideways further than it falls: with the raw
        // amplitude a short step near the cloud jumps 40 px at a 5 px descent
        // and reads as a horizontal dash instead of a jag.
        let mut dx = (hsh - 0.5) * 2.0 * amp;
        dx = dx.clamp(-dy * 1.35, dy * 1.35);
        px = (px + dx).clamp(bx - w * 0.085, bx + w * 0.085);
        py = (py + dy).min(ey);
        nodes.push((px, py));
    }

    // Core: three passes so the channel has a bright heart and a soft edge
    // instead of one 1 px hairline.
    for i in 1..nodes.len() {
        let (x0, y0n) = nodes[i - 1];
        let (x1, y1n) = nodes[i];
        let t = i as f32 / seg as f32;
        let taper = (2.1 - t * 1.5).max(0.5) * (t * 14.0).min(1.0);
        let steps = ((y1n - y0n).abs() as i32 + 1).max(1);
        for s in 0..steps {
            let q = s as f32 / steps as f32;
            let cx = x0 + (x1 - x0) * q;
            let cy = y0n + (y1n - y0n) * q;
            put(bits, bw, bh, cx as i32, cy as i32, 255, 255, 255, (252.0 * taper).min(255.0) as u8);
            if t < 0.55 {
                // Thicker near the cloud; the tip is a single-pixel thread.
                put(bits, bw, bh, cx as i32 + 1, cy as i32, 236, 242, 255, (186.0 * taper).min(255.0) as u8);
            }
            put(bits, bw, bh, cx as i32 - 1, cy as i32, 232, 240, 255, (132.0 * taper).min(255.0) as u8);
            put(bits, bw, bh, cx as i32, cy as i32 - 1, 224, 234, 255, (96.0 * taper).min(255.0) as u8);
        }
        // Local bloom where the channel bends: light pools at the kinks.
        if i % 5 == 0 {
            soft_blob_add(
                bits,
                bw,
                bh,
                x1,
                y1n,
                w * 0.035,
                h * 0.045,
                200,
                218,
                255,
                (48.0 * taper) as u8,
            );
        }
    }

    // Forks: two or three short side channels that leave the main one at a
    // shallow angle and die out quickly.
    // Forks. A real strike rarely has one clean channel: it carries four or five
    // side leaders that leave the trunk at 20–45°, the longest ones near the
    // cloud, each dying out within a few percent of the screen height. The
    // angles are what make it read as lightning rather than as a bent wire, so
    // they are wider here than the near-vertical stubs the last pass had.
    for (k, at, len, lean) in [
        (0.36f32, 8usize, 0.15f32, -1.0f32),
        (0.44, 10, 0.11, 1.0),
        (0.58, 17, 0.13, -1.0),
        (0.72, 24, 0.08, 1.0),
        (0.84, 32, 0.06, -1.0),
    ] {
        let idx = (at + (phase * 7.0) as usize).min(nodes.len() - 1);
        let (fx, fy) = nodes[idx];
        let hb = ((phase * 137.0 + k * 53.0).sin() * 0.5 + 0.5) * 100.0;
        let bl = (h * len * (0.75 + 0.5 * hb.fract())) as i32;
        let mut cx = fx;
        let mut cy = fy;
        // Slope out of the trunk: 20–38° off vertical.
        let slope = lean * (0.34 + 0.28 * hb.fract());
        let mut vx = slope;
        let vy = 1.0;
        for j in 0..bl {
            let q = j as f32 / bl as f32;
            // A side leader is not straight, but it must keep falling faster
            // than it drifts sideways — an unbounded wobble turns it into a
            // horizontal streak across the cloud, which is not a fork at all.
            vx += ((phase * 33.0 + j as f32 * 1.35).sin()) * 0.26 + (slope - vx) * 0.22;
            vx = vx.clamp(-0.85, 0.85);
            cx += vx;
            cy += vy;
            let aa = (178.0 * (1.0 - q).powf(0.75)) as u8;
            put(bits, bw, bh, cx as i32, cy as i32, 246, 250, 255, aa);
            put(bits, bw, bh, cx as i32 - 1, cy as i32, 226, 236, 255, (aa / 3) as u8);
            if j % 4 == 0 && q < 0.6 {
                soft_blob_add(
                    bits,
                    bw,
                    bh,
                    cx,
                    cy,
                    w * 0.010,
                    h * 0.012,
                    198,
                    214,
                    255,
                    (26.0 * (1.0 - q)) as u8,
                );
            }
        }
    }
}


/// Value noise on an integer lattice, horizontally periodic (`px` cells wrap).
/// Cheap, deterministic, and tileable — the cloud deck needs a texture it can
/// scroll forever without a visible seam.
fn hash01(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_f491);
    h ^= h >> 13;
    (h as f32) / (u32::MAX as f32)
}

fn vnoise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let ix = x.floor();
    let iy = y.floor();
    let fx = x - ix;
    let fy = y - iy;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let x0 = (ix as i32).rem_euclid(period.max(1));
    let x1 = (x0 + 1).rem_euclid(period.max(1));
    let y0 = iy as i32;
    let y1 = y0 + 1;
    let a = hash01(x0, y0, seed);
    let b = hash01(x1, y0, seed);
    let c = hash01(x0, y1, seed);
    let d = hash01(x1, y1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

fn fbm(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.55;
    let mut freq = 1.0;
    let mut per = period;
    let mut norm = 0.0;
    for o in 0..4 {
        sum += vnoise(x * freq, y * freq, per, seed + o as u32 * 977) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
        per = (per * 2).max(2);
    }
    (sum / norm).clamp(0.0, 1.0)
}

/// Prebuild one cloud texture: a density field turned into colour + alpha, with
/// the underside darkened and the crest lit from the local vertical gradient.
/// Stored as straight BGRA so the per-frame pass is a plain blend.
fn build_cloud_tex(bw: usize, bh: usize, dark: bool, seed: u32) -> Vec<u8> {
    let th = ((bh as f32) * 0.62) as usize;
    let tw = bw.max(8);
    let mut tex = vec![0u8; tw * th * 4];
    let (base, shade, light) = if dark {
        ((98u8, 106u8, 126u8), (26u8, 30u8, 42u8), (172u8, 182u8, 208u8))
    } else {
        ((190u8, 198u8, 214u8), (128u8, 138u8, 160u8), (240u8, 245u8, 254u8))
    };
    let ly = 64.0f32; // and down — close enough to round to read as lumps
    let mut dens = vec![0.0f32; tw * th];
    for y in 0..th {
        let fy = y as f32;
        for x in 0..tw {
            // Normalize x to the texture width so the noise lattice wraps at
            // x=0 / x=tw: otherwise the texture's two edges do not match and the
            // horizontal wrap in blend_cloud_layer draws a vertical seam that
            // drifts across the sky.
            let ux = x as f32 / tw as f32;
            let n = fbm(ux * 8.0, fy / ly, 8, seed);
            // Roll the field into puffy masses instead of fog. A threshold that
            // leaves real gaps is what gives the deck a silhouette; clamping
            // everything to solid turns it into a smoke gradient.
            let mut d = ((n - 0.46) * 2.6).clamp(0.0, 1.0).powf(0.85);
            // Mid-frequency detail: the small scallops along a cloud's edge.
            // Also wrapped over the texture width (24 cells across).
            let fine = vnoise(ux * 24.0, fy / 22.0, 24, seed + 3);
            d = (d * (0.78 + 0.42 * fine)).clamp(0.0, 1.0);
            // Vertical envelope: a solid deck at the top that dissolves by ~60%
            // of the screen. A hard cut-off would read as a texture edge.
            let rel = 1.0 - (fy / th as f32);
            let env = (rel * 2.3).clamp(0.0, 1.0).powf(0.55);
            dens[y * tw + x] = d * env;
        }
    }
    for y in 0..th {
        for x in 0..tw {
            let d = dens[y * tw + x];
            let a = d * 210.0;
            // Local vertical gradient: where density grows downward the pixel
            // is the belly of the cloud (dark), where it thins upward it is the
            // crest (lit). This is what turns a flat mask into a cloud with
            // volume, without any per-particle work at runtime.
            let yb = (y + 10).min(th - 1);
            let ya = y.saturating_sub(10);
            let xr = (x + 10) % tw;
            let xl = (x + tw - 10) % tw;
            // Hillshade with the light coming from the upper left: steep where
            // density climbs downward (a lit top face) and where it climbs to
            // the right (a lit side), flat where the mass is solid.
            let slope = (dens[yb * tw + x] - dens[ya * tw + x]) * 2.4
                + (dens[y * tw + xr] - dens[y * tw + xl]) * 1.2;
            let k = slope.clamp(-1.4, 1.4);
            let (r, g, b) = if k > 0.0 {
                let q = (k * 0.75) * (0.30 + 0.70 * d);
                (
                    (base.0 as f32 * (1.0 - q) + shade.0 as f32 * q) as u8,
                    (base.1 as f32 * (1.0 - q) + shade.1 as f32 * q) as u8,
                    (base.2 as f32 * (1.0 - q) + shade.2 as f32 * q) as u8,
                )
            } else {
                let q = (-k * 0.75).min(1.0);
                (
                    (base.0 as f32 * (1.0 - q) + light.0 as f32 * q) as u8,
                    (base.1 as f32 * (1.0 - q) + light.1 as f32 * q) as u8,
                    (base.2 as f32 * (1.0 - q) + light.2 as f32 * q) as u8,
                )
            };
            let o = (y * tw + x) * 4;
            tex[o] = b;
            tex[o + 1] = g;
            tex[o + 2] = r;
            tex[o + 3] = a.min(242.0) as u8;
        }
    }
    tex
}

/// Blend one horizontally-wrapping texture layer into the frame buffer.
///
/// This is the hot spot of every cloudy preset (rain, thunder, fog …): two
/// textures over the top 62 % of the buffer *per frame*. The source column used
/// to be `(x - off).rem_euclid(tw)` — a division per pixel — and the composite
/// three `/255`s made LLVM emit three multiply-shifts per pixel. Both are
/// measured in `bench_frame_loops`: the wrap is now a rolling counter (one add
/// and one compare, wrapping once per row) and `x / 255` stays in the integer
/// domain where the divisor is constant. Rewriting the blend in float, or
/// pre-resolving alpha into a per-row array, both measured *slower* here.
fn blend_cloud_layer(
    bits: *mut u8,
    bw: usize,
    bh: usize,
    tex: &[u8],
    tw: usize,
    th: usize,
    xoff: f32,
    gain: f32,
    alpha_scale: f32,
    mask: Option<&[u8]>,
) {
    if tw == 0 || th == 0 || bits.is_null() {
        return;
    }
    let rows = th.min(bh);
    let off = xoff.round() as isize;
    for y in 0..rows {
        let dst_row = y * bw * 4;
        let mrow = y * bw;
        let src_row = y * tw * 4;
        let mut sx = (-off).rem_euclid(tw as isize) as usize;
        for x in 0..bw {
            let cur = sx;
            sx += 1;
            if sx == tw {
                sx = 0;
            }
            if let Some(m) = mask {
                if m[mrow + x] != 0 {
                    continue;
                }
            }
            let si = src_row + cur * 4;
            let sa = tex[si + 3];
            if sa < 6 {
                continue;
            }
            let a = ((sa as f32) * gain * alpha_scale).clamp(0.0, 255.0) as u16;
            if a == 0 {
                continue;
            }
            let di = dst_row + x * 4;
            let inv = 255 - a;
            unsafe {
                let p = bits.add(di);
                *p = ((tex[si] as u16 * a + (*p) as u16 * inv) / 255) as u8;
                *p.add(1) = ((tex[si + 1] as u16 * a + (*p.add(1)) as u16 * inv) / 255) as u8;
                *p.add(2) = ((tex[si + 2] as u16 * a + (*p.add(2)) as u16 * inv) / 255) as u8;
            }
        }
    }
}

/// 乌云 / 云层: two parallax layers of a prebuilt noise texture, drifting with
/// the wind. This replaces the stacked-ellipse deck that read as bubble wrap.
#[allow(clippy::too_many_arguments)]
fn draw_cloud_deck(
    bits: *mut u8,
    bw: usize,
    bh: usize,
    w: f32,
    h: f32,
    tick: f32,
    tex_a: &[u8],
    tex_b: &[u8],
    dark: bool,
    intensity: f32,
    drift: f32,
    mask: Option<&[u8]>,
) {
    let a = intensity.clamp(0.35, 1.0);
    let tw = bw.max(8);
    let th = ((bh as f32) * 0.62) as usize;
    let dir = if drift < 0.0 { -1.0 } else { 1.0 };
    let speed = 6.0 + drift.abs() * 1.1;

    // Storm sky: a dark ceiling so the bolt has something to break out of.
    if dark {
        for k in 0..3 {
            soft_blob(
                bits,
                bw,
                bh,
                w * 0.5,
                h * (0.02 + 0.10 * k as f32),
                w * 0.78,
                h * 0.17,
                40,
                46,
                60,
                (54.0 * a) as u8,
            );
        }
    }

    // Back layer: slower, larger, dimmer — depth without a second system.
    let back = (tick * speed * 0.45 * dir).rem_euclid(tw as f32);
    blend_cloud_layer(bits, bw, bh, tex_b, tw, th, back, 0.55, 0.85 * a, mask);
    // Front layer: the one you actually read as 乌云.
    let front = (tick * speed * dir).rem_euclid(tw as f32);
    blend_cloud_layer(bits, bw, bh, tex_a, tw, th, front, 0.86, 1.0 * a, mask);
    let _ = (w, h);
}


/// Separable box blur (sliding window, O(1) per pixel) over the RGB channels of
/// an RGBA scratch buffer's first `rows` rows.
///
/// 横向从 buf 写到工作区，纵向再写回；滑窗减去的始终是未被覆盖的源像素。
fn blur_rgb(buf: &mut [u8], tmp: &mut [u8], bw: usize, rows: usize, radius: usize) {
    let r = radius.max(1);
    let win = (2 * r + 1) as u32;
    let src = &*buf;
    for y in 0..rows {
        let base = y * bw * 4;
        let mut acc = [0u32; 3];
        for k in 0..win {
            let xx = ((k as i32) - r as i32).clamp(0, bw as i32 - 1) as usize;
            let p = base + xx * 4;
            acc[0] += src[p] as u32;
            acc[1] += src[p + 1] as u32;
            acc[2] += src[p + 2] as u32;
        }
        for x in 0..bw {
            let p = base + x * 4;
            tmp[p] = (acc[0] / win) as u8;
            tmp[p + 1] = (acc[1] / win) as u8;
            tmp[p + 2] = (acc[2] / win) as u8;
            let add = ((x + r + 1) as i32).clamp(0, bw as i32 - 1) as usize;
            let sub = ((x as i32) - r as i32).clamp(0, bw as i32 - 1) as usize;
            let pa = base + add * 4;
            let ps = base + sub * 4;
            acc[0] = acc[0] + src[pa] as u32 - src[ps] as u32;
            acc[1] = acc[1] + src[pa + 1] as u32 - src[ps + 1] as u32;
            acc[2] = acc[2] + src[pa + 2] as u32 - src[ps + 2] as u32;
        }
    }
    let src = &*tmp;
    for x in 0..bw {
        let mut acc = [0u32; 3];
        for k in 0..win {
            let yy = ((k as i32) - r as i32).clamp(0, rows as i32 - 1) as usize;
            let p = (yy * bw + x) * 4;
            acc[0] += src[p] as u32;
            acc[1] += src[p + 1] as u32;
            acc[2] += src[p + 2] as u32;
        }
        for y in 0..rows {
            let p = (y * bw + x) * 4;
            buf[p] = (acc[0] / win) as u8;
            buf[p + 1] = (acc[1] / win) as u8;
            buf[p + 2] = (acc[2] / win) as u8;
            let add = ((y + r + 1) as i32).clamp(0, rows as i32 - 1) as usize;
            let sub = ((y as i32) - r as i32).clamp(0, rows as i32 - 1) as usize;
            let pa = (add * bw + x) * 4;
            let ps = (sub * bw + x) * 4;
            acc[0] = acc[0] + src[pa] as u32 - src[ps] as u32;
            acc[1] = acc[1] + src[pa + 1] as u32 - src[ps + 1] as u32;
            acc[2] = acc[2] + src[pa + 2] as u32 - src[ps + 2] as u32;
        }
    }
}

/// 极光: 虚无缥缈 means *no hard edge anywhere*. Three veils are drawn into a
/// quarter-resolution scratch buffer — soft vertical profile, slow wobble,
/// faint striations — then box-blurred twice and bilinearly upsampled additively.
/// Every crisp lip, every 1 px ray comb and every straight border the previous
/// version had disappears in the blur, which is exactly the point: the eye
/// should read coloured air, not a ribbon with a glow on it.
#[allow(clippy::too_many_arguments)]
/// Aurora palette. Real auroras are not one green: oxygen at the bottom edge
/// glows green (557 nm), nitrogen above it goes teal→blue, and the high fringes
/// carry the red/violet of oxygen at altitude — with the odd magenta bloom where
/// a proton arc mixes in. `t` runs 0 at the lower edge to 1 at the top of the
/// veil; `warm` biases a column toward the pink end.
fn aurora_color(t: f32, warm: f32) -> (f32, f32, f32) {
    const GREEN: (f32, f32, f32) = (86.0, 236.0, 168.0);
    const TEAL: (f32, f32, f32) = (62.0, 214.0, 208.0);
    const VIOLET: (f32, f32, f32) = (176.0, 138.0, 238.0);
    const MAGENTA: (f32, f32, f32) = (232.0, 122.0, 198.0);
    let t = t.clamp(0.0, 1.0);
    let mix = |a: (f32, f32, f32), b: (f32, f32, f32), k: f32| -> (f32, f32, f32) {
        let k = k.clamp(0.0, 1.0);
        (
            a.0 + (b.0 - a.0) * k,
            a.1 + (b.1 - a.1) * k,
            a.2 + (b.2 - a.2) * k,
        )
    };
    let base = if t < 0.38 {
        mix(GREEN, TEAL, t / 0.38)
    } else if t < 0.78 {
        mix(TEAL, VIOLET, (t - 0.38) / 0.40)
    } else {
        mix(VIOLET, MAGENTA, (t - 0.78) / 0.22)
    };
    // Warm columns: a pink undertone through the middle of the veil.
    let k = (warm * 0.80 * (1.0 - (t - 0.58).abs() * 1.4)).clamp(0.0, 1.0);
    mix(base, MAGENTA, k)
}

// d 以光幕厚度为单位，正值在幕内；下缘的短余辉从同一峰值衰减。
fn aurora_profile(d: f32) -> f32 {
    if d >= 0.0 {
        let q = 1.0 - d.min(1.0);
        q.powf(1.15) * (0.55 + 0.45 * q)
    } else {
        let q = (1.0 + d / 0.16).max(0.0);
        q * q * (0.35 + 0.65 * q.powi(4))
    }
}

#[cfg(test)]
mod aurora_tests {
    use super::{aurora_profile, blur_rgb};

    /// Frame-cost benchmark for the two loops that dominate the layer.
    /// `cargo test --release -p nextdesktop --lib bench_frame_loops -- --ignored --nocapture`
    ///
    /// The old forms are reproduced side by side so the numbers are a real
    /// before/after on this machine, not a guess: the per-pixel `x*sw/dw` +
    /// four-byte copy scale, and the per-pixel `rem_euclid` + three `/255`
    /// cloud blend.
    #[test]
    #[ignore]
    fn bench_frame_loops() {
        use super::{blend_cloud_layer, scale_nearest};
        use std::time::Instant;
        let (sw, sh, dw, dh) = (960usize, 540usize, 2560usize, 1440usize);
        let src = vec![7u8; sw * sh * 4];
        let mut dst = vec![0u8; dw * dh * 4];
        let n = 12;

        let t = Instant::now();
        for _ in 0..n {
            scale_nearest(src.as_ptr(), sw, sh, dst.as_mut_ptr(), dw, dh);
        }
        let new_scale = t.elapsed().as_secs_f64() * 1000.0 / n as f64;

        // Old scale: index math and byte copies per pixel.
        let t = Instant::now();
        for _ in 0..n {
            unsafe {
                for y in 0..dh {
                    let sy = y * sh / dh;
                    for x in 0..dw {
                        let sx = x * sw / dw;
                        let sp = (sy * sw + sx) * 4;
                        let dp = (y * dw + x) * 4;
                        for c in 0..4 {
                            *dst.as_mut_ptr().add(dp + c) = *src.as_ptr().add(sp + c);
                        }
                    }
                }
            }
        }
        let old_scale = t.elapsed().as_secs_f64() * 1000.0 / n as f64;

        // Cloud blend, one layer of the deck (960 × 334).
        let bw = sw;
        let th = (sh as f32 * 0.62) as usize;
        let tex = vec![200u8; bw * sh * 4];
        let t = Instant::now();
        for _ in 0..n {
            blend_cloud_layer(
                dst.as_mut_ptr(),
                bw,
                sh,
                &tex,
                bw,
                th,
                37.0,
                0.86,
                0.9,
                None,
            );
        }
        let new_cloud = t.elapsed().as_secs_f64() * 1000.0 / n as f64;

        let t = Instant::now();
        for _ in 0..n {
            let off = 37isize;
            for y in 0..th {
                let dst_row = y * bw * 4;
                let src_row = y * bw * 4;
                for x in 0..bw {
                    let sx = (x as isize - off).rem_euclid(bw as isize) as usize;
                    let si = src_row + sx * 4;
                    let sa = tex[si + 3] as u16;
                    let a = ((sa as f32) * 0.86 * 0.9).clamp(0.0, 255.0) as u16;
                    if a == 0 {
                        continue;
                    }
                    let di = dst_row + x * 4;
                    let inv = 255 - a;
                    unsafe {
                        for c in 0..3 {
                            let d = *dst.as_ptr().add(di + c) as u16;
                            *dst.as_mut_ptr().add(di + c) =
                                ((tex[si + c] as u16 * a + d * inv) / 255) as u8;
                        }
                    }
                }
            }
        }
        let old_cloud = t.elapsed().as_secs_f64() * 1000.0 / n as f64;

        println!("scale  old {old_scale:.2} ms -> new {new_scale:.2} ms");
        println!("cloud  old {old_cloud:.2} ms -> new {new_cloud:.2} ms");
    }

    #[test]
    fn only_a_tiled_desktop_counts_as_covered() {
        use super::{rects_cover, R};
        let r = |l: i32, t: i32, rr: i32, b: i32| R {
            left: l,
            top: t,
            right: rr,
            bottom: b,
            hwnd: 1,
            top_segs: Vec::new(),
            bot_segs: Vec::new(),
        };
        // Layer at (0,0) 2560x1440, taskbar showing (work area ends at 1408).
        let (ox, oy, w, h) = (0, 0, 2560, 1440);
        // A maximized browser with Chromium's invisible borders: it reaches the
        // work-area floor and the bar owns everything below it.
        assert!(rects_cover(&[r(-8, -8, 2568, 1416)], ox, oy, w, h, 1408));
        // Two windows side by side, tiled to the work-area floor.
        assert!(rects_cover(
            &[r(0, 0, 1280, 1408), r(1280, 0, 2560, 1408)],
            ox,
            oy,
            w,
            h,
            1408
        ));
        // With the bar hidden the layer is visible down to 1440, so the same
        // two windows leave a real 32px strip showing: keep drawing.
        assert!(!rects_cover(
            &[r(0, 0, 1280, 1408), r(1280, 0, 2560, 1408)],
            ox,
            oy,
            w,
            h,
            1440
        ));
        // A single window covering the middle changes nothing.
        assert!(!rects_cover(&[r(400, 300, 2000, 900)], ox, oy, w, h, 1408));
        // Overlapping tiles still add up, and a layer offset off the origin is
        // handled by clipping.
        assert!(rects_cover(
            &[r(100, 0, 1600, 1440), r(1500, 0, 2700, 1440)],
            100,
            0,
            2560,
            1440,
            1408
        ));
        // No windows at all: nothing is covered.
        assert!(!rects_cover(&[], ox, oy, w, h, 1408));
    }

    #[test]
    fn blur_matches_clamped_box_and_preserves_alpha() {
        for (w, h) in [(1usize, 1usize), (1, 5), (7, 1), (7, 5)] {
            let mut frame: Vec<u8> = (0..w * h * 4).map(|i| (i * 73) as u8).collect();
            let mut expected = frame.clone();
            let mut tmp = vec![0xd7; frame.len()];
            for r in [3usize, 2] {
                for horizontal in [true, false] {
                    let src = expected.clone();
                    for y in 0..h {
                        for x in 0..w {
                            for c in 0..3 {
                                let mut sum = 0usize;
                                for k in 0..=2 * r {
                                    let shift = |v: usize, n| (v + k).saturating_sub(r).min(n - 1);
                                    let (sx, sy) = if horizontal {
                                        (shift(x, w), y)
                                    } else {
                                        (x, shift(y, h))
                                    };
                                    sum += src[(sy * w + sx) * 4 + c] as usize;
                                }
                                expected[(y * w + x) * 4 + c] = (sum / (2 * r + 1)) as u8;
                            }
                        }
                    }
                }
                blur_rgb(&mut frame, &mut tmp, w, h, r);
                assert_eq!(frame, expected);
            }
        }
    }

    #[test]
    fn moving_edge_has_no_brightness_step() {
        let peak = aurora_profile(0.0);
        assert_eq!(peak, 1.0);
        for d in [-0.00001, 0.00001] {
            assert!((aurora_profile(d) - peak).abs() < 0.001);
        }
        assert_eq!(aurora_profile(-0.16), 0.0);
        assert_eq!(aurora_profile(1.0), 0.0);
        assert!(aurora_profile(-0.08) < aurora_profile(-0.04));
    }
}

fn draw_aurora(
    bits: *mut u8,
    bw: usize,
    bh: usize,
    w: f32,
    h: f32,
    tick: f32,
    intensity: f32,
    mask: Option<&[u8]>,
    scratch: &mut Vec<u8>,
) {
    let inten = intensity.clamp(0.4, 1.0);
    let aw = (bw / 2).max(96);
    let sky = ((bh as f32) * 0.62) as usize;
    let ah = (sky / 2).max(48);
    let need = aw * ah * 4;
    if scratch.len() < 2 * need {
        scratch.resize(2 * need, 0);
    }
    let (scratch, blur_tmp) = scratch[..2 * need].split_at_mut(need);
    scratch.fill(0);
    let awn = aw as f32;
    let ahn = ah as f32;

    // Normalised curtain parameters: fractions of the screen.
    let vbase = [0.44f32, 0.22];
    let vthick = [0.38f32, 0.28];
    let vgain = [300.0f32, 236.0];
    let vspeed = [0.14f32, -0.19];

    // Broad haze first: an aurora does not sit in an empty sky, it lights the
    // air around it. No edge, no rays — this is the "虚无" half of the look.
    for y in 0..ah {
        let fy = y as f32 / ahn;
        let env = (-((fy - 0.27).powi(2)) / (2.0 * 0.17 * 0.17)).exp();
        for x in 0..aw {
            let fx = x as f32 / awn;
            let hx = 0.55 + 0.45 * (0.5 + 0.5 * (fx * 2.4 + tick * 0.18).sin());
            let amt = 34.0 * env * hx * inten;
            if amt < 1.0 {
                continue;
            }
            let p = (y * aw + x) * 4;
            let k = (amt / 255.0).clamp(0.0, 1.0);
            let warm = fbm(fx * 4.0, fy * 2.0, 3, 131);
            let (r, g, b) = aurora_color(0.18 + 0.42 * fy, warm);
            scratch[p] = (scratch[p] as f32 + b * k).min(255.0) as u8;
            scratch[p + 1] = (scratch[p + 1] as f32 + g * k).min(255.0) as u8;
            scratch[p + 2] = (scratch[p + 2] as f32 + r * k).min(255.0) as u8;
            scratch[p + 3] = 255;
        }
    }

    for band in 0..2 {
        let bi = band as f32;
        let base = vbase[band];
        let thick = vthick[band];
        let gain = vgain[band] * inten;
        for x in 0..aw {
            let fx = x as f32 / awn; // 0..1 across the sky
            // Lower edge: three slow waves of different periods, drifting at
            // its own speed so the veils never move as one sheet.
            let edge = base
                + 0.030 * (fx * 6.0 + tick * vspeed[band] * 3.0 + bi * 2.1).sin()
                + 0.014 * (fx * 15.0 - tick * vspeed[band] * 5.0 + bi).sin();
            // Striations. Narrow amplitude on purpose: a strong periodic one
            // turns the curtain into a row of scallops once it is blurred. This
            // only *hints* at rays — the wide bunching term does the rest.
            let fine = 0.5 + 0.5 * (fx * 12.0 + tick * 0.9 + bi * 7.0).sin();
            let bunch = 0.5 + 0.5 * (fx * 3.4 - tick * 0.22 + bi * 1.9).sin();
            let ray = (0.52 + 0.48 * fine) * (0.55 + 0.45 * bunch);
            let th = thick * (0.86 + 0.14 * (fx * 3.2 + tick * 0.09).sin());
            // Vertical profile: no lip at all, just a soft swell that fades
            // upward, plus a short spill below the edge so the wipe is not a
            // straight cut.
            let top = ((edge - th) * ahn) as i32;
            let bot = ((edge + th * 0.16) * ahn).ceil() as i32;
            for yi in top.max(0)..bot.min(ah as i32) {
                let fy = yi as f32 / ahn;
                let d = (edge - fy) / th;
                let a = gain * aurora_profile(d) * ray;
                // Organic modulation: a soft noise in both axes turns a
                // machine-perfect band into patchy light. This is the part that
                // makes it read as aurora instead of as a green gradient.
                let nz = fbm(x as f32 / 17.0, yi as f32 / 31.0, 6, 5);
                let a = a * (0.42 + 0.72 * nz);
                if a < 1.0 {
                    continue;
                }
                // Green body, a little teal at the root, violet only at the
                // very top of the tallest veil.
                let t = d.clamp(0.0, 1.0);
                // The upper veil sits higher in the palette, so the two bands
                // read as two altitudes of the same aurora, not two copies.
                let tt = (t + bi * 0.40).clamp(0.0, 1.0);
                let warm = fbm(x as f32 / 90.0, yi as f32 / 55.0 + tick * 0.08, 4, 77);
                let (rr, gg, bb) = aurora_color(tt, warm);
                let p = (yi as usize * aw + x) * 4;
                let k = (a / 255.0).clamp(0.0, 1.0);
                scratch[p] = (scratch[p] as f32 + bb * k).min(255.0) as u8;
                scratch[p + 1] = (scratch[p + 1] as f32 + gg * k).min(255.0) as u8;
                scratch[p + 2] = (scratch[p + 2] as f32 + rr * k).min(255.0) as u8;
                scratch[p + 3] = 255;
            }
        }
    }

    // Two blur passes: first a wide one to kill every structure, then a narrow
    // one to smooth the box's own stair steps.
    blur_rgb(scratch, blur_tmp, aw, ah, 3);
    blur_rgb(scratch, blur_tmp, aw, ah, 2);

    // Upsample additively. Bilinear, because nearest on a 4× step still shows
    // the 4-pixel grid on a smooth gradient.
    let rows = (ah * 2).min(bh);
    let ysc = ah as f32 / bh as f32;
    let xsc = aw as f32 / bw as f32;
    for y in 0..rows {
        let sy = (y as f32 * ysc).min(ah as f32 - 1.001).max(0.0);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(ah - 1);
        let ty = sy - y0 as f32;
        let mrow = y * bw;
        for x in 0..bw {
            if let Some(m) = mask {
                if m[mrow + x] != 0 {
                    continue;
                }
            }
            let sxv = (x as f32 * xsc).min(aw as f32 - 1.001).max(0.0);
            let x0 = sxv.floor() as usize;
            let x1 = (x0 + 1).min(aw - 1);
            let tx = sxv - x0 as f32;
            let p00 = (y0 * aw + x0) * 4;
            let p01 = (y0 * aw + x1) * 4;
            let p10 = (y1 * aw + x0) * 4;
            let p11 = (y1 * aw + x1) * 4;
            let lerp = |a: u8, b: u8, c: u8, d: u8| -> f32 {
                let t0 = a as f32 + (b as f32 - a as f32) * tx;
                let t1 = c as f32 + (d as f32 - c as f32) * tx;
                t0 + (t1 - t0) * ty
            };
            let bb = lerp(scratch[p00], scratch[p01], scratch[p10], scratch[p11]);
            let gg = lerp(
                scratch[p00 + 1],
                scratch[p01 + 1],
                scratch[p10 + 1],
                scratch[p11 + 1],
            );
            let rr = lerp(
                scratch[p00 + 2],
                scratch[p01 + 2],
                scratch[p10 + 2],
                scratch[p11 + 2],
            );
            let lum = rr.max(gg).max(bb);
            if lum < 2.0 {
                continue;
            }
            let di = mrow * 4 + x * 4;
            unsafe {
                *bits.add(di) = (*bits.add(di) as f32 + bb * 0.85).min(255.0) as u8;
                *bits.add(di + 1) = (*bits.add(di + 1) as f32 + gg * 0.85).min(255.0) as u8;
                *bits.add(di + 2) = (*bits.add(di + 2) as f32 + rr * 0.85).min(255.0) as u8;
                *bits.add(di + 3) =
                    (*bits.add(di + 3) as f32 + lum * 1.15).min(255.0) as u8;
            }
        }
    }
    let _ = (w, h);
}



/// 霜冻: composite the prebuilt glass slab. The asset is BGRA (colour + alpha)
/// rather than a bare mask, because a frosted pane is not white paint: it blurs
/// what is behind it and washes it toward milky white.
fn draw_frost(bits: *mut u8, bw: usize, bh: usize, layer: &[u8], intensity: f32) {
    let scale = (0.34 + 0.66 * intensity).clamp(0.0, 1.0);
    let len = (bw * bh).min(layer.len() / 4);
    for i in 0..len {
        let a = layer[i * 4 + 3] as f32 * scale;
        if a < 1.5 {
            continue;
        }
        let x = (i % bw) as i32;
        let y = (i / bw) as i32;
        put(
            bits,
            bw,
            bh,
            x,
            y,
            layer[i * 4],
            layer[i * 4 + 1],
            layer[i * 4 + 2],
            a.min(255.0) as u8,
        );
    }
}
/// Minimal registry read: the wallpaper path Explorer itself uses.
fn wallpaper_from_registry() -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(hkey: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            name: *const u16,
            res: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    let sub = wide("Control Panel\\Desktop");
    let mut hk: isize = 0;
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, 1, &mut hk) } != 0 || hk == 0 {
        return None;
    }
    let name = wide("WallPaper");
    let mut buf = [0u8; 1024];
    let mut len = buf.len() as u32;
    let mut ty = 0u32;
    let ok = unsafe {
        RegQueryValueExW(
            hk,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    unsafe { RegCloseKey(hk) };
    if ok != 0 || len < 4 {
        return None;
    }
    let bytes: Vec<u16> = buf[..len as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let s = String::from_utf16_lossy(&bytes);
    if s.trim().is_empty() || !std::path::Path::new(&s).exists() {
        None
    } else {
        Some(s)
    }
}

/// A separable box blur over BGRA, in place. Two passes of a box are
/// indistinguishable from a gaussian at the radii used here, and it costs two
/// linear passes instead of a kernel.
fn blur_bgra(buf: &mut [u8], w: usize, h: usize, radius: usize, passes: u8) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; w * h * 4];
    for _ in 0..passes {
        // horizontal
        for y in 0..h {
            let row = y * w;
            let mut acc = [0f32; 4];
            let mut n = 0f32;
            // seed the window
            for x in 0..radius.min(w) {
                for c in 0..4 {
                    acc[c] += buf[(row + x) * 4 + c] as f32;
                }
                n += 1.0;
            }
            for x in 0..w {
                if x + radius < w {
                    for c in 0..4 {
                        acc[c] += buf[(row + x + radius) * 4 + c] as f32;
                    }
                    n += 1.0;
                }
                let out = (row + x) * 4;
                for c in 0..4 {
                    tmp[out + c] = (acc[c] / n).round() as u8;
                }
                if x >= radius && x - radius < w {
                    for c in 0..4 {
                        acc[c] -= buf[(row + x - radius) * 4 + c] as f32;
                    }
                    n -= 1.0;
                }
                if n < 1.0 {
                    n = 1.0;
                }
            }
        }
        // vertical
        for x in 0..w {
            let mut acc = [0f32; 4];
            let mut n = 0f32;
            for y in 0..radius.min(h) {
                for c in 0..4 {
                    acc[c] += tmp[(y * w + x) * 4 + c] as f32;
                }
                n += 1.0;
            }
            for y in 0..h {
                if y + radius < h {
                    for c in 0..4 {
                        acc[c] += tmp[((y + radius) * w + x) * 4 + c] as f32;
                    }
                    n += 1.0;
                }
                let out = (y * w + x) * 4;
                for c in 0..4 {
                    buf[out + c] = (acc[c] / n).round() as u8;
                }
                if y >= radius && y - radius < h {
                    for c in 0..4 {
                        acc[c] -= tmp[((y - radius) * w + x) * 4 + c] as f32;
                    }
                    n -= 1.0;
                }
                if n < 1.0 {
                    n = 1.0;
                }
            }
        }
    }
}

/// The desktop wallpaper at buffer resolution, already blurred — the thing
/// actually *behind* the frosted pane. `None` when no wallpaper is readable,
/// in which case the frost falls back to a flat cool grey.
fn frosted_backdrop(bw: usize, bh: usize) -> Option<Vec<u8>> {
    let path = wallpaper_from_registry()?;
    eprintln!("frost backdrop: {path}");
    let img = image::open(path).ok()?;
    let rgba = img.to_rgba8();
    let (sw, sh) = (rgba.width().max(1), rgba.height().max(1));
    // Fill: cover the desktop, keep the aspect, crop the overflow.
    let scale = (bw as f32 / sw as f32).max(bh as f32 / sh as f32);
    let dw = (sw as f32 * scale).round().max(1.0) as u32;
    let dh = (sh as f32 * scale).round().max(1.0) as u32;
    let fitted = image::imageops::resize(&rgba, dw, dh, image::imageops::FilterType::Triangle);
    let ox = ((dw as i32 - bw as i32) / 2).max(0) as u32;
    let oy = ((dh as i32 - bh as i32) / 2).max(0) as u32;
    let mut buf = vec![255u8; bw * bh * 4];
    for y in 0..bh {
        for x in 0..bw {
            let sx = (x as u32 + ox).min(dw - 1);
            let sy = (y as u32 + oy).min(dh - 1);
            let p = fitted.get_pixel(sx, sy);
            let o = (y * bw + x) * 4;
            buf[o] = p[2];
            buf[o + 1] = p[1];
            buf[o + 2] = p[0];
            buf[o + 3] = 255;
        }
    }
    blur_bgra(&mut buf, bw, bh, (bw / 90).max(6), 2);
    Some(buf)
}

/// 霜冻: 毛玻璃 + 雪花分形.
///
/// The previous passes painted a white alpha mask over the desktop: the
/// desktop showed through a crystal pattern, but there was no *glass* — no
/// blur, no milky body, and no fractal flake you could point at. Frosted
/// glass is a surface that scatters light, so this asset now carries colour
/// as well as alpha: the wallpaper behind the pane, blurred and washed toward
/// white, with real hexagonal snow-flake fractals drawn on top of it.
///
/// Layers, in order: blurred backdrop → milky wash whose thickness varies
/// slowly across the pane → crystal filament network (ridged noise) → ~14
/// fractal flakes, biggest near the frame → sparkle grains.
fn build_frost(bw: usize, bh: usize) -> Vec<u8> {
    let backdrop = frosted_backdrop(bw, bh);
    let mut layer = vec![0u8; bw * bh * 4];

    // 1. The pane, not the crystals. Frost happens ON glass, and most of what
    // the eye reads is the glass: the blurred desktop behind it, a milky veil of
    // uneven thickness, and sunlight smeared through the ice. Everything after
    // this step is a faint deposit on top of that — condensation, not decals.
    for y in 0..bh {
        let fy = y as f32;
        for x in 0..bw {
            let fx = x as f32;
            let big = fbm(fx / 210.0, fy / 170.0, 4, 11);
            let mid = fbm(fx / 64.0, fy / 52.0, 12, 23);
            let v = (big * 0.70 + mid * 0.30 - 0.5) * 2.0; // -1..1
            let dx = fx.min(bw as f32 - fx);
            let dy = fy.min(bh as f32 - fy);
            // Frost is always heaviest where the pane meets the frame: the cold
            // air deposits at the edges first, the middle stays thin.
            let edge = (-(dx.min(dy)) / 110.0).exp();
            let cov = (0.50 + 0.20 * v + 0.26 * edge).clamp(0.30, 0.90);
            let grain = vnoise(fx / 1.45, fy / 1.30, 700, 3);
            // Sunlight: a wide diagonal wash from the upper left, so the ice
            // glows warm instead of reading as grey plastic.
            let sx = fx / bw as f32;
            let sy = fy / bh as f32;
            let sun = (-(((sx - 0.20) * 1.45).powi(2) + ((sy - 0.12) * 1.80).powi(2))).exp();
            let milk = (0.40 + 0.13 * v + 0.10 * grain + 0.10 * cov).clamp(0.22, 0.74);
            let i = y * bw + x;
            let o = i * 4;
            let base = match backdrop.as_ref() {
                Some(b) => (b[o], b[o + 1], b[o + 2]),
                None => (54, 62, 76),
            };
            let blend = |s: u8, w: f32, k: f32| -> f32 { (s as f32) * (1.0 - k) + w * k };
            let warm = 20.0 * sun * (0.30 + 0.70 * cov);
            layer[o] = (blend(base.2, 244.0 + 10.0 * sun, milk) + warm * 0.55).min(255.0) as u8;
            layer[o + 1] = (blend(base.1, 250.0 + 4.0 * sun, milk) + warm * 0.85).min(255.0) as u8;
            layer[o + 2] = (blend(base.0, 252.0 + 2.0 * sun, milk) + warm).min(255.0) as u8;
            let a = (cov * 255.0 * (0.86 + 0.16 * grain)).clamp(0.0, 238.0);
            layer[o + 3] = a as u8;
        }
    }

    // 2. Crystals as a faint deposit. They go into their own mask first, get
    // blurred, and are laid over the glass only afterwards: slow condensation
    // grows soft dendrites out of the haze, it never stamps crisp white stars.
    let mut crys = vec![0u8; bw * bh];

    fn cstamp(mask: &mut [u8], bw: usize, bh: usize, x: f32, y: f32, a: u8) {
        let xi = x.round() as i32;
        let yi = y.round() as i32;
        if xi < 0 || yi < 0 || xi as usize >= bw || yi as usize >= bh || a == 0 {
            return;
        }
        let i = yi as usize * bw + xi as usize;
        mask[i] = mask[i].saturating_add(a);
    }

    fn crib(
        mask: &mut [u8],
        bw: usize,
        bh: usize,
        x: f32,
        y: f32,
        ang: f32,
        len: f32,
        a: u8,
        depth: u8,
        dmax: u8,
    ) {
        let (sa, ca) = ang.sin_cos();
        let steps = (len * 2.0) as i32;
        if steps <= 0 {
            return;
        }
        let cad = (steps / 3).max(2);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let px = x + ca * len * t;
            let py = y + sa * len * t;
            // Ribs dissolve along their length: a crystal tip is the last thing
            // to condense, so it is the faintest part.
            let fade = (a as f32 * (1.0 - 0.42 * t)) as u8;
            cstamp(mask, bw, bh, px, py, fade);
            if depth < dmax && i % cad == 0 && t < 0.85 {
                let sub = len * (0.30 - 0.05 * depth as f32);
                for side in [-1.0f32, 1.0] {
                    crib(
                        mask,
                        bw,
                        bh,
                        px,
                        py,
                        ang + side * std::f32::consts::FRAC_PI_3,
                        sub,
                        (fade as f32 * 0.68) as u8,
                        depth + 1,
                        dmax,
                    );
                }
            }
        }
    }

    fn cflake(
        mask: &mut [u8],
        bw: usize,
        bh: usize,
        cx: f32,
        cy: f32,
        r: f32,
        rot: f32,
        alpha: u8,
        dmax: u8,
    ) {
        for arm in 0..6 {
            let base = rot + arm as f32 * std::f32::consts::FRAC_PI_3;
            crib(mask, bw, bh, cx, cy, base, r, alpha, 0, dmax);
        }
        cstamp(mask, bw, bh, cx, cy, alpha);
    }

    // Soft box blur on the mask, separable, so the crystals feather into the
    // glass instead of sitting on it with a hard edge.
    fn blur_mask(buf: &mut Vec<u8>, w: usize, h: usize, r: usize) {
        if r == 0 || w < 2 || h < 2 {
            return;
        }
        let mut tmp = vec![0u8; w * h];
        let d = (2 * r + 1) as u32;
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0u32;
                let mut n = 0u32;
                let x0 = x.saturating_sub(r);
                let x1 = (x + r).min(w - 1);
                for xx in x0..=x1 {
                    sum += buf[y * w + xx] as u32;
                    n += 1;
                }
                tmp[y * w + x] = (sum / n) as u8;
                let _ = d;
            }
        }
        for x in 0..w {
            for y in 0..h {
                let mut sum = 0u32;
                let mut n = 0u32;
                let y0 = y.saturating_sub(r);
                let y1 = (y + r).min(h - 1);
                for yy in y0..=y1 {
                    sum += tmp[yy * w + x] as u32;
                    n += 1;
                }
                buf[y * w + x] = (sum / n) as u8;
            }
        }
    }

    // Placement. Small crystals are the norm; only two are allowed to grow
    // large enough to be recognised at a glance, and even they are pale.
    let count = 16;
    let mut placed: Vec<(f32, f32, f32)> = Vec::new();
    for i in 0..count {
        let r = if i < 2 {
            bw as f32 * (0.024 + 0.008 * rand())
        } else if i < 5 {
            bw as f32 * (0.014 + 0.007 * rand())
        } else {
            bw as f32 * (0.008 + 0.008 * rand())
        };
        let mut spot = (0.0f32, 0.0f32);
        for _ in 0..12 {
            let x = if i % 2 == 0 {
                bw as f32 * (0.02 + 0.30 * rand())
            } else {
                bw as f32 * (0.68 + 0.30 * rand())
            };
            let y = bh as f32 * (0.05 + 0.90 * rand());
            let clear = placed
                .iter()
                .all(|(px, py, pr)| (px - x).hypot(py - y) > (pr + r) * 1.6);
            spot = (x, y);
            if clear {
                break;
            }
        }
        placed.push((spot.0, spot.1, r));
        let a = (74.0 + 34.0 * rand()) as u8;
        let dmax = if i < 2 { 2 } else { 1 };
        cflake(&mut crys, bw, bh, spot.0, spot.1, r, rand() * 1.05, a, dmax);
    }
    // A couple in the middle so the pane is not a frame with a clear hole.
    for _ in 0..3 {
        let r = (bw as f32) * (0.006 + 0.006 * rand());
        cflake(
            &mut crys,
            bw,
            bh,
            bw as f32 * (0.30 + 0.40 * rand()),
            bh as f32 * (0.18 + 0.62 * rand()),
            r,
            rand() * 1.05,
            70,
            1,
        );
    }
    // Edge fans. Real window frost does not appear in the middle of the pane
    // first: it starts at the frame, where the glass is coldest, and creeps
    // inward as feathered fans. This is the structure that makes the surface
    // read as slowly condensed rather than dusted.
    let bwf = bw as f32;
    let bhf = bh as f32;
    for _ in 0..16 {
        let side = (rand() * 4.0) as i32;
        let t = 0.04 + 0.92 * rand();
        let (ox, oy, dir) = match side {
            0 => (0.0, bhf * t, 0.0),
            1 => (bwf, bhf * t, std::f32::consts::PI),
            2 => (bwf * t, 0.0, std::f32::consts::FRAC_PI_2),
            _ => (bwf * t, bhf, -std::f32::consts::FRAC_PI_2),
        };
        let len = bwf * (0.020 + 0.038 * rand());
        let spread = 0.34 + 0.22 * rand();
        let a = (58.0 + 26.0 * rand()) as u8;
        // A fan is a few arms fanning out of one point on the frame.
        for k in -2..=2 {
            crib(
                &mut crys,
                bw,
                bh,
                ox,
                oy,
                dir + k as f32 * spread * 0.5,
                len * (1.0 - 0.16 * (k as f32).abs()),
                a,
                0,
                1,
            );
        }
    }

    blur_mask(&mut crys, bw, bh, 2);
    blur_mask(&mut crys, bw, bh, 1);

    // 3. Lay the crystals into the glass: a gentle lift in brightness, a small
    // addition to opacity. This is the step that stops them looking pasted on.
    for i in 0..bw * bh {
        let c = crys[i] as f32 / 255.0;
        if c <= 0.004 {
            continue;
        }
        let o = i * 4;
        let k = (c * 0.42).min(0.42);
        for ch in 0..3 {
            let d = layer[o + ch] as f32;
            layer[o + ch] = (d + (255.0 - d) * k).min(255.0) as u8;
        }
        let a = layer[o + 3] as f32 + c * 72.0;
        layer[o + 3] = a.min(242.0) as u8;
    }

    // 4. Sparkle: a handful of grains that catch the light. Sparse, dim, one
    // pixel — a field of them turns the pane into glitter.
    for _ in 0..(bw * bh / 6000) {
        let x = (rand() * bw as f32) as usize;
        let y = (rand() * bh as f32) as usize;
        let o = (y * bw + x) * 4;
        for c in 0..3 {
            layer[o + c] = 255;
        }
        layer[o + 3] = 196;
    }

    layer
}
