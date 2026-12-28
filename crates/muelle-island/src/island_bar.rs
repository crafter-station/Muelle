//! Runs the island inside Muelle's own process as an alternative top bar.
//!
//! The island needs a thread with COM STA and a DispatcherQueue for its
//! WinUI compositor, plus its own message loop. Muelle starts and stops that
//! thread when "Isla como barra superior" is toggled, and writes the TOML
//! config to `data_dir()/config.toml`; the island's own watcher reloads it.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::JoinHandle;

use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostMessageW, TranslateMessage,
};

use crate::app::App;
use crate::config;
use crate::events::{self, EventSender};
use crate::window::overlay;

static ACTIVE_HWND: AtomicIsize = AtomicIsize::new(0);

/// The island top bar, owned by Muelle's dock process.
pub struct IslandBar {
    hwnd: HWND,
    thread: Option<JoinHandle<()>>,
}

impl IslandBar {
    /// Starts the island with the given TOML configuration. Returns `None` if
    /// the configuration is invalid or the window could not be created.
    pub fn start(toml_text: &str) -> Option<Self> {
        if ACTIVE_HWND.load(Ordering::SeqCst) != 0 {
            return None;
        }
        let cfg = match config::parse(toml_text) {
            Ok(cfg) => cfg,
            Err(error) => {
                eprintln!("muelle-island: {error}");
                return None;
            }
        };
        let dir = config::data_dir();
        if std::fs::write(dir.join("config.toml"), toml_text).is_err() {
            return None;
        }
        crate::i18n::apply(&cfg.general.language);
        let thread = std::thread::Builder::new()
            .name("muelle-island".into())
            .spawn(move || {
                let result = run(cfg);
                ACTIVE_HWND.store(0, Ordering::SeqCst);
                if let Err(error) = result {
                    eprintln!("muelle-island: {error}");
                }
            })
            .ok()?;
        // Wait briefly for the overlay HWND to be created on the new thread.
        for _ in 0..100 {
            let hwnd = active_hwnd();
            if !hwnd.is_invalid() {
                return Some(Self {
                    hwnd,
                    thread: Some(thread),
                });
            }
            if thread.is_finished() {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        unsafe {
            let _ = PostMessageW(
                Some(active_hwnd()),
                events::WM_APP_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
        let _ = thread.join();
        None
    }

    /// Applies new settings; the island's config watcher picks up the file and
    /// reloads it on its UI thread.
    pub fn update(&mut self, toml_text: &str) {
        let dir = config::data_dir();
        let _ = std::fs::write(dir.join("config.toml"), toml_text);
    }
}

impl Drop for IslandBar {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), events::WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn active_hwnd() -> HWND {
    HWND(ACTIVE_HWND.load(Ordering::SeqCst) as *mut std::ffi::c_void)
}

pub fn ui_thread() -> windows::core::Result<DispatcherQueueController> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // Dragging files out needs OLE on the UI thread.
        OleInitialize(None)?;
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

fn run(cfg: config::Config) -> windows::core::Result<()> {
    let _queue = ui_thread()?;
    unsafe {
        let hwnd = overlay::create()?;
        ACTIVE_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        let (tx, rx) = EventSender::new(hwnd);
        let app = App::new(cfg, tx, rx, HANDLE::default())?;
        overlay::attach(hwnd, Box::new(app));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        ACTIVE_HWND.store(0, Ordering::SeqCst);
        Ok(())
    }
}
