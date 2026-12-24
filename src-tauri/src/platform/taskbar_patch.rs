//! Wallpaper patch behind a hidden taskbar.
//!
//! Why this exists: on this machine (Win11 24H2) the only way to make the
//! taskbar strip truly transparent is to give `Shell_TrayWnd` (and its
//! `DesktopWindowContentBridge` child) an empty window region — every
//! `SetWindowCompositionAttribute` state and the `LWA_COLORKEY` route leave
//! the acrylic pixels byte-identical. Emptying the region works, but nothing
//! is painted behind it: the desktop wallpaper does not extend under the
//! strip, so the result is a **black band**, not the wallpaper. Measured
//! directly: a plain window in the *normal* z-band, placed over the clipped
//! strip, is visible — so the band can be filled by us.
//!
//! So: clip the strip, and paint a layered window over it that shows the
//! wallpaper region exactly as Explorer would have drawn it. Sizing follows
//! the user's wallpaper style (`Fill` / `Fit` / `Stretch` / `Center` / `Tile`)
//! read from `HKCU\Control Panel\Desktop`, so the patch lines up with the
//! wallpaper above it and there is no seam.
//!
//! The patch is only shown while the desktop is actually exposed there: as
//! soon as a foreign window overlaps the strip we hide it, because then the
//! window's own pixels are the correct thing to see (the taskbar is clipped
//! and maximised windows run underneath it).

use std::ffi::c_void;
use std::sync::Mutex;

use crate::win32::{
    BlendFunction, Bmi, BmiHeader, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDC, Point, ReleaseDC, SelectObject, UpdateLayeredWindow,
};

type HWND = isize;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct R {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const HWND_TOP: HWND = 0;
const SW_SHOWNA: i32 = 8;
const SW_HIDE: i32 = 0;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOSIZE: u32 = 0x0001;
const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const GWL_EXSTYLE: i32 = -20;

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(parent: HWND, after: HWND, class: *const u16, title: *const u16) -> HWND;
    fn EnumWindows(cb: Option<unsafe extern "system" fn(HWND, isize) -> i32>, lp: isize) -> i32;
    fn GetClassNameW(h: HWND, buf: *mut u16, n: i32) -> i32;
    fn GetWindowRect(h: HWND, out: *mut R) -> i32;
    fn IsWindowVisible(h: HWND) -> i32;
    fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    fn GetWindowLongPtrW(h: HWND, idx: i32) -> isize;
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
        menu: isize,
        inst: isize,
        param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(h: HWND) -> i32;
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), 128) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

// --- wallpaper source -------------------------------------------------------

extern "system" {
    fn RegOpenKeyExW(h: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
    fn RegQueryValueExW(
        h: isize,
        name: *const u16,
        res: *mut u32,
        ty: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegCloseKey(h: isize) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, out: *mut c_void, win_ini: u32) -> i32;
}

const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const SPI_GETDESKWALLPAPER: u32 = 0x0073;

fn reg_string(key: &str, name: &str) -> Option<String> {
    let sub = wide(key);
    let mut hk: isize = 0;
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hk) } != 0
        || hk == 0
    {
        return None;
    }
    let nm = wide(name);
    let mut buf = [0u8; 1024];
    let mut len = buf.len() as u32;
    let mut ty = 0u32;
    let ok = unsafe {
        RegQueryValueExW(
            hk,
            nm.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    unsafe { RegCloseKey(hk) };
    if ok != 0 || len == 0 {
        return None;
    }
    let n = len as usize;
    if n >= 2 && buf[0] == 0 {
        // Nothing stored.
        return None;
    }
    let raw = &buf[..n.min(buf.len())];
    let bytes: Vec<u16> = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let s = String::from_utf16_lossy(&bytes);
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn desktop_wallpaper() -> Option<String> {
    // The registry is what Explorer itself reads; `SystemParametersInfo` is the
    // fallback for setups where the value was set through the legacy API.
    if let Some(p) = reg_string("Control Panel\\Desktop", "WallPaper") {
        if std::path::Path::new(&p).exists() {
            return Some(p);
        }
    }
    let mut buf = [0u16; 1024];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr() as *mut c_void,
            0,
        )
    };
    if ok != 0 {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]);
        if !s.is_empty() && std::path::Path::new(&s).exists() {
            return Some(s);
        }
    }
    None
}

/// `0` center, `2` stretch, `6` fit, `10` fill (default), `22` span, tile flag.
fn wallpaper_style() -> (u32, bool) {
    let style = reg_string("Control Panel\\Desktop", "WallpaperStyle")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10);
    let tile = reg_string("Control Panel\\Desktop", "TileWallpaper")
        .map(|s| s == "1")
        .unwrap_or(false);
    (style, tile)
}

// --- state ------------------------------------------------------------------

struct Patch {
    hwnd: HWND,
    rect: R,
}

struct State {
    key: String,
    patches: Vec<Patch>,
    visible: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn strips() -> Vec<R> {
    let mut out = Vec::new();
    let cls = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, cls.as_ptr(), std::ptr::null()) };
    if tray != 0 {
        let mut r = R::default();
        if unsafe { GetWindowRect(tray, &mut r) } != 0 && r.right > r.left && r.bottom > r.top {
            out.push(r);
        }
    }
    unsafe extern "system" fn cb(h: HWND, lp: isize) -> i32 {
        if class_of(h) == "Shell_SecondaryTrayWnd" {
            let list = lp as *mut Vec<R>;
            if !list.is_null() {
                let mut r = R::default();
                if GetWindowRect(h, &mut r) != 0 && r.right > r.left && r.bottom > r.top {
                    (*list).push(r);
                }
            }
        }
        1
    }
    unsafe {
        let _ = EnumWindows(Some(cb), &mut out as *mut Vec<R> as isize);
    }
    out
}

/// Is any window that is not ours sitting over the strip? Then the strip
/// should show that window, not the wallpaper.
fn covered(strips: &[R]) -> bool {
    struct Ctx {
        hit: bool,
        strips: Vec<R>,
    }
    unsafe extern "system" fn cb(h: HWND, lp: isize) -> i32 {
        if lp == 0 {
            return 1;
        }
        let ctx = &mut *(lp as *mut Ctx);
        if ctx.hit {
            return 0;
        }
        if IsWindowVisible(h) == 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let cls = class_of(h);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == std::process::id() {
            return 1;
        }
        let mut r = R::default();
        if GetWindowRect(h, &mut r) == 0 {
            return 1;
        }
        for s in ctx.strips.iter() {
            let ox = (r.right.min(s.right) - r.left.max(s.left)).max(0);
            let oy = (r.bottom.min(s.bottom) - r.top.max(s.top)).max(0);
            if ox > 4 && oy > 4 {
                ctx.hit = true;
                return 0;
            }
        }
        1
    }
    let mut ctx = Ctx {
        hit: false,
        strips: strips.to_vec(),
    };
    unsafe {
        let _ = EnumWindows(Some(cb), &mut ctx as *mut Ctx as isize);
    }
    ctx.hit
}

// --- wallpaper sampling -----------------------------------------------------

fn sample(bgra_src: &[u8], sw: usize, sh: usize, x: f32, y: f32, out: &mut [u8; 4]) {
    let fx = x.clamp(0.0, (sw - 1) as f32);
    let fy = y.clamp(0.0, (sh - 1) as f32);
    let ix = fx as usize;
    let iy = fy as usize;
    let ix1 = (ix + 1).min(sw - 1);
    let iy1 = (iy + 1).min(sh - 1);
    let tx = fx - ix as f32;
    let ty = fy - iy as f32;
    let idx = |px: usize, py: usize| (py * sw + px) * 4;
    for c in 0..4 {
        let v00 = bgra_src[idx(ix, iy) + c] as f32;
        let v10 = bgra_src[idx(ix1, iy) + c] as f32;
        let v01 = bgra_src[idx(ix, iy1) + c] as f32;
        let v11 = bgra_src[idx(ix1, iy1) + c] as f32;
        let top = v00 + (v10 - v00) * tx;
        let bot = v01 + (v11 - v01) * tx;
        out[c] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
    }
}

/// Fill `dst` (w × h BGRA, opaque) with the wallpaper as Explorer would paint
/// it at screen rect `dst_rect`.
fn paint(
    src: &[u8],
    sw: usize,
    sh: usize,
    style: u32,
    tile: bool,
    desk: R,
    dst_rect: R,
    dst: &mut [u8],
) {
    let dw = (desk.right - desk.left).max(1) as f32;
    let dh = (desk.bottom - desk.top).max(1) as f32;
    let iw = sw as f32;
    let ih = sh as f32;
    // Explorer's modes, in its own terms: Fill/Stretch cover the whole desktop
    // (uniform scale for Fill, per-axis for Stretch), Fit puts the whole image
    // inside with bars, Center is 1:1.
    let (fx, fy) = match style {
        2 => (dw / iw, dh / ih),
        6 => {
            let s = (dw / iw).min(dh / ih);
            (s, s)
        }
        10 | 22 => {
            let s = (dw / iw).max(dh / ih);
            (s, s)
        }
        _ => (1.0, 1.0),
    };
    let drawn_w = iw * fx;
    let drawn_h = ih * fy;
    let ox = desk.left as f32 + (dw - drawn_w) * 0.5;
    let oy = desk.top as f32 + (dh - drawn_h) * 0.5;

    let w = (dst_rect.right - dst_rect.left) as usize;
    let h = (dst_rect.bottom - dst_rect.top) as usize;
    for y in 0..h {
        for x in 0..w {
            let gx = dst_rect.left as f32 + x as f32;
            let gy = dst_rect.top as f32 + y as f32;
            let mut px = [0u8, 0, 0, 255];
            if tile {
                let tx = (gx - desk.left as f32).rem_euclid(iw);
                let ty = (gy - desk.top as f32).rem_euclid(ih);
                sample(src, sw, sh, tx, ty, &mut px);
            } else {
                let ux = (gx - ox) / fx;
                let uy = (gy - oy) / fy;
                if ux >= 0.0 && uy >= 0.0 && ux < iw - 0.5 && uy < ih - 0.5 {
                    sample(src, sw, sh, ux, uy, &mut px);
                } else {
                    px = [0, 0, 0, 255];
                }
            }
            let o = (y * w + x) * 4;
            dst[o] = px[0];
            dst[o + 1] = px[1];
            dst[o + 2] = px[2];
            dst[o + 3] = 255;
        }
    }
}

fn load_wallpaper(path: &str) -> Option<(Vec<u8>, usize, usize)> {
    let img = image::open(path).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for p in rgba.pixels() {
        bgra.push(p[2]);
        bgra.push(p[1]);
        bgra.push(p[0]);
        bgra.push(255);
    }
    Some((bgra, w, h))
}

fn blit(hwnd: HWND, rect: R, buf: &[u8]) -> bool {
    let w = (rect.right - rect.left) as i32;
    let h = (rect.bottom - rect.top) as i32;
    if w <= 0 || h <= 0 {
        return false;
    }
    let screen = unsafe { GetDC(0) };
    let mem = unsafe { CreateCompatibleDC(screen) };
    let bmi = Bmi {
        bmi_header: BmiHeader {
            bi_size: std::mem::size_of::<BmiHeader>() as u32,
            bi_width: w,
            bi_height: -h,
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
    let mut bits: *mut u8 = std::ptr::null_mut();
    let dib = unsafe { CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0) };
    if dib == 0 || bits.is_null() {
        unsafe {
            DeleteDC(mem);
            ReleaseDC(0, screen);
        }
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(buf.as_ptr(), bits, (w as usize) * (h as usize) * 4);
        let old = SelectObject(mem, dib);
        let dst_pt = Point {
            x: rect.left,
            y: rect.top,
        };
        let size = Point { x: w, y: h };
        let src_pt = Point { x: 0, y: 0 };
        let blend = BlendFunction {
            blend_op: AC_SRC_OVER,
            blend_flags: 0,
            source_constant_alpha: 0,
            alpha_format: AC_SRC_ALPHA,
        };
        let ok = UpdateLayeredWindow(
            hwnd,
            std::ptr::null_mut(),
            &dst_pt,
            &size,
            mem,
            &src_pt,
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(mem, old);
        DeleteObject(dib);
        DeleteDC(mem);
        ReleaseDC(0, screen);
        ok != 0
    }
}

fn create_patch() -> HWND {
    let cls = wide("STATIC");
    let title = wide("NextDesktopTaskbarPatch");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            0,
            0,
            0,
            std::ptr::null_mut(),
        )
    };
    if hwnd != 0 {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        }
    }
    hwnd
}

extern "system" {
    fn SetWindowLongPtrW(h: HWND, idx: i32, v: isize) -> isize;
}

fn destroy_all(state: &mut State) {
    for p in state.patches.drain(..) {
        unsafe {
            let _ = DestroyWindow(p.hwnd);
        }
    }
    state.visible = false;
}

/// Re-assert the patch for the current wallpaper / strip geometry.
/// Cheap when nothing changed: one window enumeration, no bitmap work.
pub fn sync() {
    let strips = strips();
    let mut guard = match STATE.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if strips.is_empty() {
        if let Some(s) = guard.as_mut() {
            destroy_all(s);
        }
        return;
    }
    let Some(path) = desktop_wallpaper() else {
        if let Some(s) = guard.as_mut() {
            destroy_all(s);
        }
        return;
    };
    let (style, tile) = wallpaper_style();
    let desk = super::monitors::virtual_bounds();
    let desk_rect = R {
        left: desk.0,
        top: desk.1,
        right: desk.0 + desk.2,
        bottom: desk.1 + desk.3,
    };
    let key = format!("{path}|{style}|{tile}|{desk:?}|{strips:?}");

    let state = guard.get_or_insert_with(|| State {
        key: String::new(),
        patches: Vec::new(),
        visible: false,
    });

    // Covered by a real window → the window's own pixels are correct.
    if covered(&strips) {
        if state.visible {
            for p in state.patches.iter() {
                unsafe {
                    let _ = ShowWindow(p.hwnd, SW_HIDE);
                }
            }
            state.visible = false;
        }
        return;
    }

    if state.key != key {
        // Geometry or wallpaper changed: (re)paint every strip.
        let Some((src, sw, sh)) = load_wallpaper(&path) else {
            destroy_all(state);
            return;
        };
        if state.patches.len() != strips.len() {
            destroy_all(state);
            for _ in 0..strips.len() {
                let hwnd = create_patch();
                if hwnd == 0 {
                    destroy_all(state);
                    return;
                }
                state.patches.push(Patch {
                    hwnd,
                    rect: R::default(),
                });
            }
        }
        for (p, s) in state.patches.iter_mut().zip(strips.iter()) {
            let w = (s.right - s.left) as usize;
            let h = (s.bottom - s.top) as usize;
            let mut buf = vec![0u8; w * h * 4];
            paint(&src, sw, sh, style, tile, desk_rect, *s, &mut buf);
            unsafe {
                let _ = SetWindowPos(
                    p.hwnd,
                    HWND_TOP,
                    s.left,
                    s.top,
                    s.right - s.left,
                    s.bottom - s.top,
                    SWP_NOACTIVATE,
                );
            }
            blit(p.hwnd, *s, &buf);
            p.rect = *s;
        }
        state.key = key;
        state.visible = false; // force the show pass below
    }

    if !state.visible {
        for p in state.patches.iter() {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_SHOWNA);
            }
        }
        state.visible = true;
    }
}

/// Tear the patch down (leaving the transparent mode, or shutting down).
pub fn clear() {
    if let Ok(mut g) = STATE.lock() {
        if let Some(s) = g.as_mut() {
            destroy_all(s);
        }
    }
}
