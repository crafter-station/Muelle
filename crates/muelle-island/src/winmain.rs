#![windows_subsystem = "windows"]
// Modules are wired up task by task; remove this allow in Task 17.
#![allow(dead_code)]

#[macro_use]
mod i18n;
mod ai;
mod app;
mod autostart;
mod controls;
mod notes;
mod notifications;
mod config;
mod dates;
mod events;
mod kept;
mod launch;
mod layout;
mod log;
mod monitors;
mod music;
mod net;
mod panels;
mod shelf;
mod settings;
mod support;
mod shell;
mod popups;
mod presence;
mod render;
mod screentime;
mod todo;
mod tools;
mod ui;
mod wallpaper;
mod window;
mod winver;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, FindWindowW, GetMessageW, MSG, PostMessageW, TranslateMessage};
use windows::System::DispatcherQueueController;
use windows::core::{Result, w};

fn main() {
    if let Err(e) = run() {
        log::debug(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

/// What windows with glass need on their thread. Keep it while they are there.
pub fn ui_thread() -> Result<DispatcherQueueController> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // Dragging files out needs OLE on the UI thread.
        windows::Win32::System::Ole::OleInitialize(None)?;
        // The compositor needs a DispatcherQueue on this (UI) thread.
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // The words' language.
    i18n::apply(&app::load_startup_config().0.general.language);
    let args = &args[1.min(args.len())..];
    let _ = args;
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\Muelle.Personal.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // A second start only shows the running copy.
            if let Ok(existing) = FindWindowW(window::overlay::CLASS_NAME, None) {
                let _ = PostMessageW(Some(existing), events::WM_APP_SHOW, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let (cfg, cfg_err) = app::load_startup_config();
        let _queue = ui_thread()?;

        let hwnd = window::overlay::create()?;
        let (tx, rx) = events::EventSender::new(hwnd);
        if let Some(e) = cfg_err {
            log::debug(&e.to_string());
        }
        let app = app::App::new(cfg, tx, rx, mutex)?;
        window::overlay::attach(hwnd, Box::new(app));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}
