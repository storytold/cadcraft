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
    let document = document.filter(|d| !d.as_os_str().is_empty()).map(|d| std::path::absolute(d).unwrap_or_else(|_| d.to_path_buf()));
    craft_docpath::resolve_absolute(stored.trim(), document.as_deref())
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
}
