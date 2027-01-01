//! The launcher's live desktop mirror, driven by the overview's own clock.
//! The real application windows stay in place behind it throughout the flight.

use muelle_search::WallpaperMirror;
use windows::Win32::Foundation::{HWND, RECT};

pub(crate) struct Backdrop {
    mirror: WallpaperMirror,
    placement: Option<(HWND, RECT)>,
    alpha: u8,
}

impl Backdrop {
    /// The caller keeps its darker translucent shade when Explorer or DWM
    /// cannot supply a live desktop. No wallpaper files are read on this path.
    pub(crate) fn new(front: HWND, screen: RECT) -> Option<Self> {
        if screen.left >= screen.right || screen.top >= screen.bottom {
            return None;
        }
        Some(Self {
            mirror: WallpaperMirror::new(screen)?,
            placement: Some((front, screen)),
            alpha: 0,
        })
    }

    pub(crate) fn update(&mut self, opacity: f32) {
        // Wait until the overview itself has joined the topmost band. Never
        // raise either window on later frames, or we could cover the Dock.
        if let Some((front, screen)) = self.placement.take() {
            self.mirror.place(front, screen);
        }
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if alpha != self.alpha {
            self.mirror.set_alpha(alpha);
            self.alpha = alpha;
        }
    }
}
