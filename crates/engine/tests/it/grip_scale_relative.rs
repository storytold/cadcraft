//! The `** SCALE **` grip mode measures a dragged or picked factor against what it scales, as
//! SCALE does (#3788): the point's distance from the base grip over the distance from the base grip
//! to the farthest corner of the targets' extents, so that corner gives 1 in any units and at any
//! size. The preview, Dynamic Input's live factor and the scaled result agree; typed factors and
//! Reference work as before.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::json;

/// A selected line from (0,0) to (2000,1000), its start grip hot and the grip edit at
/// `** SCALE **` (STRETCH, MOVE, ROTATE, SCALE).
fn at_grip_scale() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("line", &json!({ "points": [[0, 0], [2000, 1000]] })).unwrap();
    let h = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    s.set_selection(vec![h]);
    let start = s.grips_of(h).unwrap().iter().position(|g| g.near(Vec2::ZERO, 1e-9)).unwrap();
    s.start_grip_edit(&[(h, start)]).unwrap();
    for _ in 0..3 {
        s.cmdline("").unwrap();
    }
    assert!(s.prompt_text().contains("** SCALE **"), "{}", s.prompt_text());
    (s, h)
}

/// Every line's end points.
fn lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.xy(), l.b.xy())) } else { None }).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

/// The distance from the base grip (0,0) to the far corner (2000,1000): a factor of 1.
fn unit() -> f64 {
    Vec2::new(2000.0, 1000.0).len()
}

#[test]
fn the_prompt_asks_for_a_factor_measured_against_the_selection() {
    let (s, _) = at_grip_scale();
    let p = s.current_prompt().unwrap();
    assert!(p.factor, "Dynamic Input shows one factor box");
    assert_eq!(p.factor_size, Some([2000.0, 1000.0]));
    assert!(near(p.factor_unit.unwrap(), unit()), "{:?}", p.factor_unit);
    let corner = Vec2::new(2000.0, 1000.0);
    assert!(near(s.live_factor(corner).unwrap(), 1.0));
    assert!(near(s.live_factor(corner * 1.1).unwrap(), 1.1));
    assert!(near(s.live_factor(Vec2::new(0.0, unit() / 2.0)).unwrap(), 0.5));
}

#[test]
fn a_picked_point_scales_by_the_factor_the_preview_shows() {
    for (pick, factor) in [("4000,2000", 2.0), ("2000,1000", 1.0), ("500,250", 0.25)] {
        let (mut s, _) = at_grip_scale();
        let c: Vec<f64> = pick.split(',').map(|v| v.parse().unwrap()).collect();
        let c = Vec2::new(c[0], c[1]);
        assert!(near(s.live_factor(c).unwrap(), factor), "{pick}");
        // The preview: the line at that factor, then the rubber band from the base grip.
        let preview = s.preview(c);
        let EntityKind::Line(l) = &preview[0].kind else { panic!("{preview:?}") };
        assert!(l.b.xy().near(Vec2::new(2000.0, 1000.0) * factor, 1e-6), "{pick}: {:?}", l.b);
        s.cmdline(pick).unwrap();
        assert!(s.running.is_none(), "{pick}: {:?}", s.log);
        let (a, b) = lines(&s)[0];
        assert!(a.near(Vec2::ZERO, 1e-9), "the base grip stays: {a:?}");
        assert!(b.near(Vec2::new(2000.0, 1000.0) * factor, 1e-6), "{pick}: {b:?}");
    }
}

#[test]
fn copy_scales_each_copy_by_the_factor_shown() {
    let (mut s, _) = at_grip_scale();
    for t in ["C", "4000,2000", "1000,500", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none(), "{:?}", s.log);
    let mut ends: Vec<f64> = lines(&s).iter().map(|(_, b)| b.x).collect();
    ends.sort_by(f64::total_cmp);
    // The original, a copy at 2 and one at 0.5: the second pick is measured against the original,
    // not against the first copy.
    assert_eq!(ends.len(), 3, "{ends:?}");
    assert!(near(ends[0], 1000.0) && near(ends[1], 2000.0) && near(ends[2], 4000.0), "{ends:?}");
}

#[test]
fn the_unit_follows_a_new_base_point() {
    let (mut s, _) = at_grip_scale();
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
    let (mut s, _) = at_grip_scale();
    assert_eq!(s.live_factor(Vec2::ZERO), None);
    // The preview is drawn, shrunk to the base grip, as SCALE draws it.
    let preview = s.preview(Vec2::ZERO);
    assert_eq!(preview.len(), 2, "{preview:?}");
    let _ = s.cmdline("0,0");
    assert!(s.running.is_some(), "the edit ended: {:?}", s.log);
    assert!(lines(&s)[0].1.near(Vec2::new(2000.0, 1000.0), 1e-9));
}

#[test]
fn typed_factors_and_reference_are_unchanged() {
    let (mut s, _) = at_grip_scale();
    s.cmdline("3").unwrap();
    assert!(lines(&s)[0].1.near(Vec2::new(6000.0, 3000.0), 1e-6), "{:?}", lines(&s));
    // Reference: the new length is a point's distance from the base grip, over the reference.
    let (mut s, _) = at_grip_scale();
    for t in ["R", "10"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.live_factor(Vec2::new(0.0, 20.0)), None, "Reference asks for a length, not a factor");
    assert!(s.current_prompt().unwrap().factor_unit.is_none());
    s.cmdline("0,20").unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    assert!(lines(&s)[0].1.near(Vec2::new(4000.0, 2000.0), 1e-6), "{:?}", lines(&s));
    // The other modes keep their prompts as they were.
    let (mut s, _) = at_grip_scale();
    s.cmdline("").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(p.message.contains("** MIRROR **") && !p.factor && p.factor_unit.is_none(), "{p:?}");
    assert_eq!(s.live_factor(Vec2::new(4000.0, 2000.0)), None);
}
