//! Disks on the desktop, as macOS puts mounted volumes there.
//!
//! Windows keeps the drives inside *This PC* and never shows them on the
//! desktop on its own. With `Config::show_disks_on_desktop` on, Muelle draws
//! every fixed and removable disk on the desktop itself — small icons the
//! dock owns, not shortcuts — so they stay visible no matter how the desktop
//! icons are hidden, and double-clicking one opens the drive. This module
//! only enumerates the disks and announces when they come and go; the dock's
//! `desktop_drives` module draws them.

use windows::{
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, GetDriveTypeW, GetLogicalDrives},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, SHCNE_DRIVEADD, SHCNE_DRIVEREMOVED, SHCNE_ID,
            SHCNRF_InterruptLevel, SHCNRF_ShellLevel, SHChangeNotifyDeregister,
            SHChangeNotifyEntry, SHChangeNotifyRegister, SHFILEINFOW, SHGFI_DISPLAYNAME,
            SHGetFileInfoW, SHGetKnownFolderIDList,
        },
    },
    core::{HSTRING, PCWSTR},
};

/// GetDriveType answers; the crate defines no names for them.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// What Windows announced about the drives: a disk came or went.
const EVENTS: SHCNE_ID = SHCNE_ID(SHCNE_DRIVEADD.0 | SHCNE_DRIVEREMOVED.0);

/// Sends the dock's window a message whenever a drive comes or goes.
pub struct DiskWatch(u32);

impl DiskWatch {
    /// Sends `message` to `hwnd` whenever a drive comes or goes. The shell
    /// announces them in bursts; the receiver redraws its drive icons, which
    /// is idempotent.
    #[must_use]
    pub fn register(hwnd: HWND, message: u32) -> Option<Self> {
        // SAFETY: The identifier list is valid for this registration call, which copies it.
        unsafe {
            let pidl =
                SHGetKnownFolderIDList(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT.0 as u32, None)
                    .ok()?;
            let entry = SHChangeNotifyEntry {
                pidl,
                fRecursive: true.into(),
            };
            let id = SHChangeNotifyRegister(
                hwnd,
                SHCNRF_ShellLevel | SHCNRF_InterruptLevel,
                EVENTS.0 as i32,
                message,
                1,
                &entry,
            );
            CoTaskMemFree(Some(pidl.cast()));
            (id != 0).then_some(Self(id))
        }
    }
}

impl Drop for DiskWatch {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid registration returned by SHChangeNotifyRegister.
        unsafe {
            let _ = SHChangeNotifyDeregister(self.0);
        }
    }
}

/// The disks to show: every fixed and removable drive, as its letter, the
/// name Windows itself gives it (`本地磁盘 (E:)`, or the volume's label), and
/// the root path its icon comes from.
#[must_use]
pub fn disks() -> Vec<(char, String, String)> {
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter_map(|letter| {
            if mask & (1u32 << (letter - b'A')) == 0 {
                return None;
            }
            let root = format!("{}:\\", letter as char);
            let root_h = HSTRING::from(root.as_str());
            let kind = unsafe { GetDriveTypeW(PCWSTR(root_h.as_ptr())) };
            if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
                return None;
            }
            let display = display_name(root.as_str())?;
            Some((letter as char, display, root))
        })
        .collect()
}

/// The name Windows shows for a drive root, localized (`本地磁盘 (E:)`).
fn display_name(root: &str) -> Option<String> {
    let root_h = HSTRING::from(root);
    let mut info = SHFILEINFOW::default();
    let length = unsafe {
        SHGetFileInfoW(
            PCWSTR(root_h.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some((&raw mut info).cast()),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        )
    };
    if length == 0 {
        return None;
    }
    let end = info
        .szDisplayName
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(info.szDisplayName.len());
    let name = String::from_utf16_lossy(&info.szDisplayName[..end]);
    (!name.trim().is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machine this runs on always has at least one fixed disk, named the
    /// way its root path says.
    #[test]
    fn every_disk_names_its_own_root() {
        for (letter, display, root) in disks() {
            assert!(root.ends_with(":\\"), "{root}");
            assert_eq!(root.chars().next(), Some(letter));
            assert!(!display.trim().is_empty(), "{letter} has no name");
        }
    }
}
