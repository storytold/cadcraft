//! PASTESPEC: the same clipboard pasted as different things, by the JSON form, by the prompts and
//! as the window starts it.

use cadcraft_engine::cmd::file::{base64_encode, set_image_decoder};
use cadcraft_engine::cmd::{PasteAs, paste_formats, pasted_text_lines};
use cadcraft_engine::doc::{EntityKind, Raster};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn kinds(s: &Session) -> Vec<EntityKind> {
    s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect()
}

fn png() -> Vec<u8> {
    crate::refedit_xref::hooks();
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let px = (0..8).flat_map(|i| [i * 30, 255 - i * 30, 7, 255]).collect();
    cadcraft_io::raster::encode_png(&Raster::new(4, 2, px).unwrap()).unwrap()
}

/// A drawing with a line from the origin, copied.
fn copied() -> Session {
    let mut s = Session::new();
    let r = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("copyclip", &json!({ "handles": r["handles"] })).unwrap();
    s
}

#[test]
fn text_from_another_program_becomes_one_multiline_text_as_it_reads() {
    let mut s = Session::new();
    let text = "\u{feff}\r\n  C:\\Plans {A}\r\n\r\nx\t1\u{0}\r\n\r\n";
    s.execute("pastespec", &json!({ "as": "mtext", "text": text, "at": [5, 6], "height": 2, "width": 40 })).unwrap();
    let made = kinds(&s);
    let [EntityKind::MText(t)] = made.as_slice() else { panic!("one text") };
    assert_eq!((t.insert.xy(), t.height, t.width), (Vec2::new(5.0, 6.0), 2.0, 40.0));
    let shown = cadcraft_fonts::plain_mtext(&t.contents);
    assert_eq!(shown.trim_end().lines().collect::<Vec<_>>(), ["  C:\\Plans {A}", "", "x\t1"]);
    s.undo().unwrap();
    assert!(kinds(&s).is_empty());
}

#[test]
fn single_line_texts_go_down_from_the_point_and_an_empty_line_keeps_its_place() {
    let mut s = Session::new();
    let r = s.execute("pastespec", &json!({ "as": "text", "text": "one\ntwo\n\nfour", "at": [1, 100], "height": 3 })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 3);
    let texts: Vec<_> = kinds(&s).into_iter().filter_map(|k| if let EntityKind::Text(t) = k { Some(t) } else { None }).collect();
    assert_eq!(texts.iter().map(|t| t.value.as_str()).collect::<Vec<_>>(), ["one", "two", "four"]);
    let y: Vec<f64> = texts.iter().map(|t| t.insert.y).collect();
    assert_eq!(y[0], 100.0);
    assert!(y[0] - y[1] > 3.0, "the lines do not touch");
    assert!((y[1] - y[2] - 2.0 * (y[0] - y[1])).abs() < 1e-9);
    s.undo().unwrap();
    assert!(kinds(&s).is_empty(), "one step takes all of them back");
}

#[test]
fn the_formats_are_those_the_clipboard_has_the_usual_one_first() {
    let data = base64_encode(&png());
    let mut s = Session::new();
    let list = |s: &mut Session, p: Value| {
        let mut p = p;
        p["list"] = json!(true);
        let r = s.execute("pastespec", &p).unwrap();
        r["formats"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert!(list(&mut s, json!({})).is_empty());
    assert_eq!(list(&mut s, json!({ "text": "a\tb", "data": data })), ["table", "mtext", "text", "image"]);
    assert_eq!(list(&mut s, json!({ "text": "a note" })), ["mtext", "text"]);
    assert_eq!(list(&mut s, json!({ "text": "a note", "data": data }))[0], "mtext");
    assert_eq!(list(&mut s, json!({ "text": "one\ntwo", "data": data }))[0], "image", "as Ctrl+V does");
    assert!(list(&mut s, json!({ "text": " \r\n\t" })).is_empty());
    // A picture that PASTEIMAGE would refuse is not listed.
    for bad in ["", "x", "bm90IGEgcG5n"] {
        assert_eq!(list(&mut s, json!({ "text": "a note", "data": bad })), ["mtext", "text"], "{bad:?}");
    }
    assert!(list(&mut s, json!({ "data": "" })).is_empty());
    assert_eq!(s.state().unwrap().undo.len(), 0, "asking leaves no undo step");

    let mut s = copied();
    assert_eq!(list(&mut s, json!({})), ["objects", "block"]);
    s.execute("new", &json!({})).unwrap();
    assert_eq!(list(&mut s, json!({})), ["objects", "block", "original"]);
}

#[test]
fn each_format_makes_what_it_says_in_one_undo_step() {
    let png = png();
    let mut s = copied();
    s.execute("new", &json!({})).unwrap();
    for f in PasteAs::ALL {
        let p = json!({ "as": f.id(), "text": "a\tb", "data": base64_encode(&png), "at": [20, 30] });
        let json_form = {
            let r = s.execute("pastespec", &p).unwrap();
            assert_eq!(r["as"], f.id());
            assert!(r["handle"].is_string() || r["handles"].as_array().is_some_and(|h| !h.is_empty()), "{r}");
            kinds(&s)
        };
        s.undo().unwrap();
        assert!(kinds(&s).is_empty(), "{f:?}");

        s.start_paste_special(f, "a\tb", &png).unwrap();
        assert_eq!(s.last_command.as_deref(), Some("pastespec"));
        if f != PasteAs::Original {
            assert!(!s.preview(Vec2::ZERO).is_empty() || s.drag(Vec2::ZERO).is_some(), "{f:?} shows at the cursor");
            s.input(Input::Point(Vec2::new(20.0, 30.0))).unwrap();
        }
        assert!(s.running.is_none(), "{f:?}");
        let asked = kinds(&s);
        assert_eq!(asked.iter().map(EntityKind::type_name).collect::<Vec<_>>(), json_form.iter().map(EntityKind::type_name).collect::<Vec<_>>());
        s.undo().unwrap();
        assert!(kinds(&s).is_empty(), "{f:?}");
    }
}

#[test]
fn the_height_can_be_changed_before_the_text_is_placed() {
    let mut s = Session::new();
    s.start_paste_special(PasteAs::MText, "a note", &[]).unwrap();
    s.cmdline("H").unwrap();
    let _ = s.cmdline("-1");
    assert!(s.prompt_text().contains("height"), "a height below 0 is asked for again: {}", s.prompt_text());
    s.cmdline("7").unwrap();
    s.cmdline("W").unwrap();
    s.cmdline("50").unwrap();
    s.cmdline("10,10").unwrap();
    let made = kinds(&s);
    let [EntityKind::MText(t)] = made.as_slice() else { panic!("one text") };
    assert_eq!((t.height, t.width), (7.0, 50.0));
    let size = s.doc().unwrap().header.f64("TEXTSIZE", 0.0);
    assert_eq!(size, 7.0, "new text has the height from now on");
    // Esc after the option leaves the drawing as it was.
    s.start_paste_special(PasteAs::Text, "a note", &[]).unwrap();
    s.cmdline("H").unwrap();
    s.cmdline("9").unwrap();
    s.cancel();
    assert_eq!(s.doc().unwrap().header.f64("TEXTSIZE", 0.0), size);
    assert_eq!(kinds(&s).len(), 1);
}

#[test]
fn text_placed_at_the_prompt_reads_along_the_current_ucs() {
    let mut s = Session::new();
    s.execute("ucs", &json!({ "option": "z", "angle": 90 })).unwrap();
    for kind in [PasteAs::Text, PasteAs::MText] {
        s.start_paste_special(kind, "one\ntwo", &[]).unwrap();
        s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    }
    let made = kinds(&s);
    let [EntityKind::Text(one), EntityKind::Text(two), EntityKind::MText(both)] = made.as_slice() else { panic!("{made:?}") };
    for angle in [one.rotation, two.rotation, both.rotation] {
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }
    let step = two.insert.xy() - one.insert.xy();
    assert!(step.x > one.height && step.y.abs() < 1e-9, "the next line is below the first as it reads: {step:?}");
}

#[test]
fn text_placed_at_a_point_with_a_height_is_at_that_height() {
    let mut s = Session::new();
    for kind in [PasteAs::Text, PasteAs::MText] {
        s.start_paste_special(kind, "a note", &[]).unwrap();
        s.cmdline("1,2,30").unwrap();
    }
    let made = kinds(&s);
    let [EntityKind::Text(line), EntityKind::MText(all)] = made.as_slice() else { panic!("{made:?}") };
    assert_eq!((line.insert.z, all.insert.z), (30.0, 30.0));
}

#[test]
fn a_script_chooses_by_keyword() {
    let mut s = copied();
    s.cmdline("PASTESPEC").unwrap();
    assert!(s.preview(Vec2::new(5.0, 5.0)).is_empty(), "nothing is placed yet");
    s.cmdline("B").unwrap();
    s.cmdline("50,50").unwrap();
    assert!(matches!(kinds(&s).as_slice(), [EntityKind::Line(_), EntityKind::Insert(_)]));

    s.execute("new", &json!({})).unwrap();
    s.cmdline("PASTESPEC").unwrap();
    s.cmdline("R").unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s).len(), 1);
}

#[test]
fn what_can_not_be_pasted_is_refused_and_changes_nothing() {
    let mut s = copied();
    let before = kinds(&s).len();
    let long = "x".repeat(300 << 10);
    let many = "x\n".repeat(6_000);
    for p in [
        json!({}),
        json!({ "as": "link" }),
        json!({ "as": "mtext" }),
        json!({ "as": "mtext", "text": " \n" }),
        json!({ "as": "mtext", "text": long }),
        json!({ "as": "text", "text": many }),
        json!({ "as": "text", "text": "a", "height": 0 }),
        json!({ "as": "text", "text": "a", "at": "here" }),
        json!({ "as": "mtext", "text": "a", "width": -1 }),
        json!({ "as": "table", "text": "no cells" }),
        json!({ "as": "image", "data": "bm90IGEgcG5n" }),
        json!({ "as": "original" }),
        json!({ "as": "objects", "at": [10] }),
        json!({ "as": "block", "at": "here" }),
        json!({ "as": "table", "text": "a\tb", "at": [1, "x"] }),
    ] {
        assert!(s.execute("pastespec", &p).is_err(), "{p}");
    }
    assert_eq!(kinds(&s).len(), before);
    assert!(paste_formats(&Session::new(), Some(&long), false).is_empty());
    // A choice that can't start leaves the running command alone.
    s.cmdline("LINE").unwrap();
    assert!(s.start_paste_special(PasteAs::Table, "no cells", &[]).is_err());
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("line"));
}

#[test]
fn every_kind_of_line_break_ends_a_line() {
    assert_eq!(pasted_text_lines("a\rb\r\nc\nd\u{2028}e\u{b}f").unwrap(), ["a", "b", "c", "d", "e", "f"]);
}
