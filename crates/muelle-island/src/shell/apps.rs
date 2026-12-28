//! Windows' apps: listing them, going to an app's open window, and showing
//! a file in its folder. Helpers for the Notifications, Tools and Shelf
//! tabs and for Settings' AI page.

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName,
    SHGetIDListFromObject, SHOpenFolderAndSelectItems, SIGDN, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{HSTRING, Result, w};

use super::pins;
use super::tasks::{PinKeys, TaskWindow, is_web_app, matches_pin};
use super::winwatch;
use crate::log;

fn exe_file_name(path: &str) -> Option<&str> {
    let name = path.rsplit(['\\', '/']).next()?;
    (!name.is_empty()).then_some(name)
}

fn is_generic_host_exe(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "applicationframehost.exe"
            | "explorer.exe"
            | "rundll32.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
            | "wt.exe"
            | "python.exe"
            | "pythonw.exe"
            | "java.exe"
            | "javaw.exe"
            | "msedgewebview2.exe"
    )
}

/// The running windows matching an app's keys, the front-most first (tasks
/// are in Z order). Falls back to exe matching when AUMIDs differ (common
/// for desktop and Electron apps whose Start-menu id differs from their
/// runtime AUMID), while keeping installed web apps matched strictly by
/// their own AUMID.
fn windows_of<'a>(
    windows: &'a [TaskWindow],
    keys: &PinKeys,
    app_name: &str,
) -> Vec<&'a TaskWindow> {
    let all =
        |fits: &dyn Fn(&TaskWindow) -> bool| windows.iter().filter(|w| fits(w)).collect::<Vec<_>>();
    let not_web = |w: &TaskWindow| !w.aumid.as_deref().is_some_and(is_web_app);
    let by_keys = all(&|w| matches_pin(w, keys));
    if !by_keys.is_empty() || keys.aumid.as_deref().is_some_and(is_web_app) {
        return by_keys;
    }
    if let Some(exe) = keys.exe.as_deref().filter(|s| !s.is_empty()) {
        let by_exe = PinKeys {
            aumid: None,
            exe: Some(exe.to_string()),
        };
        let found = all(&|w| matches_pin(w, &by_exe));
        if !found.is_empty() {
            return found;
        }
        if let Some(fname) = exe_file_name(exe).filter(|f| !is_generic_host_exe(f)) {
            let found = all(&|w| {
                not_web(w) && exe_file_name(&w.exe).is_some_and(|wf| wf.eq_ignore_ascii_case(fname))
            });
            if !found.is_empty() {
                return found;
            }
        }
    }
    let name = app_name.trim().to_lowercase();
    if name.chars().count() < 2 {
        return Vec::new();
    }
    all(&|w| not_web(w) && w.title.to_lowercase() == name)
}

fn app_keys(id: &str) -> PinKeys {
    let mut keys = pins::keys_for(&format!("shell:AppsFolder\\{id}"));
    if keys.exe.is_none() {
        keys.exe = pins::program_of_app(id);
    }
    keys
}

fn in_background(work: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new()
        .name("app-go-to".into())
        .spawn(move || {
            let com =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                    .is_ok();
            work();
            if com {
                unsafe {
                    CoUninitialize();
                }
            }
        }) {
        Ok(_) => true,
        Err(e) => {
            log::debug(&format!("app go-to thread failed: {e}"));
            false
        }
    }
}

/// Goes to the open window of the app a notification came from, or opens the
/// app when it has none: started again, some ask to sign in anew (#284).
pub fn go_to(id: &str, name: &str) {
    // Any program can name itself anything: an unsound id opens nothing.
    if !pins::valid_app_id(id) {
        return;
    }
    let (id, name) = (id.to_string(), name.to_string());
    in_background(move || {
        match windows_of(&winwatch::enum_tasks(), &app_keys(&id), &name).first() {
            Some(w) => winwatch::activate(w.hwnd),
            None if !pins::launch_app(&id) => log::debug("a notification's app failed to open"),
            None => {}
        }
    });
}

fn name_of(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Every app in Windows' Applications folder (what Start lists), as
/// (name, AppUserModelID); none if they can't be read. Call with COM
/// started on this thread.
pub fn app_list() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let listed: Result<()> = (|| {
        unsafe {
            let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut next = [None];
                let mut got = 0;
                items.Next(&mut next, Some(&mut got))?;
                let Some(item) = next[0].take().filter(|_| got == 1) else {
                    break;
                };
                let both = (
                    name_of(&item, SIGDN_NORMALDISPLAY),
                    name_of(&item, SIGDN_PARENTRELATIVEPARSING),
                );
                if let (Some(name), Some(id)) = both {
                    if pins::valid_app_id(&id) {
                        out.push((name, id));
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = listed {
        log::debug(&format!("listing apps failed: {e}"));
        return Vec::new();
    }
    out
}

/// Opens the folder `path` is in, with it selected.
pub fn show_in_folder(path: &str) {
    let shown = || -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item)?;
            let done = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as *const _));
            done
        }
    };
    if let Err(e) = shown() {
        log::debug(&format!("showing a file in its folder failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(windows: &[TaskWindow], keys: &PinKeys, name: &str) -> Option<isize> {
        windows_of(windows, keys, name).first().map(|w| w.hwnd)
    }

    #[test]
    fn running_windows_match_by_aumid_or_exe_in_z_order() {
        let wins = vec![
            TaskWindow {
                hwnd: 10,
                title: "Top".into(),
                aumid: Some("App.One".into()),
                exe: r"C:\Apps\one.exe".into(),
            },
            TaskWindow {
                hwnd: 20,
                title: "Older".into(),
                aumid: Some("App.One".into()),
                exe: r"C:\Apps\one.exe".into(),
            },
            TaskWindow {
                hwnd: 30,
                title: "WeChat".into(),
                aumid: Some("WeChat.Runtime".into()),
                exe: r"C:\Program Files\Tencent\WeChat\WeChat.exe".into(),
            },
            TaskWindow {
                hwnd: 40,
                title: "Edge".into(),
                aumid: Some("MSEdge".into()),
                exe: r"C:\Program Files\Edge\msedge.exe".into(),
            },
            TaskWindow {
                hwnd: 50,
                title: "YouTube".into(),
                aumid: Some("MSEdge._crx_youtube".into()),
                exe: r"C:\Program Files\Edge\msedge.exe".into(),
            },
            TaskWindow {
                hwnd: 60,
                title: "Host".into(),
                aumid: None,
                exe: r"C:\Windows\System32\python.exe".into(),
            },
        ];
        let by_id = PinKeys {
            aumid: Some("app.one".into()),
            exe: None,
        };
        assert_eq!(first(&wins, &by_id, ""), Some(10));
        assert_eq!(windows_of(&wins, &by_id, "").len(), 2);
        let by_exe = PinKeys {
            aumid: Some("WeChat.Shortcut".into()),
            exe: Some(r"C:\Program Files\Tencent\WeChat\WeChat.exe".into()),
        };
        assert_eq!(first(&wins, &by_exe, ""), Some(30));
        let by_fname = PinKeys {
            aumid: Some("WeChat.Shortcut".into()),
            exe: Some(r"C:\Other\WeChat.exe".into()),
        };
        assert_eq!(first(&wins, &by_fname, ""), Some(30));
        let pwa = PinKeys {
            aumid: Some("MSEdge._crx_other".into()),
            exe: Some(r"C:\Program Files\Edge\msedge.exe".into()),
        };
        assert_eq!(first(&wins, &pwa, "Other"), None);
        let pwa_hit = PinKeys {
            aumid: Some("MSEdge._crx_youtube".into()),
            exe: Some(r"C:\Program Files\Edge\msedge.exe".into()),
        };
        assert_eq!(first(&wins, &pwa_hit, "YouTube"), Some(50));
        let generic = PinKeys {
            aumid: Some("Other.Python".into()),
            exe: Some(r"D:\Tools\python.exe".into()),
        };
        assert_eq!(first(&wins, &generic, "Tool"), None);
        let short_name = PinKeys {
            aumid: Some("Custom.App".into()),
            exe: None,
        };
        assert_eq!(first(&wins, &short_name, "App"), None);
        let exact_title = PinKeys {
            aumid: Some("Custom.WeChat".into()),
            exe: None,
        };
        assert_eq!(first(&wins, &exact_title, "WeChat"), Some(30));
    }

    /// Live check (run with --ignored): Windows lists its apps. Counts only.
    #[test]
    #[ignore]
    fn apps_are_listed_on_this_pc() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let t = std::time::Instant::now();
        let list = app_list();
        println!("{} apps in {} ms", list.len(), t.elapsed().as_millis());
        assert!(list.len() > 10);
    }
}
