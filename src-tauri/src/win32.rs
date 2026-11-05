//! Crate-wide Win32 declarations for the GDI + layered-window surface.
//!
//! Every native window module used to re-declare these exports on its own, so
//! the compiler could only ever check one copy at a time: two modules could
//! (and did) disagree about an `HDC` or a `BITMAPINFO` pointer type with no
//! error at either call site. Declaring each symbol once makes a wrong
//! signature a type error at the call instead of a silent link-time mismatch.
use std::ffi::c_void;

/// POINT. `UpdateLayeredWindow`'s `psize` is a SIZE — same two LONGs.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BlendFunction {
    pub blend_op: u8,
    pub blend_flags: u8,
    pub source_constant_alpha: u8,
    pub alpha_format: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BmiHeader {
    pub bi_size: u32,
    pub bi_width: i32,
    pub bi_height: i32,
    pub bi_planes: u16,
    pub bi_bit_count: u16,
    pub bi_compression: u32,
    pub bi_size_image: u32,
    pub bi_x_pels_per_meter: i32,
    pub bi_y_pels_per_meter: i32,
    pub bi_clr_used: u32,
    pub bi_clr_important: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bmi {
    pub bmi_header: BmiHeader,
    pub bmi_colors: [u32; 1],
}

#[link(name = "user32")]
extern "system" {
    pub fn GetDC(hwnd: isize) -> *mut c_void;
    pub fn ReleaseDC(hwnd: isize, hdc: *mut c_void) -> i32;
    pub fn UpdateLayeredWindow(
        hwnd: isize,
        hdc_dst: *mut c_void,
        ppt_dst: *const Point,
        psize: *const Point,
        hdc_src: *mut c_void,
        pt_src: *const Point,
        color: u32,
        blend: *const BlendFunction,
        flags: u32,
    ) -> i32;
    pub fn SetWindowRgn(hwnd: isize, hrgn: isize, redraw: i32) -> i32;
    pub fn InvalidateRect(hwnd: isize, rect: *const c_void, erase: i32) -> i32;
    pub fn DrawTextW(
        hdc: *mut c_void,
        text: *const u16,
        len: i32,
        rc: *mut c_void,
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    pub fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    pub fn DeleteDC(hdc: *mut c_void) -> i32;
    pub fn CreateDIBSection(
        hdc: *mut c_void,
        bmi: *const Bmi,
        usage: u32,
        bits: *mut *mut u8,
        section: isize,
        offset: u32,
    ) -> isize;
    pub fn SelectObject(hdc: *mut c_void, obj: isize) -> isize;
    pub fn DeleteObject(obj: isize) -> i32;
    pub fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    pub fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    pub fn BitBlt(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        src: *mut c_void,
        src_x: i32,
        src_y: i32,
        rop: u32,
    ) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn RegOpenKeyExW(
        hkey: isize,
        sub_key: *const u16,
        options: u32,
        sam_desired: u32,
        result: *mut isize,
    ) -> i32;
    pub fn RegQueryValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: *mut u32,
        reg_type: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        hkey: isize,
        sub_key: *const u16,
        reserved: u32,
        reg_type: u32,
        data: *const u8,
        data_len: u32,
    ) -> i32;
    pub fn RegCloseKey(hkey: isize) -> i32;
}
