//! Wi-Fi status, network scanning, radio toggle, connect and disconnect.
//!
//! Uses `wlanapi.dll` loaded dynamically (like [`crate::network`]) with the
//! Win32 ABI types from `windows::Win32::NetworkManagement::WiFi`, so editions
//! without Wi-Fi return an unavailable snapshot instead of failing to load.
//! Everything here is intended to run on a background worker thread, never on
//! the menu bar UI thread.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_BSS_TYPE, DOT11_RADIO_STATE, DOT11_SSID, WLAN_AVAILABLE_NETWORK,
    WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
    WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS,
    WLAN_INTERFACE_INFO_LIST, WLAN_INTF_OPCODE, WLAN_OPCODE_VALUE_TYPE, WLAN_PHY_RADIO_STATE,
    WLAN_PROFILE_INFO_LIST, WLAN_RADIO_STATE, dot11_BSS_type_any, dot11_radio_state_off,
    dot11_radio_state_on, wlan_connection_mode_profile, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection, wlan_intf_opcode_radio_state,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, HSTRING, PCSTR, PCWSTR, s, w};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// Saved Windows WLAN profile name (needed for `WlanConnect`).
    pub profile: Option<String>,
    /// Signal quality 0..=100.
    pub signal: u8,
    /// Display bars 1..=4.
    pub bars: u8,
    pub secured: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiSnapshot {
    pub available: bool,
    pub enabled: bool,
    pub connected_ssid: Option<String>,
    pub networks: Vec<WifiNetwork>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectOutcome {
    Connected,
    /// Network has no saved Windows profile yet; UI should fall back to
    /// Windows' network prompt or Settings.
    NeedsCredentials,
    Failed(u32),
}

struct WlanFns {
    open: unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32,
    close: unsafe extern "system" fn(HANDLE, *const c_void) -> u32,
    free_memory: unsafe extern "system" fn(*mut c_void),
    enum_interfaces:
        unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32,
    query_interface: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        WLAN_INTF_OPCODE,
        *const c_void,
        *mut u32,
        *mut *mut c_void,
        *mut WLAN_OPCODE_VALUE_TYPE,
    ) -> u32,
    set_interface: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        WLAN_INTF_OPCODE,
        u32,
        *const c_void,
        *const c_void,
    ) -> u32,
    scan: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *const DOT11_SSID,
        *const c_void,
        *const c_void,
    ) -> u32,
    get_available_networks: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        u32,
        *const c_void,
        *mut *mut WLAN_AVAILABLE_NETWORK_LIST,
    ) -> u32,
    get_profile_list: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *const c_void,
        *mut *mut WLAN_PROFILE_INFO_LIST,
    ) -> u32,
    connect: unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *const WLAN_CONNECTION_PARAMETERS,
        *const c_void,
    ) -> u32,
    disconnect: unsafe extern "system" fn(HANDLE, *const GUID, *const c_void) -> u32,
}

unsafe fn load_fn<F>(library: windows::Win32::Foundation::HMODULE, name: PCSTR) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    // SAFETY: Caller supplies the exact ABI signature for `name`.
    unsafe {
        let proc = GetProcAddress(library, name)?;
        Some(std::mem::transmute_copy(&proc))
    }
}

fn api() -> Option<&'static WlanFns> {
    static API: OnceLock<Option<WlanFns>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: Loads wlanapi.dll strictly from System32; library stays loaded.
        let lib =
            unsafe { LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()? };
        // SAFETY: Documented signatures from wlanapi.h.
        unsafe {
            Some(WlanFns {
                open: load_fn(lib, s!("WlanOpenHandle"))?,
                close: load_fn(lib, s!("WlanCloseHandle"))?,
                free_memory: load_fn(lib, s!("WlanFreeMemory"))?,
                enum_interfaces: load_fn(lib, s!("WlanEnumInterfaces"))?,
                query_interface: load_fn(lib, s!("WlanQueryInterface"))?,
                set_interface: load_fn(lib, s!("WlanSetInterface"))?,
                scan: load_fn(lib, s!("WlanScan"))?,
                get_available_networks: load_fn(lib, s!("WlanGetAvailableNetworkList"))?,
                get_profile_list: load_fn(lib, s!("WlanGetProfileList"))?,
                connect: load_fn(lib, s!("WlanConnect"))?,
                disconnect: load_fn(lib, s!("WlanDisconnect"))?,
            })
        }
    })
    .as_ref()
}

struct Client {
    fns: &'static WlanFns,
    handle: HANDLE,
}

impl Client {
    fn open() -> Option<Self> {
        let fns = api()?;
        let (mut version, mut handle) = (0u32, HANDLE::default());
        // SAFETY: Valid output pointers; handle is closed in Drop.
        let err = unsafe { (fns.open)(2, std::ptr::null(), &raw mut version, &raw mut handle) };
        (err == 0).then_some(Self { fns, handle })
    }

    fn first_interface(&self) -> Option<(GUID, bool)> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: Valid output pointer; freed with WlanFreeMemory below.
        let err =
            unsafe { (self.fns.enum_interfaces)(self.handle, std::ptr::null(), &raw mut list) };
        if err != 0 || list.is_null() {
            return None;
        }
        // SAFETY: `list` is valid for `dwNumberOfItems` entries.
        let out = unsafe {
            let count = (*list).dwNumberOfItems as usize;
            if count == 0 {
                None
            } else {
                let first = &(*list).InterfaceInfo[0];
                Some((
                    first.InterfaceGuid,
                    first.isState == wlan_interface_state_connected,
                ))
            }
        };
        unsafe { (self.fns.free_memory)(list.cast()) };
        out
    }

    fn radio_enabled(&self, guid: &GUID) -> Option<(bool, u32)> {
        let mut size = 0u32;
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut value_type = WLAN_OPCODE_VALUE_TYPE::default();
        // SAFETY: Valid output pointers; `data` freed via WlanFreeMemory.
        let err = unsafe {
            (self.fns.query_interface)(
                self.handle,
                guid,
                wlan_intf_opcode_radio_state,
                std::ptr::null(),
                &raw mut size,
                &raw mut data,
                &raw mut value_type,
            )
        };
        if err != 0 || data.is_null() || (size as usize) < size_of::<WLAN_RADIO_STATE>() {
            if !data.is_null() {
                unsafe { (self.fns.free_memory)(data) };
            }
            return None;
        }
        // SAFETY: Returned buffer holds a WLAN_RADIO_STATE.
        let result = unsafe {
            let state = &*data.cast::<WLAN_RADIO_STATE>();
            let count = (state.dwNumberOfPhys as usize).min(state.PhyRadioState.len());
            if count == 0 {
                None
            } else {
                let first = state.PhyRadioState[0];
                let on = first.dot11SoftwareRadioState == dot11_radio_state_on
                    && first.dot11HardwareRadioState == dot11_radio_state_on;
                Some((on, first.dwPhyIndex))
            }
        };
        unsafe { (self.fns.free_memory)(data) };
        result
    }

    fn current_ssid(&self, guid: &GUID) -> Option<String> {
        let mut size = 0u32;
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut value_type = WLAN_OPCODE_VALUE_TYPE::default();
        // SAFETY: Valid output pointers; `data` freed via WlanFreeMemory.
        let err = unsafe {
            (self.fns.query_interface)(
                self.handle,
                guid,
                wlan_intf_opcode_current_connection,
                std::ptr::null(),
                &raw mut size,
                &raw mut data,
                &raw mut value_type,
            )
        };
        if err != 0 || data.is_null() || (size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            if !data.is_null() {
                unsafe { (self.fns.free_memory)(data) };
            }
            return None;
        }
        // SAFETY: Buffer contains WLAN_CONNECTION_ATTRIBUTES.
        let ssid = unsafe {
            let attrs = &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>();
            decode_ssid(&attrs.wlanAssociationAttributes.dot11Ssid)
        };
        unsafe { (self.fns.free_memory)(data) };
        ssid
    }

    fn profile_names(&self, guid: &GUID) -> Vec<String> {
        let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: Valid output pointer; freed below.
        let err = unsafe {
            (self.fns.get_profile_list)(self.handle, guid, std::ptr::null(), &raw mut list)
        };
        if err != 0 || list.is_null() {
            return Vec::new();
        }
        // SAFETY: `list` holds `dwNumberOfItems` contiguous WLAN_PROFILE_INFO entries.
        let names = unsafe {
            let count = (*list).dwNumberOfItems as usize;
            let base = (*list).ProfileInfo.as_ptr();
            (0..count)
                .filter_map(|i| {
                    let info = &*base.add(i);
                    let s = wide_cstr(&info.strProfileName);
                    (!s.is_empty()).then_some(s)
                })
                .collect()
        };
        unsafe { (self.fns.free_memory)(list.cast()) };
        names
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: Our own WLAN handle, closed once.
        unsafe {
            let _ = (self.fns.close)(self.handle, std::ptr::null());
        }
    }
}

fn wide_cstr(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn decode_ssid(ssid: &DOT11_SSID) -> Option<String> {
    let len = (ssid.uSSIDLength as usize).min(ssid.ucSSID.len());
    if len == 0 {
        return None;
    }
    let text = String::from_utf8_lossy(&ssid.ucSSID[..len])
        .trim()
        .to_owned();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn signal_bars(quality: u32) -> u8 {
    let clamped = quality.min(100);
    if clamped == 0 {
        1
    } else {
        (clamped * 4).div_ceil(100).clamp(1, 4) as u8
    }
}

fn merge_networks(entries: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    let mut best: HashMap<String, WifiNetwork> = HashMap::new();
    for entry in entries {
        match best.get_mut(&entry.ssid) {
            Some(existing) => {
                if entry.connected && !existing.connected {
                    *existing = entry;
                } else if existing.connected == entry.connected && entry.signal > existing.signal {
                    let profile = entry.profile.or_else(|| existing.profile.take());
                    *existing = WifiNetwork { profile, ..entry };
                } else if existing.profile.is_none() && entry.profile.is_some() {
                    existing.profile = entry.profile;
                }
            }
            None => {
                best.insert(entry.ssid.clone(), entry);
            }
        }
    }
    let mut list: Vec<WifiNetwork> = best.into_values().collect();
    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.profile.is_some().cmp(&a.profile.is_some()))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    list
}

/// Reads the current Wi-Fi interface state and cached available networks.
#[must_use]
pub fn snapshot() -> WifiSnapshot {
    let Some(client) = Client::open() else {
        return WifiSnapshot::default();
    };
    let Some((guid, is_connected)) = client.first_interface() else {
        return WifiSnapshot::default();
    };
    let enabled = client.radio_enabled(&guid).is_some_and(|(on, _)| on);
    let connected_ssid = if is_connected {
        client.current_ssid(&guid)
    } else {
        None
    };
    if !enabled {
        return WifiSnapshot {
            available: true,
            enabled: false,
            connected_ssid: None,
            networks: Vec::new(),
            error: None,
        };
    }

    let mut raw_list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
    // SAFETY: Valid output pointer; freed via WlanFreeMemory below.
    let err = unsafe {
        (client.fns.get_available_networks)(
            client.handle,
            &guid,
            0,
            std::ptr::null(),
            &raw mut raw_list,
        )
    };
    if err != 0 || raw_list.is_null() {
        return WifiSnapshot {
            available: true,
            enabled: true,
            connected_ssid,
            networks: Vec::new(),
            error: Some(format!("Wi-Fi list unavailable (code {err})")),
        };
    }

    // SAFETY: `raw_list` holds `dwNumberOfItems` contiguous entries.
    let entries = unsafe {
        let count = (*raw_list).dwNumberOfItems as usize;
        let base: *const WLAN_AVAILABLE_NETWORK = (*raw_list).Network.as_ptr();
        (0..count)
            .filter_map(|i| {
                let net = &*base.add(i);
                let ssid = decode_ssid(&net.dot11Ssid)?;
                let profile = if net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 {
                    let name = wide_cstr(&net.strProfileName);
                    (!name.is_empty()).then_some(name)
                } else {
                    None
                };
                let connected = net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0
                    || connected_ssid.as_deref() == Some(ssid.as_str());
                let quality = net.wlanSignalQuality.min(100);
                Some(WifiNetwork {
                    ssid,
                    profile,
                    signal: quality as u8,
                    bars: signal_bars(quality),
                    secured: net.bSecurityEnabled.as_bool(),
                    connected,
                })
            })
            .collect()
    };
    unsafe { (client.fns.free_memory)(raw_list.cast()) };

    WifiSnapshot {
        available: true,
        enabled: true,
        connected_ssid,
        networks: merge_networks(entries),
        error: None,
    }
}

/// Triggers an asynchronous hardware scan on the primary Wi-Fi adapter.
pub fn trigger_scan() -> bool {
    let Some(client) = Client::open() else {
        return false;
    };
    let Some((guid, _)) = client.first_interface() else {
        return false;
    };
    // SAFETY: Optional pointers are null; non-blocking trigger.
    unsafe {
        (client.fns.scan)(
            client.handle,
            &guid,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        ) == 0
    }
}

/// Turns the Wi-Fi software radio on or off.
pub fn set_enabled(enabled: bool) -> Result<(), u32> {
    let client = Client::open().ok_or(1u32)?;
    let (guid, _) = client.first_interface().ok_or(2u32)?;
    let phy_index = client.radio_enabled(&guid).map_or(0, |(_, idx)| idx);
    let state = WLAN_PHY_RADIO_STATE {
        dwPhyIndex: phy_index,
        dot11SoftwareRadioState: if enabled {
            dot11_radio_state_on
        } else {
            dot11_radio_state_off
        },
        dot11HardwareRadioState: DOT11_RADIO_STATE::default(),
    };
    // SAFETY: `state` lives for the synchronous call.
    let err = unsafe {
        (client.fns.set_interface)(
            client.handle,
            &guid,
            wlan_intf_opcode_radio_state,
            size_of::<WLAN_PHY_RADIO_STATE>() as u32,
            (&raw const state).cast(),
            std::ptr::null(),
        )
    };
    if err == 0 { Ok(()) } else { Err(err) }
}

/// Connects to `ssid` using its saved Windows WLAN profile. Returns
/// [`ConnectOutcome::NeedsCredentials`] if no profile exists yet.
pub fn connect(ssid: &str) -> ConnectOutcome {
    let Some(client) = Client::open() else {
        return ConnectOutcome::Failed(1);
    };
    let Some((guid, _)) = client.first_interface() else {
        return ConnectOutcome::Failed(2);
    };
    let profile_name = client
        .profile_names(&guid)
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(ssid));
    let Some(profile_name) = profile_name else {
        return ConnectOutcome::NeedsCredentials;
    };
    let wide = HSTRING::from(profile_name);
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(wide.as_ptr()),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: DOT11_BSS_TYPE(dot11_BSS_type_any.0),
        dwFlags: 0,
    };
    // SAFETY: `wide` and `params` live for the call.
    let err =
        unsafe { (client.fns.connect)(client.handle, &guid, &raw const params, std::ptr::null()) };
    if err == 0 {
        ConnectOutcome::Connected
    } else {
        ConnectOutcome::Failed(err)
    }
}

/// Disconnects from the current Wi-Fi network without disabling the radio.
pub fn disconnect() -> bool {
    let Some(client) = Client::open() else {
        return false;
    };
    let Some((guid, _)) = client.first_interface() else {
        return false;
    };
    // SAFETY: Valid WLAN handle and interface GUID.
    unsafe { (client.fns.disconnect)(client.handle, &guid, std::ptr::null()) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_ssids_and_sorts_connected_then_saved_then_signal() {
        let nets = merge_networks(vec![
            WifiNetwork {
                ssid: "Cafe".into(),
                profile: None,
                signal: 90,
                bars: 4,
                secured: false,
                connected: false,
            },
            WifiNetwork {
                ssid: "Home".into(),
                profile: Some("Home".into()),
                signal: 50,
                bars: 2,
                secured: true,
                connected: false,
            },
            WifiNetwork {
                ssid: "Home".into(),
                profile: None,
                signal: 78,
                bars: 4,
                secured: true,
                connected: false,
            },
            WifiNetwork {
                ssid: "Office".into(),
                profile: Some("Office".into()),
                signal: 60,
                bars: 3,
                secured: true,
                connected: true,
            },
        ]);
        assert_eq!(nets.len(), 3);
        assert_eq!(nets[0].ssid, "Office");
        assert!(nets[0].connected);
        assert_eq!(nets[1].ssid, "Home");
        assert_eq!(nets[1].signal, 78);
        assert_eq!(nets[1].profile.as_deref(), Some("Home"));
        assert_eq!(nets[2].ssid, "Cafe");
    }

    #[test]
    fn signal_bars_scale_cleanly() {
        assert_eq!(signal_bars(0), 1);
        assert_eq!(signal_bars(20), 1);
        assert_eq!(signal_bars(40), 2);
        assert_eq!(signal_bars(70), 3);
        assert_eq!(signal_bars(95), 4);
    }

    #[test]
    #[ignore = "Reads visible Wi-Fi networks on this PC"]
    fn native_wifi_snapshot_lists_networks() {
        println!(
            "WLAN_AVAILABLE_NETWORK size = {}",
            size_of::<WLAN_AVAILABLE_NETWORK>()
        );
        let snap = snapshot();
        println!("Wi-Fi snapshot ({} nets): {snap:#?}", snap.networks.len());
    }
}
