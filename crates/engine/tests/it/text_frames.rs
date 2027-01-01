//! TCIRCLE draws circles, slots or rectangles around texts (#5665).

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};
use cadcraft_engine::Session;
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("new", &json!({})).unwrap();
    s
}

fn made(s: &mut Session, cmd: &str, p: Value) -> Handle {
    let v = s.execute(cmd, &p).unwrap();
    let h = v.get("handle").or_else(|| v.get("handles").and_then(|a| a.get(0))).unwrap_or_else(|| panic!("no handle in {v}"));
    Handle::parse_hex(h.as_str().unwrap()).unwrap()
}

fn text(s: &mut Session, at: [f64; 2], height: f64, degrees: f64, value: &str) -> Handle {
    made(s, "text", json!({"at": at, "height": height, "rotation": degrees, "text": value}))
}

fn change(s: &mut Session, h: Handle, f: impl FnOnce(&mut Entity)) {
    s.doc_mut().unwrap().modify_entity(h, f).unwrap();
}

fn entity(s: &Session, h: Handle) -> &Entity {
    s.doc().unwrap().entity(h).unwrap()
}

fn framed(s: &mut Session, hs: &[Handle], mut p: Value) -> Vec<Handle> {
    p["handles"] = json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>());
    let v = s.execute("tcircle", &p).unwrap();
    v["handles"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect()
}

/// What a text draws.
fn ink(d: &Drawing, h: Handle) -> Vec<Vec2> {
    let strokes = match &d.entity(h).unwrap().kind {
        EntityKind::Text(t) => cadcraft_render::place_text_entity(d, t, &t.value).0.strokes,
        EntityKind::AttDef(a) => cadcraft_render::place_text_entity(d, &a.text, &a.tag).0.strokes,
        EntityKind::MText(m) => cadcraft_render::layout_mtext_entity(d, m).strokes,
        k => panic!("not text: {k:?}"),
    };
    let points: Vec<Vec2> = strokes.into_iter().flatten().collect();
    assert!(!points.is_empty(), "draws nothing");
    points
}

/// A frame's corners and its size along and across `degrees`.
fn size(s: &Session, h: Handle, degrees: f64) -> Vec2 {
    let b = match &entity(s, h).kind {
        EntityKind::Circle(c) => return Vec2::new(c.radius, c.radius) * 2.0,
        EntityKind::LwPolyline(p) => {
            assert!(p.closed);
            // The middle of a half circle's arc is half the chord beyond it.
            let n = p.vertices.len();
            let arcs = (0..n).filter(|i| p.vertices[*i].bulge != 0.0).map(|i| {
                let (a, b) = (p.vertices[i].p, p.vertices[(i + 1) % n].p);
                a.lerp(b, 0.5) + (b - a).rotate(-std::f64::consts::FRAC_PI_2) * 0.5 * p.vertices[i].bulge
            });
            Bounds2::from_points(p.vertices.iter().map(|v| v.p).chain(arcs).map(|p| p.rotate(-degrees.to_radians())))
        }
        k => panic!("not a frame: {k:?}"),
    };
    b.max - b.min
}

/// How far inside the frame `h` the point `p` is: negative outside.
fn inside(s: &Session, h: Handle, p: Vec2) -> f64 {
    match &entity(s, h).kind {
        EntityKind::Circle(c) => c.radius - c.center.xy().dist(p),
        EntityKind::LwPolyline(l) => {
            let n = l.vertices.len();
            let side = |i: usize| {
                let (a, b) = (l.vertices[i], l.vertices[(i + 1) % n].p);
                if a.bulge == 0.0 {
                    return (b - a.p).cross(p - a.p) / a.p.dist(b);
                }
                let middle = a.p.lerp(b, 0.5);
                // Only the half of the plane this half circle closes.
                if (b - a.p).cross(p - middle) > 0.0 { f64::INFINITY } else { middle.dist(b) - middle.dist(p) }
            };
            (0..n).map(side).fold(f64::INFINITY, f64::min)
        }
        k => panic!("not a frame: {k:?}"),
    }
}

/// The least gap between what the text draws and its frame.
fn gap(s: &Session, text: Handle, frame: Handle) -> f64 {
    ink(s.doc().unwrap(), text).into_iter().map(|p| inside(s, frame, p)).fold(f64::INFINITY, f64::min)
}

const SHAPES: [&str; 3] = ["circle", "slot", "rectangle"];

#[test]
fn every_kind_of_text_lies_inside_every_shape_with_the_gap_asked_for() {
    let mut s = session();
    let plain = text(&mut s, [3.0, 4.0], 2.5, 0.0, "gym 12");
    let turned = text(&mut s, [1e6, -4e5], 2.5, 37.0, "gym 12");
    let aligned = text(&mut s, [0.0, 50.0], 2.5, 0.0, "between");
    change(&mut s, aligned, |e| {
        let EntityKind::Text(t) = &mut e.kind else { panic!() };
        t.halign = cadcraft_doc::HAlign::Aligned;
        t.align_pt = Some(Vec2::new(12.0, 59.0).to3(0.0));
    });
    let flipped = text(&mut s, [0.0, 80.0], 2.5, 20.0, "gym 12");
    change(&mut s, flipped, |e| {
        let EntityKind::Text(t) = &mut e.kind else { panic!() };
        t.upside_down = true;
        t.backwards = true;
    });
    let lines = made(&mut s, "mtext", json!({"at": [40, 40], "height": 2.5, "rotation": 15, "text": "one\\Ptwo and more\\Pg"}));
    let tag = made(&mut s, "attdef", json!({"at": [90, 0], "height": 2.5, "tag": "ROOM", "value": "a much longer value"}));
    let all = [plain, turned, aligned, flipped, lines, tag];
    for shape in SHAPES {
        let tight = framed(&mut s, &all, json!({"shape": shape, "offset": 0}));
        let wide = framed(&mut s, &all, json!({"shape": shape, "offset": 0.5}));
        for (i, h) in all.into_iter().enumerate() {
            let (t, w) = (gap(&s, h, tight[i]), gap(&s, h, wide[i]));
            assert!(t > -1e-6, "{shape} {i}: the text crosses its frame by {}", -t);
            assert!(w > t + 1e-3, "{shape} {i}: a larger offset leaves a larger gap");
        }
    }
    // The tag is what an attribute definition shows, not its longer value.
    let (short, long) = (framed(&mut s, &[tag], json!({"shape": "rectangle"}))[0], framed(&mut s, &[lines], json!({"shape": "rectangle"}))[0]);
    assert!(size(&s, short, 0.0).x < size(&s, long, 15.0).x);
}

#[test]
fn rectangles_turn_with_their_text_and_lie_at_its_height() {
    let mut s = session();
    let level = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A-101");
    let turned = text(&mut s, [50.0, 10.0], 2.0, 30.0, "A-101");
    for h in [level, turned] {
        change(&mut s, h, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!() };
            t.insert.z = 7.0;
        });
    }
    for shape in ["slot", "rectangle"] {
        let f = framed(&mut s, &[level, turned], json!({"shape": shape}));
        let (a, b) = (size(&s, f[0], 0.0), size(&s, f[1], 30.0));
        assert!(a.dist(b) < 1e-9, "{shape}: {a:?} {b:?}");
        let EntityKind::LwPolyline(p) = &entity(&s, f[1]).kind else { panic!() };
        assert_eq!(p.elevation, 7.0);
    }
    let c = framed(&mut s, &[turned], json!({}))[0];
    let EntityKind::Circle(c) = &entity(&s, c).kind else { panic!("circles unless another shape is asked for") };
    assert_eq!(c.center.z, 7.0);
}

#[test]
fn labels_of_capitals_and_small_letters_get_frames_of_one_height() {
    let mut s = session();
    let hs = ["a", "A", "b"].map(|v| text(&mut s, [0.0, 0.0], 2.0, 0.0, v));
    let heights: Vec<f64> = framed(&mut s, &hs, json!({"shape": "rectangle"})).into_iter().map(|h| size(&s, h, 0.0).y).collect();
    assert!(heights.iter().all(|y| (y - heights[0]).abs() < 1e-6), "{heights:?}");
}

#[test]
fn constant_frames_share_the_size_asked_for_and_still_hold_their_texts() {
    let mut s = session();
    // The widest text is not the highest.
    let hs =
        [text(&mut s, [0.0, 0.0], 1.0, 0.0, "a long room name"), text(&mut s, [0.0, 20.0], 6.0, 0.0, "8"), text(&mut s, [0.0, 40.0], 1.0, 90.0, "9")];
    let angles = [0.0, 0.0, 90.0];
    let same = |a: f64, b: f64| (a - b).abs() < 1e-9;
    for shape in SHAPES {
        for keep in ["width", "height", "both"] {
            let fitting = framed(&mut s, &hs, json!({"shape": shape}));
            let f = framed(&mut s, &hs, json!({"shape": shape, "size": "constant", "same": keep}));
            let sizes: Vec<Vec2> = f.iter().zip(angles).map(|(h, a)| size(&s, *h, a)).collect();
            let wide = sizes.iter().all(|z| same(z.x, sizes[0].x));
            let high = sizes.iter().all(|z| same(z.y, sizes[0].y));
            assert_eq!((wide, high), (shape == "circle" || keep != "height", shape == "circle" || keep != "width"), "{shape} {keep}: {sizes:?}");
            for (i, h) in hs.into_iter().enumerate() {
                let (was, is) = (gap(&s, h, fitting[i]), gap(&s, h, f[i]));
                assert!(is > was - 1e-9, "{shape} {keep} {i}: the gap shrank from {was} to {is}");
            }
        }
    }
}

#[test]
fn what_has_no_text_to_frame_is_counted_and_alone_refused() {
    let mut s = session();
    let word = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A");
    let blank = text(&mut s, [0.0, 9.0], 2.0, 0.0, "A");
    change(&mut s, blank, |e| {
        let EntityKind::Text(t) = &mut e.kind else { panic!() };
        t.value = "  ".into();
    });
    let line = made(&mut s, "line", json!({"points": [[0, 0], [5, 5]]}));
    let v = s.execute("tcircle", &json!({"handles": [word.hex(), word.hex(), blank.hex(), line.hex()]})).unwrap();
    assert_eq!((v["handles"].as_array().unwrap().len(), v["ignored"].as_u64()), (1, Some(2)), "{v}");
    let before = s.doc().unwrap().entity_count();
    for p in [
        json!({"handles": [blank.hex(), line.hex()]}),
        json!({"handles": [word.hex()], "offset": -1}),
        json!({"handles": [word.hex()], "offset": 1e308}),
        json!({"handles": [word.hex()], "offset": "wide"}),
        json!({"handles": [word.hex()], "shape": "star"}),
        json!({"handles": [word.hex()], "size": "small"}),
        json!({"handles": [word.hex()], "same": "depth"}),
    ] {
        assert!(s.execute("tcircle", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc().unwrap().entity_count(), before);
}

/// "Match text orientation to layout" turns texts upright, but not attribute definitions.
#[test]
fn what_matches_the_layout_is_framed_as_it_is_drawn() {
    let mut s = session();
    let word = text(&mut s, [0.0, 0.0], 2.0, 90.0, "LONG-TAG");
    let tag = made(&mut s, "attdef", json!({"at": [40, 0], "height": 2, "rotation": 90, "tag": "LONG-TAG"}));
    for h in [word, tag] {
        change(&mut s, h, |e| {
            let flag = cadcraft_doc::RawTag { code: 1070, value: "1".into() };
            cadcraft_doc::set_xdata_app(&mut e.common.xdata, "AcadAnnoPO", Some(&[flag]));
        });
        assert!(entity(&s, h).common.matches_layout_orientation());
    }
    let f = framed(&mut s, &[word, tag], json!({"shape": "rectangle"}));
    assert!(size(&s, f[0], 0.0).x > size(&s, f[0], 0.0).y);
    assert!(gap(&s, tag, f[1]) > 0.0, "the tag stays inside its frame");
}

#[test]
fn a_text_on_a_locked_layer_is_framed_on_the_current_layer() {
    let mut s = session();
    s.execute("layer.new", &json!({"name": "NOTES"})).unwrap();
    let h = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A");
    change(&mut s, h, |e| e.common.layer = "NOTES".into());
    s.execute("layer.set", &json!({"name": "NOTES", "locked": true})).unwrap();
    let f = framed(&mut s, &[h], json!({}))[0];
    assert_eq!(entity(&s, f).common.layer, "0");
}

#[test]
fn a_text_of_another_space_is_not_framed_here() {
    let mut s = session();
    let h = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A");
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    assert!(s.execute("tcircle", &json!({"handles": [h.hex()]})).is_err());
}

#[test]
fn typed_it_asks_shows_the_frames_and_remembers_the_answers() {
    let mut s = session();
    text(&mut s, [0.0, 0.0], 2.0, 0.0, "A");
    text(&mut s, [20.0, 0.0], 2.0, 0.0, "a longer one");
    let count = s.doc().unwrap().entity_count();
    s.script("TCIRCLE\nALL\n\n").unwrap();
    assert_eq!(s.preview(Vec2::ZERO).len(), 2, "the frames show before they are drawn");
    s.cmdline("-1").unwrap();
    assert!(s.take_refusal().is_some(), "no gap below none");
    s.cmdline("1e308").unwrap();
    assert!(s.take_refusal().is_some(), "a gap too large to draw is asked for again");
    assert_eq!(s.doc().unwrap().entity_count(), count);
    s.script("0.5\n").unwrap();
    let prompt = s.current_prompt().unwrap().display();
    assert!(!prompt.contains(" or ["), "only its options answer it: {prompt}");
    s.script("R\nC\nH\n").unwrap();
    assert!(s.active_command_id().is_none());
    assert_eq!(s.doc().unwrap().entity_count(), count + 2);
    let drawn: Vec<Handle> = s.doc().unwrap().model.iter().skip(count).map(|e| e.handle).collect();
    let (a, b) = (size(&s, drawn[0], 0.0), size(&s, drawn[1], 0.0));
    assert!((a.y - b.y).abs() < 1e-9 && a.x < b.x, "{a:?} {b:?}");
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().entity_count(), count, "one step takes all of them back");
    // Enter at every prompt draws them once more.
    s.script("TCIRCLE\nALL\n\n\n\n\n\n").unwrap();
    assert!(s.active_command_id().is_none());
    let again: Vec<Vec2> = s.doc().unwrap().model.iter().skip(count).map(|e| size(&s, e.handle, 0.0)).collect();
    assert_eq!(again.len(), 2);
    assert!(again[0].dist(a) < 1e-9 && again[1].dist(b) < 1e-9);
}

#[test]
fn typed_for_one_text_it_does_not_ask_about_sizes() {
    let mut s = session();
    let h = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A");
    let line = made(&mut s, "line", json!({"points": [[0, 0], [5, 5]]}));
    s.set_selection(vec![line]);
    s.cmdline("TCIRCLE").unwrap();
    assert!(s.active_command_id().is_some(), "with no text selected it asks for some");
    s.cancel();
    s.set_selection(vec![h, line]);
    s.script("TCIRCLE\n\nS\n").unwrap();
    assert!(s.active_command_id().is_none());
    assert!(matches!(s.doc().unwrap().model.iter().last().unwrap().kind, EntityKind::LwPolyline(_)));
}

#[test]
fn an_annotative_text_is_framed_at_the_size_it_is_drawn() {
    let mut s = session();
    let h = text(&mut s, [0.0, 0.0], 2.0, 0.0, "A-101");
    let f = framed(&mut s, &[h], json!({"shape": "rectangle"}))[0];
    let plain = size(&s, f, 0.0);
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:10"})).unwrap();
    let scale = s.doc().unwrap().current_anno_scale();
    assert!(scale.factor() > 1.0, "{scale:?}");
    change(&mut s, h, |e| e.common.anno_scales = vec![scale]);
    let f = framed(&mut s, &[h], json!({"shape": "rectangle"}))[0];
    let scaled = size(&s, f, 0.0);
    assert!(scaled.x > plain.x * 2.0 && scaled.y > plain.y * 2.0, "{plain:?} {scaled:?}");
}

/// The letters of a vertical style stand below each other, and the frame is round the column.
#[test]
fn a_column_of_letters_is_framed_from_top_to_bottom() {
    let mut s = session();
    // Of our own making: a dual font whose C is a line 6 up, drawn 8 lower in vertical text.
    let font = "*0,4,cadcraft frame test\n6,2,2,0\n*67,12,UCC\n2,14,8,(0,-8),1,064,2,14,8,(0,-6),040,0\n";
    cadcraft_fonts::shx::register("cadcraft-frame-vertical.shx", &cadcraft_fonts::shx::compile(font).unwrap()).unwrap();
    let style = cadcraft_doc::TextStyle { name: "Down".into(), font: "cadcraft-frame-vertical.shx".into(), vertical: true, ..Default::default() };
    s.doc_mut().unwrap().text_styles.push(style);
    let h = made(&mut s, "text", json!({"at": [5, 5], "height": 2, "text": "CCCC", "style": "Down"}));
    for shape in SHAPES {
        let f = framed(&mut s, &[h], json!({"shape": shape, "offset": 0}))[0];
        assert!(gap(&s, h, f) > -1e-6, "{shape}");
        if shape == "rectangle" {
            let (frame, column) = (size(&s, f, 0.0), Bounds2::from_points(ink(s.doc().unwrap(), h)));
            assert!(frame.y > frame.x, "{frame:?}");
            assert!((frame.y - (column.max.y - column.min.y)).abs() < 1e-6, "no room for a line the column has not: {frame:?}");
        }
    }
}

#[test]
fn a_gap_that_is_taken_can_be_drawn_with_every_answer_after_it() {
    let mut s = session();
    let (small, large) = (text(&mut s, [0.0, 0.0], 2.0, 0.0, "A"), text(&mut s, [0.0, 0.0], 2.0, 0.0, "A"));
    for (h, x, height) in [(small, 8e307, 2.0), (large, 0.0, 1e307)] {
        change(&mut s, h, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!() };
            (t.insert.x, t.height) = (x, height);
        });
    }
    let (mut taken, mut refused) = (0, 0);
    for tenths in 80..110 {
        s.set_selection(vec![small, large]);
        s.script("TCIRCLE\n").unwrap();
        s.cmdline(&format!("{}", f64::from(tenths) / 10.0)).unwrap();
        if s.take_refusal().is_some() {
            refused += 1;
            s.cancel();
            continue;
        }
        taken += 1;
        for answer in ["S", "C", "W"] {
            s.cmdline(answer).unwrap();
        }
        assert!(s.active_command_id().is_none(), "the gap {tenths}/10 was taken but not drawn");
    }
    assert!(taken > 0 && refused > 0, "{taken} {refused}");
}
