//! Wi-Fi enumeration, join, leave and forget through `wlanapi`.
//!
//! The dock's network key used to hand the click to `ms-availablenetworks:`,
//! which opens Windows' own flyout — a different material, a different set of
//! controls, and (on a cabled box) the wrong page entirely. This module is the
//! data behind our own panel: what access points are in range, which one we are
//! on, and how to join or leave one.
//!
//! Raw FFI rather than the `windows` crate, matching the rest of the project:
//! Tauri pulls its own `windows-core` version and a second copy here has broken
//! the build before (see `Cargo.toml`).
//!
//! Joining a network never seen before needs a profile carrying the passphrase
//! (`WlanSetProfile`), which this does build — but the key is only ever held for
//! the one call and never written to the log.

#![cfg(windows)]

use std::ffi::c_void;
use std::mem::size_of;

const WLAN_API_VERSION: u32 = 2;
/// `wlan_connection_mode_profile` — join using a stored profile. The enum is
/// 0-based: 1 is `temporary_profile`, which wants an inline SSID + XML instead
/// of a profile name and fails with ERROR_INVALID_PARAMETER for our use.
const MODE_PROFILE: u32 = 0;
/// `dot11_BSS_type_any`
const BSS_ANY: u32 = 3;
/// `WLAN_AVAILABLE_NETWORK_CONNECTED`
const FLAG_CONNECTED: u32 = 0x0000_0001;
/// `WLAN_AVAILABLE_NETWORK_HAS_PROFILE`
const FLAG_HAS_PROFILE: u32 = 0x0000_0002;
/// Infrastructure networks only — no ad-hoc, no hidden entries.
const GET_NETWORK_LIST_FLAGS: u32 = 0;

type Handle = *mut c_void;
type Win32Error = u32;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `WLAN_INTERFACE_INFO`: GUID(16) + WCHAR[256](512) + state(4).
#[repr(C)]
struct InterfaceInfo {
    guid: Guid,
    description: [u16; 256],
    state: u32,
}

#[repr(C)]
struct InterfaceInfoList {
    count: u32,
    index: u32,
    first: InterfaceInfo,
}

/// `WLAN_AVAILABLE_NETWORK`, field for field from wlanapi.h. Every member is
/// 4-byte aligned so there is no implicit padding; the fields the panel ignores
/// are still declared, because dropping one would shift `signal`, `flags` and
/// `security_enabled` — and a wrong offset here reads garbage instead of failing.
#[repr(C)]
struct AvailableNetwork {
    profile_name: [u16; 256],
    /// `DOT11_SSID`: ULONG length followed by 32 raw bytes.
    ssid_len: u32,
    ssid: [u8; 32],
    bss_type: u32,
    bssid_count: u32,
    connectable: u32,
    not_connectable_reason: u32,
    phy_count: u32,
    phy_types: [u32; 8],
    more_phy_types: u32,
    /// `WLAN_SIGNAL_QUALITY` is a ULONG percentage, 0..=100.
    signal: u32,
    security_enabled: u32,
    auth: u32,
    cipher: u32,
    flags: u32,
    _reserved: u32,
}

#[repr(C)]
struct AvailableNetworkList {
    count: u32,
    index: u32,
    first: AvailableNetwork,
}

/// `WLAN_CONNECTION_PARAMETERS`, field for field from wlanapi.h. On x64 the
/// 8-aligned `strProfile` forces four bytes of padding after `mode`; the SSID
/// and BSSID list are *pointers* (null in profile mode), not inline arrays.
/// `dot11BssType` lands at 32 and `dwFlags` at 36 — 40 bytes total. An earlier
/// inline-SSID layout pushed `bss_type` to 56, so WlanConnect read 0 from
/// offset 32 as an invalid BSS type and returned ERROR_INVALID_PARAMETER (0x57).
#[repr(C)]
struct ConnectionParameters {
    mode: u32,
    _pad0: u32,
    profile: *const u16,
    ssid: *const c_void,
    bss_list: *const c_void,
    bss_type: u32,
    flags: u32,
}

#[link(name = "wlanapi")]
extern "system" {
    fn WlanOpenHandle(version: u32, reserved: *const u16, negotiated: *mut u32, client: *mut Handle) -> Win32Error;
    fn WlanCloseHandle(client: Handle, reserved: *const u16) -> Win32Error;
    fn WlanEnumInterfaces(client: Handle, reserved: *const u16, list: *mut *mut InterfaceInfoList) -> Win32Error;
    fn WlanGetAvailableNetworkList(
        client: Handle,
        guid: *const Guid,
        flags: u32,
        reserved: *const u16,
        list: *mut *mut AvailableNetworkList,
    ) -> Win32Error;
    fn WlanConnect(
        client: Handle,
        guid: *const Guid,
        params: *const ConnectionParameters,
        reserved: *const u16,
    ) -> Win32Error;
    fn WlanDisconnect(client: Handle, guid: *const Guid, reserved: *const u16) -> Win32Error;
    fn WlanScan(
        client: Handle,
        guid: *const Guid,
        ssid: *const c_void,
        auth: *const c_void,
        reserved: *const c_void,
    ) -> Win32Error;
    fn WlanSetProfile(
        client: Handle,
        guid: *const Guid,
        profile_name: *const u16,
        profile_xml: *const u16,
        security_descriptor: *const u16,
        overwrite: u32,
        reserved: *const u16,
        reason: *mut u32,
    ) -> Win32Error;
    fn WlanDeleteProfile(
        client: Handle,
        guid: *const Guid,
        profile_name: *const u16,
        reserved: *const u16,
    ) -> Win32Error;
    fn WlanFreeMemory(ptr: *mut c_void);
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A `WCHAR[256]` field, read up to its first NUL. Empty for a network we have
/// never joined (`strProfileName` is only filled when a profile exists).
fn fixed_wide(buf: &[u16; 256]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// The first wireless adapter, which is also the one the panel controls.
fn first_interface(client: Handle) -> Option<InterfaceInfo> {
    unsafe {
        let mut list: *mut InterfaceInfoList = std::ptr::null_mut();
        if WlanEnumInterfaces(client, std::ptr::null(), &mut list) != 0 || list.is_null() {
            return None;
        }
        let info = if (*list).count > 0 {
            Some(std::ptr::read(&(*list).first))
        } else {
            None
        };
        WlanFreeMemory(list as *mut c_void);
        info
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiNetwork {
    pub ssid: String,
    /// 0..=100, straight from `wlanSignalQuality`.
    pub signal: u32,
    pub connected: bool,
    /// A saved profile means the panel can join it without asking for a key.
    pub saved: bool,
    pub secured: bool,
    /// Empty when unsaved; the join call needs it when set.
    pub profile: String,
    /// `bNetworkConnectable` — the radio can see it but cannot attach (e.g. the
    /// profile is for a different authentication mode).
    pub connectable: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiStatus {
    /// No Wi-Fi radio at all (desktop with the card pulled, or a VM).
    pub radio_present: bool,
    /// `WLAN_INTERFACE_STATE`, kept raw so the page can say something accurate
    /// when the radio is off: airplane mode reports `not_ready`, a disabled
    /// adapter may report no interface at all.
    pub state: u32,
    pub adapter: String,
    pub networks: Vec<WifiNetwork>,
    pub connected_ssid: Option<String>,
    /// Win32 error from the list query, 0 on success. On this machine
    /// `WlanGetAvailableNetworkList` answers ERROR_ACCESS_DENIED (5) to a
    /// non-elevated caller, which would otherwise read as "no networks in range".
    pub error: u32,
}

impl WifiStatus {
    fn offline() -> WifiStatus {
        WifiStatus {
            radio_present: false,
            state: 0,
            adapter: String::new(),
            networks: Vec::new(),
            connected_ssid: None,
            error: 0,
        }
    }
}

pub fn status() -> WifiStatus {
    let mut out = WifiStatus::offline();
    let client = match open() {
        Some(c) => c,
        None => return out,
    };
    let iface = match first_interface(client) {
        Some(i) => i,
        None => {
            close(client);
            return out;
        }
    };
    out.radio_present = true;
    out.state = iface.state;
    out.adapter = fixed_wide(&iface.description);
    // `wlan_interface_state_not_ready` (0) is what airplane mode leaves behind;
    // asking for the network list then just burns time and returns nothing.
    if iface.state != 0 {
        out.error = collect(client, &iface.guid, &mut out);
        // `WLAN_AVAILABLE_NETWORK` is a cache of the driver's last scan, and a
        // disconnected adapter may simply not have one — Windows' own flyout
        // kicks a scan when it opens and fills the list in as the results come
        // back. Do the same: ask now, and let the panel's next poll see more.
        unsafe {
            WlanScan(client, &iface.guid, std::ptr::null(), std::ptr::null(), std::ptr::null());
        }
    }
    out.networks.sort_by(|a, b| {
        // The one we are on first, then strongest signal.
        b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal))
    });
    // The list carries one entry per profile attached to an SSID, so the same
    // access point can come back twice — once with a saved profile and once
    // without. Shown as-is, the panel offers both "连接" and "输入密码" for it.
    let mut merged: Vec<WifiNetwork> = Vec::with_capacity(out.networks.len());
    for n in out.networks.drain(..) {
        match merged.iter_mut().find(|p| p.ssid == n.ssid) {
            Some(prev) => {
                prev.connected |= n.connected;
                if !prev.saved && n.saved {
                    prev.saved = true;
                    prev.profile = n.profile;
                }
            }
            None => merged.push(n),
        }
    }
    out.networks = merged;
    close(client);
    out
}

/// True when any WLAN interface is associated. The dock's network glyph asks
/// this on every repaint, so it lives here rather than keeping a second copy of
/// the `WlanEnumInterfaces` declaration in `platform/tray_probe.rs` — two
/// declarations of the same symbol with different signatures is a warning that
/// means one of them is wrong.
pub fn has_associated() -> bool {
    let Some(client) = open() else {
        return false;
    };
    let found = unsafe {
        let mut list: *mut InterfaceInfoList = std::ptr::null_mut();
        if WlanEnumInterfaces(client, std::ptr::null(), &mut list) != 0 || list.is_null() {
            false
        } else {
            let base = std::ptr::addr_of!((*list).first) as *const InterfaceInfo;
            let count = (*list).count.min(16);
            let mut hit = false;
            for i in 0..count as usize {
                // 1 = connected, 2 = ad-hoc formed.
                let state = (*base.add(i)).state;
                if state == 1 || state == 2 {
                    hit = true;
                    break;
                }
            }
            WlanFreeMemory(list as *mut c_void);
            hit
        }
    };
    close(client);
    found
}

/// What to hand the panel when the query itself could not run (a blocking task
/// that panicked, or no WLAN service): an empty radio, not a stale list.
pub fn offline_status() -> WifiStatus {
    WifiStatus::offline()
}

/// Fill `out` from the driver's last scan; returns the query's error code.
fn collect(client: Handle, guid: &Guid, out: &mut WifiStatus) -> u32 {
    let mut list: *mut AvailableNetworkList = std::ptr::null_mut();
    let code =
        unsafe { WlanGetAvailableNetworkList(client, guid, GET_NETWORK_LIST_FLAGS, std::ptr::null(), &mut list) };
    if code != 0 || list.is_null() {
        return code;
    }
    unsafe {
        let count = (*list).count.min(64);
        let base = std::ptr::addr_of!((*list).first) as *const AvailableNetwork;
        for i in 0..count as usize {
            let n = &*base.add(i);
            // The SSID is raw 802.11 bytes — not NUL-terminated and not UTF-16.
            // Practically every AP broadcasts UTF-8, so lossy-decode it.
            let len = (n.ssid_len as usize).min(32);
            let ssid = String::from_utf8_lossy(&n.ssid[..len]).into_owned();
            if ssid.trim().is_empty() {
                continue;
            }
            let connected = n.flags & FLAG_CONNECTED != 0;
            if connected {
                out.connected_ssid = Some(ssid.clone());
            }
            out.networks.push(WifiNetwork {
                profile: fixed_wide(&n.profile_name),
                signal: n.signal.min(100),
                connected,
                saved: n.flags & FLAG_HAS_PROFILE != 0,
                secured: n.security_enabled != 0,
                connectable: n.connectable != 0,
                ssid,
            });
        }
        WlanFreeMemory(list as *mut c_void);
    }
    0
}

fn iface_guid() -> Result<(Handle, Guid), String> {
    let client = open().ok_or("无法打开 WLAN 句柄")?;
    match first_interface(client) {
        Some(i) => Ok((client, i.guid)),
        None => {
            close(client);
            Err("没有无线网卡".to_string())
        }
    }
}

/// Join a network whose profile is already on the machine.
pub fn connect(profile: &str) -> Result<(), String> {
    if profile.is_empty() {
        return Err("该网络没有已保存的配置".to_string());
    }
    let (client, guid) = iface_guid()?;
    let name = wide(profile);
    let params = ConnectionParameters {
        mode: MODE_PROFILE,
        _pad0: 0,
        profile: name.as_ptr(),
        ssid: std::ptr::null(),
        bss_list: std::ptr::null(),
        bss_type: BSS_ANY,
        flags: 0,
    };
    let r = unsafe { WlanConnect(client, &guid, &params, std::ptr::null()) };
    close(client);
    if r == 0 {
        Ok(())
    } else {
        Err(format!("连接失败 (0x{r:08X})"))
    }
}

pub fn disconnect() -> Result<(), String> {
    let (client, guid) = iface_guid()?;
    let r = unsafe { WlanDisconnect(client, &guid, std::ptr::null()) };
    close(client);
    if r == 0 {
        Ok(())
    } else {
        Err(format!("断开失败 (0x{r:08X})"))
    }
}

/// Store a WPA2-Personal profile for `ssid` with `passphrase`, then join it.
///
/// Written to the *user* profile store (`security_descriptor` NULL), so it
/// works without elevation and never touches another user's credentials.
pub fn join_new(ssid: &str, passphrase: &str) -> Result<(), String> {
    if ssid.is_empty() {
        return Err("网络名为空".to_string());
    }
    let (client, guid) = iface_guid()?;
    let name = wide(ssid);
    let xml = wide(&wpa2_profile_xml(ssid, passphrase));
    let mut reason = 0u32;
    let set = unsafe {
        WlanSetProfile(
            client,
            &guid,
            name.as_ptr(),
            xml.as_ptr(),
            std::ptr::null(),
            1, // overwrite an existing profile for this SSID
            std::ptr::null(),
            &mut reason,
        )
    };
    if set != 0 {
        close(client);
        return Err(format!("保存配置失败 (0x{set:08X} 原因 0x{reason:08X})"));
    }
    let params = ConnectionParameters {
        mode: MODE_PROFILE,
        _pad0: 0,
        profile: name.as_ptr(),
        ssid: std::ptr::null(),
        bss_list: std::ptr::null(),
        bss_type: BSS_ANY,
        flags: 0,
    };
    let r = unsafe { WlanConnect(client, &guid, &params, std::ptr::null()) };
    close(client);
    if r == 0 {
        Ok(())
    } else {
        Err(format!("已保存但连接失败 (0x{r:08X})"))
    }
}

pub fn forget(profile: &str) -> Result<(), String> {
    if profile.is_empty() {
        return Err("该网络没有已保存的配置".to_string());
    }
    let (client, guid) = iface_guid()?;
    let name = wide(profile);
    let r = unsafe { WlanDeleteProfile(client, &guid, name.as_ptr(), std::ptr::null()) };
    close(client);
    if r == 0 {
        Ok(())
    } else {
        Err(format!("删除失败 (0x{r:08X})"))
    }
}

/// Minimal `WLANProfile` XML for a WPA2-Personal / AES network. The passphrase
/// is interpolated here and nowhere else, so it never reaches the log.
fn wpa2_profile_xml(ssid: &str, passphrase: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>{ssid}</name>
  <SSIDConfig><SSID><name>{ssid}</name></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>manual</connectionMode>
  <MSM><security>
    <authEncryption>
      <authentication>WPA2PSK</authentication>
      <encryption>AES</encryption>
      <useOneX>false</useOneX>
    </authEncryption>
    <sharedKey>
      <keyType>passPhrase</keyType>
      <material>false</material>
      <key>{pass}</key>
    </sharedKey>
  </security></MSM>
</WLANProfile>"#,
        ssid = xml_esc(ssid),
        pass = xml_esc(passphrase),
    )
}

fn xml_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn open() -> Option<Handle> {
    unsafe {
        let mut negotiated = 0u32;
        let mut client: Handle = std::ptr::null_mut();
        if WlanOpenHandle(WLAN_API_VERSION, std::ptr::null(), &mut negotiated, &mut client) != 0 {
            return None;
        }
        Some(client)
    }
}

fn close(client: Handle) {
    unsafe {
        WlanCloseHandle(client, std::ptr::null());
    }
}

// Compile-time tripwire for the hand-written layouts: they must match
// wlanapi.h, because a wrong offset reads garbage instead of failing.
// 628 = 512 profile + 36 ssid + 12 (bss/count/connectable/reason) + 4 phy count
//       + 32 phy types + 4 more + 4 signal + 4 security + 8 auth/cipher
//       + 8 flags/reserved.
const _: () = assert!(size_of::<AvailableNetwork>() == 628);
const _: () = assert!(size_of::<InterfaceInfo>() == 532);
// 40 = mode(4) + pad(4) + strProfile(8) + pDot11Ssid(8) + pDesiredBssidList(8)
//      + dot11BssType(4) + dwFlags(4).
const _: () = assert!(size_of::<ConnectionParameters>() == 40);
