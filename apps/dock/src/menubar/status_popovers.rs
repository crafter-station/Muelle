//! macOS-style status popovers anchored under the menu bar's right-side icons:
//! Control Center, Wi-Fi, Bluetooth, Battery (all Windows power plans +
//! Balanced overlay modes), and Notification Center (with mini calendar).
//!
//! All Win32/WinRT/WMI queries and radio/power writes run on a single lazy
//! background worker thread (`StatusPopoverWorker`) spawned only when a
//! popover first opens. Nothing polls while idle.

use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, SyncSender, sync_channel},
};
use std::thread::{self, JoinHandle};

use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate};
use muelle_shell::{
    audio_devices::{self, Device as AudioDevice, Flow as AudioFlow},
    brightness,
    bt_control::{self, BtDeviceKind, BtSnapshot},
    notifications::{self, AccessState, NotificationSnapshot},
    power,
    power_mode::{self, PowerMode, PowerSummary},
    quiet,
    status::Network,
    wifi::{self, ConnectOutcome, WifiAuth, WifiSnapshot},
};
use windows::{
    UI::{
        Color,
        Composition::{CompositionRoundedRectangleGeometry, VisualCollection},
    },
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{GUID, Interface},
};
use windows_numerics::Vector2;

use crate::{
    gfx::{Gfx, Ink, TransportGlyph},
    media::Control as MediaControl,
};

use super::{
    Action, Island, IslandAction, Look, MenuBar, STATUS_POPOVER_UPDATED, Span, VolumeTrack, glyph,
    island::IslandGeometry,
    paint::{
        add_panel_text, add_panel_text_right, add_rounded_box, add_visual, retained_rounded_box,
        rgba,
    },
};

const WORKER_QUEUE_CAP: usize = 32;
pub(crate) const CC_WIDTH: f32 = 318.0;
pub(crate) const WIFI_WIDTH: f32 = 304.0;
pub(crate) const BT_WIDTH: f32 = 304.0;
pub(crate) const BATTERY_WIDTH: f32 = 296.0;
pub(crate) const NOTIF_WIDTH: f32 = 336.0;
pub(crate) const SOUND_WIDTH: f32 = 304.0;
const MAX_VISIBLE_ROWS: usize = 6;
const LIST_ROW_H: f32 = 40.0;
const NOTIF_ROW_H: f32 = 62.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StatusPopoverData {
    pub(crate) wifi: WifiSnapshot,
    pub(crate) bt: BtSnapshot,
    pub(crate) power: PowerSummary,
    pub(crate) brightness: Option<u8>,
    pub(crate) notifications: NotificationSnapshot,
    pub(crate) outputs: Vec<AudioDevice>,
    pub(crate) inputs: Vec<AudioDevice>,
    pub(crate) wifi_loaded: bool,
    pub(crate) bt_loaded: bool,
    pub(crate) power_loaded: bool,
    pub(crate) brightness_loaded: bool,
    pub(crate) notifications_loaded: bool,
    pub(crate) sound_loaded: bool,
    pub(crate) scanning_wifi: bool,
    pub(crate) status_hint: Option<String>,
    pub(crate) calendar_month_offset: i32,
}

impl StatusPopoverData {
    pub(crate) fn has_multiple_sound_devices(&self) -> bool {
        self.outputs.len() > 1 || self.inputs.len() > 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PopoverKind {
    ControlCenter,
    Wifi,
    Bluetooth,
    Battery,
    Notifications,
    Sound,
}

impl PopoverKind {
    pub(crate) const fn width(self) -> f32 {
        match self {
            Self::ControlCenter => CC_WIDTH,
            Self::Wifi => WIFI_WIDTH,
            Self::Bluetooth => BT_WIDTH,
            Self::Battery => BATTERY_WIDTH,
            Self::Notifications => NOTIF_WIDTH,
            Self::Sound => SOUND_WIDTH,
        }
    }

    pub(super) const fn action(self) -> Action {
        match self {
            Self::ControlCenter => Action::QuickSettings,
            Self::Wifi => Action::Network,
            Self::Bluetooth => Action::Bluetooth,
            Self::Battery => Action::Power,
            Self::Notifications => Action::Notifications,
            Self::Sound => Action::Sound,
        }
    }

    pub(crate) const fn from_island(island: Island) -> Option<Self> {
        match island {
            Island::ControlCenter => Some(Self::ControlCenter),
            Island::Wifi => Some(Self::Wifi),
            Island::Bluetooth => Some(Self::Bluetooth),
            Island::Battery => Some(Self::Battery),
            Island::Notifications => Some(Self::Notifications),
            Island::Sound => Some(Self::Sound),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusCmd {
    OpenSub(Island),
    BackToControlCenter,
    ToggleWifi,
    ScanWifi,
    ConnectWifi(usize),
    DisconnectWifi,
    FocusWifiPassword,
    SubmitWifiPassword,
    CancelWifiPassword,
    ToggleBluetooth,
    RefreshBluetooth,
    ToggleBtDevice(usize),
    SelectPowerPlan(usize),
    SelectPowerMode(PowerMode),
    ToggleDnd,
    OpenSettings(&'static str),
    DismissNotification(u32),
    ClearNotifications,
    RequestNotificationAccess,
    CalendarShift(i8),
    CalendarReset,
    ToggleMuteInCc,
    Media(MediaControl),
    OpenSoundMenu,
    SetOutputDevice(usize),
    SetInputDevice(usize),
}

enum WorkerMsg {
    RefreshControlCenter,
    RefreshWifi {
        scan: bool,
    },
    SetWifi(bool),
    ConnectWifi(String),
    ConnectOpenWifi(String),
    ConnectWifiWithPassword {
        ssid: String,
        password: String,
        auth: WifiAuth,
    },
    DisconnectWifi,
    RefreshBt,
    SetBt(bool),
    ToggleBtDevice {
        id: String,
        connect: bool,
    },
    RefreshPower,
    SetPowerPlan(GUID),
    SetPowerMode(PowerMode),
    SetBrightness(u8),
    RefreshNotifications,
    DismissNotification(u32),
    ClearNotifications,
    RequestNotificationAccess,
    RefreshSound,
    SetAudioDevice(String),
}

struct WorkerState {
    data: StatusPopoverData,
    pending_wifi_password: Option<(String, WifiAuth)>,
}

pub(crate) struct StatusPopoverWorker {
    hwnd: isize,
    shared: Arc<Mutex<WorkerState>>,
    tx: Option<SyncSender<WorkerMsg>>,
    _thread: Option<JoinHandle<()>>,
}

impl StatusPopoverWorker {
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self {
            hwnd: hwnd.0 as isize,
            shared: Arc::new(Mutex::new(WorkerState {
                data: StatusPopoverData::default(),
                pending_wifi_password: None,
            })),
            tx: None,
            _thread: None,
        }
    }

    fn send(&mut self, msg: WorkerMsg) {
        if self.tx.is_none() {
            let (tx, rx) = sync_channel(WORKER_QUEUE_CAP);
            let shared = Arc::clone(&self.shared);
            let hwnd = self.hwnd;
            let Ok(handle) = thread::Builder::new()
                .name("muelle-status-popovers".into())
                .spawn(move || worker_loop(hwnd, rx, shared))
            else {
                return;
            };
            self.tx = Some(tx);
            self._thread = Some(handle);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(msg);
        }
    }

    pub(crate) fn refresh_for(&mut self, kind: PopoverKind) {
        match kind {
            PopoverKind::ControlCenter => self.send(WorkerMsg::RefreshControlCenter),
            PopoverKind::Wifi => self.send(WorkerMsg::RefreshWifi { scan: true }),
            PopoverKind::Bluetooth => self.send(WorkerMsg::RefreshBt),
            PopoverKind::Battery => self.send(WorkerMsg::RefreshPower),
            PopoverKind::Notifications => self.send(WorkerMsg::RefreshNotifications),
            PopoverKind::Sound => self.send(WorkerMsg::RefreshSound),
        }
    }

    pub(crate) fn refresh_sound(&mut self) {
        self.send(WorkerMsg::RefreshSound);
    }

    pub(crate) fn set_audio_device(&mut self, id: String) {
        self.send(WorkerMsg::SetAudioDevice(id));
    }

    pub(crate) fn connect_open_wifi(&mut self, ssid: String) {
        self.send(WorkerMsg::ConnectOpenWifi(ssid));
    }

    pub(crate) fn connect_wifi_with_password(
        &mut self,
        ssid: String,
        password: String,
        auth: WifiAuth,
    ) {
        self.send(WorkerMsg::ConnectWifiWithPassword {
            ssid,
            password,
            auth,
        });
    }

    pub(crate) fn toggle_bt_device(&mut self, id: String, connect: bool) {
        self.send(WorkerMsg::ToggleBtDevice { id, connect });
    }

    pub(crate) fn set_status_hint(&mut self, hint: Option<String>) {
        update_shared(&self.shared, |s| s.data.status_hint = hint);
    }

    pub(crate) fn set_wifi(&mut self, on: bool) {
        self.send(WorkerMsg::SetWifi(on));
    }

    pub(crate) fn scan_wifi(&mut self) {
        self.send(WorkerMsg::RefreshWifi { scan: true });
    }

    pub(crate) fn connect_wifi(&mut self, ssid: String) {
        self.send(WorkerMsg::ConnectWifi(ssid));
    }

    pub(crate) fn disconnect_wifi(&mut self) {
        self.send(WorkerMsg::DisconnectWifi);
    }

    pub(crate) fn set_bt(&mut self, on: bool) {
        self.send(WorkerMsg::SetBt(on));
    }

    pub(crate) fn refresh_bt(&mut self) {
        self.send(WorkerMsg::RefreshBt);
    }

    pub(crate) fn set_power_plan(&mut self, guid: GUID) {
        self.send(WorkerMsg::SetPowerPlan(guid));
    }

    pub(crate) fn set_power_mode(&mut self, mode: PowerMode) {
        self.send(WorkerMsg::SetPowerMode(mode));
    }

    pub(crate) fn set_brightness(&mut self, percent: u8) {
        self.send(WorkerMsg::SetBrightness(percent));
    }

    pub(crate) fn dismiss_notification(&mut self, id: u32) {
        self.send(WorkerMsg::DismissNotification(id));
    }

    pub(crate) fn clear_notifications(&mut self) {
        self.send(WorkerMsg::ClearNotifications);
    }

    pub(crate) fn request_notification_access(&mut self) {
        self.send(WorkerMsg::RequestNotificationAccess);
    }

    pub(crate) fn shift_calendar(&mut self, delta: i8) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.data.calendar_month_offset =
                (guard.data.calendar_month_offset + i32::from(delta)).clamp(-120, 120);
        }
    }

    pub(crate) fn reset_calendar(&mut self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.data.calendar_month_offset = 0;
        }
    }

    pub(crate) fn snapshot(&self) -> StatusPopoverData {
        self.shared
            .lock()
            .map_or_else(|_| StatusPopoverData::default(), |s| s.data.clone())
    }

    pub(crate) fn take_pending_wifi_password(&self) -> Option<(String, WifiAuth)> {
        self.shared
            .lock()
            .ok()
            .and_then(|mut s| s.pending_wifi_password.take())
    }
}

fn post_update(hwnd: isize) {
    // SAFETY: Posts a coalesced refresh notice to our own live menu bar HWND.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            STATUS_POPOVER_UPDATED,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn update_shared(shared: &Arc<Mutex<WorkerState>>, f: impl FnOnce(&mut WorkerState)) {
    if let Ok(mut guard) = shared.lock() {
        f(&mut guard);
    }
}

fn worker_loop(hwnd: isize, rx: Receiver<WorkerMsg>, shared: Arc<Mutex<WorkerState>>) {
    power::set_thread_efficiency(true);
    // SAFETY: Dedicated worker thread owns its COM/WinRT MTA apartment.
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();

    while let Ok(msg) = rx.recv() {
        match msg {
            WorkerMsg::RefreshControlCenter => {
                let wifi = wifi::snapshot();
                let bt = bt_control::snapshot();
                let power = power_mode::summary();
                let bri = brightness::get();
                update_shared(&shared, |s| {
                    s.data.wifi = wifi;
                    s.data.wifi_loaded = true;
                    s.data.scanning_wifi = false;
                    s.data.bt = bt;
                    s.data.bt_loaded = true;
                    s.data.power = power;
                    s.data.power_loaded = true;
                    s.data.brightness = bri;
                    s.data.brightness_loaded = true;
                    s.data.status_hint = None;
                });
                post_update(hwnd);
            }
            WorkerMsg::RefreshWifi { scan } => {
                // Show cached Windows scan results immediately (instant popover),
                // then trigger a fresh scan if requested.
                let cached = wifi::snapshot();
                update_shared(&shared, |s| {
                    if !(cached.enabled
                        && cached.networks.len() <= 1
                        && s.data.wifi.networks.len() > 1)
                    {
                        s.data.wifi = cached;
                    }
                    s.data.wifi_loaded = true;
                    s.data.scanning_wifi = scan;
                    s.data.status_hint = None;
                });
                post_update(hwnd);
                if scan {
                    let _ = wifi::trigger_scan();
                    std::thread::sleep(std::time::Duration::from_millis(1800));
                    let fresh = wifi::snapshot();
                    update_shared(&shared, |s| {
                        if !(fresh.enabled
                            && fresh.networks.len() <= 1
                            && s.data.wifi.networks.len() > 1)
                        {
                            s.data.wifi = fresh;
                        }
                        s.data.wifi_loaded = true;
                        s.data.scanning_wifi = false;
                    });
                    post_update(hwnd);
                }
            }
            WorkerMsg::SetWifi(on) => {
                let hint = wifi::set_enabled(on)
                    .err()
                    .map(|code| format!("Could not toggle Wi-Fi (code {code})"));
                std::thread::sleep(std::time::Duration::from_millis(350));
                let snap = wifi::snapshot();
                update_shared(&shared, |s| {
                    s.data.wifi = snap;
                    s.data.wifi_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
            WorkerMsg::ConnectWifi(ssid) => {
                let outcome = wifi::connect(&ssid);
                let mut ask_password = None;
                let hint = match outcome {
                    ConnectOutcome::Connected => None,
                    ConnectOutcome::NeedsCredentials => {
                        let snap_auth = shared
                            .lock()
                            .ok()
                            .and_then(|s| {
                                s.data
                                    .wifi
                                    .networks
                                    .iter()
                                    .find(|n| n.ssid.eq_ignore_ascii_case(&ssid))
                                    .map(|n| n.auth)
                            })
                            .unwrap_or(WifiAuth::Wpa2Psk);
                        if snap_auth == WifiAuth::Unsupported {
                            Some("Enterprise Wi-Fi requires Windows Settings".into())
                        } else {
                            ask_password = Some((ssid.clone(), snap_auth));
                            None
                        }
                    }
                    ConnectOutcome::Failed(code) => {
                        Some(format!("Connection failed (code {code})"))
                    }
                };
                if ask_password.is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                let snap = wifi::snapshot();
                update_shared(&shared, |s| {
                    s.data.wifi = snap;
                    s.data.wifi_loaded = true;
                    s.data.status_hint = hint;
                    if let Some(target) = ask_password {
                        s.pending_wifi_password = Some(target);
                    }
                });
                post_update(hwnd);
            }
            WorkerMsg::ConnectOpenWifi(ssid) => {
                let outcome = wifi::connect_with_password(&ssid, "", WifiAuth::Open);
                let hint = match outcome {
                    ConnectOutcome::Connected => None,
                    ConnectOutcome::NeedsCredentials => {
                        Some("Network requires Windows Settings".into())
                    }
                    ConnectOutcome::Failed(code) => {
                        Some(format!("Connection failed (code {code})"))
                    }
                };
                if matches!(outcome, ConnectOutcome::Connected) {
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
                let snap = wifi::snapshot();
                update_shared(&shared, |s| {
                    s.data.wifi = snap;
                    s.data.wifi_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
            WorkerMsg::ConnectWifiWithPassword {
                ssid,
                mut password,
                auth,
            } => {
                let outcome = wifi::connect_with_password(&ssid, &password, auth);
                // Best-effort scrub of passphrase bytes before freeing.
                // SAFETY: All-zero bytes are valid UTF-8.
                unsafe { password.as_bytes_mut().fill(0) };
                drop(password);
                let hint = match outcome {
                    ConnectOutcome::Connected => None,
                    ConnectOutcome::NeedsCredentials => {
                        Some("Enterprise Wi-Fi requires Windows Settings".into())
                    }
                    ConnectOutcome::Failed(code) => {
                        Some(format!("Could not connect (check password, code {code})"))
                    }
                };
                if matches!(outcome, ConnectOutcome::Connected) {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                }
                let snap = wifi::snapshot();
                update_shared(&shared, |s| {
                    s.data.wifi = snap;
                    s.data.wifi_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
            WorkerMsg::DisconnectWifi => {
                let ok = wifi::disconnect();
                std::thread::sleep(std::time::Duration::from_millis(250));
                let snap = wifi::snapshot();
                update_shared(&shared, |s| {
                    s.data.wifi = snap;
                    s.data.wifi_loaded = true;
                    s.data.status_hint = (!ok).then(|| "Could not disconnect".into());
                });
                post_update(hwnd);
            }
            WorkerMsg::RefreshBt => {
                let snap = bt_control::snapshot();
                update_shared(&shared, |s| {
                    s.data.bt = snap;
                    s.data.bt_loaded = true;
                    s.data.status_hint = None;
                });
                post_update(hwnd);
            }
            WorkerMsg::SetBt(on) => {
                let hint = bt_control::set_enabled(on).err();
                std::thread::sleep(std::time::Duration::from_millis(350));
                let snap = bt_control::snapshot();
                update_shared(&shared, |s| {
                    s.data.bt = snap;
                    s.data.bt_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
            WorkerMsg::ToggleBtDevice { id, connect } => {
                let hint = bt_control::set_audio_connected(&id, connect).err();
                std::thread::sleep(std::time::Duration::from_millis(600));
                let snap = bt_control::snapshot();
                update_shared(&shared, |s| {
                    s.data.bt = snap;
                    s.data.bt_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
            WorkerMsg::RefreshPower => {
                let snap = power_mode::summary();
                update_shared(&shared, |s| {
                    s.data.power = snap;
                    s.data.power_loaded = true;
                    s.data.status_hint = None;
                });
                post_update(hwnd);
            }
            WorkerMsg::SetPowerPlan(guid) => {
                let ok = power_mode::set_plan(guid);
                let snap = power_mode::summary();
                update_shared(&shared, |s| {
                    s.data.power = snap;
                    s.data.power_loaded = true;
                    s.data.status_hint = (!ok).then(|| "Windows rejected power plan change".into());
                });
                post_update(hwnd);
            }
            WorkerMsg::SetPowerMode(mode) => {
                let ok = power_mode::set(mode);
                let snap = power_mode::summary();
                update_shared(&shared, |s| {
                    s.data.power = snap;
                    s.data.power_loaded = true;
                    s.data.status_hint = (!ok).then(|| "Windows rejected power mode change".into());
                });
                post_update(hwnd);
            }
            WorkerMsg::SetBrightness(target) => {
                let ok = brightness::set(target);
                update_shared(&shared, |s| {
                    if ok {
                        s.data.brightness = Some(target);
                    }
                    s.data.brightness_loaded = true;
                });
                if !ok {
                    post_update(hwnd);
                }
            }
            WorkerMsg::RefreshNotifications => {
                let snap = notifications::snapshot();
                update_shared(&shared, |s| {
                    s.data.notifications = snap;
                    s.data.notifications_loaded = true;
                });
                post_update(hwnd);
            }
            WorkerMsg::DismissNotification(id) => {
                let _ = notifications::dismiss(id);
                let snap = notifications::snapshot();
                update_shared(&shared, |s| {
                    s.data.notifications = snap;
                    s.data.notifications_loaded = true;
                });
                post_update(hwnd);
            }
            WorkerMsg::ClearNotifications => {
                let _ = notifications::clear_all();
                let snap = notifications::snapshot();
                update_shared(&shared, |s| {
                    s.data.notifications = snap;
                    s.data.notifications_loaded = true;
                });
                post_update(hwnd);
            }
            WorkerMsg::RequestNotificationAccess => {
                let _ = notifications::request_access();
                let snap = notifications::snapshot();
                update_shared(&shared, |s| {
                    s.data.notifications = snap;
                    s.data.notifications_loaded = true;
                });
                post_update(hwnd);
            }
            WorkerMsg::RefreshSound => {
                let outputs = audio_devices::devices(AudioFlow::Output);
                let inputs = audio_devices::devices(AudioFlow::Input);
                update_shared(&shared, |s| {
                    s.data.outputs = outputs;
                    s.data.inputs = inputs;
                    s.data.sound_loaded = true;
                });
                post_update(hwnd);
            }
            WorkerMsg::SetAudioDevice(id) => {
                let hint = audio_devices::set_default(&id)
                    .err()
                    .map(|e| format!("Could not switch audio device ({e})"));
                let outputs = audio_devices::devices(AudioFlow::Output);
                let inputs = audio_devices::devices(AudioFlow::Input);
                update_shared(&shared, |s| {
                    s.data.outputs = outputs;
                    s.data.inputs = inputs;
                    s.data.sound_loaded = true;
                    s.data.status_hint = hint;
                });
                post_update(hwnd);
            }
        }
    }

    if com_ok {
        // SAFETY: Balanced with CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

/* ----------------------------------------------------- Retained horizontal slider */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CcSliderKind {
    Brightness,
    Volume,
}

pub(crate) struct CcSliderControl {
    pub(crate) kind: CcSliderKind,
    pub(crate) fill: CompositionRoundedRectangleGeometry,
    pub(crate) track_h: f32,
    pub(crate) track_w: f32,
    pub(crate) label: windows::UI::Composition::SpriteVisual,
    pub(crate) geometry: IslandGeometry,
    pub(crate) label_right: f32,
    pub(crate) label_top: f32,
    pub(crate) percent: u8,
}

impl CcSliderControl {
    pub(crate) fn paint(&mut self, gfx: &Gfx, percent: u8) -> Result<()> {
        let p = percent.min(100);
        let filled = (self.track_w * f32::from(p) / 100.0).max(0.0);
        self.fill.SetSize(Vector2::new(filled, self.track_h))?;
        let r = (self.track_h / 2.0).min(filled / 2.0);
        self.fill.SetCornerRadius(Vector2::new(r, r))?;
        if self.percent != p {
            let brush = gfx.text_brush_sized(
                &format!("{p}%"),
                self.geometry.scale,
                11.0,
                false,
                self.geometry.ink(),
            )?;
            self.label.SetBrush(
                &brush
                    .brush
                    .cast::<windows::UI::Composition::CompositionBrush>()?,
            )?;
            self.label
                .SetSize(Vector2::new(brush.width, brush.height))?;
            self.label.SetOffset(windows_numerics::Vector3::new(
                self.label_right - brush.width,
                self.label_top,
                0.0,
            ))?;
            self.percent = p;
        }
        Ok(())
    }
}

/* ----------------------------------------------------- Palette & Layout */

fn accent_blue(light: bool) -> Color {
    if light {
        rgba(0, 122, 255, 255)
    } else {
        rgba(10, 132, 255, 255)
    }
}

fn card_fill(light: bool) -> Color {
    if light {
        rgba(0, 0, 0, 14)
    } else {
        rgba(255, 255, 255, 20)
    }
}

fn card_border(light: bool) -> Color {
    if light {
        rgba(0, 0, 0, 20)
    } else {
        rgba(255, 255, 255, 26)
    }
}

fn subtle_fill(light: bool) -> Color {
    if light {
        rgba(0, 0, 0, 20)
    } else {
        rgba(255, 255, 255, 32)
    }
}

pub(super) fn status_popover_height(kind: PopoverKind, look: &Look) -> f32 {
    let data = &look.status_popover;
    match kind {
        PopoverKind::ControlCenter => {
            // pad(12) + top_h(148) + gap(10) + disp(58) + gap(10) + snd(58) + gap(10) + media(58) + pad(12)
            376.0
        }
        PopoverKind::Wifi => {
            if !data.wifi_loaded {
                156.0
            } else if !data.wifi.available {
                132.0
            } else if !data.wifi.enabled {
                148.0
            } else {
                let connected = usize::from(data.wifi.connected_ssid.is_some());
                let others = data
                    .wifi
                    .networks
                    .iter()
                    .filter(|n| !n.connected)
                    .count()
                    .min(MAX_VISIBLE_ROWS);
                let header = 46.0;
                let connected_h = if connected > 0 { 60.0 } else { 0.0 };
                let pwd_h = if look.wifi_password_ssid.is_some() {
                    118.0
                } else {
                    0.0
                };
                let list_h = 26.0 + (others.max(1) as f32) * LIST_ROW_H;
                let hint_h = if data.status_hint.is_some() {
                    24.0
                } else {
                    0.0
                };
                let footer = 42.0;
                header + pwd_h + connected_h + list_h + hint_h + footer
            }
        }
        PopoverKind::Bluetooth => {
            if !data.bt_loaded {
                148.0
            } else if !data.bt.available {
                132.0
            } else if !data.bt.enabled {
                148.0
            } else {
                let rows = data.bt.devices.len().clamp(1, MAX_VISIBLE_ROWS);
                let hint_h = if data.status_hint.is_some() {
                    24.0
                } else {
                    0.0
                };
                46.0 + 26.0 + (rows as f32) * LIST_ROW_H + hint_h + 42.0
            }
        }
        PopoverKind::Battery => {
            let plan_rows = data.power.plans.len().max(1);
            let mode_h = if data.power.mode.is_some() { 62.0 } else { 0.0 };
            let hint_h = if data.status_hint.is_some() {
                24.0
            } else {
                0.0
            };
            // Header/bar (92) + Plans header (24) + rows (36 each) + optional mode + hint + footer (42)
            92.0 + 24.0 + (plan_rows as f32) * 36.0 + mode_h + hint_h + 42.0
        }
        PopoverKind::Notifications => {
            let header = 44.0;
            let calendar = 196.0;
            let list_h = if !data.notifications_loaded {
                58.0
            } else if data.notifications.access != AccessState::Allowed {
                92.0
            } else if data.notifications.items.is_empty() {
                58.0
            } else {
                let rows = data.notifications.items.len().min(4);
                (rows as f32) * (NOTIF_ROW_H + 6.0) + 8.0
            };
            header + calendar + 10.0 + list_h + 40.0
        }
        PopoverKind::Sound => {
            let header = 46.0;
            let slider = 68.0;
            let out_h = if data.outputs.len() > 1 {
                26.0 + (data.outputs.len().min(MAX_VISIBLE_ROWS) as f32) * 34.0 + 8.0
            } else {
                0.0
            };
            let in_h = if data.inputs.len() > 1 {
                26.0 + (data.inputs.len().min(MAX_VISIBLE_ROWS) as f32) * 34.0 + 8.0
            } else {
                0.0
            };
            let hint_h = if data.status_hint.is_some() {
                24.0
            } else {
                0.0
            };
            header + slider + out_h + in_h + hint_h + 42.0
        }
    }
}

pub(crate) fn status_popover_span(
    kind: PopoverKind,
    icon_center: f32,
    screen_width: f32,
    scale: f32,
) -> Span {
    let w = (kind.width() * scale)
        .round()
        .min((screen_width - 16.0 * scale).max(200.0));
    let margin = (8.0 * scale).round();
    // Right-align Control Center and Notifications cleanly near the right edge, like macOS.
    let ideal_left = match kind {
        PopoverKind::ControlCenter | PopoverKind::Notifications => {
            (icon_center + w * 0.18 - w).round()
        }
        _ => (icon_center - w * 0.5).round(),
    };
    let left = ideal_left.clamp(margin, (screen_width - margin - w).max(margin));
    Span {
        left,
        right: left + w,
    }
}

/* ----------------------------------------------------- Primitive helpers */

fn draw_toggle_switch(
    c: &windows::UI::Composition::Compositor,
    layers: &VisualCollection,
    x: f32,
    y: f32,
    scale: f32,
    on: bool,
    light: bool,
) -> Result<(f32, f32)> {
    let px = |v: f32| (v * scale).round();
    let w = px(38.0);
    let h = px(22.0);
    let track = if on {
        accent_blue(light)
    } else if light {
        rgba(0, 0, 0, 42)
    } else {
        rgba(255, 255, 255, 50)
    };
    add_rounded_box(c, layers, x, y, w, h, h / 2.0, track, None)?;
    let knob = px(18.0);
    let knob_x = if on {
        x + w - knob - px(2.0)
    } else {
        x + px(2.0)
    };
    add_rounded_box(
        c,
        layers,
        knob_x,
        y + px(2.0),
        knob,
        knob,
        knob / 2.0,
        rgba(255, 255, 255, 255),
        None,
    )?;
    Ok((w, h))
}

#[expect(clippy::too_many_arguments)]
fn draw_circle_icon(
    gfx: &Gfx,
    layers: &VisualCollection,
    x: f32,
    y: f32,
    diameter: f32,
    bg: Color,
    symbol: char,
    scale: f32,
    icon_ink: Ink,
) -> Result<()> {
    add_rounded_box(
        &gfx.compositor,
        layers,
        x,
        y,
        diameter,
        diameter,
        diameter / 2.0,
        bg,
        None,
    )?;
    let g = gfx.glyph_brush(&[(symbol, 1.0)], scale * 0.85, icon_ink)?;
    add_visual(
        &gfx.compositor,
        layers,
        &g.brush.cast()?,
        x + (diameter - g.width) / 2.0,
        y + (diameter - g.height) / 2.0,
        g.width,
        g.height,
    )?;
    Ok(())
}

fn draw_footer_button(
    gfx: &Gfx,
    layers: &VisualCollection,
    g: IslandGeometry,
    y: f32,
    label: &str,
    settings_uri: &'static str,
    hits: &mut Vec<super::IslandHit>,
) -> Result<()> {
    let c = &gfx.compositor;
    let px = |v: f32| g.px(v);
    let pad = px(14.0);
    add_visual(
        c,
        layers,
        &c.CreateColorBrushWithColor(card_border(g.light))?.cast()?,
        pad,
        y,
        g.width - 2.0 * pad,
        1.0,
    )?;
    let row_y = y + px(6.0);
    let row_h = px(28.0);
    add_panel_text(
        gfx,
        layers,
        label,
        pad + px(4.0),
        row_y + px(5.0),
        g.scale,
        12.0,
        false,
        g.ink(),
        0.88,
    )?;
    let chevron = gfx.glyph_brush(&[('\u{E76C}', 0.8)], g.scale * 0.65, g.ink())?;
    add_visual(
        c,
        layers,
        &chevron.brush.cast()?,
        g.width - pad - px(4.0) - chevron.width,
        row_y + (row_h - chevron.height) / 2.0,
        chevron.width,
        chevron.height,
    )?
    .SetOpacity(0.5)?;
    hits.push(g.hit(
        pad,
        row_y,
        g.width - 2.0 * pad,
        row_h,
        IslandAction::Status(StatusCmd::OpenSettings(settings_uri)),
    ));
    Ok(())
}

fn draw_back_button(
    gfx: &Gfx,
    layers: &VisualCollection,
    g: IslandGeometry,
    x: f32,
    y: f32,
    hits: &mut Vec<super::IslandHit>,
) -> Result<f32> {
    let side = g.px(24.0);
    add_rounded_box(
        &gfx.compositor,
        layers,
        x,
        y,
        side,
        side,
        side / 2.0,
        subtle_fill(g.light),
        None,
    )?;
    let arrow = gfx.glyph_brush(&[('\u{E76B}', 0.8)], g.scale * 0.72, g.ink())?;
    add_visual(
        &gfx.compositor,
        layers,
        &arrow.brush.cast()?,
        x + (side - arrow.width) / 2.0,
        y + (side - arrow.height) / 2.0,
        arrow.width,
        arrow.height,
    )?;
    hits.push(g.hit(
        x,
        y,
        side,
        side,
        IslandAction::Status(StatusCmd::BackToControlCenter),
    ));
    Ok(side + g.px(8.0))
}

fn relative_time(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return String::new();
    }
    let now = chrono::Utc::now().timestamp();
    let diff = now.saturating_sub(epoch_secs).max(0);
    if diff < 60 {
        "now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

fn month_grid(year: i32, month: u32) -> (u32, u32, &'static str) {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(NaiveDate::MIN);
    let leading_blanks = first.weekday().num_days_from_sunday();
    let next_month = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let days = next_month.map_or(30, |nm| nm.signed_duration_since(first).num_days() as u32);
    let name = match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    };
    (leading_blanks, days, name)
}

fn shifted_year_month(today: NaiveDate, offset: i32) -> (i32, u32) {
    let total = today.year() * 12 + (today.month0() as i32) + offset;
    let year = total.div_euclid(12);
    let month = (total.rem_euclid(12) + 1) as u32;
    (year, month)
}

/* ----------------------------------------------------- Rendering methods */

impl MenuBar {
    pub(super) fn draw_status_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        height: f32,
        look: &Look,
        kind: PopoverKind,
    ) -> Result<()> {
        self.cc_sliders.clear();
        match kind {
            PopoverKind::ControlCenter => self.draw_control_center(gfx, layers, g, look),
            PopoverKind::Wifi => self.draw_wifi_popover(gfx, layers, g, height, look),
            PopoverKind::Bluetooth => self.draw_bluetooth_popover(gfx, layers, g, height, look),
            PopoverKind::Battery => self.draw_battery_popover(gfx, layers, g, look),
            PopoverKind::Notifications => {
                self.draw_notifications_popover(gfx, layers, g, height, look)
            }
            PopoverKind::Sound => self.draw_sound_popover(gfx, layers, g, height, look),
        }
    }

    fn draw_control_center(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(12.0);
        let gap = px(10.0);
        let inner_w = g.width - 2.0 * pad;
        let left_w = ((inner_w - gap) * 0.49).round();
        let right_w = inner_w - gap - left_w;
        let right_x = pad + left_w + gap;
        let top_h = px(148.0);
        let data = &look.status_popover;
        let blue = accent_blue(g.light);
        let off_bg = subtle_fill(g.light);
        let on_ink = Ink::Light;

        // Left bento card: Wi-Fi, Bluetooth, Airplane Mode.
        add_rounded_box(
            c,
            layers,
            pad,
            pad,
            left_w,
            top_h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        let wifi_on = if data.wifi_loaded && data.wifi.available {
            data.wifi.enabled
        } else {
            matches!(
                look.status.network,
                Network::Wifi { .. } | Network::Ethernet
            )
        };
        let wifi_sub = match &look.status.network {
            Network::Wifi { .. } => data.wifi.connected_ssid.as_deref().unwrap_or("Connected"),
            Network::Ethernet if data.wifi_loaded && data.wifi.available && !data.wifi.enabled => {
                "Off · Ethernet"
            }
            Network::Ethernet => "Ethernet",
            Network::Airplane => "Airplane",
            Network::Offline if wifi_on => "Not connected",
            Network::Offline => "Off",
        };
        let bt_on = look.status.bluetooth_on || (data.bt_loaded && data.bt.enabled);
        let bt_connected = data.bt.devices.iter().filter(|d| d.connected).count();
        let bt_sub = if !bt_on {
            "Off".to_owned()
        } else if bt_connected > 0 {
            format!("{bt_connected} connected")
        } else {
            "On".to_owned()
        };
        let airplane_on = matches!(look.status.network, Network::Airplane);

        struct CcRow {
            sym: char,
            title: &'static str,
            sub: String,
            active: bool,
            color: Color,
            cmd: StatusCmd,
            icon_cmd: Option<StatusCmd>,
        }
        let rows = [
            CcRow {
                sym: '\u{E701}',
                title: "Wi-Fi",
                sub: wifi_sub.to_owned(),
                active: wifi_on,
                color: blue,
                cmd: StatusCmd::OpenSub(Island::Wifi),
                icon_cmd: Some(StatusCmd::ToggleWifi),
            },
            CcRow {
                sym: glyph::BLUETOOTH,
                title: "Bluetooth",
                sub: bt_sub,
                active: bt_on,
                color: blue,
                cmd: StatusCmd::OpenSub(Island::Bluetooth),
                icon_cmd: Some(StatusCmd::ToggleBluetooth),
            },
            CcRow {
                sym: glyph::AIRPLANE,
                title: "Airplane",
                sub: if airplane_on { "On" } else { "Off" }.into(),
                active: airplane_on,
                color: rgba(255, 159, 10, 255),
                cmd: StatusCmd::OpenSettings("ms-settings:network-airplanemode"),
                icon_cmd: None,
            },
        ];
        for (idx, row) in rows.into_iter().enumerate() {
            let CcRow {
                sym,
                title,
                sub,
                active,
                color,
                cmd,
                icon_cmd,
            } = row;
            let ry = pad + px(10.0) + (idx as f32) * px(44.0);
            let diam = px(30.0);
            let icon_x = pad + px(10.0);
            let icon_y = ry + px(4.0);
            draw_circle_icon(
                gfx,
                layers,
                icon_x,
                icon_y,
                diam,
                if active { color } else { off_bg },
                sym,
                g.scale,
                if active { on_ink } else { g.ink() },
            )?;
            // Push circle hit before the row hit so clicking the icon toggles the
            // radio directly (like macOS) while the label opens the sub-popover.
            if let Some(toggle_cmd) = icon_cmd {
                self.island_hits.push(g.hit(
                    icon_x,
                    icon_y,
                    diam,
                    diam,
                    IslandAction::Status(toggle_cmd),
                ));
            }
            let text_x = pad + px(48.0);
            let text_max = (left_w - px(66.0)).max(px(30.0));
            let t = gfx.text_brush_fitted(title, g.scale, 12.0, true, g.ink(), text_max)?;
            add_visual(
                c,
                layers,
                &t.brush.cast()?,
                text_x,
                ry + px(2.0),
                t.width,
                t.height,
            )?;
            let s = gfx.text_brush_fitted(&sub, g.scale, 10.5, false, g.ink(), text_max)?;
            add_visual(
                c,
                layers,
                &s.brush.cast()?,
                text_x,
                ry + px(19.0),
                s.width,
                s.height,
            )?
            .SetOpacity(0.62)?;
            let chev = gfx.glyph_brush(&[('\u{E76C}', 0.72)], g.scale * 0.6, g.ink())?;
            add_visual(
                c,
                layers,
                &chev.brush.cast()?,
                pad + left_w - px(10.0) - chev.width,
                ry + px(19.0) - chev.height / 2.0,
                chev.width,
                chev.height,
            )?
            .SetOpacity(0.42)?;
            self.island_hits.push(g.hit(
                pad + px(4.0),
                ry,
                left_w - px(8.0),
                px(40.0),
                IslandAction::Status(cmd),
            ));
        }

        // Right column top card: Do Not Disturb / Quiet Notifications.
        let half_h = ((top_h - gap) / 2.0).round();
        let dnd_on = look.notifications_silenced;
        add_rounded_box(
            c,
            layers,
            right_x,
            pad,
            right_w,
            half_h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        draw_circle_icon(
            gfx,
            layers,
            right_x + px(10.0),
            pad + (half_h - px(30.0)) / 2.0,
            px(30.0),
            if dnd_on {
                rgba(191, 90, 242, 255)
            } else {
                off_bg
            },
            '\u{E708}', // QuietHours moon
            g.scale,
            if dnd_on { on_ink } else { g.ink() },
        )?;
        let dnd_max = (right_w - px(54.0)).max(px(30.0));
        let dt = gfx.text_brush_fitted("Focus", g.scale, 12.0, true, g.ink(), dnd_max)?;
        add_visual(
            c,
            layers,
            &dt.brush.cast()?,
            right_x + px(46.0),
            pad + px(17.0),
            dt.width,
            dt.height,
        )?;
        let ds = gfx.text_brush_fitted(
            if dnd_on { "Silenced" } else { "Off" },
            g.scale,
            10.5,
            false,
            g.ink(),
            dnd_max,
        )?;
        add_visual(
            c,
            layers,
            &ds.brush.cast()?,
            right_x + px(46.0),
            pad + px(35.0),
            ds.width,
            ds.height,
        )?
        .SetOpacity(0.62)?;
        self.island_hits.push(g.hit(
            right_x,
            pad,
            right_w,
            half_h,
            IslandAction::Status(StatusCmd::ToggleDnd),
        ));

        // Right column bottom card: Battery & Power Plan shortcut.
        let bat_y = pad + half_h + gap;
        let bat_h = top_h - half_h - gap;
        add_rounded_box(
            c,
            layers,
            right_x,
            bat_y,
            right_w,
            bat_h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        let bat_pct = look.battery.map_or(100, |b| b.percent);
        let bat_chg = look.battery.is_some_and(|b| b.charging);
        let bat_col = if bat_chg {
            rgba(48, 209, 88, 255)
        } else if bat_pct <= 20 {
            rgba(255, 69, 58, 255)
        } else {
            off_bg
        };
        let plan_name = data
            .power
            .plans
            .iter()
            .find(|p| p.active)
            .map_or("Power", |p| p.name.as_str());
        draw_circle_icon(
            gfx,
            layers,
            right_x + px(10.0),
            bat_y + (bat_h - px(30.0)) / 2.0,
            px(30.0),
            bat_col,
            '\u{E83F}',
            g.scale,
            if bat_chg || bat_pct <= 20 {
                on_ink
            } else {
                g.ink()
            },
        )?;
        let bat_label = look
            .battery
            .map_or_else(|| "Power".into(), |b| format!("{}%", b.percent));
        let bt1 = gfx.text_brush_fitted(&bat_label, g.scale, 12.0, true, g.ink(), dnd_max)?;
        add_visual(
            c,
            layers,
            &bt1.brush.cast()?,
            right_x + px(46.0),
            bat_y + px(17.0),
            bt1.width,
            bt1.height,
        )?;
        let bt2 = gfx.text_brush_fitted(plan_name, g.scale, 10.5, false, g.ink(), dnd_max)?;
        add_visual(
            c,
            layers,
            &bt2.brush.cast()?,
            right_x + px(46.0),
            bat_y + px(35.0),
            bt2.width,
            bt2.height,
        )?
        .SetOpacity(0.62)?;
        self.island_hits.push(g.hit(
            right_x,
            bat_y,
            right_w,
            bat_h,
            IslandAction::Status(StatusCmd::OpenSub(Island::Battery)),
        ));

        // Display Brightness slider card.
        let disp_y = pad + top_h + gap;
        let slider_card_h = px(58.0);
        let bri_val = data.brightness;
        self.draw_cc_slider_card(
            gfx,
            layers,
            g,
            pad,
            disp_y,
            inner_w,
            slider_card_h,
            "Display",
            '\u{E706}', // Brightness sun
            bri_val,
            CcSliderKind::Brightness,
            false,
        )?;

        // Sound slider card.
        let snd_y = disp_y + slider_card_h + gap;
        let vol_val = look.status.volume.map(|v| v.percent);
        let muted = look.status.volume.is_some_and(|v| v.muted);
        let snd_glyph = if muted {
            glyph::MUTE
        } else {
            glyph::VOLUME[usize::from(look.status.volume.map_or(2, |v| v.level.min(3)))]
        };
        self.draw_cc_slider_card(
            gfx,
            layers,
            g,
            pad,
            snd_y,
            inner_w,
            slider_card_h,
            "Sound",
            snd_glyph,
            vol_val,
            CcSliderKind::Volume,
            true,
        )?;

        // Compact Now Playing card.
        let media_y = snd_y + slider_card_h + gap;
        let media_h = px(58.0);
        add_rounded_box(
            c,
            layers,
            pad,
            media_y,
            inner_w,
            media_h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        if let Some(track) = &look.track {
            let art = px(38.0);
            let art_x = pad + px(10.0);
            let art_y = media_y + (media_h - art) / 2.0;
            let art_brush = match &track.artwork {
                Some(img) => gfx.icon_brush(img, art.max(1.0) as u32)?,
                None => gfx.gradient_cover_brush(
                    &track.title,
                    &track.artist,
                    art.max(1.0) as u32,
                    px(8.0),
                )?,
            };
            add_visual(c, layers, &art_brush.cast()?, art_x, art_y, art, art)?;
            let text_left = art_x + art + px(10.0);
            let text_max = (inner_w - px(136.0)).max(px(40.0));
            let title_str = if !track.title.trim().is_empty() {
                track.title.as_str()
            } else if !track.artist.trim().is_empty() {
                track.artist.as_str()
            } else {
                "Media"
            };
            let t = gfx.text_brush_fitted(title_str, g.scale, 12.0, true, g.ink(), text_max)?;
            add_visual(
                c,
                layers,
                &t.brush.cast()?,
                text_left,
                media_y + px(13.0),
                t.width,
                t.height,
            )?;
            if !track.artist.trim().is_empty() {
                let a =
                    gfx.text_brush_fitted(&track.artist, g.scale, 10.5, false, g.ink(), text_max)?;
                add_visual(
                    c,
                    layers,
                    &a.brush.cast()?,
                    text_left,
                    media_y + px(30.0),
                    a.width,
                    a.height,
                )?
                .SetOpacity(0.62)?;
            }
            let btn = px(28.0);
            let next_x = pad + inner_w - px(10.0) - btn;
            let play_x = next_x - px(4.0) - btn;
            let btn_y = media_y + (media_h - btn) / 2.0;
            let play_glyph = if track.playing {
                TransportGlyph::Pause
            } else {
                TransportGlyph::Play
            };
            for (bx, tg, ctrl, enabled) in [
                (play_x, play_glyph, MediaControl::PlayPause, track.toggle),
                (next_x, TransportGlyph::Next, MediaControl::Next, track.next),
            ] {
                let icon = gfx.transport_brush(tg, g.scale * 0.85, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &icon.brush.cast()?,
                    bx + (btn - icon.width) / 2.0,
                    btn_y + (btn - icon.height) / 2.0,
                    icon.width,
                    icon.height,
                )?
                .SetOpacity(if enabled { 0.92 } else { 0.3 })?;
                if enabled {
                    self.island_hits.push(g.hit(
                        bx,
                        btn_y,
                        btn,
                        btn,
                        IslandAction::Status(StatusCmd::Media(ctrl)),
                    ));
                }
            }
        } else {
            let icon = gfx.glyph_brush(&[('\u{E8D6}', 0.85)], g.scale * 0.95, g.ink())?;
            add_visual(
                c,
                layers,
                &icon.brush.cast()?,
                pad + px(16.0),
                media_y + (media_h - icon.height) / 2.0,
                icon.width,
                icon.height,
            )?
            .SetOpacity(0.55)?;
            add_panel_text(
                gfx,
                layers,
                "Not Playing",
                pad + px(48.0),
                media_y + px(21.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.55,
            )?;
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_cc_slider_card(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        title: &str,
        symbol: char,
        value: Option<u8>,
        kind: CcSliderKind,
        has_output_chevron: bool,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        add_rounded_box(
            c,
            layers,
            x,
            y,
            w,
            h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        add_panel_text(
            gfx,
            layers,
            title,
            x + px(12.0),
            y + px(8.0),
            g.scale,
            11.5,
            true,
            g.ink(),
            0.9,
        )?;
        let label_right = x + w
            - if has_output_chevron {
                px(34.0)
            } else {
                px(12.0)
            };
        let pct_text = value.map_or_else(|| "—".into(), |v| format!("{v}%"));
        let pct_brush = gfx.text_brush_sized(&pct_text, g.scale, 11.0, false, g.ink())?;
        let label_top = y + px(8.0);
        let label_vis = add_visual(
            c,
            layers,
            &pct_brush.brush.cast()?,
            label_right - pct_brush.width,
            label_top,
            pct_brush.width,
            pct_brush.height,
        )?;
        label_vis.SetOpacity(0.68)?;

        let glyph_x = x + px(10.0);
        let track_y = y + px(30.0);
        let track_h = px(18.0);
        let right_reserve = if has_output_chevron {
            px(34.0)
        } else {
            px(12.0)
        };
        let track_x = x + px(36.0);
        let track_w = (x + w - right_reserve - track_x).max(px(60.0));
        let glyph_btn = px(22.0);
        let icon = gfx.glyph_brush(&[(symbol, 0.85)], g.scale * 0.8, g.ink())?;
        add_visual(
            c,
            layers,
            &icon.brush.cast()?,
            glyph_x + (glyph_btn - icon.width) / 2.0,
            track_y + (track_h - icon.height) / 2.0,
            icon.width,
            icon.height,
        )?
        .SetOpacity(if value.is_some() { 0.82 } else { 0.35 })?;
        if kind == CcSliderKind::Volume {
            self.island_hits.push(g.hit(
                glyph_x,
                track_y - px(2.0),
                glyph_btn,
                track_h + px(4.0),
                IslandAction::Status(StatusCmd::ToggleMuteInCc),
            ));
        }

        let track_bg = if g.light {
            rgba(0, 0, 0, 26)
        } else {
            rgba(255, 255, 255, 34)
        };
        add_rounded_box(
            c,
            layers,
            track_x,
            track_y,
            track_w,
            track_h,
            track_h / 2.0,
            track_bg,
            None,
        )?;
        let pct = value.unwrap_or(0).min(100);
        let fill_w = (track_w * f32::from(pct) / 100.0).max(0.0);
        let fill_color = if g.light {
            rgba(255, 255, 255, 235)
        } else {
            rgba(255, 255, 255, 215)
        };
        let (_, fill_geom) = retained_rounded_box(
            c,
            layers,
            track_x,
            track_y,
            fill_w,
            track_h,
            (track_h / 2.0).min(fill_w / 2.0),
            fill_color,
            None,
        )?;
        if value.is_some() {
            let span = VolumeTrack {
                start: g.left + track_x,
                end: g.left + track_x + track_w,
                across: g.top + track_y + track_h / 2.0,
                horizontal: true,
            };
            self.island_hits.push(g.hit(
                track_x,
                track_y - px(4.0),
                track_w,
                track_h + px(8.0),
                IslandAction::CcSlider(kind, span),
            ));
            self.cc_sliders.push(CcSliderControl {
                kind,
                fill: fill_geom,
                track_h,
                track_w,
                label: label_vis,
                geometry: g,
                label_right,
                label_top,
                percent: pct,
            });
        }

        if has_output_chevron {
            let chev_x = x + w - px(28.0);
            let chev_y = y + (h - px(24.0)) / 2.0;
            let chev = gfx.glyph_brush(&[('\u{E76C}', 0.8)], g.scale * 0.65, g.ink())?;
            add_visual(
                c,
                layers,
                &chev.brush.cast()?,
                chev_x + (px(20.0) - chev.width) / 2.0,
                chev_y + (px(24.0) - chev.height) / 2.0,
                chev.width,
                chev.height,
            )?
            .SetOpacity(0.55)?;
            self.island_hits.push(g.hit(
                chev_x,
                chev_y,
                px(22.0),
                px(24.0),
                IslandAction::Status(StatusCmd::OpenSoundMenu),
            ));
        }
        Ok(())
    }

    fn draw_wifi_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        height: f32,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(14.0);
        let data = &look.status_popover;
        let blue = accent_blue(g.light);

        let mut title_x = pad;
        if self.status_back_to_cc {
            title_x += draw_back_button(gfx, layers, g, pad, px(11.0), &mut self.island_hits)?;
        }
        add_panel_text(
            gfx,
            layers,
            "Wi-Fi",
            title_x,
            px(13.0),
            g.scale,
            13.5,
            true,
            g.ink(),
            0.96,
        )?;

        let sw_w = px(38.0);
        let sw_x = g.width - pad - sw_w;
        let sw_y = px(12.0);
        if data.wifi.available {
            let (_, sw_h) =
                draw_toggle_switch(c, layers, sw_x, sw_y, g.scale, data.wifi.enabled, g.light)?;
            self.island_hits.push(g.hit(
                sw_x,
                sw_y,
                sw_w,
                sw_h,
                IslandAction::Status(StatusCmd::ToggleWifi),
            ));
            if data.wifi.enabled {
                let ref_side = px(22.0);
                let ref_x = sw_x - px(8.0) - ref_side;
                let ref_icon = gfx.glyph_brush(&[('\u{E72C}', 0.8)], g.scale * 0.72, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &ref_icon.brush.cast()?,
                    ref_x + (ref_side - ref_icon.width) / 2.0,
                    sw_y + (ref_side - ref_icon.height) / 2.0,
                    ref_icon.width,
                    ref_icon.height,
                )?
                .SetOpacity(if data.scanning_wifi { 0.4 } else { 0.78 })?;
                self.island_hits.push(g.hit(
                    ref_x,
                    sw_y,
                    ref_side,
                    ref_side,
                    IslandAction::Status(StatusCmd::ScanWifi),
                ));
            }
        }

        let mut y = px(46.0);
        if !data.wifi_loaded {
            add_panel_text(
                gfx,
                layers,
                "Scanning networks…",
                pad,
                y + px(18.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Wi-Fi Settings…",
                "ms-settings:network-wifi",
                &mut self.island_hits,
            )?;
            return Ok(());
        }
        if !data.wifi.available {
            add_panel_text(
                gfx,
                layers,
                "No Wi-Fi adapter detected",
                pad,
                y + px(16.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Network Settings…",
                "ms-settings:network",
                &mut self.island_hits,
            )?;
            return Ok(());
        }
        if !data.wifi.enabled {
            add_panel_text(
                gfx,
                layers,
                "Wi-Fi is turned off",
                pad,
                y + px(20.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Wi-Fi Settings…",
                "ms-settings:network-wifi",
                &mut self.island_hits,
            )?;
            return Ok(());
        }

        if let Some(target_ssid) = &look.wifi_password_ssid {
            let card_h = px(108.0);
            let card_w = g.width - 2.0 * pad;
            let blue = accent_blue(g.light);
            add_rounded_box(
                c,
                layers,
                pad,
                y,
                card_w,
                card_h,
                px(12.0),
                card_fill(g.light),
                Some(blue),
            )?;
            let title = gfx.text_brush_fitted(
                &format!("Join \"{target_ssid}\""),
                g.scale,
                12.5,
                true,
                g.ink(),
                card_w - px(24.0),
            )?;
            add_visual(
                c,
                layers,
                &title.brush.cast()?,
                pad + px(12.0),
                y + px(9.0),
                title.width,
                title.height,
            )?;
            let sub_text = look
                .wifi_password_error
                .as_deref()
                .unwrap_or("Enter the password for this network");
            let sub_color = if look.wifi_password_error.is_some() {
                rgba(255, 69, 58, 255)
            } else if g.light {
                rgba(0, 0, 0, 155)
            } else {
                rgba(255, 255, 255, 160)
            };
            let sub_b =
                gfx.text_brush_fitted(sub_text, g.scale, 10.5, false, g.ink(), card_w - px(24.0))?;
            let sub_mask = c.CreateMaskBrush()?;
            sub_mask.SetMask(&sub_b.brush)?;
            sub_mask.SetSource(&c.CreateColorBrushWithColor(sub_color)?)?;
            add_visual(
                c,
                layers,
                &sub_mask.cast()?,
                pad + px(12.0),
                y + px(26.0),
                sub_b.width,
                sub_b.height,
            )?;

            let box_x = pad + px(12.0);
            let box_y = y + px(44.0);
            let box_w = card_w - px(24.0);
            let box_h = px(26.0);
            add_rounded_box(
                c,
                layers,
                box_x,
                box_y,
                box_w,
                box_h,
                px(7.0),
                if g.light {
                    rgba(255, 255, 255, 210)
                } else {
                    rgba(0, 0, 0, 95)
                },
                Some(blue),
            )?;
            let text_max = (box_w - px(16.0)).max(px(20.0));
            let caret_x = if look.wifi_password_masked_len == 0 {
                let ph = gfx.text_brush_sized("Password", g.scale, 11.5, false, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &ph.brush.cast()?,
                    box_x + px(8.0),
                    box_y + (box_h - ph.height) / 2.0,
                    ph.width,
                    ph.height,
                )?
                .SetOpacity(0.42)?;
                box_x + px(8.0)
            } else {
                let masked = "•".repeat(look.wifi_password_masked_len);
                let mb = gfx.text_brush_fitted(&masked, g.scale, 12.5, false, g.ink(), text_max)?;
                add_visual(
                    c,
                    layers,
                    &mb.brush.cast()?,
                    box_x + px(8.0),
                    box_y + (box_h - mb.height) / 2.0,
                    mb.width,
                    mb.height,
                )?;
                (box_x + px(9.0) + mb.width).min(box_x + box_w - px(6.0))
            };
            add_visual(
                c,
                layers,
                &c.CreateColorBrushWithColor(blue)?.cast()?,
                caret_x,
                box_y + px(5.0),
                px(1.5).max(1.5),
                box_h - px(10.0),
            )?;
            self.island_hits.push(g.hit(
                box_x,
                box_y,
                box_w,
                box_h,
                IslandAction::Status(StatusCmd::FocusWifiPassword),
            ));

            let btn_h = px(22.0);
            let btn_y = y + px(78.0);
            let join_w = px(56.0);
            let join_x = pad + card_w - px(12.0) - join_w;
            let cancel_w = px(60.0);
            let cancel_x = join_x - px(6.0) - cancel_w;
            let ready = look.wifi_password_masked_len >= 8;
            add_rounded_box(
                c,
                layers,
                cancel_x,
                btn_y,
                cancel_w,
                btn_h,
                px(11.0),
                subtle_fill(g.light),
                None,
            )?;
            let cl = gfx.text_brush_sized("Cancel", g.scale, 10.5, false, g.ink())?;
            add_visual(
                c,
                layers,
                &cl.brush.cast()?,
                cancel_x + (cancel_w - cl.width) / 2.0,
                btn_y + (btn_h - cl.height) / 2.0,
                cl.width,
                cl.height,
            )?;
            self.island_hits.push(g.hit(
                cancel_x,
                btn_y,
                cancel_w,
                btn_h,
                IslandAction::Status(StatusCmd::CancelWifiPassword),
            ));
            add_rounded_box(
                c,
                layers,
                join_x,
                btn_y,
                join_w,
                btn_h,
                px(11.0),
                if ready { blue } else { subtle_fill(g.light) },
                None,
            )?;
            let jl = gfx.text_brush_sized(
                "Join",
                g.scale,
                10.5,
                true,
                if ready { Ink::Light } else { g.ink() },
            )?;
            add_visual(
                c,
                layers,
                &jl.brush.cast()?,
                join_x + (join_w - jl.width) / 2.0,
                btn_y + (btn_h - jl.height) / 2.0,
                jl.width,
                jl.height,
            )?
            .SetOpacity(if ready { 1.0 } else { 0.65 })?;
            self.island_hits.push(g.hit(
                join_x,
                btn_y,
                join_w,
                btn_h,
                IslandAction::Status(StatusCmd::SubmitWifiPassword),
            ));
            y += card_h + px(10.0);
        }

        if let Some(ssid) = &data.wifi.connected_ssid {
            let card_h = px(50.0);
            add_rounded_box(
                c,
                layers,
                pad,
                y,
                g.width - 2.0 * pad,
                card_h,
                px(12.0),
                card_fill(g.light),
                Some(card_border(g.light)),
            )?;
            let bars = data
                .wifi
                .networks
                .iter()
                .find(|n| n.connected)
                .map_or(4, |n| n.bars);
            add_rounded_box(
                c,
                layers,
                pad + px(10.0),
                y + px(10.0),
                px(30.0),
                px(30.0),
                px(15.0),
                blue,
                None,
            )?;
            let wf = gfx.wifi_brush(bars, true, g.scale * 0.85, Ink::Light)?;
            add_visual(
                c,
                layers,
                &wf.brush.cast()?,
                pad + px(10.0) + (px(30.0) - wf.width) / 2.0,
                y + px(10.0) + (px(30.0) - wf.height) / 2.0,
                wf.width,
                wf.height,
            )?;
            let t_max = (g.width - 2.0 * pad - px(130.0)).max(px(40.0));
            let t = gfx.text_brush_fitted(ssid, g.scale, 12.5, true, g.ink(), t_max)?;
            add_visual(
                c,
                layers,
                &t.brush.cast()?,
                pad + px(48.0),
                y + px(8.0),
                t.width,
                t.height,
            )?;
            add_panel_text(
                gfx,
                layers,
                "Connected",
                pad + px(48.0),
                y + px(26.0),
                g.scale,
                10.5,
                false,
                g.ink(),
                0.6,
            )?;
            let disc_w = px(68.0);
            let disc_h = px(24.0);
            let disc_x = g.width - pad - px(10.0) - disc_w;
            let disc_y = y + (card_h - disc_h) / 2.0;
            add_rounded_box(
                c,
                layers,
                disc_x,
                disc_y,
                disc_w,
                disc_h,
                px(12.0),
                subtle_fill(g.light),
                None,
            )?;
            let dl = gfx.text_brush_sized("Disconnect", g.scale, 10.5, false, g.ink())?;
            add_visual(
                c,
                layers,
                &dl.brush.cast()?,
                disc_x + (disc_w - dl.width) / 2.0,
                disc_y + (disc_h - dl.height) / 2.0,
                dl.width,
                dl.height,
            )?;
            self.island_hits.push(g.hit(
                disc_x,
                disc_y,
                disc_w,
                disc_h,
                IslandAction::Status(StatusCmd::DisconnectWifi),
            ));
            y += card_h + px(10.0);
        }

        add_panel_text(
            gfx,
            layers,
            "Other Networks",
            pad,
            y,
            g.scale,
            11.0,
            true,
            g.ink(),
            0.56,
        )?;
        y += px(20.0);

        let others: Vec<(usize, &wifi::WifiNetwork)> = data
            .wifi
            .networks
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.connected)
            .collect();
        let max_scroll = others.len().saturating_sub(MAX_VISIBLE_ROWS);
        self.status_scroll = self.status_scroll.min(max_scroll);
        if others.is_empty() {
            let empty_msg = data.wifi.error.as_deref().unwrap_or(if data.scanning_wifi {
                "Scanning for networks…"
            } else {
                "No other networks found"
            });
            add_panel_text(
                gfx,
                layers,
                empty_msg,
                pad + px(4.0),
                y + px(10.0),
                g.scale,
                11.5,
                false,
                g.ink(),
                0.5,
            )?;
        } else {
            for (row_idx, (orig_idx, net)) in others
                .iter()
                .skip(self.status_scroll)
                .take(MAX_VISIBLE_ROWS)
                .enumerate()
            {
                let ry = y + (row_idx as f32) * px(LIST_ROW_H);
                let wf = gfx.wifi_brush(net.bars, true, g.scale * 0.8, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &wf.brush.cast()?,
                    pad + px(6.0),
                    ry + (px(LIST_ROW_H) - wf.height) / 2.0,
                    wf.width,
                    wf.height,
                )?
                .SetOpacity(0.85)?;
                let lock_reserve = if net.secured { px(26.0) } else { px(8.0) };
                let t_max = (g.width - 2.0 * pad - px(34.0) - lock_reserve).max(px(40.0));
                let t = gfx.text_brush_fitted(
                    &net.ssid,
                    g.scale,
                    12.0,
                    net.profile.is_some(),
                    g.ink(),
                    t_max,
                )?;
                let ty = if net.profile.is_some() {
                    ry + px(4.0)
                } else {
                    ry + (px(LIST_ROW_H) - t.height) / 2.0
                };
                add_visual(
                    c,
                    layers,
                    &t.brush.cast()?,
                    pad + px(32.0),
                    ty,
                    t.width,
                    t.height,
                )?;
                if net.profile.is_some() {
                    add_panel_text(
                        gfx,
                        layers,
                        "Saved",
                        pad + px(32.0),
                        ry + px(21.0),
                        g.scale,
                        10.0,
                        false,
                        g.ink(),
                        0.52,
                    )?;
                }
                if net.secured {
                    let lk = gfx.glyph_brush(&[('\u{E72E}', 0.8)], g.scale * 0.65, g.ink())?;
                    add_visual(
                        c,
                        layers,
                        &lk.brush.cast()?,
                        g.width - pad - px(6.0) - lk.width,
                        ry + (px(LIST_ROW_H) - lk.height) / 2.0,
                        lk.width,
                        lk.height,
                    )?
                    .SetOpacity(0.55)?;
                }
                self.island_hits.push(g.hit(
                    pad,
                    ry,
                    g.width - 2.0 * pad,
                    px(LIST_ROW_H),
                    IslandAction::Status(StatusCmd::ConnectWifi(*orig_idx)),
                ));
            }
        }
        if let Some(hint) = &data.status_hint {
            let hb =
                gfx.text_brush_fitted(hint, g.scale, 10.5, false, g.ink(), g.width - 2.0 * pad)?;
            add_visual(
                c,
                layers,
                &hb.brush.cast()?,
                pad,
                height - px(62.0),
                hb.width,
                hb.height,
            )?
            .SetOpacity(0.75)?;
        }
        draw_footer_button(
            gfx,
            layers,
            g,
            height - px(40.0),
            "Wi-Fi Settings…",
            "ms-settings:network-wifi",
            &mut self.island_hits,
        )?;
        Ok(())
    }

    fn draw_bluetooth_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        height: f32,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(14.0);
        let data = &look.status_popover;
        let blue = accent_blue(g.light);

        let mut title_x = pad;
        if self.status_back_to_cc {
            title_x += draw_back_button(gfx, layers, g, pad, px(11.0), &mut self.island_hits)?;
        }
        add_panel_text(
            gfx,
            layers,
            "Bluetooth",
            title_x,
            px(13.0),
            g.scale,
            13.5,
            true,
            g.ink(),
            0.96,
        )?;

        let sw_w = px(38.0);
        let sw_x = g.width - pad - sw_w;
        let sw_y = px(12.0);
        if data.bt.available {
            let (_, sw_h) =
                draw_toggle_switch(c, layers, sw_x, sw_y, g.scale, data.bt.enabled, g.light)?;
            self.island_hits.push(g.hit(
                sw_x,
                sw_y,
                sw_w,
                sw_h,
                IslandAction::Status(StatusCmd::ToggleBluetooth),
            ));
            let ref_side = px(22.0);
            let ref_x = sw_x - px(8.0) - ref_side;
            let ref_icon = gfx.glyph_brush(&[('\u{E72C}', 0.8)], g.scale * 0.72, g.ink())?;
            add_visual(
                c,
                layers,
                &ref_icon.brush.cast()?,
                ref_x + (ref_side - ref_icon.width) / 2.0,
                sw_y + (ref_side - ref_icon.height) / 2.0,
                ref_icon.width,
                ref_icon.height,
            )?
            .SetOpacity(0.78)?;
            self.island_hits.push(g.hit(
                ref_x,
                sw_y,
                ref_side,
                ref_side,
                IslandAction::Status(StatusCmd::RefreshBluetooth),
            ));
        }

        let mut y = px(46.0);
        if !data.bt_loaded {
            add_panel_text(
                gfx,
                layers,
                "Loading Bluetooth devices…",
                pad,
                y + px(16.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Bluetooth Settings…",
                "ms-settings:bluetooth",
                &mut self.island_hits,
            )?;
            return Ok(());
        }
        if !data.bt.available {
            add_panel_text(
                gfx,
                layers,
                "No Bluetooth adapter detected",
                pad,
                y + px(16.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Bluetooth Settings…",
                "ms-settings:bluetooth",
                &mut self.island_hits,
            )?;
            return Ok(());
        }
        if !data.bt.enabled {
            add_panel_text(
                gfx,
                layers,
                "Bluetooth is turned off",
                pad,
                y + px(20.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.6,
            )?;
            draw_footer_button(
                gfx,
                layers,
                g,
                height - px(40.0),
                "Bluetooth Settings…",
                "ms-settings:bluetooth",
                &mut self.island_hits,
            )?;
            return Ok(());
        }

        add_panel_text(
            gfx,
            layers,
            "Devices",
            pad,
            y,
            g.scale,
            11.0,
            true,
            g.ink(),
            0.56,
        )?;
        y += px(20.0);

        let max_scroll = data.bt.devices.len().saturating_sub(MAX_VISIBLE_ROWS);
        self.status_scroll = self.status_scroll.min(max_scroll);
        if data.bt.devices.is_empty() {
            add_panel_text(
                gfx,
                layers,
                "No paired devices",
                pad + px(4.0),
                y + px(10.0),
                g.scale,
                11.5,
                false,
                g.ink(),
                0.5,
            )?;
        } else {
            for (row_idx, (orig_idx, dev)) in data
                .bt
                .devices
                .iter()
                .enumerate()
                .skip(self.status_scroll)
                .take(MAX_VISIBLE_ROWS)
                .enumerate()
            {
                let ry = y + (row_idx as f32) * px(LIST_ROW_H);
                let sym = match dev.kind {
                    BtDeviceKind::Audio => glyph::HEADSET,
                    BtDeviceKind::Mouse => glyph::MOUSE,
                    BtDeviceKind::Keyboard => glyph::KEYBOARD,
                    BtDeviceKind::Phone => '\u{E8EA}',
                    BtDeviceKind::Other => glyph::BLUETOOTH,
                };
                draw_circle_icon(
                    gfx,
                    layers,
                    pad,
                    ry + px(5.0),
                    px(30.0),
                    if dev.connected {
                        blue
                    } else {
                        subtle_fill(g.light)
                    },
                    sym,
                    g.scale * 0.9,
                    if dev.connected { Ink::Light } else { g.ink() },
                )?;
                let action_reserve = if dev.can_toggle_audio {
                    px(78.0)
                } else if dev.battery.is_some() {
                    px(42.0)
                } else {
                    0.0
                };
                let t_max = (g.width - 2.0 * pad - px(42.0) - action_reserve).max(px(40.0));
                let t =
                    gfx.text_brush_fitted(&dev.name, g.scale, 12.0, dev.connected, g.ink(), t_max)?;
                add_visual(
                    c,
                    layers,
                    &t.brush.cast()?,
                    pad + px(38.0),
                    ry + px(4.0),
                    t.width,
                    t.height,
                )?;
                let sub = if dev.connected {
                    "Connected"
                } else {
                    "Not connected"
                };
                add_panel_text(
                    gfx,
                    layers,
                    sub,
                    pad + px(38.0),
                    ry + px(21.0),
                    g.scale,
                    10.0,
                    false,
                    g.ink(),
                    if dev.connected { 0.78 } else { 0.48 },
                )?;
                if dev.can_toggle_audio {
                    let pill_label = if dev.connected {
                        "Disconnect"
                    } else {
                        "Connect"
                    };
                    let pill_w = if dev.connected { px(68.0) } else { px(58.0) };
                    let pill_h = px(22.0);
                    let pill_x = g.width - pad - pill_w;
                    let pill_y = ry + (px(LIST_ROW_H) - pill_h) / 2.0;
                    add_rounded_box(
                        c,
                        layers,
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        px(11.0),
                        if dev.connected {
                            subtle_fill(g.light)
                        } else {
                            blue
                        },
                        None,
                    )?;
                    let pl = gfx.text_brush_sized(
                        pill_label,
                        g.scale,
                        10.0,
                        !dev.connected,
                        if dev.connected { g.ink() } else { Ink::Light },
                    )?;
                    add_visual(
                        c,
                        layers,
                        &pl.brush.cast()?,
                        pill_x + (pill_w - pl.width) / 2.0,
                        pill_y + (pill_h - pl.height) / 2.0,
                        pl.width,
                        pl.height,
                    )?;
                    // Push before the row hit so clicking the pill toggles audio directly.
                    self.island_hits.push(g.hit(
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        IslandAction::Status(StatusCmd::ToggleBtDevice(orig_idx)),
                    ));
                } else if let Some(pct) = dev.battery {
                    add_panel_text_right(
                        gfx,
                        layers,
                        &format!("{pct}%"),
                        g.width - pad,
                        ry + px(13.0),
                        g.scale,
                        11.0,
                        false,
                        g.ink(),
                        0.7,
                    )?;
                }
                self.island_hits.push(g.hit(
                    pad,
                    ry,
                    g.width - 2.0 * pad,
                    px(LIST_ROW_H),
                    IslandAction::Status(StatusCmd::OpenSettings("ms-settings:bluetooth")),
                ));
            }
        }
        if let Some(hint) = &data.status_hint {
            let hb =
                gfx.text_brush_fitted(hint, g.scale, 10.5, false, g.ink(), g.width - 2.0 * pad)?;
            add_visual(
                c,
                layers,
                &hb.brush.cast()?,
                pad,
                height - px(62.0),
                hb.width,
                hb.height,
            )?
            .SetOpacity(0.75)?;
        }
        draw_footer_button(
            gfx,
            layers,
            g,
            height - px(40.0),
            "Bluetooth Settings…",
            "ms-settings:bluetooth",
            &mut self.island_hits,
        )?;
        Ok(())
    }

    fn draw_battery_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(14.0);
        let data = &look.status_popover;
        let blue = accent_blue(g.light);

        let mut title_x = pad;
        if self.status_back_to_cc {
            title_x += draw_back_button(gfx, layers, g, pad, px(11.0), &mut self.island_hits)?;
        }
        add_panel_text(
            gfx,
            layers,
            "Battery",
            title_x,
            px(13.0),
            g.scale,
            13.5,
            true,
            g.ink(),
            0.96,
        )?;

        let pct = look.battery.map_or(100, |b| b.percent);
        let charging = look.battery.is_some_and(|b| b.charging);
        let saver = look.battery.is_some_and(|b| b.saver);
        add_panel_text_right(
            gfx,
            layers,
            &format!("{pct}%"),
            g.width - pad,
            px(10.0),
            g.scale,
            20.0,
            true,
            g.ink(),
            0.96,
        )?;

        let state_label = match look.battery {
            Some(b) if b.charging && b.percent >= 100 => "Fully Charged · On AC Power",
            Some(b) if b.charging => "Charging · Power Adapter",
            Some(b) if b.saver => "On Battery · Energy Saver",
            Some(_) => "Using Battery Power",
            None => "Plugged In",
        };
        add_panel_text(
            gfx,
            layers,
            state_label,
            pad,
            px(44.0),
            g.scale,
            11.0,
            false,
            g.ink(),
            0.65,
        )?;

        let bar_y = px(66.0);
        let bar_w = g.width - 2.0 * pad;
        let bar_h = px(10.0);
        add_rounded_box(
            c,
            layers,
            pad,
            bar_y,
            bar_w,
            bar_h,
            bar_h / 2.0,
            subtle_fill(g.light),
            None,
        )?;
        let fill_color = if charging {
            rgba(48, 209, 88, 255)
        } else if saver || pct <= 20 {
            rgba(255, 159, 10, 255)
        } else if pct <= 10 {
            rgba(255, 69, 58, 255)
        } else {
            rgba(48, 209, 88, 255)
        };
        let fill_w = (bar_w * f32::from(pct.min(100)) / 100.0).max(bar_h);
        add_rounded_box(
            c,
            layers,
            pad,
            bar_y,
            fill_w.min(bar_w),
            bar_h,
            bar_h / 2.0,
            fill_color,
            None,
        )?;

        let mut y = px(92.0);
        add_panel_text(
            gfx,
            layers,
            "Power Plan",
            pad,
            y,
            g.scale,
            11.0,
            true,
            g.ink(),
            0.56,
        )?;
        y += px(22.0);

        if !data.power_loaded {
            add_panel_text(
                gfx,
                layers,
                "Reading power plans…",
                pad,
                y + px(6.0),
                g.scale,
                11.5,
                false,
                g.ink(),
                0.55,
            )?;
            y += px(36.0);
        } else if data.power.plans.is_empty() {
            add_panel_text(
                gfx,
                layers,
                "No power plans reported",
                pad,
                y + px(6.0),
                g.scale,
                11.5,
                false,
                g.ink(),
                0.55,
            )?;
            y += px(36.0);
        } else {
            for (idx, plan) in data.power.plans.iter().enumerate() {
                let rh = px(32.0);
                if plan.active {
                    add_rounded_box(
                        c,
                        layers,
                        pad,
                        y,
                        bar_w,
                        rh,
                        px(9.0),
                        card_fill(g.light),
                        Some(card_border(g.light)),
                    )?;
                }
                let t = gfx.text_brush_fitted(
                    &plan.name,
                    g.scale,
                    12.0,
                    plan.active,
                    g.ink(),
                    bar_w - px(44.0),
                )?;
                add_visual(
                    c,
                    layers,
                    &t.brush.cast()?,
                    pad + px(10.0),
                    y + (rh - t.height) / 2.0,
                    t.width,
                    t.height,
                )?;
                if plan.active {
                    let chk = gfx.glyph_brush(&[('\u{E73E}', 0.85)], g.scale * 0.72, Ink::Light)?;
                    add_rounded_box(
                        c,
                        layers,
                        pad + bar_w - px(26.0),
                        y + px(7.0),
                        px(18.0),
                        px(18.0),
                        px(9.0),
                        blue,
                        None,
                    )?;
                    add_visual(
                        c,
                        layers,
                        &chk.brush.cast()?,
                        pad + bar_w - px(26.0) + (px(18.0) - chk.width) / 2.0,
                        y + px(7.0) + (px(18.0) - chk.height) / 2.0,
                        chk.width,
                        chk.height,
                    )?;
                }
                self.island_hits.push(g.hit(
                    pad,
                    y,
                    bar_w,
                    rh,
                    IslandAction::Status(StatusCmd::SelectPowerPlan(idx)),
                ));
                y += px(36.0);
            }
        }

        if let Some(current_mode) = data.power.mode {
            y += px(6.0);
            add_panel_text(
                gfx,
                layers,
                "Power Mode",
                pad,
                y,
                g.scale,
                11.0,
                true,
                g.ink(),
                0.56,
            )?;
            y += px(20.0);
            let seg_gap = px(4.0);
            let seg_w = ((bar_w - 2.0 * seg_gap) / 3.0).floor();
            let seg_h = px(28.0);
            for (i, (mode, label)) in [
                (PowerMode::Efficiency, "Efficiency"),
                (PowerMode::Balanced, "Balanced"),
                (PowerMode::Performance, "Best"),
            ]
            .into_iter()
            .enumerate()
            {
                let sx = pad + (i as f32) * (seg_w + seg_gap);
                let active = current_mode == Some(mode);
                add_rounded_box(
                    c,
                    layers,
                    sx,
                    y,
                    seg_w,
                    seg_h,
                    px(8.0),
                    if active { blue } else { card_fill(g.light) },
                    None,
                )?;
                let lb = gfx.text_brush_sized(
                    label,
                    g.scale,
                    10.5,
                    active,
                    if active { Ink::Light } else { g.ink() },
                )?;
                add_visual(
                    c,
                    layers,
                    &lb.brush.cast()?,
                    sx + (seg_w - lb.width) / 2.0,
                    y + (seg_h - lb.height) / 2.0,
                    lb.width,
                    lb.height,
                )?;
                self.island_hits.push(g.hit(
                    sx,
                    y,
                    seg_w,
                    seg_h,
                    IslandAction::Status(StatusCmd::SelectPowerMode(mode)),
                ));
            }
            y += seg_h + px(8.0);
        }

        if let Some(hint) = &data.status_hint {
            let hb = gfx.text_brush_fitted(hint, g.scale, 10.5, false, g.ink(), bar_w)?;
            add_visual(
                c,
                layers,
                &hb.brush.cast()?,
                pad,
                y + px(2.0),
                hb.width,
                hb.height,
            )?
            .SetOpacity(0.75)?;
            y += px(22.0);
        }
        draw_footer_button(
            gfx,
            layers,
            g,
            y + px(2.0),
            "Battery Settings…",
            "ms-settings:powersleep",
            &mut self.island_hits,
        )?;
        Ok(())
    }

    fn draw_notifications_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        height: f32,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(14.0);
        let inner_w = g.width - 2.0 * pad;
        let data = &look.status_popover;
        let today = Local::now().date_naive();
        let date_str = format!(
            "{}, {} {}",
            today.format("%a"),
            today.format("%b"),
            today.day()
        );

        add_panel_text(
            gfx,
            layers,
            &date_str,
            pad,
            px(13.0),
            g.scale,
            13.5,
            true,
            g.ink(),
            0.96,
        )?;
        if data.notifications.access == AccessState::Allowed && !data.notifications.items.is_empty()
        {
            let clr_w = px(62.0);
            let clr_h = px(22.0);
            let clr_x = g.width - pad - clr_w;
            add_rounded_box(
                c,
                layers,
                clr_x,
                px(11.0),
                clr_w,
                clr_h,
                px(11.0),
                subtle_fill(g.light),
                None,
            )?;
            let cl = gfx.text_brush_sized("Clear All", g.scale, 10.5, false, g.ink())?;
            add_visual(
                c,
                layers,
                &cl.brush.cast()?,
                clr_x + (clr_w - cl.width) / 2.0,
                px(11.0) + (clr_h - cl.height) / 2.0,
                cl.width,
                cl.height,
            )?;
            self.island_hits.push(g.hit(
                clr_x,
                px(11.0),
                clr_w,
                clr_h,
                IslandAction::Status(StatusCmd::ClearNotifications),
            ));
        }

        // Mini macOS Calendar Card.
        let cal_y = px(44.0);
        let cal_h = px(192.0);
        add_rounded_box(
            c,
            layers,
            pad,
            cal_y,
            inner_w,
            cal_h,
            px(14.0),
            card_fill(g.light),
            Some(card_border(g.light)),
        )?;
        let (year, month) = shifted_year_month(today, data.calendar_month_offset);
        let (leading, days, month_name) = month_grid(year, month);
        add_panel_text(
            gfx,
            layers,
            &format!("{month_name} {year}"),
            pad + px(12.0),
            cal_y + px(10.0),
            g.scale,
            12.0,
            true,
            g.ink(),
            0.92,
        )?;

        let nav_side = px(22.0);
        let next_x = pad + inner_w - px(8.0) - nav_side;
        let prev_x = next_x - px(4.0) - nav_side;
        if data.calendar_month_offset != 0 {
            let today_w = px(44.0);
            let today_h = px(20.0);
            let today_x = prev_x - px(6.0) - today_w;
            let today_y = cal_y + px(9.0);
            add_rounded_box(
                c,
                layers,
                today_x,
                today_y,
                today_w,
                today_h,
                px(10.0),
                subtle_fill(g.light),
                None,
            )?;
            let tl = gfx.text_brush_sized("Today", g.scale, 10.0, false, g.ink())?;
            add_visual(
                c,
                layers,
                &tl.brush.cast()?,
                today_x + (today_w - tl.width) / 2.0,
                today_y + (today_h - tl.height) / 2.0,
                tl.width,
                tl.height,
            )?;
            self.island_hits.push(g.hit(
                today_x,
                today_y,
                today_w,
                today_h,
                IslandAction::Status(StatusCmd::CalendarReset),
            ));
        }
        for (nx, sym, delta) in [(prev_x, '\u{E76B}', -1i8), (next_x, '\u{E76C}', 1i8)] {
            let ic = gfx.glyph_brush(&[(sym, 0.72)], g.scale * 0.65, g.ink())?;
            add_visual(
                c,
                layers,
                &ic.brush.cast()?,
                nx + (nav_side - ic.width) / 2.0,
                cal_y + px(8.0) + (nav_side - ic.height) / 2.0,
                ic.width,
                ic.height,
            )?
            .SetOpacity(0.7)?;
            self.island_hits.push(g.hit(
                nx,
                cal_y + px(8.0),
                nav_side,
                nav_side,
                IslandAction::Status(StatusCmd::CalendarShift(delta)),
            ));
        }

        let cell_w = (inner_w - px(16.0)) / 7.0;
        let grid_x = pad + px(8.0);
        let wd_y = cal_y + px(35.0);
        for (i, wd) in ["S", "M", "T", "W", "T", "F", "S"].into_iter().enumerate() {
            let lb = gfx.text_brush_sized(wd, g.scale, 10.0, true, g.ink())?;
            add_visual(
                c,
                layers,
                &lb.brush.cast()?,
                grid_x + (i as f32) * cell_w + (cell_w - lb.width) / 2.0,
                wd_y,
                lb.width,
                lb.height,
            )?
            .SetOpacity(0.5)?;
        }
        let is_current_month = year == today.year() && month == today.month();
        let row_h = px(22.0);
        for day in 1..=days {
            let slot = leading + day - 1;
            let col = slot % 7;
            let row = slot / 7;
            if row >= 6 {
                break;
            }
            let cx = grid_x + (col as f32) * cell_w;
            let cy = cal_y + px(54.0) + (row as f32) * row_h;
            let is_today = is_current_month && day == today.day();
            if is_today {
                let d = px(20.0);
                add_rounded_box(
                    c,
                    layers,
                    cx + (cell_w - d) / 2.0,
                    cy + (row_h - d) / 2.0,
                    d,
                    d,
                    d / 2.0,
                    rgba(255, 69, 58, 255),
                    None,
                )?;
            }
            let db = gfx.text_brush_sized(
                &day.to_string(),
                g.scale,
                11.0,
                is_today,
                if is_today { Ink::Light } else { g.ink() },
            )?;
            add_visual(
                c,
                layers,
                &db.brush.cast()?,
                cx + (cell_w - db.width) / 2.0,
                cy + (row_h - db.height) / 2.0,
                db.width,
                db.height,
            )?
            .SetOpacity(if is_today { 1.0 } else { 0.86 })?;
        }

        // Notifications list.
        let mut y = cal_y + cal_h + px(10.0);
        if !data.notifications_loaded {
            add_panel_text(
                gfx,
                layers,
                "Loading notifications…",
                pad,
                y + px(14.0),
                g.scale,
                12.0,
                false,
                g.ink(),
                0.55,
            )?;
        } else if data.notifications.access != AccessState::Allowed {
            add_rounded_box(
                c,
                layers,
                pad,
                y,
                inner_w,
                px(76.0),
                px(12.0),
                card_fill(g.light),
                Some(card_border(g.light)),
            )?;
            add_panel_text(
                gfx,
                layers,
                "Notification access needed",
                pad + px(12.0),
                y + px(10.0),
                g.scale,
                12.0,
                true,
                g.ink(),
                0.92,
            )?;
            let msg = if data.notifications.access == AccessState::Denied {
                "Enable access in Windows Privacy settings."
            } else {
                "Allow Muelle to show & dismiss Windows toasts."
            };
            let mb =
                gfx.text_brush_fitted(msg, g.scale, 10.5, false, g.ink(), inner_w - px(24.0))?;
            add_visual(
                c,
                layers,
                &mb.brush.cast()?,
                pad + px(12.0),
                y + px(28.0),
                mb.width,
                mb.height,
            )?
            .SetOpacity(0.65)?;
            let btn_w = px(106.0);
            let btn_h = px(24.0);
            let cmd = if data.notifications.access == AccessState::Denied {
                StatusCmd::OpenSettings("ms-settings:privacy-notifications")
            } else {
                StatusCmd::RequestNotificationAccess
            };
            add_rounded_box(
                c,
                layers,
                pad + px(12.0),
                y + px(46.0),
                btn_w,
                btn_h,
                px(12.0),
                accent_blue(g.light),
                None,
            )?;
            let bl = gfx.text_brush_sized("Allow Access", g.scale, 10.5, true, Ink::Light)?;
            add_visual(
                c,
                layers,
                &bl.brush.cast()?,
                pad + px(12.0) + (btn_w - bl.width) / 2.0,
                y + px(46.0) + (btn_h - bl.height) / 2.0,
                bl.width,
                bl.height,
            )?;
            self.island_hits.push(g.hit(
                pad + px(12.0),
                y + px(46.0),
                btn_w,
                btn_h,
                IslandAction::Status(cmd),
            ));
        } else if data.notifications.items.is_empty() {
            add_rounded_box(
                c,
                layers,
                pad,
                y,
                inner_w,
                px(48.0),
                px(12.0),
                card_fill(g.light),
                None,
            )?;
            let empty = gfx.text_brush_sized("No Notifications", g.scale, 12.0, false, g.ink())?;
            add_visual(
                c,
                layers,
                &empty.brush.cast()?,
                pad + (inner_w - empty.width) / 2.0,
                y + (px(48.0) - empty.height) / 2.0,
                empty.width,
                empty.height,
            )?
            .SetOpacity(0.55)?;
        } else {
            let max_scroll = data.notifications.items.len().saturating_sub(4);
            self.status_scroll = self.status_scroll.min(max_scroll);
            for item in data
                .notifications
                .items
                .iter()
                .skip(self.status_scroll)
                .take(4)
            {
                let rh = px(NOTIF_ROW_H);
                add_rounded_box(
                    c,
                    layers,
                    pad,
                    y,
                    inner_w,
                    rh,
                    px(12.0),
                    card_fill(g.light),
                    Some(card_border(g.light)),
                )?;
                let top_max = (inner_w - px(88.0)).max(px(40.0));
                let app_b =
                    gfx.text_brush_fitted(&item.app_name, g.scale, 10.0, true, g.ink(), top_max)?;
                add_visual(
                    c,
                    layers,
                    &app_b.brush.cast()?,
                    pad + px(12.0),
                    y + px(7.0),
                    app_b.width,
                    app_b.height,
                )?
                .SetOpacity(0.62)?;
                let ago = relative_time(item.timestamp);
                if !ago.is_empty() {
                    add_panel_text_right(
                        gfx,
                        layers,
                        &ago,
                        pad + inner_w - px(30.0),
                        y + px(7.0),
                        g.scale,
                        10.0,
                        false,
                        g.ink(),
                        0.5,
                    )?;
                }
                let t = gfx.text_brush_fitted(
                    &item.title,
                    g.scale,
                    12.0,
                    true,
                    g.ink(),
                    inner_w - px(36.0),
                )?;
                add_visual(
                    c,
                    layers,
                    &t.brush.cast()?,
                    pad + px(12.0),
                    y + px(22.0),
                    t.width,
                    t.height,
                )?;
                if !item.body.is_empty() {
                    let b = gfx.text_brush_fitted(
                        &item.body,
                        g.scale,
                        11.0,
                        false,
                        g.ink(),
                        inner_w - px(24.0),
                    )?;
                    add_visual(
                        c,
                        layers,
                        &b.brush.cast()?,
                        pad + px(12.0),
                        y + px(40.0),
                        b.width,
                        b.height,
                    )?
                    .SetOpacity(0.72)?;
                }
                let x_side = px(20.0);
                let x_pos = pad + inner_w - px(6.0) - x_side;
                let xg = gfx.glyph_brush(&[('\u{E711}', 0.72)], g.scale * 0.6, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &xg.brush.cast()?,
                    x_pos + (x_side - xg.width) / 2.0,
                    y + px(4.0) + (x_side - xg.height) / 2.0,
                    xg.width,
                    xg.height,
                )?
                .SetOpacity(0.5)?;
                self.island_hits.push(g.hit(
                    x_pos,
                    y + px(4.0),
                    x_side,
                    x_side,
                    IslandAction::Status(StatusCmd::DismissNotification(item.id)),
                ));
                y += rh + px(6.0);
            }
        }

        draw_footer_button(
            gfx,
            layers,
            g,
            height - px(38.0),
            "Notification Settings…",
            "ms-settings:notifications",
            &mut self.island_hits,
        )?;
        Ok(())
    }

    fn draw_sound_popover(
        &mut self,
        gfx: &Gfx,
        layers: &VisualCollection,
        g: IslandGeometry,
        height: f32,
        look: &Look,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| g.px(v);
        let pad = px(14.0);
        let inner_w = g.width - 2.0 * pad;
        let data = &look.status_popover;
        let blue = accent_blue(g.light);

        let mut title_x = pad;
        if self.status_back_to_cc {
            title_x += draw_back_button(gfx, layers, g, pad, px(11.0), &mut self.island_hits)?;
        }
        add_panel_text(
            gfx,
            layers,
            "Sound",
            title_x,
            px(13.0),
            g.scale,
            13.5,
            true,
            g.ink(),
            0.96,
        )?;

        let mut y = px(46.0);
        let vol_val = look.status.volume.map(|v| v.percent);
        let muted = look.status.volume.is_some_and(|v| v.muted);
        let snd_glyph = if muted {
            glyph::MUTE
        } else {
            glyph::VOLUME[usize::from(look.status.volume.map_or(2, |v| v.level.min(3)))]
        };
        self.draw_cc_slider_card(
            gfx,
            layers,
            g,
            pad,
            y,
            inner_w,
            px(58.0),
            "Volume",
            snd_glyph,
            vol_val,
            CcSliderKind::Volume,
            false,
        )?;
        y += px(68.0);

        // Only show Output / Input lists when multiple devices are detected,
        // keeping single-device PCs clutter-free for upstream users too.
        for (title, devices, icon, is_output) in [
            ("Output", &data.outputs, '\u{E7F5}', true),
            ("Input", &data.inputs, glyph::MICROPHONE, false),
        ] {
            if devices.len() <= 1 {
                continue;
            }
            add_panel_text(
                gfx,
                layers,
                title,
                pad,
                y,
                g.scale,
                11.0,
                true,
                g.ink(),
                0.56,
            )?;
            y += px(20.0);
            for (idx, dev) in devices.iter().take(MAX_VISIBLE_ROWS).enumerate() {
                let rh = px(32.0);
                if dev.default {
                    add_rounded_box(
                        c,
                        layers,
                        pad,
                        y,
                        inner_w,
                        rh,
                        px(9.0),
                        card_fill(g.light),
                        Some(card_border(g.light)),
                    )?;
                }
                let ic = gfx.glyph_brush(&[(icon, 0.8)], g.scale * 0.72, g.ink())?;
                add_visual(
                    c,
                    layers,
                    &ic.brush.cast()?,
                    pad + px(10.0),
                    y + (rh - ic.height) / 2.0,
                    ic.width,
                    ic.height,
                )?
                .SetOpacity(if dev.default { 0.96 } else { 0.62 })?;
                let t = gfx.text_brush_fitted(
                    &dev.name,
                    g.scale,
                    11.5,
                    dev.default,
                    g.ink(),
                    inner_w - px(62.0),
                )?;
                add_visual(
                    c,
                    layers,
                    &t.brush.cast()?,
                    pad + px(32.0),
                    y + (rh - t.height) / 2.0,
                    t.width,
                    t.height,
                )?;
                if dev.default {
                    let chk = gfx.glyph_brush(&[('\u{E73E}', 0.85)], g.scale * 0.7, Ink::Light)?;
                    add_rounded_box(
                        c,
                        layers,
                        pad + inner_w - px(26.0),
                        y + px(7.0),
                        px(18.0),
                        px(18.0),
                        px(9.0),
                        blue,
                        None,
                    )?;
                    add_visual(
                        c,
                        layers,
                        &chk.brush.cast()?,
                        pad + inner_w - px(26.0) + (px(18.0) - chk.width) / 2.0,
                        y + px(7.0) + (px(18.0) - chk.height) / 2.0,
                        chk.width,
                        chk.height,
                    )?;
                }
                let cmd = if is_output {
                    StatusCmd::SetOutputDevice(idx)
                } else {
                    StatusCmd::SetInputDevice(idx)
                };
                self.island_hits
                    .push(g.hit(pad, y, inner_w, rh, IslandAction::Status(cmd)));
                y += px(34.0);
            }
            y += px(10.0);
        }

        if let Some(hint) = &data.status_hint {
            let hb = gfx.text_brush_fitted(hint, g.scale, 10.5, false, g.ink(), inner_w)?;
            add_visual(
                c,
                layers,
                &hb.brush.cast()?,
                pad,
                height - px(62.0),
                hb.width,
                hb.height,
            )?
            .SetOpacity(0.75)?;
        }
        draw_footer_button(
            gfx,
            layers,
            g,
            height - px(40.0),
            "Sound Settings…",
            "ms-settings:sound",
            &mut self.island_hits,
        )?;
        Ok(())
    }

    /* ------------------------------------------------- Sliders & Scrolling */

    pub fn press_cc_slider(&mut self, gfx: &Gfx, x: f32, y: f32) -> Result<bool> {
        let Some((kind, span)) = self.island_hits.iter().find_map(|hit| match hit.action {
            IslandAction::CcSlider(kind, span) if hit.at(x, y) => Some((kind, span)),
            _ => None,
        }) else {
            return Ok(false);
        };
        self.cc_slider_drag = Some((kind, span));
        // SAFETY: Capture only while dragging the Control Center slider.
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        self.update_cc_slider(gfx, kind, span, x)?;
        Ok(true)
    }

    pub(super) fn drag_cc_slider(&mut self, gfx: &Gfx, x: f32) -> Result<bool> {
        let Some((kind, span)) = self.cc_slider_drag else {
            return Ok(false);
        };
        self.update_cc_slider(gfx, kind, span, x)?;
        Ok(true)
    }

    fn update_cc_slider(
        &mut self,
        gfx: &Gfx,
        kind: CcSliderKind,
        span: VolumeTrack,
        x: f32,
    ) -> Result<()> {
        let pct = super::controls::volume_percent(span, x, 0.0);
        if let Some(ctrl) = self.cc_sliders.iter_mut().find(|c| c.kind == kind) {
            let _ = ctrl.paint(gfx, pct);
        }
        match kind {
            CcSliderKind::Volume => {
                if let Some(audio) = &mut self.audio {
                    let _ = audio.set_percent(pct);
                }
            }
            CcSliderKind::Brightness => {
                self.pending_brightness = Some(pct);
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(self.hwnd),
                        super::STATUS_SLIDER_TIMER,
                        40,
                        None,
                    );
                }
            }
        }
        Ok(())
    }

    pub fn flush_cc_brightness(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                Some(self.hwnd),
                super::STATUS_SLIDER_TIMER,
            );
        }
        if let Some(pct) = self.pending_brightness.take() {
            self.status_worker.set_brightness(pct);
        }
    }

    pub fn release_cc_slider(&mut self, gfx: &Gfx, x: Option<f32>) -> bool {
        let Some((kind, span)) = self.cc_slider_drag.take() else {
            return false;
        };
        if let Some(x) = x {
            let _ = self.update_cc_slider(gfx, kind, span, x);
        }
        unsafe {
            if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == self.hwnd {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
        }
        if kind == CcSliderKind::Brightness {
            self.flush_cc_brightness();
        }
        true
    }

    pub(super) fn scroll_status_popover_at(
        &mut self,
        gfx: &Gfx,
        x: f32,
        y: f32,
        delta: i16,
    ) -> Result<bool> {
        let Some(kind) = self.panel.and_then(PopoverKind::from_island) else {
            return Ok(false);
        };
        let bar = (self.bounds.bottom - self.bounds.top) as f32;
        if y < bar || x < self.panel_span.left || x >= self.panel_span.right {
            return Ok(false);
        }
        let step = if delta > 0 { -1isize } else { 1isize };
        let next = (self.status_scroll as isize + step).max(0) as usize;
        if matches!(
            kind,
            PopoverKind::Wifi | PopoverKind::Bluetooth | PopoverKind::Notifications
        ) && next != self.status_scroll
        {
            self.status_scroll = next;
            self.refresh(gfx)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn status_popover_updated(&mut self, gfx: &Gfx) -> Result<()> {
        if let Some((ssid, auth)) = self.status_worker.take_pending_wifi_password() {
            self.wifi_password_target = Some((ssid, auth));
            self.wifi_password.clear();
            self.wifi_password_error = None;
            self.focus_wifi_password();
        }
        if self.panel.and_then(PopoverKind::from_island).is_some()
            || self.panel == Some(Island::Volume)
        {
            self.refresh(gfx)?;
        }
        Ok(())
    }

    pub(super) fn cancel_wifi_password(&mut self, gfx: &Gfx) -> Result<()> {
        self.wifi_password_target = None;
        self.wifi_password.clear();
        self.wifi_password_error = None;
        self.status_worker.set_status_hint(None);
        self.keyboard = None;
        self.refresh(gfx)
    }

    pub(super) fn submit_wifi_password(&mut self, gfx: &Gfx) -> Result<()> {
        let Some((ssid, auth)) = self.wifi_password_target.clone() else {
            return Ok(());
        };
        let password = self.wifi_password.text();
        if auth != WifiAuth::Open && password.len() < 8 {
            self.wifi_password_error = Some("Password must be at least 8 characters".into());
            return self.refresh(gfx);
        }
        self.wifi_password_target = None;
        self.wifi_password.clear();
        self.wifi_password_error = None;
        self.keyboard = None;
        self.status_worker
            .set_status_hint(Some(format!("Connecting to \"{ssid}\"…")));
        self.status_worker
            .connect_wifi_with_password(ssid, password, auth);
        self.refresh(gfx)
    }

    pub(super) fn open_status_popover(
        &mut self,
        gfx: &Gfx,
        island: Island,
        from_cc: bool,
    ) -> Result<()> {
        muelle_shell::launcher::dismiss_open_panel();
        self.status_back_to_cc = from_cc;
        self.status_scroll = 0;
        if island == Island::Notifications {
            self.status_worker.reset_calendar();
        }
        if let Some(kind) = PopoverKind::from_island(island) {
            self.status_worker.refresh_for(kind);
        }
        self.open_icon_panel(gfx, island)
    }

    pub(super) fn handle_status_cmd(&mut self, gfx: &Gfx, cmd: StatusCmd) -> Result<()> {
        match cmd {
            StatusCmd::OpenSub(target) => return self.open_status_popover(gfx, target, true),
            StatusCmd::BackToControlCenter => {
                self.status_anchor_action = Some(Action::QuickSettings);
                return self.open_status_popover(gfx, Island::ControlCenter, false);
            }
            StatusCmd::ToggleWifi => {
                let on = !self.status_worker.snapshot().wifi.enabled;
                self.status_worker.set_wifi(on);
            }
            StatusCmd::ScanWifi => self.status_worker.scan_wifi(),
            StatusCmd::ConnectWifi(idx) => {
                if let Some(net) = self
                    .status_worker
                    .snapshot()
                    .wifi
                    .networks
                    .get(idx)
                    .cloned()
                {
                    if net.profile.is_some() {
                        self.wifi_password_target = None;
                        self.wifi_password.clear();
                        self.wifi_password_error = None;
                        self.keyboard = None;
                        self.status_worker.connect_wifi(net.ssid);
                    } else if !net.secured || net.auth == WifiAuth::Open {
                        self.wifi_password_target = None;
                        self.wifi_password.clear();
                        self.wifi_password_error = None;
                        self.keyboard = None;
                        self.status_worker
                            .set_status_hint(Some(format!("Connecting to \"{}\"…", net.ssid)));
                        self.status_worker.connect_open_wifi(net.ssid);
                        self.refresh(gfx)?;
                    } else if net.auth == WifiAuth::Unsupported {
                        self.status_worker.set_status_hint(Some(
                            "Enterprise Wi-Fi requires Windows Settings".into(),
                        ));
                        self.refresh(gfx)?;
                    } else {
                        self.wifi_password_target = Some((net.ssid, net.auth));
                        self.wifi_password.clear();
                        self.wifi_password_error = None;
                        self.status_worker.set_status_hint(None);
                        self.refresh(gfx)?;
                        self.focus_wifi_password();
                    }
                }
            }
            StatusCmd::DisconnectWifi => self.status_worker.disconnect_wifi(),
            StatusCmd::FocusWifiPassword => self.focus_wifi_password(),
            StatusCmd::SubmitWifiPassword => return self.submit_wifi_password(gfx),
            StatusCmd::CancelWifiPassword => return self.cancel_wifi_password(gfx),
            StatusCmd::ToggleBluetooth => {
                let on = !self.status_worker.snapshot().bt.enabled;
                self.status_worker.set_bt(on);
            }
            StatusCmd::RefreshBluetooth => self.status_worker.refresh_bt(),
            StatusCmd::ToggleBtDevice(idx) => {
                if let Some(dev) = self.status_worker.snapshot().bt.devices.get(idx).cloned()
                    && dev.can_toggle_audio
                {
                    let verb = if dev.connected {
                        "Disconnecting"
                    } else {
                        "Connecting"
                    };
                    self.status_worker
                        .set_status_hint(Some(format!("{verb} {}…", dev.name)));
                    self.status_worker.toggle_bt_device(dev.id, !dev.connected);
                    self.refresh(gfx)?;
                }
            }
            StatusCmd::SelectPowerPlan(idx) => {
                if let Some(plan) = self.status_worker.snapshot().power.plans.get(idx) {
                    self.status_worker.set_power_plan(plan.guid);
                }
            }
            StatusCmd::SelectPowerMode(mode) => self.status_worker.set_power_mode(mode),
            StatusCmd::ToggleDnd => {
                let currently_silenced = self.notifications_silenced;
                let _ = quiet::set_toasts_enabled(currently_silenced);
                self.notifications_silenced = !currently_silenced;
                self.refresh(gfx)?;
            }
            StatusCmd::OpenSettings(uri) => {
                self.dismiss_island(gfx)?;
                let _ = muelle_shell::launcher::open(uri);
            }
            StatusCmd::DismissNotification(id) => self.status_worker.dismiss_notification(id),
            StatusCmd::ClearNotifications => self.status_worker.clear_notifications(),
            StatusCmd::RequestNotificationAccess => {
                self.status_worker.request_notification_access()
            }
            StatusCmd::CalendarShift(delta) => {
                self.status_worker.shift_calendar(delta);
                self.refresh(gfx)?;
            }
            StatusCmd::CalendarReset => {
                self.status_worker.reset_calendar();
                self.refresh(gfx)?;
            }
            StatusCmd::ToggleMuteInCc => {
                if let Some(audio) = &mut self.audio {
                    let _ = audio.toggle_mute();
                }
                self.audio_changed(gfx)?;
            }
            StatusCmd::Media(ctrl) => {
                if let Some(media) = &self.media
                    && let Some(track) = self.look.as_ref().and_then(|l| l.track.as_ref())
                {
                    media.send(track, ctrl);
                }
            }
            StatusCmd::OpenSoundMenu => {
                let from_cc = self.panel == Some(Island::ControlCenter);
                if from_cc {
                    self.status_anchor_action = Some(Action::QuickSettings);
                } else {
                    self.status_anchor_action = Some(Action::Sound);
                }
                return self.open_status_popover(gfx, Island::Sound, from_cc);
            }
            StatusCmd::SetOutputDevice(idx) => {
                if let Some(dev) = self.status_worker.snapshot().outputs.get(idx).cloned() {
                    self.status_worker.set_audio_device(dev.id);
                }
            }
            StatusCmd::SetInputDevice(idx) => {
                if let Some(dev) = self.status_worker.snapshot().inputs.get(idx).cloned() {
                    self.status_worker.set_audio_device(dev.id);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_shifts_across_year_boundaries() {
        let Some(jan) = NaiveDate::from_ymd_opt(2027, 1, 2) else {
            panic!("valid fixed date");
        };
        assert_eq!(shifted_year_month(jan, -1), (2026, 12));
        assert_eq!(shifted_year_month(jan, 12), (2028, 1));
        assert_eq!(month_grid(2027, 1).1, 31);
        assert_eq!(month_grid(2024, 2).1, 29);
    }

    #[test]
    fn status_popover_clamps_within_screen_edges() {
        let right = status_popover_span(PopoverKind::ControlCenter, 1900.0, 1920.0, 1.0);
        assert!(right.right <= 1912.0 && right.left >= 8.0);
        let left = status_popover_span(PopoverKind::Wifi, 10.0, 1920.0, 1.0);
        assert!(left.left >= 8.0 && left.right <= 1912.0);
    }

    #[test]
    fn sound_device_switcher_only_counts_multiple_endpoints() {
        let dev = |id: &str| AudioDevice {
            id: id.into(),
            name: id.into(),
            default: false,
        };
        let mut data = StatusPopoverData {
            outputs: vec![dev("spk")],
            inputs: vec![dev("mic")],
            ..Default::default()
        };
        assert!(!data.has_multiple_sound_devices());
        data.outputs.push(dev("hp"));
        assert!(data.has_multiple_sound_devices());
    }
}
