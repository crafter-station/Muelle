//! The double-clicks that hide the desktop icons
//! (`Config::double_click_hide_icons`).
//!
//! The desktop belongs to Explorer, so the dock never sees those clicks: a
//! low-level mouse hook on a thread of its own watches for them and posts the
//! point to the dock's window, which decides what to hide (see
//! [`super::toggle_desktop_icons`]). The hook never consumes the click, and
//! Explorer still opens whatever is under it. The system's own double-click
//! message never reaches a low-level hook, so the pair of clicks is
//! recognised here, by the system's time and rectangle for them.

use std::sync::atomic::{AtomicI32, AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{SystemInformation::GetTickCount64, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::GetDoubleClickTime,
        WindowsAndMessaging::{
            CallNextHookEx, GetClassNameW, GetMessageW, GetParent, GetSystemMetrics, MSG,
            MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW,
            SM_CXDOUBLECLK, SM_CYDOUBLECLK, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL,
            WM_LBUTTONDOWN, WM_QUIT, WindowFromPoint,
        },
    },
};

/// The dock's window and the message to post, set before the hook goes in.
/// Only the hook's own thread reads them.
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
/// The last button-down: its time in milliseconds, and its point.
static LAST_DOWN_MS: AtomicI64 = AtomicI64::new(0);
static LAST_DOWN_X: AtomicI32 = AtomicI32::new(0);
static LAST_DOWN_Y: AtomicI32 = AtomicI32::new(0);

/// Whether `window` is one of the desktop's own: its frame, the wallpaper
/// host, the icon container, or the icon list.
fn is_desktop(window: HWND) -> bool {
    let mut name = [0u16; 64];
    // SAFETY: The buffer lives through the call, which returns the number of
    // characters written.
    let length = unsafe { GetClassNameW(window, &mut name) };
    let end = (length.max(0) as usize).min(name.len());
    matches!(
        String::from_utf16_lossy(&name[..end]).as_str(),
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
    )
}

/// Whether `point` is on the desktop itself, and not on a window over it.
fn on_desktop(point: POINT) -> bool {
    let mut window = unsafe { WindowFromPoint(point) };
    for _ in 0..8 {
        if window.is_invalid() {
            return false;
        }
        if is_desktop(window) {
            return true;
        }
        // SAFETY: Read-only parent query; a top-level window has no parent.
        window = match unsafe { GetParent(window) } {
            Ok(parent) => parent,
            Err(_) => return false,
        };
    }
    false
}

/// Whether this button-down completes a double-click: the system's own time
/// between the two clicks, and its rectangle around the first one. A burst
/// beyond two clicks starts over, so a triple click toggles once.
fn second_click_of_a_double(point: POINT) -> bool {
    // SAFETY: Read-only system queries.
    let (now, limit, width, height) = unsafe {
        (
            GetTickCount64() as i64,
            GetDoubleClickTime() as i64,
            GetSystemMetrics(SM_CXDOUBLECLK) as i64,
            GetSystemMetrics(SM_CYDOUBLECLK) as i64,
        )
    };
    let last_ms = LAST_DOWN_MS.load(Ordering::Relaxed);
    let close = last_ms > 0
        && now - last_ms <= limit
        && (point.x as i64 - LAST_DOWN_X.load(Ordering::Relaxed) as i64).abs() * 2 <= width
        && (point.y as i64 - LAST_DOWN_Y.load(Ordering::Relaxed) as i64).abs() * 2 <= height;
    if close {
        // The burst is spent; a third quick click starts a new pair.
        LAST_DOWN_MS.store(0, Ordering::Relaxed);
        return true;
    }
    LAST_DOWN_MS.store(now, Ordering::Relaxed);
    LAST_DOWN_X.store(point.x, Ordering::Relaxed);
    LAST_DOWN_Y.store(point.y, Ordering::Relaxed);
    false
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && (w.0 as u32) == WM_LBUTTONDOWN {
        // SAFETY: Windows provides an MSLLHOOKSTRUCT for mouse hook actions.
        let point = unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).pt };
        if second_click_of_a_double(point) && on_desktop(point) {
            // SAFETY: Posting to the dock's live window; the point of the
            // click rides in the message for its handler.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(TARGET.load(Ordering::Relaxed) as *mut _)),
                    MESSAGE.load(Ordering::Relaxed),
                    WPARAM(point.x as usize),
                    LPARAM(point.y as isize),
                );
            }
        }
    }
    // SAFETY: Never consuming the click; Explorer must receive it.
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// The hook, on a thread of its own so that nothing the dock does can delay
/// the clicks. Dropping it gives them back to Windows.
pub struct DesktopIconWatch {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl DesktopIconWatch {
    /// Posts `message`, carrying the point of the click, to `window` for each
    /// double-click on the desktop.
    pub fn watch(window: HWND, message: u32) -> Option<Self> {
        let window = window.0 as isize;
        let (ready, started) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("doble clic del escritorio".into())
            .spawn(move || {
                let mut loop_message = MSG::default();
                TARGET.store(window, Ordering::Relaxed);
                MESSAGE.store(message, Ordering::Relaxed);
                // SAFETY: The queue is made before the thread's id is given
                // out, and the hook is removed by the thread that set it.
                unsafe {
                    let _ = PeekMessageW(&mut loop_message, None, 0, 0, PM_NOREMOVE);
                    let Ok(set) = SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0) else {
                        return;
                    };
                    let _ = ready.send(GetCurrentThreadId());
                    while GetMessageW(&mut loop_message, None, 0, 0).0 > 0 {}
                    let _ = UnhookWindowsHookEx(set);
                }
            })
            .ok()?;
        Some(Self {
            thread: started.recv().ok()?,
            join: Some(join),
        })
    }
}

impl Drop for DesktopIconWatch {
    fn drop(&mut self) {
        // SAFETY: Ends the message loop of our own thread.
        let asked = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if asked.is_ok()
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
    }
}
