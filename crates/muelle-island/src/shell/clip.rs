//! Reading and writing the Windows clipboard (UI thread only), for text
//! fields and for copying a screenshot.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{HSTRING, Result};

/// Our own marker on what we put there.
const INTERNAL_FORMAT: &str = "MuelleInternal";
const OPEN_TRIES: u32 = 3;
const OPEN_RETRY_MS: u64 = 50;
const DIB_HEADER: usize = 40;

/// A `CF_HDROP` payload: a DROPFILES header then the wide paths, each
/// null-terminated, with an extra null at the end.
pub fn dropfiles_bytes(paths: &[String]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&20u32.to_le_bytes()); // pFiles
    b.extend_from_slice(&[0; 8]); // pt
    b.extend_from_slice(&0u32.to_le_bytes()); // fNC
    b.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for p in paths {
        for u in p.encode_utf16().chain([0]) {
            b.extend_from_slice(&u.to_le_bytes());
        }
    }
    b.extend_from_slice(&[0, 0]);
    b
}

/// A bottom-up 32-bit `CF_DIB` (BITMAPINFOHEADER + rows) from top-down BGRA.
pub fn dib_from_bgra(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    let stride = w as usize * 4;
    let mut d = Vec::with_capacity(DIB_HEADER + stride * h as usize);
    d.extend_from_slice(&(DIB_HEADER as u32).to_le_bytes());
    d.extend_from_slice(&(w as i32).to_le_bytes());
    d.extend_from_slice(&(h as i32).to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes()); // planes
    d.extend_from_slice(&32u16.to_le_bytes()); // bit count
    d.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    d.extend_from_slice(&((stride * h as usize) as u32).to_le_bytes());
    d.extend_from_slice(&[0; 16]); // resolution, colours used/important
    for row in bgra.chunks_exact(stride).rev() {
        d.extend_from_slice(row);
    }
    d
}

fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// Opens the clipboard, retrying briefly when another app holds it.
fn open(hwnd: HWND) -> bool {
    for i in 0..OPEN_TRIES {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return true;
        }
        if i + 1 < OPEN_TRIES {
            std::thread::sleep(Duration::from_millis(OPEN_RETRY_MS));
        }
    }
    false
}

/// Bytes of a clipboard format (the clipboard must be open).
fn bytes_of(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = GetClipboardData(fmt).ok()?;
        let g = HGLOBAL(h.0);
        let size = GlobalSize(g);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(p, size).to_vec();
        let _ = GlobalUnlock(g);
        Some(out)
    }
}

/// The paths in a `CF_HDROP` payload.
pub fn files_in(drop: HDROP) -> Vec<String> {
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        let one = |i: u32| {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            String::from_utf16_lossy(&buf[..len])
        };
        (0..n).map(one).collect()
    }
}

fn text() -> Option<String> {
    let b = bytes_of(CF_UNICODETEXT.0 as u32)?;
    let wide: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

/// The text on the clipboard, for pasting.
pub fn read_text(hwnd: HWND) -> Option<String> {
    if !open(hwnd) {
        return None;
    }
    let out = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }
        .ok()
        .and_then(|_| text());
    unsafe {
        let _ = CloseClipboard();
    }
    out
}

fn set(fmt: u32, data: &[u8]) -> Result<()> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1))?;
        let p = GlobalLock(g) as *mut u8;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = GlobalUnlock(g);
        }
        // On success the clipboard owns the memory.
        SetClipboardData(fmt, Some(HANDLE(g.0)))?;
        Ok(())
    }
}

/// What to put on the clipboard.
pub enum Payload<'a> {
    Text(&'a str),
    Files(&'a [String]),
    /// PNG bytes plus a DIB of the same picture, for apps that want either.
    Image {
        png: &'a [u8],
        dib: &'a [u8],
    },
}

/// Replaces the clipboard with `p`.
pub fn write(hwnd: HWND, p: Payload) -> Result<()> {
    if !open(hwnd) {
        return Err(windows::core::Error::from_thread());
    }
    let res = (|| unsafe {
        EmptyClipboard()?;
        match p {
            Payload::Text(t) => {
                let wide: Vec<u8> = t
                    .encode_utf16()
                    .chain([0])
                    .flat_map(|u| u.to_le_bytes())
                    .collect();
                set(CF_UNICODETEXT.0 as u32, &wide)?;
            }
            Payload::Files(f) => set(CF_HDROP.0 as u32, &dropfiles_bytes(f))?,
            Payload::Image { png, dib } => {
                set(format("PNG"), png)?;
                set(CF_DIB.0 as u32, dib)?;
            }
        }
        set(format(INTERNAL_FORMAT), &[0])
    })();
    unsafe {
        let _ = CloseClipboard();
    }
    res
}
