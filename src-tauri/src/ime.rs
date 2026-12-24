//! Input-method list and switch behind the dock's IME key.
//!
//! The key used to fire Win+Space and let Windows draw its own switcher in the
//! corner — a different material from the panels we draw ourselves, and silent
//! about what it changed. This is the data behind our own flyout: the keyboard
//! layouts / IMEs loaded for this desktop, which one the app in front is using,
//! and how to hand it another.
//!
//! The list is the TSF profile set (`ITfInputProcessorProfileMgr::EnumProfiles`),
//! which is what Win+Space actually shows: it carries both plain keyboard
//! layouts and TSF text services (微软拼音 / WeType / third-party IMEs). The old
//! legacy `GetKeyboardLayoutList` preload only ever returned the couple of
//! keyboard layouts, so TSF-only IMEs were missing from the flyout. TSF is COM,
//! so it needs an apartment; if COM or the profile manager is unavailable we
//! fall back to the legacy preload rather than showing an empty list.

#![cfg(windows)]

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::Interface;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
    TF_INPUTPROCESSORPROFILE, TF_IPP_FLAG_ENABLED, TF_PROFILETYPE_INPUTPROCESSOR,
    TF_PROFILETYPE_KEYBOARDLAYOUT,
};

type Hkl = isize;

#[link(name = "user32")]
extern "system" {
    fn GetKeyboardLayoutList(nbuff: i32, lplist: *mut Hkl) -> i32;
    fn GetKeyboardLayout(idthread: u32) -> Hkl;
    fn ActivateKeyboardLayout(hkl: Hkl, flags: u32) -> Hkl;
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
}

#[link(name = "imm32")]
extern "system" {
    fn ImmGetDescriptionW(hkl: Hkl, buf: *mut u16, buflen: u32) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocaleInfoW(locale: u32, lctype: u32, buf: *mut u16, cch: i32) -> i32;
}

const KLF_ACTIVATE: u32 = 1;
const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;
const LOCALE_SLANGUAGE: u32 = 2;

/// The window the user was in when they clicked the dock key. The flyout takes
/// focus the moment it opens, so by the time the page asks for the list the
/// foreground window is *us* — reading the layout then would mark NextDesktop's own
/// input method as current and switch the wrong window. The dock records the
/// real target before opening the panel.
static TARGET: AtomicIsize = AtomicIsize::new(0);

pub fn remember_foreground() {
    let fg = unsafe { GetForegroundWindow() };
    TARGET.store(fg, Ordering::SeqCst);
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeEntry {
    /// Opaque handle handed back verbatim to `select`.
    pub id: String,
    /// IME description when there is one ("微软拼音"), else the language name.
    pub name: String,
    /// The language name, for the secondary line.
    pub lang: String,
    pub current: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeStatus {
    pub entries: Vec<ImeEntry>,
}

/// What `select` needs to re-activate an entry. Kept in a side table keyed by the
/// opaque id so the flyout never has to parse GUIDs back out of a string.
#[derive(Clone, Copy)]
struct StoredProfile {
    kind: u32,
    langid: u16,
    clsid: windows_core::GUID,
    guid: windows_core::GUID,
    hkl: Hkl,
    hkl_sub: Hkl,
}

static PROFILES: Mutex<Vec<(String, StoredProfile)>> = Mutex::new(Vec::new());

/// STA init guard, same contract as shell_menu: S_OK/S_FALSE => we own it and
/// must uninit; RPC_E_CHANGED_MODE => the thread is already MTA, leave it.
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

fn wide_to_string(buf: &[u16], len: usize) -> String {
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

fn locale_lang(langid: u32) -> String {
    let mut lbuf = [0u16; 256];
    let llen = unsafe { GetLocaleInfoW(langid, LOCALE_SLANGUAGE, lbuf.as_mut_ptr(), 256) };
    // GetLocaleInfoW counts the trailing NUL.
    wide_to_string(&lbuf, (llen as usize).saturating_sub(1))
}

fn imm_desc(hkl: Hkl) -> String {
    let mut dbuf = [0u16; 256];
    let dlen = unsafe { ImmGetDescriptionW(hkl, dbuf.as_mut_ptr(), 256) };
    wide_to_string(&dbuf, dlen as usize)
}

/// One COM scope: enumerate every TSF profile (with its description) plus the
/// currently active one. `None` when COM / the profile manager is unavailable.
fn tsf_list() -> Option<(Vec<(TF_INPUTPROCESSORPROFILE, String)>, Option<TF_INPUTPROCESSORPROFILE>)> {
    let _com = ComInit::new();
    let profiles: ITfInputProcessorProfiles = unsafe {
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).ok()?
    };
    let mgr: ITfInputProcessorProfileMgr = profiles.cast().ok()?;
    let enumerator = unsafe { mgr.EnumProfiles(0).ok()? };

    let mut out = Vec::new();
    loop {
        let mut buf: [TF_INPUTPROCESSORPROFILE; 1] = unsafe { std::mem::zeroed() };
        let mut fetched = 0u32;
        let hr = unsafe { enumerator.Next(&mut buf, &mut fetched) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        let p = buf[0];
        let desc = if p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR {
            unsafe {
                profiles
                    .GetLanguageProfileDescription(&p.clsid, p.langid, &p.guidProfile)
                    .map(|b| b.to_string())
                    .unwrap_or_default()
            }
        } else {
            String::new()
        };
        out.push((p, desc));
    }

    let null: windows_core::GUID = unsafe { std::mem::zeroed() };
    let mut active: TF_INPUTPROCESSORPROFILE = unsafe { std::mem::zeroed() };
    let active = unsafe { mgr.GetActiveProfile(&null, &mut active) }
        .ok()
        .map(|_| active);
    Some((out, active))
}

/// True for Windows' own pen/touch correction profile, in either shipped
/// language. Matched by name because that is what the list shows: the same
/// entry is "触控输入更正" on a Chinese system and "Touch Input Correction"
/// on an English one.
fn is_touch_correction(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.contains("触控")
        || lower.contains("touch input correction")
        || lower.contains("touch keyboard")
}

pub fn status() -> ImeStatus {
    let fg = TARGET.load(Ordering::SeqCst);
    let tid = if fg != 0 {
        unsafe { GetWindowThreadProcessId(fg, std::ptr::null_mut()) }
    } else {
        0
    };
    let current_hkl = unsafe { GetKeyboardLayout(tid) };

    let mut entries = Vec::new();
    let mut stored = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if let Some((profs, active)) = tsf_list() {
        for (p, desc) in profs {
            if p.dwFlags & TF_IPP_FLAG_ENABLED == 0 {
                continue;
            }
            let lang = locale_lang(p.langid as u32);
            let (id, name, current, sp) = if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT {
                let hkl = p.hkl.0 as Hkl;
                if !seen.insert(format!("k:{:x}", hkl as u64)) {
                    continue;
                }
                let d = imm_desc(hkl);
                let name = if d.is_empty() { lang.clone() } else { d };
                (
                    format!("{:x}", hkl as u64),
                    name,
                    hkl == current_hkl,
                    StoredProfile {
                        kind: p.dwProfileType,
                        langid: p.langid,
                        clsid: p.clsid,
                        guid: p.guidProfile,
                        hkl,
                        hkl_sub: p.hklSubstitute.0 as Hkl,
                    },
                )
            } else if p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR {
                let key = format!("t:{:?}:{:?}:{}", p.clsid, p.guidProfile, p.langid);
                if !seen.insert(key) {
                    continue;
                }
                let name = if desc.is_empty() { lang.clone() } else { desc };
                let current = active
                    .map(|a| a.clsid == p.clsid && a.guidProfile == p.guidProfile && a.langid == p.langid)
                    .unwrap_or(false);
                (
                    format!("tsf:{}", stored.len()),
                    name,
                    current,
                    StoredProfile {
                        kind: p.dwProfileType,
                        langid: p.langid,
                        clsid: p.clsid,
                        guid: p.guidProfile,
                        hkl: p.hkl.0 as Hkl,
                        hkl_sub: p.hklSubstitute.0 as Hkl,
                    },
                )
            } else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            // Windows registers its pen/touch correction profile as a TIP too
            // ("触控输入更正" / "Touch Input Correction"). It is not an input
            // method anyone picks from a dock — it fires on its own when a pen
            // or touch digitizer is present — so it never belongs in this list.
            if is_touch_correction(&name) {
                continue;
            }
            stored.push((id.clone(), sp));
            entries.push(ImeEntry { id, name, lang, current });
        }
    } else {
        // Legacy preload fallback: only keyboard layouts, but better than empty.
        let n = unsafe { GetKeyboardLayoutList(0, std::ptr::null_mut()) };
        if n > 0 {
            let mut hkls = vec![0isize; n as usize];
            let got = unsafe { GetKeyboardLayoutList(n, hkls.as_mut_ptr()) };
            for &hkl in hkls.iter().take(got.max(0) as usize) {
                let langid = (hkl as u32) & 0xFFFF;
                let lang = locale_lang(langid);
                let d = imm_desc(hkl);
                let name = if d.is_empty() { lang.clone() } else { d };
                if name.is_empty() {
                    continue;
                }
                let id = format!("{:x}", hkl as u64);
                stored.push((
                    id.clone(),
                    StoredProfile {
                        kind: TF_PROFILETYPE_KEYBOARDLAYOUT,
                        langid: langid as u16,
                        clsid: unsafe { std::mem::zeroed() },
                        guid: unsafe { std::mem::zeroed() },
                        hkl,
                        hkl_sub: hkl,
                    },
                ));
                entries.push(ImeEntry { id, name, lang, current: hkl == current_hkl });
            }
        }
    }

    if let Ok(mut slot) = PROFILES.lock() {
        *slot = stored;
    }
    entries.sort_by(|a, b| b.current.cmp(&a.current).then(a.name.cmp(&b.name)));
    ImeStatus { entries }
}

/// Activate `id` for this thread and ask the recorded foreground window to take
/// it, then hand focus back so the user lands in their app with the new IME.
pub fn select(id: &str) -> Result<(), String> {
    let sp = PROFILES
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|(k, _)| k == id).map(|(_, v)| *v))
        .ok_or_else(|| "无效的输入法标识".to_string())?;
    let fg = TARGET.load(Ordering::SeqCst);

    if sp.kind == TF_PROFILETYPE_KEYBOARDLAYOUT {
        unsafe {
            ActivateKeyboardLayout(sp.hkl, KLF_ACTIVATE);
            if fg != 0 {
                PostMessageW(fg, WM_INPUTLANGCHANGEREQUEST, 0, sp.hkl);
                SetForegroundWindow(fg);
            }
        }
        return Ok(());
    }

    // TSF text service: activate the language profile, then hand the substitute
    // layout to the foreground window the same way the shell's switcher does.
    let _com = ComInit::new();
    let profiles: ITfInputProcessorProfiles = unsafe {
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("TSF 初始化失败: {e}"))?
    };
    unsafe {
        profiles
            .ActivateLanguageProfile(&sp.clsid, sp.langid, &sp.guid)
            .map_err(|e| format!("切换输入法失败: {e}"))?;
        if fg != 0 {
            PostMessageW(fg, WM_INPUTLANGCHANGEREQUEST, 0, sp.hkl_sub);
            SetForegroundWindow(fg);
        }
    }
    Ok(())
}

/// Headless dump of the flyout's list, for verifying completeness without UI.
pub fn ime_probe() {
    let st = status();
    println!("ime-probe: {} entries", st.entries.len());
    for e in &st.entries {
        println!("  id={} current={} name={} lang={}", e.id, e.current, e.name, e.lang);
    }
    crate::blog(&format!("ime-probe: {} entries", st.entries.len()));
    for e in &st.entries {
        crate::blog(&format!("ime-probe:   id={} current={} name={} lang={}", e.id, e.current, e.name, e.lang));
    }
}