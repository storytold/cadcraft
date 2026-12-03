//! Runtime font installation (`install_font`, `registered_faces`, `find` by family name,
//! `generation` bump, and fallback lookup). Kept in its own integration test binary so the global
//! font table does not affect other font tests.

use std::path::PathBuf;

use cadcraft_fonts::ttf;

fn a_system_font() -> Option<Vec<u8>> {
    let mut stack: Vec<PathBuf> =
        ["C:/Windows/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts", "/usr/share/fonts", "/local/share/fonts"]
            .map(PathBuf::from)
            .to_vec();
    let mut seen = 0usize;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 5_000 {
                return None;
            }
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf") || x.eq_ignore_ascii_case("otf"))
                && std::fs::metadata(&p).is_ok_and(|m| m.len() <= 2_000_000)
                && let Ok(bytes) = std::fs::read(&p)
            {
                return Some(bytes);
            }
        }
    }
    None
}

#[test]
fn runtime_installed_font_is_searchable_listed_and_bumps_generation() {
    let Some(bytes) = a_system_font() else { return };
    let gen_before = ttf::generation();
    let installed = ttf::install_font("fonts/RuntimeFixtureFont.ttf", bytes.clone()).expect("install valid system font");
    assert_eq!(installed.key, "runtimefixturefont");
    assert!(installed.faces >= 1);
    assert!(ttf::generation() > gen_before);
    assert_eq!(ttf::install_font("fonts/RuntimeFixtureFont.ttf", bytes), Err(ttf::FontInstallError::AlreadyAvailable("runtimefixturefont".into())));
    assert!(ttf::find("RuntimeFixtureFont.ttf").is_some());
    assert!(ttf::registered_faces().iter().any(|(stem, _)| stem == "runtimefixturefont"));
    let listed = ttf::installed();
    assert!(listed.iter().any(|f| f.name == "runtimefixturefont" && f.user));
    if let Some(family) = installed.families.first() {
        assert!(ttf::find(family).is_some(), "found by family name: {family}");
    }
}
