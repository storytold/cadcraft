//! TrueType fonts in the user's font folders (Options ▸ Fonts): found by file and family name,
//! listed first, and gone again when the folder is removed. Font folders are process-wide and a
//! change looks for fonts again, so this is one test in its own binary (run beside other tests,
//! it would empty the font table under them).

use std::path::{Path, PathBuf};

use cadcraft_fonts::{TextFont, ttf};

#[path = "support/names.rs"]
mod names;

/// A TrueType file from the system's fonts to copy, if there is one (a bounded walk).
fn a_system_ttf() -> Option<PathBuf> {
    let mut stack: Vec<PathBuf> =
        ["C:/Windows/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts", "/usr/share/fonts", "/usr/local/share/fonts"]
            .map(PathBuf::from)
            .to_vec();
    let mut seen = 0;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 5_000 {
                return None;
            }
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf")) {
                return Some(p);
            }
        }
    }
    None
}

fn copy_into(src: &Path, dir: &Path) -> bool {
    std::fs::create_dir_all(dir).is_ok() && std::fs::copy(src, dir.join("CadcraftTestFace.ttf")).is_ok()
}

/// Whether the font picker's list has a face of `family`.
fn picker_lists(family: &str) -> bool {
    ttf::installed_fonts().iter().any(|f| f.family == family)
}

#[test]
fn a_font_in_a_user_folder_is_found_listed_and_dropped_with_the_folder() {
    // The font picker's list follows a font-folder change too, not only the first listing.
    let picked = std::env::temp_dir().join(format!("cadcraft-pickdir-{}", std::process::id()));
    if std::fs::create_dir_all(&picked).is_ok()
        && std::fs::write(picked.join("cadcraft-picker-face.ttf"), names::font_with_names("CADCraft Picker Face", "Regular")).is_ok()
    {
        assert!(!picker_lists("CADCraft Picker Face"));
        ttf::set_font_dirs(&[picked.to_string_lossy().to_string()]);
        assert!(picker_lists("CADCraft Picker Face"), "listed after the folder is added");
        // FONTALT may be the full path of a font in a font folder, not only its name (#5296).
        let path = picked.join("cadcraft-picker-face.ttf").to_string_lossy().to_string();
        ttf::set_font_alt(&path);
        assert!(TextFont::resolve("cadcraft-missing.shx").is_outline(), "{path} replaces a missing font");
        assert!(ttf::missing_font_alt().is_empty());
        #[cfg(unix)]
        {
            let file = r"cadcraft\literal.ttf";
            ttf::register(file, names::font_with_names("CADCraft Literal Face", "Regular"));
            ttf::set_font_alt(&picked.join(file).to_string_lossy());
            assert!(ttf::missing_font_alt().is_empty());
            ttf::set_font_alt(r"C:\Fonts\cadcraft-picker-face.ttf");
            assert!(ttf::missing_font_alt().is_empty());
        }
        let absent = picked.join("cadcraft-absent-face.ttf").to_string_lossy().to_string();
        ttf::set_font_alt(&absent);
        assert!(!TextFont::resolve("cadcraft-missing.shx").is_outline());
        assert_eq!(ttf::missing_font_alt(), [absent]);
        ttf::set_font_alt("");
        // A font registered under the file's name overrides it: the picker lists the registered
        // face, not the shadowed file's
        ttf::register("cadcraft-picker-face.ttf", names::font_with_names("CADCraft Override Face", "Regular"));
        assert!(picker_lists("CADCraft Override Face"), "the registered override is listed");
        assert!(!picker_lists("CADCraft Picker Face"), "the shadowed file is not listed");
        ttf::set_font_dirs::<&str>(&[]);
        assert!(!picker_lists("CADCraft Picker Face"), "gone with the folder");
        let _ = std::fs::remove_dir_all(&picked);
    }
    let Some(src) = a_system_ttf() else { return };
    let dir = std::env::temp_dir().join(format!("cadcraft-fontdir-{}", std::process::id()));
    if !copy_into(&src, &dir) {
        return;
    }
    // A font registered by name, with a file of the same stem in the folder: looking for fonts
    // again (twice, as the folder comes and goes) keeps the registered bytes.
    let Ok(bytes) = std::fs::read(&src) else { return };
    let _ = std::fs::copy(&src, dir.join("CadcraftRegistered.ttf"));
    ttf::register("CadcraftRegistered.ttf", bytes);
    let before = ttf::generation();
    ttf::set_font_dirs(&[dir.to_string_lossy().to_string()]);
    assert!(ttf::generation() > before);
    assert!(ttf::find("CadcraftTestFace.ttf").is_some());
    let listed = ttf::installed();
    let entry = listed.iter().find(|f| f.name == "CadcraftTestFace.ttf");
    assert!(entry.is_some_and(|f| f.user && f.family.is_some()), "{entry:?}");
    assert!(listed.first().is_some_and(|f| f.user), "the user's fonts come first");
    if let Some(family) = entry.and_then(|f| f.family.clone()) {
        assert!(ttf::find(&family).is_some(), "found by its family name: {family}");
    }
    ttf::set_font_dirs::<&str>(&[]);
    assert!(ttf::find("CadcraftTestFace.ttf").is_none());
    assert!(ttf::find("CadcraftRegistered.ttf").is_some(), "a registered font outlives a rescan");
    let _ = std::fs::remove_dir_all(&dir);
}
