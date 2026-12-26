//! Best-effort icon frames for the promoted Stretchly and OneDrive buttons.
//! Explorer's Windows 8+ ITrayNotify interface is undocumented. Use only its
//! cookie-based subscription, never change a preference or replace the shell.
//! ABI reference: Chromium, chrome/browser/ui/views/status_icons/
//! status_tray_state_changer_win.h. The regular UIA/registry path owns the
//! roster, fallback pictures, names, click targets and ordering.

use super::{Command, IconImage, Snapshot, is_visible};
use std::{
    collections::HashMap,
    ffi::c_void,
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance},
        UI::{
            Shell::{NIM_ADD, NIM_DELETE, NIM_MODIFY},
            WindowsAndMessaging::{CopyIcon, DestroyIcon, FindWindowW, HICON},
        },
    },
    core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PWSTR, implement, interface, w},
};

const TRAY: GUID = GUID::from_u128(0x25dead04_1eac_4911_9e3a_ad0a4ab560fd);

#[repr(C)]
struct NotifyItem {
    executable: PWSTR,
    tip: PWSTR,
    icon: HICON,
    hwnd: HWND,
    preference: u32,
    uid: u32,
    guid: GUID,
}

#[interface("D782CCBA-AFB0-43F1-94DB-FDA3779EACCB")]
unsafe trait NotificationCallback: IUnknown {
    fn notify(&self, event: u32, item: *const NotifyItem) -> HRESULT;
}

#[interface("D133CE13-3537-48BA-93A7-AFCD5D2053B4")]
unsafe trait TrayNotify: IUnknown {
    fn register(&self, callback: *mut c_void, cookie: *mut u32) -> HRESULT;
    fn unregister(&self, cookie: u32) -> HRESULT;
}

/// The same identity that passed Shell_NotifyIconGetRect. In particular,
/// two accounts running in the same OneDrive process remain distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Identity {
    Guid(GUID),
    Window(isize, u32),
}

pub(super) fn supported(executable: Option<&Path>) -> bool {
    // In the desktop test the only additional target is its own executable.
    #[cfg(test)]
    if let Some(path) = executable
        && std::env::current_exe().is_ok_and(|own| super::registry::same_executable(path, &own))
    {
        return true;
    }
    executable
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("Stretchly.exe") || name.eq_ignore_ascii_case("OneDrive.exe")
        })
}

// A private CopyIcon result. Only this copy crosses the thread boundary;
// it is never used after DestroyIcon, including if a newer frame replaces it.
struct OwnedIcon(isize);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: Ownership comes only from a successful CopyIcon.
        unsafe {
            let _ = DestroyIcon(HICON(self.0 as _));
        }
    }
}

type Bindings = Vec<(Identity, u64)>;

struct Inbox {
    bindings: Bindings,
    pending: Mutex<HashMap<u64, Option<OwnedIcon>>>,
    sender: SyncSender<Command>,
}

#[implement(NotificationCallback)]
struct Listener(Arc<Inbox>);

impl NotificationCallback_Impl for Listener_Impl {
    unsafe fn notify(&self, event: u32, item: *const NotifyItem) -> HRESULT {
        // SAFETY: Explorer lends this structure for the duration of Notify.
        // Neither string pointer is read or retained.
        if let Some(item) = unsafe { item.as_ref() } {
            self.0.receive(event, item);
        }
        HRESULT(0)
    }
}

impl Inbox {
    fn receive(&self, event: u32, item: &NotifyItem) {
        let identity = if item.guid != GUID::zeroed() {
            Identity::Guid(item.guid)
        } else {
            Identity::Window(item.hwnd.0 as isize, item.uid)
        };
        let Some(&(_, id)) = self.bindings.iter().find(|(key, _)| *key == identity) else {
            return;
        };
        let frame = if event == NIM_DELETE.0 {
            None
        } else if (event == NIM_ADD.0 || event == NIM_MODIFY.0) && !item.icon.is_invalid() {
            // SAFETY: Borrowed only until this callback returns. Never
            // deduplicate on handle value: apps can reuse their handles.
            let Ok(copy) = (unsafe { CopyIcon(item.icon) }) else {
                return;
            };
            Some(OwnedIcon(copy.0 as isize))
        } else {
            return;
        };
        // At most one owned frame per matched icon, and one wake-up per
        // burst. The worker releases this lock before converting any pixels.
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        let wake = pending.is_empty();
        pending.insert(id, frame);
        // A full queue already wakes the worker, which drains pending
        // frames before servicing its next command. Preserve the last state.
        if wake
            && matches!(
                self.sender.try_send(Command::Frames),
                Err(TrySendError::Disconnected(_))
            )
        {
            pending.clear();
        }
    }
}

struct Subscription {
    tray: TrayNotify,
    cookie: u32,
    _callback: NotificationCallback,
}

impl Subscription {
    fn attach(inbox: Arc<Inbox>) -> Option<Self> {
        // SAFETY: The tray worker owns the MTA. Only use this exact IID and
        // its cookie ABI. Explorer may enumerate synchronously on register.
        unsafe {
            let tray: TrayNotify = CoCreateInstance(&TRAY, None, CLSCTX_LOCAL_SERVER).ok()?;
            let callback: NotificationCallback = Listener(inbox).into();
            let mut cookie = 0;
            tray.register(callback.as_raw(), &mut cookie).ok().ok()?;
            Some(Self {
                tray,
                cookie,
                _callback: callback,
            })
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: Same worker and registration, before CoUninitialize.
        unsafe {
            let _ = self.tray.unregister(self.cookie);
        }
    }
}

#[derive(Default)]
pub(super) struct Feed {
    shell: isize,
    inbox: Option<Arc<Inbox>>,
    subscription: Option<Subscription>,
    retry_after: Option<Instant>,
    frames: HashMap<u64, Arc<IconImage>>,
}

impl Feed {
    pub(super) fn bind(&mut self, mut bindings: Bindings, sender: &SyncSender<Command>) {
        if bindings.is_empty() {
            *self = Self::default();
            return;
        }
        bindings.sort_unstable_by_key(|&(_, id)| id);
        // SAFETY: A read-only lookup, used only to notice Explorer restarts.
        let shell =
            unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.map_or(0, |hwnd| hwnd.0 as isize);
        if self.shell == shell
            && (self.inbox.as_ref().is_some_and(|i| i.bindings == bindings)
                || self.retry_after.is_some_and(|until| Instant::now() < until))
        {
            return;
        }
        // A new inbox isolates late callbacks from the previous desktop or
        // roster. If registration fails, use the cached images until rebind.
        self.subscription = None;
        self.inbox = None;
        self.frames.clear();
        let inbox = Arc::new(Inbox {
            bindings,
            pending: Mutex::default(),
            sender: sender.clone(),
        });
        self.shell = shell;
        if let Some(subscription) = Subscription::attach(inbox.clone()) {
            self.subscription = Some(subscription);
            self.inbox = Some(inbox);
            self.retry_after = None;
        } else {
            // Never publish a partial enumeration from failed registration.
            // Only a later scan (e.g. hover) can retry. No idle timer.
            self.retry_after = Some(Instant::now() + Duration::from_secs(10));
        }
    }

    pub(super) fn drain(&mut self) -> bool {
        let Some(inbox) = &self.inbox else {
            return false;
        };
        let Ok(mut queue) = inbox.pending.lock() else {
            return false;
        };
        if queue.is_empty() {
            return false;
        }
        let batch = std::mem::take(&mut *queue);
        drop(queue);
        for (id, frame) in batch {
            let image = frame
                .as_ref()
                .and_then(|icon| muelle_shell::icons::icon_image(HICON(icon.0 as _)))
                .filter(is_visible);
            self.update(id, image);
        }
        true
    }

    fn update(&mut self, id: u64, image: Option<IconImage>) {
        if let Some(image) = image {
            if !self.frames.get(&id).is_some_and(|old| **old == image) {
                self.frames.insert(id, Arc::new(image));
            }
        } else {
            self.frames.remove(&id);
        }
    }

    /// Always compose from the cached roster. A frame can neither add a
    /// hidden icon nor overwrite its fallback when the subscription ends.
    pub(super) fn overlay(&self, base: &Snapshot) -> Snapshot {
        let mut result = base.clone();
        if !self.frames.is_empty() {
            for icon in Arc::make_mut(&mut result.0) {
                if let Some(frame) = self.frames.get(&icon.id) {
                    icon.image = frame.clone();
                    #[cfg(test)]
                    {
                        icon.from_callback = true;
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    fn pixel(value: u8) -> IconImage {
        IconImage {
            width: 1,
            height: 1,
            bgra: vec![0, value, 0, 255],
        }
    }

    #[test]
    fn only_the_requested_executables_enable_the_subscription() {
        for name in ["Stretchly.exe", "ONEDRIVE.EXE", "dir/OneDrive.exe"] {
            assert!(supported(Some(Path::new(name))));
        }
        assert!(!supported(Some(Path::new("OneDriveSetup.exe"))));
        assert!(!supported(Some(Path::new("Stretchly.exe.bak"))));
        assert!(!supported(None));
    }

    #[test]
    fn frames_change_without_a_new_png_name_or_slot_and_restore_on_delete() {
        let base = Snapshot::fixture(&[17, 22]);
        let mut feed = Feed::default();
        let mut previous = base.clone();
        for value in [11, 200, 11] {
            feed.update(17, Some(pixel(value)));
            let now = feed.overlay(&base);
            assert!(previous.frames_only(&now));
            assert_eq!(*now.icons()[0].image, pixel(value));
            assert!(now.icons()[0].from_callback);
            assert!(!now.icons()[1].from_callback);
            assert!(Arc::ptr_eq(&now.icons()[1].image, &base.icons()[1].image));
            feed.update(17, Some(pixel(value)));
            assert!(now == feed.overlay(&base));
            previous = now;
        }
        feed.update(17, None);
        assert!(feed.overlay(&base) == base);
        assert!(!feed.overlay(&base).icons()[0].from_callback);
    }

    #[test]
    fn frames_follow_account_ids_and_cannot_bring_back_hidden_icons() {
        let base = Snapshot::fixture(&[1, 2, 3]);
        let mut feed = Feed::default();
        feed.update(1, Some(pixel(7)));
        feed.update(2, Some(pixel(8)));
        let next = feed.overlay(&base.clone().arranged(&[2, 3, 1]));
        assert!(!base.frames_only(&next));
        assert_eq!(*next.icons()[0].image, pixel(8));
        assert_eq!(*next.icons()[2].image, pixel(7));
        let hidden = Snapshot::fixture(&[3]);
        assert!(feed.overlay(&hidden) == hidden);
        let mut renamed = next.clone();
        Arc::make_mut(&mut renamed.0)[0].name = "Updated status".into();
        assert!(!next.frames_only(&renamed));
    }

    #[test]
    fn shell_events_match_guid_or_exact_window_and_uid_and_coalesce() {
        let (sender, receiver) = sync_channel(1);
        let guid = GUID::from_u128(123);
        let inbox = Inbox {
            bindings: vec![(Identity::Guid(guid), 7), (Identity::Window(42, 4), 9)],
            pending: Mutex::default(),
            sender,
        };
        let mut item = NotifyItem {
            executable: PWSTR::null(),
            tip: PWSTR::null(),
            icon: HICON::default(),
            hwnd: HWND(42 as _),
            preference: 0,
            uid: 3,
            guid: GUID::zeroed(),
        };
        inbox.receive(NIM_DELETE.0, &item);
        item.uid = 4;
        item.guid = GUID::from_u128(124);
        inbox.receive(NIM_DELETE.0, &item);
        assert!(receiver.try_recv().is_err());
        item.guid = guid;
        inbox.receive(NIM_DELETE.0, &item);
        item.guid = GUID::zeroed();
        inbox.receive(NIM_DELETE.0, &item);
        assert!(matches!(receiver.try_recv(), Ok(Command::Frames)));
        assert!(receiver.try_recv().is_err());
        assert!(inbox.pending.lock().is_ok_and(|mut queue| {
            let ok = queue.len() == 2 && queue.contains_key(&7) && queue.contains_key(&9);
            queue.clear();
            ok
        }));
        // A queued user action wakes the worker even if the frame signal
        // cannot be sent. The final update must survive this case.
        assert!(inbox.sender.try_send(Command::Invoke(9, false)).is_ok());
        inbox.receive(NIM_DELETE.0, &item);
        assert!(matches!(receiver.try_recv(), Ok(Command::Invoke(9, false))));
        assert!(
            inbox
                .pending
                .lock()
                .is_ok_and(|queue| queue.contains_key(&9))
        );
    }
}
