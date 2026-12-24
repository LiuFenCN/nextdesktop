//! Conservative Windows peripheral discovery for the Dock's system column.
//! Bluetooth remains the authoritative source for Bluetooth endpoints. Wired
//! and proprietary 2.4G devices are only identified from PnP facts: a receiver
//! is never presented as a particular mouse, and no wireless link state is
//! inferred merely from a receiver being plugged in.

use crate::platform::windows::PeripheralAdapter;
use crate::platform::{BtBatterySource, BtDevice, BtKind};

const USB_HID: &str = "HID";
const USB_HID_LEGACY: &str = "HIDCLASS";

fn normalize(s: &str) -> String {
    s.to_ascii_lowercase().replace([' ', '-', '_'], "")
}

pub fn merge_with_usb(mut devices: Vec<BtDevice>) -> Vec<BtDevice> {
    let usb = PeripheralAdapter {}.scan();
    let mut extras = Vec::new();
    for item in usb {
        let id = format!("usb:{}", item.instance.to_ascii_lowercase());
        let name = if item.description.is_empty() {
            item.name.clone()
        } else {
            item.description.clone()
        };
        let n = normalize(&name);
        let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
        // A hardware dongle is still a dongle even when it exposes both keyboard
        // and mouse top-level collections. Do not guess which radio it serves.
        let kind = if has(&["receiver", "dongle", "2.4g", "wireless"]) {
            BtKind::Receiver
        } else if has(&["headset", "headphone", "earbud", "earphone", "speaker", "耳机", "音箱"])
        {
            BtKind::Headset
        } else if has(&["controller", "xbox", "gamepad", "joypad", "joystick", "手柄"]) {
            BtKind::Controller
        } else if item.mouse && item.keyboard {
            BtKind::Receiver
        } else if item.mouse {
            BtKind::Mouse
        } else if item.keyboard {
            BtKind::Keyboard
        } else {
            BtKind::Other
        };
        let battery = item.battery.filter(|v| *v <= 100);
        extras.push(BtDevice {
            id,
            name,
            kind,
            connected: true,
            connection_known: true,
            battery,
            battery_source: battery.map(|_| BtBatterySource::WindowsCached),
            detail: Some(item.detail),
        });
    }
    // Hardware IDs are stable; multiple HID collections from one dongle are
    // merged by the adapter. Do not merge a Bluetooth endpoint with a USB
    // receiver merely because both are named "keyboard".
    extras.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    extras.dedup_by(|later, first| {
        if later.id != first.id {
            return false;
        }
        if first.name.is_empty() {
            first.name.clone_from(&later.name);
        }
        true
    });
    devices.extend(extras);
    devices
}

pub fn classify_usb_name(name: &str) -> BtKind {
    let n = normalize(name);
    if n.contains("receiver") || n.contains("dongle") || n.contains("2.4g") {
        BtKind::Receiver
    } else if n.contains("mouse") || n.contains("鼠标") {
        BtKind::Mouse
    } else if n.contains("keyboard") || n.contains("键盘") {
        BtKind::Keyboard
    } else if n.contains("headset") || n.contains("headphone") || n.contains("耳机") {
        BtKind::Headset
    } else if n.contains("controller") || n.contains("gamepad") || n.contains("手柄") {
        BtKind::Controller
    } else {
        BtKind::Other
    }
}

fn _unused_root_markers() -> (&'static str, &'static str) {
    (USB_HID, USB_HID_LEGACY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_receiver_name_is_not_guessed_as_a_mouse() {
        assert_eq!(classify_usb_name("2.4G Wireless Receiver"), BtKind::Receiver);
        assert_eq!(classify_usb_name("USB Receiver"), BtKind::Receiver);
        assert_eq!(classify_usb_name("AULA-F75"), BtKind::Other);
    }

    #[test]
    fn usb_collection_is_never_merged_with_an_unrelated_bluetooth_device() {
        let bt = BtDevice {
            id: "bt:000000000001".into(),
            name: "Keyboard".into(),
            kind: BtKind::Keyboard,
            connected: false,
            connection_known: true,
            battery: None,
            battery_source: None,
            detail: None,
        };
        let merged = merge_with_usb(vec![bt.clone()]);
        assert!(merged.iter().any(|d| d.id == bt.id && !d.connected));
        assert!(merged.iter().any(|d| d.id.starts_with("usb:")));
    }
}
