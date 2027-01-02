//! ALIGNSPACE: a layout viewport's view set from points in the model and on the sheet (#5401).

use cadcraft_engine::doc::{EntityKind, Handle, Space, Viewport};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use serde_json::json;

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn viewport(s: &Session, h: Handle) -> Viewport {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        k => panic!("not a viewport: {k:?}"),
    }
}

/// Changes viewport `h` in place.
fn change(s: &mut Session, h: Handle, f: impl Fn(&mut Viewport)) {
    let changed = |e: &mut cadcraft_engine::doc::Entity| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            f(v);
        }
    };
    s.doc_mut().unwrap().modify_entity(h, changed).unwrap();
}

/// Layout1 with two viewports side by side, each at 1:10 on its own part of the model.
fn session() -> (Session, [Handle; 2]) {
    let mut s = Session::new();
    s.new_drawing(true);
    s.execute("line", &json!({ "points": [[0, 0], [1000, 500]] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let old: Vec<String> = s
        .doc()
        .unwrap()
        .layout("Layout1")
        .unwrap()
        .entities
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1))
        .map(|e| e.handle.hex())
        .collect();
    if !old.is_empty() {
        s.execute("erase", &json!({ "handles": old })).unwrap();
    }
    let mut add = |x: f64| {
        let r = s.execute("mview", &json!({ "p1": [x, 20], "p2": [x + 90.0, 80] })).unwrap();
        let h = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
        s.execute("viewport.set", &json!({ "handle": h.hex(), "scale": "1:10", "center": [x * 10.0, 200] })).unwrap();
        h
    };
    let both = [add(10.0), add(110.0)];
    (s, both)
}

fn starts(s: &mut Session) {
    s.start("alignspace").unwrap();
}

fn point(s: &mut Session, x: f64, y: f64) {
    s.input(Input::Point(p(x, y))).unwrap();
}

fn asked(s: &Session) -> String {
    s.current_prompt().map(|q| q.message).unwrap_or_default()
}

#[test]
fn one_pair_of_points_pans_and_two_pairs_also_scale_and_turn() {
    let (mut s, [h, _]) = session();
    // As it is, turned, and seen from below, which mirrors it.
    for (twist, from_below) in [(0.0, false), (0.6, false), (-2.5, true)] {
        change(&mut s, h, |v| (v.twist, v.from_below) = (twist, from_below));
        let before = viewport(&s, h);

        s.execute("alignspace", &json!({ "handle": h.hex(), "model": [[300, 40]], "paper": [[25, 70]] })).unwrap();
        let v = viewport(&s, h);
        assert!(v.model_to_paper(p(300.0, 40.0)).near(p(25.0, 70.0), 1e-9), "{v:?}");
        assert_eq!((v.view_height, v.twist, v.from_below), (before.view_height, before.twist, before.from_below), "one pair only pans");

        let pairs = json!({ "handle": h.hex(), "model": [[300, 40], [1300, 40]], "paper": [[25, 70], [25, 30]] });
        s.execute("alignspace", &pairs).unwrap();
        let v = viewport(&s, h);
        assert!(v.model_to_paper(p(300.0, 40.0)).near(p(25.0, 70.0), 1e-9), "{v:?}");
        assert!(v.model_to_paper(p(1300.0, 40.0)).near(p(25.0, 30.0), 1e-9), "{v:?}");
        assert_eq!((v.center, v.width, v.height, v.from_below), (before.center, before.width, before.height, from_below), "the frame stays");
        let revision = s.state().unwrap().revision;
        let again = s.execute("alignspace", &pairs).unwrap();
        assert_eq!(again["changed"], false, "the same points already meet: {again}");
        assert_eq!(s.state().unwrap().revision, revision);
    }
}

#[test]
fn points_far_from_the_origin_still_meet() {
    let (mut s, [h, _]) = session();
    let (a, b) = (p(2_500_000.25, 6_700_000.5), p(2_500_080.25, 6_700_060.5));
    s.execute("alignspace", &json!({ "handle": h.hex(), "model": [[a.x, a.y], [b.x, b.y]], "paper": [[20, 30], [60, 60]] })).unwrap();
    let v = viewport(&s, h);
    assert!(v.model_to_paper(a).near(p(20.0, 30.0), 1e-6) && v.model_to_paper(b).near(p(60.0, 60.0), 1e-6), "{v:?}");
    assert_eq!(v.twist, 0.0, "both run the same way, so the view isn't turned");
}

#[test]
fn a_small_pan_at_large_model_coordinates_still_aligns_the_points() {
    let (mut s, [h, _]) = session();
    let x = 2.0_f64.powi(53);
    let (a, b) = (p(x, 0.0), p(x + 16_384.0, 0.0));
    let center = viewport(&s, h).center.xy();
    let (pa, pb) = (center + p(1.0 / 1024.0, 0.0), center + p(16.0 + 1.0 / 1024.0, 0.0));
    let pairs = [([a.x, a.y], [pa.x, pa.y]), ([b.x, b.y], [pb.x, pb.y])];
    for count in [1, 2] {
        change(&mut s, h, |v| v.view_height = v.height * 1024.0);
        let (model, paper): (Vec<_>, Vec<_>) = pairs[..count].iter().copied().unzip();
        s.execute("alignspace", &json!({ "handle": h.hex(), "model": model, "paper": paper })).unwrap();
        let v = viewport(&s, h);
        assert!(v.model_to_paper(a).near(pa, 1e-9) && v.model_to_paper(b).near(pb, 1e-9), "{count} pairs: {v:?}");
    }
}

/// A detail at survey coordinates: the rounding of the coordinates themselves, magnified by the
/// scale, is far below what a sheet shows, and is no reason to refuse.
#[test]
fn a_small_detail_at_survey_coordinates_is_aligned() {
    let (mut s, [h, _]) = session();
    let (a, b) = (p(500_000.0, 5_000_000.0), p(500_001.0, 5_000_000.0));
    for (view_height, length) in [(1.0, 60.0), (0.1, 600.0)] {
        for count in [1, 2] {
            change(&mut s, h, |v| (v.height, v.view_height, v.twist) = (60.0, view_height, 0.0));
            let center = viewport(&s, h).center.xy();
            let (pa, pb) = (center + p(-30.0, 20.0), center + p(length - 30.0, 20.0));
            let model = &[[a.x, a.y], [b.x, b.y]][..count];
            let paper = &[[pa.x, pa.y], [pb.x, pb.y]][..count];
            s.execute("alignspace", &json!({ "handle": h.hex(), "model": model, "paper": paper })).unwrap();
            assert!(viewport(&s, h).model_to_paper(a).near(pa, 1e-4), "{view_height} {count}");
        }
    }
}

#[test]
fn a_pan_lost_to_rounding_is_refused_before_changing_the_view() {
    let (mut s, [h, _]) = session();
    let x = 2.0_f64.powi(53);
    change(&mut s, h, |v| {
        v.view_center = p(x, 0.0);
        v.view_height = v.height;
    });
    let (was, revision) = (viewport(&s, h), s.state().unwrap().revision);
    let center = was.center.xy();
    let target = center - p(0.25, 0.0);
    for (model, paper) in [
        // The quarter-unit pan rounds back to the existing model centre.
        (json!([[x, 0]]), json!([[target.x, target.y]])),
        // Even when two points change the scale, the pan they require can be lost.
        (json!([[x, 0], [x + 16_384.0, 0]]), json!([[target.x, target.y], [target.x + 8192.0, target.y]])),
        // The first point lands correctly, but the second loses its offset from the sheet centre.
        (json!([[0, 0], [x, 0]]), json!([[center.x - x, center.y], [target.x, target.y]])),
        // A far sheet offset does not widen what is allowed: the quarter-unit pan is still lost.
        (json!([[x + 4_294_967_296.0, 0]]), json!([[center.x + 4_294_967_296.0 - 0.25, center.y]])),
    ] {
        let err = s.execute("alignspace", &json!({ "handle": h.hex(), "model": model, "paper": paper })).unwrap_err();
        assert!(err.to_string().contains("precision"), "{err}");
        assert_eq!(viewport(&s, h), was);
        assert_eq!(s.state().unwrap().revision, revision);
    }

    starts(&mut s);
    point(&mut s, center.x, center.y);
    point(&mut s, x, 0.0);
    s.input(Input::Enter).unwrap();
    let revision = s.state().unwrap().revision;
    let mark = s.log_mark();
    point(&mut s, target.x, target.y);
    assert!(s.log_since(mark).iter().any(|m| m.contains("precision")), "{:?}", s.log_since(mark));
    assert!(asked(&s).contains("where the first point goes"), "{}", asked(&s));
    assert_eq!(viewport(&s, h), was);
    assert_eq!(s.state().unwrap().revision, revision);

    let retry = center - p(2.0, 0.0);
    point(&mut s, retry.x, retry.y);
    assert!(s.running.is_none());
    assert!(viewport(&s, h).model_to_paper(p(x, 0.0)).near(retry, 1e-9));
}

/// The scale the viewport had says nothing about the one it gets, however small or large it was.
#[test]
fn points_meet_from_any_scale() {
    for was in [6e18, 6e-9] {
        let (mut s, [h, _]) = session();
        change(&mut s, h, |v| v.view_height = was);
        s.execute("alignspace", &json!({ "handle": h.hex(), "model": [[0, 0], [1000, 0]], "paper": [[25, 50], [65, 50]] })).unwrap();
        let v = viewport(&s, h);
        assert!(
            v.model_to_paper(p(0.0, 0.0)).near(p(25.0, 50.0), 1e-9) && v.model_to_paper(p(1000.0, 0.0)).near(p(65.0, 50.0), 1e-9),
            "{was}: {v:?}"
        );
    }
}

/// Locked from elsewhere while the command asks: it says so where it is, and Esc goes back.
#[test]
fn a_viewport_locked_meanwhile_is_not_left() {
    let (mut s, [left, right]) = session();
    s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
    starts(&mut s);
    s.input(Input::Keyword("Viewport".into())).unwrap();
    point(&mut s, 150.0, 50.0);
    point(&mut s, 1200.0, 180.0);
    s.execute("viewport.set", &json!({ "handle": right.hex(), "locked": true })).unwrap();
    let (was, revision) = (viewport(&s, right), s.state().unwrap().revision);
    let locked = format!("Viewport {} is locked", right.hex());
    let inside = |s: &Session| s.state().unwrap().active_viewport().map(|(h, _)| h);
    for input in [Input::Enter, Input::Point(p(1400.0, 180.0))] {
        let mark = s.log_mark();
        s.input(input).unwrap();
        assert!(s.log_since(mark).iter().any(|m| m.starts_with(&locked)), "{:?}", s.log_since(mark));
        assert_eq!(inside(&s), Some(right));
        assert_eq!(viewport(&s, right), was);
        assert_eq!(s.state().unwrap().revision, revision);
    }
    s.cancel();
    assert_eq!(inside(&s), Some(left), "where the command started");
}

#[test]
fn the_prompts_ask_in_the_viewport_and_then_on_the_sheet() {
    let (mut s, [left, right]) = session();
    let (was_left, was) = (viewport(&s, left), viewport(&s, right));
    starts(&mut s);
    assert!(asked(&s).contains("Select viewport"), "{}", asked(&s));
    assert!(s.input(Input::Point(p(105.0, 50.0))).is_err() || asked(&s).contains("Select viewport"), "between the two there is none");
    point(&mut s, 150.0, 50.0);
    assert_eq!(s.space(), Space::Model, "the points in the model are picked inside the viewport");
    point(&mut s, 1200.0, 180.0);
    point(&mut s, 1400.0, 180.0);
    assert_ne!(s.space(), Space::Model, "their places are picked on the sheet");
    point(&mut s, 120.0, 30.0);
    point(&mut s, 160.0, 30.0);
    assert!(s.running.is_none());
    let v = viewport(&s, right);
    assert!(v.model_to_paper(p(1200.0, 180.0)).near(p(120.0, 30.0), 1e-9) && v.model_to_paper(p(1400.0, 180.0)).near(p(160.0, 30.0), 1e-9), "{v:?}");
    assert_eq!(viewport(&s, left), was_left, "the other viewport is left alone");
    assert!(s.state().unwrap().active_viewport().is_none(), "back on the sheet, where the command started");

    s.execute("undo", &json!({})).unwrap();
    assert_eq!(viewport(&s, right), was, "one undo takes it back");
}

#[test]
fn a_command_started_in_a_viewport_ends_in_it() {
    let (mut s, [left, right]) = session();
    s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
    let was = viewport(&s, left);
    let seen = was.model_to_paper(p(120.0, 210.0));
    let active = |s: &Session| s.state().unwrap().active_viewport().map(|(h, _)| h);

    // Enter after one point only pans. `@` starts from where that point is seen now.
    starts(&mut s);
    point(&mut s, 120.0, 210.0);
    s.input(Input::Enter).unwrap();
    s.cmdline("@5,-3").unwrap();
    assert!(s.running.is_none());
    let v = viewport(&s, left);
    assert!(v.model_to_paper(p(120.0, 210.0)).near(seen + p(5.0, -3.0), 1e-9), "{v:?}");
    assert_eq!(v.view_height, was.view_height);
    assert_eq!(active(&s), Some(left));

    // Esc on the sheet changes nothing and goes back in; so does it after choosing the other one.
    starts(&mut s);
    point(&mut s, 120.0, 210.0);
    s.input(Input::Enter).unwrap();
    assert_eq!(active(&s), None);
    s.cancel();
    assert_eq!(active(&s), Some(left));
    starts(&mut s);
    s.cmdline("v").unwrap();
    point(&mut s, 150.0, 50.0);
    assert_eq!(active(&s), Some(right));
    s.cancel();
    assert_eq!(active(&s), Some(left));
    assert_eq!(viewport(&s, left), v);
}

/// The points in the model can be looked for with a zoom and a pan. Leaving without an answer takes
/// those back, in every viewport that was entered.
#[test]
fn leaving_the_command_puts_back_the_views() {
    let (mut s, [left, right]) = session();
    change(&mut s, left, |v| v.twist = 0.4);
    s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
    let was = [viewport(&s, left), viewport(&s, right)];
    let views = |s: &Session| [viewport(s, left), viewport(s, right)];
    let look = |s: &mut Session, h: Handle| {
        let before = viewport(s, h);
        s.cmdline("'zoom").unwrap();
        s.cmdline("3x").unwrap();
        s.execute("pan", &json!({ "from": [0, 0], "to": [40, -25] })).unwrap();
        let v = viewport(s, h);
        assert!(v.view_height < before.view_height && v.view_center != before.view_center, "{v:?}");
    };

    // Esc at the first point in the model, at the second, and on the sheet.
    for points in 0..3 {
        starts(&mut s);
        look(&mut s, left);
        if points > 0 {
            point(&mut s, 120.0, 210.0);
        }
        if points > 1 {
            s.input(Input::Enter).unwrap();
        }
        s.cancel();
        assert!(s.running.is_none());
        assert_eq!(views(&s), was, "{points}");
        assert_eq!(s.state().unwrap().active_viewport().map(|(h, _)| h), Some(left));
    }

    // Both were entered; Esc, and Enter when asked for a viewport.
    for enter in [false, true] {
        starts(&mut s);
        look(&mut s, left);
        s.cmdline("v").unwrap();
        point(&mut s, 150.0, 50.0);
        look(&mut s, right);
        if enter {
            s.cmdline("v").unwrap();
            s.input(Input::Enter).unwrap();
        } else {
            s.cancel();
        }
        assert!(s.running.is_none());
        assert_eq!(views(&s), was, "{enter}");
    }

    // Another tab shown meanwhile: Esc there, and a point there, which ends the command. At the
    // prompt for a viewport, for a point in the model, and for its place.
    for point_there in [false, true] {
        for stage in 0..3 {
            s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
            starts(&mut s);
            look(&mut s, left);
            match stage {
                0 => s.cmdline("v").unwrap(),
                1 => {}
                _ => {
                    point(&mut s, 120.0, 210.0);
                    s.input(Input::Enter).unwrap();
                }
            }
            s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
            if point_there {
                point(&mut s, 3.0, 3.0);
            } else {
                s.cancel();
            }
            assert!(s.running.is_none());
            assert_eq!(s.layout_space(), Space::Model, "the tab chosen since stays");
            assert_eq!(views(&s), was, "{point_there} {stage}");
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        }
    }

    // One locked since keeps the view it was locked with.
    s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
    starts(&mut s);
    look(&mut s, left);
    s.execute("viewport.set", &json!({ "handle": left.hex(), "locked": true })).unwrap();
    let locked = viewport(&s, left);
    s.cancel();
    assert_eq!(viewport(&s, left), locked);
}

#[test]
fn a_locked_viewport_keeps_its_view_and_another_can_be_chosen() {
    let (mut s, [left, right]) = session();
    s.execute("viewport.set", &json!({ "handle": left.hex(), "locked": true })).unwrap();
    let (was, revision) = (viewport(&s, left), s.state().unwrap().revision);
    let locked = format!("Viewport {} is locked", left.hex());
    let e = s.execute("alignspace", &json!({ "handle": left.hex(), "model": [[0, 0]], "paper": [[50, 50]] })).unwrap_err();
    assert!(e.to_string().contains(&locked), "{e}");
    assert_eq!(viewport(&s, left), was);
    assert_eq!(s.state().unwrap().revision, revision);

    s.execute("mspace", &json!({ "handle": left.hex() })).unwrap();
    let revision = s.state().unwrap().revision;
    let mark = s.log_mark();
    starts(&mut s);
    assert!(s.log_since(mark).iter().any(|m| m.starts_with(&locked)), "{:?}", s.log_since(mark));
    assert!(asked(&s).contains("Select viewport"), "{}", asked(&s));
    let mark = s.log_mark();
    s.input(Input::Point(p(50.0, 50.0))).unwrap();
    assert!(s.log_since(mark).iter().any(|m| m.starts_with(&locked)), "{:?}", s.log_since(mark));
    assert!(asked(&s).contains("Select viewport"), "{}", asked(&s));
    assert_eq!(viewport(&s, left), was);
    assert_eq!(s.state().unwrap().revision, revision);
    point(&mut s, 150.0, 50.0);
    assert_eq!(s.state().unwrap().active_viewport().map(|(h, _)| h), Some(right));
}

/// A viewport that is off shows nothing to pick in: it says so, and another one can be chosen.
#[test]
fn a_viewport_turned_off_is_refused_by_name() {
    let (mut s, [left, right]) = session();
    s.execute("mview", &json!({ "option": "off", "handles": [left.hex()] })).unwrap();
    assert!(!viewport(&s, left).on);
    s.execute("select", &json!({ "handles": [left.hex()] })).unwrap();
    let off = format!("Viewport {} is turned off", left.hex());
    let (was, revision) = (viewport(&s, left), s.state().unwrap().revision);

    let mark = s.log_mark();
    starts(&mut s);
    assert!(s.log_since(mark).iter().any(|m| m.starts_with(&off)), "{:?}", s.log_since(mark));
    assert!(asked(&s).contains("Select viewport"), "{}", asked(&s));
    // Picked as a point and as an object.
    for input in [Input::Point(p(50.0, 50.0)), Input::Pick(vec![left])] {
        let mark = s.log_mark();
        s.input(input).unwrap();
        assert!(s.log_since(mark).iter().any(|m| m.starts_with(&off)), "{:?}", s.log_since(mark));
        assert!(asked(&s).contains("Select viewport"), "{}", asked(&s));
    }
    assert_eq!((viewport(&s, left), s.state().unwrap().revision), (was, revision));
    point(&mut s, 150.0, 50.0);
    assert_eq!(s.state().unwrap().active_viewport().map(|(h, _)| h), Some(right));
    s.cancel();

    // With none left that can be entered there is nothing to ask for: the other one is locked,
    // shows the model from below, or is off too.
    let blocks: [fn(&mut Viewport); 3] =
        [|v| v.locked = true, |v| (v.locked, v.from_below) = (false, true), |v| (v.from_below, v.on) = (false, false)];
    for block in blocks {
        change(&mut s, right, block);
        s.execute("select", &json!({ "handles": [left.hex()] })).unwrap();
        let mark = s.log_mark();
        starts(&mut s);
        assert!(s.log_since(mark).iter().any(|m| m.starts_with(&off)), "{:?}", s.log_since(mark));
        assert!(s.running.is_none(), "{:?}", viewport(&s, right));
    }
}

/// Two lines that run the same way, through points whose coordinates are rounded.
#[test]
fn rounded_coordinates_do_not_turn_the_view() {
    let (mut s, [h, _]) = session();
    for (x, y, step) in [(2_500_000.1, 6_700_000.7, 0.3), (512_345.678, 5_123_456.789, 0.01), (-7e7 + 0.1, 3e8 + 0.3, 30.7)] {
        let (a, b) = (p(x, y), p(x + 4.0 * step, y + 3.0 * step));
        s.execute("alignspace", &json!({ "handle": h.hex(), "model": [[a.x, a.y], [b.x, b.y]], "paper": [[20, 30], [60, 60]] })).unwrap();
        let v = viewport(&s, h);
        assert_eq!(v.twist, 0.0, "{a:?} {b:?}");
        assert!(v.model_to_paper(a).near(p(20.0, 30.0), 1e-4) && v.model_to_paper(b).near(p(60.0, 60.0), 1e-4), "{v:?}");
    }
    // A small turn that was meant is kept.
    s.execute("alignspace", &json!({ "handle": h.hex(), "model": [[0, 0], [1000, 0]], "paper": [[20, 50], [60, 50.0001]] })).unwrap();
    assert!(viewport(&s, h).twist > 0.0);
}

/// A turn that is meant is kept when leaving it out would put the points off their places.
#[test]
fn a_meant_turn_is_kept_when_dropping_it_would_miss_the_sheet_points() {
    let (mut s, [h, _]) = session();
    change(&mut s, h, |v| {
        (v.center.x, v.center.y) = (55.0, 50.0);
        v.height = 60.0;
    });
    let params = json!({ "handle": h.hex(), "model": [[1e9, 0], [1e9 + 0.01, 0]], "paper": [[55, 50], [95, 50.001]] });
    s.execute("alignspace", &params).unwrap();
    let v = viewport(&s, h);
    assert!(v.twist > 0.0, "{v:?}");
    assert!(v.model_to_paper(p(1e9 + 0.01, 0.0)).near(p(95.0, 50.001), 1e-4), "{v:?}");
}

#[test]
fn a_turn_too_small_to_read_is_not_reported() {
    let (mut s, [_, right]) = session();
    for (rise, reported) in [(1e-6, false), (-1e-6, false), (1.0, true)] {
        starts(&mut s);
        point(&mut s, 150.0, 50.0);
        point(&mut s, 1200.0, 180.0);
        point(&mut s, 1400.0, 180.0);
        point(&mut s, 120.0, 30.0);
        let mark = s.log_mark();
        point(&mut s, 160.0, 30.0 + rise);
        assert!(s.running.is_none());
        assert_ne!(viewport(&s, right).twist, 0.0, "the turn itself is kept");
        let said = s.log_since(mark).join(" ");
        assert!(said.contains("Viewport scale"), "{said}");
        assert_eq!(said.contains("turned"), reported, "{said}");
    }
}

#[test]
fn points_that_give_no_view_are_refused_and_asked_for_again() {
    let (mut s, both) = session();
    let h = both[0].hex();
    let was = viewport(&s, both[0]);
    let revision = s.state().unwrap().revision;
    for (model, paper) in [
        (json!([]), json!([])),
        (json!([[0, 0]]), json!([[1, 1], [2, 2]])),
        (json!([[0, 0], [1, 1], [2, 2]]), json!([[0, 0], [1, 1], [2, 2]])),
        (json!([[5, 5], [5, 5]]), json!([[1, 1], [2, 2]])),
        (json!([[0, 0], [1, 1]]), json!([[7, 7], [7, 7]])),
        (json!([[-1e308, 0], [1e308, 0]]), json!([[1, 1], [2, 2]])),
        (json!([[0, 0], [1e-9, 0]]), json!([[0, 0], [1e9, 0]])),
        (json!("x"), json!([[1, 1]])),
    ] {
        assert!(s.execute("alignspace", &json!({ "handle": h, "model": model, "paper": paper })).is_err(), "{model} {paper}");
    }
    assert!(s.execute("alignspace", &json!({ "model": [[0, 0]], "paper": [[1, 1]] })).is_err(), "two viewports, and none given");
    assert_eq!((viewport(&s, both[0]), s.state().unwrap().revision), (was, revision));

    starts(&mut s);
    point(&mut s, 50.0, 50.0);
    point(&mut s, 100.0, 200.0);
    assert!(s.input(Input::Point(p(100.0, 200.0))).is_err() || asked(&s).contains("second point"));
    assert!(asked(&s).contains("second point"), "{}", asked(&s));
}

#[test]
fn another_tab_shown_meanwhile_ends_the_command_there() {
    let (mut s, [left, _]) = session();
    let was = viewport(&s, left);
    starts(&mut s);
    point(&mut s, 50.0, 50.0);
    point(&mut s, 100.0, 200.0);
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    let _ = s.input(Input::Point(p(3.0, 3.0)));
    assert!(s.running.is_none());
    assert_eq!(s.layout_space(), Space::Model, "the tab chosen since stays");
    assert_eq!(viewport(&s, left), was);
}
