//! Which apps are using the camera and the microphones right now.
//!
//! Windows used to write it all down in the registry (`ConsentStore`), but on
//! Windows 11 25H2 that record can stop for good while the devices keep being
//! used. The camera and audio services say it themselves, by callbacks:
//! nothing here polls, and no device is ever opened.

use std::{
    ffi::c_void,
    sync::{
        Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
};

use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Media::{
            Audio::{
                AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive,
                AudioSessionStateExpired, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
                IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents,
                IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification,
                IAudioSessionNotification_Impl, IMMDevice, IMMDeviceEnumerator,
                IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eCapture,
            },
            MediaFoundation::{
                IMFSensorActivitiesReport, IMFSensorActivitiesReportCallback,
                IMFSensorActivitiesReportCallback_Impl, IMFSensorActivityMonitor, MF_VERSION,
                MFSTARTUP_LITE,
            },
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
    },
    core::{BOOL, Error, GUID, HRESULT, Interface, PCWSTR, Ref, Result, implement, s, w},
};

use crate::{
    log,
    network::{function, system_library},
    status::notify,
};

/// Which sensitive devices some app is using right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Privacy {
    pub microphone: bool,
    pub camera: bool,
}

// Location is left out on purpose: Widgets keeps it "in use" all the time
// for the weather, and Windows shows no icon for that.

/// What the last [`Watch`] to hear a change wrote down.
static IN_USE: Mutex<Privacy> = Mutex::new(Privacy {
    microphone: false,
    camera: false,
});

/// The devices in use, as a live [`Watch`] last heard.
#[must_use]
pub fn privacy() -> Privacy {
    *IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Event {
    /// Whether an app streams from any camera.
    Camera(bool),
    /// A program started or stopped recording.
    Recording,
    /// Microphones or the programs holding them came or went.
    Microphones,
    Stop,
}

/// Posts a message to a window when an app starts or stops using the camera or
/// a microphone.
pub struct Watch {
    events: Sender<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        let (events, received) = channel();
        let sender = events.clone();
        let thread = std::thread::Builder::new()
            .name("muelle-capture".into())
            .spawn(move || follow(&sender, &received, || notify(window, message)))
            .ok()?;
        Some(Self {
            events,
            thread: Some(thread),
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The watch's thread: audio sessions only report to a multithreaded
/// apartment, and asking other programs about theirs may be slow.
fn follow(events: &Sender<Event>, received: &Receiver<Event>, changed: impl Fn()) {
    // SAFETY: Undone below, once everything created in between is gone.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        log::line(&format!("cámara y micrófono: {error}"));
        return;
    }
    let media = MediaFoundation::start();
    let camera = media
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|media| CameraMonitor::new(media, events.clone()))
        .inspect_err(|error| log::line(&format!("uso de la cámara: {error}")));
    let microphones = Microphones::new(events.clone())
        .inspect_err(|error| log::line(&format!("uso del micrófono: {error}")));
    listen(received, microphones.ok(), changed);
    drop(camera);
    drop(media);
    // SAFETY: Matches the call above, on the same thread.
    unsafe { CoUninitialize() };
}

fn listen(received: &Receiver<Event>, mut microphones: Option<Microphones>, changed: impl Fn()) {
    let mut camera = false;
    let mut shown = None;
    if let Some(microphones) = &mut microphones {
        microphones.refresh();
    }
    loop {
        let now = Privacy {
            microphone: microphones.as_ref().is_some_and(Microphones::recording),
            camera,
        };
        if shown != Some(now) {
            shown = Some(now);
            *IN_USE.lock().unwrap_or_else(PoisonError::into_inner) = now;
            changed();
        }
        let Ok(first) = received.recv() else { return };
        let mut stale = false;
        for event in std::iter::once(first).chain(received.try_iter()) {
            match event {
                Event::Camera(on) => camera = on,
                Event::Recording => {}
                Event::Microphones => stale = true,
                Event::Stop => return,
            }
        }
        if stale && let Some(microphones) = &mut microphones {
            microphones.refresh();
        }
    }
}

/* ---------------------------------------------------------------- Camera */

// Media Foundation's functions, loaded by name: the N editions of Windows come
// without it, and Muelle has to start there too.
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type CreateMonitor = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;

/// Media Foundation, started while this lives.
struct MediaFoundation(Shutdown);

impl MediaFoundation {
    fn start() -> Result<Self> {
        // SAFETY: The signatures are the documented ones.
        unsafe {
            let library = system_library(w!("mfplat.dll")).ok_or_else(Error::from_thread)?;
            let startup: Startup =
                function(library, s!("MFStartup")).ok_or_else(Error::from_thread)?;
            let shutdown = function(library, s!("MFShutdown")).ok_or_else(Error::from_thread)?;
            startup(MF_VERSION, MFSTARTUP_LITE).ok()?;
            Ok(Self(shutdown))
        }
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: Matches the successful start.
        unsafe {
            let _ = (self.0)();
        }
    }
}

struct CameraMonitor {
    monitor: IMFSensorActivityMonitor,
    _callback: IMFSensorActivitiesReportCallback,
}

impl CameraMonitor {
    /// Windows sends a first report at once. Media Foundation must outlive the
    /// monitor.
    fn new(_started: &MediaFoundation, events: Sender<Event>) -> Result<Self> {
        let callback: IMFSensorActivitiesReportCallback = CameraReport(events).into();
        // SAFETY: The signature is the documented one, and a successful call
        // hands over one reference to the monitor.
        unsafe {
            let create: CreateMonitor = system_library(w!("mfsensorgroup.dll"))
                .and_then(|library| function(library, s!("MFCreateSensorActivityMonitor")))
                .ok_or_else(Error::from_thread)?;
            let mut monitor = std::ptr::null_mut();
            create(callback.as_raw(), &mut monitor).ok()?;
            let monitor = IMFSensorActivityMonitor::from_raw(monitor);
            monitor.Start()?;
            Ok(Self {
                monitor,
                _callback: callback,
            })
        }
    }
}

impl Drop for CameraMonitor {
    fn drop(&mut self) {
        // SAFETY: The monitor started in `new`.
        unsafe {
            let _ = self.monitor.Stop();
        }
    }
}

#[implement(IMFSensorActivitiesReportCallback)]
struct CameraReport(Sender<Event>);

impl IMFSensorActivitiesReportCallback_Impl for CameraReport_Impl {
    /// Every report lists all the cameras some app holds, streaming or not;
    /// none once the last app lets go.
    fn OnActivitiesReport(&self, report: Ref<IMFSensorActivitiesReport>) -> Result<()> {
        let report = report.ok()?;
        let mut on = false;
        // SAFETY: Queries on a report alive for the call.
        unsafe {
            for index in 0..report.GetCount()? {
                let camera = report.GetActivityReport(index)?;
                for index in 0..camera.GetProcessCount()? {
                    on |= camera
                        .GetProcessActivity(index)?
                        .GetStreamingState()?
                        .as_bool();
                }
            }
        }
        let _ = self.0.send(Event::Camera(on));
        Ok(())
    }
}

/* ----------------------------------------------------------- Microphones */

struct Microphones {
    enumerator: IMMDeviceEnumerator,
    devices: IMMNotificationClient,
    followed: Vec<Microphone>,
    events: Sender<Event>,
}

impl Microphones {
    fn new(events: Sender<Event>) -> Result<Self> {
        let devices: IMMNotificationClient = DevicesChanged(events.clone()).into();
        // SAFETY: COM is initialized on this thread; unregistered in `Drop`.
        let enumerator: IMMDeviceEnumerator = unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            enumerator.RegisterEndpointNotificationCallback(&devices)?;
            enumerator
        };
        Ok(Self {
            enumerator,
            devices,
            followed: Vec::new(),
            events,
        })
    }

    fn connected(&self) -> Result<Vec<Microphone>> {
        // SAFETY: Plain queries on live COM objects.
        unsafe {
            let devices = self
                .enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            Ok((0..devices.GetCount()?)
                .filter_map(|index| {
                    Microphone::follow(&devices.Item(index).ok()?, &self.events).ok()
                })
                .collect())
        }
    }

    fn refresh(&mut self) {
        // The new registrations come first, so nothing starts unheard.
        self.followed = self.connected().unwrap_or_default();
    }

    fn recording(&self) -> bool {
        self.followed
            .iter()
            .flat_map(|microphone| &microphone.sessions)
            .any(Session::recording)
    }
}

impl Drop for Microphones {
    fn drop(&mut self) {
        // SAFETY: Registered in `new`.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.devices);
        }
    }
}

/// A microphone and the programs that hold it, recording or not.
struct Microphone {
    manager: IAudioSessionManager2,
    opened: IAudioSessionNotification,
    sessions: Vec<Session>,
}

impl Microphone {
    fn follow(device: &IMMDevice, events: &Sender<Event>) -> Result<Self> {
        let opened: IAudioSessionNotification = SessionOpened(events.clone()).into();
        // SAFETY: Live COM objects; unregistered in `Drop`.
        unsafe {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            manager.RegisterSessionNotification(&opened)?;
            let mut microphone = Self {
                manager,
                opened,
                sessions: Vec::new(),
            };
            // Windows only reports new sessions after this first listing.
            let sessions = microphone.manager.GetSessionEnumerator()?;
            microphone.sessions = (0..sessions.GetCount()?)
                .filter_map(|index| Session::follow(sessions.GetSession(index).ok()?, events))
                .collect();
            Ok(microphone)
        }
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        // SAFETY: Registered in `follow`.
        unsafe {
            let _ = self.manager.UnregisterSessionNotification(&self.opened);
        }
    }
}

struct Session {
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
}

impl Session {
    fn follow(control: IAudioSessionControl, sender: &Sender<Event>) -> Option<Self> {
        let events: IAudioSessionEvents = SessionChanged(sender.clone()).into();
        // SAFETY: Live COM objects; unregistered in `Drop`.
        unsafe {
            let process = control
                .cast::<IAudioSessionControl2>()
                .and_then(|control| control.GetProcessId())
                .ok()?;
            // Zero is Windows' own sounds.
            if process == 0 || control.GetState().ok()? == AudioSessionStateExpired {
                return None;
            }
            control.RegisterAudioSessionNotification(&events).ok()?;
            Some(Self { control, events })
        }
    }

    fn recording(&self) -> bool {
        // SAFETY: A query on a live COM object.
        unsafe { self.control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: Registered in `follow`.
        unsafe {
            let _ = self
                .control
                .UnregisterAudioSessionNotification(&self.events);
        }
    }
}

// Windows forbids releasing audio objects inside their own callbacks, so these
// only tell the watch's thread.

#[implement(IAudioSessionNotification)]
struct SessionOpened(Sender<Event>);

impl IAudioSessionNotification_Impl for SessionOpened_Impl {
    fn OnSessionCreated(&self, _session: Ref<IAudioSessionControl>) -> Result<()> {
        let _ = self.0.send(Event::Microphones);
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct SessionChanged(Sender<Event>);

impl IAudioSessionEvents_Impl for SessionChanged_Impl {
    fn OnDisplayNameChanged(&self, _name: &PCWSTR, _context: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _path: &PCWSTR, _context: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(
        &self,
        _volume: f32,
        _muted: BOOL,
        _context: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(
        &self,
        _count: u32,
        _volumes: *const f32,
        _changed: u32,
        _context: *const GUID,
    ) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _group: *const GUID, _context: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        let _ = self.0.send(if state == AudioSessionStateExpired {
            Event::Microphones
        } else {
            Event::Recording
        });
        Ok(())
    }

    fn OnSessionDisconnected(&self, _reason: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.0.send(Event::Microphones);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DevicesChanged(Sender<Event>);

impl IMMNotificationClient_Impl for DevicesChanged_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        let _ = self.0.send(Event::Microphones);
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Event::Microphones);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Event::Microphones);
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
