//! Text along an arc in the commands every object goes through: picking, grips, properties, text
//! editing, find, mirror and explode (#5372).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{ArcText, ArcTextAlign, Common, Drawing, EntityKind, Handle, Space};
use cadcraft_engine::geom::{Bounds2, Line, Vec2, Vec3};
use cadcraft_engine::render::Kind;
use cadcraft_engine::select::{pick, select_window};
use serde_json::{Value, json};

#[path = "../../../fonts/tests/support/sfnt.rs"]
mod sfnt;

/// "RING ROAD" over the top half of a circle of radius 20 about 5,5.
fn text() -> ArcText {
    ArcText {
        center: Vec3::new(5.0, 5.0, 3.0),
        radius: 20.0,
        start: 0.0,
        end: std::f64::consts::PI,
        value: "RING ROAD".into(),
        height: 2.0,
        width_factor: 1.0,
        spacing: 0.0,
        offset: 1.0,
        left_offset: 0.0,
        right_offset: 0.0,
        align: ArcTextAlign::Fit,
        concave: false,
        inward: false,
        reversed: false,
        style: "Standard".into(),
        font: String::new(),
        big_font: String::new(),
        bold: false,
        italic: false,
        underline: false,
        arc: None,
        kept: Default::default(),
    }
}

fn session(t: ArcText) -> (Session, Handle) {
    let mut d = Drawing::new_metric();
    let h = d.add(&Space::Model, Common::default(), EntityKind::ArcText(t)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", None);
    (s, h)
}

fn get(s: &Session, h: Handle) -> ArcText {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::ArcText(t) => t.clone(),
        k => panic!("{k:?}"),
    }
}

/// Every point drawn in model space.
fn drawn(s: &Session) -> Vec<Vec2> {
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &Space::Model, &Default::default());
    list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect()
}

/// Every straight piece drawn in model space: of the strokes, and of the edges of the fills.
fn strokes(s: &Session) -> Vec<Line> {
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &Space::Model, &Default::default());
    let line = |a: Vec2, b: Vec2| Line { a, b };
    list.prims
        .iter()
        .flat_map(|p| {
            let points = list.points(p);
            match p.kind {
                Kind::Tris | Kind::Mask => {
                    points.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| [line(a, b), line(b, c), line(c, a)]).collect::<Vec<_>>()
                }
                _ => points.windows(2).map(|w| line(w[0], w[1])).collect(),
            }
        })
        .collect()
}

const TOP: Vec2 = Vec2 { x: 5.0, y: 27.0 };

#[test]
fn it_is_found_on_its_letters_and_not_in_the_bend() {
    let (s, h) = session(text());
    let d = s.doc().unwrap();
    assert_eq!(pick(d, &Space::Model, TOP, 0.05), Some(h));
    assert_eq!(pick(d, &Space::Model, Vec2::new(5.0, 10.0), 0.05), None, "inside the arc there is nothing");
    // A crossing window within the letters, one in the bend, and a window around what is drawn.
    let at = |c: Vec2| Bounds2::from_points([c - Vec2::new(0.1, 0.1), c + Vec2::new(0.1, 0.1)]);
    assert_eq!(select_window(d, &Space::Model, at(TOP), true), [h]);
    assert!(select_window(d, &Space::Model, at(Vec2::new(5.0, 10.0)), true).is_empty());
    let ink = Bounds2::from_points(drawn(&s));
    assert_eq!(select_window(d, &Space::Model, ink.expand(1e-6), false), [h]);
    assert!(select_window(d, &Space::Model, Bounds2::from_points([ink.min + Vec2::new(1.0, 0.0), ink.max]), false).is_empty());
}

#[test]
fn it_is_found_inside_a_block() {
    let (mut s, h) = session(text());
    s.execute("block", &json!({ "name": "SIGN", "base": [0, 0], "handles": [h.hex()] })).unwrap();
    let r = s.execute("insert", &json!({ "name": "SIGN", "at": [100, 0] })).unwrap();
    let i = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(pick(d, &Space::Model, TOP + Vec2::new(100.0, 0.0), 0.05), Some(i));
    assert_eq!(pick(d, &Space::Model, Vec2::new(105.0, 10.0), 0.05), None);
}

#[test]
fn grips_reshape_the_arc_it_stands_on() {
    let (mut s, h) = session(text());
    let grips = s.doc().unwrap().entity(h).unwrap().kind.grips();
    // Its middle pushed out: the ends stay.
    s.execute("grip.stretch", &json!({ "handle": h.hex(), "index": 1, "to": [5, 35] })).unwrap();
    let t = get(&s, h);
    let after = EntityKind::ArcText(t.clone()).grips();
    assert!(after[0].dist(grips[0]) < 1e-6 && after[2].dist(grips[2]) < 1e-6 && after[1].dist(Vec2::new(5.0, 35.0)) < 1e-6, "{after:?}");
    assert_eq!((t.center.z, t.height, t.value.as_str()), (3.0, 2.0, "RING ROAD"));
    // The centre moves all of it.
    s.execute("grip.stretch", &json!({ "handle": h.hex(), "index": 3, "to": [t.center.x + 7.0, t.center.y] })).unwrap();
    let moved = get(&s, h);
    assert!((moved.center.x - t.center.x - 7.0).abs() < 1e-9 && moved.radius == t.radius);
}

/// Every row the Properties palette shows can be set to another value under its key.
#[test]
fn each_described_row_can_be_changed() {
    let (mut s, h) = session(ArcText { align: ArcTextAlign::Left, ..text() });
    let rows = |s: &mut Session| -> Vec<Value> {
        let r = s.execute("properties.describe", &json!({ "handles": [h.hex()] })).unwrap();
        let groups = r["groups"].as_array().unwrap().iter().filter(|g| g["name"] != "General");
        groups.flat_map(|g| g["rows"].as_array().unwrap().clone()).collect()
    };
    let before = rows(&mut s);
    assert!(before.len() > 15);
    for row in before.iter().filter(|r| r["key"] != "style") {
        let key = row["key"].as_str().unwrap();
        let new = match &row["value"] {
            Value::Bool(b) => json!(!b),
            Value::Number(n) => json!(n.as_f64().unwrap() + 1.0),
            _ => match row["options"].as_array() {
                Some(o) => o.iter().map(|o| o["value"].clone()).find(|v| *v != row["value"]).unwrap(),
                None => json!("arial.ttf"),
            },
        };
        // Spacing is Fit's to set.
        s.execute("properties.set", &json!({ "handles": [h.hex()], "justify": "left" })).unwrap();
        let r = s.execute("properties.set", &json!({ "handles": [h.hex()], key: new })).unwrap();
        assert_eq!((&r["changed"], &r["ignored"]), (&json!(1), &json!([])), "{key}");
        let now = rows(&mut s).into_iter().find(|r| r["key"] == key).unwrap()["value"].clone();
        let same = now == new || now.as_f64().zip(new.as_f64()).is_some_and(|(a, b)| (a - b).abs() < 1e-9);
        assert!(same, "{key}: {now} for {new}");
    }
    let t = get(&s, h);
    for bad in [json!({ "height": 0 }), json!({ "radius": -1 }), json!({ "side": "up" }), json!({ "justify": "top" })] {
        let mut p = bad.clone();
        p["handles"] = json!([h.hex()]);
        assert_eq!(s.execute("properties.set", &p).unwrap()["changed"], 0, "{bad}");
    }
    assert_eq!(get(&s, h), t);
}

/// The big font is that of the text's own font: without one the style's is drawn, and can't be set here.
#[test]
fn the_big_font_goes_with_a_font_of_its_own() {
    let (mut s, h) = session(text());
    let mut set = |p: Value| {
        let mut p = p;
        p["handles"] = json!([h.hex()]);
        let r = s.execute("properties.set", &p).unwrap();
        (r["changed"].clone(), get(&s, h).font, get(&s, h).big_font)
    };
    assert_eq!(set(json!({ "bigFont": "big.shx" })), (json!(0), String::new(), String::new()));
    let both = (json!(1), "txt.shx".to_string(), "big.shx".to_string());
    assert_eq!(set(json!({ "bigFont": " big.shx ", "font": "txt.shx" })), both);
    assert_eq!(set(json!({ "font": "" })), (json!(1), String::new(), String::new()));
}

/// A row that changes nothing that is drawn, as the text runs now, is shown but not offered.
#[test]
fn offsets_the_justification_does_not_use_are_read_only() {
    use ArcTextAlign::{Center, Fit, Left, Right};
    for (align, left, right) in [(Fit, false, false), (Left, false, true), (Right, true, false), (Center, true, true)] {
        let (mut s, h) = session(ArcText { align, ..text() });
        let r = s.execute("properties.describe", &json!({ "handles": [h.hex()] })).unwrap();
        let rows: Vec<&Value> = r["groups"].as_array().unwrap().iter().flat_map(|g| g["rows"].as_array().unwrap()).collect();
        let shut = |key: &str| {
            let row = rows.iter().find(|r| r["key"] == key).unwrap();
            assert_eq!(row["editable"] == json!(false), row["note"].is_string(), "{key}: {row}");
            row["editable"] == json!(false)
        };
        assert_eq!((shut("leftOffset"), shut("rightOffset")), (left, right), "{align:?}");
        // What it says of the offsets is so.
        let at = drawn(&s);
        for (key, unused) in [("leftOffset", left), ("rightOffset", right)] {
            s.execute("properties.set", &json!({ "handles": [h.hex()], key: 4.0 })).unwrap();
            assert_eq!(drawn(&s) == at, unused, "{align:?} {key}");
            s.execute("properties.set", &json!({ "handles": [h.hex()], key: 0.0 })).unwrap();
        }
    }
}

/// Scaled by X and Y together with its arc, it still stands on the arc; its letters keep their
/// size, as a TEXT's do.
#[test]
fn a_text_scaled_by_equal_x_and_y_stays_on_its_arc() {
    let (mut s, h) = session(text());
    let (c, t) = (text().center.xy(), text());
    let arc = s.execute("arc", &json!({ "center": [c.x, c.y], "radius": t.radius, "start": 0, "end": 180 })).unwrap();
    let arc = Handle::parse_hex(arc["handle"].as_str().unwrap()).unwrap();
    s.execute("scale", &json!({ "handles": [h.hex(), arc.hex()], "base": [0, 0], "x": 2, "y": 2 })).unwrap();
    let EntityKind::Arc(a) = s.doc().unwrap().entity(arc).unwrap().kind.clone() else { panic!() };
    let now = get(&s, h);
    assert!(now.center.xy().dist(a.center.xy()) < 1e-9 && (now.radius - a.radius).abs() < 1e-9 && a.radius > t.radius);
    assert_eq!(now.height, t.height);
    // Apart, there is no arc for it to stay on: it only moves.
    s.execute("scale", &json!({ "handles": [h.hex()], "base": [0, 0], "x": 2, "y": 1 })).unwrap();
    assert_eq!(get(&s, h).radius, now.radius);
}

/// Without words there would be nothing left to see or pick.
#[test]
fn an_edit_cannot_blank_it() {
    let (mut s, h) = session(text());
    assert!(s.execute("textedit", &json!({ "handles": [h.hex()], "text": "  " })).is_err());
    assert_eq!(get(&s, h), text());
}

/// A style chosen for it is seen: the font it had of its own goes.
#[test]
fn a_new_style_replaces_its_own_font() {
    let (mut s, h) = session(ArcText { font: "txt.shx".into(), big_font: "big.shx".into(), ..text() });
    s.execute("style", &json!({ "name": "Signs", "font": "romans.shx" })).unwrap();
    s.execute("properties.set", &json!({ "handles": [h.hex()], "style": "Signs" })).unwrap();
    let t = get(&s, h);
    assert_eq!((t.style.as_str(), t.font.as_str(), t.big_font.as_str()), ("Signs", "", ""));
    s.execute("style.rename", &json!({ "from": "Signs", "to": "Roads" })).unwrap();
    assert_eq!(get(&s, h).style, "Roads");
    s.execute("purge", &json!({ "type": "styles" })).unwrap();
    assert!(s.doc().unwrap().text_style("Roads").is_some(), "a style in use is not purged");
}

#[test]
fn text_commands_change_what_it_says() {
    let (mut s, h) = session(text());
    let hs = json!([h.hex()]);
    s.execute("textedit", &json!({ "handles": hs, "text": "Harbour %%uWay" })).unwrap();
    assert_eq!(get(&s, h).value, "Harbour %%uWay");
    s.execute("tcase", &json!({ "handles": hs, "case": "upper" })).unwrap();
    assert_eq!(get(&s, h).value, "HARBOUR %%uWAY", "the code is no letter");
    s.execute("find", &json!({ "find": "WAY", "replace": "ROAD" })).unwrap();
    assert_eq!(get(&s, h).value, "HARBOUR %%uROAD");
    s.execute("tcount", &json!({ "handles": hs })).unwrap();
    assert!(get(&s, h).value.starts_with('1'), "{}", get(&s, h).value);
}

/// Mirrored, it stands where a mirror puts it and still reads forward.
#[test]
fn a_mirrored_text_reads_forward() {
    let (mut s, h) = session(ArcText { align: ArcTextAlign::Left, ..text() });
    let before = Bounds2::from_points(drawn(&s));
    s.execute("mirror", &json!({ "handles": [h.hex()], "p1": [50, 0], "p2": [50, 10], "erase": true })).unwrap();
    let after = Bounds2::from_points(drawn(&s));
    assert!((after.max.x - (100.0 - before.min.x)).abs() < 0.5 && (after.min.y - before.min.y).abs() < 0.5, "{before:?} {after:?}");
    let t = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::ArcText(t) = &e.kind { Some(t.clone()) } else { None }).unwrap();
    assert_eq!((t.value.as_str(), t.reversed, t.align), ("RING ROAD", false, ArcTextAlign::Right));
}

/// The letters EXPLODE leaves are where they were, with the font, face and lines they had.
#[test]
fn exploded_letters_stay_where_they_were() {
    let own_font = ArcText { font: "txt.shx".into(), big_font: "big.shx".into(), width_factor: 0.7, ..text() };
    for (name, t) in [
        ("style's font", ArcText { width_factor: 0.7, ..text() }),
        ("own font", own_font),
        ("inside", ArcText { concave: true, inward: true, ..text() }),
    ] {
        let (mut s, h) = session(t);
        let before = drawn(&s);
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.model.iter().count(), "RINGROAD".len(), "{name}: an object for each letter");
        assert!(
            d.model
                .iter()
                .all(|e| matches!(&e.kind, EntityKind::Text(t) if t.insert.z == 3.0) || matches!(&e.kind, EntityKind::MText(t) if t.insert.z == 3.0))
        );
        let after = drawn(&s);
        let near = |p: &Vec2, all: &[Vec2]| all.iter().any(|q| q.dist(*p) < 0.02);
        assert!(before.iter().all(|p| near(p, &after)) && after.iter().all(|p| near(p, &before)), "{name}");
    }
}

/// The lines under and over the letters run on along the arc from one letter to the next, and stay
/// whole on a dashed layer.
#[test]
fn exploded_text_keeps_its_lines_along_the_arc() {
    let font = |t: ArcText| ArcText { font: "txt.shx".into(), ..t };
    let one = ArcText { underline: true, value: "A B".into(), ..text() };
    let two = ArcText { value: "%%uA%%oB%%uC%%o D".into(), inward: true, ..text() };
    let round = ArcText { underline: true, end: 0.0, align: ArcTextAlign::Left, spacing: 40.0, ..text() };
    for (t, lines) in [(one.clone(), 1), (font(one), 1), (two, 2), (round, 1)] {
        let (mut s, h) = session(t.clone());
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        s.execute("layer.set", &json!({ "name": "0", "linetype": "DASHED" })).unwrap();
        let before = strokes(&s);
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let model = &s.doc().unwrap().model;
        let curves = model.iter().filter(|e| matches!(&e.kind, EntityKind::Arc(a) if a.center == t.center)).count()
            + model.iter().filter(|e| matches!(&e.kind, EntityKind::Circle(c) if c.center == t.center)).count();
        assert_eq!(curves, lines, "{}", t.value);
        let after = strokes(&s);
        // The points of an arc are not at the same places before and after.
        let on = |l: &Line, all: &[Line]| [l.a, l.a.lerp(l.b, 0.5), l.b].iter().all(|p| all.iter().any(|x| x.dist(*p) < 0.02));
        assert!(before.iter().all(|l| on(l, &after)) && after.iter().all(|l| on(l, &before)), "{}", t.value);
    }
}

/// On an enormous arc the line under a letter is too short for the angles of an arc: it is left
/// out, not made into the whole circle.
#[test]
fn a_line_too_short_for_an_arc_is_no_circle() {
    let (mut s, h) = session(ArcText { radius: 1e16, underline: true, value: "A".into(), align: ArcTextAlign::Left, ..text() });
    s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
    let kinds: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect();
    assert_eq!(kinds, ["Text"]);
}

/// A name that would end the MTEXT code it goes in can't add codes or text of its own.
#[test]
fn a_font_name_cannot_break_out_of_its_code() {
    let (mut s, h) = session(ArcText { font: "Arial;EXTRA\\P|x".into(), value: "{".into(), ..text() });
    s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
    let e = s.doc().unwrap().model.last().unwrap().clone();
    let EntityKind::MText(m) = &e.kind else { panic!("{:?}", e.kind) };
    let laid = cadcraft_engine::render::layout_mtext_entity(s.doc().unwrap(), m);
    assert_eq!(laid.lines, ["{"], "{}", m.contents);
}

/// The copy of a layout's text goes with the copy of its arc.
#[test]
fn a_copied_layout_links_the_text_to_its_own_arc() {
    let mut s = Session::new();
    let layout = s.doc().unwrap().layouts.iter().find(|l| !l.name.eq_ignore_ascii_case("Model")).unwrap().name.clone();
    let space = Space::Paper(layout.clone());
    let d = s.doc_mut().unwrap();
    let arc = d
        .add(&space, Common::default(), EntityKind::Arc(cadcraft_engine::doc::Arc { center: text().center, radius: 20.0, start: 0.0, end: 3.0 }))
        .unwrap();
    d.add(&space, Common::default(), EntityKind::ArcText(ArcText { arc: Some(arc), ..text() })).unwrap();
    s.execute("layout", &json!({ "option": "copy", "from": layout, "to": "Second" })).unwrap();
    let l = s.doc().unwrap().layouts.iter().find(|l| l.name == "Second").unwrap();
    let own = l.entities.iter().find(|e| matches!(e.kind, EntityKind::Arc(_))).unwrap().handle;
    assert!(l.entities.iter().any(|e| matches!(&e.kind, EntityKind::ArcText(t) if t.arc == Some(own))) && own != arc);
}

/// Text around a whole circle has both ends in one point: any grip on the circle resizes it.
#[test]
fn text_around_a_whole_circle_is_resized_by_its_grips() {
    for index in 0..3 {
        let (mut s, h) = session(ArcText { end: 0.0, ..text() });
        s.execute("grip.stretch", &json!({ "handle": h.hex(), "index": index, "to": [5, 40] })).unwrap();
        let t = get(&s, h);
        assert_eq!((t.radius, t.center.xy()), (35.0, Vec2::new(5.0, 5.0)), "{index}");
        assert!(EntityKind::ArcText(t).grips()[index].dist(Vec2::new(5.0, 40.0)) < 1e-9, "{index}: the grip is where it was put");
    }
}

#[test]
fn the_same_font_again_keeps_what_came_with_it() {
    let (mut s, h) = session(ArcText { font: "txt.shx".into(), big_font: "big.shx".into(), ..text() });
    s.execute("properties.set", &json!({ "handles": [h.hex()], "font": " TXT.shx" })).unwrap();
    assert_eq!(get(&s, h).big_font, "big.shx");
    s.execute("properties.set", &json!({ "handles": [h.hex()], "font": "arial.ttf" })).unwrap();
    assert_eq!(get(&s, h).big_font, "");
}

/// The letters of a style that sets text downwards are upright along the arc, and stay so.
#[test]
fn explode_keeps_the_letters_of_a_downward_style() {
    // Of our own making: a dual font whose C is a line 6 up, drawn 8 lower in vertical text.
    let font = "*0,4,cadcraft arc vertical test\n6,2,2,0\n*67,12,UCC\n2,14,8,(0,-8),1,064,2,14,8,(0,-6),040,0\n";
    cadcraft_fonts::shx::register("cadcraft-arc-vertical.shx", &cadcraft_fonts::shx::compile(font).unwrap()).unwrap();
    let (mut s, h) = session(ArcText { style: "Down".into(), value: "CCC".into(), ..text() });
    let style =
        cadcraft_engine::doc::TextStyle { name: "Down".into(), font: "cadcraft-arc-vertical.shx".into(), vertical: true, ..Default::default() };
    s.doc_mut().unwrap().text_styles.push(style);
    let before = Bounds2::from_points(drawn(&s));
    s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
    let after = Bounds2::from_points(drawn(&s));
    assert!(before.min.dist(after.min) < 1e-6 && before.max.dist(after.max) < 1e-6, "{before:?} {after:?}");
}

/// Letters of an SHX font and of the big font beside it are each still drawn with their own font.
#[test]
fn explode_keeps_both_fonts_of_a_text_with_a_big_font() {
    // Of our own making: an A that is one line up, and a square for the character 0x82A0 (あ).
    let (main, big) = ("cadcraft-arc-main.shx", "cadcraft-arc-big.shx");
    for (name, source) in [
        (main, "*0,4,cadcraft arc main\n6,2,0,0\n*65,5,UCA\n1,064,040,0\n"),
        (big, "*BIGFONT 2,1,081,09F\n*0,4,cadcraft arc big\n8,0,0,0\n*082A0,7,square\n1,080,084,088,08C,080,0\n"),
    ] {
        cadcraft_fonts::shx::register(name, &cadcraft_fonts::shx::compile(source).unwrap()).unwrap();
    }
    // A drawing can name the files with the folders they were in elsewhere.
    for folder in ["", "C:\\fonts\\"] {
        let (font, big_font) = (format!("{folder}{main}"), format!("{folder}{big}"));
        let (mut s, h) = session(ArcText { font, big_font, value: "AあA".into(), ..text() });
        let before = drawn(&s);
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let after = drawn(&s);
        let near = |p: &Vec2, all: &[Vec2]| all.iter().any(|q| q.dist(*p) < 0.02);
        assert!(before.iter().all(|p| near(p, &after)) && after.iter().all(|p| near(p, &before)), "{folder}: {before:?} {after:?}");
    }
}

/// A comma in the name of a font is part of the name when nothing but the font is named.
#[test]
fn explode_keeps_a_font_with_a_comma_in_its_name() {
    // Of our own making: an A that is a triangle, and an SHX one that is one line up.
    let outline = sfnt::bytes(&sfnt::Sfnt {
        glyphs: &[sfnt::notdef(), sfnt::glyph(&[vec![(50, 0), (550, 0), (300, 700)]])],
        cmap: &[(0x41, 0x41, 1 - 0x41)],
        advance: 600,
        lsb: 50,
        metrics: 2,
        fs_type: 0,
        ink_box: [0, 0, 600, 700],
        family: None,
    });
    cadcraft_fonts::ttf::register("cadcraft arc, wide.ttf", outline);
    let shapes = cadcraft_fonts::shx::compile("*0,4,cadcraft arc comma\n6,2,0,0\n*65,5,UCA\n1,064,040,0\n").unwrap();
    cadcraft_fonts::shx::register("cadcraft-arc,comma.shx", &shapes).unwrap();
    for font in ["cadcraft arc, wide.ttf", "cadcraft-arc,comma.shx"] {
        let (mut s, h) = session(ArcText { font: font.into(), value: "AAA".into(), ..text() });
        let before = drawn(&s);
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let after = drawn(&s);
        let near = |p: &Vec2, all: &[Vec2]| all.iter().any(|q| q.dist(*p) < 0.02);
        assert!(before.iter().all(|p| near(p, &after)) && after.iter().all(|p| near(p, &before)), "{font}: {before:?} {after:?}");
    }
}

/// No text along an arc has the shape one gets in a block drawn wider than high. EXPLODE of the block leaves it in one,
/// with the shape it had, and gives the rest; a block with nothing else stays whole.
#[test]
fn explode_of_an_unevenly_scaled_block_leaves_the_text_its_shape() {
    for with_line in [true, false] {
        let mut d = Drawing::new_imperial();
        let mut b = cadcraft_engine::doc::Block::new("B");
        for kind in std::iter::once(EntityKind::ArcText(text())).chain(with_line.then(|| {
            let (a, b) = (Vec2::new(-9.0, 0.0).to3(0.0), Vec2::new(9.0, 1.0).to3(0.0));
            EntityKind::Line(cadcraft_engine::doc::Line { a, b })
        })) {
            let handle = d.new_handle();
            b.entities.push(cadcraft_engine::doc::Entity { handle, common: Common::default(), kind });
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        let mut s = Session::empty();
        s.open_drawing(d, "a.dxf", None);
        s.execute("insert", &json!({ "name": "B", "at": [3, 4], "scale": [2, 1], "rotation": 0 })).unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        let before = drawn(&s);
        assert!(before.len() > 20, "{before:?}");
        let _ = s.execute("explode", &json!({ "handles": [h.hex()] }));
        let after = drawn(&s);
        let near = |p: &Vec2, all: &[Vec2]| all.iter().any(|q| q.dist(*p) < 1e-6);
        assert!(before.iter().all(|p| near(p, &after)) && after.iter().all(|p| near(p, &before)), "{with_line}: {before:?} {after:?}");
        let model = &s.doc().unwrap().model;
        assert_eq!(model.iter().count(), 1 + usize::from(with_line));
        assert_eq!(model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), usize::from(with_line));
    }
}

/// The line under a text on a nearly straight arc turns by less than the two angles of an arc can tell apart.
#[test]
fn explode_keeps_the_line_under_a_text_on_a_nearly_straight_arc() {
    let (mut s, h) = session(ArcText { radius: 1e16, align: ArcTextAlign::Left, underline: true, ..text() });
    s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
    let lines = s.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.xy().dist(l.b.xy()) > 1.0)).count();
    assert_eq!(lines, 1);
}

/// A size no TEXT is drawn at, or a width no MTEXT is: it stays one object, not other letters, and
/// that is said.
#[test]
fn explode_leaves_what_its_pieces_cannot_show() {
    for t in [ArcText { height: 1e-9, ..text() }, ArcText { width_factor: 0.005, font: "arial.ttf".into(), ..text() }] {
        let (mut s, h) = session(t);
        let mark = s.log_mark();
        let _ = s.execute("explode", &json!({ "handles": [h.hex()] }));
        assert_eq!(s.doc().unwrap().model.iter().map(|e| e.handle).collect::<Vec<_>>(), [h]);
        assert!(s.log_since(mark).iter().any(|l| l.contains("can't be exploded")), "{:?}", s.log_since(mark));
    }
}
