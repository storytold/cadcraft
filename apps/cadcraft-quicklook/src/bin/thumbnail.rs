//! The thumbnail extension's executable (`CADCraftThumbnail.appex`): Finder's thumbnails of drawings. A stub on systems
//! other than macOS.
#![forbid(unsafe_code)]

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    {
        cadcraft_quicklook::mac::run(cadcraft_quicklook::mac::Extension::Thumbnail)
    }
    #[cfg(not(target_os = "macos"))]
    {
        cadcraft_quicklook::not_macos("cadcraft-ql-thumbnail")
    }
}
