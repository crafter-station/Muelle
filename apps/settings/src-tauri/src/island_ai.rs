//! Bridge from Muelle Settings to the island's own AI logic, vendored from
//! fusion: assistant chips, installed-app discovery, clipboard paste and the
//! music player / muted-app pickers. Nothing here reimplements fusion's rules.

use muelle_island::{
    ai::{self, Entry},
    config::{self, AiApp, Config as IslandConfig},
    i18n::tr,
    music,
    settings::apps,
    shell::clip,
};
use muelle_shell::dock_link;
use serde::{Deserialize, Serialize};
use windows_101::Win32::Foundation::HWND;

use std::sync::atomic::{AtomicBool, Ordering};

/// Fusion's app scan runs once per Settings process; polling only reads it.
static DISCOVERY_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assistant {
    pub id: String,
    pub name: String,
    pub shown: bool,
    pub own: bool,
    pub index: Option<usize>,
    pub kind: &'static str,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnApp {
    pub name: String,
    pub target: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiState {
    pub assistants: Vec<Assistant>,
    pub found: Vec<OwnApp>,
    pub loading: bool,
    pub has_room: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Player {
    pub id: String,
    pub name: String,
}

/// Reads Muelle's config as the island's own config through fusion's parser.
fn island_config() -> Result<IslandConfig, String> {
    let saved = muelle_config::load(&muelle_config::default_path())
        .ok()
        .flatten()
        .unwrap_or_default();
    muelle_island::i18n::apply(muelle_config::island_language_code(saved.language));
    let toml = saved
        .island_bar_settings
        .to_toml()
        .map_err(|error| error.to_string())?;
    config::parse(&toml).map_err(|error| error.to_string())
}

fn state_from(island: &IslandConfig, loading: bool) -> AiState {
    let assistants = ai::ordered_entries(&island.ai)
        .into_iter()
        .map(|entry| match entry {
            Entry::BuiltIn(link) => Assistant {
                id: link.id.to_string(),
                name: link.name.to_string(),
                shown: !ai::is_hidden(&island.ai, link.id),
                own: false,
                index: None,
                kind: "",
            },
            Entry::Own(index, app) => Assistant {
                id: ai::app_order_key(&app.target),
                name: app.name.clone(),
                shown: true,
                own: true,
                index: Some(index),
                kind: if ai::is_site(&app.target) {
                    tr("Website")
                } else {
                    tr("App")
                },
            },
        })
        .collect();
    let found = if loading {
        Vec::new()
    } else {
        apps::found(island)
            .unwrap_or_default()
            .into_iter()
            .map(|app| OwnApp {
                name: app.name,
                target: app.target,
            })
            .collect()
    };
    AiState {
        assistants,
        found,
        loading: loading || apps::looking(),
        has_room: ai::has_room(&island.ai),
    }
}

/// Saves only `[ai]` through Muelle's own config store and tells the dock.
fn save_ai(hidden: Vec<String>, own: Vec<AiApp>) -> Result<(), String> {
    let saved = muelle_config::load(&muelle_config::default_path())
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut settings = saved.island_bar_settings;
    settings.ai.hidden = hidden;
    settings.ai.apps = own
        .into_iter()
        .map(|app| muelle_config::IslandAiApp {
            name: app.name,
            target: app.target,
        })
        .collect();
    let mut patch = serde_json::Map::new();
    patch.insert(
        "islandBarSettings".into(),
        serde_json::to_value(settings).map_err(|error| error.to_string())?,
    );
    muelle_config::update_preferences(&muelle_config::default_path(), patch)
        .map_err(|error| error.to_string())?;
    dock_link::notify_config_changed();
    Ok(())
}

/// Starts fusion's background scan of `shell:AppsFolder` once, as fusion's
/// Settings window does when the "Add your own" row is shown. Never called by
/// the frontend's light polling, which would wipe the cached app list.
pub fn start_discovery() {
    if !DISCOVERY_STARTED.swap(true, Ordering::SeqCst) {
        apps::look_again();
    }
}

#[tauri::command]
pub fn island_ai_state() -> Result<AiState, String> {
    start_discovery();
    let island = island_config()?;
    Ok(state_from(
        &island,
        apps::looking() || apps::found(&island).is_none(),
    ))
}

/// Clicking a built-in chip shows or hides it, keeping at least one tile.
#[tauri::command]
pub fn island_ai_toggle(id: String, show: bool) -> Result<AiState, String> {
    let island = island_config()?;
    // Fusion keeps the last visible assistant: hiding it does nothing.
    if let Some(hidden) = apps::hidden_after(&island, &id, show) {
        save_ai(hidden, island.ai.apps.clone())?;
    }
    island_ai_state()
}

/// The × on a user-added chip removes it from `[ai] apps`.
#[tauri::command]
pub fn island_ai_remove(index: usize) -> Result<AiState, String> {
    let island = island_config()?;
    if index >= island.ai.apps.len() {
        return Err("unknown assistant".into());
    }
    let mut own = island.ai.apps.clone();
    own.remove(index);
    save_ai(island.ai.hidden.clone(), own)?;
    island_ai_state()
}

/// Adds one of the discovered apps, using fusion's duplicate and room checks.
#[tauri::command]
pub fn island_ai_add(app: OwnApp) -> Result<AiState, String> {
    let island = island_config()?;
    let added = apps::apps_after_adding(
        &island,
        AiApp {
            name: app.name,
            target: app.target,
        },
    )
    .ok_or_else(|| {
        if ai::has_room(&island.ai) {
            tr("It is in the AI tab already.").to_string()
        } else {
            tr("The AI tab is full: hide one to add another.").to_string()
        }
    })?;
    save_ai(island.ai.hidden.clone(), added)?;
    island_ai_state()
}

/// Reads the clipboard once on press and parses a URL or program path with
/// fusion's `ai::from_paste` (the same rules as its own Settings window).
#[tauri::command]
pub fn island_ai_paste_link(window: tauri::WebviewWindow) -> Result<AiState, String> {
    let hwnd = window
        .hwnd()
        .map_err(|error| error.to_string())
        .map(|raw| HWND(raw.0))?;
    let text = clip::read_text(hwnd)
        .ok_or_else(|| tr("The clipboard has no link or program path.").to_string())?;
    let app = ai::from_paste(&text)
        .ok_or_else(|| tr("The clipboard has no link or program path.").to_string())?;
    island_ai_add(OwnApp {
        name: app.name,
        target: app.target,
    })
}

/// The music players fusion's Settings offers: Automatic plus those seen or active.
#[tauri::command]
pub fn island_music_players() -> Result<Vec<Player>, String> {
    let island = island_config()?;
    let mut list = vec![Player {
        id: String::new(),
        name: tr("Automatic").to_string(),
    }];
    for id in music::session::active_players() {
        list.push(Player {
            name: music::panel::app_name(&id),
            id,
        });
    }
    if !island.music.player.is_empty()
        && !list
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(&island.music.player))
    {
        list.push(Player {
            name: music::panel::app_name(&island.music.player),
            id: island.music.player.clone(),
        });
    }
    Ok(list)
}

/// Opens the island's config.toml, written by Muelle in its AppData folder.
#[tauri::command]
pub fn open_island_config() -> Result<(), String> {
    let dir = muelle_config::island_data_dir();
    let path = dir.join("config.toml");
    if !path.exists() {
        let saved = muelle_config::load(&muelle_config::default_path())
            .ok()
            .flatten()
            .unwrap_or_default();
        let toml = saved
            .island_bar_settings
            .to_toml()
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, toml).map_err(|error| error.to_string())?;
    }
    muelle_shell::launcher::open(&path.to_string_lossy()).map_err(|error| error.to_string())
}
