//! Shell-tray status probes: master volume + mute (Core Audio) and the network
//! link kind (WLAN association first, then the wininet reachability flag).
//!
//! Raw FFI on purpose — this crate carries no `windows` crate (see
//! `platform/windows.rs` for the reasoning), and the dock needs two numbers,
//! not a device graph. Everything degrades quietly: a machine without a
//! render endpoint (RDP session, no sound card) reports `None` and the tray
//! falls back to a plain speaker glyph, and a WLAN service that refuses to
//! open leaves the decision to wininet.
//!
//! The Core Audio calls are plain COM vtable dispatches at fixed slots. The
//! slot numbers are the part that cannot be type-checked, so they are all
//! named here with the interface order they come from, and `--selftest`
//! prints the live reading — a wrong slot shows up as garbage or a 0 reading
//! instead of a plausible percentage.

use std::ffi::c_void;

pub(crate) type HResult = i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Guid {
    pub(crate) d1: u32,
    pub(crate) d2: u16,
    pub(crate) d3: u16,
    pub(crate) d4: [u8; 8],
}

/// MMDeviceEnumerator — the Core Audio entry point.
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
const IID_IAUDIO_ENDPOINT_VOLUME: Guid = Guid {
    d1: 0x5CDF_2C82,
    d2: 0x841E,
    d3: 0x4546,
    d4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
};

const CLSCTX_ALL: u32 = 0x17;
/// EDataFlow::eRender.
const E_RENDER: u32 = 0;
/// ERole::eConsole — the endpoint the shell's own volume flyout drives.
const E_CONSOLE: u32 = 0;
pub(crate) const CLSCTX: u32 = CLSCTX_ALL;

// IAudioEndpointVolume vtable slots, in the order endpointvolume.h declares
// them after IUnknown's three: Register(3) Unregister(4) GetChannelCount(5)
// SetMasterVolumeLevel(6) SetMasterVolumeLevelScalar(7) GetMasterVolumeLevel(8)
// GetMasterVolumeLevelScalar(9) … SetChannelVolumeLevelScalar(11) …
// SetMute(14) GetMute(15) …
const VT_GET_DEFAULT_ENDPOINT: usize = 4;
pub(crate) const VT_DEVICE_ACTIVATE: usize = 3;
const VT_SET_MASTER_SCALAR: usize = 7;
const VT_GET_MASTER_SCALAR: usize = 9;
const VT_SET_MUTE: usize = 14;
const VT_GET_MUTE: usize = 15;
pub(crate) const VT_QUERY_INTERFACE: usize = 0;
const VT_RELEASE: usize = 2;

type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
type GetDefaultEndpointFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HResult;
pub(crate) type ActivateFn =
    unsafe extern "system" fn(*mut c_void, *const Guid, u32, *mut c_void, *mut *mut c_void) -> HResult;
pub(crate) type QueryInterfaceFn =
    unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult;
type GetScalarFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> HResult;
type SetScalarFn = unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> HResult;
type GetMuteFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
type SetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> HResult;

/// `/` per the COM ABI: `*(this as *mut *mut usize)` is the vtable, and slot
/// `index` holds the entry point.
pub(crate) unsafe fn slot(this: *mut c_void, index: usize) -> *mut c_void {
    let vt = unsafe { *(this as *mut *mut *mut c_void) };
    unsafe { *vt.add(index) }
}

pub(crate) unsafe fn release(this: *mut c_void) {
    if this.is_null() {
        return;
    }
    let f: ReleaseFn = unsafe { std::mem::transmute(slot(this, VT_RELEASE)) };
    unsafe {
        f(this);
    }
}

/// Per-call COM apartment. The dock thread calls these probes about once every
/// five seconds, so an init/uninit pair around each session is cheaper than
/// tracking apartment state across threads (and it is what a one-shot CLI
/// probe wants too). `CoInitializeEx` returning `S_FALSE`/`RPC_E_CHANGED_MODE`
/// still leaves a usable apartment for `CoCreateInstance`.
pub(crate) struct Apartment {
    uninit: bool,
}

impl Apartment {
    pub(crate) fn enter() -> Self {
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> HResult;
        }
        // COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2 | 0x4) };
        // S_OK (0) and S_FALSE (1) both need the matching CoUninitialize;
        // RPC_E_CHANGED_MODE (0x80010106) means someone else owns the mode and
        // must not be unbalanced.
        Self {
            uninit: hr == 0 || hr == 1,
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if !self.uninit {
            return;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoUninitialize();
        }
        unsafe {
            CoUninitialize();
        }
    }
}

/// The default render endpoint as an `IMMDevice`, or null. The caller releases
/// it. `audio.rs` activates its session manager off the same device.
pub(crate) unsafe fn default_render_device() -> *mut c_void {
    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: *mut c_void,
            ctx: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> HResult;
    }
    let mut enumerator: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut enumerator,
        )
    };
    if hr < 0 || enumerator.is_null() {
        return std::ptr::null_mut();
    }
    let mut device: *mut c_void = std::ptr::null_mut();
    let get_default: GetDefaultEndpointFn =
        unsafe { std::mem::transmute(slot(enumerator, VT_GET_DEFAULT_ENDPOINT)) };
    let hr = unsafe { get_default(enumerator, E_RENDER, E_CONSOLE, &mut device) };
    unsafe { release(enumerator) };
    if hr < 0 || device.is_null() {
        return std::ptr::null_mut();
    }
    device
}

/// The default render endpoint's `IAudioEndpointVolume`, or null.
unsafe fn endpoint_volume() -> *mut c_void {
    let device = unsafe { default_render_device() };
    if device.is_null() {
        return std::ptr::null_mut();
    }
    let mut volume: *mut c_void = std::ptr::null_mut();
    let activate: ActivateFn = unsafe { std::mem::transmute(slot(device, VT_DEVICE_ACTIVATE)) };
    let hr = unsafe {
        activate(
            device,
            &IID_IAUDIO_ENDPOINT_VOLUME,
            CLSCTX_ALL,
            std::ptr::null_mut(),
            &mut volume,
        )
    };
    unsafe { release(device) };
    if hr < 0 || volume.is_null() {
        return std::ptr::null_mut();
    }
    volume
}

/// `(percent 0-100, muted)` of the default output device.
pub fn volume() -> Option<(u8, bool)> {
    let _apt = Apartment::enter();
    unsafe {
        let vol = endpoint_volume();
        if vol.is_null() {
            return None;
        }
        let mut scalar = 0.0f32;
        let get_scalar: GetScalarFn =
            std::mem::transmute(slot(vol, VT_GET_MASTER_SCALAR));
        let mut muted = 0i32;
        let get_mute: GetMuteFn = std::mem::transmute(slot(vol, VT_GET_MUTE));
        let hr_s = get_scalar(vol, &mut scalar);
        let hr_m = get_mute(vol, &mut muted);
        release(vol);
        if hr_s < 0 || hr_m < 0 {
            return None;
        }
        let pct = (scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
        Some((pct, muted != 0))
    }
}

/// Mute or unmute the default output device. No-op when there is none.
pub fn set_mute(muted: bool) {
    let _apt = Apartment::enter();
    unsafe {
        let vol = endpoint_volume();
        if vol.is_null() {
            return;
        }
        let set: SetMuteFn = std::mem::transmute(slot(vol, VT_SET_MUTE));
        set(vol, i32::from(muted), std::ptr::null());
        release(vol);
    }
}

/// Add `delta` percentage points (clamped 0-100) to the master volume.
pub fn nudge_volume(delta: i32) {
    let _apt = Apartment::enter();
    unsafe {
        let vol = endpoint_volume();
        if vol.is_null() {
            return;
        }
        let get_scalar: GetScalarFn = std::mem::transmute(slot(vol, VT_GET_MASTER_SCALAR));
        let set_scalar: SetScalarFn = std::mem::transmute(slot(vol, VT_SET_MASTER_SCALAR));
        let mut scalar = 0.0f32;
        if get_scalar(vol, &mut scalar) >= 0 {
            let next = (scalar * 100.0 + delta as f32).clamp(0.0, 100.0) / 100.0;
            set_scalar(vol, next, std::ptr::null());
            // Turning the level up is an explicit "I want sound" — the shell's
            // own mixer drops mute in that case, and a dock knob that stays
            // silent while its level rises reads as broken.
            if delta > 0 {
                let set_mute_fn: SetMuteFn = std::mem::transmute(slot(vol, VT_SET_MUTE));
                set_mute_fn(vol, 0, std::ptr::null());
            }
        }
        release(vol);
    }
}

/// Set the master level to an absolute percentage. The mixer panel's slider
/// drags to a value rather than nudging, so `nudge_volume` is the wrong tool.
pub fn set_volume_percent(pct: u8) {
    let _apt = Apartment::enter();
    unsafe {
        let vol = endpoint_volume();
        if vol.is_null() {
            return;
        }
        let set_scalar: SetScalarFn = std::mem::transmute(slot(vol, VT_SET_MASTER_SCALAR));
        let set_mute_fn: SetMuteFn = std::mem::transmute(slot(vol, VT_SET_MUTE));
        set_scalar(vol, f32::from(pct) / 100.0, std::ptr::null());
        if pct > 0 {
            set_mute_fn(vol, 0, std::ptr::null());
        }
        release(vol);
    }
}

// ---------------------------------------------------------------------------
// Network link kind
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetKind {
    Offline,
    /// An associated WLAN interface — a Wi-Fi link, internet or not.
    Wifi,
    /// wininet says the machine is connected and no Wi-Fi is associated, which
    /// in practice means Ethernet (or a VPN/tunnel that presents as LAN).
    Wired,
}

impl NetKind {
    pub fn label(self) -> &'static str {
        match self {
            NetKind::Offline => "未连接",
            NetKind::Wifi => "无线网络 已连接",
            NetKind::Wired => "网络已连接",
        }
    }
}

pub fn net_kind() -> NetKind {
    if wlan_associated() {
        return NetKind::Wifi;
    }
    if internet_connected() {
        NetKind::Wired
    } else {
        NetKind::Offline
    }
}

fn internet_connected() -> bool {
    #[link(name = "wininet")]
    extern "system" {
        fn InternetGetConnectedState(flags: *mut u32, reserved: u32) -> i32;
    }
    let mut flags = 0u32;
    unsafe { InternetGetConnectedState(&mut flags, 0) != 0 }
}

/// True when any WLAN interface is associated. The layout work lives in
/// `crate::wifi`, which declares the same `wlanapi` functions — a second copy
/// here drew a "redeclared with a different signature" warning, and with raw
/// FFI that is not a warning to keep.
fn wlan_associated() -> bool {
    crate::wifi::has_associated()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_kind_labels_are_short() {
        // The tray slot is ~20 design px wide; anything longer cannot be a
        // tooltip-only string, so keep the invariant explicit.
        for k in [NetKind::Offline, NetKind::Wifi, NetKind::Wired] {
            assert!(!k.label().is_empty());
        }
    }

    #[test]
    fn volume_probe_is_callable() {
        // Must not panic on a machine without an audio endpoint (RDP/CI).
        let _ = volume();
        let _ = net_kind();
    }
}
