//! TORIENT turns texts upright about their own middles; TEXTFIT fits a text between two points by
//! its width factor (#4895).

use cadcraft_doc::{Drawing, EntityKind, HAlign, Handle, MText, MultilineAttrib, Text};
use cadcraft_engine::Session;
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use serde_json::{Value, json};

fn made(s: &mut Session, cmd: &str, p: Value) -> Handle {
    let v = s.execute(cmd, &p).unwrap();
    let h = v.get("handle").or_else(|| v.get("handles").and_then(|a| a.get(0))).unwrap_or_else(|| panic!("no handle in {v}"));
    Handle::parse_hex(h.as_str().unwrap()).unwrap()
}

fn kind(s: &Session, h: Handle) -> &EntityKind {
    &s.doc().unwrap().entity(h).unwrap().kind
}

fn text(s: &Session, h: Handle) -> &Text {
    match kind(s, h) {
        EntityKind::Text(t) => t,
        EntityKind::AttDef(a) => &a.text,
        EntityKind::Insert(i) => &i.attribs[0].text,
        k => panic!("not text: {k:?}"),
    }
}

fn mtext(s: &Session, h: Handle) -> &MText {
    let EntityKind::MText(m) = kind(s, h) else { panic!() };
    m
}

fn change(s: &mut Session, h: Handle, f: impl FnOnce(&mut Text)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| match &mut e.kind {
            EntityKind::Text(t) => f(t),
            EntityKind::Insert(i) => f(&mut i.attribs[0].text),
            k => panic!("not text: {k:?}"),
        })
        .unwrap();
}

fn bounds(points: impl Iterator<Item = Vec2>) -> Bounds2 {
    let b = Bounds2::from_points(points);
    assert!(!b.is_empty(), "draws nothing");
    b
}

/// What the TEXT draws.
fn ink(d: &Drawing, t: &Text) -> Bounds2 {
    bounds(cadcraft_render::place_text_entity(d, t, &t.value).0.strokes.into_iter().flatten())
}

fn mink(d: &Drawing, m: &MText) -> Bounds2 {
    bounds(cadcraft_render::layout_mtext_entity(d, m).strokes.into_iter().flatten())
}

fn degrees(t: f64) -> f64 {
    let a = t.to_degrees().rem_euclid(360.0);
    if a > 359.999 { 0.0 } else { a }
}

/// `H` is the same upside down, so what it covers must not move at all when it is turned.
fn same(a: Bounds2, b: Bounds2, what: &str) {
    assert!(a.min.dist(b.min) < 1e-6 && a.max.dist(b.max) < 1e-6, "{what}: {a:?} moved to {b:?}");
}

#[test]
fn torient_turns_upside_down_text_where_it_stands() {
    let mut s = Session::new();
    for (from, to) in [(0.0, 0.0), (90.0, 90.0), (91.0, 271.0), (180.0, 0.0), (225.0, 45.0), (270.0, 90.0), (271.0, 271.0), (-45.0, 315.0)] {
        for justify in ["L", "MC", "TR", "A", "F"] {
            let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2, "rotation": from, "justify": justify}));
            if matches!(justify, "A" | "F") {
                // Drawn along its points, whatever rotation is stored.
                change(&mut s, h, |t| {
                    t.align_pt = Some((Vec2::new(10.0, 5.0) + Vec2::from_angle(f64::to_radians(from)) * 9.0).to3(0.0));
                    t.rotation = 0.0;
                });
            }
            let before = ink(s.doc().unwrap(), text(&s, h));
            let r = s.execute("torient", &json!({"handles": [h.hex()]})).unwrap();
            let t = text(&s, h);
            let what = format!("{justify} at {from}");
            same(before, ink(s.doc().unwrap(), t), &what);
            let turned = degrees(from.to_radians()) != to;
            assert_eq!(r["changed"], u8::from(turned), "{what}");
            let faces = if matches!(justify, "A" | "F") { t.insert.xy().angle_to(t.align_pt.unwrap().xy()) } else { t.rotation };
            assert!((degrees(faces) - to).abs() < 1e-6, "{what}: faces {}", degrees(faces));
        }
    }
}

#[test]
fn torient_goes_by_the_ucs_and_takes_an_angle() {
    let mut s = Session::new();
    let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2, "rotation": 170}));
    s.execute("ucs", &json!({"option": "z", "angle": 100})).unwrap();
    assert_eq!(s.execute("torient", &json!({"handles": [h.hex()]})).unwrap()["changed"], 0, "70 degrees in this UCS");
    s.execute("torient", &json!({"handles": [h.hex()], "angle": 30})).unwrap();
    assert!((degrees(text(&s, h).rotation) - 30.0).abs() < 1e-6);
    assert!(s.execute("torient", &json!({"handles": [h.hex()], "angle": "up"})).is_err());

    // Backwards and upside down is how a text turned half way round looks.
    s.execute("ucs", &json!({"option": "world"})).unwrap();
    let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2}));
    change(&mut s, h, |t| (t.backwards, t.upside_down) = (true, true));
    let before = ink(s.doc().unwrap(), text(&s, h));
    assert_eq!(s.execute("torient", &json!({"handles": [h.hex()]})).unwrap()["changed"], 1);
    same(before, ink(s.doc().unwrap(), text(&s, h)), "mirrored both ways");
}

#[test]
fn torient_turns_slanted_text_and_text_between_two_points_in_one_place() {
    let mut s = Session::new();
    // The slant leans the letters out of the box they are placed by.
    let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2, "rotation": 180}));
    change(&mut s, h, |t| t.oblique = std::f64::consts::FRAC_PI_4);
    let before = ink(s.doc().unwrap(), text(&s, h));
    assert_eq!(s.execute("torient", &json!({"handles": [h.hex()]})).unwrap()["changed"], 1);
    same(before, ink(s.doc().unwrap(), text(&s, h)), "slanted");
    assert_eq!(degrees(text(&s, h).rotation), 0.0);

    // Fit text whose two points are one is drawn at the rotation it is stored with.
    for justify in ["A", "F"] {
        let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2, "justify": justify, "rotation": 180}));
        let t = text(&s, h);
        assert!(t.align_pt.is_none_or(|p| p.xy() == t.insert.xy()), "the case this test is about");
        let before = ink(s.doc().unwrap(), t);
        assert_eq!(s.execute("torient", &json!({"handles": [h.hex()]})).unwrap()["changed"], 1);
        same(before, ink(s.doc().unwrap(), text(&s, h)), justify);
        assert_eq!(degrees(text(&s, h).rotation), 0.0);
    }

    // Texts in one line are in one line after it, whichever letters they have.
    let row = ["Room", "gym"].map(|t| made(&mut s, "text", json!({"at": [10, 5], "text": t, "height": 2, "rotation": 180})));
    s.execute("torient", &json!({"handles": row.map(|h| h.hex())})).unwrap();
    let [a, b] = row.map(|h| text(&s, h).insert.y);
    assert!((a - b).abs() < 1e-9, "{a} and {b}");
}

/// Text in a vertical style runs down from its start: a column turns about its own middle too, and
/// has no width to fit.
#[test]
fn vertical_text_turns_in_place_and_is_not_fitted() {
    // Of our own making: a dual font whose C is a line 6 up, drawn 8 lower in vertical text.
    let font = "*0,4,cadcraft vertical test\n6,2,2,0\n*67,12,UCC\n2,14,8,(0,-8),1,064,2,14,8,(0,-6),040,0\n";
    cadcraft_fonts::shx::register("cadcraft-orient-vertical.shx", &cadcraft_fonts::shx::compile(font).unwrap()).unwrap();
    let mut s = Session::new();
    let style = cadcraft_doc::TextStyle { name: "Down".into(), font: "cadcraft-orient-vertical.shx".into(), vertical: true, ..Default::default() };
    s.doc_mut().unwrap().text_styles.push(style);
    let mut hs = Vec::new();
    for justify in ["L", "MC", "TR"] {
        let h = made(&mut s, "text", json!({"at": [30, 5], "text": "CC", "height": 1, "rotation": 180, "justify": justify, "style": "Down"}));
        let before = ink(s.doc().unwrap(), text(&s, h));
        assert!(before.height() > 2.0, "a column: {before:?}");
        assert_eq!(s.execute("torient", &json!({"handles": [h.hex()]})).unwrap()["changed"], 1);
        same(before, ink(s.doc().unwrap(), text(&s, h)), justify);
        assert_eq!(degrees(text(&s, h).rotation), 0.0);
        hs.push(h);
    }
    let was = text(&s, hs[0]).clone();
    let plain = made(&mut s, "text", json!({"at": [0, 0], "text": "Room", "height": 2}));
    let r = s.execute("textfit", &json!({"handles": [hs[0].hex(), plain.hex()], "width": 9})).unwrap();
    assert_eq!((&r["changed"], &r["ignored"]), (&json!(1), &json!(1)), "{r}");
    assert_eq!(text(&s, hs[0]), &was);
    s.set_selection(vec![hs[0]]);
    s.cmdline("TEXTFIT").unwrap();
    assert!(s.log.iter().any(|l| l.contains("vertical")), "{:?}", s.log);
    assert!(s.current_prompt().unwrap().message.contains("Select"), "asks for another");
}

#[test]
fn torient_turns_mtext_about_its_lines_and_attributes_each_by_itself() {
    let mut s = Session::new();
    // A short line at the left of a wide column.
    let m = made(&mut s, "mtext", json!({"at": [10, 5], "text": "HIH", "height": 2, "width": 40, "rotation": 180}));
    let before = mink(s.doc().unwrap(), mtext(&s, m)).center();
    s.execute("torient", &json!({"handles": [m.hex()]})).unwrap();
    let after = mink(s.doc().unwrap(), mtext(&s, m)).center();
    // Across, the letters' own middle; up and down, the middle of the line, which is near it.
    assert!((before.x - after.x).abs() < 1e-6 && (before.y - after.y).abs() < 0.5, "{before:?} to {after:?}");
    assert_eq!(degrees(mtext(&s, m).rotation), 0.0);

    let a = made(&mut s, "attdef", json!({"tag": "NO", "default": "HIH", "at": [3, 0], "height": 1}));
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [a.hex()], "mode": "delete"})).unwrap();
    let i = made(&mut s, "insert", json!({"name": "B", "at": [50, 50], "rotation": 180, "attribs": {"NO": "HIH"}}));
    let before = ink(s.doc().unwrap(), text(&s, i));
    s.execute("torient", &json!({"handles": [i.hex()]})).unwrap();
    same(before, ink(s.doc().unwrap(), text(&s, i)), "attribute");
    assert_eq!(degrees(text(&s, i).rotation), 0.0);

    // A multiline attribute is drawn as its multiline text.
    let ml = MText { insert: Vec3::new(9.0, 9.0, 0.0), rotation: std::f64::consts::PI, ..mtext(&s, m).clone() };
    s.doc_mut()
        .unwrap()
        .modify_entity(i, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!() };
            i.attribs[0].multiline = Some(MultilineAttrib { mtext: ml, read_as: "HIH".into(), single_line: None });
        })
        .unwrap();
    let lines = |s: &Session| {
        let EntityKind::Insert(i) = kind(s, i) else { panic!() };
        i.attribs[0].multiline_text().unwrap().clone()
    };
    let before = mink(s.doc().unwrap(), &lines(&s)).center();
    s.execute("torient", &json!({"handles": [i.hex()]})).unwrap();
    let after = mink(s.doc().unwrap(), &lines(&s)).center();
    assert!((before.x - after.x).abs() < 1e-6 && (before.y - after.y).abs() < 0.5, "{before:?} to {after:?}");
    assert_eq!(degrees(lines(&s).rotation), 0.0);
}

/// Where the text starts and ends along itself, as the FIT justification measures it.
fn span(s: &Session, h: Handle) -> (Vec2, f64) {
    let (d, t) = (s.doc().unwrap(), text(s, h));
    let f = cadcraft_render::fitted_text_entity(d, t, &t.value);
    let left =
        Text { halign: HAlign::Left, valign: cadcraft_doc::VAlign::Baseline, align_pt: None, insert: Vec3::new(0.0, 0.0, 0.0), rotation: 0.0, ..f };
    (ink(d, t).min, cadcraft_render::place_text_entity(d, &left, &t.value).0.width)
}

#[test]
fn textfit_changes_the_width_and_nothing_else() {
    let mut s = Session::new();
    for justify in ["L", "C", "MR", "TL", "A", "F"] {
        let h = made(&mut s, "text", json!({"at": [10, 5], "text": "Hello, World", "height": 2, "justify": justify, "end": [28, 5]}));
        let (from, _) = span(&s, h);
        let up = ink(s.doc().unwrap(), text(&s, h)).max.y;
        // Off the text's line, as a point on a cell's edge is.
        let start = match justify {
            "L" | "TL" | "A" | "F" => 10.0,
            _ => {
                let (_, w) = span(&s, h);
                10.0 - if justify == "C" { w / 2.0 } else { w }
            }
        };
        s.execute("textfit", &json!({"handle": h.hex(), "end": [start + 30.0, 7]})).unwrap();
        let (to, w) = span(&s, h);
        assert!((w - 30.0).abs() < 1e-6, "{justify}: {w} wide");
        let ink = ink(s.doc().unwrap(), text(&s, h));
        assert!((to.y - from.y).abs() < 1e-9 && (ink.max.y - up).abs() < 1e-9, "{justify}: the height stays");
        assert!(ink.min.x >= start - 0.1 && ink.max.x <= start + 30.1, "{justify}: {ink:?} from {start}");
    }
}

#[test]
fn textfit_to_the_width_a_text_has_is_no_change() {
    let mut s = Session::new();
    for justify in ["L", "C", "MR", "F"] {
        let h = made(&mut s, "text", json!({"at": [10, 5], "text": "Room", "height": 2, "justify": justify, "rotation": 30}));
        let fit = json!({"handle": h.hex(), "width": 9});
        assert_eq!(s.execute("textfit", &fit).unwrap()["changed"], 1, "{justify}");
        // Something to redo, which a step that changes nothing would lose.
        made(&mut s, "text", json!({"at": [0, 0], "text": "x", "height": 1}));
        s.undo().unwrap();
        let r = s.execute("textfit", &fit).unwrap();
        assert_eq!((&r["changed"], &r["ignored"]), (&json!(0), &json!(1)), "{justify}");
        assert!(s.redo().unwrap().is_some(), "{justify}");
    }
    // A short move is one also far from the origin.
    let h = made(&mut s, "text", json!({"at": [1e9, 0], "text": "Room", "height": 2}));
    s.execute("textfit", &json!({"handle": h.hex(), "width": 9})).unwrap();
    let r = s.execute("textfit", &json!({"handle": h.hex(), "start": [1e9 + 0.5, 0], "width": 9})).unwrap();
    assert_eq!((&r["changed"], text(&s, h).insert.x), (&json!(1), 1e9 + 0.5));
}

/// A text written backwards runs from its start to the left.
#[test]
fn textfit_measures_a_backwards_text_the_way_it_runs() {
    let mut s = Session::new();
    let h = made(&mut s, "text", json!({"at": [0, 0], "text": "Hello", "height": 2}));
    change(&mut s, h, |t| t.backwards = true);
    assert!(s.execute("textfit", &json!({"handle": h.hex(), "end": [10, 0]})).is_err(), "behind its start");
    s.execute("textfit", &json!({"handle": h.hex(), "end": [-10, 0]})).unwrap();
    let ink = ink(s.doc().unwrap(), text(&s, h));
    assert!(ink.max.x <= 0.1 && ink.min.x >= -10.1 && ink.width() > 8.0, "{ink:?}");
}

#[test]
fn textfit_moves_the_start_fits_several_and_refuses_what_cannot_be() {
    let mut s = Session::new();
    let a = made(&mut s, "text", json!({"at": [10, 5], "text": "Hello", "height": 2, "rotation": 90}));
    let b = made(&mut s, "text", json!({"at": [20, 5], "text": "A much longer text", "height": 2}));
    let m = made(&mut s, "mtext", json!({"at": [0, 0], "text": "x", "height": 2}));
    s.execute("textfit", &json!({"handle": a.hex(), "start": [3, 4], "end": [9, 12]})).unwrap();
    let t = text(&s, a).clone();
    assert!(t.insert.xy().dist(Vec2::new(3.0, 4.0)) < 1e-9 && (degrees(t.rotation) - 90.0).abs() < 1e-9);
    assert!((span(&s, a).1 - 8.0).abs() < 1e-6, "8 up, whatever the 6 across");

    let r = s.execute("textfit", &json!({"handles": [a.hex(), b.hex(), m.hex()], "width": 12})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_u64()), (Some(2), Some(1)));
    assert!((span(&s, a).1 - 12.0).abs() < 1e-6 && (span(&s, b).1 - 12.0).abs() < 1e-6);

    let was = text(&s, b).clone();
    for bad in
        [json!({"end": [0, 5]}), json!({"width": 0}), json!({"width": 1e9}), json!({"width": "x"}), json!({}), json!({"end": [90, 5], "width": 3})]
    {
        let mut p = bad.clone();
        p["handle"] = json!(b.hex());
        assert!(s.execute("textfit", &p).is_err(), "{bad}");
    }
    assert!(s.execute("textfit", &json!({"handles": [a.hex(), b.hex()], "end": [90, 5]})).is_err());
    assert_eq!(text(&s, b), &was);
}

#[test]
fn both_run_at_the_command_line_and_leave_locked_layers_alone() {
    let mut s = Session::new();
    let h = made(&mut s, "text", json!({"at": [10, 5], "text": "HIH", "height": 2, "rotation": 180}));
    let run = |s: &mut Session, typed: &[&str]| {
        s.set_selection(vec![h]);
        for t in typed {
            s.cmdline(t).unwrap();
        }
        assert!(s.current_prompt().is_none(), "{typed:?}: {:?}", s.current_prompt());
    };
    run(&mut s, &["TORIENT", ""]);
    assert_eq!(degrees(text(&s, h).rotation), 0.0);
    run(&mut s, &["TORIENT", "45"]);
    assert!((degrees(text(&s, h).rotation) - 45.0).abs() < 1e-6);
    run(&mut s, &["TORIENT", "0,0", "0,9"]);
    assert!((degrees(text(&s, h).rotation) - 90.0).abs() < 1e-6);
    // A width too far is refused, and the prompt stays.
    run(&mut s, &["TEXTFIT", "S", "1,1", "1e9", "1,21"]);
    assert!((span(&s, h).1 - 20.0).abs() < 1e-6 && text(&s, h).insert.xy().dist(Vec2::new(1.0, 1.0)) < 1e-9);
    s.undo().unwrap();
    assert!((text(&s, h).width_factor - 1.0).abs() < 1e-9, "one step of undo");

    s.execute("layer.new", &json!({"name": "L"})).unwrap();
    s.execute("properties.set", &json!({"handles": [h.hex()], "layer": "L"})).unwrap();
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let was = text(&s, h).clone();
    for (cmd, p) in [("torient", json!({"handles": [h.hex()], "angle": 10})), ("textfit", json!({"handles": [h.hex()], "width": 9}))] {
        assert_eq!(s.execute(cmd, &p).unwrap()["locked"], 1);
    }
    assert_eq!(text(&s, h), &was);
}
