//! Shell / file operations for desktop boxes (DeskBox parity).
//!
//! Raw FFI only — same policy as platform/windows.rs: no windows-crate
//! dependency, to avoid version conflicts with Tauri's transitive deps.

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOERRORUI: u16 = 0x0400;
    const SW_SHOWNORMAL: i32 = 1;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_DUPLICATE: u32 = 0x0002;
    const TOKEN_ASSIGN_PRIMARY: u32 = 0x0001;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const TOKEN_ELEVATION: u32 = 20;
    const TOKEN_INTEGRITY_LEVEL: u32 = 25;
    const SECURITY_IMPERSONATION: u32 = 2;
    const TOKEN_PRIMARY: u32 = 1;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const LOGON_WITH_PROFILE: u32 = 0x0000_0001;
    const ERROR_ELEVATION_REQUIRED: u32 = 740;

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

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: isize,
        h_std_output: isize,
        h_std_error: isize,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: isize,
        h_thread: isize,
        process_id: u32,
        thread_id: u32,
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
        fn GetShellWindow() -> isize;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32;
        fn GetSidSubAuthorityCount(sid: *mut u8) -> *mut u8;
        fn GetSidSubAuthority(sid: *mut u8, sub: u32) -> *mut u32;
        fn GetTokenInformation(
            token: isize,
            class: u32,
            buf: *mut u8,
            len: u32,
            ret: *mut u32,
        ) -> i32;
        fn DuplicateTokenEx(
            existing: isize,
            access: u32,
            attrs: *mut std::ffi::c_void,
            imp_level: u32,
            tok_type: u32,
            out: *mut isize,
        ) -> i32;
        fn CreateProcessWithTokenW(
            token: isize,
            logon_flags: u32,
            app: *const u16,
            cmd: *mut u16,
            flags: u32,
            env: *mut std::ffi::c_void,
            cwd: *const u16,
            si: *mut StartupInfoW,
            pi: *mut ProcessInformation,
        ) -> i32;
    }

    /// True when this process holds an elevated (high-integrity) token.
    fn is_elevated() -> bool {
        unsafe {
            let mut tok = 0isize;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
                return false;
            }
            let mut elevation = 0u32;
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                tok,
                TOKEN_ELEVATION,
                &mut elevation as *mut u32 as *mut u8,
                4,
                &mut ret,
            );
            CloseHandle(tok);
            ok != 0 && elevation != 0
        }
    }

    /// UIPI compares integrity levels, not the UAC elevation flag: a process
    /// can hold TokenElevation=1 and still run Medium when the exe's mandatory
    /// label caps it. Only a High IL can control High windows.
    fn is_high_il() -> bool {
        unsafe {
            let mut tok = 0isize;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
                return false;
            }
            let mut buf = [0u8; 256];
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                tok,
                TOKEN_INTEGRITY_LEVEL,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut ret,
            );
            CloseHandle(tok);
            if ok == 0 {
                return false;
            }
            // TOKEN_MANDATORY_LABEL.Label.Sid — first pointer in the buffer.
            let sid = *(buf.as_ptr() as *const *mut u8);
            if sid.is_null() {
                return false;
            }
            let count = *GetSidSubAuthorityCount(sid);
            if count == 0 {
                return false;
            }
            *GetSidSubAuthority(sid, (count - 1) as u32) >= 0x3000
        }
    }

    /// The exe manifest only elevates shell/AppInfo launches; CreateProcess
    /// paths (autostart, `cmd start`, pwsh Start-Process) land Medium, and UIPI
    /// then silently rejects every dock ShowWindow/SetForegroundWindow aimed
    /// at an elevated app. Returns true when an elevated copy is on its way
    /// and the caller must exit before it reaches the single-instance mutex.
    pub fn ensure_elevated() -> bool {
        if is_high_il() {
            return false;
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let file: Vec<u16> = OsStr::new(&exe)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let verb: Vec<u16> = OsStr::new("runas")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Marker arg: the relaunched copy skips this check (call site gates on
        // args), so a still-Medium result can never loop into another UAC.
        let args: Vec<u16> = OsStr::new("--elevated-relaunched")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dir: Vec<u16> = exe
            .parent()
            .map(|d| {
                OsStr::new(d)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect()
            })
            .unwrap_or_default();
        let r = unsafe {
            ShellExecuteW(
                0,
                verb.as_ptr(),
                file.as_ptr(),
                args.as_ptr(),
                if dir.is_empty() { std::ptr::null() } else { dir.as_ptr() },
                SW_SHOWNORMAL,
            )
        };
        if r as usize > 32 {
            crate::blog("startup: medium token -> elevated relaunch started, exiting");
            true
        } else {
            // Declined UAC (or no admin at all): stay alive unelevated rather
            // than leaving the desktop with no shell. Dock control of elevated
            // apps stays broken in that case, and the log says why.
            crate::blog(&format!(
                "startup: elevation failed (code={r} err={}), continuing unelevated",
                unsafe { GetLastError() }
            ));
            false
        }
    }

    /// Primary token of the current (unelevated) Explorer shell. Caller closes.
    fn shell_token() -> Result<isize, String> {
        unsafe {
            let hwnd = GetShellWindow();
            if hwnd == 0 {
                return Err("找不到 shell 窗口".into());
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return Err("shell 窗口没有进程".into());
            }
            let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if proc == 0 {
                return Err(format!("打开 explorer 失败 (GLE={})", GetLastError()));
            }
            let mut tok = 0isize;
            let opened = OpenProcessToken(
                proc,
                TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY,
                &mut tok,
            );
            CloseHandle(proc);
            if opened == 0 {
                return Err(format!("取 explorer 令牌失败 (GLE={})", GetLastError()));
            }
            let mut dup = 0isize;
            let dupped = DuplicateTokenEx(
                tok,
                MAXIMUM_ALLOWED,
                std::ptr::null_mut(),
                SECURITY_IMPERSONATION,
                TOKEN_PRIMARY,
                &mut dup,
            );
            CloseHandle(tok);
            if dupped == 0 {
                return Err(format!("复制 explorer 令牌失败 (GLE={})", GetLastError()));
            }
            Ok(dup)
        }
    }

    fn spawn_with_token(
        token: isize,
        exe: &str,
        args: &str,
        cwd: Option<&str>,
    ) -> Result<(), String> {
        let app = wide(exe);
        // argv[0] must be the exe itself. Handing CreateProcessWithTokenW a bare
        // argument list ("<file>") silently shifts every argument by one — the
        // child's argv[1] becomes empty — and explorer.exe answers by opening a
        // folder instead of the file.
        let cmdline = if args.trim().is_empty() {
            format!("\"{exe}\"")
        } else {
            format!("\"{exe}\" {args}")
        };
        let mut cmd: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
        let dir = cwd.map(wide);
        let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<StartupInfoW>() as u32;
        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessWithTokenW(
                token,
                LOGON_WITH_PROFILE,
                app.as_ptr(),
                cmd.as_mut_ptr(),
                0,
                std::ptr::null_mut(),
                dir.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null()),
                &mut si,
                &mut pi,
            )
        };
        if ok == 0 {
            let gle = unsafe { GetLastError() };
            if gle == ERROR_ELEVATION_REQUIRED {
                return Err("目标要求管理员".into());
            }
            return Err(format!("CreateProcessWithTokenW 失败 (GLE={gle})"));
        }
        unsafe {
            CloseHandle(pi.h_thread);
            CloseHandle(pi.h_process);
        }
        Ok(())
    }

    /// Start `file` the way Explorer would: with the shell's medium-integrity
    /// token. A child of this elevated process otherwise inherits the high
    /// token, and Windows blocks drag-and-drop from Explorer into elevated
    /// windows (UIPI) — the app would never accept a dropped file again.
    fn launch_as_shell(file: &str, params: Option<&str>) -> Result<(), String> {
        let path = Path::new(file);
        let is_exe = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        crate::blog(&format!(
            "shell_ops: launch_as_shell '{file}' exe={is_exe} params={params:?}"
        ));
        let token = shell_token()?;
        let res = if is_exe {
            let cwd = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_string_lossy().to_string());
            spawn_with_token(token, file, params.unwrap_or(""), cwd.as_deref())
        } else if path.is_dir() {
            let explorer = system_exe("explorer.exe");
            spawn_with_token(token, &explorer, &format!("\"{file}\""), None)
        } else {
            // NOT explorer.exe for files: a *file* argument makes explorer reveal
            // its folder instead of running it, so every .lnk tile in the
            // launchpad popped C:\Users\Public\Desktop\App open. ShellExec_RunDLL is a real
            // ShellExecute — shortcuts and associations resolve — and rundll32
            // gives us a medium-integrity host to run it in.
            let rundll = system_exe("rundll32.exe");
            spawn_with_token(
                token,
                &rundll,
                &format!("shell32.dll,ShellExec_RunDLL \"{file}\""),
                None,
            )
        };
        unsafe {
            CloseHandle(token);
        }
        crate::blog(&format!("shell_ops: launch_as_shell result {res:?}"));
        res
    }

    fn system_exe(name: &str) -> String {
        std::env::var("WINDIR")
            .map(|w| format!("{w}\\System32\\{name}"))
            .unwrap_or_else(|_| name.to_string())
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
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
        if verb.eq_ignore_ascii_case("open") && is_elevated() {
            match launch_as_shell(file, params) {
                Ok(()) => return Ok(()),
                // A program that really needs admin (manifest or RUNASADMIN)
                // refuses the medium token — fall through to the old path.
                Err(e) => crate::blog(&format!("shell_ops: 降权启动失败，回退 ShellExecuteW ({file}): {e}")),
            }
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
        shell_execute(
            "open",
            &system_exe("explorer.exe"),
            Some(&format!("/select,\"{path}\"")),
        )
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
    pub fn ensure_elevated() -> bool {
        false
    }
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
        let target = Path::new(path).parent().ok_or("无父目录")?.join(new_name);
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

/// The user's real Desktop folder (handles OneDrive redirection).
pub fn known_desktop_dir() -> String {
    #[cfg(windows)]
    {
        known::known_folder_desktop().unwrap_or_else(|| {
            std::env::var("USERPROFILE")
                .map(|u| format!("{u}\\Desktop"))
                .unwrap_or_else(|_| {
                    std::env::var("PUBLIC")
                        .map(|u| format!("{u}\\Desktop"))
                        .unwrap_or_else(|_| ".".into())
                })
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
            let rc = SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, std::ptr::null_mut(), &mut ptr);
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
