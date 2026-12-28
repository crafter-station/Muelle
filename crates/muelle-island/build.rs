#![allow(clippy::expect_used)]

/// Packs the translations with Windows' own compression; src/i18n/pack.rs
/// unpacks them.
fn main() {
    pack_languages();
}

/// The languages live in `src/i18n/lang`; each becomes `<code>.packed` in
/// OUT_DIR, and src/i18n/mod.rs unpacks them when a language is first shown.
fn pack_languages() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed=src/i18n/lang");
    for file in std::fs::read_dir("src/i18n/lang").expect("the languages") {
        let file = file.expect("a language").path();
        println!("cargo:rerun-if-changed={}", file.display());
        let text = std::fs::read(&file).expect("a language");
        let name = file.with_extension("packed");
        std::fs::write(out.join(name.file_name().expect("its name")), pack(&text))
            .expect("a packed language");
    }
}

#[link(name = "cabinet", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateCompressor(
        algorithm: u32,
        allocation: *const std::ffi::c_void,
        handle: *mut isize,
    ) -> i32;
    fn Compress(
        handle: isize,
        data: *const u8,
        size: usize,
        out: *mut u8,
        room: usize,
        written: *mut usize,
    ) -> i32;
    fn CloseCompressor(handle: isize) -> i32;
}

fn pack(data: &[u8]) -> Vec<u8> {
    const LZMS: u32 = 5;
    let (mut handle, mut size) = (0isize, 0usize);
    let mut out = vec![0u8; data.len() + 4096];
    unsafe {
        assert!(
            CreateCompressor(LZMS, std::ptr::null(), &mut handle) != 0,
            "Windows' compression"
        );
        assert!(
            Compress(
                handle,
                data.as_ptr(),
                data.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut size
            ) != 0,
            "packing a language"
        );
        CloseCompressor(handle);
    }
    out.truncate(size);
    out
}
