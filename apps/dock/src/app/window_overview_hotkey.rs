//! Opt-in shortcut. Windows may map a touchpad gesture to this key itself.
use muelle_config::{Config, Hotkey, MOD_ALT, MOD_CONTROL, MOD_SHIFT};
use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{
        MOD_ALT as WIN_ALT, MOD_CONTROL as WIN_CONTROL, MOD_NOREPEAT, MOD_SHIFT as WIN_SHIFT,
        RegisterHotKey, UnregisterHotKey,
    },
};

const SHORTCUT: Hotkey = Hotkey {
    modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT,
    key: 0x78,
}; // F9
static STATUS: AtomicU8 = AtomicU8::new(0);

pub(super) fn status() -> u8 {
    STATUS.load(Ordering::Relaxed)
}

fn should_claim(config: &Config) -> bool {
    config.window_overview_shortcut
        && !(config.search.spotlight() && config.search.shortcut() == SHORTCUT)
}

pub(super) fn sync(window: HWND, config: &Config) {
    // SAFETY: Both calls use the Dock's own window, from its UI thread.
    unsafe {
        let _ = UnregisterHotKey(Some(window), super::GESTURE_HOTKEY_ID);
    }
    STATUS.store(0, Ordering::Relaxed);
    if !should_claim(config) {
        if config.window_overview_shortcut {
            STATUS.store(2, Ordering::Relaxed);
            muelle_shell::log::line("vista de ventanas: el atajo coincide con la búsqueda");
        }
        return;
    }
    if unsafe {
        RegisterHotKey(
            Some(window),
            super::GESTURE_HOTKEY_ID,
            WIN_CONTROL | WIN_ALT | WIN_SHIFT | MOD_NOREPEAT,
            SHORTCUT.key,
        )
    }
    .is_err()
    {
        STATUS.store(2, Ordering::Relaxed);
        muelle_shell::log::line("vista de ventanas: atajo Ctrl+Alt+Shift+F9 no disponible");
    } else {
        STATUS.store(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_is_opt_in_and_search_takes_priority() {
        let mut config = Config::default();
        assert!(!should_claim(&config));
        config.window_overview_shortcut = true;
        assert!(should_claim(&config));
        config.search.enabled = true;
        config.search.hotkey = "Ctrl+Alt+Shift+F9".into();
        assert!(!should_claim(&config));
        config.search.enabled = false;
        assert!(should_claim(&config));
    }
}
