//! A resize *preview* for desktop boxes that never touches the WebView.
//!
//! Resizing a box window on this machine is only cheap one way: shrinking just
//! clips the existing composition surface, while *growing* makes WebView2 throw
//! that surface away and allocate a bigger one — hundreds of milliseconds per
//! step. That is why dragging a box outwards stuttered no matter how the frame
//! rate was throttled or how the tile grid was frozen.
//!
//! So the drag no longer resizes the window at all. It draws a three-pixel
//! outline in a layered, colour-keyed popup that follows the cursor (cheap GDI
//! fill, the same trick the weather overlay uses), and the real box window is
//! set to its final size exactly once, on mouse-up. The box content stands
//! still during the drag, which is what every native window manager does too.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

type Handle = *mut c_void;

const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_POPUP: u32 = 0x8000_0000;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const HWND_TOPMOST: Handle = -1isize as Handle;
const LWA_COLORKEY: u32 = 0x0000_0001;
const VK_LBUTTON: i32 = 0x01;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_NCHITTEST: u32 = 0x0084;
const HTTRANSPARENT: isize = -1;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
    small_icon: Handle,
}

#[repr(C)]
struct Pt {
    x: i32,
    y: i32,
}

#[repr(C)]
struct RectL {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Handle;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn DefWindowProcW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
    fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn SetLayeredWindowAttributes(hwnd: Handle, key: u32, alpha: u8, flags: u32) -> i32;
    fn GetCursorPos(p: *mut Pt) -> i32;
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn GetWindowRect(hwnd: Handle, r: *mut RectL) -> i32;
    fn GetDC(hwnd: Handle) -> Handle;
    fn ReleaseDC(hwnd: Handle, dc: Handle) -> i32;
    fn GetClientRect(hwnd: Handle, r: *mut RectL) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(obj: Handle) -> i32;
    fn FillRect(dc: Handle, r: *const RectL, brush: Handle) -> i32;
}

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

/// The colour that the compositor treats as a hole. Magenta is a colour no real
/// UI here uses, so a stray pixel can never punch through by accident.
const KEY: u32 = 0x00FF_00FF;

unsafe extern "system" fn wnd_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        // Every pixel is painted by `paint()`; the default handler would erase
        // the client to a system brush and flicker the outline away.
        WM_PAINT | WM_ERASEBKGND => 0,
        // Never intercept a click: this window exists only to show a ring.
        WM_NCHITTEST => HTTRANSPARENT,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn class_atom() -> u16 {
    static ATOM: OnceLock<u16> = OnceLock::new();
    *ATOM.get_or_init(|| {
        let name: Vec<u16> = "NextDesktopResizeGhost\0".encode_utf16().collect();
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            wnd_proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance: std::ptr::null_mut(),
            icon: std::ptr::null_mut(),
            cursor: std::ptr::null_mut(),
            background: std::ptr::null_mut(),
            menu_name: std::ptr::null(),
            class_name: name.as_ptr(),
            small_icon: std::ptr::null_mut(),
        };
        unsafe { RegisterClassExW(&wc) }
    })
}

/// Four thin bands following a `w x h` rectangle, i.e. a ring whose interior
/// stays untouched.
unsafe fn bands(dc: Handle, w: i32, h: i32, ring: i32, brush: Handle) {
    let edges = [
        RectL { left: 0, top: 0, right: w, bottom: ring },
        RectL { left: 0, top: h - ring, right: w, bottom: h },
        RectL { left: 0, top: 0, right: ring, bottom: h },
        RectL { left: w - ring, top: 0, right: w, bottom: h },
    ];
    for e in edges.iter() {
        FillRect(dc, e, brush);
    }
}

/// Repaint only what changed: the strip of newly exposed client area, the ring
/// at the old rectangle (erased back to the key colour) and the ring at the
/// new one. Filling the *whole* client every frame pushed a few megabytes to
/// the compositor 120 times a second, which made the whole desktop stutter —
/// the ring is O(perimeter), so the cost no longer scales with the box size.
unsafe fn repaint(
    hwnd: Handle,
    key: Handle,
    ring_brush: Handle,
    ring_px: i32,
    old: (i32, i32),
    new: (i32, i32),
) {
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return;
    }
    let (ow, oh) = old;
    let (nw, nh) = new;
    if nw > ow || nh > oh {
        let grown = [
            RectL { left: ow, top: 0, right: nw, bottom: nh },
            RectL { left: 0, top: oh, right: ow, bottom: nh },
        ];
        for e in grown.iter() {
            FillRect(dc, e, key);
        }
    }
    bands(dc, ow, oh, ring_px, key);
    bands(dc, nw, nh, ring_px, ring_brush);
    ReleaseDC(hwnd, dc);
}

/// Start a ghost resize for the calling box window. Returns immediately; the
/// thread finishes on mouse-up and applies the final size on the main thread.
pub fn start(app: AppHandle, window: tauri::WebviewWindow) {
    let label = window.label().to_string();
    let hwnd = match window.hwnd() {
        Ok(h) => h,
        Err(e) => {
            crate::blog(&format!("resize ghost: hwnd failed ({e}) label={label}"));
            return;
        }
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let Some(id) = label.strip_prefix("box-") else {
        crate::blog(&format!("resize ghost: not a box window ({label})"));
        return;
    };
    let id = id.to_string();

    let mut start_rc = RectL {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut cur = Pt { x: 0, y: 0 };
    unsafe {
        if GetWindowRect(hwnd.0 as Handle, &mut start_rc) == 0 || GetCursorPos(&mut cur) == 0 {
            crate::blog("resize ghost: GetWindowRect/GetCursorPos failed");
            return;
        }
    }
    let (sx, sy) = (cur.x, cur.y);
    let (ox, oy) = (start_rc.left, start_rc.top);
    let (ow, oh) = (start_rc.right - start_rc.left, start_rc.bottom - start_rc.top);
    crate::blog(&format!("resize ghost: start {label} {ow}x{oh}@{ox},{oy}"));

    std::thread::spawn(move || {
        // Must own the CreateWindowExW and every later SetWindowPos + paint:
        // a layered window painted from another thread never shows.
        let atom = class_atom();
        if atom == 0 {
            return;
        }
        let class: Vec<u16> = "NextDesktopResizeGhost\0".encode_utf16().collect();
        let title: Vec<u16> = "NextDesktopResize\0".encode_utf16().collect();
        let ghost = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                ox,
                oy,
                ow,
                oh,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ghost.is_null() {
            crate::blog("resize ghost: CreateWindowExW failed");
            return;
        }
        let (fill, ring) = unsafe {
            (
                CreateSolidBrush(KEY),
                CreateSolidBrush(rgb(120, 176, 255)),
            )
        };
        unsafe {
            SetLayeredWindowAttributes(ghost, KEY, 255, LWA_COLORKEY);
            SetWindowPos(
                ghost,
                HWND_TOPMOST,
                ox,
                oy,
                ow,
                oh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            repaint(ghost, fill, ring, 3, (ow, oh), (ow, oh));
        }

        let (mut w, mut h) = (ow, oh);
        let mut frames = 0u32;
        let mut worst_ms = 0f64;
        let started = std::time::Instant::now();
        loop {
            if unsafe { GetAsyncKeyState(VK_LBUTTON) } & -0x8000i16 == 0 {
                break;
            }
            let mut p = Pt { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } != 0 {
                let nw = (ow + (p.x - sx)).max((220.0 * scale) as i32);
                let nh = (oh + (p.y - sy)).max((110.0 * scale) as i32);
                if (nw, nh) != (w, h) {
                    let t = std::time::Instant::now();
                    unsafe {
                        SetWindowPos(
                            ghost,
                            HWND_TOPMOST,
                            ox,
                            oy,
                            nw,
                            nh,
                            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                        );
                        repaint(ghost, fill, ring, 3, (w, h), (nw, nh));
                    }
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    worst_ms = worst_ms.max(ms);
                    frames += 1;
                    w = nw;
                    h = nh;
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        // One line per drag: how many size steps, the worst single step and the
        // overall loop time. If these numbers are small the outline itself is
        // free and the stutter is coming from somewhere else entirely.
        crate::blog(&format!(
            "resize ghost: frames={frames} worst={worst_ms:.2}ms loop={:.0}ms",
            started.elapsed().as_secs_f64() * 1000.0
        ));
        unsafe {
            DestroyWindow(ghost);
            DeleteObject(fill);
            DeleteObject(ring);
        }

        // One real resize, once, on the thread that owns the window.
        let lw = w as f64 / scale;
        let lh = h as f64 / scale;
        let app2 = app.clone();
        let id2 = id.clone();
        let _ = app.run_on_main_thread(move || {
            // Persist only. The *page* performs the actual `setSize`: when the
            // HWND is resized from Rust, WebView2 keeps painting at the old
            // surface size until something invalidates it, and the box showed
            // as a half-drawn plate. A setSize issued from the page comes
            // through the webview's own resize path, which repaints.
            let mut file = crate::desktop_boxes::load_boxes();
            if let Some(b) = file.boxes.iter_mut().find(|b| b.id == id2) {
                b.w = lw.max(220.0);
                b.h = lh.max(150.0);
            }
            if let Err(e) = crate::desktop_boxes::save_boxes(&file) {
                crate::blog(&format!("resize ghost: save failed: {e}"));
            }
            let _ = app2.emit(
                "boxes://resized",
                serde_json::json!({ "id": id2, "w": lw, "h": lh }),
            );
            crate::blog(&format!("resize ghost: done {lw:.0}x{lh:.0}"));
        });
    });
}

