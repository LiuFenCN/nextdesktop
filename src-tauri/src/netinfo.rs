//! Active network connections and their IP addresses, from `iphlpapi`.
//!
//! The panel used to paint a single verdict — Wi-Fi *or* wired *or* offline —
//! because `tray_probe::net_kind()` returns the first match. A box with both a
//! cable and an associated radio therefore hid one of its two links. This walks
//! `GetAdaptersAddresses` instead and reports every physical adapter that is up,
//! so the panel can show both connections and the IP each one carries.
//!
//! Virtual adapters (a VPN tunnel, a Hyper-V switch) also report themselves as
//! "up Ethernet" and would otherwise clutter the panel with links that are not
//! the machine's real network. `GetIfEntry2`'s `HardwareInterface` flag is the
//! same signal Windows uses to mark an adapter virtual, so those are dropped.
//!
//! Uses the official `windows-sys` bindings rather than a hand-written layout:
//! `IP_ADAPTER_ADDRESSES_LH` is 440 bytes with three unions, and a wrong offset
//! reads garbage instead of failing. `windows-sys` is pure FFI already in the
//! tree (see `Cargo.toml`), not the `windows` COM crate the project avoids.

#![cfg(windows)]

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GetIfEntry2, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_UNICAST_ADDRESS_LH,
    MIB_IF_ROW2, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

/// `ERROR_BUFFER_OVERFLOW` — the size query answers this, then fills the need.
const ERROR_BUFFER_OVERFLOW: u32 = 111;
/// `InterfaceAndOperStatusFlags.HardwareInterface` — bit 0 of the NDIS flag byte.
/// Cleared for a virtual adapter (VPN, Hyper-V), set for a physical NIC. The
/// `net_probe` diagnostic prints the raw byte so this can be checked against
/// `Get-NetAdapter`'s `Virtual` column rather than trusted blind.
const HARDWARE_INTERFACE: u8 = 0x01;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetConnection {
    /// "wired" | "wifi" — the page picks the glyph and the wording.
    pub kind: String,
    /// The adapter's friendly name ("以太网", "WLAN"). The page swaps in the
    /// SSID for a Wi-Fi link, which is what the user actually recognises.
    pub name: String,
    /// Dotted IPv4, empty when the adapter has none.
    pub ipv4: String,
    /// Global IPv6 (link-local fe80:: skipped), empty when there is none.
    pub ipv6: String,
}

/// One up Ethernet/Wi-Fi adapter, before the virtual/IP filtering. Shared by
/// `connections()` and the `net_probe` diagnostic so both see the same walk.
struct Adapter {
    name: String,
    if_type: u32,
    /// `GetIfEntry2` flag byte, or None when the entry could not be read.
    flags: Option<u8>,
    ipv4: String,
    ipv6: String,
}

impl Adapter {
    /// A physical NIC. When the flag read failed we keep the adapter rather
    /// than hide a real connection over a missing bit.
    fn hardware(&self) -> bool {
        self.flags.map_or(true, |f| f & HARDWARE_INTERFACE != 0)
    }
    fn has_ip(&self) -> bool {
        !self.ipv4.is_empty() || !self.ipv6.is_empty()
    }
    fn kind(&self) -> &'static str {
        if self.if_type == IF_TYPE_IEEE80211 { "wifi" } else { "wired" }
    }
}

/// Every physical adapter that is operationally up and carries an address.
/// Wired and Wi-Fi both come back, which is the whole point: a cabled box on
/// Wi-Fi has two live links, not one.
pub fn connections() -> Vec<NetConnection> {
    enumerate()
        .into_iter()
        .filter(|a| a.hardware() && a.has_ip())
        .map(|a| NetConnection {
            kind: a.kind().to_string(),
            name: a.name,
            ipv4: a.ipv4,
            ipv6: a.ipv6,
        })
        .collect()
}

/// Diagnostic dump: every up Ethernet/Wi-Fi adapter with its raw flag byte and
/// whether `connections()` keeps it. Compare `hardware` against
/// `Get-NetAdapter | ? Status -eq Up | select Name,Virtual`.
pub fn probe() -> Vec<serde_json::Value> {
    enumerate()
        .into_iter()
        .map(|a| {
            serde_json::json!({
                "name": a.name,
                "ifType": a.if_type,
                "flags": a.flags,
                "hardware": a.hardware(),
                "ipv4": a.ipv4,
                "ipv6": a.ipv6,
                "kept": a.hardware() && a.has_ip(),
            })
        })
        .collect()
}

fn enumerate() -> Vec<Adapter> {
    let mut out = Vec::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;

    // First call with a null buffer learns the size; it answers
    // ERROR_BUFFER_OVERFLOW and writes the byte count. Retry a few times with
    // slack because an adapter can appear between the query and the read.
    let mut size: u32 = 0;
    unsafe {
        GetAdaptersAddresses(
            AF_UNSPEC as u32,
            flags,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut size,
        );
    }
    if size == 0 {
        return out;
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut ok = false;
    for _ in 0..4 {
        buf = vec![0u8; size as usize];
        let mut cap = size;
        let r = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut cap,
            )
        };
        if r == 0 {
            ok = true;
            break;
        }
        if r == ERROR_BUFFER_OVERFLOW {
            size = cap.saturating_add(2048);
            continue;
        }
        break;
    }
    if !ok {
        return out;
    }

    let base = buf.as_ptr() as usize;
    let end = base + buf.len();
    let stride = std::mem::size_of::<IP_ADAPTER_ADDRESSES_LH>();
    let mut cur = base;
    for _ in 0..64 {
        if cur == 0 || cur + stride > end {
            break;
        }
        let a = unsafe { &*(cur as *const IP_ADAPTER_ADDRESSES_LH) };
        if a.OperStatus == IfOperStatusUp
            && (a.IfType == IF_TYPE_ETHERNET_CSMACD || a.IfType == IF_TYPE_IEEE80211)
        {
            let if_index = unsafe { a.Anonymous1.Anonymous.IfIndex };
            let (ipv4, ipv6) = unsafe { unicast_ips(a.FirstUnicastAddress) };
            out.push(Adapter {
                name: unsafe { wide_to_string(a.FriendlyName) },
                if_type: a.IfType,
                flags: interface_flags(if_index),
                ipv4,
                ipv6,
            });
        }
        let next = a.Next as usize;
        if next <= cur {
            break;
        }
        cur = next;
    }
    out
}

/// The `InterfaceAndOperStatusFlags` byte for an interface, via `GetIfEntry2`.
/// None when the entry cannot be read (the caller then keeps the adapter).
fn interface_flags(if_index: u32) -> Option<u8> {
    let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
    row.InterfaceIndex = if_index;
    if unsafe { GetIfEntry2(&mut row) } != 0 {
        return None;
    }
    Some(row.InterfaceAndOperStatusFlags._bitfield)
}

/// Walk one adapter's unicast list, picking a usable IPv4 and a global IPv6.
/// An APIPA 169.254.x address means DHCP failed, so a real one wins over it.
unsafe fn unicast_ips(mut p: *const IP_ADAPTER_UNICAST_ADDRESS_LH) -> (String, String) {
    let mut ipv4 = String::new();
    let mut ipv6 = String::new();
    for _ in 0..64 {
        if p.is_null() {
            break;
        }
        let u = &*p;
        let sa = u.Address.lpSockaddr;
        if !sa.is_null() {
            let fam = (*sa).sa_family;
            if fam == AF_INET {
                let sin = &*(sa as *const SOCKADDR_IN);
                let b = sin.sin_addr.S_un.S_un_b;
                let s = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                if ipv4.is_empty() || (ipv4.starts_with("169.254.") && !s.starts_with("169.254.")) {
                    ipv4 = s;
                }
            } else if fam == AF_INET6 && ipv6.is_empty() {
                let sin6 = &*(sa as *const SOCKADDR_IN6);
                let bytes = sin6.sin6_addr.u.Byte;
                // fe80::/10 is link-local — every adapter has one, it routes
                // nowhere, and showing it would bury the address that matters.
                let link_local = bytes[0] == 0xfe && (bytes[1] & 0xc0) == 0x80;
                if !link_local {
                    ipv6 = format_ipv6(&bytes);
                }
            }
        }
        p = u.Next;
    }
    (ipv4, ipv6)
}

/// RFC 5952 text form: lowercase hex, longest zero run collapsed to "::".
fn format_ipv6(b: &[u8; 16]) -> String {
    let g: [u16; 8] = std::array::from_fn(|i| u16::from_be_bytes([b[2 * i], b[2 * i + 1]]));
    let mut best = (8usize, 0usize);
    let mut i = 0;
    while i < 8 {
        if g[i] == 0 {
            let start = i;
            while i < 8 && g[i] == 0 {
                i += 1;
            }
            if i - start > best.1 {
                best = (start, i - start);
            }
        } else {
            i += 1;
        }
    }
    if best.1 < 2 {
        best = (8, 0);
    }
    let mut s = String::new();
    let mut k = 0;
    while k < 8 {
        if k == best.0 {
            s.push_str("::");
            k += best.1;
            continue;
        }
        if !s.is_empty() && !s.ends_with(':') {
            s.push(':');
        }
        s.push_str(&format!("{:x}", g[k]));
        k += 1;
    }
    s
}

unsafe fn wide_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while len < 512 && *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

#[cfg(test)]
mod tests {
    use super::format_ipv6;

    #[test]
    fn ipv6_compression() {
        let mut b = [0u8; 16];
        b[0] = 0x24; b[1] = 0x08; b[2] = 0x80; b[3] = 0x00; b[15] = 0x01;
        assert_eq!(format_ipv6(&b), "2408:8000::1");
        let loopback = [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        assert_eq!(format_ipv6(&loopback), "::1");
        let full = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        assert_eq!(format_ipv6(&full), "2001:db8::1");
    }
}