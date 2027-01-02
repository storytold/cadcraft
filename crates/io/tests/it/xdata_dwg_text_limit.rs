//! A DWG before 2007 holds 255 bytes in one text of extended data, and a character outside the
//! drawing's code page takes seven of them. A longer text is cut and a note says so, instead of
//! making the whole record unreadable.

use cadcraft_doc::{Drawing, Layer};
use cadcraft_io::{SaveOptions, Version, dwg_notes};

fn drawing(description: &str) -> Drawing {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { description: description.into(), ..Layer::new("WALLS") });
    d
}

fn reopen(d: &Drawing, version: Version) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    let options = SaveOptions { version: Some(version), binary: false };
    cadcraft_io::read(&cadcraft_io::write_with(d, "t.dwg", &options).expect("save"), "t.dwg").expect("reopen")
}

fn description(d: &Drawing) -> &str {
    &d.layers.iter().find(|l| l.name == "WALLS").expect("WALLS").description
}

#[test]
fn a_long_layer_description_keeps_its_start_in_a_dwg_before_2007() {
    for long in ["墙".repeat(40), "x".repeat(300)] {
        let d = drawing(&long);
        for version in [Version::R2000, Version::R2004] {
            let back = reopen(&d, version);
            let kept = description(&back);
            assert!(!kept.is_empty() && kept.len() < long.len() && long.starts_with(kept), "{version:?}: {kept:?}");
            assert!(matches!(dwg_notes(&d, version).as_slice(), [note] if note.contains("description of LAYER \"WALLS\"")), "{version:?}");
            assert_eq!(description(&d), long, "the open drawing is as it was");
        }
        assert_eq!(description(&reopen(&d, Version::R2018)), long);
        assert_eq!(dwg_notes(&d, Version::R2018), Vec::<String>::new());
    }
}

/// The bytes are those of the drawing's own code page, not of UTF-8 or of escapes.
#[test]
fn a_description_the_code_page_holds_is_kept_whole() {
    for (page, text) in [("ANSI_1251", "стена".repeat(40)), ("JOHAB", "가".repeat(100))] {
        let mut d = drawing(&text);
        d.header.set_str("DWGCODEPAGE", page);
        assert_eq!(description(&reopen(&d, Version::R2004)), text, "{page}");
        assert_eq!(dwg_notes(&d, Version::R2004), Vec::<String>::new(), "{page}");
    }
}

#[test]
fn a_johab_description_over_the_limit_keeps_its_start() {
    let long = "가".repeat(200);
    let mut d = drawing(&long);
    d.header.set_str("DWGCODEPAGE", "JOHAB");
    let back = reopen(&d, Version::R2004);
    let kept = description(&back);
    assert!(!kept.is_empty() && kept.len() < long.len() && long.starts_with(kept), "{kept:?}");
    assert!(matches!(dwg_notes(&d, Version::R2004).as_slice(), [note] if note.contains("WALLS")));
}

#[test]
fn the_dwg_code_page_fallback_also_applies_to_the_description_limit() {
    let long = "墙".repeat(50);
    let mut d = drawing(&long);
    d.header.set_str("DWGCODEPAGE", "GBK");
    let back = reopen(&d, Version::R2004);
    let kept = description(&back);
    assert!(!kept.is_empty() && kept.len() < long.len() && long.starts_with(kept), "{kept:?}");
    assert!(matches!(dwg_notes(&d, Version::R2004).as_slice(), [note] if note.contains("WALLS")));
}
