//! -STYLE at the command line (AutoCAD's prompt order, so scripts written for AutoCAD run) and
//! `style.fonts`, the fonts the Text Style dialog offers.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Entity, EntityKind, TextStyle};
use serde_json::json;

#[path = "../../../fonts/tests/support/names.rs"]
mod names;
use names::font_with_names;

fn style(s: &Session, name: &str) -> TextStyle {
    s.doc().unwrap().text_style(name).cloned().unwrap()
}

fn current(s: &Session) -> String {
    s.doc().unwrap().header.str("TEXTSTYLE", "")
}

fn lines(s: &mut Session, input: &[&str]) {
    for l in input {
        s.cmdline(l).unwrap_or_else(|e| panic!("{l:?}: {e:?}"));
    }
}

#[test]
fn style_fonts_lists_families_and_styles() {
    cadcraft_fonts::ttf::register("cadcraft-style-test-bd.ttf", font_with_names("CADCraft Style Test", "Bold"));
    cadcraft_fonts::ttf::register("cadcraft-style-test.ttf", font_with_names("CADCraft Style Test", "Regular"));
    let mut s = Session::new();
    let r = s.execute("style.fonts", &json!({})).unwrap();
    let fonts = r["fonts"].as_array().unwrap();
    assert_eq!(fonts[0]["file"], cadcraft_fonts::BUILTIN_FONT, "the built-in font first");
    let ours: Vec<(&str, &str)> =
        fonts.iter().filter(|f| f["family"] == "CADCraft Style Test").map(|f| (f["style"].as_str().unwrap(), f["file"].as_str().unwrap())).collect();
    assert_eq!(ours, [("Regular", "cadcraft-style-test.ttf"), ("Bold", "cadcraft-style-test-bd.ttf")]);
    // A style naming the file uses that face.
    s.execute("style", &json!({ "name": "Heavy", "font": "cadcraft-style-test-bd.ttf" })).unwrap();
    assert!(cadcraft_fonts::ttf::find(&style(&s, "Heavy").font).is_some());
}

#[test]
fn dash_style_asks_in_autocads_order() {
    let mut s = Session::new();
    s.cmdline("-STYLE").unwrap();
    assert!(s.prompt_text().contains("Enter name of text style or [?] <Standard>"), "{}", s.prompt_text());
    lines(&mut s, &["Notes", "romans.shx"]);
    assert!(s.prompt_text().contains("Specify height of text or [Annotative]"), "{}", s.prompt_text());
    lines(&mut s, &["0.25", "0.8", "15", "Y", "N"]);
    // SHX fonts are asked about vertical text.
    assert!(s.prompt_text().contains("Vertical?"), "{}", s.prompt_text());
    s.cmdline("N").unwrap();
    assert!(s.running.is_none());
    let st = style(&s, "Notes");
    assert_eq!((st.font.as_str(), st.height, st.width_factor), ("romans.shx", 0.25, 0.8));
    assert!((st.oblique.to_degrees() - 15.0).abs() < 1e-9);
    assert!(st.backwards && !st.upside_down && !st.vertical);
    assert_eq!(current(&s), "Notes");
    assert!(s.log.iter().any(|l| l.contains("\"Notes\" is now the current text style.")), "{:?}", s.log);
}

#[test]
fn enter_keeps_an_existing_styles_settings() {
    let mut s = Session::new();
    s.execute(
        "style",
        &json!({ "name": "Plan", "font": "CADCraft Stroke", "height": 2.5, "widthFactor": 0.9, "oblique": 10, "upsideDown": true, "current": false }),
    )
    .unwrap();
    s.cmdline("-STYLE").unwrap();
    s.cmdline("plan").unwrap();
    assert!(s.log.iter().any(|l| l == "Existing style."), "{:?}", s.log);
    // Font, height, width factor, obliquing angle, backwards, upside down: all Enter. A TrueType or
    // stroke font isn't asked about vertical text.
    lines(&mut s, &["", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let st = style(&s, "Plan");
    assert_eq!((st.height, st.width_factor, st.upside_down), (2.5, 0.9, true));
    assert!((st.oblique.to_degrees() - 10.0).abs() < 1e-9);
    assert_eq!(current(&s), "Plan");
}

#[test]
fn annotative_styles_ask_for_the_paper_height() {
    let mut s = Session::new();
    lines(&mut s, &["-STYLE", "Anno", "", "A", "Y"]);
    assert!(s.prompt_text().contains("Match text orientation to layout?"), "{}", s.prompt_text());
    let mark = s.log_mark();
    s.cmdline("N").unwrap();
    assert!(!s.log_since(mark).iter().any(|l| l.contains("not supported")), "{:?}", s.log_since(mark));
    assert!(s.prompt_text().contains("Specify paper text height"), "{}", s.prompt_text());
    lines(&mut s, &["0.125", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let st = style(&s, "Anno");
    assert!(st.annotative);
    assert_eq!(st.height, 0.125);
    // Enter at the question says yes, as its default shows; No asks for the height again.
    lines(&mut s, &["-STYLE", "Plain", "", "A"]);
    assert!(s.prompt_text().contains("<Yes>"), "{}", s.prompt_text());
    s.cmdline("N").unwrap();
    assert!(s.prompt_text().contains("Specify height of text or [Annotative]"), "{}", s.prompt_text());
    lines(&mut s, &["0.2", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!style(&s, "Plain").annotative);
}

#[test]
fn a_new_style_keeps_the_current_styles_big_font() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Asian", "font": "txt.shx", "bigFont": "bigfont.shx" })).unwrap();
    // Name, font, height, width factor, obliquing angle, backwards, upside down, vertical.
    lines(&mut s, &["-STYLE", "Copy", "", "", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(style(&s, "Copy").big_font, "bigfont.shx");
}

#[test]
fn shx_font_answers_select_the_right_fonts_and_prompt() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Existing", "font": "old.shx", "bigFont": "old-big.shx" })).unwrap();
    lines(&mut s, &["-STYLE", "Existing", "romans,new-big.shx", "", "", "", "", ""]);
    assert!(s.prompt_text().contains("Vertical?"), "{}", s.prompt_text());
    s.cmdline("Y").unwrap();
    let st = style(&s, "Existing");
    assert_eq!((st.font.as_str(), st.big_font.as_str(), st.vertical), ("romans", "new-big.shx", true));

    lines(&mut s, &["-STYLE", "Existing", ",other-big.shx", "", "", "", "", "", ""]);
    let st = style(&s, "Existing");
    assert_eq!((st.font.as_str(), st.big_font.as_str()), ("romans", "other-big.shx"));

    lines(&mut s, &["-STYLE", "Existing", "romans,", "", "", "", "", "", ""]);
    assert_eq!(style(&s, "Existing").big_font, "other-big.shx");
    lines(&mut s, &["-STYLE", "Existing", "romans", "", "", "", "", "", ""]);
    assert!(style(&s, "Existing").big_font.is_empty());
}

#[test]
fn extensionless_installed_outline_font_does_not_ask_for_vertical_text() {
    cadcraft_fonts::ttf::register("cadcraft-outline-regression.ttf", font_with_names("CADCraft Outline Regression", "Regular"));
    let mut s = Session::new();
    lines(&mut s, &["-STYLE", "Outline", "cadcraft-outline-regression", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn bad_answers_ask_again() {
    let mut s = Session::new();
    let still = |s: &mut Session, answer: &str, prompt: &str| {
        let _ = s.cmdline(answer);
        assert!(s.prompt_text().contains(prompt), "{answer:?} is refused: {}", s.prompt_text());
    };
    lines(&mut s, &["-STYLE", "Wide", ""]);
    still(&mut s, "-1", "Specify height of text");
    still(&mut s, "0", "Specify width factor");
    still(&mut s, "0", "Specify width factor");
    still(&mut s, "2", "Specify obliquing angle");
    still(&mut s, "86", "Specify obliquing angle");
    lines(&mut s, &["-20"]);
    // A Yes/No typo is refused and asked again, not taken as the default.
    still(&mut s, "maybe", "Display text backwards?");
    s.cmdline("y").unwrap();
    still(&mut s, "yess", "Display text upside-down?");
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    let st = style(&s, "Wide");
    assert_eq!(st.width_factor, 2.0);
    assert!(st.backwards && !st.upside_down);
    assert!((st.oblique.to_degrees() + 20.0).abs() < 1e-9);
    // The annotative, orientation and vertical questions refuse a typo too.
    lines(&mut s, &["-STYLE", "Anno", "romans.shx", "A"]);
    still(&mut s, "sure", "Create annotative text style?");
    s.cmdline("Y").unwrap();
    still(&mut s, "sideways", "Match text orientation to layout?");
    lines(&mut s, &["N", "", "", "", "", ""]);
    still(&mut s, "up", "Vertical?");
    s.cmdline("N").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(style(&s, "Anno").annotative);
}

#[test]
fn question_mark_lists_styles() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Title", "height": 5, "current": false })).unwrap();
    lines(&mut s, &["-STYLE", "?"]);
    let before = s.log.len();
    s.cmdline("T*").unwrap();
    let listed: Vec<&String> = s.log[before..].iter().collect();
    assert!(listed.iter().any(|l| l.contains("Style name: \"Title\"") && l.contains("Height: 5.0000")), "{listed:?}");
    assert!(!listed.iter().any(|l| l.contains("\"Standard\"")), "{listed:?}");
    assert!(s.running.is_none(), "listing ends the command");
    s.cmdline("LINE").unwrap();
    assert!(s.prompt_text().contains("first point"), "the next command starts: {}", s.prompt_text());
    s.cancel();
}

#[test]
fn json_form_is_the_style_command() {
    let mut s = Session::new();
    s.execute("-style", &json!({ "name": "Json", "widthFactor": 0.75, "current": false })).unwrap();
    assert_eq!(style(&s, "Json").width_factor, 0.75);
    assert_eq!(current(&s), "Standard");
    assert!(s.execute("-style", &json!({})).is_err());
}

#[test]
fn hostile_input_never_panics() {
    let mut s = Session::new();
    let long = "x".repeat(100_000);
    for script in [
        vec!["-STYLE", "?", &long],
        vec!["-STYLE", "a/b"],
        vec!["-STYLE", "Ok", &long, "1e308", "NaN", "inf", "-0", "1e-300", "85.0000001", "-85", "maybe", "y", "y"],
        vec!["-STYLE", "Shx", "x.shx", "", "", "", "", "", "Yes"],
    ] {
        for l in script {
            let r = s.cmdline(l);
            // The session catches a panic and reports it as an internal error.
            assert!(!matches!(r, Err(cadcraft_engine::EngineError::Internal(..))), "{l:?}: {r:?}");
        }
        s.cancel();
    }
    for p in [json!({ "name": 5 }), json!({ "name": "n", "height": -1, "widthFactor": 1e300, "oblique": f64::MAX }), json!({ "name": long })] {
        let r = s.execute("-style", &p);
        assert!(!matches!(r, Err(cadcraft_engine::EngineError::Internal(..))), "{p}: {:?}", r.as_ref().err());
    }
}

#[test]
fn matching_the_layout_orientation_is_reported_as_not_applied() {
    let mut s = Session::new();
    lines(&mut s, &["-STYLE", "Anno", "", "A", "Y"]);
    let mark = s.log_mark();
    s.cmdline("Y").unwrap();
    assert!(s.log_since(mark).iter().any(|l| l.contains("not supported")), "{:?}", s.log_since(mark));
    // The command goes on as after No
    assert!(s.prompt_text().contains("Specify paper text height"), "{}", s.prompt_text());
}

/// Every prompt after the name of an existing style, answered with Enter.
fn enter_through(s: &mut Session, name: &str) {
    lines(s, &["-STYLE", name]);
    for _ in 0..8 {
        if s.running.is_some() {
            s.cmdline("").unwrap();
        }
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn the_obliquing_angle_is_shown_with_its_fraction() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Slant", "font": "arial.ttf", "oblique": 1.5 })).unwrap();
    lines(&mut s, &["-STYLE", "Slant", "", "", ""]);
    let shown: f64 = s.current_prompt().unwrap().default.unwrap().parse().unwrap();
    assert!((shown - 1.5).abs() < 1e-9, "{shown}");
    s.cancel();
    let mark = s.log_mark();
    lines(&mut s, &["-STYLE", "?", "Slant"]);
    let listed = s.log_since(mark).join("\n");
    let angle = listed.split("Obliquing angle: ").nth(1).and_then(|r| r.split_whitespace().next()).unwrap();
    assert!((angle.parse::<f64>().unwrap() - 1.5).abs() < 1e-9, "{listed}");
}

#[test]
fn enter_keeps_the_stored_angle_and_dimension_geometry() {
    // 1.5 degrees in radians comes back one rounding step off after going to degrees and back.
    let stored = 1.5_f64.to_radians();
    assert_ne!(stored.to_degrees().to_radians(), stored, "the angle shows the rounding step");
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Slant", "font": "arial.ttf", "oblique": 1.5 })).unwrap();
    s.execute("dimstyle", &json!({ "name": "Slanted", "textStyle": "Slant", "current": true })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let dim = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    // As read from a file, with the block its geometry is in.
    let read_from = |e: &mut Entity| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    };
    s.doc_mut().unwrap().modify_entity(dim, read_from).unwrap();
    let before = style(&s, "Slant");
    enter_through(&mut s, "Slant");
    assert_eq!(style(&s, "Slant"), before);
    let EntityKind::Dimension(dm) = &s.doc().unwrap().model.get(dim).unwrap().kind else { unreachable!() };
    assert_eq!(dm.block.as_deref(), Some("*D1"), "the dimension keeps the geometry it was read with");
    // A typed angle is still stored.
    lines(&mut s, &["-STYLE", "Slant", "", "", "", "12", "", ""]);
    assert!((style(&s, "Slant").oblique.to_degrees() - 12.0).abs() < 1e-9);
}

#[test]
fn enter_keeps_vertical_on_a_font_that_is_not_shx() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Upright", "font": "arial.ttf", "vertical": true })).unwrap();
    enter_through(&mut s, "Upright");
    assert!(style(&s, "Upright").vertical);
    // Changing an SHX font to one without a vertical form still ends vertical text.
    s.execute("style", &json!({ "name": "Stroke", "font": "romans.shx", "vertical": true })).unwrap();
    lines(&mut s, &["-STYLE", "Stroke", "arial.ttf", "", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!style(&s, "Stroke").vertical);
}

#[test]
fn an_existing_style_is_taken_whatever_its_name() {
    let mut s = Session::new();
    // A new style can't have the name.
    lines(&mut s, &["-STYLE", "a/b"]);
    assert!(s.prompt_text().contains("name of text style"), "asked again: {}", s.prompt_text());
    s.cancel();
    assert!(s.doc().unwrap().text_style("a/b").is_none());
    s.execute("style", &json!({ "name": "a/b", "font": "arial.ttf", "current": false })).unwrap();
    lines(&mut s, &["-STYLE", "a/b", "", "2.5", "", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(style(&s, "a/b").height, 2.5);
    assert_eq!(current(&s), "a/b");
}

#[test]
fn a_script_line_answers_the_width_and_angle_prompts_and_goes_on() {
    let mut s = Session::new();
    s.script("-STYLE\nScripted\narial.ttf\n2.5 0.8 15 Y N\nLINE").unwrap();
    let st = style(&s, "Scripted");
    assert_eq!((st.height, st.width_factor, st.backwards, st.upside_down), (2.5, 0.8, true, false));
    assert!((st.oblique.to_degrees() - 15.0).abs() < 1e-9);
    assert!(s.prompt_text().contains("first point"), "the next command starts: {}", s.prompt_text());
}

/// The steps of #3129: the whole command on one typed line, and from AutoLISP.
#[test]
fn one_typed_line_and_a_lisp_call_each_make_a_style() {
    let mut s = Session::new();
    s.cmdline("-STYLE ZTEST isocp.shx 0 1 0 N N N").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(style(&s, "ZTEST").font, "isocp.shx");
    assert_eq!(current(&s), "ZTEST");
    let mut s = Session::new();
    s.cmdline("(command \"-STYLE\" \"ZTEST\" \"isocp.shx\" 0 1 0 \"N\" \"N\" \"N\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(style(&s, "ZTEST").font, "isocp.shx");
    let mark = s.log_mark();
    s.cmdline("(cdr (assoc 2 (tblsearch \"STYLE\" \"ZTEST\")))").unwrap();
    assert!(s.log_since(mark).iter().any(|l| l.contains("\"ZTEST\"")), "{:?}", s.log_since(mark));
}
