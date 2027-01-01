//! A video as the desktop background. Windows only takes pictures, so the
//! video's first picture is the real wallpaper and Muelle plays the video over
//! it. That picture is also the whole setting: choosing any other background,
//! here or in Windows, ends the video, and without Muelle the picture stays.

use std::path::{Path, PathBuf};

use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

/// Where the chosen video and its picture are kept: `<id>.mp4`, `<id>.jpg`.
#[must_use]
pub fn folder() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(root)
            .join("Muelle")
            .join("Wallpapers")
            .join("Video"),
    )
}

/// The video of the background in use, if it is one of ours.
#[must_use]
pub fn current() -> Option<PathBuf> {
    let mut buffer = [0_u16; 1024];
    // SAFETY: `buffer` holds the number of characters given.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let end = buffer.iter().position(|unit| *unit == 0)?;
    let picture = PathBuf::from(String::from_utf16(&buffer[..end]).ok()?);
    video_of(&picture, &folder()?).filter(|video| video.is_file())
}

fn video_of(picture: &Path, folder: &Path) -> Option<PathBuf> {
    let same = picture
        .parent()?
        .to_string_lossy()
        .eq_ignore_ascii_case(&folder.to_string_lossy());
    let id = picture.file_stem()?.to_str()?;
    (same && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| folder.join(format!("{id}.mp4")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_picture_of_ours_has_a_video() {
        let folder = Path::new(r"C:\Users\a\AppData\Local\Muelle\Wallpapers\Video");
        let video = |picture: &str| video_of(Path::new(picture), folder);
        assert_eq!(
            video(r"c:\users\A\appdata\local\Muelle\Wallpapers\Video\8626.jpg"),
            Some(folder.join("8626.mp4"))
        );
        assert_eq!(video(r"C:\Users\a\Pictures\8626.jpg"), None);
        assert_eq!(
            video(r"C:\Users\a\AppData\Local\Muelle\Wallpapers\Video\beach.jpg"),
            None
        );
        assert_eq!(video(""), None);
    }
}
