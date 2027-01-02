//! PEDIT Edit vertex Break / Straighten / Tangent / Regen and the SPLINEDIT Fit data and Edit
//! vertex options, at the command line and in the JSON form (#554).

use cadcraft_doc::{ConstraintKind, EntityKind, Handle, LwPolyline};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::{Spline, Vec2};
use serde_json::{Value, json};

fn h(v: &Value) -> String {
    v["handle"].as_str().or_else(|| v["handles"][0].as_str()).unwrap().to_string()
}

fn kind(s: &Session, hex: &str) -> EntityKind {
    let h = cadcraft_doc::Handle::parse_hex(hex).unwrap();
    s.doc().unwrap().entity(h).unwrap().kind.clone()
}

fn polys(s: &Session) -> Vec<LwPolyline> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::LwPolyline(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

fn spline(s: &Session, hex: &str) -> Spline {
    let EntityKind::Spline(sp) = kind(s, hex) else { panic!("not a spline") };
    sp
}

fn pts(p: &LwPolyline) -> Vec<(f64, f64)> {
    p.vertices.iter().map(|v| (v.p.x, v.p.y)).collect()
}

fn pline(s: &mut Session, points: Value, closed: bool) -> String {
    h(&s.execute("pline", &json!({ "points": points, "closed": closed })).unwrap())
}

/// Start direction of the segment that leaves vertex `v`.
fn leaving(p: &LwPolyline, at: Vec2) -> Vec2 {
    let i = p.vertices.iter().position(|v| v.p.near(at, 1e-9)).unwrap();
    let (a, b) = (p.vertices[i], p.vertices[(i + 1) % p.vertices.len()]);
    let chord = (b.p - a.p).normalized();
    let turn = -2.0 * a.bulge.atan();
    Vec2::new(chord.x * turn.cos() - chord.y * turn.sin(), chord.x * turn.sin() + chord.y * turn.cos())
}

fn has_corner(sp: &Spline) -> bool {
    let (lo, hi) = sp.domain();
    sp.knots.iter().any(|k| *k > lo && *k < hi && sp.knots.iter().filter(|x| (*x - k).abs() < 1e-12).count() >= sp.degree)
}

// ---------------- PEDIT ----------------

#[test]
fn edit_vertex_break_splits_an_open_polyline_and_undo_joins_it() {
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), false);
    s.cmdline("pedit 5,0 e n b n g").unwrap();
    let mut ps = polys(&s);
    ps.sort_by(|a, b| a.vertices.len().cmp(&b.vertices.len()).then(a.vertices[0].p.x.total_cmp(&b.vertices[0].p.x)));
    assert_eq!(ps.len(), 2, "{}", s.prompt_text());
    assert_eq!(pts(&ps[0]), vec![(0.0, 0.0), (10.0, 0.0)]);
    assert_eq!(pts(&ps[1]), vec![(10.0, 10.0), (0.0, 10.0)]);
    assert!(s.prompt_text().contains("vertex editing option"), "back at the vertex menu: {}", s.prompt_text());
    s.cmdline("x u").unwrap();
    let ps = polys(&s);
    assert_eq!(ps.len(), 1, "undo erases the split-off piece");
    assert_eq!(ps[0].vertices.len(), 4);
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn break_json_opens_a_closed_polyline_and_refuses_the_ends() {
    let mut s = Session::new();
    let r = pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), true);
    let out = s.execute("pedit", &json!({ "handle": r, "option": "vertex", "action": "break", "index": 1, "index2": 2 })).unwrap();
    assert_eq!(out["handles"].as_array().unwrap().len(), 1);
    let EntityKind::LwPolyline(p) = kind(&s, &r) else { panic!() };
    assert!(!p.closed);
    assert_eq!(pts(&p), vec![(10.0, 10.0), (0.0, 10.0), (0.0, 0.0), (10.0, 0.0)], "the segment 1-2 is gone");

    let o = pline(&mut s, json!([[0, 0], [10, 0], [20, 0]]), false);
    // The same vertex in the middle splits there.
    let out = s.execute("pedit", &json!({ "handle": o, "option": "vertex", "action": "break", "index": 1 })).unwrap();
    assert_eq!(out["handles"].as_array().unwrap().len(), 2);
    let o2 = pline(&mut s, json!([[0, 0], [10, 0], [20, 0]]), false);
    for (i, j) in [(0, 0), (2, 2), (0, 2)] {
        assert!(s.execute("pedit", &json!({ "handle": o2, "option": "vertex", "action": "break", "index": i, "index2": j })).is_err(), "{i} {j}");
    }
    assert!(s.execute("pedit", &json!({ "handle": o2, "option": "vertex", "action": "break", "index": 0, "index2": 99 })).is_err());
    let EntityKind::LwPolyline(p) = kind(&s, &o2) else { panic!() };
    assert_eq!(p.vertices.len(), 3, "a refused break changes nothing");
}

#[test]
fn edit_vertex_straighten_removes_the_vertices_between_the_markers() {
    let mut s = Session::new();
    let p = pline(&mut s, json!([[0, 0], [5, 3], [10, 0], [15, 3], [20, 0]]), false);
    s.cmdline("pedit 2.5,1.5 e s n n g x").unwrap();
    s.cmdline("").unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert_eq!(pts(&pl), vec![(0.0, 0.0), (10.0, 0.0), (15.0, 3.0), (20.0, 0.0)]);
    // JSON, and the same vertex twice straightens the following arc.
    s.execute("pedit", &json!({ "handle": p, "option": "fit" })).unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert!(pl.vertices[0].bulge != 0.0);
    s.execute("pedit", &json!({ "handle": p, "option": "vertex", "action": "straighten", "index": 0 })).unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert_eq!(pl.vertices[0].bulge, 0.0);
    let n = pl.vertices.len();
    s.execute("pedit", &json!({ "handle": p, "option": "vertex", "action": "straighten", "index": 3, "index2": 0 })).unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert_eq!(pl.vertices.len(), n - 2, "vertices 1 and 2 are gone");
    assert_eq!(pl.vertices[0].bulge, 0.0);
}

#[test]
fn edit_vertex_tangent_steers_fit() {
    let mut s = Session::new();
    let p = pline(&mut s, json!([[0, 0], [5, 5], [10, 0]]), false);
    s.cmdline("pedit 2,2 e n t 90 x f").unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert!(leaving(&pl, Vec2::new(5.0, 5.0)).near(Vec2::Y, 1e-6), "{:?}", leaving(&pl, Vec2::new(5.0, 5.0)));
    // A point gives the direction from the vertex; Regen changes nothing.
    s.cmdline("d e n t 10,5 r x f").unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &p) else { panic!() };
    assert!(leaving(&pl, Vec2::new(5.0, 5.0)).near(Vec2::X, 1e-6));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());

    // JSON: tangents with the fit option.
    let q = pline(&mut s, json!([[0, 0], [5, 5], [10, 0]]), false);
    s.execute("pedit", &json!({ "handle": q, "option": "fit", "tangents": [{ "index": 1, "angle": 90 }] })).unwrap();
    let EntityKind::LwPolyline(pl) = kind(&s, &q) else { panic!() };
    assert!(leaving(&pl, Vec2::new(5.0, 5.0)).near(Vec2::Y, 1e-6));
    s.execute("pedit", &json!({ "handle": q, "option": "vertex", "action": "regen", "index": 0 })).unwrap();
    for bad in [json!([{ "index": 9, "angle": 0 }]), json!([{ "index": 0 }]), json!([{ "index": 0, "direction": [0, 0] }]), json!("x")] {
        assert!(s.execute("pedit", &json!({ "handle": q, "option": "fit", "tangents": bad })).is_err(), "{bad}");
    }
}

// ---------------- SPLINEDIT ----------------

fn fit_spline(s: &mut Session) -> String {
    h(&s.execute("spline", &json!({ "fit": [[0, 0], [2, 2], [4, 0], [6, 2]] })).unwrap())
}

#[test]
fn close_gives_a_closed_fit_its_own_tangent() {
    // SPLINEDIT Close refits the fit points closed: the open ends' tangents don't carry over, the
    // closed curve takes its own where it closes, as SPLINE ... Close builds it.
    let mut s = Session::new();
    let fit = json!([[0, 0], [4, 0], [6, 3], [1, 4]]);
    let sp = h(&s.execute("spline", &json!({ "fit": fit, "startTangent": [0, 1] })).unwrap());
    s.execute("splinedit", &json!({ "handle": sp, "option": "close" })).unwrap();
    let closed = spline(&s, &sp);
    let own = h(&s.execute("spline", &json!({ "fit": fit, "closed": true })).unwrap());
    assert_eq!(closed, spline(&s, &own));
}

#[test]
fn fit_data_options_at_the_command_line() {
    let mut s = Session::new();
    let sp = fit_spline(&mut s);
    s.cmdline("splinedit 0,0 f a 2,2 3,1").unwrap();
    assert_eq!(spline(&s, &sp).fit[2], Vec2::new(3.0, 1.0), "added after the picked fit point");
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("d 3,1").unwrap();
    assert_eq!(spline(&s, &sp).fit.len(), 4);
    s.cmdline("").unwrap();
    s.cmdline("m n 2,3 x").unwrap();
    assert_eq!(spline(&s, &sp).fit[1], Vec2::new(2.0, 3.0));
    s.cmdline("l 0.5").unwrap();
    assert_eq!(spline(&s, &sp).fit_opts.tolerance, 0.5);
    s.cmdline("t 0,5 s").unwrap();
    let o = spline(&s, &sp).fit_opts;
    assert!(o.start_tangent.is_some_and(|t| t.near(Vec2::Y, 1e-9)) && o.end_tangent.is_none());
    s.cmdline("l 0").unwrap();
    s.cmdline("k 5,1").unwrap();
    let k = spline(&s, &sp);
    assert_eq!(k.fit.len(), 6, "a kink is a repeated fit point");
    assert!(has_corner(&k));
    s.cmdline("").unwrap();
    s.cmdline("c").unwrap();
    assert!(spline(&s, &sp).closed);
    s.cmdline("o x u").unwrap();
    assert!(spline(&s, &sp).closed, "Undo takes back the last edit");
    s.cmdline("x").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn fit_data_json_options() {
    let mut s = Session::new();
    let sp = fit_spline(&mut s);
    let run = |s: &mut Session, p: Value| {
        let mut p = p;
        p["handle"] = json!(sp);
        s.execute("splinedit", &p)
    };
    run(&mut s, json!({ "option": "fitadd", "index": 0, "to": [1, 1] })).unwrap();
    assert_eq!(spline(&s, &sp).fit[1], Vec2::new(1.0, 1.0));
    run(&mut s, json!({ "option": "fitadd", "index": 0, "to": [-1, 0], "before": true })).unwrap();
    assert_eq!(spline(&s, &sp).fit[0], Vec2::new(-1.0, 0.0));
    run(&mut s, json!({ "option": "fitdelete", "index": 0 })).unwrap();
    run(&mut s, json!({ "option": "fitmove", "index": 1, "to": [1, 2] })).unwrap();
    assert_eq!(spline(&s, &sp).fit.len(), 5);
    run(&mut s, json!({ "option": "tangents", "start": [1, 0], "end": [0, -3] })).unwrap();
    assert_eq!(spline(&s, &sp).fit_opts.end_tangent, Some(-Vec2::Y));
    run(&mut s, json!({ "option": "tangents", "start": null })).unwrap();
    assert!(spline(&s, &sp).fit_opts.start_tangent.is_none());
    run(&mut s, json!({ "option": "kink", "at": [2, 2] })).unwrap();
    assert!(has_corner(&spline(&s, &sp)), "a kink at an existing fit point");
    run(&mut s, json!({ "option": "fitdelete", "index": 3 })).unwrap();
    assert!(!has_corner(&spline(&s, &sp)), "deleting the kink point removes both copies");
    run(&mut s, json!({ "option": "tolerance", "tolerance": 0.2 })).unwrap();
    for bad in [
        json!({ "option": "fitadd", "index": 99, "to": [0, 0] }),
        json!({ "option": "fitdelete", "index": 99 }),
        json!({ "option": "tolerance", "tolerance": -1 }),
        json!({ "option": "tangents", "start": [0, 0] }),
        json!({ "option": "kink" }),
        json!({ "option": "weight", "index": 0, "weight": 0 }),
        json!({ "option": "weight", "index": 0, "weight": -2 }),
        json!({ "option": "vertexmove", "index": 999, "to": [0, 0] }),
    ] {
        assert!(run(&mut s, bad.clone()).is_err(), "{bad}");
    }
    // Two fit points left: no fewer.
    let two = h(&s.execute("spline", &json!({ "fit": [[0, 0], [5, 5]] })).unwrap());
    assert!(s.execute("splinedit", &json!({ "handle": two, "option": "fitdelete", "index": 0 })).is_err());
    // Without fit data, and closed splines have no end tangents.
    let cv = h(&s.execute("spline", &json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3]] })).unwrap());
    assert!(s.execute("splinedit", &json!({ "handle": cv, "option": "fitadd", "index": 0, "to": [1, 1] })).is_err());
    run(&mut s, json!({ "option": "close" })).unwrap();
    assert!(run(&mut s, json!({ "option": "tangents", "start": [1, 0] })).is_err());
}

#[test]
fn closed_splines_honour_the_fit_tolerance() {
    let mut s = Session::new();
    let fit: Vec<[f64; 2]> = (0..24)
        .map(|i| {
            let a = i as f64 / 24.0 * std::f64::consts::TAU;
            let r = 5.0 + if i % 2 == 0 { 0.02 } else { -0.02 };
            [a.cos() * r, a.sin() * r]
        })
        .collect();
    let sp = h(&s.execute("spline", &json!({ "fit": fit, "closed": true })).unwrap());
    let exact = spline(&s, &sp);
    assert!(exact.closed && exact.is_periodic());
    s.execute("splinedit", &json!({ "handle": sp, "option": "tolerance", "tolerance": 0.1 })).unwrap();
    let t = spline(&s, &sp);
    assert!(t.is_periodic() && t.control.len() < exact.control.len(), "{} vs {}", t.control.len(), exact.control.len());
    assert_eq!(t.fit_opts.tolerance, 0.1);
    assert_eq!(t.fit.len(), 24);
}

#[test]
fn edit_vertex_move_weight_and_delete() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] })).unwrap());
    s.cmdline("splinedit 0,0 e m n 2,4 x").unwrap();
    assert_eq!(spline(&s, &sp).control[1], Vec2::new(2.0, 4.0));
    s.cmdline("w n n 2").unwrap();
    assert_eq!(spline(&s, &sp).weights[2], 2.0);
    assert!(s.prompt_text().contains("current = 2.0000"), "{}", s.prompt_text());
    s.cmdline("x d 8,0").unwrap();
    assert_eq!(spline(&s, &sp).control.len(), 4);
    assert!(spline(&s, &sp).is_valid());
    // Degree 3 needs four control points.
    s.cmdline("0,0").unwrap();
    assert!(s.log.iter().any(|l| l.contains("at least 4 control points")), "{:?}", s.log.last());
    assert_eq!(spline(&s, &sp).control.len(), 4);
    s.cmdline("").unwrap();
    s.cmdline("x p 2").unwrap();
    assert!(s.running.is_none());
    let EntityKind::LwPolyline(p) = kind(&s, &sp) else { panic!("converted") };
    assert_eq!(p.vertices.len(), 2 * 4 + 1, "precision 2 over four control points");
}

#[test]
fn control_edits_drop_fit_data_and_keep_closed_splines_closed() {
    let mut s = Session::new();
    let sp = fit_spline(&mut s);
    s.execute("splinedit", &json!({ "handle": sp, "option": "vertexmove", "index": 1, "to": [1, 5] })).unwrap();
    let x = spline(&s, &sp);
    assert!(x.fit.is_empty() && x.control[1] == Vec2::new(1.0, 5.0));

    // Control points that wrap round (uniform knots): the first `degree` repeat at the end.
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4], [-2, 2]], "closed": true, "knots": "uniform" })).unwrap());
    let before = spline(&s, &c);
    assert!(before.wraps() && before.is_periodic());
    let u = before.control.len() - before.degree;
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexmove", "index": 0, "to": [-1, -1] })).unwrap();
    let x = spline(&s, &c);
    assert_eq!(x.control[0], x.control[u], "the periodic repeat moves too");
    s.execute("splinedit", &json!({ "handle": c, "option": "weight", "index": 1, "weight": 3 })).unwrap();
    let x = spline(&s, &c);
    assert_eq!((x.weights[1], x.weights[1 + u]), (3.0, 3.0));
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexdelete", "index": 2 })).unwrap();
    let x = spline(&s, &c);
    assert!(x.is_valid() && x.is_periodic() && x.control.len() == before.control.len() - 1 && x.weights.len() == x.control.len());
    let (lo, hi) = x.domain();
    assert!(x.eval(lo).near(x.eval(hi), 1e-9), "still closed");
    assert!(s.execute("splinedit", &json!({ "handle": c, "option": "vertexdelete", "index": 99 })).is_err());

    // Clamped (chord-length knots, as AutoCAD 2024 builds a closed fit spline): only the first
    // control point repeats, at the end. Moving it leaves a corner where the curve closes.
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4], [-2, 2]], "closed": true })).unwrap());
    let before = spline(&s, &c);
    assert!(before.is_periodic() && !before.wraps());
    let last = before.control.len() - 1;
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexmove", "index": 0, "to": [-1, -1] })).unwrap();
    let x = spline(&s, &c);
    assert_eq!((x.control[0], x.control[last]), (Vec2::new(-1.0, -1.0), Vec2::new(-1.0, -1.0)), "both ends move");
    assert!(x.closed && !x.is_periodic(), "a corner where it closes");
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexdelete", "index": 2 })).unwrap();
    let x = spline(&s, &c);
    assert!(x.is_valid() && x.closed && x.control.len() == before.control.len() - 1);
    let (lo, hi) = x.domain();
    assert!(x.eval(lo).near(x.eval(hi), 1e-9), "still closed");
    assert!(s.execute("splinedit", &json!({ "handle": c, "option": "vertexdelete", "index": 0 })).is_err(), "the start point stays");
}

/// Largest distance from samples of `a` to the curve `b` (a shape comparison).
fn shape_gap(a: &Spline, b: &Spline) -> f64 {
    let (lo, hi) = a.domain();
    let (blo, bhi) = b.domain();
    let bs: Vec<Vec2> = (0..=2000).map(|i| b.eval(blo + (bhi - blo) * i as f64 / 2000.0)).collect();
    (0..=100)
        .map(|i| a.eval(lo + (hi - lo) * i as f64 / 100.0))
        .map(|p| bs.iter().map(|q| q.dist(p)).fold(f64::INFINITY, f64::min))
        .fold(0.0, f64::max)
}

#[test]
fn join_adds_connected_curves_and_undo_brings_them_back() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "fit": [[0, 0], [2, 2], [4, 0]] })).unwrap());
    s.execute("line", &json!({ "points": [[4, 0], [8, 0]] })).unwrap();
    s.cmdline("splinedit 0,0 j 6,0").unwrap();
    s.cmdline("").unwrap();
    let j = spline(&s, &sp);
    let (lo, hi) = j.domain();
    assert!(j.eval(lo).near(Vec2::ZERO, 1e-9) && j.eval(hi).near(Vec2::new(8.0, 0.0), 1e-9));
    assert_eq!(s.doc().unwrap().model.len(), 1, "the line is joined in");
    s.cmdline("u").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 2, "undo brings the line back");
    assert!(spline(&s, &sp).eval(spline(&s, &sp).domain().1).near(Vec2::new(4.0, 0.0), 1e-9));
    s.cmdline("x").unwrap();
    assert!(s.running.is_none());

    // JSON; closed splines and unconnected objects are refused.
    let l = h(&s.execute("line", &json!({ "points": [[0, 0], [-3, 0]] })).unwrap());
    let r = s.execute("splinedit", &json!({ "handle": sp, "option": "join", "handles2": [l] })).unwrap();
    assert_eq!(r["joined"], 1);
    let far = h(&s.execute("line", &json!({ "points": [[50, 50], [60, 60]] })).unwrap());
    assert!(s.execute("splinedit", &json!({ "handle": sp, "option": "join", "handles2": [far] })).is_err());
    assert!(s.execute("splinedit", &json!({ "handle": sp, "option": "join" })).is_err());
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4]], "closed": true })).unwrap());
    assert!(s.execute("splinedit", &json!({ "handle": c, "option": "join", "handles2": [far] })).is_err());
}

#[test]
fn edit_vertex_add_and_elevate_order_keep_the_shape() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] })).unwrap());
    let before = spline(&s, &sp);
    s.cmdline("splinedit 0,0 e a 4,1.5").unwrap();
    let a = spline(&s, &sp);
    assert_eq!(a.control.len(), 6);
    assert!(shape_gap(&before, &a) < 1e-6 && shape_gap(&a, &before) < 1e-6);
    s.cmdline("").unwrap();
    s.cmdline("e 5").unwrap();
    let e = spline(&s, &sp);
    assert_eq!(e.degree, 4);
    assert!(shape_gap(&before, &e) < 1e-6 && shape_gap(&e, &before) < 1e-6);
    assert!(s.prompt_text().contains("vertex editing option"), "{}", s.prompt_text());
    s.cmdline("x x").unwrap();
    assert!(s.running.is_none());

    // JSON: a periodic spline stays closed; the order only goes up, to 26 at most.
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4]], "closed": true })).unwrap());
    let cb = spline(&s, &c);
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexadd", "at": [4, 2] })).unwrap();
    let ca = spline(&s, &c);
    assert!(ca.closed && ca.is_valid() && shape_gap(&cb, &ca) < 1e-6 && shape_gap(&ca, &cb) < 1e-6);
    s.execute("splinedit", &json!({ "handle": c, "option": "elevate", "order": 6 })).unwrap();
    assert!(spline(&s, &c).closed && spline(&s, &c).degree == 5);
    for order in [0, 3, 27, 1000] {
        assert!(s.execute("splinedit", &json!({ "handle": c, "option": "elevate", "order": order })).is_err(), "{order}");
    }
    assert!(s.execute("splinedit", &json!({ "handle": c, "option": "vertexadd" })).is_err());
}

#[test]
fn elevate_order_takes_a_whole_number_as_typed() {
    // AutoCAD 2024 at "Enter new order <4>:" on a cubic: +5, 05 and the LISP real 5.0 make it order
    // 5, and 4 keeps it; 5.0, 5., 1e1, 4.5, 3, 27 and a point from LISP get "Requires an integer
    // between 4 and 26." and the prompt again. At order 5 the range starts at 5 (measured).
    let control = json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] });
    let refused = |s: &mut Session, bad: &str, message: &str| {
        let asked = s.prompt_text();
        let logged = s.log.len();
        s.cmdline(bad).unwrap();
        let said: Vec<&str> = s.log.iter().skip(logged).map(String::as_str).filter(|l| l.starts_with("Requires")).collect();
        assert_eq!(said, [message], "{bad}");
        assert_eq!(s.prompt_text(), asked, "{bad}");
    };
    for typed in ["+5", "05", "(+ 2.5 2.5)"] {
        let mut s = Session::new();
        let sp = h(&s.execute("spline", &control).unwrap());
        s.cmdline("splinedit 0,0 e e").unwrap();
        assert_eq!(s.current_prompt().map(|p| p.display()).as_deref(), Some("Enter new order <4>:"));
        for bad in ["5.0", "5.", "1e1", "4.5", "3", "27", "(list 1 2)"] {
            refused(&mut s, bad, "Requires an integer between 4 and 26.");
        }
        assert_eq!(spline(&s, &sp).degree, 3);
        s.cmdline(typed).unwrap();
        assert_eq!(spline(&s, &sp).degree, 4, "{typed}");
        assert!(s.prompt_text().contains("vertex editing option"), "{}", s.prompt_text());
        // Now order 5: 4 is below it, 5 keeps it.
        s.cmdline("e").unwrap();
        assert_eq!(s.current_prompt().map(|p| p.display()).as_deref(), Some("Enter new order <5>:"));
        refused(&mut s, "4", "Requires an integer between 5 and 26.");
        s.cmdline("5").unwrap();
        assert_eq!(spline(&s, &sp).degree, 4, "{typed}");
        assert!(s.prompt_text().contains("vertex editing option"), "{typed}: {}", s.prompt_text());
    }
    // 26 is the highest order (AutoCAD 2024: taken, degree 25).
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &control).unwrap());
    s.cmdline("splinedit 0,0 e e 26").unwrap();
    assert_eq!(spline(&s, &sp).degree, 25);
    // 4 keeps a cubic as it is, and so does Enter.
    for keep in ["4", ""] {
        let mut s = Session::new();
        let sp = h(&s.execute("spline", &control).unwrap());
        let before = spline(&s, &sp);
        s.cmdline("splinedit 0,0 e e").unwrap();
        s.cmdline(keep).unwrap();
        assert!(s.prompt_text().contains("vertex editing option"), "{keep:?}: {}", s.prompt_text());
        assert_eq!(spline(&s, &sp).control, before.control, "{keep:?}");
    }
}

#[test]
fn the_polyline_precision_is_a_whole_number_as_typed() {
    // AutoCAD 2024 at "Specify a precision <10>:": +5, 05, 0, 99 and the LISP real 5.0 are taken;
    // 5.0, 5., 4.5, 1e1, 8/2, 100, -1, a point and the real 4.6 from LISP are refused and asked
    // again (measured).
    let control = json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] });
    for (typed, precision) in [("+5", 5), ("05", 5), ("0", 0), ("99", 99), ("", 10), ("(+ 2.5 2.5)", 5)] {
        // The same spline converted through the JSON form, for the vertices to expect.
        let mut s = Session::new();
        let sp = h(&s.execute("spline", &control).unwrap());
        s.execute("splinedit", &json!({ "handle": sp, "option": "polyline", "precision": precision })).unwrap();
        let EntityKind::LwPolyline(want) = kind(&s, &sp) else { panic!("converted") };

        let mut s = Session::new();
        let sp = h(&s.execute("spline", &control).unwrap());
        s.cmdline("splinedit 0,0 p").unwrap();
        let asked = s.prompt_text();
        for bad in ["5.0", "5.", "4.5", "1e1", "8/2", "100", "-1", "(list 1 2)", "(+ 2.3 2.3)"] {
            let logged = s.log.len();
            s.cmdline(bad).unwrap();
            let said: Vec<&str> = s.log.iter().skip(logged).map(String::as_str).filter(|l| l.starts_with("Requires")).collect();
            assert_eq!(said, ["Requires an integer between 0 and 99."], "{bad}");
            assert_eq!(s.prompt_text(), asked, "{bad}");
        }
        s.cmdline(typed).unwrap();
        assert!(s.running.is_none(), "{typed:?}: {}", s.prompt_text());
        let EntityKind::LwPolyline(got) = kind(&s, &sp) else { panic!("{typed:?} converted") };
        assert_eq!(pts(&got), pts(&want), "{typed:?}");
    }
}

#[test]
fn the_json_polyline_precision_is_a_whole_number_from_0_to_99() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] })).unwrap());
    for bad in [json!(100), json!(-1), json!(4.5), json!(5.0), json!("5")] {
        assert!(s.execute("splinedit", &json!({ "handle": sp, "option": "polyline", "precision": bad })).is_err(), "{bad}");
        assert!(matches!(kind(&s, &sp), EntityKind::Spline(_)), "{bad}");
    }
    s.execute("splinedit", &json!({ "handle": sp, "option": "polyline", "precision": 99 })).unwrap();
    assert!(matches!(kind(&s, &sp), EntityKind::LwPolyline(_)));
    // Without a precision, or with null, it is 10, the prompt's default.
    let [a, b, c] = [json!({ "precision": 10 }), json!({}), json!({ "precision": null })].map(|mut p| {
        let sp = h(&s.execute("spline", &json!({ "control": [[0, 0], [2, 3], [4, 0], [6, 3], [8, 0]] })).unwrap());
        p["handle"] = json!(sp);
        p["option"] = json!("polyline");
        s.execute("splinedit", &p).unwrap();
        let EntityKind::LwPolyline(poly) = kind(&s, &sp) else { panic!("converted") };
        pts(&poly)
    });
    assert_eq!(a, b);
    assert_eq!(a, c);
}

/// SPLINEDIT Add at an end of an open spline, or past it, keeps the curve: its shape and both end
/// points. The knot went in at the end parameter itself, which left the curve ending at the origin.
#[test]
fn a_control_point_added_at_an_end_keeps_the_spline() {
    for at in [[10.0, 10.0], [90.0, 45.0], [120.0, 60.0], [-20.0, 0.0]] {
        let mut s = Session::new();
        let c = h(&s.execute("spline", &json!({ "control": [[10, 10], [30, 60], [60, -10], [90, 45]] })).unwrap());
        let before = spline(&s, &c);
        let ends = |sp: &Spline| {
            let (lo, hi) = sp.domain();
            [sp.eval(lo), sp.eval(hi)]
        };
        s.execute("splinedit", &json!({ "handle": c, "option": "vertexadd", "at": at })).unwrap();
        let after = spline(&s, &c);
        assert!(after.is_valid() && after.control.len() > before.control.len(), "{at:?}");
        assert!(shape_gap(&before, &after) < 1e-6 && shape_gap(&after, &before) < 1e-6, "{at:?}: the shape changed");
        for (was, is) in ends(&before).into_iter().zip(ends(&after)) {
            assert!(was.dist(is) < 1e-6, "{at:?}: an end moved from {was:?} to {is:?}");
        }
        let last = after.tessellate(0.01).last().copied();
        assert!(last.is_some_and(|p| p.dist(ends(&before)[1]) < 1e-6), "{at:?}: drawn to {last:?}");
    }

    // The same at the seam of a closed spline, where the control points are clamped first.
    let mut s = Session::new();
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4]], "closed": true })).unwrap());
    let before = spline(&s, &c);
    let seam = before.eval(before.domain().0);
    s.execute("splinedit", &json!({ "handle": c, "option": "vertexadd", "at": [seam.x, seam.y] })).unwrap();
    let after = spline(&s, &c);
    assert!(after.closed && after.is_valid() && shape_gap(&before, &after) < 1e-6 && shape_gap(&after, &before) < 1e-6);
}

/// #4807: Undo after Join gives back the objects that went into the polyline, each with its handle
/// and its place in the draw order.
#[test]
fn pedit_undo_after_join_restores_the_joined_objects() {
    let mut s = Session::new();
    s.script("LINE 10,0 10,5\n\nPLINE 0,0 10,0\n\nARC 10,5 15,10 10,15\nCIRCLE 50,50 1\n").unwrap();
    let model = |s: &Session| s.doc().unwrap().model.iter().map(|e| (e.handle, e.kind.clone())).collect::<Vec<_>>();
    let before = model(&s);
    let pline = before.iter().find(|e| matches!(e.1, EntityKind::LwPolyline(_))).unwrap().0;
    s.set_selection(vec![pline]);
    // A Join that takes nothing in is no step for Undo.
    for t in ["PEDIT", "J", "ALL", "", "J", "ALL", "", "W", "1"] {
        s.cmdline(t).unwrap();
    }
    let joined = model(&s);
    assert_eq!(joined.len(), 2, "the polyline and the circle: {joined:?}");
    s.cmdline("U").unwrap();
    assert_eq!(model(&s).len(), 2, "only the width is undone");
    s.cmdline("U").unwrap();
    assert_eq!(model(&s), before);
    // Joined again, it is one polyline once more, and U takes the whole command back.
    for t in ["J", "ALL", "", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none() && model(&s).len() == 2, "{}", s.prompt_text());
    s.cmdline("U").unwrap();
    assert_eq!(model(&s), before);
}

/// A command that runs while PEDIT waits takes the objects a Join erased out of their groups and
/// constraints; Undo puts them back in (#5074, #5075).
#[test]
fn pedit_undo_after_join_restores_groups_and_constraints() {
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 20,5\n\nCIRCLE 50,50 1\n").unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let hex = |i: usize| hs[i].hex();
    for (name, members) in
        [("ALONE", vec![hex(1)]), ("LINES", vec![hex(1), hex(2)]), ("MIXED", vec![hex(3), hex(2), hex(0)]), ("GONE", vec![hex(1), hex(3)])]
    {
        s.execute("group", &json!({ "name": name, "handles": members })).unwrap();
    }
    s.execute("gcvertical", &json!({ "h1": hex(1) })).unwrap();
    s.execute("gccoincident", &json!({ "h1": hex(1), "p1": "end", "h2": hex(2), "p2": "start" })).unwrap();
    s.execute("dcaligned", &json!({ "h1": hex(2), "p1": "start", "h2": hex(2), "p2": "end" })).unwrap();
    s.execute("gcfix", &json!({ "h1": hex(3) })).unwrap();
    let groups = |s: &Session| {
        let mut g: Vec<_> = s.doc().unwrap().groups.iter().map(|g| (g.name.clone(), g.members.clone())).collect();
        g.sort();
        g
    };
    let constraints = |s: &Session| {
        let mut c = s.doc().unwrap().constraints.clone();
        c.sort_by_key(|c| c.id);
        c
    };
    let (was, tied) = (groups(&s), constraints(&s));
    assert_eq!((was.len(), tied.len()), (4, 4));

    // One Join, or one for each line, with a command after each or none at all.
    for (joins, meanwhile) in [(vec![vec![1, 2]], true), (vec![vec![1], vec![2]], true), (vec![vec![1], vec![2]], false)] {
        s.set_selection(vec![hs[0]]);
        s.cmdline("PEDIT").unwrap();
        for join in &joins {
            s.cmdline("J").unwrap();
            s.input(Input::Pick(join.iter().map(|&i| hs[i]).collect())).unwrap();
            s.cmdline("").unwrap();
            if meanwhile {
                s.cmdline("'SETVAR LTSCALE 2").unwrap();
                s.cmdline("'SETVAR LTSCALE 1").unwrap();
            }
        }
        assert_eq!(s.doc().unwrap().model.len(), 2, "both lines are in the polyline");
        if meanwhile {
            assert!(groups(&s) != was && constraints(&s).len() == 1, "the command took them out");
        }
        for _ in &joins {
            s.cmdline("U").unwrap();
        }
        assert_eq!(groups(&s), was, "{joins:?} {meanwhile}");
        assert_eq!(constraints(&s), tied, "{joins:?} {meanwhile}");
        s.cmdline("").unwrap();
        assert_eq!((groups(&s), constraints(&s)), (was.clone(), tied.clone()), "PEDIT ended");
    }

    // A group deleted while PEDIT waits stays deleted. One renamed gets its objects back under the
    // new name, and a new group under the old name does not.
    s.set_selection(vec![hs[0]]);
    for t in ["PEDIT", "J", "ALL", ""] {
        s.cmdline(t).unwrap();
    }
    s.execute("ungroup", &json!({ "name": "GONE" })).unwrap();
    s.execute("groupedit", &json!({ "name": "MIXED", "rename": "OTHER" })).unwrap();
    s.execute("group", &json!({ "name": "MIXED", "handles": [hex(3)] })).unwrap();
    s.cmdline("U").unwrap();
    let now = groups(&s);
    let expected = [("ALONE", vec![hs[1]]), ("LINES", vec![hs[1], hs[2]]), ("MIXED", vec![hs[3]]), ("OTHER", vec![hs[3], hs[2], hs[0]])];
    assert_eq!(now, expected.map(|(n, m)| (n.to_string(), m)));

    // Without the Undo, the joined objects leave their groups when PEDIT ends.
    for t in ["J", "ALL", "", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none());
    let expected = [("MIXED", vec![hs[3]]), ("OTHER", vec![hs[3], hs[0]])];
    assert_eq!(groups(&s), expected.map(|(n, m)| (n.to_string(), m)));
}

/// A constraint whose name was taken while PEDIT waited comes back under another, also where the
/// others use it; one that no longer fits is left out (#5075).
#[test]
fn pedit_undo_after_join_restores_only_constraints_that_fit() {
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 20,5\n\nLINE 50,50 57,50\n\n").unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let length = |s: &mut Session, i: usize| {
        s.execute("dcaligned", &json!({ "h1": hs[i].hex(), "p1": "start", "h2": hs[i].hex(), "p2": "end" })).unwrap();
    };
    length(&mut s, 1);
    length(&mut s, 2);
    s.execute("parameters", &json!({ "name": "d2", "expr": "d1 * 2" })).unwrap();
    s.execute("gcvertical", &json!({ "h1": hs[1].hex() })).unwrap();
    s.execute("gcfix", &json!({ "h1": hs[1].hex(), "p1": "start" })).unwrap();
    s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
    let model = |s: &Session| s.doc().unwrap().model.iter().take(3).map(|e| e.kind.clone()).collect::<Vec<_>>();
    let before = model(&s);

    s.set_selection(vec![hs[0]]);
    for t in ["PEDIT", "J", "ALL", "", "'SETVAR LTSCALE 2"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.doc().unwrap().constraints.is_empty());
    length(&mut s, 3);
    for t in ["U", ""] {
        s.cmdline(t).unwrap();
    }
    let d = s.doc().unwrap();
    assert_eq!(model(&s), before, "nothing was stretched");
    assert_eq!(d.constraints.len(), 6, "all five and the new one");
    let of = |i: usize| d.constraints.iter().find(|c| !c.name.is_empty() && c.refs[0].handle == hs[i]).unwrap();
    assert!(of(1).name != "d1" && of(3).name == "d1");
    assert_eq!(of(2).expr, format!("{} * 2", of(1).name));

    // The second line is moved away and fixed there, so it cannot touch the first again.
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 20,5\n\n").unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.execute("gcfix", &json!({ "h1": hs[1].hex() })).unwrap();
    s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
    s.set_selection(vec![hs[0]]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("J").unwrap();
    s.input(Input::Pick(vec![hs[1]])).unwrap();
    s.cmdline("").unwrap();
    s.execute("move", &json!({ "handles": [hs[2].hex()], "from": [0, 0], "to": [100, 0] })).unwrap();
    s.execute("gcfix", &json!({ "h1": hs[2].hex() })).unwrap();
    let mark = s.log.len();
    for t in ["U", ""] {
        s.cmdline(t).unwrap();
    }
    let log = s.log.iter().skip(mark).cloned().collect::<Vec<_>>().join("\n");
    assert!(log.contains("1 constraint(s) no longer fit") && !log.contains("could not be satisfied"), "{log}");
    let mut kept: Vec<_> = s.doc().unwrap().constraints.iter().map(|c| (c.kind, c.refs[0].handle)).collect();
    kept.sort_by_key(|k| k.1);
    assert_eq!(kept, [(ConstraintKind::Fix, hs[1]), (ConstraintKind::Fix, hs[2])]);
}

/// Three lines that touch, the first a polyline to join the others to, and a line apart.
fn chain() -> (Session, Vec<Handle>) {
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 20,5\n\nLINE 50,50 57,50\n\n").unwrap();
    let hs = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, hs)
}

fn dimension(s: &mut Session, h: Handle) {
    s.execute("dcaligned", &json!({ "h1": h.hex(), "p1": "start", "h2": h.hex(), "p2": "end" })).unwrap();
}

/// PEDIT on the polyline of [`chain`], waiting after a Join of its own for each of `joins`.
fn join_each(s: &mut Session, pline: Handle, joins: &[Handle]) {
    s.set_selection(vec![pline]);
    s.cmdline("PEDIT").unwrap();
    for h in joins {
        s.cmdline("J").unwrap();
        s.input(Input::Pick(vec![*h])).unwrap();
        s.cmdline("").unwrap();
    }
}

/// Undo of a Join moves nothing: a constraint that would is left out (#5075).
#[test]
fn pedit_undo_after_join_moves_nothing_to_fit_a_constraint() {
    let (mut s, hs) = chain();
    s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
    let first = s.doc().unwrap().entity(hs[1]).unwrap().kind.clone();
    join_each(&mut s, hs[0], &[hs[1]]);
    s.execute("move", &json!({ "handles": [hs[2].hex()], "from": [0, 0], "to": [100, 0] })).unwrap();
    let moved = s.doc().unwrap().entity(hs[2]).unwrap().kind.clone();
    for t in ["U", ""] {
        s.cmdline(t).unwrap();
    }
    let d = s.doc().unwrap();
    assert_eq!((&d.entity(hs[1]).unwrap().kind, &d.entity(hs[2]).unwrap().kind), (&first, &moved));
    assert!(d.constraints.is_empty());
    assert!(s.log.iter().any(|l| l.contains("1 constraint(s) no longer fit")));
}

/// Undo with no step left tries a constraint again, once the object it needs is back in place.
#[test]
fn pedit_undo_again_restores_a_constraint_that_fits_meanwhile() {
    let (mut s, hs) = chain();
    s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
    join_each(&mut s, hs[0], &[hs[1]]);
    let shift = |s: &mut Session, by: f64| s.execute("move", &json!({ "handles": [hs[2].hex()], "from": [0, 0], "to": [by, 0] })).unwrap();
    shift(&mut s, 100.0);
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().constraints.is_empty());
    shift(&mut s, -100.0);
    s.cmdline("U").unwrap();
    assert_eq!(s.doc().unwrap().constraints.len(), 1);
}

/// A constraint that needs the objects of two Joins, or a value from the other, comes back when
/// both are undone, and nothing is said before (#5075).
#[test]
fn pedit_undo_of_two_joins_restores_the_constraints_between_them() {
    // Whether a new constraint takes the first name meanwhile.
    for taken in [false, true] {
        let (mut s, hs) = chain();
        dimension(&mut s, hs[1]);
        dimension(&mut s, hs[2]);
        s.execute("parameters", &json!({ "name": "d2", "expr": "d1 * 2" })).unwrap();
        s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
        let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
        join_each(&mut s, hs[0], &[hs[1], hs[2]]);
        s.cmdline("'SETVAR LTSCALE 2").unwrap();
        assert!(s.doc().unwrap().constraints.is_empty());
        if taken {
            dimension(&mut s, hs[3]);
        }
        for t in ["U", "U", ""] {
            s.cmdline(t).unwrap();
        }
        let d = s.doc().unwrap();
        assert_eq!(d.model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), before);
        assert_eq!(d.constraints.len(), 3 + usize::from(taken));
        let of = |i: usize| d.constraints.iter().find(|c| !c.name.is_empty() && c.refs[0].handle == hs[i]).unwrap();
        assert_eq!(of(2).expr, format!("{} * 2", of(1).name));
        assert_eq!(of(1).name != "d1", taken);
        assert!(!s.log.iter().any(|l| l.contains("no longer fit")), "{:?}", s.log);
    }
}

/// A parameter renamed while PEDIT waits is renamed in the constraints that come back, also when
/// another takes its old name (#5075).
#[test]
fn pedit_undo_after_join_follows_a_renamed_parameter() {
    let (mut s, hs) = chain();
    s.execute("parameters", &json!({ "name": "w", "expr": "5" })).unwrap();
    dimension(&mut s, hs[1]);
    s.execute("parameters", &json!({ "name": "d1", "expr": "w" })).unwrap();
    join_each(&mut s, hs[0], &[hs[1]]);
    // To a name one of the missing constraints has.
    s.execute("parameters", &json!({ "name": "w", "expr": "5" })).unwrap();
    s.execute("parameters", &json!({ "name": "w", "rename": "d1" })).unwrap();
    s.execute("parameters", &json!({ "name": "w", "expr": "9" })).unwrap();
    for t in ["U", ""] {
        s.cmdline(t).unwrap();
    }
    let d = s.doc().unwrap();
    assert_eq!(d.constraints.len(), 1);
    assert_eq!(d.constraints[0].expr, "d1");
    assert!(d.constraints[0].name != "d1" && d.constraints[0].name != "w");
}

/// A group that takes the name of one that went with the joined objects does not get them (#5074).
#[test]
fn pedit_undo_after_join_leaves_other_groups_alone() {
    let (mut s, hs) = chain();
    let hex = |i: usize| hs[i].hex();
    for (name, members) in [(None, vec![hex(1)]), (Some("ALONE"), vec![hex(1)]), (Some("LAST"), vec![hex(1), hex(2)]), (Some("OTHER"), vec![hex(3)])]
    {
        s.execute("group", &json!({ "name": name, "handles": members })).unwrap();
    }
    let unnamed = s.doc().unwrap().groups[0].name.clone();
    // The copy of its one object has a group of its own, under the first free unnamed name.
    s.execute("group", &json!({ "handles": [hex(3)] })).unwrap();
    join_each(&mut s, hs[0], &[hs[1]]);
    s.cmdline("'SETVAR LTSCALE 2").unwrap();
    s.execute("groupedit", &json!({ "name": "OTHER", "rename": "ALONE" })).unwrap();
    s.execute("groupedit", &json!({ "name": "LAST", "remove": [hex(2)] })).unwrap();
    s.execute("copy", &json!({ "handles": [hex(3)], "from": [0, 0], "to": [0, 10] })).unwrap();
    assert!(s.doc().unwrap().groups.iter().any(|g| g.name == unnamed), "the copy took the name");
    for t in ["U", ""] {
        s.cmdline(t).unwrap();
    }
    let d = s.doc().unwrap();
    assert!(d.entity(hs[1]).is_some());
    assert!(d.groups.iter().all(|g| !g.members.contains(&hs[1])), "{:?}", d.groups);
    assert!(d.groups.iter().all(|g| g.name != "LAST"));
}

/// An Undo that cannot be done changes nothing: the polyline is gone for the moment, or the layer
/// of a joined object is.
#[test]
fn pedit_undo_after_join_is_refused_whole() {
    let joined = || {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "TMP" })).unwrap();
        s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\n").unwrap();
        let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("properties.set", &json!({ "handles": [hs[1]], "layer": "TMP" })).unwrap();
        let pline = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.set_selection(vec![pline]);
        for t in ["PEDIT", "J", "ALL", ""] {
            s.cmdline(t).unwrap();
        }
        (s, hs[0].clone())
    };
    let shapes = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>();
    // A refusal goes to the command history and PEDIT stays open.
    let refused = |s: &mut Session, why: &str| {
        let mark = s.log.len();
        s.cmdline("U").unwrap();
        assert!(s.log.iter().skip(mark).any(|l| l.contains(why)), "{why}: {:?}", s.log);
        assert!(s.running.is_some(), "{why}: PEDIT ended");
    };

    let (mut s, pline) = joined();
    let before = shapes(&s);
    s.execute("erase", &json!({ "handles": [pline] })).unwrap();
    refused(&mut s, "no such object");
    s.execute("oops", &json!({})).unwrap();
    for t in ["W", "2", "U"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(shapes(&s), before, "only the width is undone");

    // An option refused while the polyline is erased takes no step off: the first Undo after it
    // undoes the option run since, the second the Join.
    for option in ["R", "D"] {
        let (mut s, pline) = joined();
        s.execute("erase", &json!({ "handles": [pline] })).unwrap();
        s.cmdline(option).unwrap();
        s.execute("oops", &json!({})).unwrap();
        s.cmdline("R").unwrap();
        assert_ne!(shapes(&s), before, "{option}: reversed");
        s.cmdline("U").unwrap();
        assert_eq!(shapes(&s), before, "{option}: only the Reverse is undone");
        s.cmdline("U").unwrap();
        assert_eq!(shapes(&s).len(), 2, "{option}: the Join is undone");
    }

    let (mut s, _) = joined();
    s.execute("layer.delete", &json!({ "name": "TMP" })).unwrap();
    let before = shapes(&s);
    refused(&mut s, "cannot come back");
    assert_eq!(shapes(&s), before, "the polyline keeps the part that was the line");
}

fn join_sources() -> [(&'static str, &'static str, Value, i32); 2] {
    [("splinedit", "spline", json!({"fit":[[0,0],[2,2],[4,0]]}), 2), ("pedit", "pline", json!({"vertices":[[0,0],[4,0]]}), 0)]
}

#[test]
fn join_options_refuse_other_spaces() {
    for (cmd, draw, params, _) in join_sources() {
        let mut s = Session::new();
        let source = h(&s.execute(draw, &params).unwrap());
        s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
        let line = h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap());
        let before = s.doc().unwrap().clone();
        let result = s.execute(cmd, &json!({"handle":source,"option":"join","handles2":[line]}));
        assert!(result.is_err(), "{cmd}: {result:?}");
        for hex in [source, line] {
            let handle = Handle::parse_hex(&hex).unwrap();
            assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
        }
    }
}

#[test]
fn join_options_refuse_saved_sets_from_another_tab() {
    check_saved_set(join_sources()[0].clone());
}

#[test]
fn join_options_pedit_refuses_saved_sets_from_another_tab() {
    check_saved_set(join_sources()[1].clone());
}

fn check_saved_set((cmd, draw, params, y): (&str, &str, Value, i32)) {
    let mut s = Session::new();
    let source = h(&s.execute(draw, &params).unwrap());
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    let line = h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap());
    s.cmdline(r#"(setq ss (ssget "_L"))"#).unwrap();
    s.execute("layout.set", &json!({"name":"Model"})).unwrap();
    let before = s.doc().unwrap().clone();
    s.cmdline(&format!(r#"(command "{cmd}" (list 2 {y}) "J" ss "")"#)).unwrap();
    assert!(s.log.iter().any(|l| l.contains("not in the same space")), "{:?}", s.log);
    let curve = Handle::parse_hex(&source).unwrap();
    assert_eq!(s.selection(), [curve], "{cmd}");
    for hex in [source, line] {
        let handle = Handle::parse_hex(&hex).unwrap();
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
    s.cmdline("R").unwrap();
    assert_ne!(s.doc().unwrap().entity(curve), before.entity(curve));
    s.cmdline(r#"(command "J" ss "" "U" "")"#).unwrap();
    assert_eq!(s.doc().unwrap().entity(curve), before.entity(curve));
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn join_options_splinedit_uses_a_mixed_set() {
    check_mixed_set(join_sources()[0].clone());
}

#[test]
fn join_options_pedit_uses_a_mixed_set() {
    check_mixed_set(join_sources()[1].clone());
}

fn check_mixed_set((cmd, draw, params, y): (&str, &str, Value, i32)) {
    let mut s = Session::new();
    let source = Handle::parse_hex(&h(&s.execute(draw, &params).unwrap())).unwrap();
    let partner = Handle::parse_hex(&h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap())).unwrap();
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    let other = Handle::parse_hex(&h(&s.execute("line", &json!({"points":[[8,0],[12,0]]})).unwrap())).unwrap();
    s.execute("layout.set", &json!({"name":"Model"})).unwrap();
    let before = s.doc().unwrap().clone();
    s.cmdline(&format!(r#"(command "{cmd}" (list 2 {y}) "J" (ssget "_X") "")"#)).unwrap();
    assert!(s.doc().unwrap().entity(partner).is_none(), "{cmd}: {:?}", s.log);
    assert_ne!(s.doc().unwrap().entity(source), before.entity(source));
    assert_eq!(s.doc().unwrap().entity(other), before.entity(other));
    s.cmdline(r#"(command "U" "")"#).unwrap();
    for handle in [source, partner, other] {
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
}

#[test]
fn join_options_json_leaves_other_spaces_out_of_the_selection() {
    for (cmd, draw, params, _) in join_sources() {
        let mut s = Session::new();
        let source = Handle::parse_hex(&h(&s.execute(draw, &params).unwrap())).unwrap();
        let partner = Handle::parse_hex(&h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap())).unwrap();
        s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
        let other = Handle::parse_hex(&h(&s.execute("line", &json!({"points":[[8,0],[12,0]]})).unwrap())).unwrap();
        s.execute("layout.set", &json!({"name":"Model"})).unwrap();
        // PEDIT's selection is what it edits, so its partner is named; SPLINEDIT's is all three.
        let (selected, join) = if cmd == "pedit" {
            (vec![source, other], json!({"option":"join","handles2":[partner.hex()]}))
        } else {
            (vec![source, partner, other], json!({"option":"join"}))
        };
        s.execute("select", &json!({"handles":selected.iter().map(|h| h.hex()).collect::<Vec<_>>()})).unwrap();
        let before = s.doc().unwrap().clone();
        let joined = s.execute(cmd, &join).unwrap();
        assert_eq!(joined["joined"], 1, "{cmd}");
        assert!(s.doc().unwrap().entity(partner).is_none(), "{cmd}");
        assert_ne!(s.doc().unwrap().entity(source), before.entity(source));
        assert_eq!(s.doc().unwrap().entity(other), before.entity(other));
    }
}

#[test]
fn join_options_check_all_of_pedit_multiple() {
    let mut s = Session::new();
    let mut picks = Vec::new();
    for (tab, x) in [("Layout1", 0), ("Layout1", 4), ("Layout2", 8)] {
        s.execute("layout.set", &json!({"name":tab})).unwrap();
        let poly = h(&s.execute("pline", &json!({"vertices":[[x,0],[x+4,0]]})).unwrap());
        picks.push(Handle::parse_hex(&poly).unwrap());
    }
    let before = s.doc().unwrap().clone();
    s.cmdline(r#"(command "PEDIT" "M" (ssget "_X") "" "J" "")"#).unwrap();
    assert_eq!(s.selection(), [picks[0], picks[2]], "{:?}", s.log);
    assert_ne!(s.doc().unwrap().entity(picks[0]), before.entity(picks[0]));
    assert!(s.doc().unwrap().entity(picks[1]).is_none());
    assert_eq!(s.doc().unwrap().entity(picks[2]), before.entity(picks[2]));
    s.cmdline("U").unwrap();
    assert_eq!(s.selection(), picks);
    for handle in picks {
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
}

#[test]
fn join_options_refuse_isolated_polylines_in_pedit_multiple() {
    let mut s = Session::new();
    let mut picks = Vec::new();
    for (tab, x) in [("Layout1", 0), ("Layout2", 4)] {
        s.execute("layout.set", &json!({"name":tab})).unwrap();
        let poly = h(&s.execute("pline", &json!({"vertices":[[x,0],[x+4,0]]})).unwrap());
        picks.push(Handle::parse_hex(&poly).unwrap());
    }
    let before = s.doc().unwrap().clone();
    s.cmdline("PEDIT M").unwrap();
    s.input(Input::Pick(picks.clone())).unwrap();
    for token in ["", "J", ""] {
        s.cmdline(token).unwrap();
    }
    assert!(s.log.iter().any(|l| l.contains("not in the same space")), "{:?}", s.log);
    assert_eq!(s.selection(), picks);
    for &handle in &picks {
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
    s.cmdline("R").unwrap();
    for &handle in &picks {
        assert_ne!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
    for token in ["J", "1", "U", ""] {
        s.cmdline(token).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    for handle in picks {
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
}

#[test]
fn join_options_check_all_sources_before_conversion() {
    let mut s = Session::new();
    let first = h(&s.execute("line", &json!({"points":[[0,0],[4,0]]})).unwrap());
    let partner = h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap());
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    let last = h(&s.execute("line", &json!({"points":[[8,0],[12,0]]})).unwrap());
    let before = s.doc().unwrap().clone();
    let result = s.execute("pedit", &json!({"handles":[first,last],"option":"j","join":[partner]}));
    assert!(result.is_err());
    for hex in [first, partner, last] {
        let handle = Handle::parse_hex(&hex).unwrap();
        assert_eq!(s.doc().unwrap().entity(handle), before.entity(handle));
    }
}

#[test]
fn join_options_ignore_missing_partners_in_the_block_editor() {
    for (cmd, draw, params, _) in join_sources() {
        let mut s = Session::new();
        let seed = h(&s.execute("line", &json!({"points":[[0,5],[1,5]]})).unwrap());
        s.execute("block", &json!({"name":"Path","base":[0,0],"handles":[seed]})).unwrap();
        s.execute("bedit", &json!({"name":"Path"})).unwrap();
        let source = h(&s.execute(draw, &params).unwrap());
        let line = h(&s.execute("line", &json!({"points":[[4,0],[8,0]]})).unwrap());
        let joined = s.execute(cmd, &json!({"handle":source,"option":"join","handles2":["FFFF",line]})).unwrap();
        assert_eq!(joined["joined"], 1);
    }
}

#[test]
fn pedit_decurve_keeps_segments_joined_in_the_same_session() {
    // Join then Decurve (#5359): the joined segment stays instead of disappearing.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0]]), false);
    s.execute("line", &json!({ "points": [[10, 0], [10, 10]] })).unwrap();
    for t in ["PEDIT 0,0", "J", "10,5", "", "D", ""] {
        s.cmdline(t).unwrap();
    }
    let ps = polys(&s);
    assert_eq!(ps.len(), 1);
    assert_eq!(pts(&ps[0]), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
    assert!(ps[0].vertices.iter().all(|v| v.bulge == 0.0));

    // Join, Fit, then Decurve: Decurve restores the post-Join frame (all three vertices).
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0]]), false);
    s.execute("line", &json!({ "points": [[10, 0], [10, 10]] })).unwrap();
    for t in ["PEDIT 0,0", "J", "10,5", "", "F"] {
        s.cmdline(t).unwrap();
    }
    assert!(polys(&s)[0].vertices.len() > 3, "Fit adds curve vertices");
    for t in ["D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);

    // Fit, Join, then Decurve: the joined segment stays and curves are straightened.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    s.execute("line", &json!({ "points": [[10, 0], [10, 10]] })).unwrap();
    for t in ["PEDIT 0,0", "F", "J", "10,5", "", "D", ""] {
        s.cmdline(t).unwrap();
    }
    let pl = &polys(&s)[0];
    assert!(pl.vertices.iter().any(|v| v.p.near(Vec2::new(10.0, 10.0), 1e-9)), "joined segment kept: {:?}", pts(pl));
    assert!(pl.vertices.iter().all(|v| v.bulge == 0.0));

    // Fit, Join, Undo (reverses Join), then Decurve: restores the pre-Fit vertices again.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    s.execute("line", &json!({ "points": [[10, 0], [10, 10]] })).unwrap();
    for t in ["PEDIT 0,0", "F", "J", "10,5", "", "U", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (5.0, 3.0), (10.0, 0.0)]);
    assert_eq!(s.doc().unwrap().model.len(), 2, "the undone line returned");

    // Fit, Join that joins nothing, then Decurve: restores the pre-Fit vertices.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    s.execute("line", &json!({ "points": [[50, 50], [60, 50]] })).unwrap();
    for t in ["PEDIT 0,0", "F", "J", "55,50", "", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (5.0, 3.0), (10.0, 0.0)]);
}

#[test]
fn pedit_decurve_keeps_vertex_edits_and_reverse_in_the_same_session() {
    // Edit vertex Move then Decurve keeps the moved vertex.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), false);
    for t in ["PEDIT 5,0", "E", "N", "M", "10,-5", "X", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (10.0, -5.0), (10.0, 10.0)]);

    // Edit vertex Insert then Decurve keeps the inserted vertex.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0]]), false);
    for t in ["PEDIT 5,0", "E", "I", "5,4", "X", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (5.0, 4.0), (10.0, 0.0)]);

    // Edit vertex Straighten then Decurve keeps the removed vertices gone.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0], [15, 3]]), false);
    for t in ["PEDIT 2.5,1.5", "E", "S", "N", "N", "G", "X", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(0.0, 0.0), (10.0, 0.0), (15.0, 3.0)]);

    // Edit vertex Break then Decurve does not restore the broken-off vertices over the split piece.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10], [0, 10]]), false);
    for t in ["PEDIT 5,0", "E", "N", "B", "N", "G", "X", "D", ""] {
        s.cmdline(t).unwrap();
    }
    let mut ps = polys(&s);
    ps.sort_by(|a, b| a.vertices[0].p.y.total_cmp(&b.vertices[0].p.y));
    assert_eq!(ps.len(), 2);
    assert_eq!(pts(&ps[0]), vec![(0.0, 0.0), (10.0, 0.0)]);
    assert_eq!(pts(&ps[1]), vec![(10.0, 10.0), (0.0, 10.0)]);

    // Edit vertex Width then Decurve keeps the segment's width.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), false);
    for t in ["PEDIT 5,0", "E", "W", "1.5", "2.5", "X", "D", ""] {
        s.cmdline(t).unwrap();
    }
    let v0 = polys(&s)[0].vertices[0];
    assert_eq!((v0.start_width, v0.end_width), (1.5, 2.5));

    // Fit, Reverse, then Decurve restores the original vertices in the reversed order.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    for t in ["PEDIT 0,0", "F", "R", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(10.0, 0.0), (5.0, 3.0), (0.0, 0.0)]);

    // PEDIT Multiple: Fit, Reverse, then Decurve keeps reversed order; Fit, Decurve, Reverse,
    // Decurve does not re-apply the stale pre-Fit frame; Undo after Decurve still restores both
    // the fitted polyline and the saved pre-Fit frame.
    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    for t in ["PEDIT M", "ALL", "", "F", "R"] {
        s.cmdline(t).unwrap();
    }
    let fitted_reversed = polys(&s)[0].clone();
    assert!(fitted_reversed.vertices.len() > 3, "Fit adds curve vertices");
    s.cmdline("D").unwrap();
    assert_eq!(pts(&polys(&s)[0]), vec![(10.0, 0.0), (5.0, 3.0), (0.0, 0.0)]);
    s.cmdline("U").unwrap();
    assert_eq!(polys(&s)[0], fitted_reversed, "Undo restores the fitted, reversed polyline");
    for t in ["D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(10.0, 0.0), (5.0, 3.0), (0.0, 0.0)]);

    let mut s = Session::new();
    pline(&mut s, json!([[0, 0], [5, 3], [10, 0]]), false);
    for t in ["PEDIT M", "ALL", "", "F", "D", "R", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(pts(&polys(&s)[0]), vec![(10.0, 0.0), (5.0, 3.0), (0.0, 0.0)]);
}

/// #5626: a Join refused for a closed polyline goes back to the options, not to its selection
/// where every Enter repeats the refusal.
#[test]
fn a_join_refused_for_a_closed_polyline_returns_to_the_options() {
    let mut s = Session::new();
    let square = pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), true);
    let line = h(&s.execute("line", &json!({ "points": [[0, 0], [-5, 0]] })).unwrap());
    let handle = |hex: &str| Handle::parse_hex(hex).unwrap();
    let before = polys(&s);

    s.set_selection(vec![handle(&square)]);
    s.cmdline("PEDIT").unwrap();
    let options = s.prompt_text();
    s.cmdline("J").unwrap();
    s.input(Input::Pick(vec![handle(&line)])).unwrap();
    let mark = s.log_mark();
    s.input(Input::Enter).unwrap();
    assert!(s.log_since(mark).iter().any(|m| m.contains("closed polyline")), "{:?}", s.log_since(mark));
    assert_eq!(s.prompt_text(), options);
    assert_eq!(polys(&s), before);
    // Another Join works once the polyline is open, with nothing kept from the refused one.
    s.cmdline("O").unwrap();
    s.cmdline("J").unwrap();
    s.input(Input::Pick(vec![handle(&line)])).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 1, "the line is joined in");
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

/// #5626: after a script whose last line ran into the refusal, PEDIT waits at its options, so one
/// more Enter ends it; the JSON form refuses too, and neither changes anything.
#[test]
fn a_script_join_on_a_closed_polyline_is_not_left_at_the_selection() {
    let mut s = Session::new();
    let square = pline(&mut s, json!([[0, 0], [10, 0], [10, 10]]), true);
    let line = h(&s.execute("line", &json!({ "points": [[0, 0], [-5, 0]] })).unwrap());
    let before = polys(&s);
    assert!(s.execute("pedit", &json!({ "handle": square, "option": "join", "handles2": [line] })).is_err());
    assert_eq!((polys(&s), s.doc().unwrap().model.len()), (before.clone(), 2));

    s.set_selection(vec![Handle::parse_hex(&square).unwrap()]);
    let mark = s.log_mark();
    s.script("PEDIT\nJ\nALL\n\n").unwrap();
    let refused = s.log_since(mark).iter().filter(|m| m.contains("closed polyline")).count();
    assert_eq!(refused, 1, "{:?}", s.log_since(mark));
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((polys(&s), s.doc().unwrap().model.len()), (before, 2));
}
