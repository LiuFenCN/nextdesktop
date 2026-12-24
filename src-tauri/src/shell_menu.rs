//! Native shell context-menu verbs for desktop boxes.
//!
//! The box's self-drawn glass menu used to *replace* the Windows file menu, so
//! every shell verb (Open with, Send to, Properties, 7-Zip, …) was lost. This
//! module reads the real `IContextMenu` the shell builds for a path and returns
//! it as a serializable tree the frontend can merge into the glass menu, then
//! invokes the chosen verb through the shell itself — so dialogs and shell
//! extensions behave exactly as in Explorer.
//!
//! Unlike shell_ops.rs (raw FFI), this uses the `windows` crate's COM wrappers.
//! That crate is already in the tree at 0.61.3 via webview2-com, so requesting
//! 0.61 unifies with the same copy rather than adding a conflicting version.

use serde::Serialize;

/// One entry of the native context menu. `children` non-empty = a submenu
/// (Open with / Send to). `offset` is the command id minus the query base and
/// is the invoke key for shell-extension verbs that have no canonical name.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NativeVerb {
    pub offset: u32,
    pub verb: String,
    pub label: String,
    pub separator: bool,
    pub disabled: bool,
    pub children: Vec<NativeVerb>,
}

#[cfg(windows)]
mod imp {
    use super::NativeVerb;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::core::{Interface, PCSTR, PCWSTR, PSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        ILCreateFromPathW, ILFree, IContextMenu, IContextMenu2, IContextMenu3, IShellFolder,
        SHBindToParent, CMINVOKECOMMANDINFO, CMF_NORMAL, GCS_VERBW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetForegroundWindow, GetMenuItemCount, GetMenuItemInfoW,
        GetMenuStringW, GetSubMenu, HMENU, MENUITEMINFOW, MENU_ITEM_MASK, MF_BYPOSITION,
        MFS_DISABLED, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_SUBMENU,
        WM_INITMENUPOPUP,
    };

    const ID_FIRST: u32 = 1;
    const ID_LAST: u32 = 0x7FFF;
    const SW_SHOWNORMAL: i32 = 1;

    /// STA init guard. Some shell extensions (Open with / Send to) require an
    /// apartment. S_OK/S_FALSE => we own it and must uninit; RPC_E_CHANGED_MODE
    /// => the thread is already MTA, leave it (shell verbs still work there).
    struct ComInit(bool);
    impl ComInit {
        fn new() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            ComInit(hr.is_ok())
        }
    }
    impl Drop for ComInit {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Build the shell's IContextMenu for `path`, run `f`, then release everything
    /// in the right order (COM objects, then the PIDL, then COM uninit).
    fn with_file_menu<T>(
        path: &str,
        f: impl FnOnce(&IContextMenu) -> Result<T, String>,
    ) -> Result<T, String> {
        let _com = ComInit::new();
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            if pidl.is_null() {
                return Err(format!("无法解析路径: {path}"));
            }
            let result = (|| {
                let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
                let parent: IShellFolder = SHBindToParent(pidl, Some(&mut child))
                    .map_err(|e| format!("SHBindToParent 失败: {e}"))?;
                let ctx: IContextMenu = parent
                    .GetUIObjectOf(HWND(std::ptr::null_mut()), &[child as *const ITEMIDLIST], None)
                    .map_err(|e| format!("GetUIObjectOf 失败: {e}"))?;
                f(&ctx)
            })();
            ILFree(Some(pidl));
            result
        }
    }

    /// Strip the `&` accelerator markers Windows embeds in menu labels
    /// ("打开方式(&H)" -> "打开方式(H)"); "&&" is a literal ampersand.
    fn clean_label(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '&' {
                if it.peek() == Some(&'&') {
                    out.push('&');
                    it.next();
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Canonical verb ("open", "properties", …) via GCS_VERBW, or "" when the
    /// item is a shell extension with no name. The buffer is WCHAR despite the
    /// PSTR signature — GetCommandString is type-punned by flag.
    unsafe fn command_verb(ctx: &IContextMenu, offset: u32) -> String {
        let mut buf = [0u16; 256];
        let res = ctx.GetCommandString(
            offset as usize,
            GCS_VERBW,
            None,
            PSTR(buf.as_mut_ptr() as *mut u8),
            buf.len() as u32,
        );
        if res.is_err() {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    /// Populate a submenu (Open with / Send to) the way Explorer does: send
    /// WM_INITMENUPOPUP through IContextMenu3 (preferred) or IContextMenu2.
    unsafe fn init_submenu(
        sub: HMENU,
        ctx2: Option<&IContextMenu2>,
        ctx3: Option<&IContextMenu3>,
    ) {
        let wp = WPARAM(sub.0 as usize);
        let lp = LPARAM(0);
        if let Some(c3) = ctx3 {
            let _ = c3.HandleMenuMsg2(WM_INITMENUPOPUP, wp, lp, None);
        } else if let Some(c2) = ctx2 {
            let _ = c2.HandleMenuMsg(WM_INITMENUPOPUP, wp, lp);
        }
    }

    unsafe fn walk_menu(
        hmenu: HMENU,
        ctx: &IContextMenu,
        ctx2: Option<&IContextMenu2>,
        ctx3: Option<&IContextMenu3>,
    ) -> Vec<NativeVerb> {
        let mut out = Vec::new();
        let count = GetMenuItemCount(Some(hmenu));
        if count < 0 {
            return out;
        }
        for pos in 0..count {
            let mut mii: MENUITEMINFOW = std::mem::zeroed();
            mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            mii.fMask = MENU_ITEM_MASK(MIIM_FTYPE.0 | MIIM_STATE.0 | MIIM_ID.0 | MIIM_SUBMENU.0);
            if GetMenuItemInfoW(hmenu, pos as u32, true, &mut mii).is_err() {
                continue;
            }
            if mii.fType.0 == MFT_SEPARATOR.0 {
                out.push(NativeVerb {
                    offset: 0,
                    verb: String::new(),
                    label: String::new(),
                    separator: true,
                    disabled: false,
                    children: Vec::new(),
                });
                continue;
            }
            let mut buf = [0u16; 512];
            let n = GetMenuStringW(hmenu, pos as u32, Some(&mut buf), MF_BYPOSITION);
            let label = if n > 0 {
                clean_label(&String::from_utf16_lossy(&buf[..n as usize]))
            } else {
                String::new()
            };
            let disabled = (mii.fState.0 & MFS_DISABLED.0) != 0;
            let offset = mii.wID.wrapping_sub(ID_FIRST);
            let verb = command_verb(ctx, offset);
            let sub = mii.hSubMenu;
            let children = if !sub.0.is_null() {
                init_submenu(sub, ctx2, ctx3);
                walk_menu(sub, ctx, ctx2, ctx3)
            } else {
                Vec::new()
            };
            out.push(NativeVerb { offset, verb, label, separator: false, disabled, children });
        }
        out
    }

    /// Re-initialize every submenu so extension command offsets match the
    /// extraction pass (the shell assigns lazy ids on WM_INITMENUPOPUP).
    unsafe fn init_all_submenus(
        hmenu: HMENU,
        ctx2: Option<&IContextMenu2>,
        ctx3: Option<&IContextMenu3>,
    ) {
        let count = GetMenuItemCount(Some(hmenu));
        if count < 0 {
            return;
        }
        for pos in 0..count {
            let sub = GetSubMenu(hmenu, pos);
            if !sub.0.is_null() {
                init_submenu(sub, ctx2, ctx3);
                init_all_submenus(sub, ctx2, ctx3);
            }
        }
    }

    /// The full native verb tree for `path` (top level + expanded submenus).
    pub fn context_verbs(path: &str) -> Result<Vec<NativeVerb>, String> {
        if let Some(v) = cached(path) {
            return Ok(v);
        }
        let verbs = with_file_menu(path, |ctx| unsafe {
            let hmenu = CreatePopupMenu().map_err(|e| format!("CreatePopupMenu 失败: {e}"))?;
            let ctx2 = ctx.cast::<IContextMenu2>().ok();
            let ctx3 = ctx.cast::<IContextMenu3>().ok();
            let _ = ctx.QueryContextMenu(hmenu, 0, ID_FIRST, ID_LAST, CMF_NORMAL);
            let verbs = walk_menu(hmenu, ctx, ctx2.as_ref(), ctx3.as_ref());
            let _ = DestroyMenu(hmenu);
            Ok(verbs)
        })?;
        store(path, &verbs);
        Ok(verbs)
    }

    /// One extraction is a full COM round-trip and may load shell extensions:
    /// measured at 30–80 ms, which the menu showed as "正在读取系统菜单…". The
    /// same handful of paths gets opened over and over (launchpad tiles, the
    /// folder behind a box), so the tree is memoised per path. Two minutes is
    /// long enough that re-opening is instant and short enough that a fresh
    /// install or association change shows up on the next open.
    const CACHE_TTL: Duration = Duration::from_secs(120);
    const CACHE_MAX: usize = 64;

    struct CacheEntry {
        at: Instant,
        verbs: Vec<NativeVerb>,
    }

    fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
        static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn cached(path: &str) -> Option<Vec<NativeVerb>> {
        let mut g = cache().lock().ok()?;
        let fresh = g.get(path)?.at.elapsed() < CACHE_TTL;
        if !fresh {
            g.remove(path);
            return None;
        }
        g.get(path).map(|e| e.verbs.clone())
    }

    fn store(path: &str, verbs: &[NativeVerb]) {
        let Ok(mut g) = cache().lock() else {
            return;
        };
        g.retain(|_, e| e.at.elapsed() < CACHE_TTL);
        if g.len() >= CACHE_MAX {
            if let Some(oldest) = g.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone()) {
                g.remove(&oldest);
            }
        }
        g.insert(
            path.to_string(),
            CacheEntry {
                at: Instant::now(),
                verbs: verbs.to_vec(),
            },
        );
    }

    /// A verb can change what the menu says next time ("打开方式" reassigns the
    /// default program, a rename changes the label, …), so the entry is
    /// dropped after every invoke instead of waiting out the TTL.
    fn forget(path: &str) {
        if let Ok(mut g) = cache().lock() {
            g.remove(path);
        }
    }

    /// Invoke a verb by canonical name (stable) or, for unnamed shell
    /// extensions, by command offset against a freshly re-queried menu.
    pub fn invoke_verb(path: &str, offset: u32, verb: &str) -> Result<(), String> {
        forget(path);
        with_file_menu(path, |ctx| unsafe {
            let hmenu = CreatePopupMenu().map_err(|e| format!("CreatePopupMenu 失败: {e}"))?;
            let ctx2 = ctx.cast::<IContextMenu2>().ok();
            let ctx3 = ctx.cast::<IContextMenu3>().ok();
            let _ = ctx.QueryContextMenu(hmenu, 0, ID_FIRST, ID_LAST, CMF_NORMAL);
            init_all_submenus(hmenu, ctx2.as_ref(), ctx3.as_ref());
            let result = (|| {
                let ansi = if verb.is_empty() {
                    None
                } else {
                    Some(std::ffi::CString::new(verb).map_err(|_| "verb 含 NUL".to_string())?)
                };
                let mut info: CMINVOKECOMMANDINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32;
                info.hwnd = GetForegroundWindow();
                info.nShow = SW_SHOWNORMAL;
                info.lpVerb = match &ansi {
                    Some(c) => PCSTR(c.as_ptr() as *const u8),
                    // MAKEINTRESOURCEA(offset): low word = command offset.
                    None => PCSTR(offset as usize as *const u8),
                };
                ctx.InvokeCommand(&info).map_err(|e| format!("InvokeCommand 失败: {e}"))
            })();
            let _ = DestroyMenu(hmenu);
            result
        })
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
mod imp {
    use super::NativeVerb;
    pub fn context_verbs(_path: &str) -> Result<Vec<NativeVerb>, String> {
        Ok(Vec::new())
    }
    pub fn invoke_verb(_path: &str, _offset: u32, _verb: &str) -> Result<(), String> {
        Err("非 Windows 暂不支持系统菜单".into())
    }
}

#[cfg(not(windows))]
pub use imp::*;

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn extracts_native_verbs_for_a_real_file() {
        // target/ rather than %TEMP%: CI sandboxes may deny the injected temp.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("ctxmenu-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("probe.txt");
        std::fs::write(&file, b"hello").unwrap();
        let path = file.to_string_lossy().to_string();

        let verbs = context_verbs(&path).expect("extract verbs");
        let labeled = verbs.iter().filter(|v| !v.separator && !v.label.is_empty()).count();
        assert!(labeled > 0, "no labeled verbs: {verbs:?}");
        let canonical: Vec<&str> = verbs.iter().map(|v| v.verb.as_str()).collect();
        assert!(canonical.contains(&"open"), "missing 'open': {canonical:?}");
        assert!(canonical.contains(&"properties"), "missing 'properties': {canonical:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}