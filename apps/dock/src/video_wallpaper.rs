//! Plays the video background behind the desktop icons, in a process of its
//! own (`muelle.exe --video-wallpaper <file>`): a decoder's memory and its
//! window inside Explorer's stay out of the dock, and both are gone when it
//! ends. The dock talks to it through its input, one byte an order; closing
//! that input, or the dock ending in any way, ends it.

use std::{
    cell::RefCell,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
};

use anyhow::{Context, Result, bail};
use windows::{
    Foundation::{Size, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackItem, MediaPlayer, MediaPlayerFailedEventArgs},
    },
    UI::Composition::{
        CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual,
        Desktop::DesktopWindowTarget,
    },
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification},
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
            Threading::CREATE_NO_WINDOW,
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow,
            DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GetMessageW,
            GetWindowLongW, GetWindowRect, MSG, PBT_POWERSETTINGCHANGE, PostMessageW,
            PostQuitMessage, RegisterClassW, SMTO_NORMAL, SW_SHOWNA, SWP_NOACTIVATE,
            SendMessageTimeoutW, SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE,
            WM_DESTROY, WM_POWERBROADCAST, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_DISABLED,
            WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
        },
    },
    core::{BOOL, HSTRING, Interface, Ref, w},
};
use windows_numerics::{Vector2, Vector3};

pub const FLAG: &str = "--video-wallpaper";

const PLAY: u8 = b'P';
const PAUSE: u8 = b'S';
const LAYOUT: u8 = b'L';
const ORDER: u32 = WM_APP + 1;

/// The dock's end: the process playing one video.
pub struct Player {
    orders: Option<ChildStdin>,
    video: PathBuf,
    playing: bool,
    screens: Vec<RECT>,
}

impl Player {
    pub fn start(video: PathBuf, screens: Vec<RECT>) -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg(FLAG)
            .arg(&video)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .context("no se pudo iniciar el fondo de video")?;
        Ok(Self {
            orders: child.stdin.take(),
            video,
            playing: true,
            screens,
        })
    }

    pub fn plays(&self, video: &Path) -> bool {
        self.video == video
    }

    /// Sends only what changed. One that ended by itself takes no orders.
    pub fn update(&mut self, playing: bool, screens: Vec<RECT>) {
        if self.screens != screens {
            self.screens = screens;
            self.order(LAYOUT);
        }
        if self.playing != playing {
            self.playing = playing;
            self.order(if playing { PLAY } else { PAUSE });
        }
    }

    fn order(&mut self, order: u8) {
        if let Some(orders) = &mut self.orders {
            let _ = orders.write_all(&[order]);
        }
    }
}

struct Stage {
    window: HWND,
    parent: HWND,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    brush: CompositionSurfaceBrush,
    player: MediaPlayer,
    paused: bool,
    display_off: bool,
}

thread_local! {
    static STAGE: RefCell<Option<Stage>> = const { RefCell::new(None) };
}

/// The process that plays `video` until its input closes.
pub fn worker_main(video: &str) -> Result<()> {
    // SAFETY: The compositor needs a dispatcher queue on its own thread.
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let window = open_stage(video).inspect_err(|error| {
        muelle_shell::log::line(&format!("fondo de video: {error:#}"));
        muelle_shell::log::flush();
    })?;
    let target = window.0 as isize;
    std::thread::spawn(move || {
        let post = |message, order: u8| {
            // SAFETY: Only posts to this process' own window.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(target as *mut _)),
                    message,
                    WPARAM(usize::from(order)),
                    LPARAM(0),
                );
            }
        };
        for order in std::io::stdin().lock().bytes() {
            match order {
                Ok(order) => post(ORDER, order),
                Err(_) => break,
            }
        }
        post(WM_CLOSE, 0);
    });
    let mut message = MSG::default();
    // SAFETY: A standard message loop on the window's own thread.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    STAGE.with(|stage| stage.borrow_mut().take());
    muelle_shell::log::flush();
    Ok(())
}

fn open_stage(video: &str) -> Result<HWND> {
    let (parent, icons) = desktop()?;
    // SAFETY: The class and its window belong to this thread, and the window
    // procedure outlives them.
    let window = unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("Muelle.VideoWallpaper");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE,
            class,
            w!(""),
            // Disabled: every click is the desktop's.
            WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        )?
    };
    let compositor = Compositor::new()?;
    let interop: ICompositorDesktopInterop = compositor.cast()?;
    // SAFETY: `window` is this thread's own live window.
    let target = unsafe { interop.CreateDesktopWindowTarget(window, false)? };
    let root = compositor.CreateContainerVisual()?;
    target.SetRoot(&root)?;

    let player = MediaPlayer::new()?;
    player.CommandManager()?.SetIsEnabled(false)?;
    player.SetIsMuted(true)?;
    player.SetIsLoopingEnabled(true)?;
    let file = windows::Storage::StorageFile::GetFileFromPathAsync(&HSTRING::from(video))?
        .join()
        .context("no se encuentra el video")?;
    let item = MediaPlaybackItem::Create(&MediaSource::CreateFromStorageFile(&file)?)?;
    let silent = item.clone();
    let handle = window.0 as isize;
    player.MediaOpened(&TypedEventHandler::new(move |_, _| {
        // Without a sound track it never opens, or keeps awake, a sound device.
        if let Ok(tracks) = silent.AudioTracks() {
            let _ = tracks.SetSelectedIndex(-1);
        }
        // Its size is known now.
        // SAFETY: Only posts to this process' own window.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(handle as *mut _)),
                ORDER,
                WPARAM(usize::from(LAYOUT)),
                LPARAM(0),
            );
        }
        Ok(())
    }))?;
    player.MediaFailed(&TypedEventHandler::new(
        move |_, args: Ref<'_, MediaPlayerFailedEventArgs>| {
            let error = args.as_ref().and_then(|args| args.ExtendedErrorCode().ok());
            muelle_shell::log::line(&format!("fondo de video: no se reproduce ({error:?})"));
            // SAFETY: Only posts to this process' own window.
            unsafe {
                let _ = PostMessageW(Some(HWND(handle as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            Ok(())
        },
    ))?;
    player.SetSource(&item)?;
    let surface = player.GetSurface(&compositor)?;
    let brush = compositor.CreateSurfaceBrushWithSurface(&surface.CompositionSurface()?)?;
    brush.SetStretch(CompositionStretch::UniformToFill)?;
    let stage = Stage {
        window,
        parent,
        compositor,
        _target: target,
        root,
        brush,
        player,
        paused: false,
        display_off: false,
    };
    stage.lay_out()?;
    stage.player.Play()?;
    STAGE.with(|slot| *slot.borrow_mut() = Some(stage));
    // SAFETY: Our own window, placed right under the icons of its parent.
    unsafe {
        let mut area = RECT::default();
        GetWindowRect(parent, &mut area)?;
        SetWindowPos(
            window,
            icons,
            0,
            0,
            area.right - area.left,
            area.bottom - area.top,
            SWP_NOACTIVATE,
        )?;
        let _ = ShowWindow(window, SW_SHOWNA);
        // Sends the state at once, so it also starts right with the display off.
        let _ = RegisterPowerSettingNotification(
            window.into(),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
    }
    Ok(window)
}

impl Stage {
    /// The whole picture on each display, as Windows' "Fill".
    fn lay_out(&self) -> Result<()> {
        let mut area = RECT::default();
        // SAFETY: Reads and resizes live windows.
        unsafe {
            GetWindowRect(self.parent, &mut area)?;
            SetWindowPos(
                self.window,
                None,
                0,
                0,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
            )?;
        }
        let screens: Vec<RECT> = muelle_shell::system::monitors()
            .iter()
            .map(|monitor| monitor.screen)
            .collect();
        let session = self.player.PlaybackSession()?;
        let video = (session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
        if let Some((width, height)) = surface_size(video, &screens) {
            self.player.SetSurfaceSize(Size {
                Width: width,
                Height: height,
            })?;
        }
        let children = self.root.Children()?;
        children.RemoveAll()?;
        for screen in screens {
            let sprite = self.compositor.CreateSpriteVisual()?;
            sprite.SetOffset(Vector3 {
                X: (screen.left - area.left) as f32,
                Y: (screen.top - area.top) as f32,
                Z: 0.0,
            })?;
            sprite.SetSize(Vector2 {
                X: (screen.right - screen.left) as f32,
                Y: (screen.bottom - screen.top) as f32,
            })?;
            sprite.SetBrush(&self.brush)?;
            children.InsertAtTop(&sprite)?;
        }
        Ok(())
    }

    fn run(&self) -> windows::core::Result<()> {
        if self.paused || self.display_off {
            self.player.Pause()
        } else {
            self.player.Play()
        }
    }
}

/// The video's own shape, so nothing adds bars to it, and no larger than the
/// display that needs it largest: the rest would be drawn for nothing.
fn surface_size((width, height): (u32, u32), screens: &[RECT]) -> Option<(f32, f32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let (width, height) = (width as f32, height as f32);
    let scale = screens
        .iter()
        .map(|screen| {
            ((screen.right - screen.left) as f32 / width)
                .max((screen.bottom - screen.top) as f32 / height)
        })
        .fold(0.0, f32::max)
        .min(1.0);
    (scale > 0.0).then(|| ((width * scale).ceil(), (height * scale).ceil()))
}

/// The window the video goes in and the one it goes right under. The icons'
/// window paints the background too until Explorer is asked to split them, as
/// its own background fades do. Since Windows 11 24H2 both stay inside the
/// desktop's window; before, the background gets a window behind it.
fn desktop() -> Result<(HWND, Option<HWND>)> {
    const SPLIT_DESKTOP: u32 = 0x052C;
    // SAFETY: Read-only window queries and a bounded message to Explorer.
    unsafe {
        let shell = FindWindowW(w!("Progman"), None).context("no hay escritorio")?;
        SendMessageTimeoutW(
            shell,
            SPLIT_DESKTOP,
            WPARAM(0),
            LPARAM(0),
            SMTO_NORMAL,
            1000,
            None,
        );
        let layered = GetWindowLongW(shell, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
        if layered && let Ok(icons) = FindWindowExW(Some(shell), None, w!("SHELLDLL_DefView"), None)
        {
            return Ok((shell, Some(icons)));
        }
        let mut behind = HWND::default();
        let _ = EnumWindows(Some(find_behind), LPARAM((&raw mut behind) as isize));
        if behind.is_invalid() {
            bail!("Explorer no abrió la ventana del fondo");
        }
        Ok((behind, None))
    }
}

/// The `WorkerW` right behind the top-level window that holds the icons.
unsafe extern "system" fn find_behind(window: HWND, found: LPARAM) -> BOOL {
    // SAFETY: `found` points to the caller's local for this synchronous call.
    unsafe {
        if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None).is_ok()
            && let Ok(behind) = FindWindowExW(None, Some(window), w!("WorkerW"), None)
        {
            *(found.0 as *mut HWND) = behind;
            return false.into();
        }
    }
    true.into()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let with_stage = |action: &dyn Fn(&mut Stage) -> Result<()>| {
        STAGE.with(|stage| {
            if let Ok(mut stage) = stage.try_borrow_mut()
                && let Some(stage) = stage.as_mut()
                && let Err(error) = action(stage)
            {
                muelle_shell::log::line(&format!("fondo de video: {error:#}"));
            }
        });
    };
    match message {
        ORDER => {
            let order = wparam.0 as u8;
            with_stage(&|stage| match order {
                LAYOUT => stage.lay_out(),
                PLAY | PAUSE => {
                    stage.paused = order == PAUSE;
                    Ok(stage.run()?)
                }
                _ => Ok(()),
            });
            LRESULT(0)
        }
        WM_POWERBROADCAST if wparam.0 == PBT_POWERSETTINGCHANGE as usize => {
            // SAFETY: Windows owns this payload while the message is handled.
            let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
            if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                let off = setting.Data[0] == 0;
                with_stage(&|stage| {
                    stage.display_off = off;
                    Ok(stage.run()?)
                });
            }
            LRESULT(1)
        }
        WM_CLOSE => {
            // SAFETY: This thread's own window.
            unsafe {
                let _ = DestroyWindow(window);
            }
            LRESULT(0)
        }
        // Also when Explorer restarts and takes its windows with it.
        WM_DESTROY => {
            // SAFETY: Ends this thread's own message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: The default handling of this window's own message.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: i32, height: i32) -> RECT {
        RECT {
            left: -width,
            top: 0,
            right: 0,
            bottom: height,
        }
    }

    #[test]
    fn the_video_keeps_its_shape_and_is_never_drawn_larger_than_needed() {
        let uhd = (3840, 2160);
        assert_eq!(
            surface_size(uhd, &[screen(1920, 1080)]),
            Some((1920.0, 1080.0))
        );
        // A taller display is filled from side to side and cut at the sides.
        assert_eq!(
            surface_size(uhd, &[screen(1920, 1080), screen(1600, 1200)]),
            Some((2134.0, 1200.0))
        );
        // A small video is stretched by the composition, not decoded larger.
        assert_eq!(
            surface_size((1280, 720), &[screen(2560, 1440)]),
            Some((1280.0, 720.0))
        );
        assert_eq!(surface_size((0, 0), &[screen(1920, 1080)]), None);
        assert_eq!(surface_size(uhd, &[]), None);
    }
}
