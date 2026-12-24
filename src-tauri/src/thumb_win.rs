//! Covers through the shell's own thumbnail provider.
//!
//! `image::open` decodes a 4096×4096 JPEG pixel by pixel before it can shrink
//! it, and this crate is built as an unoptimised debug binary — eight covers
//! per second turned into eight per minute on a desktop full of 4K art, which
//! is exactly what "盒子里的文件怎么没预览图" looked like after the queue fix.
//!
//! `IShellItemImageFactory::GetImage` asks Explorer for a cover at the size we
//! want; the shell uses its own codecs (JPEG DCT scaling, WIC, video frames)
//! and hands back a bitmap of 256×144 directly. It is the same provider that
//! fills Explorer's thumbnail view, so anything the user sees as a thumbnail
//! there is available here — including formats `image` cannot decode at all
//! (webp, avif, heic, psd, mp4 posters).
//!
//! Hand-rolled COM on purpose: the interface has exactly one method past the
//! `IUnknown` slots, so a raw vtable call is smaller than pulling another
//! feature set into the `windows` crate.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use image::{Rgba, RgbaImage};

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    cx: i32,
    cy: i32,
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
    bmi_colors: [u32; 3],
}

#[repr(C)]
struct Bitmap {
    bm_type: u32,
    bm_width: i32,
    bm_height: i32,
    bm_width_bytes: i32,
    bm_planes: u16,
    bm_bits_pixel: u16,
    bm_bits: *mut c_void,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `bcc18b79-ba16-442f-80c4-8a59c30c463b`
const IID_ISHELL_ITEM_IMAGE_FACTORY: Guid = Guid {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const DIB_RGB_COLORS: u32 = 0;
const SIIGBF_BIGGERSIZEOK: u32 = 0x01;
const SIIGBF_THUMBNAILONLY: u32 = 0x08;

/// `IShellItemImageFactory::GetImage` — slot 3 after QueryInterface/AddRef/Release.
type GetImageFn =
    unsafe extern "system" fn(this: *mut c_void, size: Size, flags: u32, out: *mut *mut c_void) -> i32;
/// `IUnknown::Release`.
type ReleaseFn = unsafe extern "system" fn(this: *mut c_void) -> u32;

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(
        path: *const u16,
        bind_ctx: *mut c_void,
        riid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetObjectW(obj: *mut c_void, count: i32, out: *mut c_void) -> i32;
    fn GetDIBits(
        hdc: *mut c_void,
        hbm: *mut c_void,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        bmi: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    fn DeleteObject(obj: *mut c_void) -> i32;
}

/// COM is per-thread; the backfill runs on its own thread, so the first call
/// initialises it there. `RPC_E_CHANGED_MODE` (already initialised as MTA) is
/// not an error for our purposes — the shell call works either way.
fn ensure_com() {
    std::thread_local! {
        static INIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if INIT.with(|f| f.get()) {
        return;
    }
    unsafe {
        let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
    }
    INIT.with(|f| f.set(true));
}

/// Ask the shell for a `w`×`h` cover of `path`. `None` means the shell has no
/// thumbnail for it (or the file is gone) — the caller may fall back to its own
/// decoder.
pub fn shell_thumbnail(path: &str, w: u32, h: u32) -> Option<RgbaImage> {
    if !Path::new(path).is_file() || w == 0 || h == 0 {
        return None;
    }
    ensure_com();

    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut unk: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        SHCreateItemFromParsingName(
            wide.as_ptr(),
            std::ptr::null_mut(),
            &IID_ISHELL_ITEM_IMAGE_FACTORY,
            &mut unk,
        )
    };
    // `hr < 0` is a failure; the shell reports E_FAIL for items it cannot parse.
    if hr < 0 || unk.is_null() {
        return None;
    }

    let vtable = unsafe { *(unk as *mut *mut usize) };
    if vtable.is_null() {
        return None;
    }
    let get_image: GetImageFn = unsafe { std::mem::transmute(*(vtable.add(3)) as usize) };
    let release: ReleaseFn = unsafe { std::mem::transmute(*(vtable.add(2)) as usize) };

    let mut hbm: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        get_image(
            unk,
            Size {
                cx: w as i32,
                cy: h as i32,
            },
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
            &mut hbm,
        )
    };
    unsafe { release(unk) };
    if hr < 0 || hbm.is_null() {
        return None;
    }

    let img = unsafe { hbitmap_to_rgba(hbm) };
    unsafe {
        let _ = DeleteObject(hbm);
    }
    img
}

/// `HBITMAP` → RGBA. The shell hands back a device-dependent bitmap, so the
/// pixels have to be asked for with `GetDIBits` into a top-down 32bpp buffer.
unsafe fn hbitmap_to_rgba(hbm: *mut c_void) -> Option<RgbaImage> {
    let mut bm = Bitmap {
        bm_type: 0,
        bm_width: 0,
        bm_height: 0,
        bm_width_bytes: 0,
        bm_planes: 0,
        bm_bits_pixel: 0,
        bm_bits: std::ptr::null_mut(),
    };
    let got = GetObjectW(
        hbm,
        std::mem::size_of::<Bitmap>() as i32,
        &mut bm as *mut Bitmap as *mut c_void,
    );
    if got == 0 || bm.bm_width <= 0 || bm.bm_height <= 0 {
        return None;
    }
    let (w, h) = (bm.bm_width as u32, bm.bm_height as u32);
    // A 4000px source that ignored the size hint would cost more than it is
    // worth to shrink by hand; the caller's decoder does a better job there.
    if w > 1024 || h > 1024 {
        return None;
    }

    let mut bmi = BitmapInfo {
        bmi_header: BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: w as i32,
            bi_height: -(h as i32), // top-down
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: DIB_RGB_COLORS,
            bi_size_image: w * h * 4,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0; 3],
    };

    let mut bits = vec![0u8; (w * h * 4) as usize];
    let screen = GetDC(std::ptr::null_mut());
    let mem = CreateCompatibleDC(screen);
    let scanned = GetDIBits(
        mem,
        hbm,
        0,
        h,
        bits.as_mut_ptr() as *mut c_void,
        &mut bmi,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(mem);
    let _ = ReleaseDC(std::ptr::null_mut(), screen);
    if scanned == 0 {
        return None;
    }

    // Device bitmaps usually come back with an all-zero alpha channel; treat
    // that as "opaque" rather than rendering every cover fully transparent.
    let any_alpha = bits.chunks_exact(4).any(|p| p[3] != 0);
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let a = if any_alpha { bits[i + 3] } else { 255 };
            img.put_pixel(x, y, Rgba([bits[i + 2], bits[i + 1], bits[i], a]));
        }
    }
    Some(img)
}

#[cfg(test)]
mod tests {
    /// The shell path must beat `image::open` on a real desktop file; run with
    /// `NEXDESK_TEST_THUMB=<path>` where a file exists.
    #[test]
    fn shell_thumbnail_reads_a_desktop_file() {
        let Some(p) = std::env::var_os("NEXDESK_TEST_THUMB") else {
            return;
        };
        let img = super::shell_thumbnail(&p.to_string_lossy(), 256, 144);
        assert!(img.is_some(), "shell returned no thumbnail for {p:?}");
    }
}
