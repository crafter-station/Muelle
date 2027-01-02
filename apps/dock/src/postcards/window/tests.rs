use windows::Win32::{
    Foundation::POINT,
    System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
        DispatcherQueueOptions,
    },
    UI::WindowsAndMessaging::{DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW},
};

use super::*;
use crate::{
    mascot::companion::Toward,
    postcards::{Mailbox, Scene, album::Album, sheet::place},
};

const SCREEN: RECT = RECT {
    left: 0,
    top: 0,
    right: 1920,
    bottom: 1080,
};

#[test]
fn the_window_fits_every_display_with_whole_cells() {
    for (height, scale) in [(768.0, 1.0), (1080.0, 1.0), (1080.0, 1.5), (2160.0, 2.0)] {
        let cell = cell(scale, height * 0.8);
        assert!(cell >= 2.0 && cell.fract() == 0.0, "{height} {scale}");
        assert!(CANVAS.1 * cell <= height * 0.8);
    }
}

#[test]
fn it_opens_over_the_dock_under_the_bar_and_never_off_screen() {
    let size = (400, 560);
    let at = |x, y, toward| {
        let at = POINT { x, y };
        place(Spot { at, toward }, size, SCREEN)
    };
    assert_eq!(at(960, 950, Toward::Up), (760, 390));
    assert_eq!(at(10, 28, Toward::Down), (0, 28));
    assert_eq!(at(1915, 300, Toward::Up), (1520, 0));
    // Beside a side Dock.
    assert_eq!(at(80, 540, Toward::Right), (80, 260));
    assert_eq!(at(1840, 1000, Toward::Left), (1440, 520));
}

#[test]
fn the_opening_ends_when_the_card_takes_clicks() {
    for (start, length) in [GROW, UNSEAL, UNFOLD, LINING, RISE, LEAVE, SETTLE] {
        assert!(start + length <= READY);
    }
}

#[test]
fn korean_words_are_held_together_and_nothing_else_changes() {
    assert_eq!(whole_words("세 개.").replace('\u{2060}', "|"), "세 개|.");
    assert_eq!(whole_words("Wi-Fi가").replace('\u{2060}', "|"), "Wi-Fi|가");
    assert_eq!(whole_words("Ctrl+Z").replace('\u{2060}', "|"), "Ctrl|+Z");
    assert_eq!(whole_words("크리스").matches('\u{2060}').count(), 2);
    for text in ["Machu Picchu", "你的回收站", "جبل فوجي"] {
        assert_eq!(whole_words(text), text);
    }
}

fn pump(time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        let mut message = MSG::default();
        // SAFETY: This thread's own queue.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// With `MUELLE_POSTCARD_HOLD` (milliseconds) each card stays that long, to be
/// captured by its window.
#[test]
#[ignore = "Opens its own windows left of every display; no input or setting changes"]
fn native_postcards_open_turn_and_release_their_windows() -> Result<()> {
    // SAFETY: A queue for this test's own thread.
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let gfx = Gfx::new()?;
    let hold = std::env::var("MUELLE_POSTCARD_HOLD")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis);
    let screen = RECT {
        left: -30_000,
        top: -30_000,
        right: -28_000,
        bottom: -28_800,
    };
    let from = Spot {
        at: POINT {
            x: -29_000,
            y: -29_000,
        },
        toward: Toward::Up,
    };
    let characters = [
        MascotCharacter::Crab,
        MascotCharacter::Cat,
        MascotCharacter::Fox,
        MascotCharacter::Capybara,
        MascotCharacter::Mochi,
        MascotCharacter::Girl,
        MascotCharacter::Santa,
    ];
    let mut card = Mailbox::default().card("2027-05-06");
    for (index, &scene) in Scene::ALL.iter().enumerate() {
        card.scene = scene;
        let character = characters[index % characters.len()];
        let motion = index == 0;
        let mut shown = Postcard::open(&gfx, card, character, from, screen, 1.0, motion)?;
        let hwnd = shown.hwnd();
        let middle = Event::Click(
            (shown.card.left + shown.card.right) as f32 / 2.0,
            (shown.card.top + shown.card.bottom) as f32 / 2.0,
        );
        if motion {
            // Still opening: a click is not lost on the card's place.
            assert!(shown.handle(&gfx, middle)? == Next::Stay && !shown.turned);
            pump(Duration::from_millis(READY + 50));
        }
        pump(hold.unwrap_or(Duration::from_millis(30)));
        assert!(shown.handle(&gfx, Event::Turn)? == Next::Stay && shown.turned);
        // Turned already: the timer does not turn it back.
        assert!(shown.handle(&gfx, Event::Turn)? == Next::Stay && shown.turned);
        pump(hold.unwrap_or(Duration::from_millis(30)));
        assert!(shown.handle(&gfx, middle)? == Next::Stay && !shown.turned);
        assert_eq!(shown.handle(&gfx, Event::Click(1.0, 1.0))?, Next::Close);
        assert_eq!(shown.handle(&gfx, Event::Close)?, Next::Close);
        drop(shown);
        // SAFETY: Only asks whether the handle still names a window.
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    }
    // The album, with some cards still to come.
    let mut mailbox = Mailbox::default();
    for day in 1..=9 {
        let day = format!("2027-05-{day:02}");
        let card = mailbox.card(&day);
        mailbox.open(&day, card);
    }
    let mut album = Album::open(&gfx, &mailbox, None, from, screen, 1.0)?;
    let hwnd = album.hwnd();
    pump(hold.unwrap_or(Duration::from_millis(30)));
    assert_eq!(album.handle(&gfx, Event::Page(1))?, Next::Stay);
    pump(hold.unwrap_or(Duration::from_millis(30)));
    assert_eq!(album.handle(&gfx, Event::Page(-5))?, Next::Stay);
    // The first slot: opens only if that card has come.
    let first = mailbox
        .received(Scene::ALL[0])
        .map_or(Next::Stay, |card| Next::Show(card.scene));
    assert_eq!(album.handle(&gfx, Event::Click(30.0, 60.0))?, first);
    assert_eq!(album.handle(&gfx, Event::Close)?, Next::Close);
    drop(album);
    // SAFETY: Only asks whether the handle still names a window.
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    Ok(())
}

#[test]
#[ignore = "Captures real DWM screenshots and GIF frames of the golden finale"]
fn capture_finale_preview() -> Result<()> {
    use std::io::Write;
    use windows::Win32::{
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY, SelectObject,
        },
        UI::WindowsAndMessaging::{
            GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        },
    };

    let out_dir = std::path::PathBuf::from(
        std::env::var("MUELLE_PREVIEW_DIR")
            .unwrap_or_else(|_| ".".to_owned()),
    );
    std::fs::create_dir_all(&out_dir)?;

    let write_png = |path: &std::path::Path, w: u32, h: u32, bgra: &[u8]| -> Result<()> {
        let mut rgba = Vec::with_capacity(bgra.len());
        for px in bgra.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgba)?;
        Ok(())
    };

    let grab_rect = |rect: RECT| -> Result<(u32, u32, Vec<u8>)> {
        let w = (rect.right - rect.left).max(1);
        let h = (rect.bottom - rect.top).max(1);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        // SAFETY: Captures a small on-screen rectangle from the desktop compositor.
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(mem_dc, dib.into());
            let _ = BitBlt(mem_dc, 0, 0, w, h, Some(screen_dc), rect.left, rect.top, SRCCOPY);
            if !bits.is_null() {
                std::ptr::copy_nonoverlapping(bits.cast::<u8>(), buf.as_mut_ptr(), buf.len());
            }
            SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
        }
        Ok((w as u32, h as u32, buf))
    };

    // SAFETY: A queue for this test's own thread.
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let gfx = Gfx::new()?;
    let screen = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let from = Spot {
        at: POINT { x: 420, y: 740 },
        toward: Toward::Up,
    };
    // Prepare the backdrop sheet slightly larger than the postcard window.
    let pad = 24.0;
    let c = cell(1.0, (screen.bottom - screen.top) as f32 * 0.8);
    let card_w = CANVAS.0 * c;
    let card_h = CANVAS.1 * c;
    let bg_spot = Spot {
        at: POINT {
            x: from.at.x,
            y: from.at.y + pad as i32,
        },
        toward: Toward::Up,
    };
    let mut backdrop = Sheet::new(&gfx, bg_spot, (card_w + 2.0 * pad, card_h + 2.0 * pad), screen)?;
    let bg_sprite = gfx.compositor.CreateSpriteVisual()?;
    let bg_brush = gfx.compositor.CreateColorBrushWithColor(Color {
        A: 255,
        R: 20,
        G: 24,
        B: 36,
    })?;
    bg_sprite.SetBrush(&bg_brush)?;
    bg_sprite.SetSize(Vector2::new(card_w + 2.0 * pad, card_h + 2.0 * pad))?;
    backdrop.root.Children()?.InsertAtTop(&bg_sprite)?;
    backdrop.show();

    let scene = muelle_shell::imagery::wallpaper_preview(backdrop.hwnd.0 as isize)
        .and_then(|img| finale::pixelate_scene(&img))
        .unwrap_or_else(|| finale::starry_desktop_scene(muelle_shell::desktop_date::desktop_color()));

    let mut shown = Postcard::open_finale(
        &gfx,
        (2027, 1, 2),
        &scene,
        MascotCharacter::Crab,
        from,
        screen,
        1.0,
        true,
    )?;
    // Place the backdrop right behind the postcard window.
    let mut rect = RECT::default();
    // SAFETY: Our own live windows.
    unsafe {
        let _ = SetWindowPos(
            shown.hwnd(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = SetWindowPos(
            backdrop.hwnd,
            Some(shown.hwnd()),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = GetWindowRect(backdrop.hwnd, &mut rect);
    }

    let raw_path = out_dir.join("finale_demo.bgra");
    let mut raw = std::io::BufWriter::new(std::fs::File::create(&raw_path)?);
    let mut frame_size = (0u32, 0u32);
    let start = Instant::now();
    let total_frames = 155u32; // ~6.2s at 25 fps
    let mut turned = false;
    let mut saved_front = false;
    let mut saved_back = false;

    for i in 0..total_frames {
        let target = Duration::from_millis(u64::from(i) * 40);
        while start.elapsed() < target {
            pump(Duration::from_millis(5));
        }
        let elapsed_ms = start.elapsed().as_millis() as u64;
        if !turned && elapsed_ms >= 3500 {
            let _ = shown.handle(&gfx, Event::Turn);
            turned = true;
        }
        let (w, h, data) = grab_rect(rect)?;
        frame_size = (w, h);
        raw.write_all(&data)?;
        if !saved_front && elapsed_ms >= 2950 {
            write_png(&out_dir.join("finale-front.png"), w, h, &data)?;
            saved_front = true;
        }
        if !saved_back && elapsed_ms >= 4400 {
            write_png(&out_dir.join("finale-back.png"), w, h, &data)?;
            saved_back = true;
        }
    }
    raw.flush()?;
    drop(shown);
    drop(backdrop);

    // Now capture the completed Album with the golden crown badge.
    let mut mailbox = Mailbox::default();
    for (idx, &s) in crate::postcards::COMMON
        .iter()
        .chain(crate::postcards::RARE)
        .enumerate()
    {
        let day = format!("2027-05-{:02}", (idx % 28) + 1);
        let card = crate::postcards::card_of(s, &day);
        mailbox.open(&day, card);
    }
    let album = Album::open(&gfx, &mailbox, None, from, screen, 1.0)?;
    let mut a_rect = RECT::default();
    // SAFETY: Our own live album window.
    unsafe {
        let _ = GetWindowRect(album.hwnd(), &mut a_rect);
    }
    let aw = (a_rect.right - a_rect.left) as f32;
    let ah = (a_rect.bottom - a_rect.top) as f32;
    let mut a_bg = Sheet::new(
        &gfx,
        Spot {
            at: POINT {
                x: from.at.x,
                y: from.at.y + pad as i32,
            },
            toward: Toward::Up,
        },
        (aw + 2.0 * pad, ah + 2.0 * pad),
        screen,
    )?;
    let abg_sprite = gfx.compositor.CreateSpriteVisual()?;
    let abg_brush = gfx.compositor.CreateColorBrushWithColor(Color {
        A: 255,
        R: 20,
        G: 24,
        B: 36,
    })?;
    abg_sprite.SetBrush(&abg_brush)?;
    abg_sprite.SetSize(Vector2::new(aw + 2.0 * pad, ah + 2.0 * pad))?;
    a_bg.root.Children()?.InsertAtTop(&abg_sprite)?;
    a_bg.show();
    let mut bg_rect = RECT::default();
    // SAFETY: Place backdrop behind album.
    unsafe {
        let _ = SetWindowPos(
            album.hwnd(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = SetWindowPos(
            a_bg.hwnd,
            Some(album.hwnd()),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = GetWindowRect(a_bg.hwnd, &mut bg_rect);
    }
    pump(Duration::from_millis(250));
    let (w, h, data) = grab_rect(bg_rect)?;
    write_png(&out_dir.join("finale-album.png"), w, h, &data)?;
    drop(album);
    drop(a_bg);
    println!("PREVIEW_SIZE={}x{}", frame_size.0, frame_size.1);
    Ok(())
}
