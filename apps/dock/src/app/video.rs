//! The video background (`crate::video_wallpaper`): started and ended with the
//! wallpaper Windows has, and paused while nobody can see it. Looked at only
//! on window, power and display events, once things settle.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use muelle_shell::{system, tracker, video_wallpaper};
use windows::Win32::{Foundation::HWND, Foundation::RECT, UI::WindowsAndMessaging::SetTimer};

use super::App;
use crate::video_wallpaper::Player;

pub(super) const TIMER: usize = super::VIDEO_TIMER;
/// Long enough for a window to finish maximizing.
const DELAY_MS: u32 = 250;
/// A look is on its way. Postponing it on every event would starve it while
/// a window keeps reporting changes.
static PENDING: AtomicBool = AtomicBool::new(false);

/// Whether a window hides the background of every display. A maximized one
/// counts although the Dock and the bar leave a strip of it in sight.
fn all_covered(screens: &[RECT], windows: &[(RECT, bool)]) -> bool {
    !screens.is_empty()
        && screens.iter().all(|screen| {
            windows.iter().any(|(rect, maximized)| {
                let middle = (
                    rect.left + (rect.right - rect.left) / 2,
                    rect.top + (rect.bottom - rect.top) / 2,
                );
                let here = middle.0 >= screen.left
                    && middle.0 < screen.right
                    && middle.1 >= screen.top
                    && middle.1 < screen.bottom;
                let whole = rect.left <= screen.left
                    && rect.top <= screen.top
                    && rect.right >= screen.right
                    && rect.bottom >= screen.bottom;
                whole || (*maximized && here)
            })
        })
}

impl App {
    pub(super) fn schedule_video(&self) {
        // Never from tests: it would play on the real desktop.
        if !cfg!(test) && !PENDING.swap(true, Ordering::Relaxed) {
            // SAFETY: A timer on our own window.
            unsafe {
                SetTimer(Some(self.input), TIMER, DELAY_MS, None);
            }
        }
    }

    /// Explorer restarted and took the video's window with it.
    pub(super) fn restart_video(&mut self) {
        self.video = None;
        self.schedule_video();
    }

    pub(super) fn update_video(&mut self) -> Result<()> {
        PENDING.store(false, Ordering::Relaxed);
        let Some(video) = video_wallpaper::current() else {
            self.video = None;
            return Ok(());
        };
        let screens: Vec<RECT> = system::monitors()
            .into_iter()
            .map(|monitor| monitor.screen)
            .collect();
        // One that ended by itself cannot play here: trying again on every
        // window change would not help. The still picture stays.
        if !self
            .video
            .as_ref()
            .is_some_and(|player| player.plays(&video))
        {
            self.video = Some(Player::start(video, screens.clone())?);
        }
        let windows: Vec<(RECT, bool)> = self
            .windows
            .iter()
            .filter(|window| !window.minimized && !tracker::is_cloaked(HWND(window.hwnd as *mut _)))
            .filter_map(|window| tracker::screen_rect(window.hwnd))
            .collect();
        let playing = !self.session_locked()
            && !system::energy_saver_on()
            && !all_covered(&screens, &windows);
        if let Some(player) = &mut self.video {
            player.update(playing, screens);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn the_video_rests_only_with_every_display_covered() {
        let one = rect(0, 0, 1920, 1080);
        let two = rect(1920, 0, 3840, 1080);
        let maximized = (rect(-8, 24, 1928, 1000), true);
        let game = (two, false);
        let small = (rect(100, 100, 900, 700), false);
        assert!(all_covered(&[one], &[small, maximized]));
        assert!(!all_covered(&[one], &[small]));
        assert!(!all_covered(&[one, two], &[maximized]));
        assert!(all_covered(&[one, two], &[maximized, game]));
        assert!(!all_covered(&[], &[maximized]));
    }
}
