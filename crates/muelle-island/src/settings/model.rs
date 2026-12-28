//! What the Settings window shows: pages of rows, each bound to one config
//! key. Pure data plus the small maths the window needs.

use std::ops::Range;

use crate::config::{
    Backdrop, ClockDate, Config, Dodge, FollowMode, Idle, OpenOn, PANELS, Rgba, Shape, with_panel,
};
use crate::i18n::Lang;
use crate::layout::{OPEN_WIDTH_MIN, SLIM_H_MAX, SLIM_H_MIN};
use crate::panels::PanelId;
use crate::window::hotkeys::Hotkey;

/// What to say about a tab besides its name.
fn panel_words(id: PanelId) -> &'static str {
    match id {
        PanelId::ScreenTime => k!("Off: nothing is counted. It never leaves your PC."),
        _ => "",
    }
}

const SHOT_KEYS: &[(&str, &str)] = &[
    ("ctrl+printscreen", k!("Ctrl+Print Screen")),
    ("ctrl+shift+s", k!("Ctrl+Shift+S")),
    ("off", k!("Off")),
];
const ISLAND_KEYS: &[(&str, &str)] = &[
    ("alt+`", k!("Alt+`")),
    ("ctrl+shift+space", k!("Ctrl+Shift+Space")),
    ("off", k!("Off")),
];

/// Which of `options` is in use; none when config.toml has other keys.
fn chosen_key(options: &'static [(&'static str, &'static str)], key: Hotkey) -> &'static str {
    options
        .iter()
        .find(|(v, _)| key.is(v))
        .map_or("", |(v, _)| v)
}

pub enum Control {
    Toggle {
        table: &'static str,
        key: &'static str,
        get: fn(&Config) -> bool,
    },
    Choice {
        table: &'static str,
        key: &'static str,
        options: &'static [(&'static str, &'static str)],
        get: fn(&Config) -> &'static str,
    },
    Slider {
        table: &'static str,
        key: &'static str,
        min: f32,
        max: f32,
        step: f32,
        unit: &'static str,
        get: fn(&Config) -> f32,
    },
    /// One tab on or off (the top-level `panels` list).
    Panel(&'static str),
    /// Theme cards with colour swatches (top-level `theme`).
    Themes,
    /// Muted apps as chips; × unmutes.
    Muted,
    /// Data folder path and buttons.
    DataFolder,
    /// The AI tab's assistants, each shown or hidden; the user's own with × (#27).
    AiAssistants,
    /// Assistants found on this PC, and Paste link.
    AiAdd,
    /// The music player the island follows.
    Player,
    /// The languages as chips (`general.language`).
    Language,
}

pub struct Row {
    pub label: &'static str,
    pub desc: &'static str,
    pub control: Control,
    /// Starts a new card, apart from the rows above.
    pub apart: bool,
}

impl Row {
    /// The same row, at the top of a card of its own.
    fn apart(self) -> Row {
        Row {
            apart: true,
            ..self
        }
    }
}

impl Control {
    /// A switch: pressing anywhere on its row flips it.
    pub fn flips(&self) -> bool {
        matches!(self, Control::Toggle { .. } | Control::Panel(_))
    }

    /// Shows more than one line of things, so it has a card to itself.
    pub fn is_block(&self) -> bool {
        matches!(
            self,
            Control::Themes
                | Control::Muted
                | Control::DataFolder
                | Control::Language
                | Control::AiAssistants
                | Control::AiAdd
                | Control::Player
        )
    }
}

pub struct Page {
    pub title: &'static str,
    pub glyph: char,
    /// One line under the page's title.
    pub subtitle: &'static str,
    /// Behind the page's icon in the sidebar.
    pub colour: Rgba,
    pub rows: Vec<Row>,
}

fn row(label: &'static str, desc: &'static str, control: Control) -> Row {
    Row {
        label,
        desc,
        control,
        apart: false,
    }
}

/// Which rows share a card: a block control has one to itself, the tabs
/// switched on and off share one, and a row marked apart starts a new one.
pub fn cards(rows: &[Row]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let joins = i > 0 && {
            let prev = &rows[i - 1];
            let tab = |c: &Control| matches!(c, Control::Panel(_));
            !r.apart
                && !r.control.is_block()
                && !prev.control.is_block()
                && tab(&r.control) == tab(&prev.control)
        };
        match out.last_mut() {
            Some(card) if joins => card.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

fn toggle(table: &'static str, key: &'static str, get: fn(&Config) -> bool) -> Control {
    Control::Toggle { table, key, get }
}

#[allow(clippy::too_many_arguments)]
fn slider(
    table: &'static str,
    key: &'static str,
    min: f32,
    max: f32,
    step: f32,
    unit: &'static str,
    get: fn(&Config) -> f32,
) -> Control {
    Control::Slider {
        table,
        key,
        min,
        max,
        step,
        unit,
        get,
    }
}

pub fn pages() -> Vec<Page> {
    vec![
        Page {
            title: k!("General"),
            glyph: '\u{E713}',
            subtitle: k!("Startup and where the island shows"),
            colour: Rgba(0x8A, 0x8F, 0x98, 0xFF),
            rows: vec![
                row(
                    k!("Start with Windows"),
                    k!("Open Muelle when you sign in"),
                    toggle("general", "start_with_windows", |c| {
                        c.general.start_with_windows
                    }),
                ),
                row(
                    k!("Show tray icon"),
                    k!("Without it, right-click the island for Settings and Quit"),
                    toggle("general", "show_tray_icon", |c| c.general.show_tray_icon),
                ),
                row(
                    k!("Screen"),
                    k!("Which monitor shows the island"),
                    Control::Choice {
                        table: "general",
                        key: "follow",
                        options: &[
                            ("follow", k!("Follow mouse")),
                            ("primary", k!("Main screen")),
                            ("other", k!("Other screen")),
                        ],
                        get: |c| match c.general.follow {
                            FollowMode::Primary => "primary",
                            FollowMode::Other => "other",
                            _ => "follow",
                        },
                    },
                )
                .apart(),
                row(
                    k!("Hide in fullscreen"),
                    k!("Games and videos get the whole screen"),
                    toggle("island", "hide_in_fullscreen", |c| {
                        c.island.hide_in_fullscreen
                    }),
                ),
                row(
                    k!("Always show clock in fullscreen"),
                    k!("Keeps the clock pill visible even when a fullscreen app is open"),
                    toggle("island", "fullscreen_clock", |c| c.island.fullscreen_clock),
                ),
                row(
                    k!("Over maximised windows"),
                    k!("Shrink to a thin line so it never covers tabs"),
                    Control::Choice {
                        table: "island",
                        key: "dodge",
                        options: &[("slim", k!("Thin line")), ("off", k!("Keep pill"))],
                        get: |c| {
                            if c.island.dodge == Dodge::Slim {
                                "slim"
                            } else {
                                "off"
                            }
                        },
                    },
                ),
                row(
                    k!("Keep room for the island"),
                    k!("Maximised and snapped windows stop below it"),
                    toggle("island", "reserve", |c| c.island.reserve),
                ),
                row(
                    k!("Thin line thickness"),
                    k!("How thick the line is over maximised windows"),
                    slider("island", "slim_h", SLIM_H_MIN, SLIM_H_MAX, 1.0, "", |c| {
                        c.island.slim_h.clamp(SLIM_H_MIN, SLIM_H_MAX)
                    }),
                ),
                row(
                    k!("When nothing is playing"),
                    k!("What the closed island shows"),
                    Control::Choice {
                        table: "island",
                        key: "idle",
                        options: &[
                            ("clock", k!("Clock")),
                            ("line", k!("Thin line")),
                            ("pill", k!("Empty pill")),
                            ("hidden", k!("Hidden")),
                        ],
                        get: |c| match c.island.idle {
                            Idle::Clock => "clock",
                            Idle::Line => "line",
                            Idle::Pill => "pill",
                            Idle::Hidden => "hidden",
                        },
                    },
                )
                .apart(),
                row(
                    k!("Date on the island's clock"),
                    k!("Shown beside the time; Windows means your short date"),
                    Control::Choice {
                        table: "island",
                        key: "clock_date",
                        options: &[
                            ("none", k!("Off")),
                            ("weekday", k!("Weekday")),
                            ("day", k!("Day and month")),
                            ("short", k!("Windows")),
                            ("iso", "2026-12-31"),
                        ],
                        get: |c| match c.island.clock_date {
                            ClockDate::None => "none",
                            ClockDate::Weekday => "weekday",
                            ClockDate::Day => "day",
                            ClockDate::Short => "short",
                            ClockDate::Iso => "iso",
                        },
                    },
                ),
                row(
                    k!("Thin line while music plays"),
                    k!("The closed island stays a thin line; hover it to see the music"),
                    toggle("island", "music_line", |c| c.island.music_line),
                ),
                row(
                    k!("Song title on the closed island"),
                    k!("Wider while music plays, with the title and artist beside the cover"),
                    toggle("island", "music_title", |c| c.island.music_title),
                ),
                row(
                    k!("Language"),
                    k!("Of the words in the island, the dock and Settings"),
                    Control::Language,
                ),
            ],
        },
        Page {
            title: k!("Appearance"),
            glyph: '\u{E790}',
            subtitle: k!("Theme, shape and size of the island"),
            colour: Rgba(0xC9, 0x4F, 0xE0, 0xFF),
            rows: vec![
                row(k!("Theme"), k!("Colours of the island"), Control::Themes),
                row(
                    k!("Windows accent colour"),
                    k!("Themes without an accent of their own use it, and follow when it changes"),
                    toggle("general", "windows_accent", |c| c.general.windows_accent),
                ),
                row(
                    k!("Opacity"),
                    k!("Lower shows more of what is behind the island and the dock"),
                    slider(
                        "island",
                        "opacity",
                        crate::config::OPACITY_MIN,
                        100.0,
                        5.0,
                        "%",
                        |c| c.active_theme().opacity(),
                    ),
                ),
                row(
                    k!("Solid when closed"),
                    k!("Windows behind don't show through; music colours still do"),
                    toggle("island", "solid", |c| c.island.solid),
                ),
                row(
                    k!("Shape"),
                    k!("Hanging joins the top edge like a laptop notch"),
                    Control::Choice {
                        table: "island",
                        key: "shape",
                        options: &[("hanging", k!("Hanging")), ("floating", k!("Floating"))],
                        get: |c| {
                            if c.island.shape == Shape::Hanging {
                                "hanging"
                            } else {
                                "floating"
                            }
                        },
                    },
                ),
                row(
                    k!("Closed width"),
                    "",
                    slider("island", "collapsed_w", 140.0, 320.0, 2.0, "", |c| {
                        c.island.collapsed_w
                    }),
                )
                .apart(),
                row(
                    k!("Closed height"),
                    "",
                    slider("island", "collapsed_h", 26.0, 44.0, 1.0, "", |c| {
                        c.island.collapsed_h
                    }),
                ),
                row(
                    k!("Clock size"),
                    "",
                    slider(
                        "island",
                        "clock_size",
                        crate::config::CLOCK_SIZE_MIN,
                        crate::config::CLOCK_SIZE_MAX,
                        5.0,
                        "%",
                        |c| c.island.clock_size,
                    ),
                ),
                row(
                    k!("Open width"),
                    "",
                    slider(
                        "island",
                        "expanded_w",
                        OPEN_WIDTH_MIN,
                        800.0,
                        10.0,
                        "",
                        |c| c.island.expanded_w,
                    ),
                ),
                row(
                    k!("Open height"),
                    "",
                    slider("island", "expanded_h", 200.0, 400.0, 10.0, "", |c| {
                        c.island.expanded_h
                    }),
                ),
                row(
                    k!("Closed corners"),
                    "",
                    slider("island", "radius_collapsed", 4.0, 22.0, 1.0, "", |c| {
                        c.island.radius_collapsed
                    }),
                )
                .apart(),
                row(
                    k!("Open corners"),
                    "",
                    slider("island", "radius_expanded", 12.0, 40.0, 1.0, "", |c| {
                        c.island.radius_expanded
                    }),
                ),
                row(
                    k!("Gap from top"),
                    k!("Floating shape only"),
                    slider("island", "top_offset", 0.0, 24.0, 1.0, "", |c| {
                        c.island.top_offset
                    }),
                ),
            ],
        },
        Page {
            title: k!("Behaviour"),
            glyph: '\u{E916}',
            subtitle: k!("How quickly the island opens and closes"),
            colour: Rgba(0xF5, 0x82, 0x2A, 0xFF),
            rows: vec![
                row(
                    k!("Open island"),
                    k!("Point at the closed island, or click it"),
                    Control::Choice {
                        table: "island",
                        key: "open_on",
                        options: &[("hover", k!("Hover")), ("click", k!("Click"))],
                        get: |c| match c.island.open_on {
                            OpenOn::Hover => "hover",
                            OpenOn::Click => "click",
                        },
                    },
                ),
                row(
                    k!("Open island key"),
                    k!("Opens or closes the island from any app"),
                    Control::Choice {
                        table: "island",
                        key: "key",
                        options: ISLAND_KEYS,
                        get: |c| chosen_key(ISLAND_KEYS, c.island.key),
                    },
                ),
                row(
                    k!("Open after hovering"),
                    k!("How long the pointer rests before it opens"),
                    slider("island", "hover_delay_ms", 0.0, 1000.0, 50.0, " ms", |c| {
                        c.island.hover_delay_ms as f32
                    }),
                ),
                row(
                    k!("Close after leaving"),
                    "",
                    slider(
                        "island",
                        "collapse_delay_ms",
                        100.0,
                        1500.0,
                        50.0,
                        " ms",
                        |c| c.island.collapse_delay_ms as f32,
                    ),
                ),
                row(
                    k!("Popup time"),
                    k!("How long volume, caps lock… popups stay"),
                    slider("popups", "duration_ms", 800.0, 5000.0, 100.0, " ms", |c| {
                        c.popups.duration_ms as f32
                    }),
                ),
            ],
        },
        Page {
            title: k!("Popups"),
            glyph: '\u{E7E7}',
            subtitle: k!("What drops down from the island"),
            colour: Rgba(0x7C, 0x5C, 0xF5, 0xFF),
            rows: vec![
                row(
                    k!("Volume"),
                    "",
                    toggle("popups", "volume", |c| c.popups.volume),
                ),
                row(
                    k!("Microphone mute"),
                    "",
                    toggle("popups", "mic", |c| c.popups.mic),
                ),
                row(
                    k!("Caps Lock"),
                    "",
                    toggle("popups", "caps_lock", |c| c.popups.caps_lock),
                ),
                row(
                    k!("Brightness"),
                    "",
                    toggle("popups", "brightness", |c| c.popups.brightness),
                ),
                row(
                    k!("Bluetooth devices"),
                    "",
                    toggle("popups", "bluetooth", |c| c.popups.bluetooth),
                ),
                row(
                    k!("Bluetooth devices disconnecting"),
                    "",
                    toggle("popups", "bluetooth_gone", |c| c.popups.bluetooth_gone),
                ),
                row(
                    k!("Wi-Fi"),
                    k!("When a network connects or disconnects"),
                    toggle("popups", "wifi", |c| c.popups.wifi),
                ),
                row(
                    k!("Notifications"),
                    k!("New notifications drop down from the island"),
                    toggle("popups", "notifications", |c| c.popups.notifications),
                ),
            ],
        },
        Page {
            title: k!("Tabs"),
            glyph: '\u{E8A9}',
            subtitle: k!("Which tabs the open island has, and their keys"),
            colour: Rgba(0x13, 0xAF, 0xA8, 0xFF),
            rows: PANELS
                .iter()
                .filter_map(|name| {
                    PanelId::from_config_name(name)
                        .map(|id| row(id.title(), panel_words(id), Control::Panel(name)))
                })
                .chain([
                    row(
                        k!("Screenshot key"),
                        k!("Pick an area or a window, from any app"),
                        Control::Choice {
                            table: "screenshots",
                            key: "key",
                            options: SHOT_KEYS,
                            get: |c| chosen_key(SHOT_KEYS, c.screenshots.key),
                        },
                    )
                    .apart(),
                    row(
                        k!("Copy screenshots"),
                        k!("Ready to paste; each one is saved in your Screenshots folder too"),
                        toggle("screenshots", "copy", |c| c.screenshots.copy),
                    ),
                    row(
                        k!("New wallpaper every day"),
                        k!("From the section you switch \"Daily\" on for in the Wallpapers tab"),
                        toggle("wallpapers", "daily", |c| c.wallpapers.daily),
                    ),
                ])
                .collect(),
        },
        Page {
            title: k!("AI"),
            glyph: '\u{E99A}',
            subtitle: k!("Which assistants the AI tab shows"),
            colour: Rgba(0x6E, 0x5B, 0xF0, 0xFF),
            rows: vec![
                row(
                    k!("Assistants"),
                    k!("Click one to show or hide it in the AI tab"),
                    Control::AiAssistants,
                ),
                row(
                    k!("Add your own"),
                    k!("AI apps on this PC, a website, or any program"),
                    Control::AiAdd,
                ),
            ],
        },
        Page {
            title: k!("Music"),
            glyph: '\u{E8D6}',
            subtitle: k!("Lyrics and colours while something plays"),
            colour: Rgba(0xF0, 0x48, 0x7F, 0xFF),
            rows: vec![
                row(
                    k!("Synced lyrics"),
                    k!("Fetched from LRCLIB using only the song title and artist"),
                    toggle("music", "lyrics", |c| c.music.lyrics),
                ),
                row(
                    k!("Lyrics on closed island"),
                    k!("Show the current line on the closed island while playing"),
                    toggle("music", "closed_lyrics", |c| c.music.closed_lyrics),
                ),
                row(
                    k!("Island in the music's colour"),
                    k!("While something plays"),
                    toggle("music", "tint", |c| c.music.tint),
                ),
                row(
                    k!("Clock while music plays"),
                    k!("On the closed island, between the cover and the bars"),
                    toggle("music", "clock", |c| c.music.clock),
                ),
                row(
                    k!("Only icons on the buttons"),
                    k!("Under the record: the apps' icons, without their names"),
                    toggle("music", "icons_only", |c| c.music.icons_only),
                ),
                row(
                    k!("Player to follow"),
                    k!("When several apps have music, the island shows this one"),
                    Control::Player,
                ),
            ],
        },
        Page {
            title: k!("Notifications"),
            glyph: '\u{EA8F}',
            subtitle: k!("Windows notifications in the island"),
            colour: Rgba(0x2E, 0xAD, 0x5B, 0xFF),
            rows: vec![
                row(
                    k!("Show notifications"),
                    k!("Mirror Windows notifications in the island"),
                    toggle("notifications", "enabled", |c| c.notifications.enabled),
                ),
                row(
                    k!("Pop up when Windows' banners are off"),
                    k!("Turn off an app's banners in Windows to see it only here"),
                    toggle("notifications", "without_banners", |c| {
                        c.notifications.without_banners
                    }),
                ),
                row(k!("Muted apps"), k!("These never pop up"), Control::Muted),
            ],
        },
        Page {
            title: k!("Data & about"),
            glyph: '\u{E946}',
            subtitle: k!("Where things are kept, and the version"),
            colour: Rgba(0xA0, 0x71, 0x4F, 0xFF),
            rows: vec![row(k!("Data folder"), "", Control::DataFolder)],
        },
    ]
}

/// The `panels` list after switching `name` on or off; switched-on tabs go
/// back to their usual place relative to the others.
pub fn toggle_panel(current: &[String], name: &str, on: bool) -> Vec<String> {
    if on {
        with_panel(current, name)
    } else {
        current
            .iter()
            .filter(|p| p.as_str() != name)
            .cloned()
            .collect()
    }
}

/// The slider value under `frac` (0..=1 along the track), snapped to `step`.
pub fn slider_value(frac: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = min + frac.clamp(0.0, 1.0) * (max - min);
    ((v - min) / step).round() * step + min
}

/// A slider value as TOML: whole numbers without a decimal point where the
/// config field is an integer.
pub fn slider_toml(v: f32, step: f32) -> String {
    if step >= 1.0 && v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.1}")
    }
}

/// The choices of `general.language`: its value and what the chip says,
/// following Windows first. Each language's name is in its own words.
pub fn languages() -> Vec<(&'static str, &'static str)> {
    std::iter::once((crate::i18n::SYSTEM, k!("Same as Windows")))
        .chain(Lang::ALL.into_iter().map(|l| (l.code(), l.native_name())))
        .collect()
}

/// Which of `languages` is chosen: an unknown value follows Windows.
pub fn chosen_language(value: &str) -> &'static str {
    Lang::from_code(value).map_or(crate::i18n::SYSTEM, Lang::code)
}

/// What a switch turned `on` needs on too: the line is on the Show desktop strip.
pub fn needs(table: &str, key: &str, on: bool) -> Option<&'static str> {
    (on && (table, key) == ("taskbar", "desktop_line")).then_some("desktop")
}

/// Is this theme a glass (see-through) one, for its preview card.
pub fn is_glass(b: Backdrop) -> bool {
    b == Backdrop::Glass
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::edit::{set_value, toml_string};

    #[test]
    fn every_row_writes_a_key_the_config_accepts() {
        let c = Config::default();
        for page in pages() {
            for r in page.rows {
                let (table, key, value) = match r.control {
                    Control::Toggle { table, key, get } => (table, key, get(&c).to_string()),
                    Control::Choice {
                        table, key, get, ..
                    } => (table, key, toml_string(get(&c))),
                    Control::Slider {
                        table,
                        key,
                        step,
                        get,
                        ..
                    } => (table, key, slider_toml(get(&c), step)),
                    _ => continue,
                };
                let text = set_value("", table, key, &value);
                let parsed = crate::config::parse(&text);
                assert!(
                    parsed.is_ok(),
                    "{table}.{key} = {value}: {:?}",
                    parsed.err()
                );
                // Until it is moved, the opacity shown is the theme's own.
                if key == "opacity" {
                    assert_eq!(parsed.unwrap().active_theme().tint, c.active_theme().tint);
                    continue;
                }
                // Off while Show desktop is, whatever it is set to.
                if key == "desktop_line" {
                    continue;
                }
                assert_eq!(parsed.unwrap(), c, "{table}.{key} default must round-trip");
            }
        }
    }

    #[test]
    fn choice_options_are_valid_values() {
        for page in pages() {
            for r in page.rows {
                if let Control::Choice {
                    table,
                    key,
                    options,
                    ..
                } = r.control
                {
                    for (v, _) in options {
                        assert!(
                            crate::config::parse(&set_value("", table, key, &toml_string(v)))
                                .is_ok(),
                            "{table}.{key} = {v}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn panels_switch_back_on_in_their_usual_place() {
        let cur = ["music", "notifications"].map(String::from);
        assert_eq!(
            toggle_panel(&cur, "shelf", true),
            ["music", "shelf", "notifications"]
        );
        assert_eq!(toggle_panel(&cur, "music", false), ["notifications"]);
        assert_eq!(
            toggle_panel(&cur, "music", true),
            ["music", "notifications"]
        );
    }

    fn cards_of(title: &str) -> Vec<std::ops::Range<usize>> {
        cards(
            &pages()
                .into_iter()
                .find(|p| p.title == title)
                .expect("page")
                .rows,
        )
    }

    #[test]
    fn rows_are_grouped_into_cards() {
        assert_eq!(cards_of("General"), [0..2, 2..8, 8..12, 12..13]);
        // The theme cards stand alone; sizes and corners each have their own card.
        assert_eq!(cards_of("Appearance"), [0..1, 1..5, 5..10, 10..13]);
        let behaviour = cards_of("Behaviour");
        assert_eq!((behaviour.len(), behaviour[0].clone()), (1, 0..5));
        assert_eq!(cards_of("Data & about"), [0..1]);
        let tabs = cards_of("Tabs");
        assert_eq!(
            tabs[0],
            0..PANELS.len(),
            "tabs on and off share the first card"
        );
    }

    #[test]
    fn every_row_is_in_exactly_one_card() {
        for page in pages() {
            let all: Vec<usize> = cards(&page.rows).into_iter().flatten().collect();
            assert_eq!(
                all,
                (0..page.rows.len()).collect::<Vec<_>>(),
                "{}",
                page.title
            );
        }
    }

    #[test]
    fn each_page_has_its_own_colour_and_a_subtitle() {
        let all = pages();
        for (i, a) in all.iter().enumerate() {
            assert!(!a.subtitle.is_empty(), "{}", a.title);
            assert_eq!(a.colour.3, 0xFF, "{}", a.title);
            for b in &all[i + 1..] {
                assert_ne!(a.colour, b.colour, "{} and {}", a.title, b.title);
            }
        }
    }

    #[test]
    fn every_language_is_offered_after_following_windows() {
        let all = languages();
        assert_eq!(all.len(), 15);
        assert!(all.iter().any(|&(v, name)| v == "fa" && name == "فارسی"));
        assert_eq!(all[0], ("system", "Same as Windows"));
        assert!(all.iter().any(|&(v, name)| v == "zh" && name == "简体中文"));
        assert!(
            all.iter()
                .any(|&(v, name)| v == "zh-TW" && name == "繁體中文")
        );
        for (v, _) in &all {
            let text = set_value("", "general", "language", &toml_string(v));
            assert_eq!(
                crate::config::parse(&text)
                    .expect("language parses")
                    .general
                    .language,
                *v
            );
            assert_eq!(chosen_language(v), *v);
        }
        assert_eq!(chosen_language("tlh"), "system");
        assert_eq!(chosen_language("PT"), "pt");
    }

    #[test]
    fn slider_snaps_to_its_step() {
        assert_eq!(slider_value(0.0, 0.0, 1000.0, 50.0), 0.0);
        assert_eq!(slider_value(0.26, 0.0, 1000.0, 50.0), 250.0);
        assert_eq!(slider_value(2.0, 4.0, 12.0, 1.0), 12.0);
        assert_eq!(slider_toml(250.0, 50.0), "250");
    }
}
