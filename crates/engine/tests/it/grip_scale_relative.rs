//! The `** SCALE **` grip mode's reLative option (#3788), as SCALE's: for that edit, a dragged,
//! picked or typed point's factor is measured against what the edit scales (the point's distance
//! from the base grip over the distance from the base grip to the farthest corner of their
//! extents), so that corner gives 1 in any units and at any size. The preview, Dynamic Input's live
//! factor and the scaled result agree. Without the option a point's factor is its distance from
//! the base grip, as before; typed factors and Reference work as before either way.

use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::json;

/// A selected line from (0,0) to (2000,1000), its start grip hot and the grip edit at
/// `** SCALE **` (STRETCH, MOVE, ROTATE, SCALE), without reLative.
fn at_grip_scale() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("line", &json!({ "points": [[0, 0], [2000, 1000]] })).unwrap();
    let h = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    grip_scale(&mut s, h);
    (s, h)
}

/// Select `h` and start a grip edit on its start grip, cycled to `** SCALE **`.
fn grip_scale(s: &mut Session, h: Handle) {
    s.set_selection(vec![h]);
    let start = s.grips_of(h).unwrap().iter().position(|g| g.near(Vec2::ZERO, 1e-9)).unwrap();
    s.start_grip_edit(&[(h, start)]).unwrap();
    for _ in 0..3 {
        s.cmdline("").unwrap();
    }
    assert!(s.prompt_text().contains("** SCALE **"), "{}", s.prompt_text());
}

/// As [`at_grip_scale`], with reLative chosen (its shortcut, `L`).
fn at_relative() -> (Session, Handle) {
    let (mut s, h) = at_grip_scale();
    s.cmdline("L").unwrap();
    (s, h)
}

/// Every line's end points.
fn lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.xy(), l.b.xy())) } else { None }).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

/// The distance from the base grip (0,0) to the far corner (2000,1000): a factor of 1 after reLative.
fn unit() -> f64 {
    Vec2::new(2000.0, 1000.0).len()
}

/// The far end of the line the preview draws with the cursor at `c`.
fn previewed_end(s: &Session, c: Vec2) -> Vec2 {
    let preview = s.preview(c);
    let EntityKind::Line(l) = &preview[0].kind else { panic!("{preview:?}") };
    l.b.xy()
}

#[test]
fn without_the_option_a_picked_or_typed_point_gives_its_distance_from_the_base_grip() {
    // The same point picked and typed at the factor prompt: both scale by its distance from the
    // base grip, as before #3788, and the prompt offers reLative but no circle.
    for typed in [false, true] {
        let (mut s, _) = at_grip_scale();
        let p = s.current_prompt().unwrap();
        assert!(p.factor && p.keywords.iter().any(|k| k == "reLative"), "{p:?}");
        assert_eq!(p.factor_size, Some([2000.0, 1000.0]));
        assert_eq!(p.factor_unit, None, "no circle without the option");
        let c = Vec2::new(0.0, 2.0);
        assert!(near(s.live_factor(c).unwrap(), 2.0));
        assert!(previewed_end(&s, c).near(Vec2::new(4000.0, 2000.0), 1e-6));
        if typed {
            s.cmdline("0,2").unwrap();
        } else {
            s.input(Input::Point(c)).unwrap();
        }
        assert!(s.running.is_none(), "typed {typed}: {:?}", s.log);
        let (a, b) = lines(&s)[0];
        assert!(a.near(Vec2::ZERO, 1e-9) && b.near(Vec2::new(4000.0, 2000.0), 1e-6), "typed {typed}: {a:?} {b:?}");
    }
}

#[test]
fn with_the_option_a_picked_or_typed_point_is_measured_against_the_selection() {
    // Twice the far corner's distance, picked or typed: a factor of 2, not the 4472 its distance
    // from the base grip would give. The preview and the live factor say the same.
    let corner = Vec2::new(2000.0, 1000.0);
    for typed in [false, true] {
        let (mut s, _) = at_relative();
        let p = s.current_prompt().unwrap();
        assert!(p.factor, "Dynamic Input shows one factor box");
        assert_eq!(p.factor_size, Some([2000.0, 1000.0]));
        assert!(near(p.factor_unit.unwrap(), unit()), "{:?}", p.factor_unit);
        assert!(near(s.live_factor(corner).unwrap(), 1.0));
        assert!(near(s.live_factor(corner * 1.1).unwrap(), 1.1));
        assert!(near(s.live_factor(Vec2::new(0.0, unit() / 2.0)).unwrap(), 0.5));
        assert!(previewed_end(&s, corner * 2.0).near(corner * 2.0, 1e-6));
        if typed {
            s.cmdline("4000,2000").unwrap();
        } else {
            s.input(Input::Point(corner * 2.0)).unwrap();
        }
        assert!(s.running.is_none(), "typed {typed}: {:?}", s.log);
        let (a, b) = lines(&s)[0];
        assert!(a.near(Vec2::ZERO, 1e-9) && b.near(corner * 2.0, 1e-6), "typed {typed}: {a:?} {b:?}");
    }
}

#[test]
fn the_option_lasts_for_one_edit() {
    let (mut s, h) = at_relative();
    s.cmdline("4000,2000").unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    // The next grip edit measures a point from the base grip again, and offers no circle.
    grip_scale(&mut s, h);
    assert_eq!(s.current_prompt().unwrap().factor_unit, None);
    assert!(near(s.live_factor(Vec2::new(3.0, 4.0)).unwrap(), 5.0));
}

#[test]
fn copy_scales_each_copy_by_the_factor_shown() {
    // Each pick is measured against the original, not against the previous copy.
    for (relative, picks) in [(false, ["2,0", "0.5,0"]), (true, ["4000,2000", "1000,500"])] {
        let (mut s, _) = at_grip_scale();
        s.cmdline("C").unwrap();
        if relative {
            s.cmdline("L").unwrap();
        }
        for t in picks.into_iter().chain([""]) {
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "relative {relative}: {:?}", s.log);
        let mut ends: Vec<f64> = lines(&s).iter().map(|(_, b)| b.x).collect();
        ends.sort_by(f64::total_cmp);
        // The original, a copy at 2 and one at 0.5.
        assert_eq!(ends.len(), 3, "relative {relative}: {ends:?}");
        assert!(near(ends[0], 1000.0) && near(ends[1], 2000.0) && near(ends[2], 4000.0), "relative {relative}: {ends:?}");
    }
}

#[test]
fn the_unit_follows_a_new_base_point() {
    let (mut s, _) = at_relative();
    s.cmdline("B").unwrap();
    s.cmdline("-1000,0").unwrap();
    // From (-1000,0) the far corner (2000,1000) sets the unit.
    let unit = Vec2::new(3000.0, 1000.0).len();
    assert!(near(s.current_prompt().unwrap().factor_unit.unwrap(), unit));
    assert!(near(s.live_factor(Vec2::new(2000.0, 1000.0)).unwrap(), 1.0));
    s.cmdline(&format!("{},0", 2.0 * unit - 1000.0)).unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    let (a, b) = lines(&s)[0];
    assert!(a.near(Vec2::new(1000.0, 0.0), 1e-6) && b.near(Vec2::new(5000.0, 2000.0), 1e-6), "{a:?} {b:?}");
}

#[test]
fn a_point_on_the_base_grip_is_refused_but_still_previewed() {
    for relative in [false, true] {
        let (mut s, _) = if relative { at_relative() } else { at_grip_scale() };
        assert_eq!(s.live_factor(Vec2::ZERO), None, "relative {relative}");
        // The preview is drawn, shrunk to the base grip, as SCALE draws it.
        let preview = s.preview(Vec2::ZERO);
        assert_eq!(preview.len(), 2, "relative {relative}: {preview:?}");
        // Collapsed to almost nothing: a tiny positive factor, not the line at its size or at none.
        let end = previewed_end(&s, Vec2::ZERO).len();
        assert!(end > 0.0 && end < 1e-3, "relative {relative}: the far end previews {end} from the base grip");
        let _ = s.cmdline("0,0");
        assert!(s.running.is_some(), "relative {relative}: the edit ended: {:?}", s.log);
        assert!(lines(&s)[0].1.near(Vec2::new(2000.0, 1000.0), 1e-9));
    }
}

#[test]
fn typed_factors_and_reference_are_unchanged() {
    for relative in [false, true] {
        let start = || if relative { at_relative() } else { at_grip_scale() };
        let (mut s, _) = start();
        s.cmdline("3").unwrap();
        assert!(lines(&s)[0].1.near(Vec2::new(6000.0, 3000.0), 1e-6), "relative {relative}: {:?}", lines(&s));
        // Reference: the new length is a point's distance from the base grip, over the reference.
        let (mut s, _) = start();
        for t in ["R", "10"] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(s.live_factor(Vec2::new(0.0, 20.0)), None, "Reference asks for a length, not a factor");
        assert!(s.current_prompt().unwrap().factor_unit.is_none());
        s.cmdline("0,20").unwrap();
        assert!(s.running.is_none(), "relative {relative}: {:?}", s.log);
        assert!(lines(&s)[0].1.near(Vec2::new(4000.0, 2000.0), 1e-6), "relative {relative}: {:?}", lines(&s));
    }
    // The other modes keep their prompts as they were: no reLative, no factor box.
    let (mut s, _) = at_grip_scale();
    s.cmdline("").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(p.message.contains("** MIRROR **") && !p.factor && p.factor_unit.is_none(), "{p:?}");
    assert!(!p.keywords.iter().any(|k| k == "reLative"), "{p:?}");
    assert_eq!(s.live_factor(Vec2::new(4000.0, 2000.0)), None);
}

/// The line from (0,0) to (2000,1000) and a long one from (0,0) to (20000,0) on a locked layer,
/// both selected, the first one's start grip hot and the grip edit at `** SCALE **`.
fn at_grip_scale_with_a_locked_line() -> Session {
    let mut s = Session::new();
    let free = s.execute("line", &json!({ "points": [[0, 0], [2000, 1000]] })).unwrap();
    let free = Handle::parse_hex(free["handles"][0].as_str().unwrap()).unwrap();
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    s.execute("layer.current", &json!({ "name": "L" })).unwrap();
    let held = s.execute("line", &json!({ "points": [[0, 0], [20000, 0]] })).unwrap();
    let held = Handle::parse_hex(held["handles"][0].as_str().unwrap()).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    s.set_selection(vec![free, held]);
    let start = s.grips_of(free).unwrap().iter().position(|g| g.near(Vec2::ZERO, 1e-9)).unwrap();
    s.start_grip_edit(&[(free, start)]).unwrap();
    for _ in 0..3 {
        s.cmdline("").unwrap();
    }
    assert!(s.prompt_text().contains("** SCALE **"), "{}", s.prompt_text());
    s
}

#[test]
fn an_object_the_edit_leaves_alone_is_left_out_of_the_unit_and_the_size() {
    // The edit scales the line and leaves the locked one alone, so only the line sets the size
    // shown and the unit; a Copy scales a copy of the locked one too, so then it counts.
    let mut s = at_grip_scale_with_a_locked_line();
    s.cmdline("L").unwrap();
    let p = s.current_prompt().unwrap();
    assert_eq!(p.factor_size, Some([2000.0, 1000.0]), "{p:?}");
    assert!(near(p.factor_unit.unwrap(), unit()), "{:?}", p.factor_unit);
    s.cmdline("C").unwrap();
    let p = s.current_prompt().unwrap();
    assert_eq!(p.factor_size, Some([20000.0, 1000.0]), "{p:?}");
    assert!(near(p.factor_unit.unwrap(), Vec2::new(20000.0, 1000.0).len()), "{:?}", p.factor_unit);
}
