//! The drive icons that live on the desktop, drawn by Muelle.
//!
//! Windows never puts drives on the desktop, and the desktop's icon list is
//! what hiding the desktop icons hides — disks included. Muelle draws the
//! disks itself instead: small layered windows with the drive's icon and the
//! name Windows gives it, in a column at the top-right of the primary
//! display, clear of the icons Explorer arranges on the left. They stay
//! visible whatever happens to the desktop icons, and a double-click opens
//! the drive.
//!
//! One thread of its own owns the windows and its message loop; the rest of
//! the dock sends it [`sync`] to redraw after a disk comes or goes or the
//! setting changes. Drawing is idempotent: every sync rebuilds the icons.

use std::{
    sync::{Mutex, OnceLock, mpsc},
    thread,
};

use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC,
            CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
            DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject,
            DrawTextW, FW_NORMAL, GetDIBits, GetObjectW, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject,
            SetBkMode, SetTextColor, TRANSPARENT,
        },
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW, ShellExecuteW},
        UI::WindowsAndMessaging::{
            CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
            DispatchMessageW, GetIconInfo, GetWindowRect, GetWindowTextW, HICON, ICONINFO,
            MA_NOACTIVATE, MSG, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW,
            RegisterClassW, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, ShowWindow, TranslateMessage,
            ULW_ALPHA, UpdateLayeredWindow, WM_DESTROY, WM_LBUTTONDBLCLK, WM_MOUSEACTIVATE,
            WM_QUIT, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_POPUP,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// Wakes the overlay thread so it processes its command channel.
const COMMAND_WAKE: u32 = 0x8001;

/// The window class of a drawn drive icon.
const CLASS_NAME: PCWSTR = w!("MuelleDriveIcon");

struct Overlay {
    thread: u32,
    sender: mpsc::Sender<bool>,
}

static OVERLAY: Mutex<Option<Overlay>> = Mutex::new(None);

/// A drawn drive icon: its window and the icon handle the window owns and
/// releases with it.
struct DriveWindow {
    hwnd: HWND,
    icon: HICON,
}

/// Rebuilds the drawn drive icons on the overlay thread: `enabled` false
/// takes them all down, true draws one per fixed and removable disk. Cheap
/// and idempotent; safe to call from anywhere, as often as disks change.
pub fn sync(enabled: bool) {
    let mut guard = OVERLAY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none()
        && let Some(overlay) = spawn()
    {
        *guard = Some(overlay);
    }
    let Some(overlay) = guard.as_ref() else {
        return;
    };
    let _ = overlay.sender.send(enabled);
    // SAFETY: The thread id is the overlay's own, set before it was handed over.
    unsafe {
        let _ = PostThreadMessageW(overlay.thread, COMMAND_WAKE, WPARAM(0), LPARAM(0));
    };
}

fn spawn() -> Option<Overlay> {
    let (sender, receiver) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    thread::Builder::new()
        .name("iconos de unidades".into())
        .spawn(move || {
            let hmodule = unsafe { GetModuleHandleW(None).ok() };
            let Some(hmodule) = hmodule else {
                return;
            };
            register_class(HINSTANCE(hmodule.0));
            let mut message = MSG::default();
            // SAFETY: Creates the queue before the thread id is given out, so
            // posted wake-ups are not lost.
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            }
            let _ = ready.send(unsafe { GetCurrentThreadId() });
            // The windows belong to this thread alone, so their handles never
            // need to cross a thread boundary.
            let mut windows: Vec<DriveWindow> = Vec::new();
            'pump: loop {
                while let Ok(enabled) = receiver.try_recv() {
                    update(enabled, &mut windows);
                }
                // Drain the queue without blocking on it: a command must never
                // wait for a wake-up message that could be lost.
                loop {
                    // SAFETY: Peeks this thread's queue without blocking.
                    let got = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
                    if !got.as_bool() {
                        break;
                    }
                    if message.message == WM_QUIT {
                        break 'pump;
                    }
                    if message.message == COMMAND_WAKE {
                        continue;
                    }
                    // SAFETY: The message belongs to this thread's windows.
                    unsafe {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                thread::sleep(std::time::Duration::from_millis(50));
            }
            for window in windows {
                // SAFETY: The window and icon belong to this thread.
                unsafe {
                    let _ = DestroyIcon(window.icon);
                    let _ = DestroyWindow(window.hwnd);
                }
            }
        })
        .ok()?;
    let thread = started.recv().ok()?;
    Some(Overlay { thread, sender })
}

/// Rebuilds every window: all down when disabled, one per disk when not.
fn update(enabled: bool, windows: &mut Vec<DriveWindow>) {
    for window in windows.drain(..) {
        // SAFETY: The window and icon belong to this thread.
        unsafe {
            let _ = DestroyIcon(window.icon);
            let _ = DestroyWindow(window.hwnd);
        }
    }
    if !enabled {
        return;
    }
    let disks = muelle_shell::desktop_disks::disks();
    let Some(primary) = muelle_shell::system::primary_monitor() else {
        return;
    };
    let scale = primary.scale;
    let (spacing_x, _) = muelle_shell::desktop_icons::cell_spacing()
        .map(|spacing| (spacing.x, spacing.y))
        .unwrap_or((112, 150));
    let cell_w = ((spacing_x as f32) * scale).round().clamp(48.0, 512.0) as i32;
    // The height fits an icon and its label, not the desktop's roomier row
    // pitch: the column of drives should look like a column of desktop icons.
    let cell_h = (64.0 * f64::from(scale)).round().clamp(64.0, 200.0) as i32;
    let margin = (16.0 * f64::from(scale)).round().clamp(8.0, 128.0) as i32;
    let mut x = primary.screen.right - cell_w - margin;
    let mut y = primary.screen.top + margin;
    let mut created = 0;
    for (_letter, display, root) in &disks {
        if let Some((hwnd, icon)) = create_window(display, root, x, y, cell_w, cell_h, scale) {
            windows.push(DriveWindow { hwnd, icon });
            created += 1;
        }
        y += cell_h;
        // A column that runs off the bottom starts a new one to the left.
        if y + cell_h > primary.screen.bottom {
            y = primary.screen.top + margin;
            x -= cell_w;
        }
    }
    if created > 0 {
        muelle_shell::log::line(&format!("iconos de unidades dibujados: {created}"));
    }
}

/// The drive's shell icon, at the large size.
fn drive_icon(root: &str) -> Option<HICON> {
    let root_h = HSTRING::from(root);
    let mut info = SHFILEINFOW::default();
    let length = unsafe {
        SHGetFileInfoW(
            PCWSTR(root_h.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some((&raw mut info).cast()),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    (length != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
}

#[allow(clippy::too_many_arguments)]
fn create_window(
    display: &str,
    root: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
) -> Option<(HWND, HICON)> {
    let icon = drive_icon(root)?;
    let image = build_image(icon, display, width, height, scale)?;
    let hmodule = unsafe { GetModuleHandleW(None).ok()? };
    let hinstance = HINSTANCE(hmodule.0);
    let root_h = HSTRING::from(root);
    // SAFETY: The class is registered on this thread; the window is owned by it.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            PCWSTR(root_h.as_ptr()),
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        )
        .ok()?
    };
    if !paint(hwnd, &image, width, height) {
        // SAFETY: The window is this thread's and nothing shows it yet.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return None;
    }
    // SAFETY: Shows the drawn icon without taking focus from whatever the
    // user is working in.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Some((hwnd, icon))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDBLCLK => {
            // SAFETY: Reads the window's own title, which holds its drive root.
            let mut title = [0u16; 8];
            let length = unsafe { GetWindowTextW(hwnd, &mut title) };
            let root =
                String::from_utf16_lossy(&title[..(length.max(0) as usize).min(title.len())]);
            if !root.trim().is_empty() {
                let root_h = HSTRING::from(root.trim());
                // SAFETY: Opens the drive; the shell shows it in Explorer.
                unsafe {
                    let _ = ShellExecuteW(
                        None,
                        w!("open"),
                        PCWSTR(root_h.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: Default handling; destruction releases the window.
        WM_RBUTTONUP | WM_DESTROY => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        // SAFETY: Default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn register_class(hinstance: HINSTANCE) {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    if REGISTERED.set(()).is_ok() {
        let class = WNDCLASSW {
            // Without CS_DBLCLKS the window never sees WM_LBUTTONDBLCLK, only
            // the pair of button-downs, and a double-click would do nothing.
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // SAFETY: Registers the class once for the process.
        unsafe {
            let _ = RegisterClassW(&class);
        }
    }
}

/// The window's pixels: premultiplied BGRA, transparent outside the icon and
/// the label.
fn build_image(icon: HICON, label: &str, width: i32, height: i32, scale: f32) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; (width * height) as usize * 4];
    let mut icon_bottom = height / 6;

    if let Some((pixels, iw, ih)) = icon_pixels(icon) {
        let native = iw.max(1);
        let target = if native >= 48 {
            native
        } else {
            ((native as f32) * scale).round().clamp(16.0, 96.0) as i32
        };
        let scaled = scale_bilinear(&pixels, iw, ih, target, target);
        let icon_x = (width - target).max(0) / 2;
        let icon_y = (height / 10).max(4);
        composite(
            &mut buffer,
            width,
            height,
            &scaled,
            target,
            target,
            icon_x,
            icon_y,
        );
        icon_bottom = icon_y + target;
    }

    // The label, in white under the icon, over the transparent background.
    let gap = (4.0 * f64::from(scale)).round().clamp(2.0, 16.0) as i32;
    let label_top = (icon_bottom + gap).min(height - 8);
    if let Some(coverage) = label_mask(label, width, height, label_top, scale) {
        for index in 0..(width * height) as usize {
            let seen = coverage[index];
            if seen == 0 || buffer[index * 4 + 3] != 0 {
                continue;
            }
            buffer[index * 4] = seen;
            buffer[index * 4 + 1] = seen;
            buffer[index * 4 + 2] = seen;
            buffer[index * 4 + 3] = seen;
        }
    }
    Some(buffer)
}

/// The icon's pixels as straight-alpha BGRA, with its width and height.
fn icon_pixels(icon: HICON) -> Option<(Vec<u8>, i32, i32)> {
    let mut info = ICONINFO::default();
    // SAFETY: Fills `info` from the icon; the bitmaps it hands out are freed here.
    unsafe { GetIconInfo(icon, &mut info).ok()? };
    let color = info.hbmColor;
    let mask = info.hbmMask;
    let mut pixels = Vec::new();
    let mut width = 0;
    let mut height = 0;
    if !color.is_invalid() {
        let mut bitmap = BITMAP::default();
        // SAFETY: Reads the bitmap's dimensions.
        unsafe {
            GetObjectW(
                HGDIOBJ(color.0),
                size_of::<BITMAP>() as i32,
                Some((&raw mut bitmap).cast()),
            );
        }
        width = bitmap.bmWidth.max(1);
        height = bitmap.bmHeight.abs().max(1);
        let mut dib = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        pixels = vec![0u8; (width * height) as usize * 4];
        // SAFETY: `pixels` has room for the rows the call writes. A memory DC
        // is required even for a bitmap: GetDIBits rejects a null one here.
        let mem_dc = unsafe { CreateCompatibleDC(None) };
        let written = unsafe {
            GetDIBits(
                mem_dc,
                color,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut dib,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: The DC is no longer needed.
        unsafe {
            let _ = DeleteDC(mem_dc);
        }
        if written <= 0 {
            width = 0;
            height = 0;
        }
    }
    // SAFETY: The bitmaps from `GetIconInfo` belong to the caller.
    unsafe {
        if !color.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        if !mask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
    }
    (width > 0 && height > 0).then_some((pixels, width, height))
}

/// Bilinear resample of straight-alpha BGRA.
fn scale_bilinear(source: &[u8], sw: i32, sh: i32, dw: i32, dh: i32) -> Vec<u8> {
    if sw == dw && sh == dh {
        return source.to_vec();
    }
    let mut out = vec![0u8; (dw * dh) as usize * 4];
    for y in 0..dh {
        let sy = (((y as f64 + 0.5) * sh as f64 / dh as f64) - 0.5).clamp(0.0, sh as f64 - 1.0);
        let y0 = sy as i32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f64;
        for x in 0..dw {
            let sx = (((x as f64 + 0.5) * sw as f64 / dw as f64) - 0.5).clamp(0.0, sw as f64 - 1.0);
            let x0 = sx as i32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f64;
            for channel in 0..4 {
                let p00 = source[((y0 * sw + x0) * 4 + channel) as usize] as f64;
                let p01 = source[((y0 * sw + x1) * 4 + channel) as usize] as f64;
                let p10 = source[((y1 * sw + x0) * 4 + channel) as usize] as f64;
                let p11 = source[((y1 * sw + x1) * 4 + channel) as usize] as f64;
                let top = p00 * (1.0 - fx) + p01 * fx;
                let bottom = p10 * (1.0 - fx) + p11 * fx;
                out[((y * dw + x) * 4 + channel) as usize] =
                    (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Copies premultiplied `source` into `buffer` at `x`, `y`, clipped to it.
#[allow(clippy::too_many_arguments)]
fn composite(
    buffer: &mut [u8],
    width: i32,
    height: i32,
    source: &[u8],
    sw: i32,
    sh: i32,
    x: i32,
    y: i32,
) {
    for row in 0..sh {
        let dy = y + row;
        if dy < 0 || dy >= height {
            continue;
        }
        for col in 0..sw {
            let dx = x + col;
            if dx < 0 || dx >= width {
                continue;
            }
            let src = ((row * sw + col) * 4) as usize;
            let dst = ((dy * width + dx) * 4) as usize;
            if dst + 3 >= buffer.len() {
                continue;
            }
            let alpha = source[src + 3] as u32;
            buffer[dst] = (source[src] as u32 * alpha / 255) as u8;
            buffer[dst + 1] = (source[src + 1] as u32 * alpha / 255) as u8;
            buffer[dst + 2] = (source[src + 2] as u32 * alpha / 255) as u8;
            buffer[dst + 3] = alpha as u8;
        }
    }
}

/// The label's coverage per pixel (0 outside, 255 inside the glyphs), drawn
/// white-on-black with GDI and read back from the red channel.
fn label_mask(label: &str, width: i32, height: i32, top: i32, scale: f32) -> Option<Vec<u8>> {
    if height - top - 2 < 8 {
        return None;
    }
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: A memory DC and a 32-bit DIB of the window's size.
    let mem_dc = unsafe { CreateCompatibleDC(None) };
    let dib = unsafe {
        CreateDIBSection(
            Some(mem_dc),
            &BITMAPINFO {
                bmiHeader: header,
                ..Default::default()
            },
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
        .ok()?
    };
    if bits.is_null() {
        // SAFETY: Releases the DC.
        unsafe {
            let _ = DeleteDC(mem_dc);
        }
        return None;
    }
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), (width * height) as usize * 4) };
    // Opaque black background, so the red channel is the text coverage.
    for index in (0..pixels.len()).step_by(4) {
        pixels[index] = 0;
        pixels[index + 1] = 0;
        pixels[index + 2] = 0;
        pixels[index + 3] = 255;
    }
    // SAFETY: The DIB is selected into the DC for the text call.
    let previous = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
    let mut coverage = vec![0u8; (width * height) as usize];
    let font_height = ((11.0 * f64::from(scale)) * 96.0 / 72.0)
        .round()
        .clamp(9.0, 96.0) as i32;
    // SAFETY: The system UI font, antialiased, at the display's scale.
    let font = unsafe {
        CreateFontW(
            -font_height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI"),
        )
    };
    if !font.is_invalid() {
        let mut text: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        let mut rect = RECT {
            left: 2,
            top,
            right: width - 2,
            bottom: height - 2,
        };
        // SAFETY: White text, transparent background, drawn into the DIB.
        unsafe {
            let _ = SetTextColor(mem_dc, COLORREF(0x00FF_FFFF));
            let _ = SetBkMode(mem_dc, TRANSPARENT);
            let font_previous = SelectObject(mem_dc, HGDIOBJ(font.0));
            let _ = DrawTextW(
                mem_dc,
                &mut text,
                &mut rect,
                DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if !font_previous.0.is_null() {
                let _ = DeleteObject(font_previous);
            }
            for index in 0..coverage.len() {
                coverage[index] = pixels[index * 4];
            }
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
    if !previous.0.is_null() {
        // SAFETY: Restores and releases the DC's objects.
        unsafe {
            let _ = SelectObject(mem_dc, previous);
            let _ = DeleteObject(HGDIOBJ(dib.0));
            let _ = DeleteDC(mem_dc);
        }
    }
    Some(coverage)
}

/// Shows `image` as the window's layered content.
fn paint(hwnd: HWND, image: &[u8], width: i32, height: i32) -> bool {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: A memory DC and a 32-bit DIB to hold the window's pixels.
    let mem_dc = unsafe { CreateCompatibleDC(None) };
    let dib = match unsafe {
        CreateDIBSection(
            Some(mem_dc),
            &BITMAPINFO {
                bmiHeader: header,
                ..Default::default()
            },
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
    } {
        Ok(dib) => dib,
        Err(_) => {
            // SAFETY: Releases the DC.
            unsafe {
                let _ = DeleteDC(mem_dc);
            }
            return false;
        }
    };
    if bits.is_null() {
        // SAFETY: Releases the DC.
        unsafe {
            let _ = DeleteDC(mem_dc);
        }
        return false;
    }
    // SAFETY: The DIB has room for `image`.
    unsafe {
        std::ptr::copy_nonoverlapping(image.as_ptr(), bits.cast::<u8>(), image.len());
    }
    let previous = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
    let mut rect = RECT::default();
    // SAFETY: The window's own screen position places the layered content.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let destination = POINT {
        x: rect.left,
        y: rect.top,
    };
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let source = POINT::default();
    // SAFETY: The DIB is the window's new layered content.
    let done = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&destination),
            Some(&size),
            Some(mem_dc),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_ok()
    };
    if !previous.0.is_null() {
        // SAFETY: Restores and releases the DC's objects.
        unsafe {
            let _ = SelectObject(mem_dc, previous);
            let _ = DeleteObject(HGDIOBJ(dib.0));
            let _ = DeleteDC(mem_dc);
        }
    }
    done
}
