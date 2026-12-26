//! The mascot gallery at muelle.crafter.run/mascots: publishing the user's
//! own mascot, taking it down, and bringing one from there. Nothing is sent
//! until they press Publish, and then only the drawing and its name. A
//! maintainer looks at each one before it is in the gallery.

use std::{env, fs, io::Read, sync::Mutex, sync::PoisonError, time::Duration};

use muelle_config::MascotDesign;
use muelle_shell::launcher;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

use crate::mascot_maker::Problem;

const SITE: &str = "https://muelle.crafter.run";
const LINK: &str = "muelle://mascot/";
pub const EVENT: &str = "show-mascot";
const MAX_ANSWER: u64 = 64 * 1024;

/// The gallery; another one only to try it while developing.
fn site() -> String {
    if cfg!(debug_assertions)
        && let Ok(other) = env::var("MUELLE_GALLERY")
    {
        return other;
    }
    SITE.into()
}

/// A mascot asked for with "Use in Muelle" on the site, until Settings shows it.
#[derive(Default)]
pub struct Linked(Mutex<Option<String>>);

impl Linked {
    pub fn set(&self, id: String) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(id);
    }
}

fn is_id(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The mascot of a `muelle://mascot/<id>` argument. Any site can open one:
/// it only ever shows a mascot, and the user decides.
pub fn linked_from(args: impl IntoIterator<Item = String>) -> Option<String> {
    args.into_iter().find_map(|arg| {
        let id = arg.strip_prefix(LINK)?.trim_end_matches('/');
        is_id(id).then(|| id.to_owned())
    })
}

/// The mascot of a link to the gallery, pasted by hand.
pub fn pasted(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(id) = linked_from([text.to_owned()]) {
        return Some(id);
    }
    let id = text.strip_prefix(SITE)?.strip_prefix("/mascots?pet=")?;
    is_id(id).then(|| id.to_owned())
}

/// One the user published: the key is what lets them take it down.
#[derive(Clone, Serialize, Deserialize)]
struct Published {
    id: String,
    key: String,
    design: MascotDesign,
}

fn published_file() -> std::path::PathBuf {
    muelle_config::default_path().with_file_name("published-mascots.json")
}

fn all_published() -> Vec<Published> {
    fs::read(published_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_published(all: &[Published]) {
    let file = published_file();
    let written = serde_json::to_vec(all)
        .map_err(std::io::Error::from)
        .and_then(|bytes| {
            // Whole or not at all: a cut file would lose every key.
            let new = file.with_extension("new");
            fs::write(&new, bytes)?;
            fs::rename(&new, &file)
        });
    if let Err(error) = written {
        muelle_shell::log::line(&format!("guardar mascotas publicadas: {error}"));
    }
}

fn unreachable(error: impl std::fmt::Display) -> Problem {
    muelle_shell::log::line(&format!("galería de mascotas: {error}"));
    Problem::Gallery
}

/// One bounded request; the answer's `problem` when it is refused.
fn request<T: DeserializeOwned>(
    query: &str,
    body: Option<&serde_json::Value>,
) -> Result<T, Problem> {
    let client = reqwest::blocking::Client::builder()
        .https_only(!cfg!(debug_assertions))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .user_agent("Muelle/mascots")
        .build()
        .map_err(unreachable)?;
    let url = format!("{}/api/mascots{query}", site());
    let request = match body {
        Some(body) => client
            .post(url)
            .header("Content-Type", "application/json")
            .body(body.to_string()),
        None => client.get(url),
    };
    let response = request.send().map_err(unreachable)?;
    let status = response.status();
    let mut bytes = Vec::new();
    response
        .take(MAX_ANSWER)
        .read_to_end(&mut bytes)
        .map_err(unreachable)?;
    if status.is_success() {
        return serde_json::from_slice(&bytes).map_err(unreachable);
    }
    Err(match status.as_u16() {
        404 => Problem::Missing,
        403 | 422 => Problem::Refused,
        429 => Problem::Busy,
        _ => unreachable(status),
    })
}

/// The mascot with that id, checked like any other drawing.
pub fn fetch(id: &str) -> Result<MascotDesign, Problem> {
    #[derive(Deserialize)]
    struct Found {
        design: serde_json::Value,
    }
    let found: Found = request(&format!("?id={id}"), None)?;
    MascotDesign::from_text(&found.design.to_string()).map_err(|_| Problem::Drawing)
}

/// How a mascot is doing in the gallery, and whether this Muelle sent it.
#[derive(Serialize)]
pub struct Place {
    id: String,
    mine: bool,
    /// `pending`, `approved` or `rejected`; `None` if the gallery did not say.
    status: Option<String>,
    /// Why it was not approved, in the maintainer's words.
    feedback: Option<String>,
}

fn publish(design: MascotDesign) -> Result<Place, Problem> {
    #[derive(Deserialize)]
    struct Answer {
        id: String,
        key: Option<String>,
        status: Option<String>,
    }
    let answer: Answer = request("", Some(&json!({"action": "publish", "design": design})))?;
    let mine = answer.key.is_some();
    if let Some(key) = answer.key {
        let mut all = all_published();
        all.push(Published {
            id: answer.id.clone(),
            key,
            design,
        });
        save_published(&all);
    }
    Ok(Place {
        id: answer.id,
        mine,
        status: answer.status,
        feedback: None,
    })
}

fn unpublish(id: &str) -> Result<(), Problem> {
    let mut all = all_published();
    let Some(at) = all.iter().position(|one| one.id == id) else {
        return Err(Problem::Missing);
    };
    let body = json!({"action": "remove", "id": id, "key": all[at].key});
    match request::<serde_json::Value>("", Some(&body)) {
        // Already gone: there is nothing left to take down.
        Ok(_) | Err(Problem::Missing) => {
            all.remove(at);
            save_published(&all);
            Ok(())
        }
        Err(problem) => Err(problem),
    }
}

async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Problem> + Send + 'static,
) -> Result<T, Problem> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| Problem::Gallery)?
}

#[tauri::command]
pub async fn publish_mascot(design: MascotDesign) -> Result<Place, Problem> {
    in_background(move || publish(design)).await
}

#[tauri::command]
pub async fn unpublish_mascot(id: String) -> Result<(), Problem> {
    in_background(move || unpublish(&id)).await
}

/// How this one is doing, if the user sent it: only then is the gallery asked.
fn published(design: &MascotDesign) -> Option<Place> {
    #[derive(Deserialize)]
    struct Answer {
        status: String,
        feedback: Option<String>,
    }
    let mut all = all_published();
    let at = all.iter().position(|one| one.design == *design)?;
    let body = json!({"action": "status", "id": all[at].id, "key": all[at].key});
    let (status, feedback) = match request::<Answer>("", Some(&body)) {
        Ok(answer) => (Some(answer.status), answer.feedback),
        Err(Problem::Missing) => {
            all.remove(at);
            save_published(&all);
            return None;
        }
        Err(_) => (None, None),
    };
    Some(Place {
        id: all.swap_remove(at).id,
        mine: true,
        status,
        feedback,
    })
}

#[tauri::command]
pub async fn published_mascot(design: MascotDesign) -> Result<Option<Place>, Problem> {
    in_background(move || Ok(published(&design))).await
}

/// The gallery in the browser, at one mascot or at the start.
#[tauri::command]
pub fn open_mascot_gallery(id: Option<String>) -> Result<(), String> {
    let mut url = format!("{SITE}/mascots");
    if let Some(id) = id.filter(|id| is_id(id)) {
        url.push_str("?pet=");
        url.push_str(&id);
    }
    launcher::open(&url).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn linked_mascot(linked: tauri::State<'_, Linked>) -> Option<String> {
    linked
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .map(|id| format!("{LINK}{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0b9c1f7e-5a43-4d1c-9f0e-2a6b7c8d9e0f";

    #[test]
    fn only_a_link_to_one_mascot_is_followed() {
        let one = |text: String| linked_from(["muelle-settings.exe".to_owned(), text]);
        assert_eq!(one(format!("muelle://mascot/{ID}")).as_deref(), Some(ID));
        assert_eq!(one(format!("muelle://mascot/{ID}/")).as_deref(), Some(ID));
        for other in [
            String::new(),
            "muelle://mascot/".into(),
            "muelle://mascot/..%2f..%2fsettings".into(),
            format!("muelle://mascot/{ID}&x=1"),
            format!("muelle://other/{ID}"),
            format!("--update {ID}"),
        ] {
            assert_eq!(one(other.clone()), None, "{other}");
        }
    }

    #[test]
    fn a_pasted_link_is_told_from_an_answer() {
        let page = format!(" https://muelle.crafter.run/mascots?pet={ID}\n");
        assert_eq!(pasted(&page).as_deref(), Some(ID));
        assert_eq!(
            pasted(&format!("muelle://mascot/{ID}")).as_deref(),
            Some(ID)
        );
        for other in [
            format!("https://evil.example/mascots?pet={ID}"),
            format!("https://muelle.crafter.run.evil.example/mascots?pet={ID}"),
            "{\"name\":\"x\"}".into(),
        ] {
            assert_eq!(pasted(&other), None, "{other}");
        }
    }

    #[test]
    #[ignore = "Needs MUELLE_GALLERY, a gallery to try it on, and its own APPDATA"]
    fn a_mascot_goes_to_the_gallery_and_back() -> Result<(), Problem> {
        let cat = include_str!("../../../../crates/muelle-config/src/mascot_design/cat.json");
        let design = MascotDesign::from_text(cat).map_err(|_| Problem::Drawing)?;
        assert!(published(&design).is_none());
        let place = publish(design.clone())?;
        assert!(place.mine);
        assert_eq!(place.status.as_deref(), Some("pending"));
        assert_eq!(fetch(&place.id), Err(Problem::Missing));
        // The gallery it is tried on approves it when asked how it is doing.
        assert!(published(&design).is_some_and(|found| found.id == place.id));
        let found = published(&design).ok_or(Problem::Missing)?;
        assert_eq!(found.status.as_deref(), Some("approved"));
        assert_eq!(fetch(&place.id)?, design);
        assert!(!publish(design.clone())?.mine);
        unpublish(&place.id)?;
        assert!(published(&design).is_none());
        assert_eq!(fetch(&place.id), Err(Problem::Missing));
        Ok(())
    }
}
