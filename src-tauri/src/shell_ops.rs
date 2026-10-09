//! Shell / file operations for desktop boxes (DeskBox parity).
//!
//! Raw FFI only — same policy as platform/windows.rs: no windows-crate
//! dependency, to avoid version conflicts with Tauri's transitive deps.

use std::path::Path;

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    const FO_MOVE: u32 = 1;
    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOERRORUI: u16 = 0x0400;
    const SW_SHOWNORMAL: i32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: isize,
        w_func: u32,
        p_from: *const u16,
        p_to: *const u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut std::ffi::c_void,
        lpsz_progress_title: *const u16,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            verb: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
        fn SHFileOperationW(op: *const ShFileOpStructW) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// SHFileOperation wants double-null-terminated multi-sz lists.
    fn wide_multi(paths: &[String]) -> Vec<u16> {
        let mut buf: Vec<u16> = Vec::new();
        for p in paths {
            buf.extend(OsStr::new(p).encode_wide());
            buf.push(0);
        }
        buf.push(0);
        buf
    }

    pub fn shell_execute(verb: &str, file: &str, params: Option<&str>) -> Result<(), String> {
        if file.trim().is_empty() {
            return Err("路径为空".into());
        }
        let verb = wide(verb);
        let file = wide(file);
        let params = wide(params.unwrap_or(""));
        let empty = wide("");
        let code = unsafe {
            ShellExecuteW(
                0,
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                empty.as_ptr(),
                SW_SHOWNORMAL,
            )
        };
        // >32 = success per Win32 docs.
        if code > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecuteW 失败 (code={code})"))
        }
    }

    /// Delete paths to the Recycle Bin (FOF_ALLOWUNDO).
    pub fn delete_to_recycle(paths: &[String]) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        for p in paths {
            if !Path::new(p).exists() {
                return Err(format!("文件不存在: {p}"));
            }
        }
        let from = wide_multi(paths);
        let op = ShFileOpStructW {
            hwnd: 0,
            w_func: FO_DELETE,
            p_from: from.as_ptr(),
            p_to: std::ptr::null(),
            f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
            f_any_operations_aborted: 0,
            h_name_mappings: std::ptr::null_mut(),
            lpsz_progress_title: std::ptr::null(),
        };
        let rc = unsafe { SHFileOperationW(&op) };
        if rc != 0 {
            return Err(format!("删除失败 (code=0x{rc:X})"));
        }
        Ok(())
    }

    pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
        let p = Path::new(path);
        if !p.exists() {
            return Err(format!("文件不存在: {path}"));
        }
        // /select highlights the item in its parent folder window.
        shell_execute("open", "explorer.exe", Some(&format!("/select,\"{path}\"")))
    }

    pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
        let p = Path::new(path);
        if !p.exists() {
            return Err(format!("文件不存在: {path}"));
        }
        let name = new_name.trim();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains(':') {
            return Err("非法文件名".into());
        }
        let parent = p
            .parent()
            .ok_or_else(|| "无父目录".to_string())?
            .to_path_buf();
        let target = parent.join(name);
        if target.exists() && target != p {
            return Err("同名文件已存在".into());
        }
        std::fs::rename(p, &target).map_err(|e| e.to_string())?;
        Ok(target.to_string_lossy().to_string())
    }

    pub fn move_paths(paths: &[String], dest_dir: &str) -> Result<usize, String> {
        let dest = PathBuf::from(dest_dir);
        if !dest.is_dir() {
            return Err(format!("目标不是目录: {dest_dir}"));
        }
        let mut moved = 0usize;
        let mut first_err: Option<String> = None;
        for src in paths {
            let p = Path::new(src);
            if !p.exists() {
                if first_err.is_none() {
                    first_err = Some(format!("文件不存在: {src}"));
                }
                continue;
            }
            let name = match p.file_name() {
                Some(n) => n.to_os_string(),
                None => continue,
            };
            let mut target = dest.join(&name);
            if target != p {
                let mut i = 1u32;
                while target.exists() {
                    let stem = Path::new(&name)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "file".into());
                    let ext = Path::new(&name)
                        .extension()
                        .map(|e| format!(".{}", e.to_string_lossy()))
                        .unwrap_or_default();
                    target = dest.join(format!("{stem}_{i}{ext}"));
                    i += 1;
                }
                if let Err(e) = std::fs::rename(p, &target) {
                    // Cross-volume: copy + remove fallback.
                    if p.is_file() {
                        if let Err(e2) =
                            std::fs::copy(p, &target).and_then(|_| std::fs::remove_file(p))
                        {
                            if first_err.is_none() {
                                first_err = Some(format!("{src}: {e} / {e2}"));
                            }
                            continue;
                        }
                    } else if first_err.is_none() {
                        first_err = Some(format!("{src}: {e}"));
                        continue;
                    }
                }
            }
            moved += 1;
        }
        match first_err {
            Some(err) if moved == 0 => Err(err),
            _ => Ok(moved),
        }
    }

    pub fn create_dir(parent: &str, name: &str) -> Result<String, String> {
        let n = name.trim();
        if n.is_empty() || n.contains('/') || n.contains('\\') || n.contains(':') {
            return Err("非法文件夹名".into());
        }
        let p = Path::new(parent).join(n);
        if p.exists() {
            return Err("同名项已存在".into());
        }
        std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        Ok(p.to_string_lossy().to_string())
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
mod imp {
    pub fn shell_execute(verb: &str, file: &str, _params: Option<&str>) -> Result<(), String> {
        Err(format!("非 Windows 暂不支持 shell ({verb} {file})"))
    }
    pub fn delete_to_recycle(_paths: &[String]) -> Result<(), String> {
        Err("非 Windows 暂不支持回收站".into())
    }
    pub fn reveal_in_explorer(_path: &str) -> Result<(), String> {
        Err("非 Windows 暂不支持".into())
    }
    pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
        let target = Path::new(path)
            .parent()
            .ok_or("无父目录")?
            .join(new_name);
        std::fs::rename(path, &target).map_err(|e| e.to_string())?;
        Ok(target.to_string_lossy().to_string())
    }
    pub fn move_paths(paths: &[String], dest_dir: &str) -> Result<usize, String> {
        let _ = PathBuf::from(dest_dir);
        let _ = paths;
        Err("非 Windows 暂不支持".into())
    }
    pub fn create_dir(parent: &str, name: &str) -> Result<String, String> {
        let p = Path::new(parent).join(name);
        std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        Ok(p.to_string_lossy().to_string())
    }
}

#[cfg(not(windows))]
pub use imp::*;

/// Unique collision-avoiding folder name for "新建文件夹" chains.
pub fn next_folder_name(parent: &str, base: &str) -> String {
    let p = Path::new(parent);
    if !p.join(base).exists() {
        return base.to_string();
    }
    for i in 2..1000 {
        let cand = format!("{base} ({i})");
        if !p.join(&cand).exists() {
            return cand;
        }
    }
    format!("{base} {}", chrono::Utc::now().timestamp_millis())
}

/// The user's real Desktop folder (handles OneDrive redirection).
pub fn known_desktop_dir() -> String {
    #[cfg(windows)]
    {
        known::known_folder_desktop().unwrap_or_else(|| {
            std::env::var("USERPROFILE")
                .map(|u| format!("{u}\\Desktop"))
                .unwrap_or_else(|_| std::env::var("PUBLIC").map(|u| format!("{u}\\Desktop")).unwrap_or_else(|_| ".".into()))
        })
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME")
            .map(|h| format!("{h}/Desktop"))
            .unwrap_or_else(|_| ".".into())
    }
}

/// The all-users desktop (`%PUBLIC%\Desktop`) — where shortcuts installed for
/// every account live, and what the panel's「公共桌面」button shows.
pub fn public_desktop_dir() -> String {
    #[cfg(windows)]
    {
        std::env::var("PUBLIC")
            .map(|p| format!("{p}\\Desktop"))
            .unwrap_or_else(|_| known_desktop_dir())
    }
    #[cfg(not(windows))]
    {
        known_desktop_dir()
    }
}

#[cfg(windows)]
mod known {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    // FOLDERID_Desktop {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}
    #[repr(C)]
    struct Guid {
        a: u32,
        b: u16,
        c: u16,
        d: [u8; 8],
    }
    const FOLDERID_DESKTOP: Guid = Guid {
        a: 0xB4BFCC3A,
        b: 0xDB2C,
        c: 0x424C,
        d: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
    };

    type Pwstr = *mut u16;

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            rfid: *const Guid,
            flags: u32,
            token: *mut std::ffi::c_void,
            ppsz_path: *mut Pwstr,
        ) -> i32;
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(pv: *mut std::ffi::c_void);
    }

    pub fn known_folder_desktop() -> Option<String> {
        unsafe {
            let mut ptr: Pwstr = std::ptr::null_mut();
            let rc = SHGetKnownFolderPath(
                &FOLDERID_DESKTOP,
                0,
                std::ptr::null_mut(),
                &mut ptr,
            );
            if rc != 0 || ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let s = OsString::from_wide(std::slice::from_raw_parts(ptr, len))
                .to_string_lossy()
                .to_string();
            CoTaskMemFree(ptr as *mut std::ffi::c_void);
            Some(s)
        }
    }
}
