//! The status icons' menus: where the sound goes, the power mode, and the apps
//! using the camera or the microphone, as macOS's menu bar offers them. The
//! taskbar's own flyouts are hidden with the taskbar.

use muelle_shell::capture::Device;
use windows::Win32::Foundation::POINT;

use super::{Action, HEIGHT, MenuBar};

/// A status icon with a menu of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusMenu {
    /// The output and input devices.
    Sound,
    /// The power mode.
    Power,
    /// The user's phrases.
    Quotes,
    /// The apps using the camera or the microphone.
    Capture(Device),
}

impl MenuBar {
    /// The status icon with a menu under `x`, `y` on the bar, and where its
    /// menu hangs: centred under the icon, below the bar.
    pub fn status_menu_at(&self, x: f32, y: f32) -> Option<(StatusMenu, POINT)> {
        if y < 0.0 || y >= HEIGHT * self.look.as_ref().map_or(1.0, |look| look.scale) {
            return None;
        }
        let x = self.capture_motion.settled(x);
        self.zones
            .iter()
            .find(|(left, right, _)| x >= *left && x < *right)
            .and_then(|(left, right, action)| {
                let menu = match action {
                    Action::Sound => StatusMenu::Sound,
                    Action::Power => StatusMenu::Power,
                    Action::Quote => StatusMenu::Quotes,
                    Action::Camera => StatusMenu::Capture(Device::Camera),
                    Action::Microphone => StatusMenu::Capture(Device::Microphone),
                    _ => return None,
                };
                Some((
                    menu,
                    POINT {
                        x: self.bounds.left + ((left + right) * 0.5) as i32,
                        y: self.bounds.bottom + (6.0 * self.scale).round() as i32,
                    },
                ))
            })
    }
}
