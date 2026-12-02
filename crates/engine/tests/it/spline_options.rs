//! SPLINE's Knots, start/end Tangency, toLerance and Object options, at the command line and in
//! the JSON form (#408).

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use cadcraft_engine::snap::tracking::{CursorQuery, CursorSnap};
use cadcraft_engine::snap::{SnapHit, mode};
use cadcraft_geom::{KnotParam, Spline, Vec2};
use serde_json::json;

fn last(s: &Session) -> EntityKind {
    s.doc().unwrap().model.iter().last().map(|e| e.kind.clone()).unwrap()
}

fn last_spline(s: &Session) -> Spline {
    let EntityKind::Spline(sp) = last(s) else { panic!("no spline") };
    sp
}

fn logged(s: &Session, text: &str) -> bool {
    s.log.iter().any(|l| l.contains(text))
}

const FIT: &str = "0,0 1,0.2 5,3 6,3.1 9,0";

#[test]
fn a_click_on_the_last_point_adds_no_fit_point() {
    // AutoCAD 2024's SPLINE leaves a click on the point before out (measured with
    // accoreconsole): no repeated fit point, so no kink.
    let mut s = Session::new();
    s.cmdline("spline 0,0 5,0 5,0 10,5").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(last_spline(&s).fit, vec![Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(10.0, 5.0)]);
    // Nor does the preview add one with the cursor on the last point: it shows the curve a
    // click there would leave, not a corner.
    let mut s = Session::new();
    s.cmdline("spline 0,0 5,0 10,5").unwrap();
    let shown: Vec<Vec<Vec2>> = s
        .preview(Vec2::new(10.0, 5.0))
        .into_iter()
        .filter_map(|e| match e.kind {
            EntityKind::Spline(sp) => Some(sp.fit),
            _ => None,
        })
        .collect();
    assert_eq!(shown, vec![vec![Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(10.0, 5.0)]]);
}

/// The cursor at the current prompt, as the window asks for it.
fn hover(s: &mut Session, cursor: Vec2) -> CursorSnap {
    let p = s.current_prompt().unwrap();
    let q = CursorQuery { base: p.base, deferred: p.deferred, corner: p.corner, aperture: 0.5, tol: 0.1, now: 0.0, shift: false };
    s.snap_cursor(cursor, &q)
}

fn snapped(r: &CursorSnap) -> Option<(u32, Vec2)> {
    r.snap.map(|h: SnapHit| (h.mode, h.point))
}

#[test]
fn endpoint_snaps_to_the_start_of_the_spline_being_drawn() {
    // As it does to the first vertex of a polyline being drawn (#3407): the spline is no object
    // until the command ends.
    let near_start = Vec2::new(0.1, 0.1);
    for entry in ["pline", "spline", "spline m cv", "spline.cv"] {
        let mut s = Session::new();
        s.settings.osmode = mode::END;
        s.cmdline(&format!("{entry} 0,0 100,0 100,100")).unwrap();
        let r = hover(&mut s, near_start);
        assert_eq!((snapped(&r), r.point), (Some((mode::END, Vec2::ZERO)), Vec2::ZERO), "{entry}");
        assert_eq!(snapped(&hover(&mut s, Vec2::new(1.0, 1.0))), None, "{entry}: too far");
        // Only with Endpoint running, and not while F3 has object snaps off.
        for osmode in [mode::MID | mode::NEA, mode::END | mode::OFF, 0] {
            s.settings.osmode = osmode;
            assert_ne!(snapped(&hover(&mut s, near_start)), Some((mode::END, Vec2::ZERO)), "{entry}: OSMODE {osmode}");
        }
    }
    // The start is the rubber-band base while it is the only point.
    for entry in ["spline 0,0", "spline m cv 0,0"] {
        let mut s = Session::new();
        s.settings.osmode = mode::END;
        s.cmdline(entry).unwrap();
        assert_eq!(snapped(&hover(&mut s, near_start)), None, "{entry}");
    }
}

#[test]
fn the_start_of_the_spline_being_drawn_ranks_with_the_drawings_snaps() {
    let mut s = Session::new();
    s.settings.osmode = mode::END | mode::NEA;
    s.execute("line", &json!({ "points": [[0.4, 0.0], [0.4, -50.0]] })).unwrap();
    s.cmdline("spline 0,0 100,0 100,100").unwrap();
    // The nearer endpoint wins, and an endpoint wins over Nearest.
    assert_eq!(snapped(&hover(&mut s, Vec2::new(0.39, 0.0))), Some((mode::END, Vec2::new(0.4, 0.0))));
    assert_eq!(snapped(&hover(&mut s, Vec2::new(0.05, 0.0))), Some((mode::END, Vec2::ZERO)));
    s.execute("line", &json!({ "points": [[-50.0, 0.3], [50.0, 0.3]] })).unwrap();
    assert_eq!(snapped(&hover(&mut s, Vec2::new(0.0, 0.2))), Some((mode::END, Vec2::ZERO)));
}

#[test]
fn a_typed_endpoint_override_finds_the_start_of_the_spline_being_drawn() {
    for entry in ["spline", "spline m cv"] {
        let mut s = Session::new();
        s.settings.osmode = 0;
        s.cmdline(&format!("{entry} 0,0 100,0 100,100 end 0.01,0.01")).unwrap();
        s.cmdline("").unwrap();
        let sp = last_spline(&s);
        let pts = if sp.fit.is_empty() { &sp.control } else { &sp.fit };
        assert_eq!((pts.len(), pts.first(), pts.last()), (4, Some(&Vec2::ZERO), Some(&Vec2::ZERO)), "{entry}");
    }
    // Under another point modifier too.
    let mut s = Session::new();
    s.cmdline("spline 0,0 100,0 100,100 m2p end 0.01,0.01 -100,0").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(last_spline(&s).fit.last(), Some(&Vec2::new(-50.0, 0.0)));
    // Not at a question of the command's own, and nothing is left behind.
    let mut s = Session::new();
    s.settings.osmode = mode::END;
    s.cmdline("spline 0,0 100,0 100,100 t").unwrap();
    assert_eq!(snapped(&hover(&mut s, Vec2::new(0.01, 0.01))), None);
    s.cancel();
    assert!(s.doc().unwrap().model.iter().next().is_none());
}

#[test]
fn knots_option_sets_the_parametrisation_and_is_remembered() {
    let mut s = Session::new();
    s.cmdline(&format!("spline k u {FIT}")).unwrap();
    s.cmdline("").unwrap();
    let sp = last_spline(&s);
    assert_eq!(sp.fit_opts.knots, KnotParam::Uniform);
    assert_eq!(sp.fit.len(), 5);
    assert_eq!(sp.infer_knot_param(), KnotParam::Uniform);
    // The next SPLINE starts with it, and says so.
    s.cmdline(&format!("spline {FIT}")).unwrap();
    s.cmdline("").unwrap();
    assert!(logged(&s, "Knots=Uniform"));
    assert_eq!(last_spline(&s).fit_opts.knots, KnotParam::Uniform);
    // Square root, then Enter at the Knots prompt keeps the current choice.
    s.cmdline("spline k s k").unwrap();
    s.cmdline("").unwrap();
    s.cmdline(FIT).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(last_spline(&s).fit_opts.knots, KnotParam::SqrtChord);
    // A closed spline keeps it too.
    s.cmdline("spline k c 0,0 4,0 4,3 0,3 c").unwrap();
    let sp = last_spline(&s);
    assert!(sp.closed && sp.is_periodic() && sp.fit_opts.knots == KnotParam::Chord);
    // Not a parametrisation: reported, the question stays.
    s.cmdline("spline k xyz").unwrap();
    assert!(logged(&s, "Invalid option keyword."));
    assert!(s.running.is_some());
    s.cmdline("u 0,0 5,5 10,0").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(last_spline(&s).fit_opts.knots, KnotParam::Uniform);
}

#[test]
fn tangency_options_fix_the_end_directions() {
    let mut s = Session::new();
    // Start tangent straight up, end tangent straight down; the end tangent finishes the spline.
    s.cmdline("spline 0,0 t 0,5 10,0 t 10,-5").unwrap();
    assert!(s.running.is_none(), "the end tangent ends the command");
    let sp = last_spline(&s);
    assert_eq!(sp.fit, [Vec2::ZERO, Vec2::new(10.0, 0.0)]);
    assert_eq!(sp.fit_opts.start_tangent, Some(Vec2::Y));
    assert_eq!(sp.fit_opts.end_tangent, Some(Vec2::new(0.0, -1.0)));
    let (lo, hi) = sp.domain();
    let h = 1e-7;
    assert!((sp.eval(lo + h) - sp.eval(lo)).normalized().near(Vec2::Y, 1e-4));
    assert!((sp.eval(hi) - sp.eval(hi - h)).normalized().near(Vec2::new(0.0, -1.0), 1e-4));
    assert!(sp.eval((lo + hi) / 2.0).y > 1.0, "the curve bows up between the tangents");

    // A typed angle works as a direction; Enter at the end tangent leaves that end free.
    s.cmdline("spline 0,0 t 90 5,5 10,0 t").unwrap();
    s.cmdline("").unwrap();
    let sp = last_spline(&s);
    assert!(sp.fit_opts.start_tangent.is_some_and(|t| t.near(Vec2::Y, 1e-9)));
    assert_eq!(sp.fit_opts.end_tangent, None);
    assert_eq!(sp.fit.len(), 3);

    // The tangent point may not be the fit point itself.
    s.cmdline("spline 0,0 t 0,0").unwrap();
    assert!(logged(&s, "The tangent point must differ from the fit point."));
    s.cmdline("*cancel*").ok();
}

#[test]
fn tolerance_option_approximates_the_fit_points() {
    let mut s = Session::new();
    let pts: Vec<String> = (0..30)
        .map(|i| {
            let t = i as f64 / 29.0;
            format!("{:.4},{:.4}", t * 10.0, (t * 3.0).sin() * 2.0 + if i % 2 == 0 { 0.01 } else { -0.01 })
        })
        .collect();
    s.cmdline(&format!("spline {} l 0.1 {}", pts[0], pts[1..].join(" "))).unwrap();
    s.cmdline("").unwrap();
    let sp = last_spline(&s);
    assert_eq!(sp.fit_opts.tolerance, 0.1);
    assert_eq!(sp.fit.len(), 30, "the fit points are kept");
    assert!(sp.control.len() < 30, "fewer control points than an interpolation: {}", sp.control.len());
    let poly = sp.tessellate(1e-4);
    for f in &sp.fit {
        let d = poly.iter().map(|p| p.dist(*f)).fold(f64::INFINITY, f64::min);
        assert!(d <= 0.1 + 1e-3, "fit point {f:?} is {d} away");
    }
    // A negative tolerance is refused and asked again.
    s.cmdline("spline 0,0 l -1").unwrap();
    assert!(logged(&s, "Requires a non-negative number."));
    s.cmdline("0 5,5 10,0").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(last_spline(&s).fit_opts.tolerance, 0.0);
}

#[test]
fn object_option_converts_polylines() {
    let mut s = Session::new();
    // A spline-fit polyline: PEDIT Spline leaves straight segments along the curve.
    let h = s.execute("pline", &json!({"vertices": [[0, 0], [10, 10], [20, 0], [30, 10]]})).unwrap()["handle"].as_str().unwrap().to_string();
    s.execute("pedit", &json!({"handle": h, "option": "spline"})).unwrap();
    let EntityKind::LwPolyline(pl) = last(&s) else { panic!("no polyline") };
    let n = pl.vertices.len();
    s.cmdline("spline o").unwrap();
    s.set_selection(Vec::new());
    s.cmdline(&format!("{},{}", pl.vertices[1].p.x, pl.vertices[1].p.y)).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(logged(&s, "1 object(s) converted to splines"));
    let doc = s.doc().unwrap();
    assert_eq!(doc.model.iter().count(), 1, "converted in place");
    let EntityKind::Spline(sp) = last(&s) else { panic!("not converted") };
    assert_eq!(sp.fit.len(), n);
    // Chord-length knots run over the length of the fit points, not 0..1.
    let (lo, hi) = sp.domain();
    assert!(sp.eval(lo).near(Vec2::ZERO, 1e-9) && sp.eval(hi).near(Vec2::new(30.0, 10.0), 1e-9));

    // JSON form: a closed polyline becomes a closed spline; arcs are refused.
    let sq = s.execute("pline", &json!({"vertices": [[0, 20], [10, 20], [10, 30], [0, 30]], "closed": true})).unwrap()["handle"].clone();
    let r = s.execute("spline", &json!({"object": sq})).unwrap();
    assert_eq!(r["handles"][0], sq);
    let EntityKind::Spline(sp) = last(&s) else { panic!("not converted") };
    assert!(sp.closed && sp.is_periodic() && sp.fit.len() == 4);
    let arc = s.execute("pline", &json!({"vertices": [{"p": [0, 50], "bulge": 1.0}, [10, 50]]})).unwrap()["handle"].clone();
    let e = s.execute("spline", &json!({"object": arc})).unwrap_err().to_string();
    assert!(e.contains("arc segments"), "{e}");
    let line = s.execute("line", &json!({"points": [[0, 60], [5, 60]]})).unwrap()["handles"][0].clone();
    assert!(s.execute("spline", &json!({"object": line})).is_err());
}

#[test]
fn json_form_takes_the_fit_options() {
    let mut s = Session::new();
    let fit = json!([[0, 0], [1, 0.2], [5, 3], [6, 3.1], [9, 0]]);
    s.execute("spline", &json!({"fit": fit, "knots": "sqrt", "startTangent": [0, 2], "endTangent": [1, 0]})).unwrap();
    let sp = last_spline(&s);
    assert_eq!(sp.fit_opts.knots, KnotParam::SqrtChord);
    assert_eq!(sp.fit_opts.start_tangent, Some(Vec2::Y));
    assert_eq!(sp.control.len(), 7, "five fit points and two tangents");
    s.execute("spline", &json!({"fit": fit, "closed": true, "knots": "uniform"})).unwrap();
    assert!(last_spline(&s).is_periodic());
    for bad in [json!({"fit": fit, "knots": "zigzag"}), json!({"fit": fit, "tolerance": -1}), json!({"fit": fit, "startTangent": [0, 0]})] {
        assert!(s.execute("spline", &bad).is_err(), "{bad}");
    }
    // Editing a fit point keeps the options (grips and SPLINEDIT refit the same way).
    let h = s.execute("spline", &json!({"fit": fit, "knots": "uniform", "startTangent": [0, 1]})).unwrap()["handle"].clone();
    s.execute("splinedit", &json!({"handle": h, "option": "move", "index": 2, "to": [5, 4]})).unwrap();
    let sp = last_spline(&s);
    assert_eq!(sp.fit_opts.knots, KnotParam::Uniform);
    assert_eq!(sp.fit_opts.start_tangent, Some(Vec2::Y));
    // Reversing swaps and turns the tangents.
    s.execute("splinedit", &json!({"handle": h, "option": "reverse"})).unwrap();
    let sp = last_spline(&s);
    assert_eq!(sp.fit_opts.start_tangent, None);
    assert_eq!(sp.fit_opts.end_tangent, Some(-Vec2::Y));
}

#[test]
fn reverse_keeps_a_closed_spline_seam() {
    // As AutoCAD 2024's REVERSE (accoreconsole, `entget`): the curve and its fit points still start
    // at (0,0), the other fit points turn round, and so does the tangent where it closes; a
    // fit-point grip or SPLINEDIT edit then rebuilds the same reversed curve.
    let mut s = Session::new();
    s.cmdline("spline 0,0 4,0 6,3 1,4 c").unwrap();
    let before = last_spline(&s);
    let h = s.doc().unwrap().model.iter().last().map(|e| e.handle.hex()).unwrap();
    s.execute("reverse", &json!({ "handle": h })).unwrap();
    let sp = last_spline(&s);
    let fit = [Vec2::ZERO, Vec2::new(1.0, 4.0), Vec2::new(6.0, 3.0), Vec2::new(4.0, 0.0)];
    assert_eq!(sp.fit, fit);
    assert_eq!(sp.fit_opts.start_tangent, before.fit_opts.start_tangent.map(|t| -t));
    let (lo, hi) = sp.domain();
    assert!(sp.eval(lo).near(Vec2::ZERO, 1e-12) && sp.eval(hi).near(Vec2::ZERO, 1e-12));
    s.execute("splinedit", &json!({ "handle": h, "option": "move", "index": 2, "to": [6, 3] })).unwrap();
    let again = last_spline(&s);
    assert!(again.control.iter().zip(&sp.control).all(|(a, b)| a.near(*b, 1e-9)), "{:?} vs {:?}", again.control, sp.control);
}

#[test]
fn cv_method_keeps_cv_on_enter_and_can_switch_back_to_fit() {
    for entry in ["spline.cv", "spline m cv"] {
        let mut s = Session::new();
        s.cmdline(&format!("{entry} d 2 m")).unwrap();
        s.cmdline("").unwrap();
        s.cmdline("m fit 0,0 1,2 3,1").unwrap();
        s.cmdline("").unwrap();
        assert_eq!(last_spline(&s).fit.len(), 3, "{entry}");

        s.cmdline(&format!("{entry} d 2 m")).unwrap();
        s.cmdline("").unwrap();
        s.cmdline("0,0 1,2 3,1 4,0").unwrap();
        s.cmdline("").unwrap();
        let cv = last_spline(&s);
        assert!(cv.fit.is_empty() && cv.degree == 2, "{entry}");
    }
}

#[test]
fn cv_object_converts_the_picked_polyline() {
    for entry in ["spline.cv", "spline m cv"] {
        let mut s = Session::new();
        s.execute("pline", &json!({"vertices":[[0,0],[1,2],[3,1]]})).unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.cmdline(&format!("{entry} o")).unwrap();
        assert!(s.current_prompt().unwrap().picks_objects(), "{entry}");
        s.input(cadcraft_engine::Input::Pick(vec![h])).unwrap();
        s.cmdline("").unwrap();
        assert!(s.running.is_none() && s.doc().unwrap().model.len() == 1);
        assert_eq!(last_spline(&s).fit.len(), 3);
    }
}
