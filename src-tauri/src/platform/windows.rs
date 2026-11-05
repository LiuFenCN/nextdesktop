//! Windows desktop-layer helpers.
//!
//! IMPORTANT: WebView2 child-of-desktop (SetParent Progman/WorkerW) often does
//! NOT paint and can freeze the UI, so the engine never reparents its windows:
//! the wallpaper surface is a normal top-level kept at the bottom of the Z-order
//! and images go to the OS through SystemParametersInfoW.

use std::sync::atomic::{AtomicU32, Ordering};

use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::win32::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, DwmSetWindowAttribute,
    GetDC, RegSetValueExW, ReleaseDC, SelectObject, SetWindowRgn,
};
use crate::AppState;

#[allow(non_camel_case_types)]
type HWND = isize;
#[allow(non_camel_case_types)]
type LPARAM = isize;
#[allow(non_camel_case_types)]
type BOOL = i32;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const RDW_INVALIDATE: u32 = 0x0001;
const RDW_ERASE: u32 = 0x0004;
const RDW_FRAME: u32 = 0x0400;
const RDW_ALLCHILDREN: u32 = 0x0080;
const RDW_UPDATENOW: u32 = 0x0100;
const SWP_SHOWWINDOW: u32 = 0x0040;
const HWND_BOTTOM: HWND = 1;
const HWND_TOPMOST: HWND = -1;
const GWL_EXSTYLE: i32 = -20;
const WS_CAPTION_STYLE: isize = 0x00C0_0000;
const WS_THICKFRAME_STYLE: isize = 0x0004_0000;
const WS_SYSMENU_STYLE: isize = 0x0008_0000;
const WS_MINMAXBOX_STYLE: isize = 0x0003_0000;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_APPWINDOW: isize = 0x0004_0000;
const WS_EX_LAYERED: isize = 0x0008_0000;

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: HWND,
        hwnd_child_after: HWND,
        lpsz_class: *const u16,
        lpsz_window: *const u16,
    ) -> HWND;
    fn GetClassNameW(hwnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn EnumChildWindows(
        hwnd_parent: HWND,
        lp_enum_func: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        l_param: LPARAM,
    ) -> BOOL;
    fn SetParent(hwnd_child: HWND, hwnd_new_parent: HWND) -> HWND;
    fn SetWindowPos(
        hwnd: HWND,
        hwnd_insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> BOOL;
    fn ShowWindow(hwnd: HWND, n_cmd_show: i32) -> BOOL;
    fn EnumWindows(
        lp_enum_func: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, n_index: i32, dw_new_long: isize) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut std::ffi::c_void;
}

#[repr(C)]
struct DwmBlurBehind {
    flags: u32,
    enable: BOOL,
    blur_region: isize,
    transition_on_maximized: BOOL,
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmEnableBlurBehindWindow(hwnd: HWND, blur_behind: *const DwmBlurBehind) -> i32;
}

const DWM_BB_ENABLE: u32 = 0x1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn hwnd_to_tauri(window: &WebviewWindow) -> Option<HWND> {
    window.hwnd().ok().map(|h| h.0 as HWND)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn SystemParametersInfoW(
        ui_action: u32,
        ui_param: u32,
        pv_param: *mut std::ffi::c_void,
        f_win_ini: u32,
    ) -> BOOL;
}

fn work_area() -> Option<(i32, i32, u32, u32)> {
    let m = super::monitors::primary();
    if m.work_width <= 0 || m.work_height <= 0 {
        return None;
    }
    Some((
        m.work_x,
        m.work_y,
        m.work_width as u32,
        m.work_height as u32,
    ))
}

// Win11 rounds top-level window corners by default — the wallpaper layer
// must reach the screen corners.
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_DONOTROUND: u32 = 1;
// A decorated-looking 1px border DWM draws around top-level windows. On a
// transparent, undecorated surface it can survive a hide/show as a white
// outline until something forces a redraw.
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

/// Park a prewarmed-but-hidden surface far off-screen with raw Win32.
///
/// The builder's `.position(-32000.0, -32000.0)` is ignored for windows built
/// with `.visible(false)` on this machine: the start surface came up hidden but
/// still at its default (130, 130), and its 1px DWM outline survived as a white
/// frame on the desktop. Moving the HWND after creation guarantees the surface
/// has no on-screen footprint while it waits for its first show.
pub fn park_offscreen(window: &WebviewWindow) {
    let Some(hwnd) = hwnd_to_tauri(window) else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            0,
            -32000,
            -32000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Debug affordance: place a surface at an exact screen position.
///
/// Used only by the `NEXDESK_DEBUG_SHOW_START` path, so an automated harness can
/// photograph the real glass corners of the launchpad instead of asking a human
/// to open it, screenshot it and crop the corner. No effect when unused.
pub fn move_raw(window: &WebviewWindow, x: i32, y: i32) {
    let Some(hwnd) = hwnd_to_tauri(window) else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            0,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Opt a transparent surface out of the DWM border entirely.
pub fn remove_border(window: &WebviewWindow) {
    let Some(hwnd) = hwnd_to_tauri(window) else {
        return;
    };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &DWMWA_COLOR_NONE as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

/// Re-assert the transparent frame and force a full non-client/content
/// repaint. A prewarmed window can keep the DWM 1px outline (or a blank white
/// WebView frame) from its first hidden creation until something invalidates
/// it; doing this after every show clears both without a visible resize.
pub fn repair_transparent_surface(window: &WebviewWindow) {
    let Some(hwnd) = hwnd_to_tauri(window) else {
        return;
    };
    unsafe {
        // SWP_FRAMECHANGED re-runs the non-client calc and DWM can keep (or
        // restore) a rounding preference across it. The page draws its own
        // 22px arc, so DWM must never clip it.
        disable_round_corners(hwnd);
        // Belt to the creation-time braces: every show cycle is a chance for the
        // shell to recreate the taskbar button, so re-assert here as well.
        mark_tool_window(hwnd);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &DWMWA_COLOR_NONE as *const u32 as *const std::ffi::c_void,
            4,
        );
        let _ = SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        // NOT `reassert_blur_behind`: the DWM blur is what smears the launchpad's
        // corner arc over ~14px and fills the corner with a flat plate. The page
        // paints the wallpaper itself instead, so the blur has to stay off.
        // (This function is only used by the launchpad.)
        disable_blur_behind(hwnd);
        // The `SWP_FRAMECHANGED` above is exactly when DWM can repaint a live
        // title bar over the client area; take the styles back afterwards.
        strip_window_frame(hwnd);
        extern "system" {
            fn RedrawWindow(
                hwnd: isize,
                rect: *const std::ffi::c_void,
                rgn: isize,
                flags: u32,
            ) -> i32;
        }
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            0,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
    // NO window region here. `SetWindowRgn` was tried as a belt for the corner
    // and it is what broke the glass: with a region applied, DWM composites the
    // whole surface against the desktop at ~30% alpha and ramps that alpha up
    // in a ring hugging the region edge. Measured with an opaque `#ff00ff`
    // page: rgb(76,16,83) mid-panel, rgb(130,4,133) on the arc, rgb(70,14,77)
    // along the straight edge — i.e. a translucent panel with a bright rim,
    // which is exactly the "两层 / 多一层壳" the user kept seeing. The same page
    // without the region reads rgb(255,0,255) everywhere, and the corner still
    // shows the desktop (d=0..8 desktop, d=9 into the glass), so the CSS
    // radius alone is correct and needs no OS-side clip.
}

fn disable_round_corners(hwnd: HWND) {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_DONOTROUND as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

/// Opt a window OUT of DWM's native rounding — mandatory for every window that
/// draws its own CSS radius.
///
/// Measured on this machine: with `DWMWCP_ROUND` the launchpad's visible
/// silhouette was an arc of ~5px even though the CSS radius is 22px, because
/// DWM clips the composited window to its own fixed radius *before* the page
/// is composited. The result is not just a smaller corner: the 22px rim is cut
/// off inside 8px, so the border appears to break and thin out exactly at the
/// corners — the "圆角有问题 / 边框太宽" report.
pub fn disable_window_rounding(window: &WebviewWindow) {
    if let Some(hwnd) = hwnd_to_tauri(window) {
        disable_round_corners(hwnd);
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &DWMWA_COLOR_NONE as *const u32 as *const std::ffi::c_void,
                4,
            );
        }
    }
}

/// Force WebView2's own surface to be transparent.
///
/// `transparent(true)` is applied by wry when the controller is created, but a
/// controller created through an older environment can end up with an opaque
/// default background. That surface is what leaked past the CSS border-radius
/// as a rectangle in the four corners. A window region hid it, but window
/// regions are 1-bit and produce hard, aliased arcs; setting the controller
/// background keeps the webview's anti-aliased CSS edge intact.
pub fn make_webview_transparent(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Controller2, COREWEBVIEW2_COLOR,
    };
    use windows_core::Interface;
    let _ = window.with_webview(|webview| {
        let controller = webview.controller();
        if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
            let color = COREWEBVIEW2_COLOR {
                R: 0,
                G: 0,
                B: 0,
                A: 0,
            };
            let _ = unsafe { controller.SetDefaultBackgroundColor(color) };
        }
    });
}

/// Turn the DWM blur-behind *off* for a window.
///
/// Tao enables it on every `transparent(true)` window as its transparency
/// mechanism. On this machine that mechanism is what breaks the launchpad's
/// rounded corners, in two separate ways — both measured on the real window:
///
/// 1. DWM paints a flat backdrop material where the page's alpha is 0. The
///    corner outside the 22px arc came out as a constant rgb(18,19,21)
///    (`#121315`) that did NOT change when the wallpaper slideshow switched —
///    i.e. the corner showed a plate, never the desktop.
/// 2. DWM feathers the window's content near its edges: the same arc that is
///    a crisp 1-2px anti-aliased edge in the headless render came out as a
///    ~14px soft ramp in the live window. That ramp is the "two layers" the
///    user keeps seeing.
///
/// With the blur off, the arc matches the CSS radius exactly (verified
/// against the headless render: alpha 0 up to d=5, ramp at d=6..7, solid from
/// d=8 along the diagonal). The corner then shows the window's own surface,
/// which the page covers with a replica of the desktop wallpaper.
pub fn disable_blur_behind(hwnd: isize) {
    unsafe {
        let bb = DwmBlurBehind {
            flags: DWM_BB_ENABLE,
            enable: 0,
            blur_region: 0,
            transition_on_maximized: 0,
        };
        let _ = DwmEnableBlurBehindWindow(hwnd as HWND, &bb);
    }
}

/// Screen-space rectangle of a window's **client area**, in physical pixels.
///
/// `GetWindowRect` is not good enough: on Windows 11 a frameless window still
/// carries a 1px invisible border, so the client area and the window rect are
/// off by a pixel. The launchpad paints the wallpaper behind its rounded
/// corners using these rectangles, and a one-pixel error would show up as a
/// visible seam where the replica meets the real desktop.
pub fn client_rect_screen(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    #[repr(C)]
    struct ClientPoint {
        x: i32,
        y: i32,
    }
    extern "system" {
        fn GetClientRect(hwnd: isize, out: *mut Rect) -> i32;
        fn ClientToScreen(hwnd: isize, pt: *mut ClientPoint) -> i32;
    }
    unsafe {
        let mut rc = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }
        let mut p = ClientPoint { x: 0, y: 0 };
        if ClientToScreen(hwnd, &mut p) == 0 {
            return None;
        }
        Some((p.x, p.y, rc.right - rc.left, rc.bottom - rc.top))
    }
}

/// Clip the window itself to a rounded rectangle so the corner notches show
/// the **live desktop** instead of the host window's black surface.
///
/// This replaces the captured corner tiles as the real fix: a tile is a still
/// photo, and anything moving behind the window (the 30 s wallpaper slideshow,
/// the weather FX canvas, a window dragged past) makes it mismatch and read as
/// a square patch — the "直角" that survived the tile work. A window region is
/// cut by the DWM itself, so outside the arc the actual desktop shows through,
/// always current. GDI regions are hard-edged, so the clip arc is cut a few
/// pixels **outside** the panel's own CSS arc: the anti-aliased glass edge
/// stays fully inside the region and keeps its smooth ramp. The 2-3 px band
/// between the two arcs is painted by the still-rendered corner tiles — a
/// stale sliver that thin is invisible, unlike a stale whole-notch.
pub fn apply_round_region(hwnd: isize, radius_css: f64) {
    extern "system" {
        fn GetClientRect(hwnd: isize, out: *mut Rect) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, ew: i32, eh: i32) -> isize;
        fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> isize;
        fn CombineRgn(dest: isize, src1: isize, src2: isize, op: i32) -> i32;
        fn SetWindowRgn(hwnd: isize, rgn: isize, redraw: i32) -> i32;
    }
    unsafe {
        let mut rc = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(hwnd, &mut rc) == 0 {
            crate::blog("round region: GetClientRect failed");
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        let rad = (radius_css * scale).round() as i32;
        // +1 on right/bottom: GDI region bounds are exclusive.
        // Region arc sits ~2px outside the CSS arc (gap ≈ 0.8px along the
        // diagonal, never clipping more than the outermost antialias pixel),
        // so the glass edge keeps its smooth ramp. See doc comment.
        let rgn = CreateRoundRectRgn(
            0,
            0,
            rc.right + 1,
            rc.bottom + 1,
            (rad + 2) * 2,
            (rad + 2) * 2,
        );
        if rgn == 0 {
            crate::blog("round region: CreateRoundRectRgn failed");
            return;
        }
        // The host surface paints a 1px light line on the window's first and
        // last client rows (measured +30/+9 luminance, survives
        // DWMWA_BORDER_COLOR=NONE, disappears only when the row is clipped).
        // Subtract those two rows from the region; the straight glass edges
        // move 1px inward and every arc pixel below row 0 / above the last row
        // is untouched.
        const RGN_DIFF: i32 = 4;
        extern "system" {
            fn DeleteObject(rgn: isize) -> i32;
        }
        let strip_top = CreateRectRgn(0, 0, rc.right + 1, 1);
        let strip_bottom = CreateRectRgn(0, rc.bottom - 1, rc.right + 1, rc.bottom + 1);
        if strip_top != 0 {
            CombineRgn(rgn, rgn, strip_top, RGN_DIFF);
            DeleteObject(strip_top);
        }
        if strip_bottom != 0 {
            CombineRgn(rgn, rgn, strip_bottom, RGN_DIFF);
            DeleteObject(strip_bottom);
        }
        // On success SetWindowRgn takes ownership of the region handle.
        if SetWindowRgn(hwnd, rgn, 1) == 0 {
            DeleteObject(rgn);
            crate::blog("round region: SetWindowRgn failed");
        }
    }
}

/// One captured corner of the desktop, in the window's own client coordinates.
///
/// `x`/`y` are the tile's top-left in **physical** pixels relative to the
/// client area; `rgba` is `tile * tile * 4` bytes of straight (non-premultiplied)
/// RGBA.
pub struct CornerTile {
    pub x: i32,
    pub y: i32,
    pub rgba: Vec<u8>,
}

/// Copy the four corner squares of a window's client area straight off the
/// screen.
///
/// WHY THIS EXISTS — the launchpad cannot be per-pixel transparent on Windows:
/// a WebView2 windowed controller shows the **host window's own painted
/// surface** wherever the page is transparent, and Tauri paints that surface
/// (tao's `WM_ERASEBKGND` fill plus tauri-runtime-wry's softbuffer `BitBlt`)
/// with opaque black. Measured on the real window: the pixels outside the
/// 22px arc read a flat rgb(3,4,6) instead of the desktop, and with DWM's
/// blur-behind on they read a per-corner acrylic tint (rgb(18,19,21),
/// rgb(13,14,16), rgb(15,17,19), rgb(20,22,23) — *four different plates*,
/// which is exactly the "四个角各不相同" report).
///
/// So the page paints the desktop itself: this grabs the four corner squares
/// off the screen while the launchpad is still hidden, and the page drops them
/// back in as four little images. The window's own surface is then covered by
/// real desktop pixels, so the rounded corner reads as a clean cut-out.
///
/// MUST be called while the window is hidden — otherwise the capture grabs the
/// launchpad's own corners.
pub fn capture_corner_tiles(
    hwnd: isize,
    tile: i32,
) -> Option<(i32, i32, i32, i32, Vec<CornerTile>)> {
    use crate::win32::Bmi;
    use crate::win32::BmiHeader;

    const SRCCOPY: u32 = 0x00CC_0020;
    const DIB_RGB_COLORS: u32 = 0;

    let (cx, cy, w, h) = match client_rect_screen(hwnd) {
        Some(v) => v,
        None => {
            crate::blog(&format!("corner cap: client_rect_screen failed for hwnd={hwnd}"));
            return None;
        }
    };
    if w <= 0 || h <= 0 || tile <= 0 || tile > w || tile > h {
        crate::blog(&format!(
            "corner cap: bad geometry rect=({cx},{cy},{w}x{h}) tile={tile}"
        ));
        return None;
    }

    unsafe {
        let screen = GetDC(0);
        if screen.is_null() {
            crate::blog("corner cap: GetDC(0) null");
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            crate::blog("corner cap: CreateCompatibleDC null");
            ReleaseDC(0, screen);
            return None;
        }
        let mut bits: *mut u8 = std::ptr::null_mut();
        let bmi = Bmi {
            bmi_header: BmiHeader {
                bi_size: std::mem::size_of::<BmiHeader>() as u32,
                bi_width: tile,
                // Negative height = top-down rows, so row 0 is the top row.
                bi_height: -tile,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let dib = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if dib == 0 || bits.is_null() {
            DeleteDC(mem);
            ReleaseDC(0, screen);
            return None;
        }
        let previous = SelectObject(mem, dib as isize);

        let mut tiles: Vec<CornerTile> = Vec::with_capacity(4);
        for (dx, dy, sx, sy) in [
            (0, 0, cx, cy),
            (w - tile, 0, cx + w - tile, cy),
            (0, h - tile, cx, cy + h - tile),
            (w - tile, h - tile, cx + w - tile, cy + h - tile),
        ] {
            if BitBlt(mem, 0, 0, tile, tile, screen, sx, sy, SRCCOPY) == 0 {
                crate::blog(&format!(
                    "corner blit failed at ({sx},{sy}) -> ({dx},{dy}): {:?}",
                    std::io::Error::last_os_error().raw_os_error()
                ));
                continue;
            }
            // GDI hands back BGRA in the DIB; the page wants straight RGBA.
            let mut rgba = vec![0u8; (tile as usize) * (tile as usize) * 4];
            for i in 0..(tile as usize) * (tile as usize) {
                rgba[i * 4] = *bits.add(i * 4 + 2);
                rgba[i * 4 + 1] = *bits.add(i * 4 + 1);
                rgba[i * 4 + 2] = *bits.add(i * 4);
                rgba[i * 4 + 3] = 255;
            }
            tiles.push(CornerTile { x: dx, y: dy, rgba });
        }

        SelectObject(mem, previous);
        DeleteObject(dib);
        DeleteDC(mem);
        ReleaseDC(0, screen);

        if tiles.is_empty() {
            None
        } else {
            Some((cx, cy, w, h, tiles))
        }
    }
}

/// A blurred, darkened JPEG snapshot of the desktop *behind* the launchpad,
/// captured while it is hidden.
///
/// The user wants the launchpad to read as liquid glass — "看不到启动台背后的
/// 东西". True per-pixel transparency is off the table on this machine: the
/// windowed WebView2 controller composites over the host surface (see
/// `capture_corner_tiles`), and setting `DWMWA_SYSTEMBACKDROP_TYPE` to Acrylic
/// on the live window changed nothing (measured: panel pixels stayed flat
/// rgb(21,21,23) over a bright wallpaper). The only way to show what is
/// behind is to show it ourselves: grab the whole window rect plus a margin,
/// blur + darken it, and let the page paint it as the bottom glass layer.
///
/// Returns (screen_x, screen_y, width, height, jpeg) in *device* pixels —
/// the page maps them back with `devicePixelRatio`.
pub fn capture_behind_snapshot(
    hwnd: isize,
    margin: i32,
    blur_radius: f32,
) -> Option<(i32, i32, i32, i32, f32, Vec<u8>)> {
    use crate::win32::Bmi;
    use crate::win32::BmiHeader;

    const SRCCOPY: u32 = 0x00CC_0020;

    extern "system" {
        fn IsWindowVisible(hwnd: isize) -> i32;
    }
    // A visible launchpad occludes exactly the rect this grabs, so the
    // "snapshot" would be a blurred photo of the glass itself and the panel
    // would paint that as its backdrop — a dark plate. Callers must only ask
    // for this while the window is hidden.
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        crate::blog("behind: window visible, refusing self-capture");
        return None;
    }

    let (cx, cy, w, h) = client_rect_screen(hwnd)?;
    if w <= 0 || h <= 0 {
        return None;
    }
    let (sx, sy, sw, sh) = (cx - margin, cy - margin, w + 2 * margin, h + 2 * margin);

    unsafe {
        let screen = GetDC(0);
        if screen.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            ReleaseDC(0, screen);
            return None;
        }
        let mut bits: *mut u8 = std::ptr::null_mut();
        let bmi = Bmi {
            bmi_header: BmiHeader {
                bi_size: std::mem::size_of::<BmiHeader>() as u32,
                bi_width: sw,
                bi_height: -sh,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let dib = CreateDIBSection(screen, &bmi, 0, &mut bits, 0, 0);
        if dib == 0 || bits.is_null() {
            DeleteDC(mem);
            ReleaseDC(0, screen);
            return None;
        }
        let previous = SelectObject(mem, dib as isize);
        let ok = BitBlt(mem, 0, 0, sw, sh, screen, sx, sy, SRCCOPY);
        // Downsample to half size *during* the BGRA→RGB copy: the snapshot is
        // only ever shown blurred, so full resolution is wasted work — and in
        // the unoptimized dev profile a full-size pass measured 6 s, which
        // delayed the whole launchpad show.
        let (ow, oh) = (((sw + 1) / 2) as usize, ((sh + 1) / 2) as usize);
        let mut rgb: Vec<u8> = Vec::new();
        if ok != 0 {
            rgb.resize(ow * oh * 3, 0);
            for oy in 0..oh {
                for ox in 0..ow {
                    let mut sum = [0u32; 3];
                    let mut cnt = 0u32;
                    for dy in 0..2 {
                        let py = oy * 2 + dy;
                        if py >= sh as usize {
                            continue;
                        }
                        for dx in 0..2 {
                            let px = ox * 2 + dx;
                            if px >= sw as usize {
                                continue;
                            }
                            let i = py * (sw as usize) + px;
                            // GDI gives BGRA. Keep the desktop's true
                            // brightness — the old 74% press-down turned any
                            // dark wallpaper into a flat near-black plate and
                            // the glass read as opaque ("根本不是液态玻璃效
                            // 果"). Contrast for the icons comes from the CSS
                            // tint stack instead. Push the dominant channel up
                            // and the rest down a touch for a saturated,
                            // frosted look.
                            sum[0] += *bits.add(i * 4 + 2) as u32;
                            sum[1] += *bits.add(i * 4 + 1) as u32;
                            sum[2] += *bits.add(i * 4) as u32;
                            cnt += 1;
                        }
                    }
                    let c = cnt.max(1);
                    let (r, g, b) = (sum[0] / c, sum[1] / c, sum[2] / c);
                    // x + (x - mean)/4 = 1.25x - 0.25*mean: push each channel
                    // away from the local grey (saturation), keep brightness.
                    let mean = (r + g + b) / 3;
                    // Signed: a dark channel next to a bright mean underflows u32.
                    let adj = |v: u32| (v as i64 + v as i64 / 4 - mean as i64 / 4).clamp(0, 255) as u8;
                    let o = (oy * ow + ox) * 3;
                    rgb[o] = adj(r);
                    rgb[o + 1] = adj(g);
                    rgb[o + 2] = adj(b);
                }
            }
        }
        SelectObject(mem, previous);
        DeleteObject(dib);
        DeleteDC(mem);
        ReleaseDC(0, screen);
        if ok == 0 {
            return None;
        }
        let img = match image::RgbImage::from_raw(ow as u32, oh as u32, rgb) {
            Some(v) => v,
            None => return None,
        };
        let blurred = image::imageops::blur(&img, blur_radius / 2.0);
        // Mean luminance of what the page will actually paint under the tiles.
        // The page flips its label ink to dark when this is bright: white
        // labels over a white-ish wallpaper were unreadable (the tint stack
        // only darkens by ~25%, nowhere near enough for 12px text).
        let mut luma_sum: u64 = 0;
        let mut luma_n: u64 = 0;
        for px in blurred.pixels() {
            let [r, g, b] = px.0;
            luma_sum += (299 * r as u64 + 587 * g as u64 + 114 * b as u64) / 1000;
            luma_n += 1;
        }
        let luma = if luma_n == 0 {
            0.0
        } else {
            luma_sum as f32 / luma_n as f32
        };
        let mut jpg: Vec<u8> = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 72)
            .encode(
                blurred.as_raw(),
                blurred.width(),
                blurred.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some((sx, sy, sw, sh, luma, jpg))
    }
}

/// Ask the shell to drop the taskbar button for an HWND that already has one.
///
/// This is the only reliable way to remove a button that has already been
/// created: flipping `WS_EX_TOOLWINDOW` on a shown window makes the shell stop
/// creating *new* buttons, but the existing one is cached and survives until
/// the window is hidden. `ITaskbarList::DeleteTab` is what Explorer itself
/// calls, so there is nothing to guess at.
fn taskbar_delete_tab(hwnd: HWND) {
    #[repr(C)]
    struct Guid {
        d1: u32,
        d2: u16,
        d3: u16,
        d4: [u8; 8],
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut std::ffi::c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut std::ffi::c_void,
        ) -> i32;
    }
    const CLSCTX_ALL: u32 = 0x17;
    // {56FDF344-FD6D-11d0-958A-006097C9A090} / {56FDF342-FD6D-11d0-958A-006097C9A090}
    const CLSID_TASKBAR_LIST: Guid = Guid {
        d1: 0x56FD_F344,
        d2: 0xFD6D,
        d3: 0x11D0,
        d4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    const IID_ITASKBAR_LIST: Guid = Guid {
        d1: 0x56FD_F342,
        d2: 0xFD6D,
        d3: 0x11D0,
        d4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    unsafe {
        let mut obj: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_TASKBAR_LIST,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_ITASKBAR_LIST,
            &mut obj,
        );
        if hr < 0 || obj.is_null() {
            return;
        }
        // vtable: 0 QueryInterface, 1 AddRef, 2 Release, 3 HrInit,
        //         4 AddTab, 5 DeleteTab, 6 ActivateTab, 7 SetActiveAlt
        let vt = *(obj as *mut *const usize);
        let hr_init: extern "system" fn(*mut std::ffi::c_void) -> i32 =
            std::mem::transmute(*vt.add(3));
        let delete_tab: extern "system" fn(*mut std::ffi::c_void, HWND) -> i32 =
            std::mem::transmute(*vt.add(5));
        let release: extern "system" fn(*mut std::ffi::c_void) -> u32 =
            std::mem::transmute(*vt.add(2));
        let _ = hr_init(obj);
        let _ = delete_tab(obj, hwnd);
        let _ = release(obj);
    }
}

/// Keep a window out of the taskbar (and out of Alt+Tab / Task View) for good.
///
/// `skip_taskbar(true)` on the builder is not enough on Windows: tao implements
/// it with `ITaskbarList::DeleteTab`, which is a no-op for a window that has not
/// been shown yet. The launchpad is deliberately prewarmed with
/// `visible(false)`, so its button appeared the first time the menu opened —
/// that is the stray "NexDesk" entry in the taskbar. `WS_EX_TOOLWINDOW` is the
/// persistent form: the shell never creates the button at all, and clearing
/// `WS_EX_APPWINDOW` stops a window that owns the foreground from being
/// promoted into the bar.
/// Strip the caption and sizing frame from a borderless window.
///
/// Tao re-adds `WS_CAPTION | WS_THICKFRAME` when a window is made resizable,
/// and DWM then paints a *live* title bar over the top ~32px of the client
/// area — the launchpad showed "NexDesk Start" + a close button floating on
/// its glass (worst at the moment of closing, when `SWP_FRAMECHANGED` makes
/// DWM redraw the non-client area). The client rect already equals the window
/// rect, so removing the styles costs nothing but that overlay.
pub fn strip_window_frame(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let mask = WS_CAPTION_STYLE | WS_THICKFRAME_STYLE | WS_SYSMENU_STYLE | WS_MINMAXBOX_STYLE;
        let want = (style & !mask) | WS_POPUP;
        if want != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, want);
        }
        let _ = SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn mark_tool_window(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        if want != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
            let _ = SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        taskbar_delete_tab(hwnd);
    }
}

/// Same, for a Tauri window handle.
pub fn hide_from_taskbar(window: &WebviewWindow) {
    if let Some(hwnd) = hwnd_to_tauri(window) {
        mark_tool_window(hwnd);
    }
}

/// Bring the taskbar back to the top of the topmost band. Full-screen layers
/// (wallpaper, native rain) are also topmost and get created later, which can
/// bury the taskbar inside that band — re-asserting its z-order fixes it.
pub fn raise_taskbar() {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray != 0 {
        unsafe {
            let _ = SetWindowPos(
                tray,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

/// Is `pid` still running? Distinguishes a crashed previous instance (repair
/// the desktop) from one that is still alive (never take the desktop away
/// from it). A process we cannot open counts as gone.
pub fn pid_alive(pid: u32) -> bool {
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE
    }
}

/// `(has_battery, percent, on_ac)` — the crate's only `GetSystemPowerStatus`
/// call site, shared by the dock's system area, its battery command and the
/// power-saver pause. Desktop PCs report `NO_SYSTEM_BATTERY`, so `has_battery`
/// is false there and callers skip the battery UI entirely.
pub fn power_status() -> (bool, u8, bool) {
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        reserved: u8,
        battery_seconds: u32,
        full_seconds: u32,
    }
    const NO_BATTERY: u8 = 128;
    const ON_AC: u8 = 1;
    const UNKNOWN_PERCENT: u8 = 255;
    let mut sps = SystemPowerStatus {
        ac_line: 0,
        battery_flag: NO_BATTERY,
        battery_percent: 0,
        reserved: 0,
        battery_seconds: 0,
        full_seconds: 0,
    };
    if unsafe { GetSystemPowerStatus(&mut sps) } == 0 {
        return (false, 0, true);
    }
    let percent = if sps.battery_percent == UNKNOWN_PERCENT {
        0
    } else {
        sps.battery_percent.min(100)
    };
    (
        sps.battery_flag != NO_BATTERY,
        percent,
        sps.ac_line == ON_AC,
    )
}

/// Running off AC on a machine that actually has a battery. Desktop PCs
/// report `NO_SYSTEM_BATTERY` and never qualify, so the power-saver toggle
/// stays harmless on them.
pub fn on_battery() -> bool {
    let (has_battery, _, on_ac) = power_status();
    has_battery && !on_ac
}

/// Current OS wallpaper path (HKCU\Control Panel\Desktop\WallPaper).
pub fn current_wallpaper_path() -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut std::ffi::c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001;
    const RRF_RT_REG_SZ: u32 = 2;
    let sub = wide("Control Panel\\Desktop");
    let value = wide("WallPaper");
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            &mut size,
        )
    };
    if ok != 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Wallpaper-window WebView viewport, reported by the page for diagnostics.
pub fn set_wallpaper_viewport(w: u32, h: u32, dpr: f64) {
    if let Ok(mut g) = WALLPAPER_VIEWPORT.lock() {
        *g = (w, h, dpr);
    }
}

/// Sample the Win11 taskbar background color by printing the XAML layer
/// into a bitmap and taking the majority color of a horizontal scan line.
fn xaml_background_color(xaml: HWND) -> Option<u32> {
    extern "system" {
        fn PrintWindow(hwnd: HWND, hdc: *mut std::ffi::c_void, flags: u32) -> i32;
        fn CreateCompatibleBitmap(hdc: *mut std::ffi::c_void, w: i32, h: i32) -> HWND;
        fn GetPixel(hdc: *mut std::ffi::c_void, x: i32, y: i32) -> u32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rect) -> i32;
    }
    const PW_RENDERFULLCONTENT: u32 = 2;
    let mut rc = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(xaml, &mut rc) } == 0 {
        return None;
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    unsafe {
        let screen_dc = GetDC(0);
        let mem = CreateCompatibleDC(screen_dc);
        if mem.is_null() {
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        let old = SelectObject(mem, bmp);
        let ok = PrintWindow(xaml, mem, PW_RENDERFULLCONTENT);
        let mut key: Option<u32> = None;
        if ok != 0 {
            // Majority color of a mid-height scan line = taskbar background.
            let y = h / 2;
            let mut counts: std::collections::HashMap<u32, usize> = Default::default();
            for x in (0..w).step_by(4) {
                let c = GetPixel(mem, x, y);
                *counts.entry(c & 0x00FF_FFFF).or_insert(0) += 1;
            }
            if let Some((c, _)) = counts.iter().max_by_key(|(_, n)| **n) {
                key = Some(*c);
            }
        }
        let _ = SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(0, screen_dc);
        key
    }
}

/// The colour-key currently live on the taskbar's XAML layer, or `NO_KEY`.
/// Cached because reading the background needs a `PrintWindow` capture and the
/// re-apply loop runs 5×/s. Re-sampling while a key is live is also actively
/// unsafe: the capture can read back keyed pixels instead of the real
/// background, and keying *that* colour would blank the icons.
const NO_KEY: u32 = u32::MAX;
static TASKBAR_KEY: AtomicU32 = AtomicU32::new(NO_KEY);

/// The Win11 XAML taskbar surface (`DesktopWindowContentBridge` inside
/// `Shell_TrayWnd`): the window that actually paints the strip *and* the icons.
fn taskbar_xaml() -> Option<HWND> {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return None;
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumChildWindows(
            tray,
            Some(enum_xaml_child),
            &mut found as *mut Option<HWND> as LPARAM,
        );
    }
    found
}

/// Colour-key the strip's own background out of the XAML layer: pixels that
/// match the sampled background colour go fully transparent, every other pixel
/// — icons, clock, tray glyphs — keeps its original strength. On Win11 this is
/// the only in-process trick that leaves the icons untouched: whole-window
/// layered alpha dimmed them together with the background, and clipping the XAML
/// layer removed them along with it.
fn taskbar_key_enable(resample: bool) -> Result<String, String> {
    let xaml = taskbar_xaml().ok_or("未找到 Win11 XAML 任务栏层(DesktopWindowContentBridge)")?;
    let cached = TASKBAR_KEY.load(Ordering::Relaxed);
    let key = if resample || cached == NO_KEY {
        match xaml_background_color(xaml) {
            Some(c) => c,
            None => return Err("任务栏背景取色失败 — 未改动任务栏样式".into()),
        }
    } else {
        cached
    };
    extern "system" {
        fn SetLayeredWindowAttributes(hwnd: HWND, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
    }
    const LWA_COLORKEY: u32 = 1;
    unsafe {
        let ex = GetWindowLongPtrW(xaml, GWL_EXSTYLE);
        // A `WS_EX_LAYERED` window with no layered attributes yet renders
        // nothing, so the two calls are only safe as a pair — if the attributes
        // fail, the style bit goes back or the taskbar vanishes.
        SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex | WS_EX_LAYERED);
        if GetWindowLongPtrW(xaml, GWL_EXSTYLE) & WS_EX_LAYERED == 0 {
            return Err("任务栏样式被外壳拒绝，无法加 WS_EX_LAYERED — 未做任何改动".into());
        }
        if SetLayeredWindowAttributes(xaml, key, 0, LWA_COLORKEY) == 0 {
            SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex);
            return Err(format!(
                "色键设置失败(key=0x{key:06X})，已还原原来的任务栏样式"
            ));
        }
    }
    TASKBAR_KEY.store(key, Ordering::Relaxed);
    Ok(format!("背景色 0x{key:06X} 已抠出"))
}

fn taskbar_key_disable() {
    if let Some(xaml) = taskbar_xaml() {
        unsafe {
            let ex = GetWindowLongPtrW(xaml, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED != 0 {
                SetWindowLongPtrW(xaml, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
            }
        }
    }
    TASKBAR_KEY.store(NO_KEY, Ordering::Relaxed);
}

/// Toggle the Windows taskbar auto-hide (ABM_SETAUTOHIDEBAR). Best-effort:
/// returns Err with the API result so callers can log it.
pub fn taskbar_autohide_set(on: bool) -> Result<(), String> {
    #[repr(C)]
    struct AppBarData {
        cb_size: u32,
        hwnd: HWND,
        u_callback_message: u32,
        u_edge: u32,
        rc: Rect,
        l_param: LPARAM,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHAppBarMessage(msg: u32, data: *mut AppBarData) -> usize;
    }
    const ABM_SETAUTOHIDEBAR: u32 = 0x0A;
    const ABE_BOTTOM: u32 = 3;
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return Err("未找到任务栏窗口".into());
    }
    let mut data = AppBarData {
        cb_size: std::mem::size_of::<AppBarData>() as u32,
        hwnd: tray,
        u_callback_message: 0,
        u_edge: ABE_BOTTOM,
        rc: Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        l_param: if on { 1 } else { 0 },
    };
    let ok = unsafe { SHAppBarMessage(ABM_SETAUTOHIDEBAR, &mut data) };
    if ok == 0 {
        return Err("系统拒绝了任务栏自动隐藏设置(可手动:设置→个性化→任务栏)".into());
    }
    Ok(())
}

// --- Taskbar translucency (TranslucentTB-style) ---

const ACCENT_ENABLE_TRANSPARENTGRADIENT: u32 = 2;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
const ACCENT_DISABLED: u32 = 0;
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_FLAG_DRAW_ALL: u32 = 0x20 | 0x40 | 0x80 | 0x100;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    data: *mut std::ffi::c_void,
    size_of_data: usize,
}

#[link(name = "user32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HWND;
    fn GetProcAddress(module: HWND, name: *const u8) -> isize;
}

/// Wallpaper-window WebView viewport, reported by the page for diagnostics.
static WALLPAPER_VIEWPORT: std::sync::Mutex<(u32, u32, f64)> = std::sync::Mutex::new((0, 0, 0.0));

static TASKBAR_MODE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static TASKBAR_THREAD: std::sync::Once = std::sync::Once::new();

type SetWCA = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

fn resolve_wca() -> Option<SetWCA> {
    let mod_name = wide("user32.dll");
    let module = unsafe { GetModuleHandleW(mod_name.as_ptr()) };
    if module == 0 {
        return None;
    }
    let proc_name = b"SetWindowCompositionAttribute\0";
    let addr = unsafe { GetProcAddress(module, proc_name.as_ptr()) };
    if addr == 0 {
        return None;
    }
    Some(unsafe { std::mem::transmute(addr) })
}

/// Apply the wanted accent to the taskbar container. Returns false when the
/// call is rejected; a refusal only falls back to another state that would
/// still deliver what the caller promised.
/// Idempotent: repeating the SAME state does not flicker.
fn apply_taskbar(tray: HWND, set_wca: SetWCA, mode: &str) -> bool {
    let state = match mode {
        "clear" => ACCENT_ENABLE_TRANSPARENTGRADIENT,
        "blur" => ACCENT_ENABLE_BLURBEHIND,
        "acrylic" => ACCENT_ENABLE_ACRYLICBLURBEHIND,
        _ => ACCENT_DISABLED,
    };
    let apply = |state: u32| -> i32 {
        let mut policy = AccentPolicy {
            accent_state: state,
            // TranslucentTB always draws with the full border-flag set.
            accent_flags: if state == ACCENT_DISABLED {
                0
            } else {
                ACCENT_FLAG_DRAW_ALL
            },
            // ABGR: 0x00000000 = fully transparent; blur/acrylic ignore it.
            gradient_color: 0x00000000,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            data: &mut policy as *mut AccentPolicy as *mut std::ffi::c_void,
            size_of_data: std::mem::size_of::<AccentPolicy>(),
        };
        unsafe { set_wca(tray, &mut data) }
    };
    if apply(state) != 0 {
        return true;
    }
    if state == ACCENT_DISABLED {
        return false;
    }
    // Builds differ in which states they honour, so a refusal tries an
    // alternative — but only an honest one. Falling back from blur to a plain
    // transparent gradient would let the caller claim 毛玻璃 while showing none;
    // acrylic and blur are at least the same "frosted" family.
    let alts: &[u32] = match state {
        ACCENT_ENABLE_BLURBEHIND => &[ACCENT_ENABLE_ACRYLICBLURBEHIND],
        ACCENT_ENABLE_ACRYLICBLURBEHIND => &[ACCENT_ENABLE_BLURBEHIND],
        ACCENT_ENABLE_TRANSPARENTGRADIENT => {
            &[ACCENT_ENABLE_BLURBEHIND, ACCENT_ENABLE_ACRYLICBLURBEHIND]
        }
        _ => &[],
    };
    alts.iter().any(|alt| apply(*alt) != 0)
}

/// Undo a whole-window layered alpha left on `Shell_TrayWnd` by the old
/// `alpha:` modes. Those dimmed the icons together with the background, which is
/// exactly what the user rejected, so nothing sets them any more.
fn taskbar_alpha_disable(tray: HWND) {
    extern "system" {
        fn SetLayeredWindowAttributes(hwnd: HWND, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
    }
    const LWA_ALPHA: u32 = 2;
    unsafe {
        let ex = GetWindowLongPtrW(tray, GWL_EXSTYLE);
        if ex & WS_EX_LAYERED == 0 {
            return;
        }
        let _ = SetLayeredWindowAttributes(tray, 0, 255, LWA_ALPHA);
        SetWindowLongPtrW(tray, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
    }
}

/// Win11 rebuilds the taskbar every few seconds and resets its composition
/// attributes, so a one-shot call is silently reverted — which is exactly why
/// "it never looked transparent". This loop re-asserts whatever mode is current.
fn taskbar_reapply_loop() {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mode = match TASKBAR_MODE.lock() {
            Ok(g) => g.clone().unwrap_or_else(|| "off".into()),
            Err(_) => continue,
        };
        if mode == "off" {
            continue;
        }
        let class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
        if tray == 0 {
            continue;
        }
        if mode == "hidden" {
            let _ = taskbar_xaml_set_visible(false);
            if let Some(set_wca) = resolve_wca() {
                let _ = apply_taskbar(tray, set_wca, "clear");
            }
            continue;
        }
        // "key" and "keyblur" leave the XAML layer visible so the icons keep
        // painting at full strength; only the background colour is keyed out.
        let Some(set_wca) = resolve_wca() else {
            continue;
        };
        if mode == "key" || mode == "keyblur" {
            let _ = taskbar_xaml_set_visible(true);
            let _ = taskbar_key_enable(false);
            let _ = apply_taskbar(
                tray,
                set_wca,
                if mode == "keyblur" { "blur" } else { "off" },
            );
        }
    }
}

// --- Win11 XAML taskbar layer (DesktopWindowContentBridge) ---

unsafe extern "system" fn enum_xaml_child(hwnd: HWND, lp: LPARAM) -> BOOL {
    if class_name(hwnd) == "Windows.UI.Composition.DesktopWindowContentBridge" {
        let slot = lp as *mut Option<HWND>;
        if !slot.is_null() {
            *slot = Some(hwnd);
            return 0;
        }
    }
    1
}

/// Show/hide the Win11 XAML taskbar surface. Hidden, the wallpaper shows
/// through the whole strip (icons included in it disappear with it).
pub fn taskbar_xaml_set_visible(visible: bool) -> bool {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    if tray == 0 {
        return false;
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumChildWindows(
            tray,
            Some(enum_xaml_child),
            &mut found as *mut Option<HWND> as LPARAM,
        );
    }
    let Some(xaml) = found else {
        return false;
    };
    unsafe {
        if visible {
            SetWindowRgn(xaml, 0, 1);
        } else {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            SetWindowRgn(xaml, rgn as isize, 1);
        }
    }
    true
}

/// The taskbar container window.
fn taskbar_tray() -> Option<HWND> {
    let class = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowExW(0, 0, class.as_ptr(), std::ptr::null()) };
    (tray != 0).then_some(tray)
}

fn start_taskbar_thread() {
    TASKBAR_THREAD.call_once(|| {
        std::thread::Builder::new()
            .name("nexdesk-taskbar".into())
            .spawn(taskbar_reapply_loop)
            .ok();
    });
}

fn set_taskbar_mode(mode: &str) -> Result<(), String> {
    let mut g = TASKBAR_MODE
        .lock()
        .map_err(|_| "任务栏状态锁不可用".to_string())?;
    *g = Some(mode.to_string());
    Ok(())
}

/// `mode`: "off" | "key" | "keyblur" | "hidden".
///
/// Win11 paints the strip — background *and* icons — inside the XAML
/// `DesktopWindowContentBridge` layer, and accent policies set on the container
/// are largely ignored there. So the only two outcomes we can reach in-process
/// without injecting into explorer are:
/// - `key` / `keyblur`: colour-key just that layer's background. The icon pixels
///   are a different colour and keep their original strength. `keyblur` also
///   asks the container for a blurred backdrop, which some builds honour and
///   some refuse — when refused it degrades to `key`, still icons + transparent.
/// - `hidden`: clip the whole layer. That gives the cleanest wallpaper-through
///   strip and takes the icons with it, so the label has to say so.
///
/// Legacy names stay accepted because they are already in users' configs:
/// "clear"/"colorkey" → `key`, "blur"/"acrylic" → `keyblur`, `alpha:NNN` → `off`
/// (whole-window layered alpha dimmed the icons along with the background, which
/// is exactly what was complained about).
fn normalize_mode(mode: &str) -> Result<&str, String> {
    match mode {
        "clear" | "colorkey" => Ok("key"),
        "blur" | "acrylic" => Ok("keyblur"),
        "off" | "key" | "keyblur" | "hidden" => Ok(mode),
        other if other.starts_with("alpha:") => Ok("off"),
        other => Err(format!("未知任务栏模式: {other}")),
    }
}

pub fn taskbar_accent_set(mode: &str) -> Result<String, String> {
    let mode = normalize_mode(mode)?;
    let tray = taskbar_tray().ok_or("未找到任务栏窗口")?;
    start_taskbar_thread();

    if mode == "off" {
        let _ = taskbar_xaml_set_visible(true);
        taskbar_key_disable();
        taskbar_alpha_disable(tray);
        if let Some(set_wca) = resolve_wca() {
            let _ = apply_taskbar(tray, set_wca, "off");
        }
        set_taskbar_mode("off")?;
        return Ok("任务栏已恢复默认".into());
    }

    if mode == "hidden" {
        if !taskbar_xaml_set_visible(false) {
            return Err("未找到 Win11 XAML 任务栏层(DesktopWindowContentBridge)".into());
        }
        taskbar_key_disable();
        if let Some(set_wca) = resolve_wca() {
            let _ = apply_taskbar(tray, set_wca, "clear");
        }
        set_taskbar_mode("hidden")?;
        return Ok("任务栏已整条隐形（图标会一起消失；选「默认」恢复）".into());
    }

    // key / keyblur. Drop any live key before re-reading the background: a
    // capture of an already-keyed strip can report the keyed colour, and keying
    // that would blank the icons instead of the background.
    taskbar_key_disable();
    let sampled = taskbar_key_enable(true)?;
    let _ = taskbar_xaml_set_visible(true);
    taskbar_alpha_disable(tray);
    let blur_wanted = mode == "keyblur";
    let blur_ok = match resolve_wca() {
        Some(set_wca) => apply_taskbar(tray, set_wca, if blur_wanted { "blur" } else { "off" }),
        None => !blur_wanted,
    };
    set_taskbar_mode(mode)?;
    Ok(match (blur_wanted, blur_ok) {
        (false, _) => format!("任务栏全透明，图标不受影响（{sampled}）"),
        (true, true) => format!("任务栏毛玻璃，图标不受影响（{sampled}）"),
        (true, false) => format!("系统不接受模糊背景，已退成全透明（{sampled}）"),
    })
}

// ---------------------------------------------------------------------------
// Desktop adoption: make the wallpaper surface a child of SHELLDLL_DefView
// ---------------------------------------------------------------------------
//
// A top-level always-on-bottom window is a constant fight with the shell:
// every new window, every Explorer restart and every "show desktop" reshuffles
// the Z-order, so the surface has to be re-shoved to HWND_BOTTOM forever. It
// also has to stay click-through, which then costs a `WH_MOUSE_LL` global hook
// just to notice right-clicks that the OS sent to Explorer instead of to us.
//
// Coodesker solves this by making its surface a *child* of `SHELLDLL_DefView`
// (verified on this machine: `_cls_desk_`, style 0x96000000, is the topmost
// child of DefView with `SysListView32` hidden beneath it). Parenting there
// hands the whole problem to the shell: the surface rides with the wallpaper,
// sits above the wallpaper and below every app window by construction, and its
// mouse input arrives before anything else on the desktop.
//
// An earlier attempt at `SetParent(Progman)` failed (no paint + UI freeze), so
// this targets `SHELLDLL_DefView` — a plain child window with normal client
// coordinates — and is gated behind `NEXDESK_ADOPT_DESKTOP=1` until verified.

const GWL_STYLE: i32 = -16;
const WS_CHILD: isize = 0x4000_0000;
const WS_POPUP: isize = 0x8000_0000;
const GA_PARENT: u32 = 1;
const HWND_TOP: HWND = 0;

#[link(name = "user32")]
extern "system" {
    fn GetAncestor(hwnd: HWND, flags: u32) -> HWND;
    fn GetClientRect(hwnd: HWND, out: *mut Rect) -> BOOL;
    fn IsWindow(hwnd: HWND) -> BOOL;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
}

/// Locate Explorer's desktop icon view.
///
/// On Win10/11 it hangs either directly under `Progman` or under one of the
/// `WorkerW` windows that carry the wallpaper. Both are checked.
pub fn find_defview() -> Option<HWND> {
    let progman_c = wide("Progman");
    let def_c = wide("SHELLDLL_DefView");
    let worker_c = wide("WorkerW");

    let progman = unsafe { FindWindowExW(0, 0, progman_c.as_ptr(), std::ptr::null()) };
    if progman != 0 {
        let d = unsafe { FindWindowExW(progman, 0, def_c.as_ptr(), std::ptr::null()) };
        if d != 0 {
            return Some(d);
        }
    }
    let mut worker = unsafe { FindWindowExW(0, 0, worker_c.as_ptr(), std::ptr::null()) };
    while worker != 0 {
        let d = unsafe { FindWindowExW(worker, 0, def_c.as_ptr(), std::ptr::null()) };
        if d != 0 {
            return Some(d);
        }
        worker = unsafe { FindWindowExW(0, worker, worker_c.as_ptr(), std::ptr::null()) };
    }
    None
}

/// Is adoption requested for this run?
///
/// **Off by default — measured, not assumed.** Parenting into `SHELLDLL_DefView`
/// works and paints correctly (verified on this machine: the whole WebView2
/// chain, down to `Intermediate D3D Window`, came back `vis=True` and
/// `PrintWindow` returned real pixels). It is still not the better plan here,
/// for one structural reason:
///
/// A child window is destroyed with its parent, so every Explorer restart kills
/// the surface. Recovering means dropping the window from Tauri's registry and
/// rebuilding the whole WebView — and `WebviewWindow::destroy()` does *not*
/// remove that registry entry synchronously, so `ensure_wallpaper` short-circuits
/// on `is_some()` and a plain rebuild loop produces no window at all. Making it
/// real needs a per-generation label across ~17 call sites, and even then every
/// Explorer restart costs a WebView reload with the boxes' state lost.
///
/// Coodesker pays that price because its surface is a native GDI window it can
/// recreate in microseconds. Ours is a WebView2, so the always-on-bottom
/// top-level surface stays. `NEXDESK_ADOPT_DESKTOP=1` re-enables the experiment.
pub fn adopt_requested() -> bool {
    matches!(
        std::env::var("NEXDESK_ADOPT_DESKTOP").ok().as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

/// Set once the wallpaper surface is known to be a child of DefView.
///
/// `desktop_shell` needs this: hiding the icon layer normally means
/// `ShowWindow(SHELLDLL_DefView, SW_HIDE)`, but an adopted surface is a *child*
/// of that view, so hiding the parent hides us too (measured: every window in
/// the tree came back `vis=False` and the wallpaper vanished). When adoption is
/// active the icon layer is hidden at `SysListView32` instead and the parent
/// stays visible.
static ADOPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set the first time this process adopts, and never cleared. Distinguishes
/// "the surface was adopted and then died" (rebuild it) from "the wallpaper
/// layer was never on in this session" (leave it alone).
static ADOPT_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True when the wallpaper surface currently lives inside `SHELLDLL_DefView`.
pub fn adopt_active() -> bool {
    ADOPTED.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn set_adopt_active(on: bool) {
    ADOPTED.store(on, std::sync::atomic::Ordering::SeqCst);
    if on {
        ADOPT_SESSION.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// True when this session ever adopted the surface.
pub fn adopt_session() -> bool {
    ADOPT_SESSION.load(std::sync::atomic::Ordering::SeqCst)
}

/// Parent `hwnd` into `SHELLDLL_DefView` and size it to the view's client area.
///
/// Returns a short status string for the diagnostics panel.
pub fn adopt_into_desktop(hwnd: HWND) -> Result<String, String> {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return Err("窗口句柄无效".into());
    }
    let def = find_defview().ok_or_else(|| "SHELLDLL_DefView 未找到".to_string())?;

    // Already adopted and still alive? Just re-assert geometry.
    let parent = unsafe { GetAncestor(hwnd, GA_PARENT) };
    if parent == def {
        return Ok(reassert_adopted_geometry(hwnd, def));
    }

    unsafe {
        SetLastError(0);
        let old = SetParent(hwnd, def);
        // `SetParent` returns the previous parent, which is legitimately 0 for a
        // top-level window — only a non-zero last-error means it failed.
        if old == 0 {
            let gle = GetLastError();
            if gle != 0 {
                return Err(format!("SetParent 失败 GLE={gle}"));
            }
        }
    }

    // A popup stays a popup: Coodesker keeps WS_POPUP on its adopted window and
    // it works, while flipping to WS_CHILD changes how WebView2's composition
    // host is clipped. Record the style for the diagnostics string only.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    let kind = if (style & WS_CHILD) != 0 {
        "child"
    } else if (style & WS_POPUP) != 0 {
        "popup"
    } else {
        "overlapped"
    };

    let geo = reassert_adopted_geometry(hwnd, def);
    set_adopt_active(true);

    // `desktop_shell` hid the icon layer *before* this surface existed, by
    // hiding `SHELLDLL_DefView` — which now hides us as well. Re-express that
    // same intent one level down: hide `SysListView32`, keep the view alive.
    if unsafe { IsWindowVisible(def) } == 0 {
        let list_c = wide("SysListView32");
        let list = unsafe { FindWindowExW(def, 0, list_c.as_ptr(), std::ptr::null()) };
        unsafe {
            if list != 0 {
                let _ = ShowWindow(list, SW_HIDE);
            }
            let _ = ShowWindow(def, SW_SHOW);
        }
    }

    Ok(format!("已挂进 SHELLDLL_DefView（{kind}）；{geo}"))
}

/// Size the adopted surface to the view's client rect, above any sibling.
fn reassert_adopted_geometry(hwnd: HWND, def: HWND) -> String {
    let mut rc = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(def, &mut rc) } == 0 {
        return "客户区读取失败".into();
    }
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    format!("{w}x{h} 置顶于 DefView")
}

/// Detach when the adopted parent disappears (Explorer restart) or on teardown.
///
/// A child window whose parent is destroyed is destroyed with it, so callers
/// must check `GetAncestor` before assuming the surface is still alive.
pub fn unadopt_from_desktop(hwnd: HWND) {
    set_adopt_active(false);
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return;
    }
    unsafe {
        SetLastError(0);
        let _ = SetParent(hwnd, 0);
    }
}

/// True when `hwnd` still refers to a live window.
pub fn hwnd_alive(hwnd: HWND) -> bool {
    hwnd != 0 && unsafe { IsWindow(hwnd) } != 0
}

/// True when `hwnd` is currently parented under Explorer's desktop view.
pub fn is_adopted(hwnd: HWND) -> bool {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return false;
    }
    let Some(def) = find_defview() else {
        return false;
    };
    unsafe { GetAncestor(hwnd, GA_PARENT) == def }
}

pub(crate) fn place_wallpaper_bottom(app: &AppHandle, window: &WebviewWindow) {
    // Full virtual desktop = the bounding box of every display, so a second
    // monitor gets engine wallpaper instead of black. The rain layer now sits
    // in the NORMAL band (HWND_TOP), so the topmost band (taskbar) always
    // stays above it — no more taskbar burial, and the engine window covers
    // the whole screen with the same cover-scaling the OS wallpaper uses.
    //
    // OVERFLOW: the red-seam test proved the WebView2 content lags the window
    // rect by a few px at left/bottom (SPI desktop leaks through and keeps
    // showing the FIRST wallpaper). Grow the window in every direction — the
    // overflow is off-screen, and the leak is covered.
    let (vx, vy, vw, vh) = virtual_display();
    let (px, py, pw2, ph2) = (vx - 48, vy - 48, vw + 96, vh + 96);
    let _ = app;
    // Adoption only makes sense while `SHELLDLL_DefView` spans the whole
    // desktop. With more than one display the view covers the primary monitor
    // only, so a child surface would be clipped at the seam and the second
    // screen would lose its wallpaper — stay top-level there until a per-screen
    // surface exists.
    let single_display = super::monitors::all().len() <= 1;
    if let Some(hwnd) = hwnd_to_tauri(window) {
        disable_round_corners(hwnd);
        // Toolwindow: keeps the fullscreen wallpaper layer out of Alt+Tab /
        // Task View so users never see a stray "Tauri App" window.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW);
        }
        let mut adopted = false;
        if adopt_requested() && single_display {
            match adopt_into_desktop(hwnd) {
                Ok(msg) => {
                    crate::blog(&format!("wallpaper: adopt -> {msg}"));
                    adopted = true;
                }
                Err(e) => {
                    crate::blog(&format!("wallpaper: adopt failed ({e}) — 回退顶层置底"));
                    unadopt_from_desktop(hwnd);
                }
            }
        }
        if !adopted {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    px,
                    py,
                    pw2,
                    ph2,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
    } else {
        // Fallback: framework APIs (rare — hwnd available on Windows).
        let _ = window.set_size(tauri::PhysicalSize::new(pw2, ph2));
        let _ = window.set_position(tauri::PhysicalPosition::new(px, py));
        let _ = window.show();
    }
    // An adopted child takes its Z-order from the parent, so `always_on_bottom`
    // would only fight the shell (it moves the window to the bottom of *DefView's*
    // children, under the icon list). Leave it to the parent instead.
    if !adopt_requested() || !single_display {
        let _ = window.set_always_on_bottom(true);
    }
    let _ = window.set_always_on_top(false);
    let _ = window.set_ignore_cursor_events(true);
    raise_taskbar();
}

/// Show wallpaper only. Weather FX is drawn inside wallpaper + control preview.
pub fn show_surface_windows(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    let system_mode = {
        let spike = state.spike.lock().unwrap();
        spike.system_wallpaper
    };

    if system_mode {
        if crate::platform::is_enabled() {
            // Boxes layer lives inside the engine wallpaper window — never
            // hide it, even while the OS wallpaper is also set.
            if let Some(w) = app.get_webview_window("wallpaper") {
                place_wallpaper_bottom(app, &w);
            }
        } else {
            // Keep engine wallpaper hidden so icons stay visible.
            if let Some(w) = app.get_webview_window("wallpaper") {
                let _ = w.hide();
            }
        }
        let mut spike = state.spike.lock().unwrap();
        spike.parent_kind = "system_wallpaper".into();
        spike.wallpaper_hwnd = None;
        spike.weather_layer_hwnd = None;
        if !spike.message.contains("系统壁纸") {
            spike.message =
                "系统壁纸模式：引擎窗口已隐藏，图标/任务栏可见；雨效见控制面板预览。".into();
        }
        return Ok(());
    }

    if let Some(w) = app.get_webview_window("wallpaper") {
        place_wallpaper_bottom(app, &w);
    }

    // No focus_main_window here: this runs on every wallpaper/FX change and
    // used to steal the foreground from whatever the user was working in.

    let mut spike = state.spike.lock().unwrap();
    spike.attached = false;
    spike.parent_kind = "toplevel_workarea".into();
    spike.wallpaper_hwnd = app
        .get_webview_window("wallpaper")
        .as_ref()
        .and_then(hwnd_to_tauri);
    spike.weather_layer_hwnd = None;
    spike.message = if let Some((x, y, w, h)) = work_area() {
        format!(
            "引擎壁纸窗口=工作区({x},{y},{w}x{h}) 置底。注意：普通窗口会挡住桌面图标；图片请用系统壁纸模式。"
        )
    } else {
        "引擎壁纸窗口置底（工作区探测失败）。可能挡住桌面图标。".into()
    };
    Ok(())
}

pub fn detach_desktop(app: &AppHandle, _state: &State<'_, AppState>) {
    if let Some(win) = app.get_webview_window("wallpaper") {
        if let Some(hwnd) = hwnd_to_tauri(&win) {
            unsafe {
                let _ = SetParent(hwnd, 0);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        let _ = win.hide();
    }

    if let Some(state) = app.try_state::<AppState>() {
        let mut spike = state.spike.lock().unwrap();
        spike.attached = false;
        spike.parent_kind = "none".into();
        spike.message = "已卸载".into();
        spike.wallpaper_hwnd = None;
        spike.weather_layer_hwnd = None;
        spike.system_wallpaper = false;
    }
}

/// Wallpaper layer: system wallpaper only (no weather compositing).
pub fn apply_image_as_system_wallpaper(
    app: &AppHandle,
    state: &State<'_, AppState>,
    path: &str,
) -> Result<String, String> {
    // Cheap flag clear — full disk scan on every switch was a freeze source.
    cleanup_temp_wallpapers_quick();
    state.compositor.lock().unwrap().stop();

    // Fast path: SPI with original image path (no PowerShell / BMP convert).
    let applied = set_system_wallpaper(path)?;

    if let Some(w) = app.get_webview_window("wallpaper") {
        let _ = w.hide();
    }

    let mut spike = state.spike.lock().unwrap();
    spike.system_wallpaper = true;
    spike.attached = true;
    spike.parent_kind = "layer:wallpaper_system".into();
    spike.wallpaper_hwnd = None;
    spike.message = format!("壁纸层=系统壁纸 Fill | {applied} | 天气层独立未合成");
    // Do not steal focus here — that raced the SPI broadcast and stuck the cursor.
    Ok(spike.message.clone())
}

/// Weather layer = native layered window (rain_native), NOT a WebView: on Windows
/// a transparent FX WebView often paints an opaque white rectangle. The 0.7
/// intensity floor here is deliberate — the user just asked to see weather FX,
/// and `clear`/`paused` still short-circuit inside the overlay thread.
pub fn weather_layer_start(
    _app: &AppHandle,
    state: &State<'_, AppState>,
    res_key: &str,
) -> Result<String, String> {
    state.rain.lock().unwrap().stop();
    state.compositor.lock().unwrap().stop();

    let (vx, vy, vw, vh) = virtual_display();
    let (rw, rh) = match res_key {
        "720p" => (1280, 720),
        "1080p" => (1920, 1080),
        // "native" = one buffer pixel per screen pixel of the whole desk
        // (all monitors), which is what the overlay gets stretched to.
        "native" => (vw.max(1) as usize, vh.max(1) as usize),
        _ => (1280, 720), // default: light buffer, scaled to screen
    };

    let params = {
        let cfg = state.fx.lock().unwrap().config.clone();
        super::rain_native::RainParams {
            preset: super::rain_native::RainPreset::parse(&cfg.preset),
            // No floor here any more: `max(0.7)` overrode whatever the caller had
            // just stored, so a light drizzle started as a downpour and a `clear`
            // sky at intensity 0 still looked like the preview it claimed to
            // replace.
            intensity: cfg.intensity.clamp(0.0, 1.0) as f32,
            wind_deg: cfg.wind_deg as f32,
            wind_kmh: cfg.wind_speed_kmh as f32,
            paused: cfg.is_paused(),
            immersive: cfg.overlay_mode == "immersive",
        }
    };

    let mut rain = state.rain.lock().unwrap();
    rain.set_params(params);
    // Native layered window: transparent + click-through, stretched to screen
    let msg = rain.start_overlay((vx, vy, vw, vh), (rw, rh), "NexDesk Weather")?;
    // The rain layer is topmost and created after the taskbar — re-assert.
    raise_taskbar();

    let mut spike = state.spike.lock().unwrap();
    spike.parent_kind = "layer:weather_native".into();
    spike.weather_layer_hwnd = rain.hwnd();
    spike.message = format!("天气层=原生透明层（非 WebView） {msg}");
    Ok(spike.message.clone())
}

/// Z-order walk occluder sampler for immersive rain.
///
/// Windows overlap in 2D with true front/back Z-order:
/// - always-on-top (WS_EX_TOPMOST)
/// - focused window (comes to front)
/// - normal stacked windows
/// Using GetTopWindow → GW_HWNDNEXT gives the real front→back list.
/// Top/bottom splash edges are clipped against all windows *in front*.
pub fn weather_occluders() -> (Vec<serde_json::Value>, i64) {
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn IsIconic(hwnd: HWND) -> i32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rc) -> i32;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rc {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOPMOST: isize = 0x0008_0000;
    const WS_EX_TRANSPARENT: isize = 0x0000_0020;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;

    fn skip_class(cls: &str) -> bool {
        matches!(
            cls,
            "Progman"
                | "WorkerW"
                | "SHELLDLL_DefView"
                | "Shell_TrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "MultitaskingViewFrame"
                | "Windows.Internal.Shell.TabProxyWindow"
        ) || cls.starts_with("NexDesk")
    }

    fn read_rect(hwnd: HWND) -> Option<Rc> {
        let mut rc = Rc {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
            return None;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w < 80 || h < 60 {
            return None;
        }
        Some(rc)
    }

    fn usable(hwnd: HWND, self_pid: u32) -> Option<Rc> {
        if hwnd == 0 {
            return None;
        }
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == self_pid {
            return None;
        }
        let cls = class_name(hwnd);
        if skip_class(&cls) {
            return None;
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        // click-through / no-activate overlays are not real UI surfaces
        if ex & WS_EX_TRANSPARENT != 0 && ex & WS_EX_NOACTIVATE != 0 {
            return None;
        }
        // skip pure toolwindows (thumbnails, shells) unless huge
        if ex & WS_EX_TOOLWINDOW != 0 {
            if let Some(rc) = read_rect(hwnd) {
                if (rc.right - rc.left) < 800 {
                    return None;
                }
            }
        }
        let rc = read_rect(hwnd)?;
        let w = (rc.right - rc.left) as i64;
        let h = (rc.bottom - rc.top) as i64;
        // Desktop-covering *ghosts* (the shell's invisible ink / island
        // overlays) are not UI surfaces. Requiring click-through is the whole
        // point: a maximized app covers 97-98% of its display and must still
        // count as an occluder, which is exactly what the earlier area-only
        // rule got wrong. Compared against the display the window sits on, so
        // a full-screen window on a second monitor is judged by that monitor.
        let center = super::monitors::from_point(rc.left + (w / 2) as i32, rc.top + (h / 2) as i32)
            .unwrap_or_else(super::monitors::primary);
        let ghost = ex & WS_EX_TRANSPARENT != 0
            && w * h * 100 >= (center.width as i64) * (center.height as i64) * 95;
        if ghost {
            return None;
        }
        Some(rc)
    }

    struct Item {
        hwnd: HWND,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        topmost: bool,
        focused: bool,
    }

    struct Ctx {
        self_pid: u32,
        items: Vec<Item>,
    }

    // EnumWindows instead of a GetTopWindow→GW_HWNDNEXT walk: on some
    // environments the top-window chain breaks after the first IME helper
    // window and yields nothing. EnumWindows also walks front→back.
    unsafe extern "system" fn enum_occluder(hwnd: HWND, lp: LPARAM) -> BOOL {
        if hwnd == 0 {
            return 1;
        }
        let ctx = unsafe { &mut *(lp as *mut Ctx) };
        let Some(rc) = usable(hwnd, ctx.self_pid) else {
            return 1;
        };
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        ctx.items.push(Item {
            hwnd,
            x: rc.left as i64,
            y: rc.top as i64,
            w: (rc.right - rc.left) as i64,
            h: (rc.bottom - rc.top) as i64,
            topmost: ex & WS_EX_TOPMOST != 0,
            focused: false,
        });
        1
    }

    let self_pid = std::process::id();
    let fg = unsafe { GetForegroundWindow() };

    let mut ctx = Ctx {
        self_pid,
        items: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_occluder), &mut ctx as *mut Ctx as LPARAM);
    }
    let mut items: Vec<Item> = ctx.items;
    // EnumWindows returns windows front→back, topmost band first. Group
    // topmost ahead of normal (stable keeps Z order inside each band).
    items.sort_by_key(|it| !it.topmost);

    // Mark + pin the focused window to the front of the list if present
    // (z-order can race with the foreground).
    if items.iter().any(|it| it.hwnd == fg) {
        for it in items.iter_mut() {
            it.focused = it.hwnd == fg;
        }
        if let Some(i) = items.iter().position(|it| it.focused) {
            let it = items.remove(i);
            items.insert(0, it);
        }
    }

    // Clip each window's top/bottom edges against all windows in front of it.
    fn clip_segs(start: i64, end: i64, edge_y: i64, front: &[Item]) -> Vec<(i64, i64)> {
        let mut segs = vec![(start, end)];
        for f in front.iter() {
            // Does this front window cover the edge point y?
            if !(f.y <= edge_y && f.y + f.h >= edge_y) {
                continue;
            }
            let b0 = f.x;
            let b1 = f.x + f.w;
            let mut next = Vec::new();
            for (s0, s1) in segs.iter().copied() {
                if b1 <= s0 || b0 >= s1 {
                    next.push((s0, s1));
                    continue;
                }
                if s0 < b0 {
                    next.push((s0, b0));
                }
                if b1 < s1 {
                    next.push((b1, s1));
                }
            }
            segs = next;
        }
        segs.retain(|(a, b)| b - a > 4);
        segs
    }

    let mut windows_out = Vec::new();
    for i in 0..items.len() {
        let it = &items[i];
        let front = &items[..i];
        let top = clip_segs(it.x, it.x + it.w, it.y, front);
        let bot = clip_segs(it.x, it.x + it.w, it.y + it.h, front);
        if top.is_empty() && bot.is_empty() {
            continue;
        }
        windows_out.push(serde_json::json!({
            "x": it.x,
            "y": it.y,
            "w": it.w,
            "h": it.h,
            "kind": "window",
            "topmost": it.topmost,
            "focused": it.focused,
            "topEdges": top.iter().map(|(a,b)| serde_json::json!({"x1": a, "x2": b})).collect::<Vec<_>>(),
            "bottomEdges": bot.iter().map(|(a,b)| serde_json::json!({"x1": a, "x2": b})).collect::<Vec<_>>(),
        }));
        if windows_out.len() >= 12 {
            break;
        }
    }

    // Physical width: cached GetSystemMetrics — NEVER spawn PowerShell in hot path.
    let phys_w = physical_display().0 as i64;

    let mut taskbar_h = 48i64;
    let tray = wide("Shell_TrayWnd");
    let tray_hwnd = unsafe { FindWindowExW(0, 0, tray.as_ptr(), std::ptr::null()) };
    if tray_hwnd != 0 {
        if let Some(rc) = read_rect(tray_hwnd) {
            let h = (rc.bottom - rc.top) as i64;
            if h > 10 && h < 200 {
                taskbar_h = h;
            }
        }
    }

    let mut json = windows_out;
    json.push(serde_json::json!({
        "x": 0, "y": 0, "w": phys_w, "h": 0, "kind": "meta"
    }));
    (json, taskbar_h)
}

/// Diagnostic dump of the occluder walk — why did each top-level window
/// get skipped? Used by --selftest only.
pub fn weather_occluders_debug() -> String {
    extern "system" {
        fn GetTopWindow(hwnd: HWND) -> HWND;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn IsIconic(hwnd: HWND) -> i32;
        fn GetWindowRect(hwnd: HWND, rect: *mut Rc) -> i32;
        fn GetWindowLongPtrW(hwnd: HWND, n_index: i32) -> isize;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetWindow(hwnd: HWND, ucmd: u32) -> HWND;
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rc {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    use std::fmt::Write as _;

    let self_pid = std::process::id();
    let mut out = String::new();
    let mut hwnd = unsafe { GetTopWindow(0) };
    let _ = writeln!(out, "first hwnd = {hwnd:#x}, self_pid = {self_pid}");
    let mut guard = 0i32;
    let mut seen = 0usize;
    let mut covering = 0usize;
    while hwnd != 0 && guard < 400 {
        guard += 1;
        seen += 1;
        if seen <= 40 {
            let cls = class_name(hwnd);
            let visible = unsafe { IsWindowVisible(hwnd) };
            let iconic = unsafe { IsIconic(hwnd) };
            let mut rc = Rc {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let got = unsafe { GetWindowRect(hwnd, &mut rc) };
            let ex = unsafe { GetWindowLongPtrW(hwnd, -20) };
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            // Same display-relative ratio the sampler's "desktop ghost" rule
            // uses, so a maximized app that gets swallowed is visible here.
            let ratio = if got != 0 && w > 0 && h > 0 {
                let m = super::monitors::from_point(rc.left + w / 2, rc.top + h / 2)
                    .unwrap_or_else(super::monitors::primary);
                let pct = (w as i64 * h as i64 * 100) / (m.width as i64 * m.height as i64).max(1);
                if pct >= 95 {
                    covering += 1;
                }
                pct
            } else {
                -1
            };
            let _ = writeln!(
                out,
                "#{seen} hwnd={hwnd:#x} class='{cls}' pid_self={} visible={visible} iconic={iconic} rect=({},{},{},{}) cover={ratio}% ex={ex:#x}",
                unsafe {
                    let mut p = 0u32;
                    GetWindowThreadProcessId(hwnd, &mut p);
                    p == self_pid
                },
                rc.left,
                rc.top,
                w,
                h
            );
        }
        // GW_HWNDNEXT (2) walks the top-level Z-order. The old 5 = GW_OWNER
        // stopped after the first window, which made this dump look like the
        // enumeration itself was broken.
        hwnd = unsafe { GetWindow(hwnd, 2) };
    }
    let _ = writeln!(
        out,
        "walked {seen} windows in {guard} iterations, {covering} cover >=95% of their display (sampler skips those)"
    );
    out
}

pub fn weather_layer_stop(_app: &AppHandle, state: &State<'_, AppState>) -> Result<String, String> {
    state.rain.lock().unwrap().stop();
    state.compositor.lock().unwrap().stop();
    let mut spike = state.spike.lock().unwrap();
    spike.weather_layer_hwnd = None;
    spike.message = "天气层已关闭".into();
    Ok(spike.message.clone())
}

fn physical_display() -> (i32, i32) {
    let m = super::monitors::primary();
    (m.width, m.height)
}

/// Bounding box of every display: (x, y, width, height) in physical px.
/// The wallpaper window spans this so a second screen is covered too.
pub fn virtual_display() -> (i32, i32, i32, i32) {
    super::monitors::virtual_bounds()
}

/// Delete leftover wallpaper BMPs to keep disk usage low.
pub fn cleanup_temp_wallpapers() {
    cleanup_temp_wallpapers_quick();
}

/// Non-blocking-ish cleanup: only removes our own known prefixes, no recursion.
fn cleanup_temp_wallpapers_quick() {
    // Only the user's temp dir — never a developer's checkout path.
    let dirs = [std::env::temp_dir()];
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten().take(64) {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("nexdesk_wallpaper") || name.starts_with("nexdesk_live_") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

const SPI_SETDESKWALLPAPER: u32 = 0x0014;
const SPIF_UPDATEINIFILE: u32 = 0x01;
const SPIF_SENDCHANGE: u32 = 0x02;

/// Serialized wallpaper SPI worker — every set goes through one OS thread so
/// rapid switches never pile up blocking calls onto the UI or each other.
fn spi_set_async(path: String) {
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::sync::{Mutex, Once};
    static TX: Mutex<Option<SyncSender<String>>> = Mutex::new(None);
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let (tx, rx) = sync_channel::<String>(4);
        std::thread::spawn(move || {
            while let Ok(path) = rx.recv() {
                // Drain to the newest request.
                let mut latest = path;
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                let _ = spi_set_blocking(&latest);
            }
        });
        if let Ok(mut g) = TX.lock() {
            *g = Some(tx);
        }
    });
    if let Ok(g) = TX.lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.try_send(path);
        }
    }
}

fn spi_set_blocking(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(format!("文件不存在: {path}"));
    }
    let abs = p.canonicalize().map_err(|e| e.to_string())?;
    let mut abs_str = abs.to_string_lossy().to_string();
    if let Some(stripped) = abs_str.strip_prefix(r"\\?\") {
        abs_str = stripped.to_string();
    }

    set_wallpaper_style_fill_cached();

    let wide: Vec<u16> = abs_str.encode_utf16().chain(std::iter::once(0)).collect();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_ptr() as *mut u8 as *mut std::ffi::c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if ok == 0 {
        return Err(format!(
            "SPI_SETDESKWALLPAPER 失败: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(abs_str)
}

/// Set wallpaper using the **original image path** (no BMP convert).
/// Returns immediately; the actual SPI runs on a dedicated serialized thread.
pub fn set_system_wallpaper(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(format!("文件不存在: {path}"));
    }
    // Validate + canonicalize on the caller, then hand off SPI.
    let abs = p.canonicalize().map_err(|e| e.to_string())?;
    let mut abs_str = abs.to_string_lossy().to_string();
    if let Some(stripped) = abs_str.strip_prefix(r"\\?\") {
        abs_str = stripped.to_string();
    }
    spi_set_async(abs_str.clone());
    Ok(abs_str)
}

/// Restore path. Unlike the runtime setter this must NOT hand off to the
/// detached SPI worker: on `RunEvent::Exit` the closure returns and the process
/// dies almost immediately, so a fire-and-forget `try_send` either never gets
/// drained or is dropped on a full queue — which is exactly why the wallpaper
/// was left as NexDesk's image after a clean quit. Restore runs once, at the
/// very end, so it blocks the caller until the OS has actually taken it.
pub fn set_system_wallpaper_blocking(path: &str) -> Result<String, String> {
    spi_set_blocking(path)
}

/// The stock Windows wallpaper, used as the restore target when NexDesk never
/// captured a real original (the registry was already one of our own images by
/// the time we first looked). Returns the first candidate that exists so exit
/// still puts the desktop back to a clean OS state instead of leaving a random
/// NexDesk picture up.
pub fn windows_default_wallpaper() -> Option<String> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    [
        format!(r"{root}\Web\Wallpaper\Windows\img0.jpg"),
        format!(r"{root}\Web\Wallpaper\img0.jpg"),
        format!(r"{root}\Web\Wallpapers\Windows\img0.jpg"),
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists())
}

fn set_wallpaper_style_fill_cached() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let cfg = crate::config::load();
        apply_wallpaper_fill(&cfg.wallpaper_fill);
    });
}

/// Write HKCU\Control Panel\Desktop WallpaperStyle / TileWallpaper without
/// spawning PowerShell (that blocked the UI/mouse on every wallpaper switch).
pub fn set_wallpaper_style_registry(style: &str, tile: &str) {
    #[cfg(windows)]
    {
        use crate::win32::{RegCloseKey, RegOpenKeyExW};
        const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
        const KEY_SET_VALUE: u32 = 0x0002;
        const REG_SZ: u32 = 1;

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }
        unsafe {
            let mut hkey: isize = 0;
            let sub = wide(r"Control Panel\Desktop");
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) == 0 {
                for (name, val) in [("WallpaperStyle", style), ("TileWallpaper", tile)] {
                    let n = wide(name);
                    let mut data = wide(val);
                    let bytes = (data.len() * 2) as u32;
                    let _ = RegSetValueExW(
                        hkey,
                        n.as_ptr(),
                        0,
                        REG_SZ,
                        data.as_mut_ptr() as *const u8,
                        bytes,
                    );
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (style, tile);
    }
}

/// Registry WallpaperStyle / TileWallpaper for fill modes.
pub fn apply_wallpaper_fill(fill: &str) {
    // Win10/11: 10=Fill, 6=Fit, 2=Stretch, 0=Center, 0+Tile=Tile
    let (style, tile) = match fill {
        "fit" => ("6", "0"),
        "stretch" => ("2", "0"),
        "center" => ("0", "0"),
        "tile" => ("0", "1"),
        _ => ("10", "0"), // fill
    };
    set_wallpaper_style_registry(style, tile);
}

/// Show engine wallpaper window (video/gradient). May cover icons.
pub fn show_engine_wallpaper(app: &AppHandle, state: &State<'_, AppState>) -> Result<(), String> {
    {
        let mut spike = state.spike.lock().unwrap();
        spike.system_wallpaper = false;
        spike.parent_kind = "layer:wallpaper_engine".into();
        spike.message = "壁纸层=引擎窗口（可能挡图标）；天气层需单独开启".into();
    }
    state.compositor.lock().unwrap().stop();
    show_surface_windows(app, state)
}

#[cfg(test)]
mod taskbar_mode_tests {
    use super::normalize_mode;

    #[test]
    fn legacy_modes_map_to_the_icon_safe_ones() {
        // These names are already written into users' configs, so they must keep
        // resolving instead of erroring out on the next start.
        for (old, new) in [
            ("clear", "key"),
            ("colorkey", "key"),
            ("blur", "keyblur"),
            ("acrylic", "keyblur"),
            ("alpha:150", "off"),
            ("alpha:90", "off"),
        ] {
            assert_eq!(normalize_mode(old).as_deref(), Ok(new), "{old}");
        }
        for same in ["off", "key", "keyblur", "hidden"] {
            assert_eq!(normalize_mode(same).as_deref(), Ok(same), "{same}");
        }
        assert!(normalize_mode("plugin-window").is_err());
    }
}
