//! What a file drag carries: the files in an OLE data object.

use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::UI::Shell::HDROP;

use super::clip::files_in;

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

pub fn dropped_files(data: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut m) = data.GetData(&hdrop_format()) else {
            return Vec::new();
        };
        let files = files_in(HDROP(m.u.hGlobal.0));
        ReleaseStgMedium(&mut m);
        files
    }
}
