//! QDIM modes: Continuous, Staggered, Baseline, Ordinate, Radius and Diameter, the datum point,
//! Edit (add and remove dimension points) and the prompt sequence.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{DimKind, Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::{Value, json};

fn dims(s: &Session, r: &Value) -> Vec<Dimension> {
    let d = s.doc().unwrap();
    r["handles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| match &d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind {
            EntityKind::Dimension(dm) => dm.clone(),
            k => panic!("not a dimension: {k:?}"),
        })
        .collect()
}

/// Lines from x = 0 to 10, 10 to 30 and 30 to 60 on y = 0: dimension points 0, 10, 30, 60.
fn session() -> (Session, Vec<String>) {
    let mut s = Session::new();
    for (a, b) in [(0, 10), (10, 30), (30, 60)] {
        s.execute("line", &json!({ "points": [[a, 0], [b, 0]] })).unwrap();
    }
    let hs = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    (s, hs)
}

fn span(d: &Dimension) -> (f64, f64) {
    let (a, b) = (d.p13.x, d.p14.x);
    (a.min(b), a.max(b))
}

#[test]
fn linear_modes() {
    let (mut s, hs) = session();
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5] })).unwrap();
    let c = dims(&s, &r);
    assert_eq!(c.iter().map(span).collect::<Vec<_>>(), vec![(0.0, 10.0), (10.0, 30.0), (30.0, 60.0)]);
    assert!(c.iter().all(|d| (d.defpt.y - 5.0).abs() < 1e-9));

    // Baseline: from the first point, each one DIMDLI further out.
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "mode": "baseline" })).unwrap();
    let b = dims(&s, &r);
    assert_eq!(b.iter().map(span).collect::<Vec<_>>(), vec![(0.0, 10.0), (0.0, 30.0), (0.0, 60.0)]);
    let ys: Vec<f64> = b.iter().map(|d| d.defpt.y).collect();
    assert!((ys[1] - ys[0] - 0.38).abs() < 1e-9 && (ys[2] - ys[1] - 0.38).abs() < 1e-9, "{ys:?}");
    // A datum point picks the base.
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, -5], "mode": "baseline", "datum": [61, 0] })).unwrap();
    let b = dims(&s, &r);
    assert_eq!(b.iter().map(span).collect::<Vec<_>>(), vec![(30.0, 60.0), (10.0, 60.0), (0.0, 60.0)]);
    assert!(b[1].defpt.y < b[0].defpt.y, "below the geometry: stacked downwards");

    // Staggered: symmetric pairs, the innermost at the line position.
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "mode": "staggered" })).unwrap();
    let st = dims(&s, &r);
    assert_eq!(st.iter().map(span).collect::<Vec<_>>(), vec![(10.0, 30.0), (0.0, 60.0)]);
    assert!((st[0].defpt.y - 5.0).abs() < 1e-9 && st[1].defpt.y > st[0].defpt.y);

    // Beside the geometry: vertical dimensions (here of points on one line: refused).
    let e = s.execute("qdim", &json!({ "handles": hs, "at": [-5, 0] })).unwrap_err();
    assert!(e.to_string().contains("two distinct points"), "{e}");
    assert!(s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "mode": "zigzag" })).is_err());
}

#[test]
fn ordinate_radius_diameter_and_edit() {
    let (mut s, hs) = session();
    // Ordinate from the origin (or the datum): leaders up to the line position.
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "mode": "ordinate" })).unwrap();
    let o = dims(&s, &r);
    assert_eq!(o.len(), 4);
    assert!(
        o.iter().all(|d| matches!(d.kind, DimKind::Ordinate { x_type: true, rotation: 0.0 })
            && (d.p14.y - 5.0).abs() < 1e-9
            && d.defpt.xy() == Vec2::ZERO)
    );
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "mode": "ordinate", "datum": [10, 0] })).unwrap();
    let v: Vec<String> = dims(&s, &r).iter().map(|d| cadcraft_engine::render::dimension_in(s.doc().unwrap(), d).value).collect();
    assert_eq!(v, vec!["10.0000", "0.0000", "20.0000", "50.0000"]);

    // Edit: remove a point, add one.
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, 5], "remove": [[30, 0]], "add": [[45, 0]] })).unwrap();
    assert_eq!(dims(&s, &r).iter().map(span).collect::<Vec<_>>(), vec![(0.0, 10.0), (10.0, 45.0), (45.0, 60.0)]);

    // Radius and diameter of every circle and arc.
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    s.execute("circle", &json!({ "center": [20, 0], "radius": 3 })).unwrap();
    s.execute("arc", &json!({ "center": [40, 0], "radius": 4, "start": 0, "end": 180 })).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [20, 20], "mode": "radius" })).unwrap();
    let rd = dims(&s, &r);
    assert_eq!(rd.len(), 3);
    assert!(rd.iter().all(|d| d.kind == DimKind::Radius));
    assert!((rd[1].p15.xy().dist(Vec2::new(20.0, 3.0))) < 1e-9, "towards the line position: {:?}", rd[1].p15);
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [20, 20], "mode": "diameter" })).unwrap();
    assert!(dims(&s, &r).iter().all(|d| d.kind == DimKind::Diameter));
    let line = handles_of_new_line(&mut s);
    assert!(s.execute("qdim", &json!({ "handles": [line], "at": [0, 5], "mode": "radius" })).is_err());
}

fn handles_of_new_line(s: &mut Session) -> String {
    s.execute("line", &json!({ "points": [[0, 50], [5, 50]] })).unwrap();
    s.doc().unwrap().model.last().unwrap().handle.hex()
}

#[test]
fn qdim_prompts() {
    let (mut s, _) = session();
    s.cmdline("qdim").unwrap();
    assert!(s.prompt_text().contains("Select geometry to dimension"), "{}", s.prompt_text());
    // Window-free picks: each line, then Enter.
    s.script("5,0\n20,0\n45,0\n\n").unwrap();
    let p = s.prompt_text();
    assert!(p.contains("[Continuous/Staggered/Baseline/Ordinate/Radius/Diameter/datumPoint/Edit/seTtings] <Continuous>"), "{p}");
    // Baseline from a datum point, with one point removed in Edit.
    let before = s.doc().unwrap().model.iter().count();
    s.script("b\np\n60,0\ne\n10,0\nx\n0,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    let new: Vec<Dimension> = d
        .model
        .iter()
        .skip(before)
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(new.iter().map(span).collect::<Vec<_>>(), vec![(30.0, 60.0), (0.0, 60.0)]);
}

/// QDIM's Ordinate mode, without a picked datum point, measures from the current UCS origin
/// (#3848), as DIMORDINATE does.
#[test]
fn qdim_ordinate_measures_from_the_ucs_origin() {
    let (mut s, _) = session();
    s.execute("ucs", &json!({ "option": "origin", "origin": [10, 0] })).unwrap();
    let before = s.doc().unwrap().model.iter().count();
    // Typed points are UCS coordinates: these pick the three lines at world x = 5, 20 and 45.
    s.cmdline("qdim").unwrap();
    s.script("-5,0\n10,0\n35,0\n\no\n0,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    let new: Vec<Dimension> = d
        .model
        .iter()
        .skip(before)
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) if matches!(dm.kind, DimKind::Ordinate { .. }) => Some(dm.clone()),
            _ => None,
        })
        .collect();
    assert!(!new.is_empty());
    assert!(new.iter().all(|dm| dm.defpt.xy().dist(Vec2::new(10.0, 0.0)) < 1e-9), "datum at the UCS origin: {new:?}");
}

/// The QDIM preview in Ordinate mode measures from the same datum as the placed dimensions: the
/// current UCS origin when no datum point was picked.
#[test]
fn qdim_ordinate_preview_uses_the_placement_datum() {
    let (mut s, _) = session();
    s.execute("ucs", &json!({ "option": "origin", "origin": [10, 0] })).unwrap();
    s.cmdline("qdim").unwrap();
    s.script("-5,0\n10,0\n35,0\n\no\n").unwrap();
    assert!(s.running.is_some(), "{}", s.prompt_text());
    let shown: Vec<Dimension> = s
        .preview(Vec2::new(10.0, 5.0))
        .into_iter()
        .filter_map(|e| match e.kind {
            EntityKind::Dimension(dm) if matches!(dm.kind, DimKind::Ordinate { .. }) => Some(dm),
            _ => None,
        })
        .collect();
    assert!(!shown.is_empty());
    assert!(shown.iter().all(|dm| dm.defpt.xy().dist(Vec2::new(10.0, 0.0)) < 1e-9), "preview datum at the UCS origin: {shown:?}");
}

/// In a UCS moved and turned, QDIM's Ordinate mode measures along its axes (#5265): the same
/// geometry and position typed in it give the values, types and leader lengths they give in the
/// World UCS, in the preview and in the dimensions placed.
#[test]
fn qdim_ordinate_measures_along_the_axes_of_a_turned_ucs() {
    let ordinates = |s: &Session, kinds: Vec<EntityKind>| -> Vec<(String, bool, i64)> {
        let one = |k: &EntityKind| match k {
            EntityKind::Dimension(dm) => match dm.kind {
                DimKind::Ordinate { x_type, .. } => {
                    let value = cadcraft_engine::render::dimension_in(s.doc().unwrap(), dm).value;
                    (value, x_type, (dm.p13.xy().dist(dm.p14.xy()) * 1e6).round() as i64)
                }
                other => panic!("not an ordinate dimension: {other:?}"),
            },
            other => panic!("not a dimension: {other:?}"),
        };
        kinds.iter().map(one).collect()
    };
    // The leaders run along the UCS Y axis, then, with the position beside the geometry, along X.
    // The first and the last point share their x: the leader starts at the one nearer the position.
    for (at, count, first) in [(Vec2::new(5.0, 40.0), 3, 31.0), (Vec2::new(90.0, 6.0), 4, 87.0)] {
        let run = |deg: Option<f64>| {
            let mut s = Session::new();
            if let Some(deg) = deg {
                s.execute("ucs", &json!({ "option": "origin", "origin": [10, 7] })).unwrap();
                s.execute("ucs", &json!({ "option": "z", "angle": deg })).unwrap();
            }
            s.script("line 3,2 25,11 60,4 3,9\n\n").unwrap();
            let before = s.doc().unwrap().model.iter().count();
            s.cmdline("qdim").unwrap();
            s.script("all\n\no\n").unwrap();
            let shown = s.preview(s.input_ucs().to_wcs(at)).into_iter().map(|e| e.kind).collect();
            let shown = ordinates(&s, shown);
            s.script(&format!("{},{}\n", at.x, at.y)).unwrap();
            assert!(s.running.is_none(), "{}", s.prompt_text());
            let placed = ordinates(&s, s.doc().unwrap().model.iter().skip(before).map(|e| e.kind.clone()).collect());
            assert_eq!(shown, placed, "{deg:?}");
            placed
        };
        let world = run(None);
        assert_eq!(world.len(), count);
        assert_eq!(world[0].2, (first * 1e6) as i64, "leader length");
        for deg in [30.0, 90.0] {
            assert_eq!(run(Some(deg)), world, "{deg} degrees");
        }
    }
}

/// Issue #5584: of two corners above each other the extension line starts at the one nearer the
/// dimension line, whichever comes first in the object.
#[test]
fn extension_lines_start_at_the_points_nearest_the_dimension_line() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [30, 100] })).unwrap();
    let hs = [s.doc().unwrap().model.iter().next().unwrap().handle.hex()];
    for mode in ["continuous", "staggered", "baseline"] {
        for (at, from, to) in [
            ([15.0, 120.0], Vec2::new(0.0, 100.0), Vec2::new(30.0, 100.0)),
            ([15.0, -20.0], Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0)),
            ([50.0, 50.0], Vec2::new(30.0, 0.0), Vec2::new(30.0, 100.0)),
            ([-20.0, 50.0], Vec2::new(0.0, 0.0), Vec2::new(0.0, 100.0)),
        ] {
            let r = s.execute("qdim", &json!({ "handles": hs, "at": at, "mode": mode })).unwrap();
            let got: Vec<_> = dims(&s, &r).iter().map(|d| (d.p13.xy(), d.p14.xy())).collect();
            assert_eq!(got, [(from, to)], "{mode} at {at:?}");
        }
    }
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [15, 120], "mode": "ordinate" })).unwrap();
    let got: Vec<_> = dims(&s, &r).iter().map(|d| d.p13.xy()).collect();
    assert_eq!(got, [Vec2::new(0.0, 100.0), Vec2::new(30.0, 100.0)], "leaders of ordinate dimensions");
}

/// A datum point picked at a corner away from the dimension line still names that corner's column.
#[test]
fn a_baseline_datum_far_from_the_dimension_line_keeps_its_column() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [0, 100]] })).unwrap();
    s.execute("line", &json!({ "points": [[30, 20], [60, 20]] })).unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    let r = s.execute("qdim", &json!({ "handles": hs, "at": [15, 120], "mode": "baseline", "datum": [0, 0] })).unwrap();
    let got: Vec<_> = dims(&s, &r).iter().map(|d| (d.p13.xy(), d.p14.x)).collect();
    assert_eq!(got, [(Vec2::new(0.0, 100.0), 30.0), (Vec2::new(0.0, 100.0), 60.0)]);
}

/// Points in tiny steps join only with the first of them, on either side of the dimension line.
#[test]
fn a_row_of_tiny_steps_does_not_join_into_one_point() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [7.5e-10, 1]] })).unwrap();
    let hs = [s.doc().unwrap().model.iter().next().unwrap().handle.hex()];
    for y in [3, -3] {
        let r = s.execute("qdim", &json!({ "handles": hs, "at": [0, y], "vertical": false, "add": [[1.5e-9, 2]] })).unwrap();
        assert_eq!(dims(&s, &r).len(), 1, "line position at y = {y}");
    }
    // The datum is the second point, which joined the first one and not the third.
    let p = json!({ "handles": hs, "at": [15, 3], "vertical": false, "mode": "baseline", "datum": [7.5e-10, 1], "add": [[1.4e-9, -10], [30, 0]] });
    let r = s.execute("qdim", &p).unwrap();
    assert!(dims(&s, &r).iter().all(|d| d.p13.y == 1.0), "the baseline starts at the datum's column");
}
