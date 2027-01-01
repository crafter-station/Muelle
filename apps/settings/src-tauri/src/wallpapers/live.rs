//! Video backgrounds from motionbgs.com. Nothing of theirs comes with Muelle:
//! the gallery shows their own pictures and previews by link, and only the
//! video the user picks is downloaded. The list is read from their pages.

use std::{
    cmp::Reverse,
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

use muelle_shell::{launcher, system, video_wallpaper};
use reqwest::{StatusCode, Url, blocking::Client};
use serde::{Deserialize, Serialize};

use super::{ApplyGuard, set_static};

const SITE: &str = "https://motionbgs.com";
const MAX_PAGE: u64 = 2 * 1024 * 1024;
const MAX_PICTURE: u64 = 20 * 1024 * 1024;
const MAX_VIDEO: u64 = 500 * 1024 * 1024;
/// What the videos kept on the disk may take together.
const MAX_KEPT: u64 = 500 * 1024 * 1024;

static CANCELLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Live {
    id: u32,
    title: String,
    /// The name of its picture on the site; its video's comes from it.
    file: String,
    uhd: bool,
}

#[derive(Debug, Serialize)]
pub struct Page {
    items: Vec<Live>,
    /// The path of the next page, if there is one.
    next: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Progress {
    received: u64,
    total: Option<u64>,
}

fn client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        // A search for a category answers with that category's page.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 3 || attempt.url().host_str() != Some("motionbgs.com") {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .user_agent(concat!(
            "Muelle/",
            env!("CARGO_PKG_VERSION"),
            " (wallpapers)"
        ))
        .build()
        .map_err(|error| error.to_string())
}

/// A list of theirs: `/`, `/tag:rain/`, `/4k/`, and their numbered pages.
fn is_list(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let mut parts: Vec<&str> = rest.split('/').collect();
    if parts.pop() != Some("") || parts.len() > 2 {
        return false;
    }
    let number =
        |part: &str| (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    let list = |part: &str| {
        part == "4k"
            || part.strip_prefix("tag:").is_some_and(|tag| {
                !tag.is_empty()
                    && tag.len() <= 64
                    && tag
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
    };
    match parts.as_slice() {
        [] => true,
        [only] => number(only) || list(only),
        [first, second] => list(first) && number(second),
        _ => false,
    }
}

/// A file name of theirs, which ends up in an address.
fn is_picture(file: &str) -> bool {
    file.len() <= 160
        && file.ends_with(".jpg")
        && !file.starts_with('.')
        && !file.contains("..")
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn plain(text: &str) -> String {
    text.trim()
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let rest = &text[from..];
    Some(&rest[..rest.find(end)?])
}

/// The cards of a list page. Each has `src=/i/c/364x205/media/<id>/<file>`,
/// its name in `class=ttl` and "4K" or "HD" in `class=frm`.
fn read_page(html: &str) -> Page {
    let mut items: Vec<Live> = Vec::new();
    for card in html
        .split("<a ")
        .skip(1)
        .filter_map(|card| card.split("</a>").next())
    {
        let read = || {
            let source = between(card, " src=/i/c/364x205/media/", " ")?;
            let (id, file) = source.trim_matches(['"', '>']).split_once('/')?;
            Some(Live {
                id: id.parse().ok()?,
                title: plain(between(card, "class=ttl>", "<")?),
                file: is_picture(file).then(|| file.to_owned())?,
                uhd: between(card, "class=frm>", "<").is_some_and(|text| text.trim() == "4K"),
            })
        };
        if let Some(item) = read()
            && !items.iter().any(|known| known.id == item.id)
        {
            items.push(item);
        }
    }
    Page { items, next: None }
}

/// The page after `path`, when its page links to it.
fn next_page(html: &str, path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let (list, page) = match trimmed.rsplit_once('/') {
        Some((list, last)) if last.parse::<u32>().is_ok() => (list, last.parse().unwrap_or(1)),
        _ => (trimmed, 1),
    };
    let next = format!("{list}/{}/", page + 1);
    [">", " ", "\""]
        .iter()
        .any(|end| {
            html.contains(&format!("href={next}{end}"))
                || html.contains(&format!("href=\"{next}{end}"))
        })
        .then_some(next)
}

fn list(query: &str, path: &str) -> Result<Page, String> {
    let mut url = Url::parse(SITE).map_err(|error| error.to_string())?;
    let query: String = query.trim().chars().take(80).collect();
    if query.is_empty() {
        if !is_list(path) {
            return Err("Unknown list".into());
        }
        url.set_path(path);
    } else {
        url.set_path("/search");
        url.query_pairs_mut().append_pair("q", &query);
    }
    let response = client(Duration::from_secs(20))?
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    let path = response.url().path().to_owned();
    let mut html = String::new();
    response
        .take(MAX_PAGE)
        .read_to_string(&mut html)
        .map_err(|error| error.to_string())?;
    let mut page = read_page(&html);
    // No results is an answer; a list without any card is a page we cannot read.
    if page.items.is_empty() && query.is_empty() {
        return Err("The page has no wallpapers Muelle can read".into());
    }
    if is_list(&path) {
        page.next = next_page(&html, &path);
    }
    Ok(page)
}

#[tauri::command]
pub async fn live_wallpapers(query: String, path: String) -> Result<Page, String> {
    tauri::async_runtime::spawn_blocking(move || list(&query, &path))
        .await
        .map_err(|error| error.to_string())?
}

/// The video playing as the background now.
#[tauri::command]
pub fn live_wallpaper_selection() -> Option<u32> {
    video_wallpaper::current()?
        .file_stem()?
        .to_str()?
        .parse()
        .ok()
}

#[tauri::command]
pub fn cancel_live_wallpaper() {
    CANCELLED.store(true, Ordering::Release);
}

#[tauri::command]
pub fn open_live_wallpaper_site() -> Result<(), String> {
    launcher::open(SITE).map_err(|error| error.to_string())
}

/// Whether a display shows more than Full HD; only then the 4K video, which
/// costs more to download and to play, looks any better.
fn needs_uhd() -> bool {
    system::monitors().iter().any(|monitor| {
        let screen = monitor.screen;
        screen.right - screen.left > 1920 || screen.bottom - screen.top > 1200
    })
}

/// Copies `body`, at most `limit` bytes, stopping when the user cancels.
fn copy(
    mut body: impl Read,
    file: &mut fs::File,
    limit: u64,
    total: Option<u64>,
    mut progress: impl FnMut(Progress),
) -> Result<(), String> {
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut received = 0_u64;
    let mut told = 0_u64;
    loop {
        if CANCELLED.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let read = body.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > limit {
            return Err("The file is too large".into());
        }
        file.write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
        // Some hundred steps at most, whatever the size.
        if received - told >= total.unwrap_or(0) / 100 + 64 * 1024 {
            told = received;
            progress(Progress { received, total });
        }
    }
    if total.is_some_and(|total| total != received) {
        return Err("Incomplete download".into());
    }
    file.flush()
        .and_then(|()| file.sync_all())
        .map_err(|error| error.to_string())
}

/// What the file starts with, whatever the server calls it.
fn is_video(start: &[u8]) -> bool {
    start.get(4..8) == Some(b"ftyp")
}
fn is_jpeg(start: &[u8]) -> bool {
    start.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// Downloads `path` to `to`, which appears only once whole.
fn download(
    client: &Client,
    path: &str,
    to: &Path,
    limit: u64,
    valid: fn(&[u8]) -> bool,
    progress: impl FnMut(Progress),
) -> Result<StatusCode, String> {
    if to.is_file() {
        return Ok(StatusCode::OK);
    }
    let response = client
        .get(format!("{SITE}{path}"))
        .send()
        .map_err(|error| error.without_url().to_string())?;
    if response.status() != StatusCode::OK {
        return Ok(response.status());
    }
    let partial = to.with_extension("part");
    let result = (|| {
        let mut file = fs::File::create(&partial).map_err(|error| error.to_string())?;
        let total = response.content_length();
        copy(response, &mut file, limit, total, progress)?;
        drop(file);
        let mut start = [0_u8; 12];
        fs::File::open(&partial)
            .and_then(|mut file| file.read_exact(&mut start))
            .map_err(|error| error.to_string())?;
        if !valid(&start) {
            return Err("The site answered with another kind of file".into());
        }
        fs::rename(&partial, to).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result.map(|()| StatusCode::OK)
}

/// Notes that `video` was chosen now, which is how the oldest is told.
fn mark_used(video: &Path) {
    let _ = fs::File::options()
        .append(true)
        .open(video)
        .and_then(|file| file.set_modified(SystemTime::now()));
}

/// The last videos stay, so that going back to one downloads nothing: as many
/// as fit in `limit` with the one in use, which always does. One still playing
/// cannot be removed yet and goes with the next change.
fn remove_old(folder: &Path, id: u32, limit: u64) {
    let Ok(files) = fs::read_dir(folder) else {
        return;
    };
    let mut videos = Vec::new();
    let mut rest = Vec::new();
    for file in files.flatten() {
        let path = file.path();
        let Some(own) = path
            .file_stem()
            .and_then(|stem| stem.to_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        match path.extension().and_then(|kind| kind.to_str()) {
            Some("mp4") => {
                let (size, used) = file.metadata().map_or((0, SystemTime::UNIX_EPOCH), |data| {
                    (
                        data.len(),
                        data.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    )
                });
                videos.push((own != id, Reverse(used), own, size, path));
            }
            Some("jpg" | "part") => rest.push((own, path)),
            _ => {}
        }
    }
    // The one in use first, then from the latest to the oldest.
    videos.sort();
    let mut total = 0_u64;
    let mut kept = vec![id];
    for (other, _, own, size, path) in videos {
        total = total.saturating_add(size);
        if other && total > limit {
            let _ = fs::remove_file(path);
        } else {
            kept.push(own);
        }
    }
    for (own, path) in rest {
        if !kept.contains(&own) {
            let _ = fs::remove_file(path);
        }
    }
}

fn apply(live: &Live, progress: impl FnMut(Progress)) -> Result<(), String> {
    if !is_picture(&live.file) {
        return Err("Unknown wallpaper".into());
    }
    let folder =
        video_wallpaper::folder().ok_or("The local application data folder is unavailable")?;
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let id = live.id;
    let video = folder.join(format!("{id}.mp4"));
    let picture = folder.join(format!("{id}.jpg"));
    let client = client(Duration::from_secs(20 * 60))?;
    let status = download(
        &client,
        &format!("/media/{id}/{}", live.file),
        &picture,
        MAX_PICTURE,
        is_jpeg,
        |_| (),
    )?;
    if status != StatusCode::OK {
        return Err(format!("Wallpaper download failed ({status})"));
    }
    let mut progress = progress;
    let mut fetch = |quality: &str| {
        download(
            &client,
            &format!("/dl/{quality}/{id}/"),
            &video,
            MAX_VIDEO,
            is_video,
            &mut progress,
        )
    };
    let mut status = StatusCode::NOT_FOUND;
    if live.uhd && needs_uhd() {
        status = fetch("4k")?;
    }
    // Some of their videos are listed as 4K and only answer in HD.
    if status != StatusCode::OK {
        status = fetch("hd")?;
    }
    if status != StatusCode::OK {
        return Err(format!("Wallpaper download failed ({status})"));
    }
    // The picture is what says which video plays (`video_wallpaper`).
    set_static(&picture)?;
    muelle_shell::dock_link::notify_wallpaper_changed();
    mark_used(&video);
    remove_old(&folder, id, MAX_KEPT);
    Ok(())
}

#[tauri::command]
pub async fn apply_live_wallpaper(
    live: Live,
    progress: tauri::ipc::Channel<Progress>,
) -> Result<(), String> {
    let guard = ApplyGuard::acquire()?;
    CANCELLED.store(false, Ordering::Release);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        apply(&live, |step| {
            let _ = progress.send(step);
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpapers::tests::Directory;

    const PAGE: &str = r#"<main><div class=tmb><a title="Inari & Co live wallpaper" href=/inari> <figure><picture><source srcset=/i/c/364x205/media/10585/inari.3840x2160.jpg.webp type=image/webp><img alt="inari" height=205 src=/i/c/364x205/media/10585/inari.3840x2160.jpg width=364></picture></figure> <span class=ttl>Inari &amp; Co&#39;s</span> <span class=frm> 4K </span> </a><a title="Fog" href=/fog> <img height=205 loading=lazy src=/i/c/364x205/media/2699/fog.jpg width=364> <span class=ttl>Fog</span> <span class=frm> HD </span> </a><a href=/fog><img src=/i/c/364x205/media/2699/fog.jpg width=364><span class=ttl>Fog</span></a><a href=/evil><img src=/i/c/364x205/media/7/../../x.jpg width=364><span class=ttl>No</span></a></div><section class=pag><a href=/tag:forest/2/> Next</a></section></main>"#;

    #[test]
    fn a_list_page_gives_its_wallpapers_once_and_the_next_page() {
        let page = read_page(PAGE);
        assert_eq!(
            page.items,
            [
                Live {
                    id: 10585,
                    title: "Inari & Co's".into(),
                    file: "inari.3840x2160.jpg".into(),
                    uhd: true,
                },
                Live {
                    id: 2699,
                    title: "Fog".into(),
                    file: "fog.jpg".into(),
                    uhd: false,
                },
            ]
        );
        assert_eq!(
            next_page(PAGE, "/tag:forest/").as_deref(),
            Some("/tag:forest/2/")
        );
        // On the last page only the previous one is linked.
        assert_eq!(next_page(PAGE, "/tag:forest/2/"), None);
        assert_eq!(next_page("<a href=/2/> More", "/").as_deref(), Some("/2/"));
        assert!(read_page("<html>Something else</html>").items.is_empty());
    }

    #[test]
    fn only_their_own_lists_and_pictures_become_addresses() {
        for path in [
            "/",
            "/2/",
            "/4k/",
            "/4k/3/",
            "/tag:one-piece/",
            "/tag:rain/12/",
        ] {
            assert!(is_list(path), "{path}");
        }
        for path in [
            "",
            "2/",
            "/admin/",
            "/ajax/x/",
            "/tag:/",
            "/tag:A/",
            "/tag:rain",
            "/tag:rain/2/3/",
            "//evil.test/",
            "/tag:rain/../",
            "/123456/",
        ] {
            assert!(!is_list(path), "{path}");
        }
        assert!(is_picture("celestial-veil.3840x2160.jpg"));
        for file in ["a.mp4", "../a.jpg", "a/b.jpg", "a%2f.jpg", ".jpg", "a..jpg"] {
            assert!(!is_picture(file), "{file}");
        }
    }

    #[test]
    fn a_download_is_bounded_whole_and_can_be_cancelled() -> Result<(), String> {
        let root = Directory::new();
        fs::create_dir_all(&root.0).map_err(|error| error.to_string())?;
        let path = root.0.join("1.part");
        let mut file = fs::File::create(&path).map_err(|error| error.to_string())?;
        CANCELLED.store(false, Ordering::Release);
        assert!(copy(&[0_u8; 10][..], &mut file, 100, Some(10), |_| ()).is_ok());
        assert!(copy(&[0_u8; 10][..], &mut file, 100, Some(11), |_| ()).is_err());
        assert!(copy(&[0_u8; 10][..], &mut file, 9, None, |_| ()).is_err());
        CANCELLED.store(true, Ordering::Release);
        assert!(copy(&[0_u8; 10][..], &mut file, 100, Some(10), |_| ()).is_err());
        CANCELLED.store(false, Ordering::Release);
        Ok(())
    }

    #[test]
    fn the_last_videos_stay_within_the_limit_and_nothing_else_is_touched() -> Result<(), String> {
        let root = Directory::new();
        fs::create_dir_all(&root.0).map_err(|error| error.to_string())?;
        for name in ["notes.txt", "mine.jpg", "9.part"] {
            fs::write(root.0.join(name), b"x").map_err(|error| error.to_string())?;
        }
        let old = SystemTime::now() - Duration::from_secs(1000);
        for id in 1..=4_u32 {
            fs::write(root.0.join(format!("{id}.jpg")), b"x").map_err(|error| error.to_string())?;
            let video = root.0.join(format!("{id}.mp4"));
            fs::write(&video, [0_u8; 10]).map_err(|error| error.to_string())?;
            fs::File::options()
                .append(true)
                .open(&video)
                .and_then(|file| file.set_modified(old + Duration::from_secs(u64::from(id))))
                .map_err(|error| error.to_string())?;
        }
        let left = || -> Result<Vec<String>, String> {
            let mut left: Vec<String> = fs::read_dir(&root.0)
                .map_err(|error| error.to_string())?
                .flatten()
                .map(|file| file.file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            Ok(left)
        };
        // Going back to the first makes it the latest, and the second the oldest.
        mark_used(&root.0.join("1.mp4"));
        remove_old(&root.0, 4, 30);
        assert_eq!(
            left()?,
            [
                "1.jpg",
                "1.mp4",
                "3.jpg",
                "3.mp4",
                "4.jpg",
                "4.mp4",
                "mine.jpg",
                "notes.txt"
            ]
        );
        // The one in use stays even when it alone is over the limit.
        remove_old(&root.0, 3, 5);
        assert_eq!(left()?, ["3.jpg", "3.mp4", "mine.jpg", "notes.txt"]);
        Ok(())
    }

    #[test]
    fn files_are_told_by_their_contents() {
        assert!(is_video(b"\0\0\0\x20ftypisom"));
        assert!(!is_video(b"<!doctype html>"));
        assert!(is_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(!is_jpeg(b"<!doctype html>"));
    }

    #[test]
    #[ignore = "Downloads a picture and an HD video of motionbgs.com to a temporary folder"]
    fn a_real_video_and_its_picture_download_whole() -> Result<(), String> {
        let root = Directory::new();
        fs::create_dir_all(&root.0).map_err(|error| error.to_string())?;
        CANCELLED.store(false, Ordering::Release);
        let item = list("", "/tag:nature/")?.items.remove(0);
        let client = client(Duration::from_secs(100))?;
        let (picture, video) = (root.0.join("1.jpg"), root.0.join("1.mp4"));
        let path = format!("/media/{}/{}", item.id, item.file);
        let status = download(&client, &path, &picture, MAX_PICTURE, is_jpeg, |_| ())?;
        assert_eq!(status, StatusCode::OK);
        let path = format!("/dl/hd/{}/", item.id);
        let mut steps = 0;
        let status = download(&client, &path, &video, MAX_VIDEO, is_video, |_| steps += 1)?;
        assert_eq!(status, StatusCode::OK);
        assert!(steps > 0 && video.is_file() && !root.0.join("1.part").exists());
        Ok(())
    }

    #[test]
    #[ignore = "Reads motionbgs.com; downloads no video and changes nothing"]
    fn the_site_still_reads_as_expected() -> Result<(), String> {
        let first = list("", "/tag:nature/")?;
        assert!(first.items.len() > 20, "{}", first.items.len());
        let next = first.next.ok_or("no second page")?;
        let second = list("", &next)?;
        assert!(second.items.iter().any(|item| !first.items.contains(item)));
        assert!(!list("dark rain", "/")?.items.is_empty());
        assert!(list("forest", "/")?.next.is_some());
        assert!(list("zzqqxxyy", "/")?.items.is_empty());
        assert!(list("", "/")?.next.is_some());
        Ok(())
    }
}
