//! Text styles with Linux fonts AutoCAD on Windows doesn't have: a save names them, and SAVEAS
//! with portableFonts writes Windows fonts in that file while the drawing keeps its own.

use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, TextStyle};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use serde_json::json;

fn dxf(d: &Drawing, _: &str) -> Result<Vec<u8>, String> {
    Ok(cadcraft_io::write_dxf(d).into_bytes())
}

fn session() -> Session {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: dxf, plot: None });
    let mut d = Drawing::new_metric();
    for (name, font) in [("Notes", "DejaVuSans.ttf"), ("Plain", "arial.ttf"), ("Tight", "Liberation Sans Narrow")] {
        d.text_styles.push(TextStyle { name: name.into(), font: font.into(), ..TextStyle::default() });
    }
    let mut s = Session::empty();
    s.open_drawing(d, "fonts.dxf", None);
    s
}

#[test]
fn portable_fonts_writes_windows_fonts_in_that_file() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-portable-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let file = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let both = json!([{ "style": "Notes", "font": "DejaVuSans.ttf" }, { "style": "Tight", "font": "Liberation Sans Narrow" }]);

    // portableFonts writes Verdana for DejaVu Sans; the narrow style has no Windows font.
    let r = s.execute("saveas", &json!({ "path": path("portable.dxf"), "portableFonts": true })).unwrap();
    assert_eq!(r["nonPortableFonts"], json!([{ "style": "Tight", "font": "Liberation Sans Narrow" }]));
    assert_eq!(s.log.last().map(String::as_str), Some("Fonts AutoCAD on Windows doesn't have: Tight (Liberation Sans Narrow)."));
    assert!(file("portable.dxf").contains("verdana.ttf"));
    assert!(s.state().unwrap().drawing().text_styles.iter().any(|t| t.font == "DejaVuSans.ttf"), "the drawing keeps its fonts");

    // A later save without it writes the drawing's fonts again, and says so.
    let r = s.execute("qsave", &json!({})).unwrap();
    assert_eq!(r["nonPortableFonts"], both);
    assert!(s.log.last().is_some_and(|l| l.ends_with("SAVEAS with portableFonts writes Windows fonts for those that have one.")), "{:?}", s.log);
    assert!(!file("portable.dxf").contains("verdana.ttf"));

    // The same list isn't said again on every save.
    let lines = s.log.len();
    let r = s.execute("qsave", &json!({})).unwrap();
    assert_eq!(r["nonPortableFonts"], both);
    assert!(s.log.iter().skip(lines).all(|l| !l.starts_with("Fonts AutoCAD")), "{:?}", s.log);

    assert!(s.execute("saveas", &json!({ "path": path("bad.dxf"), "portableFonts": "yes" })).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #5528: a `|` style is left to its xref only when the drawing has that xref; without it the file
/// holds the style, so its font is named.
#[test]
fn a_pipe_style_is_named_unless_the_drawing_has_its_xref() {
    let mut s = session();
    let d = s.doc_mut().unwrap();
    let mut site = Block::new("SITE");
    site.xref_path = Some("site.dxf".into());
    d.blocks.insert("SITE".into(), Arc::new(site));
    d.text_styles.retain(|t| t.name == "Plain");
    for name in ["SITE|Notes", "GONE|Notes"] {
        d.text_styles.push(TextStyle { name: name.into(), font: "DejaVuSans.ttf".into(), ..TextStyle::default() });
    }
    let dir = std::env::temp_dir().join(format!("cadcraft-orphan-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.dxf").to_string_lossy().to_string();
    let r = s.execute("saveas", &json!({ "path": path })).unwrap();
    assert_eq!(r["nonPortableFonts"], json!([{ "style": "GONE|Notes", "font": "DejaVuSans.ttf" }]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}
