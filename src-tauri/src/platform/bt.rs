//! 后台探测已配对的蓝牙端点；绘制线程只读快照。名称只用于显示和分类。

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicUuids, GattCommunicationStatus, GattServiceUuids,
};
use windows::Devices::Bluetooth::{
    BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice,
};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Properties::DEVPROP_TYPE_BYTE;
use windows_sys::Win32::Foundation::DEVPROPKEY;

use crate::platform::{BtBatterySource, BtDevice, BtKind};

/// 外设电量与在线状态的后台刷新周期。按需求定为 10 分钟：BLE GATT 电量、
/// Windows 缓存电量与标准 HID 电量都在这一轮内重探；新连接的端点最多延迟一个周期出现。
const REFRESH_PERIOD_SECS: u64 = 600;

fn cache() -> &'static Mutex<Vec<BtDevice>> {
    static CACHE: OnceLock<Mutex<Vec<BtDevice>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn bt_devices() -> Vec<BtDevice> {
    #[cfg(windows)]
    return crate::platform::peripheral::merge_with_usb(cache().lock().unwrap().clone());
    #[cfg(not(windows))]
    return cache().lock().unwrap().clone();
}

pub fn bt_watch_start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(bt_watch_loop);
    });
}

fn bt_watch_loop() {
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
        return;
    }
    loop {
        let devices = refresh(&bt_devices());
        *cache().lock().unwrap() = devices;
        std::thread::sleep(Duration::from_secs(REFRESH_PERIOD_SECS));
    }
}

fn addr_key(addr: u64) -> Option<String> {
    (addr > 0 && addr < 0xffff_ffff_ffff).then(|| format!("bt:{addr:012x}"))
}

// FromIdAsync 失败时仍可识别标准 AEP ID。只解析已知格式中远端的地址，绝不取本机地址。
fn aep_address(id: &str) -> Option<u64> {
    fn mac(s: &str) -> Option<u64> {
        let mut parts = s.split(':');
        let mut addr = 0u64;
        for _ in 0..6 {
            let octet = parts.next()?;
            if octet.len() != 2 || !octet.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            addr = addr << 8 | u8::from_str_radix(octet, 16).ok()? as u64;
        }
        parts.next().is_none().then_some(addr)
    }
    let s = id.to_ascii_lowercase();
    let pair = s
        .strip_prefix("bluetoothle#bluetoothle")
        .or_else(|| s.strip_prefix("bluetooth#bluetooth"))?;
    let (local, remote) = pair.split_once('-')?;
    mac(local)?;
    mac(remote)
}

fn identity(id: &str, addr: Option<u64>) -> String {
    addr.and_then(addr_key)
        .or_else(|| aep_address(id).and_then(addr_key))
        .unwrap_or_else(|| format!("winrt:{}", id.to_ascii_lowercase()))
}

fn observed(id: String, name: String, status: Option<bool>, battery: Option<u8>) -> BtDevice {
    let connected = status == Some(true);
    let battery = battery.filter(|&v| connected && v <= 100);
    let name = name.trim().to_owned();
    BtDevice {
        id,
        kind: classify(&name),
        name,
        connected,
        connection_known: status.is_some(),
        battery,
        battery_source: battery.map(|_| BtBatterySource::Gatt),
        detail: None,
    }
}

fn link(s: Option<BluetoothConnectionStatus>) -> Option<bool> {
    match s {
        Some(BluetoothConnectionStatus::Connected) => Some(true),
        Some(BluetoothConnectionStatus::Disconnected) => Some(false),
        _ => None,
    }
}

fn refresh(previous: &[BtDevice]) -> Vec<BtDevice> {
    let mut rows = Vec::new();
    let mut complete = true;
    for le in [true, false] {
        let selector = if le {
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
        } else {
            BluetoothDevice::GetDeviceSelectorFromPairingState(true)
        };
        let collection = selector.and_then(|s| DeviceInformation::FindAllAsyncAqsFilter(&s)?.get());
        let Ok((coll, count)) = collection.and_then(|c| Ok((c.clone(), c.Size()?))) else {
            complete = false;
            continue;
        };
        for i in 0..count {
            let Ok((di, id)) = coll.GetAt(i).and_then(|d| Ok((d.clone(), d.Id()?))) else {
                complete = false;
                continue;
            };
            if id.is_empty() {
                complete = false;
                continue;
            }
            let (addr, status, name, battery) = if le {
                BluetoothLEDevice::FromIdAsync(&id)
                    .and_then(|op| op.get())
                    .ok()
                    .map(|d| {
                        let status = link(d.ConnectionStatus().ok());
                        let battery = if status == Some(true) {
                            le_battery(&d)
                        } else {
                            None
                        };
                        (d.BluetoothAddress().ok(), status, d.Name().ok(), battery)
                    })
                    .unwrap_or_default()
            } else {
                BluetoothDevice::FromIdAsync(&id)
                    .and_then(|op| op.get())
                    .ok()
                    .map(|d| {
                        (
                            d.BluetoothAddress().ok(),
                            link(d.ConnectionStatus().ok()),
                            d.Name().ok(),
                            None,
                        )
                    })
                    .unwrap_or_default()
            };
            let name = name
                .filter(|n| !n.to_string_lossy().trim().is_empty())
                .or_else(|| di.Name().ok())
                .unwrap_or_default();
            rows.push(observed(
                identity(&id.to_string_lossy(), addr),
                name.to_string_lossy(),
                status,
                battery,
            ));
        }
    }
    let mut devices = merge(rows, complete, previous);
    fill_windows_cache(&mut devices);
    devices
}

fn merge(mut rows: Vec<BtDevice>, complete: bool, previous: &[BtDevice]) -> Vec<BtDevice> {
    if !complete {
        // 缺失的端点可能在线。保留身份，不沿用上轮的在线状态或电量。
        for d in &mut rows {
            if !d.connected {
                d.connection_known = false;
            }
        }
        for d in previous {
            if !rows.iter().any(|r| r.id == d.id) {
                rows.push(observed(d.id.clone(), d.name.clone(), None, None));
            }
        }
    }
    // 同一身份内：在线 > 未知 > 离线；再以有效电量、名称打破平局，与枚举顺序无关。
    rows.sort_by(|a, b| {
        let rank = |d: &BtDevice| {
            (
                !d.connected,
                d.connection_known,
                d.battery.is_none(),
                d.name.is_empty(),
            )
        };
        a.id.cmp(&b.id)
            .then_with(|| rank(a).cmp(&rank(b)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.battery.cmp(&b.battery))
    });
    rows.dedup_by(|later, first| {
        if later.id != first.id {
            return false;
        }
        if first.name.is_empty() {
            first.name.clone_from(&later.name);
            first.kind = later.kind;
        }
        true
    });
    for d in &mut rows {
        if d.name.is_empty() {
            d.name.clone_from(&d.id);
        }
    }
    rows.sort_by_cached_key(|d| (!d.connected, d.name.to_lowercase(), d.id.clone()));
    rows
}

fn le_battery(device: &BluetoothLEDevice) -> Option<u8> {
    let services = device
        .GetGattServicesForUuidAsync(GattServiceUuids::Battery().ok()?)
        .ok()?
        .get()
        .ok()?;
    if services.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let service = services.Services().ok()?.GetAt(0).ok()?;
    let chars = service
        .GetCharacteristicsForUuidAsync(GattCharacteristicUuids::BatteryLevel().ok()?)
        .ok()?
        .get()
        .ok()?;
    if chars.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let read = chars
        .Characteristics()
        .ok()?
        .GetAt(0)
        .ok()?
        .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .ok()?
        .get()
        .ok()?;
    if read.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let buffer = read.Value().ok()?;
    if buffer.Length().ok()? != 1 {
        return None;
    }
    let level = DataReader::FromBuffer(&buffer).ok()?.ReadByte().ok()?;
    (level <= 100).then_some(level)
}

fn pnp_key(instance: &str) -> Option<String> {
    let s = instance.to_ascii_lowercase();
    let mut parts = s.split('\\');
    if !matches!(parts.next()?, "bthle" | "bthenum") {
        return None;
    }
    let hex = parts.next()?.strip_prefix("dev_")?;
    if hex.len() != 12
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
        || parts.next()?.is_empty()
        || parts.next().is_some()
    {
        return None;
    }
    addr_key(u64::from_str_radix(hex, 16).ok()?)
}

fn cached_byte(instance: &[u16]) -> Option<u8> {
    const BATTERY: DEVPROPKEY = DEVPROPKEY {
        fmtid: windows_sys::core::GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
        pid: 2,
    };
    let (mut node, mut ty, mut byte, mut size) = (0, 0, 0u8, 1u32);
    // instance 是 ID 列表中含末尾 NUL 的单个切片；只接受驱动明确返回的一个 BYTE。
    unsafe {
        if CM_Locate_DevNodeW(&mut node, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS
            || CM_Get_DevNode_PropertyW(node, &BATTERY, &mut ty, &mut byte, &mut size, 0)
                != CR_SUCCESS
        {
            return None;
        }
    }
    (ty == DEVPROP_TYPE_BYTE && size == 1 && byte <= 100).then_some(byte)
}

fn fill_windows_cache(devices: &mut [BtDevice]) {
    // 仅查询确认在线、无 GATT 读数且有可靠地址的设备；不启动子进程。
    let mut wanted: BTreeMap<_, Vec<u8>> = devices
        .iter()
        .filter(|d| d.connected && d.battery.is_none() && d.id.starts_with("bt:"))
        .map(|d| (d.id.clone(), Vec::new()))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for bus in [
        windows_sys::core::w!("BTHLE"),
        windows_sys::core::w!("BTHENUM"),
    ] {
        let mut size = 0;
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut size, bus, flags) } != CR_SUCCESS || size == 0
        {
            continue;
        }
        let mut buf = vec![0u16; size as usize];
        if unsafe { CM_Get_Device_ID_ListW(bus, buf.as_mut_ptr(), size, flags) } != CR_SUCCESS {
            continue;
        }
        for instance in buf.split_inclusive(|&v| v == 0) {
            let Some(text) = instance.strip_suffix(&[0]) else {
                continue;
            };
            let Some(key) = pnp_key(&String::from_utf16_lossy(text)) else {
                continue;
            };
            if let Some(levels) = wanted.get_mut(&key) {
                if let Some(value) = cached_byte(instance) {
                    levels.push(value);
                }
            }
        }
    }
    for d in devices {
        if let Some(values) = wanted.get(&d.id) {
            apply_cached(d, values);
        }
    }
}

fn apply_cached(d: &mut BtDevice, values: &[u8]) {
    if let Some(&v) = values.first() {
        if d.connected && d.battery.is_none() && v <= 100 && values.iter().all(|&other| other == v)
        {
            d.battery = Some(v);
            d.battery_source = Some(BtBatterySource::WindowsCached);
        }
    }
}

fn classify(name: &str) -> BtKind {
    let n = name.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    if has(&["mouse", "鼠标", "mice", "trackpad"]) {
        BtKind::Mouse
    } else if has(&["keyboard", "键盘", "kb", "f75", "keypad"]) {
        BtKind::Keyboard
    } else if has(&[
        "headset",
        "headphone",
        "earbud",
        "earphone",
        "speaker",
        "耳机",
        "音箱",
        "audio",
        "moondrop",
        "rose ceramics",
    ]) {
        BtKind::Headset
    } else if has(&[
        "controller",
        "xbox",
        "手柄",
        "gamepad",
        "joypad",
        "joystick",
    ]) {
        BtKind::Controller
    } else {
        BtKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "read-only hardware diagnostic; requires a real Windows peripheral stack"]
    fn live_snapshot() {
        for device in crate::platform::bt_devices() {
            println!("{} | link={:?} | battery={:?} | source={:?} | detail={:?}", device.name,
                device.connection_known.then_some(device.connected), device.battery, device.battery_source, device.detail);
        }
    }

    fn row(id: &str, name: &str, status: Option<bool>, battery: Option<u8>) -> BtDevice {
        observed(id.to_owned(), name.to_owned(), status, battery)
    }

    #[test]
    fn identity_uses_remote_address_or_full_endpoint() {
        let le = "BluetoothLE#BluetoothLE01:02:03:04:05:06-11:22:33:44:55:66";
        let classic = "Bluetooth#Bluetooth01:02:03:04:05:06-11:22:33:44:55:66";
        assert_eq!(identity(le, None), identity(classic, Some(0x112233445566)));
        assert_eq!(identity(le, Some(0)), "bt:112233445566");
        assert_eq!(identity("CustomID", None), "winrt:customid");
        assert_ne!(identity("CustomID", None), identity("OtherID", None));
        assert_eq!(aep_address(&format!("{le}00")), None);
    }

    #[test]
    fn merge_is_order_independent_and_keeps_namesakes() {
        let rows = vec![
            row("b", "Xbox", Some(false), None),
            row("a", "Xbox", Some(true), Some(45)),
            row("a", "旧名称", Some(false), Some(90)),
            row("c", "Xbox", Some(true), None),
            row("a", "别名", None, None),
        ];
        let result = merge(rows.clone(), true, &[]);
        assert_eq!(result, merge(rows.into_iter().rev().collect(), true, &[]));
        assert_eq!(
            result.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
        assert_eq!(result[0].name, "Xbox");
        assert_eq!(
            (
                result[0].connected,
                result[0].battery,
                result[0].battery_source
            ),
            (true, Some(45), Some(BtBatterySource::Gatt))
        );
    }

    #[test]
    fn incomplete_probe_does_not_synthesize_offline_or_keep_stale_battery() {
        assert_eq!(link(None), None);
        assert_eq!(link(Some(BluetoothConnectionStatus(99))), None);
        let previous = [row("a", "AULA", Some(true), Some(42))];
        let offline = row("b", "Xbox", Some(false), None);
        let partial = merge(vec![offline.clone()], false, &previous);
        assert_eq!(partial.len(), 2);
        assert!(partial.iter().all(|d| !d.connection_known
            && !d.connected
            && d.battery.is_none()
            && d.battery_source.is_none()));
        let mixed = merge(
            vec![offline.clone(), row("b", "Xbox", None, None)],
            true,
            &[],
        );
        assert!(!mixed[0].connection_known);
        assert_eq!(merge(vec![offline.clone()], true, &previous), [offline]);
    }

    #[test]
    fn battery_is_online_only_valid_and_cached_only_as_fallback() {
        for v in [0, 100, 101, 255] {
            let mut d = row("a", "AULA", Some(true), Some(v));
            assert_eq!(d.battery, (v <= 100).then_some(v));
            apply_cached(&mut d, &[33, 33]);
            assert_eq!(
                (d.battery, d.battery_source),
                if v <= 100 {
                    (Some(v), Some(BtBatterySource::Gatt))
                } else {
                    (Some(33), Some(BtBatterySource::WindowsCached))
                }
            );
        }
        for status in [Some(false), None] {
            let mut d = row("a", "Xbox", status, Some(60));
            apply_cached(&mut d, &[40]);
            assert_eq!((d.battery, d.battery_source), (None, None));
        }
        let mut d = row("a", "Xbox", Some(true), None);
        for values in [&[20, 30][..], &[255], &[]] {
            apply_cached(&mut d, values);
            assert_eq!(d.battery, None);
        }
    }

    #[test]
    fn pnp_only_matches_exact_remote_device_nodes() {
        for bus in ["BTHLE", "BTHENUM"] {
            assert_eq!(
                pnp_key(&format!(r"{bus}\Dev_AABBCCDDEEFF\instance")),
                addr_key(0xaabbccddeeff)
            );
        }
        for bad in [
            r"HID\Dev_AABBCCDDEEFF\instance",
            r"BTHLE\Dev_000000000000\instance",
            r"BTHLE\Dev_AABBCCDDEEFF_extra\instance",
            r"BTHLE\service\AABBCCDDEEFF",
            r"BTHLE\Dev_AABBCCDDEEFF",
        ] {
            assert_eq!(pnp_key(bad), None);
        }
    }
}
