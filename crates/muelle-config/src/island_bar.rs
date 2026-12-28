//! Settings for the island used as an alternative top bar.
//!
//! These fields mirror the island runtime's own TOML configuration section by
//! section, so Muelle can write one TOML file from its JSON config and let the
//! island reload it live. Kept in its own module so the island's settings can
//! evolve without touching the rest of Muelle's configuration.

use serde::{Deserialize, Serialize};

use crate::Language;

/// The island's language always comes from Muelle's own language setting.
pub fn island_language_code(language: Language) -> &'static str {
    match language {
        Language::Es => "es",
        Language::En => "en",
        Language::Fr => "fr",
        Language::De => "de",
        Language::Zh => "zh",
        Language::ZhTw => "zh-TW",
        Language::Hi => "hi",
        Language::Ar => "ar",
        Language::Bn => "bn",
        Language::Pt => "pt",
        Language::Ru => "ru",
        Language::Ko => "ko",
        Language::Fa => "fa",
        Language::Tr => "tr",
        Language::Auto => "system",
    }
}

/// Tabs the expanded island can show, in its usual order.
pub const ISLAND_PANELS: [&str; 10] = [
    "music",
    "ai",
    "todo",
    "notes",
    "wallpapers",
    "tools",
    "shelf",
    "screentime",
    "notifications",
    "controls",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandGeneral {
    pub start_with_windows: bool,
    pub show_tray_icon: bool,
    pub follow: String,
    pub fixed_monitor: Option<String>,
    pub language: String,
    pub windows_accent: bool,
}

impl Eq for IslandGeneral {}

impl Default for IslandGeneral {
    fn default() -> Self {
        Self {
            start_with_windows: true,
            show_tray_icon: true,
            follow: "follow".into(),
            fixed_monitor: None,
            language: "system".into(),
            windows_accent: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandGeometry {
    pub shape: String,
    pub collapsed_w: f32,
    pub collapsed_h: f32,
    pub expanded_w: f32,
    pub expanded_h: f32,
    pub radius_collapsed: f32,
    pub radius_expanded: f32,
    pub top_offset: f32,
    pub collapse_delay_ms: u32,
    pub open_on: String,
    pub key: String,
    pub hover_delay_ms: u32,
    pub hide_in_fullscreen: bool,
    pub fullscreen_clock: bool,
    pub dodge: String,
    pub idle: String,
    pub clock_date: String,
    pub slim_w: f32,
    pub slim_h: f32,
    pub solid: bool,
    pub opacity: Option<f32>,
    pub music_line: bool,
    pub music_title: bool,
    pub reserve: bool,
    pub clock_size: f32,
}

impl Eq for IslandGeometry {}

impl Default for IslandGeometry {
    fn default() -> Self {
        Self {
            shape: "hanging".into(),
            collapsed_w: 200.0,
            collapsed_h: 34.0,
            expanded_w: 560.0,
            expanded_h: 260.0,
            radius_collapsed: 17.0,
            radius_expanded: 28.0,
            top_offset: 8.0,
            collapse_delay_ms: 350,
            open_on: "hover".into(),
            key: "off".into(),
            hover_delay_ms: 250,
            hide_in_fullscreen: true,
            fullscreen_clock: false,
            dodge: "slim".into(),
            idle: "clock".into(),
            clock_date: "day".into(),
            slim_w: 120.0,
            slim_h: 6.0,
            solid: false,
            opacity: None,
            music_line: false,
            music_title: false,
            reserve: false,
            clock_size: 100.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandPopups {
    pub volume: bool,
    pub mic: bool,
    pub caps_lock: bool,
    pub brightness: bool,
    pub bluetooth: bool,
    pub bluetooth_gone: bool,
    pub notifications: bool,
    pub wifi: bool,
    pub duration_ms: u32,
}

impl Default for IslandPopups {
    fn default() -> Self {
        Self {
            volume: true,
            mic: true,
            caps_lock: true,
            brightness: true,
            bluetooth: true,
            bluetooth_gone: false,
            notifications: true,
            wifi: false,
            duration_ms: 1500,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandMusic {
    pub lyrics: bool,
    pub closed_lyrics: bool,
    pub tint: bool,
    pub player: String,
    pub icons_only: bool,
    pub clock: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandNotifications {
    pub enabled: bool,
    pub muted_apps: Vec<String>,
    pub without_banners: bool,
}

impl Default for IslandNotifications {
    fn default() -> Self {
        Self {
            enabled: true,
            muted_apps: Vec::new(),
            without_banners: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandWallpapers {
    pub daily: bool,
    pub from: String,
}

impl Default for IslandWallpapers {
    fn default() -> Self {
        Self {
            daily: false,
            from: "calm".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandScreenshots {
    pub key: String,
    pub copy: bool,
}

impl Default for IslandScreenshots {
    fn default() -> Self {
        Self {
            key: "ctrl+printscreen".into(),
            copy: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandAiApp {
    pub name: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandAi {
    pub hidden: Vec<String>,
    pub order: Vec<String>,
    pub apps: Vec<IslandAiApp>,
}

/// All settings of the island bar. Missing fields take their default values,
/// so existing Muelle config files keep working.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandBarSettings {
    pub general: IslandGeneral,
    pub island: IslandGeometry,
    pub theme: String,
    pub panels: Vec<String>,
    pub panels_version: u32,
    pub popups: IslandPopups,
    pub music: IslandMusic,
    pub notifications: IslandNotifications,
    pub wallpapers: IslandWallpapers,
    pub screenshots: IslandScreenshots,
    pub ai: IslandAi,
}

impl Default for IslandBarSettings {
    fn default() -> Self {
        Self {
            general: IslandGeneral::default(),
            island: IslandGeometry::default(),
            theme: "glass".into(),
            panels: ISLAND_PANELS.map(String::from).to_vec(),
            panels_version: 0,
            popups: IslandPopups::default(),
            music: IslandMusic::default(),
            notifications: IslandNotifications::default(),
            wallpapers: IslandWallpapers::default(),
            screenshots: IslandScreenshots::default(),
            ai: IslandAi::default(),
        }
    }
}

impl IslandBarSettings {
    /// Renders as the TOML the island runtime reads on startup and live reload.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string(self)
    }
}

/// Where the island keeps its own files: inside Muelle's AppData folder.
pub fn island_data_dir() -> std::path::PathBuf {
    let mut dir = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.push("Muelle");
    dir.push("island");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_produce_valid_island_toml() {
        let text = IslandBarSettings::default().to_toml().unwrap_or_default();
        assert!(text.contains("[general]"));
        assert!(text.contains("[island]"));
        assert!(text.contains("[popups]"));
        assert!(text.contains("start_with_windows = true"));
        assert!(text.contains("collapsed_w = 200.0"));
    }

    #[test]
    fn island_language_follows_muelle() {
        assert_eq!(island_language_code(Language::Auto), "system");
        assert_eq!(island_language_code(Language::ZhTw), "zh-TW");
        assert_eq!(island_language_code(Language::Fa), "fa");
        for (language, code) in [
            (Language::Es, "es"),
            (Language::En, "en"),
            (Language::Fr, "fr"),
            (Language::De, "de"),
            (Language::Zh, "zh"),
            (Language::ZhTw, "zh-TW"),
            (Language::Hi, "hi"),
            (Language::Ar, "ar"),
            (Language::Bn, "bn"),
            (Language::Pt, "pt"),
            (Language::Ru, "ru"),
            (Language::Ko, "ko"),
            (Language::Fa, "fa"),
            (Language::Tr, "tr"),
        ] {
            assert_eq!(island_language_code(language), code);
        }
    }

    #[test]
    fn settings_round_trip_through_json() {
        let s = IslandBarSettings::default();
        let json = serde_json::to_string(&s).unwrap_or_default();
        assert!(serde_json::from_str::<IslandBarSettings>(&json).is_ok_and(|back| back == s));
    }
}
