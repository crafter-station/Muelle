use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use windows::Win32::{
    Media::Audio::{AUDCLNT_SHAREMODE_SHARED, IAudioClient, eConsole},
    System::Com::CoTaskMemFree,
};

use super::*;

/// The tests share what the watch writes down.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[test]
fn a_camera_turning_on_and_off_is_told_once_each() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (events, received) = channel();
    let told = RefCell::new(Vec::new());
    listen(&received, None, || {
        told.borrow_mut().push(privacy().camera);
        // Each change sends what happens next.
        let next = match told.borrow().len() {
            1 => vec![Event::Camera(vec![]), Event::Camera(vec![u32::MAX])],
            2 => vec![Event::Camera(vec![u32::MAX]), Event::Camera(vec![])],
            _ => vec![Event::Stop],
        };
        for event in next {
            let _ = events.send(event);
        }
    });
    assert_eq!(*told.borrow(), [false, true, false]);
}

#[test]
fn a_webview_is_named_after_the_app_that_opened_it() {
    const WEBVIEW: &str = r"C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe";
    let parents = HashMap::from([(30, 20), (20, 10), (10, 1), (40, 99), (50, 51), (51, 50)]);
    let image = |process| {
        Some(match process {
            10 => r"C:\Apps\Teams\ms-teams.exe".to_owned(),
            20 | 30 | 40 | 50 | 51 => WEBVIEW.to_owned(),
            _ => return None,
        })
    };
    assert_eq!(app_process(30, &parents, image), Some(10));
    assert_eq!(app_process(10, &parents, image), Some(10));
    assert_eq!(app_process(40, &parents, image), None, "its app is gone");
    assert_eq!(
        app_process(50, &parents, image),
        None,
        "reused ids in a circle"
    );
}

fn wait_for(microphone: bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if privacy().microphone == microphone {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Opens the default microphone for a moment; what it hears is never read.
#[test]
#[ignore = "needs a microphone nothing else is using"]
fn native_a_recording_program_shows_until_it_stops() -> Result<()> {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: COM for this thread; the format is freed once used.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        *IN_USE.lock().unwrap_or_else(PoisonError::into_inner) = InUse::default();
        let Some(watch) = Watch::new(0, 0) else {
            panic!("the thread did not start");
        };
        std::thread::sleep(Duration::from_millis(500));
        assert!(!privacy().microphone, "another program is recording");

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let client: IAudioClient = enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)?
            .Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let opened = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, format, None);
        CoTaskMemFree(Some(format.cast()));
        opened?;
        for _ in 0..2 {
            let started = Instant::now();
            client.Start()?;
            assert!(wait_for(true), "recording was not heard");
            let own = tracker::process_app_id(std::process::id()).unwrap_or_default();
            assert!(
                apps(Device::Microphone)
                    .iter()
                    .any(|user| user.id == own && !user.name.is_empty())
            );
            println!("heard in {:?}", started.elapsed());
            let stopped = Instant::now();
            client.Stop()?;
            assert!(wait_for(false), "the end was not heard");
            println!("ended in {:?}", stopped.elapsed());
        }
        let quit = Instant::now();
        drop(watch);
        println!("released in {:?}", quit.elapsed());
    }
    Ok(())
}

/// Listens without turning any camera on.
#[test]
#[ignore = "needs a camera"]
fn native_windows_reports_the_camera_to_begin_with() -> Result<()> {
    // SAFETY: COM for this thread.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let (events, received) = channel();
    let media = MediaFoundation::start()?;
    let _monitor = CameraMonitor::new(&media, events)?;
    let Ok(Event::Camera(processes)) = received.recv_timeout(Duration::from_secs(3)) else {
        panic!("no report");
    };
    println!("streaming: {processes:?}");
    Ok(())
}
