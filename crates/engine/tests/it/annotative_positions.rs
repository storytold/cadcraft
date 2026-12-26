//! An annotative object can sit somewhere else at one of its scales: its grips move it at the
//! current annotation scale only (when it supports several), MOVE and ROTATE move every scale,
//! and ANNORESET puts every scale back where the current one is.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{AnnoDraw, Entity, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::{Value, json};

fn setvar(s: &mut Session, name: &str, value: Value) {
    s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
}

fn handle(r: &Value) -> Handle {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).and_then(Handle::parse_hex).unwrap()
}

fn entity(s: &Session, h: Handle) -> Entity {
    (**s.doc().unwrap().entity(h).unwrap()).clone()
}

/// Annotative text at the origin supporting 1:1 and 1:50, with 1:50 current.
fn two_scales() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let h = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    (s, h)
}

/// Where `h` shows at annotation scale `name`.
fn shown_at(s: &mut Session, h: Handle, name: &str) -> Vec2 {
    setvar(s, "CANNOSCALE", json!(name));
    let d = s.doc().unwrap();
    match d.anno_shown(d.entity(h).unwrap()) {
        EntityKind::Text(t) => t.insert.xy(),
        EntityKind::MText(t) => t.insert.xy(),
        EntityKind::MLeader(m) => m.landing.xy(),
        EntityKind::Dimension(dm) => dm.text_mid.xy(),
        k => panic!("{k:?}"),
    }
}

fn near(a: Vec2, b: Vec2) -> bool {
    a.dist(b) < 1e-9
}

#[test]
fn a_grip_moves_text_at_the_current_scale_only() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    // The grips show where the object is.
    assert!(near(s.grips_of(h).unwrap()[0], Vec2::new(5.0, 5.0)));
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(5.0, 5.0)));
    assert!(near(shown_at(&mut s, h, "1:1"), Vec2::ZERO));
}

#[test]
fn grip_scale_keeps_the_displayed_annotation_pivot_and_its_elevation() {
    let (mut s, h) = two_scales();
    let (z, other_z) = (7.0, 2.0);
    s.doc_mut().unwrap().header.set_f64("ELEVATION", other_z);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!("expected text") };
            t.insert.z = z;
        })
        .unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    let pivot = s.grips_of(h).unwrap()[0];
    assert!(near(pivot, Vec2::new(5.0, 5.0)));
    let EntityKind::Text(before) = entity(&s, h).kind else { panic!("expected text") };
    s.execute("grip.scale", &json!({ "handles": [h.hex()], "baseHandle": h.hex(), "index": 0, "factor": 2.0 })).unwrap();
    let EntityKind::Text(after) = entity(&s, h).kind else { panic!("expected text") };
    assert!(near(s.grips_of(h).unwrap()[0], pivot), "the displayed grip is stationary");
    assert!((after.insert.z - z).abs() < 1e-9, "the selected grip's Z is stationary, not ELEVATION");
    assert!((after.height - 2.0 * before.height).abs() < 1e-9, "the scale operation actually took effect");
}

#[test]
fn undo_takes_a_move_at_one_scale_back() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    assert_eq!(entity(&s, h).common.anno_moves.len(), 1);
    s.execute("undo", &json!({})).unwrap();
    assert!(entity(&s, h).common.anno_moves.is_empty());
}

#[test]
fn move_and_rotate_carry_every_scale() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    s.execute("move", &json!({ "handles": [h.hex()], "delta": [1, 0] })).unwrap();
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(6.0, 5.0)));
    assert!(near(shown_at(&mut s, h, "1:1"), Vec2::new(1.0, 0.0)));
    s.execute("rotate", &json!({ "handles": [h.hex()], "base": [0, 0], "angle": 90 })).unwrap();
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(-5.0, 6.0)));
    assert!(near(shown_at(&mut s, h, "1:1"), Vec2::new(0.0, 1.0)));
}

/// STRETCH takes text whose shown position is inside the window, as JSON and at the prompts, where
/// it previews it as it will show, and like MOVE it carries every scale (#4734). A layout viewport
/// shows it at the viewport's scale, whatever the current one.
#[test]
fn stretch_moves_text_where_it_shows() {
    for (prompts, viewport) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut s, h) = two_scales();
        s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [500, 500] })).unwrap();
        if viewport {
            setvar(&mut s, "CANNOSCALE", json!("1:1"));
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
            s.execute("viewport.set", &json!({ "handle": vp["viewports"][0], "scale": "1:50", "center": [0, 0] })).unwrap();
            s.execute("mspace", &json!({ "handle": vp["viewports"][0] })).unwrap();
        }
        if prompts {
            s.script("STRETCH C 600,600 400,400  0,0\n").unwrap();
            let to = Vec2::new(510.0, 500.0);
            assert!(s.preview(Vec2::new(10.0, 0.0)).iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if near(t.insert.xy(), to))));
            s.cmdline("10,0").unwrap();
        } else {
            s.execute("stretch", &json!({ "window": [[400, 400], [600, 600]], "delta": [10, 0] })).unwrap();
        }
        if viewport {
            s.execute("pspace", &json!({})).unwrap();
            s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
        }
        let case = format!("prompts {prompts}, viewport {viewport}");
        assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(510.0, 500.0)), "{case}");
        assert!(near(shown_at(&mut s, h, "1:1"), Vec2::new(10.0, 0.0)), "{case}");
    }
}

/// The text of an annotative dimension is tested where it shows too: a window round it moves it, one
/// round its place at the other scale doesn't.
#[test]
fn stretch_moves_dimension_text_where_it_shows() {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let h = handle(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 20] })).unwrap());
    // On the dimension line at 1:1 (clear of its middle, which the line is defined by), far from it at 1:50.
    let on_line = Vec2::new(2.5, 20.0);
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 3, "to": [on_line.x, on_line.y] })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 3, "to": [500, 500] })).unwrap();
    let r = s.execute("stretch", &json!({ "window": [[1.5, 19], [3.5, 21]], "delta": [10, 0] })).unwrap();
    assert_eq!(r["stretched"], 0, "the line is crossed, the text isn't shown there");
    // One window crosses the line, the other holds the text.
    s.script("STRETCH C 3.5,21 1.5,19 C 600,600 400,400  0,0 10,0\n").unwrap();
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(510.0, 500.0)));
    assert!(near(shown_at(&mut s, h, "1:1"), on_line + Vec2::new(10.0, 0.0)));
}

/// Automatic text shown away from the dimension at one scale stays where STRETCH takes it, also
/// after a save and reopen. At the other scale it stays automatic.
#[test]
fn stretch_keeps_automatic_dimension_text_where_it_puts_it() {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({ "name": "Notes", "annotative": true, "current": true, "DIMTAD": 0 })).unwrap();
    let h = handle(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [1000, 0], "at": [1000, 100] })).unwrap());
    let centred = shown_at(&mut s, h, "1:1");
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 3, "to": [500, 500] })).unwrap();
    // One window crosses the dimension line clear of its points, the other holds the text.
    s.script("STRETCH C 300,110 200,90 C 550,550 450,450  0,0 10,0\n").unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2000), ..Default::default() };
    let file = cadcraft_io::write_with(s.doc().unwrap(), "a.dxf", &opts).unwrap();
    let mut reopened = Session::empty();
    reopened.open_drawing(cadcraft_io::read(&file, "a.dxf").unwrap(), "a.dxf", None);
    for s in [&mut s, &mut reopened] {
        assert!(near(shown_at(s, h, "1:50"), Vec2::new(510.0, 500.0)));
        assert!(near(shown_at(s, h, "1:1"), centred));
        assert!(matches!(&entity(s, h).kind, EntityKind::Dimension(dm) if !dm.user_text_pos));
    }
}

#[test]
fn annoreset_puts_every_scale_at_the_current_one() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    let r = s.execute("annoreset", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(r["reset"], 1, "{r}");
    assert!(entity(&s, h).common.anno_moves.is_empty());
    assert!(near(shown_at(&mut s, h, "1:1"), Vec2::new(5.0, 5.0)));
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(5.0, 5.0)));
}

#[test]
fn removing_a_scale_drops_its_position() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    s.execute("objectscale", &json!({ "handles": [h.hex()], "delete": "1:50" })).unwrap();
    assert!(entity(&s, h).common.anno_moves.is_empty());
}

#[test]
fn an_object_with_one_scale_moves_everywhere() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    let h = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap());
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    let e = entity(&s, h);
    assert!(e.common.anno_moves.is_empty());
    let EntityKind::Text(t) = &e.kind else { panic!() };
    assert!(near(t.insert.xy(), Vec2::new(5.0, 5.0)));
}

#[test]
fn a_multileader_moves_its_content_and_keeps_its_arrowhead() {
    let mut s = Session::new();
    s.execute("mleaderstyle", &json!({ "name": "Anno", "annotative": true })).unwrap();
    let h = handle(&s.execute("mleader", &json!({ "points": [[0, 0], [5, 5]], "text": "A" })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    let EntityKind::MLeader(m) = entity(&s, h).kind else { panic!() };
    let landing = m.leaders.iter().map(Vec::len).sum::<usize>();
    let to = m.landing.xy() + Vec2::new(2.0, 1.0);
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": landing, "to": [to.x, to.y] })).unwrap();
    assert!(near(shown_at(&mut s, h, "1:50"), to));
    assert!(near(shown_at(&mut s, h, "1:1"), m.landing.xy()));
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    let d = s.doc().unwrap();
    let EntityKind::MLeader(shown) = d.anno_shown(d.entity(h).unwrap()) else { panic!() };
    assert!(near(shown.leaders[0][0].xy(), Vec2::ZERO), "the arrowhead stays");
}

#[test]
fn a_dimension_moves_its_text_at_one_scale() {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({ "name": "Anno", "annotative": true, "current": true })).unwrap();
    let h = handle(&s.execute("dimaligned", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 2] })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:2"));
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:2" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 3, "to": [20, 20] })).unwrap();
    assert!(near(shown_at(&mut s, h, "1:2"), Vec2::new(20.0, 20.0)));
    let e = entity(&s, h);
    let EntityKind::Dimension(dm) = &e.kind else { panic!() };
    assert!(!near(dm.text_mid.xy(), Vec2::new(20.0, 20.0)), "the shared text position stays");
    assert_eq!(e.common.anno_moves.len(), 1);
}

#[test]
fn shown_draws_through_the_offset() {
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    let d = s.doc().unwrap();
    assert!(matches!(d.anno_draw(d.entity(h).unwrap()), AnnoDraw::Scaled { by, .. } if near(by, Vec2::new(5.0, 5.0))));
    let b = cadcraft_engine::doc::entity_bounds(d, d.entity(h).unwrap(), 0);
    assert!(b.min.x > 4.0 && b.min.y > 4.0, "{b:?}");
}

#[test]
fn hostile_offsets_never_panic() {
    let (mut s, h) = two_scales();
    for to in [json!([1e308, -1e308]), json!([f64::MAX, 0]), json!(["x", 1])] {
        let _ = s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": to }));
    }
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.move_at("1:50", Vec2::new(f64::NAN, 1.0))).unwrap();
    let _ = s.execute("annoreset", &json!({ "handles": [h.hex()] }));
    let _ = s.execute("rotate", &json!({ "handles": [h.hex()], "base": [0, 0], "angle": 1e300 }));
    let d = s.doc().unwrap();
    let _ = cadcraft_engine::render::build(d, &cadcraft_engine::doc::Space::Model, &Default::default());
    let _ = bounds(d, h);
}

fn bounds(d: &cadcraft_engine::doc::Drawing, h: Handle) -> cadcraft_engine::geom::Bounds2 {
    cadcraft_engine::doc::entity_bounds(d, d.entity(h).unwrap(), 0)
}

#[test]
fn in_a_viewport_grips_and_annoreset_use_the_viewport_s_scale() {
    // The text moved at 1:50; CANNOSCALE is 1:1 while a 1:50 viewport is active (MSPACE): the
    // grips show where the viewport draws it, a grip moves it at 1:50, ANNORESET takes 1:50's place.
    let (mut s, h) = two_scales();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();
    assert!((s.anno_view().unwrap() - 50.0).abs() < 1e-9);
    assert!(near(s.grips_of(h).unwrap()[0], Vec2::new(5.0, 5.0)), "{:?}", s.grips_of(h));
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [7, 7] })).unwrap();
    assert!(near(s.grips_of(h).unwrap()[0], Vec2::new(7.0, 7.0)));
    s.execute("annoreset", &json!({ "handles": [h.hex()] })).unwrap();
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    // 1:1 was never moved by the grips, and now sits where 1:50 is.
    assert!(near(shown_at(&mut s, h, "1:1"), Vec2::new(7.0, 7.0)));
    assert!(near(shown_at(&mut s, h, "1:50"), Vec2::new(7.0, 7.0)));
}

#[test]
fn in_a_viewport_picks_and_selections_find_what_it_draws() {
    // Text 12.5 tall at 1:50 and 0.25 at the current 1:1, through a 1:50 viewport (#4335).
    let (mut s, h) = two_scales();
    let ends = |s: &mut Session, scale: &str| {
        setvar(s, "CANNOSCALE", json!(scale));
        bounds(s.doc().unwrap(), h)
    };
    let (large, small) = (ends(&mut s, "1:50"), ends(&mut s, "1:1"));
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().unwrap().to_string();
    let scaled = |s: &mut Session, scale: &str| {
        s.execute("viewport.set", &json!({ "handle": vh, "scale": scale, "center": [0, 0] })).unwrap();
    };
    scaled(&mut s, "1:50");
    s.execute("mspace", &json!({ "handle": vh })).unwrap();
    let selects = |s: &mut Session, p: Value| s.execute("select", &p).unwrap()["selected"] == 1;

    // Far outside the 1:1 text, inside the letters the viewport shows.
    let on = large.center();
    let at = json!({ "at": [on.x, on.y], "aperture": 0.01 });
    let crossing = json!({ "window": [[on.x, on.y], [on.x + 1.0, on.y + 1.0]], "crossing": true });
    let round_small = json!({ "window": [[small.min.x - 0.1, small.min.y - 0.1], [small.max.x + 0.1, small.max.y + 0.1]] });
    let round_large = json!({ "window": [[large.min.x - 0.1, large.min.y - 0.1], [large.max.x + 0.1, large.max.y + 0.1]] });
    assert!(selects(&mut s, at.clone()));
    assert!(selects(&mut s, crossing));
    assert!(selects(&mut s, round_large));
    assert!(!selects(&mut s, round_small.clone()), "a window round the size it isn't drawn at");
    s.execute("select", &json!({ "clear": true })).unwrap();
    s.idle_click(on, false).unwrap();
    assert_eq!(s.selection(), [h]);

    // It follows an edit, the viewport's scale and leaving the viewport.
    s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [1000, 0] })).unwrap();
    assert!(!selects(&mut s, at.clone()));
    s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [-1000, 0] })).unwrap();
    assert!(selects(&mut s, at.clone()));
    scaled(&mut s, "1:1");
    assert!(!selects(&mut s, at.clone()));
    assert!(selects(&mut s, round_small));
    scaled(&mut s, "1:50");
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(!selects(&mut s, at));
}

#[test]
fn viewports_at_different_scales_each_pick_what_they_draw() {
    // Going from one viewport to another edits nothing, so only the scale tells them apart.
    let (mut s, h) = two_scales();
    let on = bounds(s.doc().unwrap(), h).center();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let mut viewport = |at: f64, scale: &str| {
        let vp = s.execute("mview", &json!({ "p1": [at, 0], "p2": [at + 90.0, 90] })).unwrap();
        let vh = vp["viewports"][0].as_str().unwrap().to_string();
        s.execute("viewport.set", &json!({ "handle": vh, "scale": scale, "center": [0, 0] })).unwrap();
        vh
    };
    let (at_50, at_20, at_30) = (viewport(0.0, "1:50"), viewport(100.0, "1:20"), viewport(200.0, "1:30"));
    let mut picks = |vh: &str| {
        s.execute("mspace", &json!({ "handle": vh })).unwrap();
        let hit = s.execute("select", &json!({ "at": [on.x, on.y], "aperture": 0.01 })).unwrap()["selected"] == 1;
        (hit, s.pick_doc().unwrap())
    };
    assert!(picks(&at_50).0);
    let (hit, shown) = picks(&at_20);
    assert!(!hit, "the size another viewport draws");
    // The text supports neither 1:20 nor 1:30: both show the same, so the two viewports share one
    // copy of the drawing.
    assert!(std::sync::Arc::ptr_eq(&shown, &picks(&at_30).1));
    assert!(picks(&at_50).0);
}
