//! What Windows' network API leaves out (issue #513). `NetworkInformation`
//! says nothing when only the Wi-Fi signal changes, and a process that runs
//! for days can keep an old answer from it, above all after sleep. Wi-Fi and
//! the network stack themselves report both, by callbacks: nothing here polls.
//!
//! Both are loaded by name: Windows before 10 2004 has no connectivity hint,
//! and some editions come without Wi-Fi.

use std::{
    ffi::c_void,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, PCSTR, PCWSTR, s, w},
};

use crate::status::notify;

pub(crate) fn system_library(name: PCWSTR) -> Option<HMODULE> {
    // SAFETY: Only from System32; the library stays loaded.
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok() }
}

/// The function `name` of `library`, if it has it.
///
/// # Safety
/// `F` must be the type of a pointer to that function.
pub(crate) unsafe fn function<F>(library: HMODULE, name: PCSTR) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    // SAFETY: Upheld by the caller; both are function pointers.
    unsafe {
        let found = GetProcAddress(library, name)?;
        Some(std::mem::transmute_copy(&found))
    }
}

/// Where a callback posts to: both fit in the pointer Windows hands back, so
/// there is nothing to free while a callback may still run.
fn context(window: isize, message: u32) -> *const c_void {
    // Window handles only use their low 32 bits.
    ((window as u32 as usize) | ((message as usize) << 32)) as *const c_void
}

fn post(context: *const c_void) {
    let packed = context as usize;
    notify((packed as u32) as isize, (packed >> 32) as u32);
}

/* ----------------------------------------------------------- Connectivity */

/// How far the network reaches, as the network stack sees it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    None,
    Local,
    Internet,
}

fn reach_of(level: i32) -> Option<Reach> {
    // NL_NETWORK_CONNECTIVITY_LEVEL_HINT. Unknown (0) and hidden (5) decide
    // nothing.
    match level {
        1 => Some(Reach::None),
        // Behind a sign-in page (4) there is no internet yet.
        2 | 4 => Some(Reach::Local),
        3 => Some(Reach::Internet),
        _ => None,
    }
}

/// NL_NETWORK_CONNECTIVITY_HINT.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Hint {
    level: i32,
    cost: i32,
    flags: [u8; 3],
}

type HintCallback = unsafe extern "system" fn(*const c_void, Hint);

struct HintApi {
    get: unsafe extern "system" fn(*mut Hint) -> u32,
    watch: unsafe extern "system" fn(HintCallback, *const c_void, u8, *mut HANDLE) -> u32,
    cancel: unsafe extern "system" fn(HANDLE) -> u32,
}

fn hint_api() -> Option<&'static HintApi> {
    static API: OnceLock<Option<HintApi>> = OnceLock::new();
    API.get_or_init(|| {
        let library = system_library(w!("iphlpapi.dll"))?;
        // SAFETY: The documented signatures of these functions.
        unsafe {
            Some(HintApi {
                get: function(library, s!("GetNetworkConnectivityHint"))?,
                watch: function(library, s!("NotifyNetworkConnectivityHintChange"))?,
                cancel: function(library, s!("CancelMibChangeNotify2"))?,
            })
        }
    })
    .as_ref()
}

/// `None` where Windows cannot tell.
pub(crate) fn reach() -> Option<Reach> {
    let mut hint = Hint::default();
    // SAFETY: Fills the structure passed.
    let read = unsafe { (hint_api()?.get)(&raw mut hint) };
    (read == 0).then(|| reach_of(hint.level)).flatten()
}

unsafe extern "system" fn on_hint(context: *const c_void, _: Hint) {
    post(context);
}

/// Posts a message whenever the reach of the network changes.
pub(crate) struct ReachWatch(HANDLE);

impl ReachWatch {
    pub(crate) fn new(window: isize, message: u32) -> Option<Self> {
        let mut handle = HANDLE::default();
        // SAFETY: The context is plain data, and the handle is released in
        // `drop`.
        let status =
            unsafe { (hint_api()?.watch)(on_hint, context(window, message), 0, &raw mut handle) };
        (status == 0).then_some(Self(handle))
    }
}

impl Drop for ReachWatch {
    fn drop(&mut self) {
        if let Some(api) = hint_api() {
            // SAFETY: Our own registration, released once, outside a callback.
            unsafe {
                (api.cancel)(self.0);
            }
        }
    }
}

/* ----------------------------------------------------------- Wi-Fi signal */

const SOURCE_CONNECTION: u32 = 0x08; // WLAN_NOTIFICATION_SOURCE_ACM
const SOURCE_SIGNAL: u32 = 0x10; // WLAN_NOTIFICATION_SOURCE_MSM
const CONNECTION_COMPLETE: u32 = 10;
const CONNECTION_LOST: u32 = 21;
const SIGNAL_CONNECTED: u32 = 4;
const SIGNAL_QUALITY: u32 = 8;
const SIGNAL_DISCONNECTED: u32 = 10;
const NO_READING: u8 = u8::MAX;

/// The bars, 0 to 5, of the last report on this connection.
static BARS: AtomicU8 = AtomicU8::new(NO_READING);

/// The signal Wi-Fi last reported, 0 to 5 bars. `None` until it changes once
/// on this connection, and with nobody watching it.
pub(crate) fn signal_bars() -> Option<u8> {
    Some(BARS.load(Ordering::Relaxed)).filter(|&bars| bars != NO_READING)
}

fn bars_of(quality: u32) -> u8 {
    quality.min(100).div_ceil(20) as u8
}

/// WLAN_NOTIFICATION_DATA.
#[repr(C)]
struct WlanNotification {
    source: u32,
    code: u32,
    interface: GUID,
    size: u32,
    data: *const c_void,
}

type WlanCallback = unsafe extern "system" fn(*const WlanNotification, *const c_void);

struct WlanApi {
    open: unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32,
    register: unsafe extern "system" fn(
        HANDLE,
        u32,
        i32,
        WlanCallback,
        *const c_void,
        *const c_void,
        *mut u32,
    ) -> u32,
    close: unsafe extern "system" fn(HANDLE, *const c_void) -> u32,
}

fn wlan_api() -> Option<&'static WlanApi> {
    static API: OnceLock<Option<WlanApi>> = OnceLock::new();
    API.get_or_init(|| {
        let library = system_library(w!("wlanapi.dll"))?;
        // SAFETY: The documented signatures of these functions.
        unsafe {
            Some(WlanApi {
                open: function(library, s!("WlanOpenHandle"))?,
                register: function(library, s!("WlanRegisterNotification"))?,
                close: function(library, s!("WlanCloseHandle"))?,
            })
        }
    })
    .as_ref()
}

unsafe extern "system" fn on_wlan(data: *const WlanNotification, context: *const c_void) {
    // SAFETY: Windows passes a valid notification for the time of the call.
    let Some(data) = (unsafe { data.as_ref() }) else {
        return;
    };
    if data.source == SOURCE_SIGNAL {
        match data.code {
            SIGNAL_QUALITY if data.size as usize >= size_of::<u32>() && !data.data.is_null() => {
                // SAFETY: This notification carries the quality, from 0 to 100.
                let bars = bars_of(unsafe { data.data.cast::<u32>().read_unaligned() });
                // It comes every few seconds: only a change of bars is worth
                // waking the interface.
                BARS.store(bars, Ordering::Relaxed);
                if !changed_for(context, bars) {
                    return;
                }
            }
            // Another network, or none: what was known is no longer true.
            SIGNAL_CONNECTED | SIGNAL_DISCONNECTED => {
                BARS.store(NO_READING, Ordering::Relaxed);
                changed_for(context, NO_READING);
            }
            _ => return,
        }
    } else if data.source != SOURCE_CONNECTION
        || !matches!(data.code, CONNECTION_COMPLETE | CONNECTION_LOST)
    {
        // The same source also reports every scan for networks.
        return;
    }
    post(context);
}

/// Whether the window of `context` has not been told about `bars` yet: the
/// menu bar and the dock's card watch on their own.
fn changed_for(context: *const c_void, bars: u8) -> bool {
    use std::sync::{Mutex, PoisonError};
    static TOLD: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let key = context as usize;
    match told.iter_mut().find(|(window, _)| *window == key) {
        Some((_, last)) => std::mem::replace(last, bars) != bars,
        None => {
            told.push((key, bars));
            true
        }
    }
}

/// Posts a message when the Wi-Fi signal gains or loses a bar, or Wi-Fi
/// connects, disconnects or is turned off.
pub struct SignalWatch(HANDLE);

impl SignalWatch {
    /// `None` without Wi-Fi.
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        let api = wlan_api()?;
        let (mut version, mut handle) = (0, HANDLE::default());
        // SAFETY: Valid outputs; the handle is closed in `drop`.
        let opened = unsafe { (api.open)(2, std::ptr::null(), &raw mut version, &raw mut handle) };
        if opened != 0 {
            return None;
        }
        let watch = Self(handle);
        // SAFETY: The context is plain data, valid for as long as needed.
        let registered = unsafe {
            (api.register)(
                handle,
                SOURCE_CONNECTION | SOURCE_SIGNAL,
                1,
                on_wlan,
                context(window, message),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        (registered == 0).then_some(watch)
    }
}

impl Drop for SignalWatch {
    fn drop(&mut self) {
        if let Some(api) = wlan_api() {
            // SAFETY: Our own handle, closed once; it ends its notifications.
            unsafe {
                (api.close)(self.0, std::ptr::null());
            }
        }
        // Nobody keeps it up to date from here on.
        BARS.store(NO_READING, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signal_is_told_in_bars_and_only_when_they_change() {
        assert_eq!(
            [0, 1, 20, 21, 55, 100, 400].map(bars_of),
            [0, 1, 1, 2, 3, 5, 5]
        );
        let (bar, card) = (context(0x77, 1), context(0x77, 2));
        assert!(changed_for(bar, 3) && !changed_for(bar, 3) && changed_for(bar, 2));
        assert!(changed_for(card, 2));
    }

    #[test]
    fn only_a_clear_answer_about_the_reach_counts() {
        assert_eq!(reach_of(1), Some(Reach::None));
        assert_eq!(reach_of(3), Some(Reach::Internet));
        assert_eq!(reach_of(4), Some(Reach::Local));
        assert_eq!([0, 5, 9].map(reach_of), [None; 3]);
    }

    #[test]
    fn this_windows_answers_and_lets_go_of_its_watches() {
        // Windows 10 2004 and later; earlier ones have no hint at all.
        if hint_api().is_some() {
            let mut hint = Hint::default();
            // SAFETY: Fills the structure passed.
            let read = hint_api().map(|api| unsafe { (api.get)(&raw mut hint) });
            assert_eq!(read, Some(0));
            assert!((0..=5).contains(&hint.level));
            drop(ReachWatch::new(0, 0));
        }
        drop(SignalWatch::new(0, 0));
        assert_eq!(signal_bars(), None);
    }
}
