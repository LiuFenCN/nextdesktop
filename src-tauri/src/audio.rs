//! Per-app audio sessions across every active output device.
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
use std::mem::size_of;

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
const IID_IAUDIO_METER_INFORMATION: Guid = Guid {
    d1: 0xC022_1646,
    d2: 0xE2CC,
    d3: 0x4C97,
    d4: [0xAE, 0xAA, 0x9A, 0x56, 0xED, 0x5C, 0xA6, 0x0E],
};
// IAudioMeterInformation: GetPeakValue(3) GetMeteringChannelCount(4) ...
const VT_GET_PEAK: usize = 3;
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

const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid {
    d1: 0xBCDE_0395,
    d2: 0xE52F,
    d3: 0x467C,
    d4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMMDEVICE_ENUMERATOR: Guid = Guid {
    d1: 0xA956_64D2,
    d2: 0x9614,
    d3: 0x4F35,
    d4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
//   IMMDeviceEnumerator: EnumAudioEndpoints(3) GetDefaultAudioEndpoint(4) …
const VT_ENUM_ENDPOINTS: usize = 3;
//   IMMDeviceCollection: GetCount(3) Item(4)
const VT_COLL_COUNT: usize = 3;
const VT_COLL_ITEM: usize = 4;
//   IMMDevice: Activate(3) OpenPropertyStore(4) GetId(5) GetState(6)
const VT_DEVICE_GET_ID: usize = 5;
const E_RENDER: u32 = 0;
const DEVICE_STATE_ACTIVE: u32 = 1;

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
type PeakFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> HResult;
type SavSetVolFn = unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> HResult;
type SavGetMuteFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type SavSetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> HResult;
type EnumEndpointsFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HResult;
type CollCountFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type CollItemFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HResult;
type DeviceIdFn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HResult;

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        ctx: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> HResult;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(h: isize, pe: *mut ProcessEntry) -> i32;
    fn Process32NextW(h: isize, pe: *mut ProcessEntry) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(h: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
    fn RegEnumKeyExW(
        h: isize,
        idx: u32,
        name: *mut u16,
        len: *mut u32,
        rsv: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        ft: *mut u64,
    ) -> i32;
    fn RegGetValueW(
        h: isize,
        sub: *const u16,
        val: *const u16,
        flags: u32,
        ty: *mut u32,
        data: *mut c_void,
        cb: *mut u32,
    ) -> i32;
    fn RegCloseKey(h: isize) -> i32;
}

#[repr(C)]
struct ProcessEntry {
    dw_size: u32,
    cnt_usage: u32,
    pid: u32,
    default_heap: usize,
    module_id: u32,
    cnt_threads: u32,
    parent_pid: u32,
    pri_class: i32,
    flags: u32,
    exe: [u16; 260],
}

const HKCU: isize = 0x8000_0001u32 as isize;
const KEY_READ: u32 = 0x20019;
const RRF_RT_REG_SZ: u32 = 0x2;
const TH32CS_SNAPPROCESS: u32 = 0x2;
const POLICY_STORE: &str =
    "Software\\Microsoft\\Internet Explorer\\LowRegistry\\Audio\\PolicyConfig\\PropertyStore";

/// Processes that own audio on behalf of something else - console and WebView
/// hosts, scripting engines, the shell - rather than being an app the user
/// manages. Windows remembers them in the policy store, but an idle "conhost"
/// or "msedgewebview2" row (the latter is NextDesktop's own renderer) is noise.
const AUDIO_HOSTS: &[&str] = &[
    "conhost.exe",
    "msedgewebview2.exe",
    "dllhost.exe",
    "rundll32.exe",
    "audiodg.exe",
    "svchost.exe",
    "explorer.exe",
    "pwsh.exe",
    "powershell.exe",
    "python.exe",
    "pythonw.exe",
    "cmd.exe",
    "wmiprvse.exe",
    "taskhostw.exe",
    "sihost.exe",
    "ctfmon.exe",
    "runtimebroker.exe",
    "applicationframehost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "textinputhost.exe",
];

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
    base: String,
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

/// Every active render endpoint, default first. Caller releases each device.
/// A mixer that only walks the default endpoint silently drops every app that
/// outputs to another device (a virtual cable, an HDMI monitor), which reads as
/// "missing rows" even though Windows lists them.
unsafe fn render_devices() -> Vec<*mut c_void> {
    let mut out = Vec::new();
    let mut en: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            std::ptr::null_mut(),
            tray_probe::CLSCTX,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut en,
        )
    };
    if hr < 0 || en.is_null() {
        return out;
    }
    let mut col: *mut c_void = std::ptr::null_mut();
    let enum_eps: EnumEndpointsFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_ENDPOINTS)) };
    if unsafe { enum_eps(en, E_RENDER, DEVICE_STATE_ACTIVE, &mut col) } >= 0 && !col.is_null() {
        let count: CollCountFn = unsafe { std::mem::transmute(slot(col, VT_COLL_COUNT)) };
        let item: CollItemFn = unsafe { std::mem::transmute(slot(col, VT_COLL_ITEM)) };
        let mut n = 0i32;
        if unsafe { count(col, &mut n) } >= 0 {
            for i in 0..n {
                let mut d: *mut c_void = std::ptr::null_mut();
                if unsafe { item(col, i, &mut d) } >= 0 && !d.is_null() {
                    out.push(d);
                }
            }
        }
    }
    unsafe {
        release(col);
        release(en);
    }
    // Default endpoint first so its rows (and the single system-sounds row)
    // win the dedupe in collect_raw.
    let def = unsafe { default_render_device() };
    if !def.is_null() {
        let def_id = unsafe { device_id(def) };
        unsafe { release(def) };
        if let Some(pos) = out.iter().position(|d| unsafe { device_id(*d) } == def_id) {
            let d = out.remove(pos);
            out.insert(0, d);
        }
    }
    out
}

unsafe fn device_id(device: *mut c_void) -> String {
    let get_id: DeviceIdFn = unsafe { std::mem::transmute(slot(device, VT_DEVICE_GET_ID)) };
    let mut buf: *mut u16 = std::ptr::null_mut();
    if unsafe { get_id(device, &mut buf) } < 0 {
        return String::new();
    }
    unsafe { take_wide(buf) }
}

/// The session manager of one render endpoint, or null. Caller releases.
unsafe fn manager_on(device: *mut c_void) -> *mut c_void {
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
    // GetState alone is not a reliable "is this app making sound" signal: on
    // this machine it answers ApplicationSilent for a browser that is audibly
    // playing, which made the mixer's rows all look idle. The meter is the
    // ground truth — if the session's peak is non-zero, sound is coming out.
    let mut peak = 0.0f32;
    let meter = unsafe { query(ctrl, &IID_IAUDIO_METER_INFORMATION) };
    if !meter.is_null() {
        let get_peak: PeakFn = unsafe { std::mem::transmute(slot(meter, VT_GET_PEAK)) };
        unsafe {
            get_peak(meter, &mut peak);
            release(meter);
        }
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
        // Windows' own mixer does not try to guess "audible": a session that
        // exists is listed at full strength. GetState lied here for a browser
        // that was plainly playing (and the peak meter read 0 for every
        // non-system stream), so guessing only produced dim rows that looked
        // like missing apps. Any live, unmuted session is a row.
        active: !(muted != 0) || state == 0 || peak > 0.002,
        system,
        base: String::new(),
    })
}

unsafe fn collect_raw() -> Vec<Raw> {
    let mut out = Vec::new();
    let devices = unsafe { render_devices() };
    let ndev = devices.len();
    if ndev == 0 {
        crate::blog("audio: no active render devices");
        return out;
    }
    let mut seen = std::collections::HashSet::new();
    let mut have_system = false;
    let mut streams = 0i32;
    for device in devices {
        let mgr = unsafe { manager_on(device) };
        if mgr.is_null() {
            unsafe { release(device) };
            continue;
        }
        let en = unsafe { enumerator(mgr) };
        let mut n = -1i32;
        if !en.is_null() {
            let count: EnumCountFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_COUNT)) };
            let session: EnumSessionFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_SESSION)) };
            if unsafe { count(en, &mut n) } < 0 {
                n = -1;
            }
            for i in 0..n.max(0) {
                let mut ctrl: *mut c_void = std::ptr::null_mut();
                if unsafe { session(en, i, &mut ctrl) } < 0 || ctrl.is_null() {
                    continue;
                }
                let c2 = unsafe { query(ctrl, &IID_IAUDIO_SESSION_CONTROL2) };
                let sav = unsafe { query(ctrl, &IID_ISIMPLE_AUDIO_VOLUME) };
                if !c2.is_null() && !sav.is_null() {
                    if let Some(mut raw) = unsafe { read_one(ctrl, c2, sav) } {
                        streams += 1;
                        raw.base = if raw.pid != 0 {
                            exe_base(&exe_path(raw.pid))
                        } else {
                            String::new()
                        };
                        // A level the user set while the app was idle must be
                        // on the stream the moment it reappears, or the next
                        // beep would ignore the idle-row slider.
                        if !raw.base.is_empty() {
                            if let Some((v, m)) = app_vol_of(&raw.base) {
                                let sv: SavSetVolFn =
                                    unsafe { std::mem::transmute(slot(sav, VT_SAV_SET_VOL)) };
                                let sm: SavSetMuteFn =
                                    unsafe { std::mem::transmute(slot(sav, VT_SAV_SET_MUTE)) };
                                unsafe {
                                    sv(sav, f32::from(v) / 100.0, std::ptr::null());
                                    sm(sav, i32::from(m), std::ptr::null());
                                }
                                raw.vol = f32::from(v) / 100.0;
                                raw.muted = m;
                            }
                        }
                        // One system-sounds row for the whole panel; per-app
                        // streams dedupe by instance id across devices.
                        let keep = if raw.system {
                            if have_system {
                                false
                            } else {
                                have_system = true;
                                true
                            }
                        } else if seen.contains(&raw.id) {
                            // Same stream seen again on another endpoint: an
                            // active sighting must win over an idle one, or the
                            // row stays dim while the app is plainly audible.
                            if raw.active {
                                if let Some(prev) = out.iter_mut().find(|r| r.id == raw.id) {
                                    prev.active = true;
                                    prev.vol = raw.vol;
                                    prev.muted = raw.muted;
                                }
                            }
                            false
                        } else {
                            seen.insert(raw.id.clone())
                        };
                        if keep {
                            out.push(raw);
                        }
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
            release(device);
        }
    }
    // An empty mixer is otherwise indistinguishable from a quiet machine, and
    // these numbers say which step of the walk gave up.
    crate::blog(&format!(
        "audio: devices={ndev} streams={streams} rows={}",
        out.len()
    ));
    out
}

/// The `ISimpleAudioVolume` of the stream with this instance id, plus the exe
/// base name of its owning process (empty when it went away). Caller releases.
///
/// The setters cannot reuse `collect_raw`: that reads the levels and drops the
/// objects, and a write needs the same live object the read came from. The base
/// name lets a live-row edit be remembered for the app's next idle row.
unsafe fn volume_of(id: &str) -> (*mut c_void, String) {
    let devices = unsafe { render_devices() };
    let mut hit = std::ptr::null_mut();
    let mut base = String::new();
    for device in devices {
        let mgr = unsafe { manager_on(device) };
        if mgr.is_null() {
            unsafe { release(device) };
            continue;
        }
        let en = unsafe { enumerator(mgr) };
        if !en.is_null() {
            let count: EnumCountFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_COUNT)) };
            let session: EnumSessionFn = unsafe { std::mem::transmute(slot(en, VT_ENUM_SESSION)) };
            let mut n = 0i32;
            if unsafe { count(en, &mut n) } >= 0 {
                for i in 0..n {
                    let mut ctrl: *mut c_void = std::ptr::null_mut();
                    if unsafe { session(en, i, &mut ctrl) } < 0 || ctrl.is_null() {
                        continue;
                    }
                    let c2 = unsafe { query(ctrl, &IID_IAUDIO_SESSION_CONTROL2) };
                    let sav = unsafe { query(ctrl, &IID_ISIMPLE_AUDIO_VOLUME) };
                    let mine =
                        !c2.is_null() && !sav.is_null() && unsafe { read_str(c2, VT_GET_INSTANCE_ID) } == id;
                    if mine {
                        let get_pid: PidFn = unsafe { std::mem::transmute(slot(c2, VT_GET_PID)) };
                        let mut pid = 0u32;
                        unsafe { get_pid(c2, &mut pid) };
                        base = exe_base(&exe_path(pid));
                    }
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
            release(device);
        }
        if !hit.is_null() {
            break;
        }
    }
    (hit, base)
}

/// The full panel: master level plus one row per live stream.
pub fn snapshot() -> Snapshot {
    let master = tray_probe::volume().unwrap_or((0, false));
    let _apt = Apartment::enter();
    let raws = unsafe { collect_raw() };
    let live_bases: std::collections::HashSet<String> = raws
        .iter()
        .filter(|r| !r.system && !r.base.is_empty())
        .map(|r| r.base.clone())
        .collect();
    let mut sessions: Vec<Session> = raws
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
    // Notification apps (QQ, WeChat) only hold a stream while a beep plays, so
    // at idle they have no session and would vanish. Keep them as dimmed rows
    // while they run and Windows remembers them as audio apps; the level set
    // here is applied to their next stream by collect_raw.
    let remembered = remembered_bases();
    for (base, path) in running_audio_paths(&remembered) {
        if live_bases.contains(&base) {
            continue;
        }
        let (vol, muted) = app_vol_of(&base).unwrap_or((100, false));
        sessions.push(Session {
            id: format!("app:{base}"),
            name: path_stem(&path),
            icon: crate::dock::icon_for_exe(&path),
            vol,
            muted,
            active: false,
            system: false,
        });
    }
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
///
/// An `app:` id is an idle row with no live stream: the level is only remembered
/// and applied to the app's next stream by `collect_raw`. A live edit is also
/// mirrored into that map, so the level survives the stream closing.
pub fn set_volume(id: &str, pct: u8) -> bool {
    if let Some(base) = id.strip_prefix("app:") {
        let (_, m) = app_vol_of(base).unwrap_or((100, false));
        set_app_vol(base, pct, if pct > 0 { false } else { m });
        return true;
    }
    let _apt = Apartment::enter();
    let (sav, base) = unsafe { volume_of(id) };
    if sav.is_null() {
        return false;
    }
    let mut muted = 0i32;
    unsafe {
        let f: SavSetVolFn = std::mem::transmute(slot(sav, VT_SAV_SET_VOL));
        f(sav, f32::from(pct) / 100.0, std::ptr::null());
        if pct > 0 {
            let m: SavSetMuteFn = std::mem::transmute(slot(sav, VT_SAV_SET_MUTE));
            m(sav, 0, std::ptr::null());
        } else {
            let gm: SavGetMuteFn = std::mem::transmute(slot(sav, VT_SAV_GET_MUTE));
            gm(sav, &mut muted);
        }
        release(sav);
    }
    if !base.is_empty() {
        set_app_vol(&base, pct, if pct > 0 { false } else { muted != 0 });
    }
    true
}

/// Mute or unmute one stream. Idle `app:` rows remember the flag for next time.
pub fn set_muted(id: &str, muted: bool) -> bool {
    if let Some(base) = id.strip_prefix("app:") {
        let (v, _) = app_vol_of(base).unwrap_or((100, false));
        set_app_vol(base, v, muted);
        return true;
    }
    let _apt = Apartment::enter();
    let (sav, base) = unsafe { volume_of(id) };
    if sav.is_null() {
        return false;
    }
    let mut scalar = 0.0f32;
    unsafe {
        let f: SavSetMuteFn = std::mem::transmute(slot(sav, VT_SAV_SET_MUTE));
        f(sav, i32::from(muted), std::ptr::null());
        let gv: SavGetVolFn = std::mem::transmute(slot(sav, VT_SAV_GET_VOL));
        gv(sav, &mut scalar);
        release(sav);
    }
    if !base.is_empty() {
        let pct = (scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
        set_app_vol(&base, pct, muted);
    }
    true
}

// --- Output-device picker --------------------------------------------------
//
// The mixer used to send the user to `ms-settings:sound` to change device.
// These keep that choice in the panel: list the active render endpoints with
// their friendly names, and set the default through `IPolicyConfig` — the same
// undocumented interface the shell's own volume flyout drives (Windows exposes
// no documented SetDefaultEndpoint).

/// `PKEY_Device_FriendlyName` (same fmtid/pid as `DEVPKEY_Device_FriendlyName`).
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid {
        d1: 0xA45C_254E,
        d2: 0xDF1C,
        d3: 0x4EFD,
        d4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};
//   IMMDevice: Activate(3) OpenPropertyStore(4) GetId(5) GetState(6)
const VT_DEVICE_OPEN_PROPERTY_STORE: usize = 4;
//   IPropertyStore: GetCount(3) GetAt(4) GetValue(5) SetValue(6) Commit(7)
const VT_PROP_GET_VALUE: usize = 5;
const VT_LPWSTR: u16 = 31;
/// ERole::eConsole / eMultimedia — the pair the shell's flyout switches.
const E_CONSOLE: u32 = 0;
const E_MULTIMEDIA: u32 = 1;

/// `IPolicyConfig` is undocumented and absent from the SDK headers; the CLSID,
/// IID and slot are the ones every open-source device switcher (EarTrumpet,
/// SoundSwitch) uses. `set_default_device` logs the activation HRESULT, so a
/// wrong IID surfaces as E_NOINTERFACE rather than a silent no-op.
const CLSID_POLICY_CONFIG_CLIENT: Guid = Guid {
    d1: 0x870A_F99C,
    d2: 0x171D,
    d3: 0x4F9E,
    d4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9],
};
const IID_IPOLICY_CONFIG: Guid = Guid {
    d1: 0xF867_9F50,
    d2: 0x850A,
    d3: 0x41CF,
    d4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8],
};
//   IPolicyConfig: … GetPropertyValue(11) SetPropertyValue(12)
//     SetDefaultEndpoint(13) SetEndpointVisibility(14)
const VT_SET_DEFAULT_ENDPOINT: usize = 13;

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}

/// `PROPVARIANT` on x64: vt(2) + three reserved(6) + an 8-aligned union(16) = 24
/// bytes. Only the `VT_LPWSTR` member (`pwszVal` at offset 8) is read here.
#[repr(C)]
struct PropVariant {
    vt: u16,
    _r1: u16,
    _r2: u16,
    _r3: u16,
    pwsz: *mut u16,
    _tail: [u8; 8],
}
const _: () = assert!(size_of::<PropVariant>() == 24);

type OpenPropertyStoreFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HResult;
type GetValueFn =
    unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariant) -> HResult;
type SetDefaultEndpointFn = unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HResult;

#[link(name = "ole32")]
extern "system" {
    fn PropVariantClear(p: *mut PropVariant) -> HResult;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    /// The endpoint id string, handed back verbatim to `set_default_device`.
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Friendly name of one endpoint through its property store, or "".
unsafe fn device_name(device: *mut c_void) -> String {
    let open: OpenPropertyStoreFn =
        unsafe { std::mem::transmute(slot(device, VT_DEVICE_OPEN_PROPERTY_STORE)) };
    let mut store: *mut c_void = std::ptr::null_mut();
    // STGM_READ = 0.
    if unsafe { open(device, 0, &mut store) } < 0 || store.is_null() {
        return String::new();
    }
    let get: GetValueFn = unsafe { std::mem::transmute(slot(store, VT_PROP_GET_VALUE)) };
    let mut pv = PropVariant {
        vt: 0,
        _r1: 0,
        _r2: 0,
        _r3: 0,
        pwsz: std::ptr::null_mut(),
        _tail: [0; 8],
    };
    let mut name = String::new();
    if unsafe { get(store, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) } >= 0
        && pv.vt == VT_LPWSTR
        && !pv.pwsz.is_null()
    {
        let mut len = 0usize;
        while unsafe { *pv.pwsz.add(len) } != 0 {
            len += 1;
        }
        name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(pv.pwsz, len) });
    }
    unsafe {
        PropVariantClear(&mut pv);
        release(store);
    }
    name
}

/// Every active output device, default first, with the friendly name the shell
/// shows. An empty list means Core Audio could not be reached at all.
pub fn devices() -> Vec<AudioDevice> {
    let _apt = Apartment::enter();
    let def_id = unsafe {
        let d = default_render_device();
        if d.is_null() {
            String::new()
        } else {
            let id = device_id(d);
            release(d);
            id
        }
    };
    let devs = unsafe { render_devices() };
    let mut out = Vec::new();
    for d in devs {
        let id = unsafe { device_id(d) };
        let name = unsafe { device_name(d) };
        unsafe { release(d) };
        out.push(AudioDevice {
            default: !def_id.is_empty() && id == def_id,
            name: if name.is_empty() { id.clone() } else { name },
            id,
        });
    }
    out
}

/// Make `id` the default output for the console and multimedia roles. Returns
/// false if `IPolicyConfig` could not be activated or the console call failed.
pub fn set_default_device(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let _apt = Apartment::enter();
    let mut pc: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_POLICY_CONFIG_CLIENT,
            std::ptr::null_mut(),
            tray_probe::CLSCTX,
            &IID_IPOLICY_CONFIG,
            &mut pc,
        )
    };
    if hr < 0 || pc.is_null() {
        crate::blog(&format!("audio: IPolicyConfig activate failed (0x{hr:08X})"));
        return false;
    }
    let wide_id = wide(id);
    let set: SetDefaultEndpointFn = unsafe { std::mem::transmute(slot(pc, VT_SET_DEFAULT_ENDPOINT)) };
    let hr0 = unsafe { set(pc, wide_id.as_ptr(), E_CONSOLE) };
    let hr1 = unsafe { set(pc, wide_id.as_ptr(), E_MULTIMEDIA) };
    unsafe { release(pc) };
    crate::blog(&format!(
        "audio: set default {id} console=0x{hr0:08X} multimedia=0x{hr1:08X}"
    ));
    hr0 >= 0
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

fn wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

/// Lower-cased exe file name (with extension) - the key shared by the registry
/// memory, the running-process list and the per-app level map.
fn exe_base(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}

/// Per-app levels the user set on idle rows, mirrored from live rows so they
/// survive the stream closing. Persisted so a reboot keeps them.
static APP_VOL: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (u8, bool)>>,
> = std::sync::LazyLock::new(|| {
    let path = crate::paths::root().join("nextdesktop-mixer-apps.json");
    let map = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    std::sync::Mutex::new(map)
});

fn save_app_vol(map: &std::collections::HashMap<String, (u8, bool)>) {
    let root = crate::paths::root();
    let _ = std::fs::create_dir_all(&root);
    if let Ok(s) = serde_json::to_string(map) {
        let _ = std::fs::write(root.join("nextdesktop-mixer-apps.json"), s);
    }
}

fn set_app_vol(base: &str, vol: u8, muted: bool) {
    if let Ok(mut m) = APP_VOL.lock() {
        m.insert(base.to_string(), (vol, muted));
        save_app_vol(&m);
    }
}

fn app_vol_of(base: &str) -> Option<(u8, bool)> {
    APP_VOL.lock().ok().and_then(|g| g.get(base).copied())
}

/// Exe names Windows remembers having audio (the per-app policy store). Cached
/// briefly: it is hundreds of registry values and the set barely changes.
fn remembered_bases() -> std::collections::HashSet<String> {
    static CACHE: std::sync::LazyLock<
        std::sync::Mutex<(std::time::Instant, std::collections::HashSet<String>)>,
    > = std::sync::LazyLock::new(|| {
        std::sync::Mutex::new((std::time::Instant::now(), std::collections::HashSet::new()))
    });
    if let Ok(mut c) = CACHE.lock() {
        if c.0.elapsed().as_secs() < 30 && !c.1.is_empty() {
            return c.1.clone();
        }
        let set = unsafe { read_remembered() };
        *c = (std::time::Instant::now(), set.clone());
        return set;
    }
    unsafe { read_remembered() }
}

unsafe fn read_remembered() -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let mut h: isize = 0;
    let sub = wide(POLICY_STORE);
    if unsafe { RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_READ, &mut h) } != 0 {
        return set;
    }
    let mut i = 0u32;
    loop {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                h,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } != 0
        {
            break;
        }
        i += 1;
        let key = String::from_utf16_lossy(&name[..len as usize]);
        let full = wide(&format!("{POLICY_STORE}\\{key}"));
        let mut buf = [0u16; 1024];
        let mut cb = (buf.len() * 2) as u32;
        if unsafe {
            RegGetValueW(
                HKCU,
                full.as_ptr(),
                std::ptr::null(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut c_void,
                &mut cb,
            )
        } == 0
        {
            let n = ((cb / 2) as usize).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..n]);
            let s = s.trim_end_matches('\0');
            if let Some(pos) = s.rfind('\\') {
                let tail = &s[pos + 1..];
                let base = tail.split("%b").next().unwrap_or("").to_lowercase();
                // Device-only entries carry no app path and parse to topology
                // strings like "singlelineouttopo/00010001|#"; only exe names count.
                if base.ends_with(".exe") {
                    set.insert(base);
                }
            }
        }
    }
    unsafe { RegCloseKey(h) };
    set
}

/// Full paths of running processes whose exe Windows remembers as an audio app.
fn running_audio_paths(
    remembered: &std::collections::HashSet<String>,
) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == -1 || snap == 0 {
        return out;
    }
    let mut pe: ProcessEntry = unsafe { std::mem::zeroed() };
    pe.dw_size = std::mem::size_of::<ProcessEntry>() as u32;
    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            let nul = pe.exe.iter().position(|&c| c == 0).unwrap_or(pe.exe.len());
            let name = String::from_utf16_lossy(&pe.exe[..nul]).to_lowercase();
            if remembered.contains(&name)
                && !AUDIO_HOSTS.contains(&name.as_str())
                && !out.contains_key(&name)
            {
                let full = exe_path(pe.pid);
                out.insert(name.clone(), if full.is_empty() { name } else { full });
            }
            if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };
    out
}
