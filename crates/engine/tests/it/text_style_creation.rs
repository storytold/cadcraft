//! New text follows its style as AutoCAD's does: a fixed-height style isn't asked for a height,
//! an annotative style is asked for the paper height, TEXT takes the style's width factor and
//! obliquing angle, the Style option picks the style, and Enter at the start point continues
//! below the last TEXT.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, HAlign, MText, Text, VAlign};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

fn lines(s: &mut Session, input: &[&str]) {
    for l in input {
        s.cmdline(l).unwrap_or_else(|e| panic!("{l:?}: {e:?}"));
    }
}

fn texts(s: &Session) -> Vec<Text> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.clone()) } else { None }).collect()
}

fn mtexts(s: &Session) -> Vec<MText> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::MText(t) = &e.kind { Some(t.clone()) } else { None }).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_fixed_height_style_is_not_asked_for_a_height() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Fixed", "height": 2.5 })).unwrap();
    s.cmdline("TEXT").unwrap();
    assert!(s.log.iter().any(|l| l.contains("\"Fixed\"") && l.contains("Text height:  2.5000")), "{:?}", s.log);
    s.cmdline("0,0").unwrap();
    assert!(s.prompt_text().contains("Specify rotation angle of text"), "{}", s.prompt_text());
    lines(&mut s, &["0", "Hello", ""]);
    assert_eq!(texts(&s)[0].height, 2.5);
    // TEXTSIZE isn't changed by a fixed height; JSON text takes the fixed height by default.
    assert_eq!(s.doc().unwrap().header.f64("TEXTSIZE", 0.0), 0.2);
    s.execute("text", &json!({ "at": [0, 10], "text": "Json" })).unwrap();
    assert_eq!(texts(&s)[1].height, 2.5);
    s.execute("text", &json!({ "at": [0, 20], "text": "Own", "height": 1 })).unwrap();
    assert_eq!(texts(&s)[2].height, 1.0, "an explicit height is kept");
}

#[test]
fn new_text_takes_the_styles_width_factor_and_oblique_angle() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Narrow", "widthFactor": 0.8, "oblique": 15 })).unwrap();
    lines(&mut s, &["TEXT", "0,0", "1", "0", "Typed", ""]);
    s.execute("text", &json!({ "at": [0, 5], "text": "Json" })).unwrap();
    s.execute("style", &json!({ "name": "Plain", "current": false })).unwrap();
    s.execute("text", &json!({ "at": [0, 10], "text": "Other", "style": "plain" })).unwrap();
    let t = texts(&s);
    for x in &t[..2] {
        assert_eq!((x.style.as_str(), x.width_factor), ("Narrow", 0.8));
        assert!(close(x.oblique.to_degrees(), 15.0));
    }
    assert_eq!((t[2].style.as_str(), t[2].width_factor, t[2].oblique), ("Plain", 1.0, 0.0));
    // Changing the style afterwards leaves existing text as it is.
    s.execute("style", &json!({ "name": "Narrow", "widthFactor": 1.5 })).unwrap();
    assert_eq!(texts(&s)[0].width_factor, 0.8);
    assert!(s.execute("text", &json!({ "at": [0, 0], "text": "x", "style": "Nope" })).is_err());
}

#[test]
fn an_annotative_style_is_asked_for_the_paper_height() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true })).unwrap();
    lines(&mut s, &["TEXT", "0,0"]);
    assert!(s.prompt_text().contains("Specify paper text height"), "{}", s.prompt_text());
    lines(&mut s, &["0.125", "0", "Note", ""]);
    let d = s.doc().unwrap();
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).unwrap();
    assert!(cadcraft_engine::doc::is_annotative(e));
    assert_eq!(texts(&s)[0].height, 0.125);
}

#[test]
fn the_style_option_makes_a_style_current() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Title", "height": 5, "current": false })).unwrap();
    lines(&mut s, &["TEXT", "S"]);
    assert!(s.prompt_text().contains("Enter style name or [?] <Standard>"), "{}", s.prompt_text());
    // ? lists the styles, then asks for the name again.
    lines(&mut s, &["?", ""]);
    assert!(s.log.iter().any(|l| l.contains("Style name: \"Title\"")), "{:?}", s.log);
    let _ = s.cmdline("Nope");
    assert!(s.log.iter().any(|l| l.contains("Cannot find text style \"Nope\".")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Enter style name"), "asked again: {}", s.prompt_text());
    s.cmdline("title").unwrap();
    assert_eq!(s.doc().unwrap().header.str("TEXTSTYLE", ""), "Title");
    assert!(s.log.iter().any(|l| l.contains("Current text style:  \"Title\"  Text height:  5.0000")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Specify start point of text"), "{}", s.prompt_text());
    // Title fixes the height: the next question is the rotation.
    s.cmdline("0,0").unwrap();
    assert!(s.prompt_text().contains("Specify rotation angle of text"), "{}", s.prompt_text());
    lines(&mut s, &["0", "Big", ""]);
    assert_eq!(texts(&s)[0].style, "Title");
    assert_eq!(texts(&s)[0].height, 5.0);
}

#[test]
fn a_justification_that_is_no_option_is_asked_again() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "J"]);
    let _ = s.cmdline("X");
    assert!(s.log.iter().any(|l| l.contains("Invalid option keyword.")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Enter an option"), "asked again: {}", s.prompt_text());
    s.cmdline("MC").unwrap();
    lines(&mut s, &["0,0", "2", "0", "Centered", ""]);
    assert_eq!(texts(&s)[0].halign, cadcraft_engine::doc::HAlign::Center);
    // Enter leaves the question, as the start point's prompt shows.
    lines(&mut s, &["TEXT", "J", ""]);
    assert!(s.prompt_text().contains("Specify start point of text"), "{}", s.prompt_text());
    s.cancel();
}

#[test]
fn enter_at_the_start_point_continues_below_the_last_text() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "J", "MC", "10,10", "2", "90", "First", ""]);
    s.execute("style", &json!({ "name": "Other" })).unwrap();
    lines(&mut s, &["TEXT", ""]);
    assert!(s.prompt_text().contains("Enter text"), "no height or rotation asked: {}", s.prompt_text());
    lines(&mut s, &["Second", "Third", ""]);
    let t = texts(&s);
    assert_eq!(t.len(), 3);
    for (i, x) in t.iter().enumerate().skip(1) {
        assert_eq!((x.height, x.halign, x.valign), (2.0, HAlign::Center, VAlign::Middle));
        assert!(close(x.rotation.to_degrees(), 90.0));
        assert_eq!(x.style, "Standard", "the continued text's style, not the current one");
        // Rotated 90°: lines go to +X, one line spacing (5/3 of the height) apart.
        let p = x.justify_point();
        assert!(close(p.x, 10.0 + 2.0 * 5.0 / 3.0 * i as f64) && close(p.y, 10.0), "line {i}: {p:?}");
    }
    // With no text in the drawing, Enter ends the command.
    let mut empty = Session::new();
    lines(&mut empty, &["TEXT", ""]);
    assert!(empty.running.is_none());
    assert!(texts(&empty).is_empty());
}

#[test]
fn enter_at_the_start_point_does_not_continue_with_an_unusable_height() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "10,10", "2", "0", "First", ""]);
    assert_eq!(texts(&s).len(), 1);
    // The last text's height and TEXTSIZE are both unusable: nothing spaces the next line.
    {
        let d = s.doc_mut().unwrap();
        d.header.set_f64("TEXTSIZE", 0.0);
        let handle = d.model.iter().next().expect("the first text").handle;
        d.model.modify(handle, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.height = 0.0;
            }
        });
    }
    lines(&mut s, &["TEXT", ""]);
    assert!(s.running.is_none(), "Enter ends the command: {}", s.prompt_text());
    assert_eq!(texts(&s).len(), 1, "no text of height 0 was made");
}

/// Edits the drawing's only TEXT in place.
fn edit_first_text(s: &mut Session, edit: impl FnOnce(&mut Text)) {
    let d = s.doc_mut().unwrap();
    let handle = d.model.iter().next().expect("the first text").handle;
    d.model.modify(handle, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            edit(t);
        }
    });
}

#[test]
fn continuing_below_an_imported_zero_height_text_spaces_by_the_height_it_is_drawn_at() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "10,10", "2", "0", "First", ""]);
    // A DXF height of 0 is read as 1e-9: the text draws at TEXTSIZE, so the lines are spaced by it
    s.doc_mut().unwrap().header.set_f64("TEXTSIZE", 3.0);
    edit_first_text(&mut s, |t| t.height = 1e-9);
    lines(&mut s, &["TEXT", "", "Second", ""]);
    let t = texts(&s);
    assert_eq!(t.len(), 2);
    let p = t[1].justify_point();
    assert!(close(t[1].height, 3.0), "{}", t[1].height);
    assert!(close(p.x, 10.0) && close(p.y, 10.0 - 3.0 * 5.0 / 3.0), "{p:?}");
}

#[test]
fn continuing_below_a_fit_text_follows_its_two_points() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "0,0", "2", "0", "First", ""]);
    // Fit along +Y with a stored rotation of 0: the text is drawn at 90°, so the next line goes to +X
    edit_first_text(&mut s, |t| {
        t.halign = HAlign::Fit;
        t.align_pt = Some(Vec3::new(0.0, 10.0, 0.0));
        t.rotation = 0.0;
    });
    lines(&mut s, &["TEXT", "", "Second", ""]);
    let t = texts(&s);
    assert_eq!(t.len(), 2);
    assert!(close(t[1].rotation.to_degrees(), 90.0), "{}", t[1].rotation.to_degrees());
    assert_eq!((t[1].halign, t[1].valign), (HAlign::Left, VAlign::Baseline));
    let p = t[1].justify_point();
    assert!(close(p.x, 2.0 * 5.0 / 3.0) && close(p.y, 0.0), "{p:?}");
}

#[test]
fn continuing_below_an_aligned_text_spaces_by_the_height_its_points_fit_it_to() {
    let mut s = Session::new();
    lines(&mut s, &["TEXT", "0,0", "2", "0", "First", ""]);
    // Aligned along +Y to a point 100 units out: drawn far taller than its stored height of 2
    edit_first_text(&mut s, |t| {
        t.halign = HAlign::Aligned;
        t.align_pt = Some(Vec3::new(0.0, 100.0, 0.0));
        t.rotation = 0.0;
    });
    lines(&mut s, &["TEXT", "", "Second", ""]);
    let t = texts(&s);
    assert_eq!(t.len(), 2);
    assert!(t[1].height > 2.0, "the next line takes the height the aligned text is drawn at: {}", t[1].height);
    // The next line is spaced by that height, along the aligned text's direction (+X here)
    let p = t[1].justify_point();
    assert!(close(p.x, t[1].height * 5.0 / 3.0) && close(p.y, 0.0), "{p:?}");
}

#[test]
fn continuing_below_a_huge_text_never_places_text_at_infinity() {
    let mut s = Session::new();
    s.execute("text", &json!({ "at": [0, 0], "text": "Huge", "height": 1e308 })).unwrap();
    // One line spacing below still fits a float; the line after it would not, and is refused.
    lines(&mut s, &["TEXT", "", "Below"]);
    let _ = s.cmdline("Beyond");
    assert!(s.log.iter().any(|l| l.contains("beyond the drawing's limits")), "{:?}", s.log);
    s.cancel();
    let t = texts(&s);
    assert_eq!(t.len(), 2, "the line that fits is placed");
    assert!(t.iter().all(|x| x.insert.x.is_finite() && x.insert.y.is_finite()), "{t:?}");
}

#[test]
fn a_bad_style_field_from_a_file_keeps_the_good_one() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Loaded", "widthFactor": 0.7, "oblique": 20 })).unwrap();
    s.doc_mut().unwrap().text_styles.by_name_mut("Loaded").unwrap().oblique = f64::NAN;
    s.execute("text", &json!({ "at": [0, 0], "text": "a" })).unwrap();
    {
        let st = s.doc_mut().unwrap().text_styles.by_name_mut("Loaded").unwrap();
        st.oblique = 20f64.to_radians();
        st.width_factor = f64::INFINITY;
    }
    s.execute("text", &json!({ "at": [0, 5], "text": "b" })).unwrap();
    let t = texts(&s);
    assert_eq!((t[0].width_factor, t[0].oblique), (0.7, 0.0), "the width factor is kept");
    assert_eq!(t[1].width_factor, 1.0);
    assert!(close(t[1].oblique.to_degrees(), 20.0), "the oblique angle is kept");
}

#[test]
fn mtext_starts_with_a_fixed_style_height() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Fixed", "height": 3 })).unwrap();
    lines(&mut s, &["MTEXT", "0,0", "20,-10", "Para", ""]);
    s.execute("mtext", &json!({ "at": [0, 20], "text": "Json" })).unwrap();
    // The Style option takes a fixed style's height too.
    s.execute("style", &json!({ "name": "Free" })).unwrap();
    s.execute("style", &json!({ "name": "Tall", "height": 7, "current": false })).unwrap();
    lines(&mut s, &["MTEXT", "0,40", "S", "Tall", "20,30", "Tall text", ""]);
    let heights: Vec<f64> = mtexts(&s).iter().map(|m| m.height).collect();
    assert_eq!(heights, [3.0, 3.0, 7.0]);
}

#[test]
fn hostile_text_input_never_panics() {
    // A caught panic comes back as an internal error: refused input may fail, but never so.
    let not_internal = |r: &Result<_, cadcraft_engine::EngineError>, what: &str| {
        assert!(!matches!(r, Err(cadcraft_engine::EngineError::Internal(..))), "{what}: {:?}", r.as_ref().err());
    };
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Weird", "height": 1e308, "widthFactor": 1e-300 })).unwrap();
    for script in [
        vec!["TEXT", "S", "?", &"*".repeat(50_000)],
        vec!["TEXT", "S", &"x".repeat(100_000)],
        vec!["TEXT", "0,0", "0", "x", ""],
        vec!["TEXT", "", "", "", ""],
    ] {
        for l in script {
            not_internal(&s.cmdline(l).map(|_| ()), l);
        }
        s.cancel();
    }
    for p in [
        json!({ "at": [0, 0], "text": "x", "style": 5 }),
        json!({ "at": [0, 0], "text": "x", "height": f64::MAX }),
        json!({ "at": [0, 0], "text": "x", "height": -1 }),
    ] {
        for cmd in ["text", "mtext"] {
            not_internal(&s.execute(cmd, &p).map(|_| ()), cmd);
        }
    }
}
