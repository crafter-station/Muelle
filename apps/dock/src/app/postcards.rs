//! The mascot's daily postcard on screen (see `postcards`): whether it has
//! one to hand over, and the open card.

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Result;
use muelle_shell::{icons::IconImage, log};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
};

use super::App;
use crate::{
    mascot::companion::Spot,
    moments,
    postcards::{
        Card, Mailbox, Scene,
        album::Album,
        finale,
        sheet::{Event, Next},
        window::Postcard,
    },
};

/// Pixelated desktop wallpaper prepared off the UI thread for the golden finale.
static FINALE_SCENE: Mutex<Option<IconImage>> = Mutex::new(None);
static FINALE_LOADING: AtomicBool = AtomicBool::new(false);

fn prefetch_finale_scene(window: isize) {
    if FINALE_LOADING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("muelle-finale-snap".into())
        .spawn(move || {
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    FINALE_LOADING.store(false, Ordering::Release);
                }
            }
            let _reset = Reset;
            let scene = muelle_shell::imagery::wallpaper_preview(window)
                .and_then(|image| finale::pixelate_scene(&image));
            if let Some(scene) = scene {
                *FINALE_SCENE.lock().unwrap_or_else(PoisonError::into_inner) = Some(scene);
            }
        });
    if spawned.is_err() {
        FINALE_LOADING.store(false, Ordering::Release);
    }
}

fn take_or_fallback_finale_scene() -> IconImage {
    FINALE_SCENE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(
            || finale::starry_desktop_scene(muelle_shell::desktop_date::desktop_color()),
        )
}

pub(super) enum Shown {
    /// With the place it shows, where the album opens from it.
    Card(Postcard, Scene),
    /// The secret golden postcard unlocked after collecting every regular/rare card.
    Finale(Postcard),
    Album(Album),
}

#[derive(Default)]
pub(super) struct State {
    /// Read the first time the mascot shows.
    pub(super) mailbox: Option<Mailbox>,
    pub(super) shown: Option<Shown>,
    /// Where the mascot stood, and its scale, while something is open.
    at: Option<(Spot, f32)>,
    /// Armed when the final regular/rare postcard is opened so closing it
    /// launches the dramatic golden envelope surprise.
    finale_pending: bool,
}

impl App {
    /// Whether the mascot carries an unopened card today.
    pub(super) fn postcard_waiting(&mut self) -> bool {
        self.postcards
            .mailbox
            .get_or_insert_with(Mailbox::load)
            .waiting(&moments::today())
    }

    /// The mascot hands its card over, from where it stands.
    pub(super) fn open_postcard(&mut self, spot: Spot, scale: f32) -> Result<()> {
        let today = moments::today();
        self.postcards.at = Some((spot, scale));
        let mailbox = (self.postcards.mailbox).get_or_insert_with(Mailbox::load);
        let card = mailbox.card(&today);
        self.show_postcard(card, super::companion::companion_motion())?;
        // Only once it is on screen to stay: a card that failed comes again.
        let stays =
            matches!(&self.postcards.shown, Some(Shown::Card(card, _)) if card.has_keyboard());
        if stays && let Some(mailbox) = &mut self.postcards.mailbox {
            let unlocked = mailbox.open(&today, card);
            if unlocked {
                self.postcards.finale_pending = true;
                prefetch_finale_scene(self.input.0 as isize);
            }
            if let Err(error) = mailbox.save() {
                log::line(&format!("guardar el buzón de postales: {error:#}"));
            }
        }
        Ok(())
    }

    fn show_finale_postcard(&mut self, motion: bool) -> Result<()> {
        let Some((spot, scale)) = self.postcards.at else {
            return Ok(());
        };
        let today = moments::today();
        let date = self
            .postcards
            .mailbox
            .get_or_insert_with(Mailbox::load)
            .finale_date(&today);
        let scene = take_or_fallback_finale_scene();
        self.clear_for_postcards();
        let shown = Postcard::open_finale(
            &self.gfx,
            date,
            &scene,
            self.config.mascot_character,
            spot,
            screen_at(spot)?,
            scale,
            motion,
        )?;
        self.postcards.shown = Some(Shown::Finale(shown));
        self.suspend_companion();
        Ok(())
    }

    fn show_postcard(&mut self, card: Card, motion: bool) -> Result<()> {
        let Some((spot, scale)) = self.postcards.at else {
            return Ok(());
        };
        self.clear_for_postcards();
        let shown = Postcard::open(
            &self.gfx,
            card,
            self.config.mascot_character,
            spot,
            screen_at(spot)?,
            scale,
            motion,
        )?;
        self.postcards.shown = Some(Shown::Card(shown, card.scene));
        self.suspend_companion();
        Ok(())
    }

    /// The album, next to the mascot.
    pub(super) fn open_postcard_album(&mut self, spot: Spot, scale: f32) -> Result<()> {
        self.postcards.at = Some((spot, scale));
        self.show_postcard_album(None)
    }

    fn show_postcard_album(&mut self, scene: Option<Scene>) -> Result<()> {
        let Some((spot, scale)) = self.postcards.at else {
            return Ok(());
        };
        self.clear_for_postcards();
        let mailbox = (self.postcards.mailbox).get_or_insert_with(Mailbox::load);
        if mailbox.collection_complete() {
            prefetch_finale_scene(self.input.0 as isize);
        }
        let screen = screen_at(spot)?;
        let album = Album::open(&self.gfx, mailbox, scene, spot, screen, scale)?;
        self.postcards.shown = Some(Shown::Album(album));
        self.suspend_companion();
        Ok(())
    }

    /// Whatever was open gives the keyboard back first.
    fn clear_for_postcards(&mut self) {
        self.close_card_popups();
        self.popup_screen = None;
    }

    pub(super) fn close_postcard(&mut self) {
        if self.postcards.shown.take().is_some() {
            self.queue_weather_graphics_trim();
        }
    }

    pub(super) fn handle_postcard_event(&mut self, hwnd: HWND, event: Event) -> Result<()> {
        let (next, scene, was_finale) = match &mut self.postcards.shown {
            Some(Shown::Card(card, scene)) if card.hwnd() == hwnd => {
                (card.handle(&self.gfx, event)?, Some(*scene), false)
            }
            Some(Shown::Finale(card)) if card.hwnd() == hwnd => {
                (card.handle(&self.gfx, event)?, None, true)
            }
            Some(Shown::Album(album)) if album.hwnd() == hwnd => {
                (album.handle(&self.gfx, event)?, None, false)
            }
            _ => return Ok(()),
        };
        match next {
            Next::Stay => return Ok(()),
            Next::Album => {
                if self.postcards.finale_pending {
                    self.postcards.finale_pending = false;
                    return self.show_finale_postcard(super::companion::companion_motion());
                }
                return self.show_postcard_album(scene);
            }
            Next::Show(scene) => {
                let mailbox = self.postcards.mailbox.as_ref();
                if let Some(card) = mailbox.and_then(|mailbox| mailbox.received(scene)) {
                    return self.show_postcard(card, false);
                }
            }
            Next::Finale => {
                return self.show_finale_postcard(super::companion::companion_motion());
            }
            Next::Close => {
                if self.postcards.finale_pending {
                    self.postcards.finale_pending = false;
                    return self.show_finale_postcard(super::companion::companion_motion());
                }
            }
        }
        self.close_postcard();
        if was_finale {
            self.greet_companion();
        }
        self.sync_companion();
        Ok(())
    }
}

fn screen_at(spot: Spot) -> Result<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Reads the monitor at a point into a local structure.
    unsafe {
        let monitor = MonitorFromPoint(spot.at, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).ok()?;
    }
    Ok(info.rcMonitor)
}
