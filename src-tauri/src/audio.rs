//! Per-app audio sessions on the default output device.
//!
//! The dock's volume key could do exactly one thing before this: toggle the
//! system mute. A mixer needs the list Windows already maintains — one
//! `ISimpleAudioVolume` per open stream, owned by a process — so this walks
//! `IAudioSessionManager2` with the same raw vtable dispatch as
//! [`crate::platform::tray_probe`]; no `windows` crate here either, for the
//! reasons given in `platform/windows.rs`.
//!
//! Every call is a fresh snapshot and nothing is cached. The panel is open for
//! a few seconds at a time, and a live event sink would mean keeping COM
//! callback objects alive across threads to track a number the user is looking
//! at while they drag it.

use serde::Serialize;

use crate::platform::tray_probe::{
    self, default_render_device, release, slot, ActivateFn, Apartment, Guid, QueryInterfaceFn,
    VT_DEVICE_ACTIVATE, VT_QUERY_INTERFACE,
};
use std::ffi::c_void;

type HResult = i32;

const IID_IAUDIO_SESSION_MANAGER2: Guid = Guid {
    d1: 0x77AA_99A0,
    d2: 0x1BD6,
    d3: 0x484F,
    d4: [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F],
};
const IID_IAUDIO_SESSION_CONTROL2: Guid = Guid {
    d1: 0xBFB7_FF88,
    d2: 0x7239,
    d3: 0x4FC9,
    d4: [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D],
};
const IID_ISIMPLE_AUDIO_VOLUME: Guid = Guid {
    d1: 0x87CE_5498,
    d2: 0x68D6,
    d3: 0x44E5,
    d4: [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8],
};

// Vtable slots, counted from IUnknown's three in the order the SDK headers
// declare them, exactly as in `tray_probe`. Worth spelling out per interface:
// a wrong IID or a wrong slot both come back as an empty list and nothing else,
// because `Activate` simply fails and the walk has no object to complain about.
//   IAudioSessionManager: GetAudioSessionControl(3) GetSimpleAudioVolume(4)
//   IAudioSessionManager2 adds: GetSessionEnumerator(5)
const VT_GET_SESSION_ENUM: usize = 5;
//   IAudioSessionEnumerator: GetCount(3) GetSession(4)
const VT_ENUM_COUNT: usize = 3;
const VT_ENUM_SESSION: usize = 4;
//   IAudioSessionControl: GetState(3) GetDisplayName(4) SetDisplayName(5)
//     GetIconPath(6) SetIconPath(7) GetGroupingParam(8) SetGroupingParam(9)
//     RegisterAudioSessionNotification(10) UnregisterAudioSessionNotification(11)
// There is no GetType - that is the slot everyone expects and it shifts the
// three below it by one.
const VT_GET_STATE: usize = 3;
const VT_GET_DISPLAY_NAME: usize = 4;
const VT_GET_ICON_PATH: usize = 6;
//   IAudioSessionControl2 adds: GetSessionIdentifier(12)
//     GetSessionInstanceIdentifier(13) GetProcessId(14) IsSystemSoundsSession(15)
const VT_GET_INSTANCE_ID: usize = 13;
const VT_GET_PID: usize = 14;
const VT_IS_SYSTEM: usize = 15;
//   ISimpleAudioVolume: SetMasterVolume(3) GetMasterVolume(4) SetMute(5) GetMute(6)
const VT_SAV_SET_VOL: usize = 3;
const VT_SAV_GET_VOL: usize = 4;
const VT_SAV_SET_MUTE: usize = 5;
const VT_SAV_GET_MUTE: usize = 6;

// AudioSessionState: 0 Active, 1 ApplicationSilent, 2 Expired.
const STATE_EXPIRED: i32 = 2;

type GetEnumFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
type EnumCountFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type EnumSessionFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HResult;
type StateFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type StrFn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HResult;
type PidFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult;
type FlagFn = unsafe extern "system" fn(*mut c_void) -> HResult;
type SavGetVolFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> HResult;
type SavSetVolFn = unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> HResult;
type SavGetMuteFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type SavSetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> HResult;

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
}

/// One row of the mixer. `id` is the session instance identifier: it survives a
/// re-enumeration of the same stream, while a list index does not.
#[derive(Serialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub vol: u8,
    pub muted: bool,
    /// False when the process holds the stream but has not played on it
    /// recently; the panel dims those rows rather than hiding them.
    pub active: bool,
    pub system: bool,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub master: u8,
    pub muted: bool,
    pub sessions: Vec<Session>,
}

struct Raw {
    id: String,
    name: String,
    icon_path: String,
    pid: u32,
    vol: f32,
    muted: bool,
    active: bool,
    system: bool,
}

/// `LPWSTR` handed out by Core Audio is `CoTaskMemFree`'d here; every getter
/// that returns a string allocates a fresh one.
unsafe fn take_wide(p: *mut u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) });
    unsafe { CoTaskMemFree(p as *mut c_void) };
    s
}

unsafe fn query(this: *mut c_void, iid: &Guid) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    let qi: QueryInterfaceFn = unsafe { std::mem::transmute(slot(this, VT_QUERY_INTERFACE)) };
    let mut out: *mut c_void = std::ptr::null_mut();
    if unsafe { qi(this, iid, &mut out) } < 0 {
        return std::ptr::null_mut();
    }
    out
}

unsafe fn read_str(this: *mut c_void, slot_no: usize) -> String {
    if this.is_null() {
        return String::new();
    }
    let f: StrFn = unsafe { std::mem::transmute(slot(this, slot_no)) };
    let mut buf: *mut u16 = std::ptr::null_mut();
    if unsafe { f(this, &mut buf) } < 0 {
        return String::new();
    }
    unsafe { take_wide(buf) }
}

/// The session manager of the default render endpoint, or null. Caller releases.
unsafe fn session_manager() -> *mut c_void {
    let device = unsafe { default_render_device() };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    let activate: ActivateFn = unsafe { std::mem::transmute(slot(device, VT_DEVICE_ACTIVATE)) };
    let mut mgr: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        activate(
            device,
            &IID_IAUDIO_SESSION_MANAGER2,
            tray_probe::CLSCTX,
            std::ptr::null_mut(),
            &mut mgr,
        )
    };
    unsafe { release(device) };
    if hr < 0 || mgr.is_null() {
        return std::ptr::null_mut();
    }
    mgr
}

/// The enumerator of every live stream, or null. Caller releases *both* this
/// and its manager; the manager owns nothing the enumerator has not pinned.
unsafe fn enumerator(mgr: *mut c_void) -> *mut c_void {
    let get_enum: GetEnumFn = unsafe { std::mem::transmute(slot(mgr, VT_GET_SESSION_ENUM)) };
    let mut en: *mut c_void = std::ptr::null_mut();
    if unsafe { get_enum(mgr, &mut en) } < 0 {
        return std::ptr::null_mut();
    }
    en
}

/// Everything the panel shows about one stream, read through the three
/// interfaces the same session object answers on.
unsafe fn read_one(ctrl: *mut c_void, c2: *mut c_void, sav: *mut c_void) -> Option<Raw> {
    let get_vol: SavGetVolFn = unsafe { std::mem::transmute(slot(sav, VT_SAV_GET_VOL)) };
    let get_mute: SavGetMuteFn = unsafe { std::mem::transmute(slot(sav, VT_SAV_GET_MUTE)) };
    let get_state: StateFn = unsafe { std::mem::transmute(slot(ctrl, VT_GET_STATE)) };
    let mut scalar = 0.0f32;
    let mut muted = 0i32;
    let mut state = 0i32;
    unsafe {
        get_vol(sav, &mut scalar);
        get_mute(sav, &mut muted);
        get_state(ctrl, &mut state);
    }
    let name = unsafe { read_str(ctrl, VT_GET_DISPLAY_NAME) };
    let icon_path = unsafe { read_str(ctrl, VT_GET_ICON_PATH) };
    let get_id: StrFn = unsafe { std::mem::transmute(slot(c2, VT_GET_INSTANCE_ID)) };
    let get_pid: PidFn = unsafe { std::mem::transmute(slot(c2, VT_GET_PID)) };
    let is_sys: FlagFn = unsafe { std::mem::transmute(slot(c2, VT_IS_SYSTEM)) };
    let mut buf: *mut u16 = std::ptr::null_mut();
    let id = if unsafe { get_id(c2, &mut buf) } >= 0 {
        unsafe { take_wide(buf) }
    } else {
        String::new()
    };
    let mut pid = 0u32;
    unsafe {
        get_pid(c2, &mut pid);
    }
    // IsSystemSoundsSession answers S_OK for the system's own stream and
    // S_FALSE - still a success code - for the rest, so only 0 means yes.
    let system = unsafe { is_sys(c2) } == 0;
    if state == STATE_EXPIRED || id.is_empty() {
        return None;
    }
    Some(Raw {
        id,
        name,
        icon_path,
        pid,
        vol: scalar,
        muted: muted != 0,
        active: state == 0,
        system,
    })
}

unsafe fn collect_raw() -> Vec<Raw> {
    let mut out = Vec::new();
    let mgr = unsafe { session_manager() };
    if mgr.is_null() {
        crate::blog("audio: no session manager - endpoint activate failed");
        return out;
    }
    let en = unsafe { enumerator(mgr) };
    let mut n = -1i32;
    if !en.is_null() {
        let count: EnumCountFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_COUNT)) };
        let session: EnumSessionFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_SESSION)) };
        if count(en, &mut n) < 0 {
            n = -1;
        }
        for i in 0..n.max(0) {
            let mut ctrl: *mut c_void = std::ptr::null_mut();
            if session(en, i, &mut ctrl) < 0 || ctrl.is_null() {
                continue;
            }
            let c2 = unsafe { query(ctrl, &IID_IAUDIO_SESSION_CONTROL2) };
            let sav = unsafe { query(ctrl, &IID_ISIMPLE_AUDIO_VOLUME) };
            if !c2.is_null() && !sav.is_null() {
                if let Some(raw) = unsafe { read_one(ctrl, c2, sav) } {
                    out.push(raw);
                }
            }
            unsafe {
                release(sav);
                release(c2);
                release(ctrl);
            }
        }
    }
    unsafe {
        release(en);
        release(mgr);
    }
    // An empty mixer is otherwise indistinguishable from a quiet machine, and
    // these three numbers say which step of the walk gave up.
    crate::blog(&format!("audio: enum={} count={n} rows={}", !en.is_null(), out.len()));
    out
}

/// The `ISimpleAudioVolume` of the stream with this instance id, or null when
/// it went away. Caller releases.
///
/// The setters cannot reuse `collect_raw`: that reads the levels and drops the
/// objects, and a write needs the same live object the read came from.
unsafe fn volume_of(id: &str) -> *mut c_void {
    let mgr = unsafe { session_manager() };
    if mgr.is_null() {
        return std::ptr::null_mut();
    }
    let en = unsafe { enumerator(mgr) };
    let mut hit = std::ptr::null_mut();
    if !en.is_null() {
        let count: EnumCountFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_COUNT)) };
        let session: EnumSessionFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_SESSION)) };
        let mut n = 0i32;
        if count(en, &mut n) >= 0 {
            for i in 0..n {
                let mut ctrl: *mut c_void = std::ptr::null_mut();
                if session(en, i, &mut ctrl) < 0 || ctrl.is_null() {
                    continue;
                }
                let c2 = unsafe { query(ctrl, &IID_IAUDIO_SESSION_CONTROL2) };
                let sav = unsafe { query(ctrl, &IID_ISIMPLE_AUDIO_VOLUME) };
                let mine =
                    !c2.is_null() && !sav.is_null() && unsafe { read_str(c2, VT_GET_INSTANCE_ID) } == id;
                unsafe {
                    release(c2);
                    release(ctrl);
                }
                if mine {
                    hit = sav;
                    break;
                }
                unsafe { release(sav) };
            }
        }
    }
    unsafe {
        release(en);
        release(mgr);
    }
    hit
}

/// The full panel: master level plus one row per live stream.
pub fn snapshot() -> Snapshot {
    let master = tray_probe::volume().unwrap_or((0, false));
    let _apt = Apartment::enter();
    let mut sessions: Vec<Session> = unsafe { collect_raw() }
        .into_iter()
        .map(|r| {
            let exe = if r.pid != 0 { exe_path(r.pid) } else { String::new() };
            let stem = path_stem(&exe);
            // The sounds session's "display name" is an indirect resource string
            // (`@%SystemRoot%\System32\AudioSrv.Dll,-202`), not text to show.
            let name = if r.system {
                "系统声音".to_string()
            } else if !r.name.trim().is_empty() && !r.name.starts_with('@') {
                r.name.trim().to_string()
            } else if !stem.is_empty() {
                stem
            } else {
                "其他应用".to_string()
            };
            // The app's own exe carries the icon the user recognises; the
            // session's registered icon path is a resource reference like
            // `@mmres.dll,-303`, only useful for the sounds session.
            let src = if !exe.is_empty() { exe } else { r.icon_path.clone() };
            Session {
                id: r.id,
                name,
                icon: if src.is_empty() {
                    String::new()
                } else {
                    crate::dock::icon_for_exe(&src)
                },
                vol: (r.vol.clamp(0.0, 1.0) * 100.0).round() as u8,
                muted: r.muted,
                active: r.active,
                system: r.system,
            }
        })
        .collect();
    // The system's own beeps last: the row the user came for should be at the top.
    sessions.sort_by(|a, b| {
        a.system
            .cmp(&b.system)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    sessions.truncate(24);
    Snapshot {
        master: master.0,
        muted: master.1,
        sessions,
    }
}

/// Set one stream's level; false when the session went away under us.
pub fn set_volume(id: &str, pct: u8) -> bool {
    let _apt = Apartment::enter();
    let sav = unsafe { volume_of(id) };
    if sav.is_null() {
        return false;
    }
    unsafe {
        let f: SavSetVolFn = std::mem::transmute(slot(sav, VT_SAV_SET_VOL));
        f(sav, f32::from(pct) / 100.0, std::ptr::null());
        if pct > 0 {
            let m: SavSetMuteFn = std::mem::transmute(slot(sav, VT_SAV_SET_MUTE));
            m(sav, 0, std::ptr::null());
        }
        release(sav);
    }
    true
}

/// Mute or unmute one stream.
pub fn set_muted(id: &str, muted: bool) -> bool {
    let _apt = Apartment::enter();
    let sav = unsafe { volume_of(id) };
    if sav.is_null() {
        return false;
    }
    unsafe {
        let f: SavSetMuteFn = std::mem::transmute(slot(sav, VT_SAV_SET_MUTE));
        f(sav, i32::from(muted), std::ptr::null());
        release(sav);
    }
    true
}

fn exe_path(pid: u32) -> String {
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    if pid == 0 {
        return String::new();
    }
    let h = unsafe { OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid) };
    if h == 0 {
        return String::new();
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(h) };
    if ok == 0 || len == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// File name without the extension - what a row shows when the app never set a
/// friendly display name, which plenty of them do not.
fn path_stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or("");
    let at = file.len().saturating_sub(4);
    if file[at..].eq_ignore_ascii_case(".exe") {
        file[..at].to_string()
    } else {
        file.to_string()
    }
}
