//! Bluetooth radio toggle and paired-device discovery for the menu bar
//! Bluetooth and Control Center popovers. Runs on a background worker thread,
//! never on the UI thread.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::core::RuntimeType;
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

const ASYNC_TIMEOUT: Duration = Duration::from_secs(4);

fn wait_op<T: RuntimeType>(op: IAsyncOperation<T>) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))
    .ok()?;
    match rx.recv_timeout(ASYNC_TIMEOUT) {
        Ok(()) => op.GetResults().ok(),
        Err(_) => {
            let _ = op.Cancel();
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtDeviceKind {
    Audio,
    Mouse,
    Keyboard,
    Phone,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub kind: BtDeviceKind,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtSnapshot {
    pub available: bool,
    pub enabled: bool,
    pub devices: Vec<BtDevice>,
    pub error: Option<String>,
}

fn classify_device(name: &str, major_class: Option<u32>) -> BtDeviceKind {
    // Bluetooth CoD Major Device Class values (Bluetooth Assigned Numbers).
    match major_class {
        Some(0x04) => return BtDeviceKind::Audio,
        Some(0x02) => return BtDeviceKind::Phone,
        _ => {}
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("buds")
        || lower.contains("pod")
        || lower.contains("head")
        || lower.contains("speaker")
        || lower.contains("audio")
        || lower.contains("ear")
        || lower.contains("iris")
    {
        BtDeviceKind::Audio
    } else if lower.contains("mouse") || lower.contains("mx ") || lower.contains("chimera") {
        BtDeviceKind::Mouse
    } else if lower.contains("key") || lower.contains("swarm") || lower.contains("board") {
        BtDeviceKind::Keyboard
    } else if lower.contains("phone") || lower.contains("pixel") || lower.contains("galaxy") {
        BtDeviceKind::Phone
    } else {
        BtDeviceKind::Other
    }
}

fn query_paired_classic() -> Vec<(String, BtDevice)> {
    let Ok(selector) = BluetoothDevice::GetDeviceSelectorFromPairingState(true) else {
        return Vec::new();
    };
    let Ok(op) = DeviceInformation::FindAllAsyncAqsFilter(&selector) else {
        return Vec::new();
    };
    let Some(list) = wait_op(op) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for info in &list {
        let Ok(name) = info.Name() else {
            continue;
        };
        let name = name.to_string_lossy().trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let Ok(id) = info.Id() else {
            continue;
        };
        let (connected, major_class) = BluetoothDevice::FromIdAsync(&id)
            .ok()
            .and_then(wait_op)
            .map(|dev| {
                let conn = dev
                    .ConnectionStatus()
                    .is_ok_and(|s| s == BluetoothConnectionStatus::Connected);
                let major = dev
                    .ClassOfDevice()
                    .and_then(|c| c.MajorClass())
                    .ok()
                    .map(|m| m.0 as u32);
                (conn, major)
            })
            .unwrap_or((false, None));
        let kind = classify_device(&name, major_class);
        let key = name.to_lowercase();
        out.push((
            key,
            BtDevice {
                id: id.to_string_lossy(),
                name,
                connected,
                kind,
                battery: None,
            },
        ));
    }
    out
}

fn query_paired_le() -> Vec<(String, BtDevice)> {
    let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) else {
        return Vec::new();
    };
    let Ok(op) = DeviceInformation::FindAllAsyncAqsFilter(&selector) else {
        return Vec::new();
    };
    let Some(list) = wait_op(op) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for info in &list {
        let Ok(name) = info.Name() else {
            continue;
        };
        let name = name.to_string_lossy().trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let Ok(id) = info.Id() else {
            continue;
        };
        let connected = BluetoothLEDevice::FromIdAsync(&id)
            .ok()
            .and_then(wait_op)
            .is_some_and(|dev| {
                dev.ConnectionStatus()
                    .is_ok_and(|s| s == BluetoothConnectionStatus::Connected)
            });
        let kind = classify_device(&name, None);
        let key = name.to_lowercase();
        out.push((
            key,
            BtDevice {
                id: id.to_string_lossy(),
                name,
                connected,
                kind,
                battery: None,
            },
        ));
    }
    out
}

fn merge_devices(entries: Vec<(String, BtDevice)>) -> Vec<BtDevice> {
    let mut by_key: HashMap<String, BtDevice> = HashMap::new();
    for (key, dev) in entries {
        match by_key.get_mut(&key) {
            Some(existing) => {
                existing.connected |= dev.connected;
                if existing.battery.is_none() {
                    existing.battery = dev.battery;
                }
                if existing.kind == BtDeviceKind::Other && dev.kind != BtDeviceKind::Other {
                    existing.kind = dev.kind;
                }
                if dev.name.len() > existing.name.len() {
                    existing.name = dev.name;
                }
            }
            None => {
                by_key.insert(key, dev);
            }
        }
    }
    let mut list: Vec<BtDevice> = by_key.into_values().collect();
    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

fn bluetooth_radios() -> Vec<Radio> {
    let Ok(op) = Radio::GetRadiosAsync() else {
        return Vec::new();
    };
    let Some(radios) = wait_op(op) else {
        return Vec::new();
    };
    radios
        .into_iter()
        .filter(|radio| radio.Kind().is_ok_and(|k| k == RadioKind::Bluetooth))
        .collect()
}

/// Reads the current Bluetooth radio state and paired devices.
#[must_use]
pub fn snapshot() -> BtSnapshot {
    let radios = bluetooth_radios();
    if radios.is_empty() {
        return BtSnapshot::default();
    }
    let enabled = radios
        .iter()
        .any(|radio| radio.State().is_ok_and(|s| s == RadioState::On));

    let mut entries = query_paired_classic();
    entries.extend(query_paired_le());

    BtSnapshot {
        available: true,
        enabled,
        devices: merge_devices(entries),
        error: None,
    }
}

/// Turns every Bluetooth radio on or off.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let radios = bluetooth_radios();
    if radios.is_empty() {
        return Err("No Bluetooth adapter found".into());
    }
    let target = if enabled {
        RadioState::On
    } else {
        RadioState::Off
    };
    let mut any_ok = false;
    let mut last_err = None;
    for radio in radios {
        match radio.SetStateAsync(target) {
            Ok(op) => match wait_op(op) {
                Some(access) if access == windows::Devices::Radios::RadioAccessStatus::Allowed => {
                    any_ok = true;
                }
                Some(access) => {
                    last_err = Some(format!("Bluetooth access denied ({access:?})"));
                }
                None => last_err = Some("Bluetooth radio request timed out".into()),
            },
            Err(err) => last_err = Some(err.to_string()),
        }
    }
    if any_ok {
        Ok(())
    } else {
        Err(last_err.unwrap_or_else(|| "Could not change Bluetooth state".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_classic_and_le_entries_and_sorts_connected_first() {
        let merged = merge_devices(vec![
            (
                "buds".into(),
                BtDevice {
                    id: "1".into(),
                    name: "Nord Buds".into(),
                    connected: false,
                    kind: BtDeviceKind::Audio,
                    battery: None,
                },
            ),
            (
                "buds".into(),
                BtDevice {
                    id: "2".into(),
                    name: "OnePlus Nord Buds 2r".into(),
                    connected: true,
                    kind: BtDeviceKind::Other,
                    battery: Some(80),
                },
            ),
            (
                "mouse".into(),
                BtDevice {
                    id: "3".into(),
                    name: "Chimera V2".into(),
                    connected: false,
                    kind: BtDeviceKind::Mouse,
                    battery: Some(65),
                },
            ),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "OnePlus Nord Buds 2r");
        assert!(merged[0].connected);
        assert_eq!(merged[0].battery, Some(80));
        assert_eq!(merged[0].kind, BtDeviceKind::Audio);
        assert_eq!(merged[1].name, "Chimera V2");
    }

    #[test]
    fn classifies_common_device_names() {
        assert_eq!(
            classify_device("OnePlus Nord Buds 2r", Some(0x04)),
            BtDeviceKind::Audio
        );
        assert_eq!(
            classify_device("Generic Peripheral", Some(0x02)),
            BtDeviceKind::Phone
        );
        assert_eq!(
            classify_device("MX Master Mouse", None),
            BtDeviceKind::Mouse
        );
        assert_eq!(
            classify_device("Keychron Keyboard", None),
            BtDeviceKind::Keyboard
        );
    }

    #[test]
    #[ignore = "Reads paired Bluetooth devices on this PC"]
    fn native_bt_snapshot_lists_paired_devices() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
        let snap = snapshot();
        println!("BT snapshot: {snap:#?}");
    }
}
