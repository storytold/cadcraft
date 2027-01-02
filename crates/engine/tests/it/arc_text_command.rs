//! ARCTEXT makes text along an arc and changes one that is there (#5372).

use cadcraft_engine::doc::{ArcText, ArcTextAlign, Entity, EntityKind, Handle, Space};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

/// A drawing with the top half of a circle of radius 20 about 5,5.
fn session() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("arc", &json!({ "center": [5, 5], "radius": 20, "start": 0, "end": 180 })).unwrap();
    (s, handle(&r))
}

fn handle(r: &Value) -> Handle {
    Handle::parse_hex(r["handle"].as_str().unwrap_or_else(|| panic!("{r}"))).unwrap()
}

fn entity(s: &Session, h: Handle) -> &Entity {
    s.doc().unwrap().entity(h).unwrap()
}

fn get(s: &Session, h: Handle) -> ArcText {
    match &entity(s, h).kind {
        EntityKind::ArcText(t) => t.clone(),
        k => panic!("{k:?}"),
    }
}

/// The texts along an arc in model space, in the order they were made.
fn texts(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::ArcText(_))).map(|e| e.handle).collect()
}

#[test]
fn a_new_text_stands_on_its_arc_in_the_drawings_current_style_and_colour() {
    let (mut s, arc) = session();
    s.execute("setvar", &json!({ "name": "TEXTSIZE", "value": 1.5 })).unwrap();
    let r = s.execute("arctext", &json!({ "handle": arc.hex(), "text": "RING ROAD", "justify": "center", "bold": true, "color": 1 })).unwrap();
    assert_eq!((&r["created"], r.get("ignored"), r.get("unused")), (&json!(true), None, None), "{r}");
    let (h, t) = (handle(&r), get(&s, handle(&r)));
    assert_eq!((t.center.xy(), t.radius, t.arc), (Vec2::new(5.0, 5.0), 20.0, Some(arc)));
    assert_eq!((t.value.as_str(), t.height, t.align, t.bold), ("RING ROAD", 1.5, ArcTextAlign::Center, true));
    assert_eq!(entity(&s, h).common.color, cadcraft_engine::doc::color::Color::from_aci(1));
    let low = ArcText { value: "gjpq".into(), underline: true, ..t.clone() };
    let drawn = cadcraft_engine::render::arc_text_in(s.doc().unwrap(), &low).shaped;
    assert!(drawn.strokes.iter().flatten().all(|p| p.dist(t.center.xy()) > t.radius), "clear of the arc");
    // One undo takes back all of it.
    s.execute("undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().entity(h).is_none() && s.doc().unwrap().entity(arc).is_some());
}

/// A style of a fixed height and width gives both, unless the call has its own.
#[test]
fn the_style_sizes_a_new_text() {
    let (mut s, arc) = session();
    let mut st = s.doc().unwrap().text_style("Standard").unwrap().clone();
    (st.name, st.height, st.width_factor) = ("SIGNS".into(), 3.0, 0.7);
    s.doc_mut().unwrap().text_styles.push(st);
    let r = s.execute("arctext", &json!({ "handle": arc.hex(), "text": "A", "style": "signs" })).unwrap();
    let t = get(&s, handle(&r));
    assert_eq!((t.style.as_str(), t.height, t.width_factor), ("SIGNS", 3.0, 0.7));
    let r = s.execute("arctext", &json!({ "handle": arc.hex(), "text": "A", "style": "signs", "height": 1, "widthFactor": 2 })).unwrap();
    let t = get(&s, handle(&r));
    assert_eq!((t.height, t.width_factor), (1.0, 2.0));
}

#[test]
fn a_text_that_is_there_takes_only_what_is_given() {
    let (mut s, arc) = session();
    let h = handle(&s.execute("arctext", &json!({ "handle": arc.hex(), "text": "RING ROAD", "height": 2 })).unwrap());
    let was = get(&s, h);
    let r = s.execute("arctext", &json!({ "handle": h.hex(), "side": "concave", "direction": "inward", "leftOffset": 4 })).unwrap();
    assert_eq!((handle(&r), &r["created"], &r["changed"]), (h, &json!(false), &json!(true)));
    assert_eq!(get(&s, h), ArcText { concave: true, inward: true, left_offset: 4.0, ..was });
    // The same again changes nothing and leaves no undo step: one undo goes back to the start.
    let r = s.execute("arctext", &json!({ "handle": h.hex(), "side": "concave" })).unwrap();
    assert_eq!(r["changed"], json!(false));
    s.execute("undo", &json!({})).unwrap();
    assert!(!get(&s, h).concave);
}

/// What it can't do is refused before anything changes; what it kept for nothing is said.
#[test]
fn what_cannot_be_is_refused_and_what_has_no_effect_is_said() {
    let (mut s, arc) = session();
    let circle = handle(&s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap());
    let before = s.doc().unwrap().model.len();
    for p in [
        json!({ "handle": arc.hex() }),
        json!({ "handle": arc.hex(), "text": "  " }),
        json!({ "handle": arc.hex(), "text": 5 }),
        json!({ "handle": arc.hex(), "text": "A", "height": 0 }),
        json!({ "handle": arc.hex(), "text": "A", "height": "tall" }),
        json!({ "handle": arc.hex(), "text": "A", "justify": "middle" }),
        json!({ "handle": arc.hex(), "text": "A", "side": "left" }),
        json!({ "handle": arc.hex(), "text": "A", "bold": "yes" }),
        json!({ "handle": arc.hex(), "text": "A", "style": "NONE" }),
        json!({ "handle": arc.hex(), "text": "A", "color": "nocolour" }),
        json!({ "handle": arc.hex(), "text": "A", "side": "concave", "height": 21 }),
        json!({ "handle": circle.hex(), "text": "A" }),
        json!({ "handles": [arc.hex(), circle.hex()], "text": "A" }),
        json!({ "handle": "FFFF", "text": "A" }),
        json!({ "text": "A" }),
    ] {
        assert!(s.execute("arctext", &p).is_err(), "{p}");
        assert_eq!(s.doc().unwrap().model.len(), before, "{p}");
    }
    let r = s.execute("arctext", &json!({ "handle": arc.hex(), "text": "A", "letterSpacing": 2, "leftOffset": 1, "radius": 9 })).unwrap();
    assert_eq!((&r["unused"], &r["ignored"]), (&json!(["letterSpacing"]), &json!(["radius"])), "{r}");
    assert_eq!(get(&s, handle(&r)).radius, 20.0);
}

#[test]
fn a_locked_text_stays_and_a_locked_arc_can_carry_a_new_one() {
    let (mut s, arc) = session();
    let h = handle(&s.execute("arctext", &json!({ "handle": arc.hex(), "text": "RING" })).unwrap());
    let d = s.doc_mut().unwrap();
    d.ensure_layer("SHUT");
    for h in [arc, h] {
        d.modify_entity(h, |e| e.common.layer = "SHUT".into()).unwrap();
    }
    d.layer_mut("SHUT").unwrap().locked = true;
    let e = s.execute("arctext", &json!({ "handle": h.hex(), "text": "ROAD" })).unwrap_err();
    assert!(e.to_string().contains("locked"), "{e}");
    assert_eq!(get(&s, h).value, "RING");
    s.execute("arctext", &json!({ "handle": arc.hex(), "text": "ROAD" })).unwrap();
    assert_eq!(texts(&s).len(), 2);
}

/// Named by its handle, an arc on a sheet gets its text there while model space is current.
#[test]
fn the_text_goes_where_its_arc_is() {
    let mut s = Session::new();
    let name = s.doc().unwrap().layouts.iter().find(|l| !l.name.eq_ignore_ascii_case("Model")).unwrap().name.clone();
    let space = Space::Paper(name);
    let arc = cadcraft_engine::doc::Arc { center: Vec2::ZERO.to3(4.0), radius: 20.0, start: 0.0, end: 3.0 };
    let arc = s.doc_mut().unwrap().add(&space, Default::default(), EntityKind::Arc(arc)).unwrap();
    let h = handle(&s.execute("arctext", &json!({ "handle": arc.hex(), "text": "A" })).unwrap());
    assert_eq!(s.doc().unwrap().space_of(h), Some(space));
    assert_eq!(get(&s, h).center.z, 4.0, "at the arc's height");
}

/// The prompts: words with spaces, each kind of answer, a preview of the result, one undo step.
#[test]
fn the_prompts_make_a_text() {
    let (mut s, arc) = session();
    s.cmdline("ARCTEXT").unwrap();
    s.input(Input::Pick(vec![arc])).unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Enter text");
    s.cmdline("Left Road").unwrap();
    for (option, answer) in [("H", "2"), ("J", "Right"), ("SI", "Inside"), ("D", "Inward"), ("SP", "0.5"), ("RO", "3"), ("I", "Yes"), ("C", "red")] {
        s.cmdline(option).unwrap();
        s.cmdline(answer).unwrap();
    }
    let preview = s.preview(Vec2::ZERO);
    s.input(Input::Enter).unwrap();
    assert!(s.current_prompt().is_none());
    let [h] = texts(&s)[..] else { panic!("{:?}", texts(&s)) };
    let t = get(&s, h);
    assert_eq!((t.value.as_str(), t.height, t.align), ("Left Road", 2.0, ArcTextAlign::Right));
    assert_eq!((t.concave, t.inward, t.spacing, t.right_offset, t.italic, t.bold), (true, true, 0.5, 3.0, true, false));
    assert_eq!(preview.len(), 1);
    assert_eq!((&preview[0].kind, preview[0].common.color), (&EntityKind::ArcText(t), entity(&s, h).common.color));
    s.execute("undo", &json!({})).unwrap();
    assert!(texts(&s).is_empty() && s.doc().unwrap().entity(arc).is_some());
}

/// A refused answer is asked again and the rest is kept; the choices follow the justification.
#[test]
fn the_prompts_change_a_text_and_ask_again() {
    let (mut s, arc) = session();
    let h = handle(&s.execute("arctext", &json!({ "handle": arc.hex(), "text": "RING", "height": 2 })).unwrap());
    s.set_selection(vec![h]);
    s.cmdline("ATEXT").unwrap();
    // Already selected: straight to the options, and Fit sets the space between the letters itself.
    let offers = |s: &Session, w: &str| s.current_prompt().unwrap().keywords.iter().any(|k| k == w);
    assert!(offers(&s, "Text") && !offers(&s, "SPacing"));
    s.cmdline("H").unwrap();
    let asked = s.current_prompt().unwrap().message.clone();
    for wrong in ["-1", "0", "tall"] {
        let _ = s.cmdline(wrong);
        assert_eq!(s.current_prompt().unwrap().message, asked, "{wrong}");
    }
    s.cmdline("1").unwrap();
    s.cmdline("ST").unwrap();
    s.cmdline("NONE").unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("J").unwrap();
    s.cmdline("Left").unwrap();
    assert!(offers(&s, "SPacing") && offers(&s, "LeftOffset") && !offers(&s, "RightOffset"));
    // Too deep inside the arc to show: it says so and keeps asking.
    for w in ["SI", "Inside", "O", "30"] {
        s.cmdline(w).unwrap();
    }
    s.input(Input::Enter).unwrap();
    assert!(s.current_prompt().is_some());
    for w in ["O", "1", "X"] {
        s.cmdline(w).unwrap();
    }
    assert!(s.current_prompt().is_none());
    let t = get(&s, h);
    assert_eq!((t.value.as_str(), t.height, t.align, t.concave, t.offset), ("RING", 1.0, ArcTextAlign::Left, true, 1.0));
    assert_eq!(texts(&s), [h]);
}

/// Something else picked is refused with a reason; leaving early changes nothing.
/// What is shown while the command asks has the colour the text gets, a true colour too.
#[test]
fn the_preview_has_the_colour_of_the_text() {
    let (mut s, arc) = session();
    s.execute("setvar", &json!({ "name": "CECOLOR", "value": "RGB:10,120,200" })).unwrap();
    s.execute("select", &json!({ "handles": [arc.hex()] })).unwrap();
    s.cmdline("ARCTEXT").unwrap();
    s.cmdline("ROAD").unwrap();
    let shown = s.running.as_ref().unwrap().machine.preview_objects(&s, Vec2::ZERO)[0].common.color;
    s.cmdline("").unwrap();
    assert_eq!(entity(&s, texts(&s)[0]).common.color, shown);
    assert!(matches!(shown, cadcraft_engine::doc::color::Color::True(_)), "{shown:?}");
}

/// A big font goes with a font of the text's own, as in the file.
#[test]
fn a_big_font_is_taken_with_a_font() {
    let (mut s, arc) = session();
    let p = |font: Value| json!({ "handle": arc.hex(), "text": "ROAD", "font": font, "bigFont": "big.shx" });
    let why = s.execute("arctext", &p(Value::Null)).unwrap_err().to_string();
    assert!(why.contains("bigFont") && texts(&s).is_empty(), "{why}");
    let h = handle(&s.execute("arctext", &p(json!("txt.shx"))).unwrap());
    assert_eq!((get(&s, h).font.as_str(), get(&s, h).big_font.as_str()), ("txt.shx", "big.shx"));
}

/// A layer locked from elsewhere while the command asks is locked all the same.
#[test]
fn a_text_locked_meanwhile_is_not_changed() {
    let (mut s, arc) = session();
    let h = handle(&s.execute("arctext", &json!({ "handle": arc.hex(), "text": "ROAD" })).unwrap());
    s.execute("select", &json!({ "handles": [h.hex()] })).unwrap();
    for l in ["ARCTEXT", "T", "LANE"] {
        s.cmdline(l).unwrap();
    }
    let layer = entity(&s, h).common.layer.clone();
    s.execute("layer.set", &json!({ "name": layer, "locked": true })).unwrap();
    let _ = s.cmdline("");
    assert_eq!(get(&s, h).value, "ROAD");
}

#[test]
fn leaving_the_prompts_changes_nothing() {
    let (mut s, arc) = session();
    let circle = handle(&s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap());
    let before = s.doc().unwrap().model.clone();
    s.cmdline("ARCTEXT").unwrap();
    s.input(Input::Pick(vec![circle])).unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select an arc or a text along an arc");
    s.input(Input::Pick(vec![arc])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.current_prompt().is_none(), "no words, no text");
    assert!(s.selection().is_empty(), "the next command does not start with the arc picked for this one");
    s.cmdline("ARCTEXT").unwrap();
    s.input(Input::Pick(vec![arc])).unwrap();
    s.cmdline("RING").unwrap();
    s.input(Input::Cancel).unwrap();
    assert_eq!(s.doc().unwrap().model, before);
}
