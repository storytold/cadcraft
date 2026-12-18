//! -STYLE at the command line (#3129): the prompt sequence that scripts and
//! `(command "-STYLE" ...)` answer, ending in the same code as the JSON `style` command.

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use serde_json::json;

fn run(s: &mut Session, lines: &[&str]) {
    for line in lines {
        s.cmdline(line).unwrap();
    }
}

#[test]
fn dash_style_creates_a_style_from_the_prompts() {
    let mut s = Session::new();
    run(&mut s, &["-STYLE", "ZTEST", "isocp.shx", "0", "1", "0", "N", "N", "N"]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    let d = s.doc().unwrap();
    let st = d.text_style("ZTEST").expect("style created");
    assert_eq!(st.font, "isocp.shx");
    assert_eq!(st.width_factor, 1.0);
    assert!(!st.backwards && !st.upside_down && !st.vertical);
    assert_eq!(d.header.str("TEXTSTYLE", ""), "ZTEST");
}

#[test]
fn dash_style_changes_an_existing_style_and_keeps_defaults_on_enter() {
    let mut s = Session::new();
    run(&mut s, &["-style", "Z2", "txt", "2.5", "0.8", "1.5", "Y", "N", "N"]);
    let st = s.doc().unwrap().text_style("Z2").unwrap().clone();
    assert_eq!((st.height, st.width_factor, st.backwards), (2.5, 0.8, true));
    assert!((st.oblique - 1.5f64.to_radians()).abs() < 1e-9);
    s.execute("dimstyle", &json!({ "name": "D2", "textStyle": "Z2", "current": true })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let dim_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(dim_h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = Some("*D1".into());
            }
        })
        .unwrap();
    // Enter keeps every current value, including exact stored obliquing radians and dimension geometry.
    run(&mut s, &["-style", "z2", "", "", ""]);
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("1.5"));
    run(&mut s, &["", "", "", ""]);
    assert!(s.running.is_none());
    let d = s.doc().unwrap();
    assert_eq!(d.text_style("Z2").unwrap(), &st);
    let EntityKind::Dimension(dm) = &d.model.get(dim_h).unwrap().kind else { unreachable!() };
    assert_eq!(dm.block.as_deref(), Some("*D1"));
}

#[test]
fn dash_style_reasks_on_a_bad_number() {
    let mut s = Session::new();
    run(&mut s, &["-style", "Z3", "txt", "abc"]);
    assert!(s.current_prompt().unwrap().message.contains("height"), "{:?}", s.current_prompt());
}

#[test]
fn dash_style_truetype_font_is_not_asked_vertical() {
    let mut s = Session::new();
    run(&mut s, &["-STYLE", "Z4", "arial.ttf", "2.5", "1", "0", "N", "N"]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    let d = s.doc().unwrap();
    assert_eq!(d.text_style("Z4").expect("style created").font, "arial.ttf");
    assert_eq!(d.header.str("TEXTSTYLE", ""), "Z4");
}

#[test]
fn dash_style_answer_count_does_not_depend_on_installed_fonts() {
    // A family name without an extension takes the same answers whether or not the host has it:
    // an installed family and a made-up one both ask Vertical?, and the next line starts LINE.
    let installed =
        cadcraft_fonts::ttf::installed().into_iter().find_map(|f| cadcraft_fonts::ttf::find(&f.name)?.family_name().filter(|n| !n.contains('.')));
    let families = installed.into_iter().chain(["No Such Family".to_string()]);
    for family in families {
        let mut s = Session::new();
        run(&mut s, &["-STYLE", "ZFAM", &family, "2.5", "1", "0", "N", "N"]);
        assert!(s.current_prompt().unwrap().message.contains("Vertical"), "{family}: {:?}", s.current_prompt());
        run(&mut s, &["N", "LINE"]);
        assert!(s.current_prompt().unwrap().message.contains("first point"), "{family}: {:?}", s.current_prompt());
        let d = s.doc().unwrap();
        assert_eq!(d.text_style("ZFAM").expect("style created").font, family);
        assert_eq!(d.header.str("TEXTSTYLE", ""), "ZFAM");
    }
}

#[test]
fn dash_style_enter_keeps_vertical_flag_on_existing_outline_style() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "V2", "font": "arial.ttf", "vertical": true })).unwrap();
    run(&mut s, &["-STYLE", "V2", "", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    assert!(s.doc().unwrap().text_style("V2").unwrap().vertical);

    s.execute("style", &json!({ "name": "V3", "font": "txt", "vertical": true })).unwrap();
    run(&mut s, &["-STYLE", "V3", "arial.ttf", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    assert!(!s.doc().unwrap().text_style("V3").unwrap().vertical);
}

#[test]
fn dash_style_height_accepts_fractions_and_feet_inches() {
    let mut s = Session::new();
    run(&mut s, &["-STYLE", "ZFRAC", "arial.ttf", "3/4", "1", "0", "N", "N"]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    assert!((s.doc().unwrap().text_style("ZFRAC").unwrap().height - 0.75).abs() < 1e-9);

    run(&mut s, &["-STYLE", "ZARCH", "arial.ttf", "1'6\"", "1", "0", "N", "N"]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    assert!((s.doc().unwrap().text_style("ZARCH").unwrap().height - 18.0).abs() < 1e-9);
}

#[test]
fn dash_style_reasks_on_an_invalid_name() {
    let mut s = Session::new();
    let long = "a".repeat(256);
    for bad in [long.as_str(), "a/b", "*X"] {
        let mut s2 = Session::new();
        run(&mut s2, &["-STYLE", bad]);
        assert!(s2.current_prompt().unwrap().message.contains("name of text style"), "{bad}: {:?}", s2.current_prompt());
    }
    run(&mut s, &["-STYLE", &long]);
    assert!(s.current_prompt().unwrap().message.contains("name of text style"), "{:?}", s.current_prompt());
    // Entering a valid name next finishes without restarting the command.
    run(&mut s, &["Z5", "arial.ttf", "2.5", "1", "0", "N", "N"]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    let d = s.doc().unwrap();
    assert_eq!(d.text_style("Z5").expect("style created").font, "arial.ttf");
    assert_eq!(d.header.str("TEXTSTYLE", ""), "Z5");

    // An existing style keeps being selectable even if its name contains disallowed characters.
    s.execute("style", &json!({ "name": "a/b", "font": "arial.ttf" })).unwrap();
    run(&mut s, &["-STYLE", "a/b"]);
    assert!(s.current_prompt().unwrap().message.contains("font"), "{:?}", s.current_prompt());
    run(&mut s, &["", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
}

#[test]
fn dash_style_empty_textstyle_falls_back_to_standard() {
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set_str("TEXTSTYLE", "");
    run(&mut s, &["-STYLE"]);
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("Standard"));
    run(&mut s, &[""]);
    assert!(s.current_prompt().unwrap().message.contains("font"), "{:?}", s.current_prompt());
    run(&mut s, &["", "", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{:?}", s.current_prompt());
    assert_eq!(s.doc().unwrap().header.str("TEXTSTYLE", ""), "Standard");
}
