//! Paths stored in a drawing: xref paths and table data links.
//!
//! Such a path reaches the file system only through [`resolve`]: a relative path is taken from
//! the drawing's folder, and only files on this computer, or on the network share the drawing
//! itself is on, are opened (see `craft_docpath`). A refused path is handled like a missing file,
//! with the reason in its status. Paths the user gives a command (XATTACH, -XREF Path, DATALINK)
//! are their own choice and are used as given.
//!
//! A data link copies its file's text into the drawing, where the next save keeps it. So a data
//! link the drawing itself names is read only from the drawing's folder or a folder below it, once
//! `..` and links are followed ([`drawing_folder`]), unless the user linked that file with
//! DATALINK since the drawing was opened. Otherwise a drawing could copy any file it names into
//! itself for whoever made it.

use std::path::{Path, PathBuf};

pub use craft_docpath::Refused;

/// The file to open for `stored`, a path or `file:` URL stored in the drawing saved at
/// `document` (`None` for a drawing without a file).
///
/// A result that isn't absolute is refused as [`Refused::Invalid`]: without a document a
/// relative path would depend on the working directory, and a Windows drive path names no file
/// on other platforms.
pub fn resolve(stored: &str, document: Option<&Path>) -> Result<PathBuf, Refused> {
    let stored = stored.trim();
    let document = document.filter(|d| !d.as_os_str().is_empty()).map(|d| std::path::absolute(d).unwrap_or_else(|_| d.to_path_buf()));
    let document = document_for(stored, document, &real_path);
    craft_docpath::resolve_absolute(stored, document.as_deref())
}

/// The document path to resolve `stored` against: `document`, or the same path on the network
/// share its drive letter is mapped to, when only that lets a network path on the document's own
/// share through. A drawing opened through a mapped drive (`P:\plans\plan.dwg`, `P:` mapped to
/// `\\server\jobs`) is on that share, and an xref saved as `\\server\jobs\site.dwg` beside it is
/// followed. Only the drive's root goes through `real`, so a link in a folder of a local drive
/// doesn't lead to a share. Other computers and shares stay refused.
fn document_for(stored: &str, document: Option<PathBuf>, real: &dyn Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    let doc = document.as_deref()?;
    if craft_docpath::resolve(stored, Some(doc)) != Err(Refused::Network) {
        return document;
    }
    match on_mapped_share(doc, real) {
        Some(r) if craft_docpath::resolve(stored, Some(&r)).is_ok() => Some(r),
        _ => document,
    }
}

/// `doc`, a drive-letter path, on the share its drive is mapped to (`\\?\UNC\server\share\…`).
/// `None` for any other path, and when the drive isn't mapped to a share.
fn on_mapped_share(doc: &Path, real: &dyn Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    let doc = doc.to_str()?;
    let b = doc.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') {
        return None;
    }
    let share = real(Path::new(&doc[..3]))?;
    let share = share.to_str()?.trim_end_matches(['\\', '/']);
    if !share.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\UNC\")) {
        return None;
    }
    Some(PathBuf::from(format!(r"{share}\{}", doc[3..].trim_start_matches(['\\', '/']))))
}

/// The path `p` really names, through links and mapped drives (Windows gives a mapped network
/// drive's root as `\\?\UNC\server\share\`).
#[cfg(not(target_arch = "wasm32"))]
fn real_path(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}
#[cfg(target_arch = "wasm32")]
fn real_path(_: &Path) -> Option<PathBuf> {
    None
}

/// The folder of the drawing saved at `document` as the file system resolves it
/// ([`std::fs::canonicalize`]: absolute, with `..` and links followed), to compare files resolved
/// the same way with. `None` for a drawing without a file, and when its folder can't be resolved.
pub fn drawing_folder(document: Option<&Path>) -> Option<PathBuf> {
    let document = document.filter(|d| !d.as_os_str().is_empty())?;
    let folder = std::path::absolute(document).ok()?.parent()?.to_path_buf();
    match std::fs::canonicalize(&folder) {
        Ok(p) => Some(p),
        Err(e) => {
            log::debug!("{}", unresolved_message(&e));
            None
        }
    }
}

/// The debug log text for a drawing folder that can't be resolved: the OS error only, never the
/// folder, which can carry a person's or client's name.
fn unresolved_message(e: &std::io::Error) -> String {
    format!("drawing folder can't be resolved: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_folder_message_keeps_the_os_error_but_not_the_folder() {
        let folder = std::env::temp_dir().join("client-jane-doe-missing").join("sub");
        let e = std::fs::canonicalize(&folder).unwrap_err();
        let msg = unresolved_message(&e);
        assert!(msg.contains("can't be resolved"));
        assert!(msg.contains(&e.to_string()));
        assert!(!msg.contains("client-jane-doe-missing"));
        assert_eq!(drawing_folder(Some(&folder.join("a.dxf"))), None);
    }

    #[test]
    fn relative_paths_resolve_beside_the_drawing_and_other_computers_are_refused() {
        let doc = std::env::temp_dir().join("plans").join("host.dxf");
        assert_eq!(resolve("parts/a.dxf", Some(&doc)), Ok(std::env::temp_dir().join("plans").join("parts").join("a.dxf")));
        assert_eq!(resolve("a.dxf", None), Err(Refused::Invalid));
        assert_eq!(resolve(r"\\192.0.2.1\share\a.dxf", Some(&doc)), Err(Refused::Network));
        assert_eq!(resolve("file://192.0.2.1/s/a.dxf", Some(&doc)), Err(Refused::Network));
        assert_eq!(resolve("//192.0.2.1/s/a.dxf", None), Err(Refused::Network));
    }

    #[test]
    fn a_drawing_on_a_mapped_drive_follows_paths_on_its_own_share() {
        let mapped = PathBuf::from(r"P:\plans\plan.dwg");
        let unc = PathBuf::from(r"\\?\UNC\server\jobs\plans\plan.dwg");
        // `P:` is mapped to `\\server\jobs`; `C:\linked` is a local link into that share.
        let real = |p: &Path| match p.to_str() {
            Some(r"P:\") => Some(PathBuf::from(r"\\?\UNC\server\jobs\")),
            Some(r"C:\") => Some(PathBuf::from(r"\\?\C:\")),
            Some(r"C:\linked\plan.dwg") => Some(PathBuf::from(r"\\?\UNC\server\jobs\plan.dwg")),
            _ => None,
        };
        let doc = |stored: &str| document_for(stored, Some(mapped.clone()), &real);
        assert_eq!(doc(r"\\server\jobs\site.dwg"), Some(unc.clone()));
        assert_eq!(doc(r"\\SERVER\Jobs\xrefs\site.dwg"), Some(unc.clone()));
        assert_eq!(craft_docpath::resolve(r"\\server\jobs\site.dwg", Some(&unc)), Ok(PathBuf::from(r"\\server\jobs\site.dwg")));
        // Other computers and shares stay refused; other paths keep the drawing's own path.
        assert_eq!(doc(r"\\other\jobs\site.dwg"), Some(mapped.clone()));
        assert_eq!(doc(r"\\server\private\site.dwg"), Some(mapped.clone()));
        assert_eq!(doc(r"xrefs\site.dwg"), Some(mapped.clone()));
        assert_eq!(document_for(r"\\server\jobs\site.dwg", Some(mapped.clone()), &|_| None), Some(mapped.clone()));
        assert_eq!(document_for(r"\\server\jobs\site.dwg", None, &real), None);
        // A link on a local drive doesn't make the drawing's folder a share.
        let linked = PathBuf::from(r"C:\linked\plan.dwg");
        assert_eq!(document_for(r"\\server\jobs\site.dwg", Some(linked.clone()), &real), Some(linked));
        if !cfg!(windows) {
            // Elsewhere a UNC path names no file: refused, never a panic.
            let local = std::env::temp_dir().join("plans").join("host.dxf");
            assert!(resolve(r"\\server\jobs\site.dwg", Some(&local)).is_err());
        }
    }
}
