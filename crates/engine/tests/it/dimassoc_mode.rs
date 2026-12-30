//! DIMASSOC 1 creates dimension objects without coupling them to source geometry; 2 couples them.
use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// Read the single entity handle returned by a dimension command.
fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap()
}

/// Clone the asserted dimension so later edits can be compared with its previous state.
fn dimension(s: &Session, h: Handle) -> Dimension {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("expected dimension, got {other:?}"),
    }
}

/// Create a synthetic source line and return its first entity handle.
fn line(s: &mut Session, a: [i32; 2], b: [i32; 2]) -> Handle {
    let v = s.execute("line", &json!({"points": [a, b]})).unwrap();
    Handle::parse_hex(v["handles"][0].as_str().unwrap()).unwrap()
}

/// Set the drawing-wide associativity mode before creating the test dimensions.
fn mode(s: &mut Session, n: i32) {
    s.execute("setvar", &json!({"name": "DIMASSOC", "value": n})).unwrap();
}

/// Typed and JSON dimensions retain their mode through DXF, source edits, undo and redo.
#[test]
fn linear_dimensions_respect_the_mode_through_edits_and_dxf() {
    for n in [1, 2] {
        for typed in [false, true] {
            let mut s = Session::new();
            mode(&mut s, n);
            let source = line(&mut s, [0, 0], [10, 0]);
            let d = if typed {
                s.cmdline("dimlinear 0,0 10,0 5,4").unwrap();
                s.last_dim.unwrap()
            } else {
                handle(&s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 4]})).unwrap())
            };
            assert_eq!(dimension(&s, d).assoc.len(), if n == 2 { 2 } else { 0 }, "mode{n}, typed{typed}");
            let saved = cadcraft_io::write_dxf(s.doc().unwrap());
            let has_link = saved.lines().any(|l| l.trim() == "DIMASSOC");
            assert_eq!(has_link, n == 2, "mode{n}: only associative dimensions save a DIMASSOC object");
            let mut reopened = Session::new();
            reopened.open_drawing(cadcraft_io::read_dxf(saved.as_bytes()).unwrap(), "roundtrip.dxf", None);
            for session in [&mut s, &mut reopened] {
                session.execute("properties.set", &json!({"handles": [source.hex()], "end": [15, 0]})).unwrap();
                let edited = dimension(session, d);
                assert_eq!(edited.p14.x, if n == 2 { 15.0 } else { 10.0 });
                assert_eq!(cadcraft_engine::render::dimension_in(session.doc().unwrap(), &edited).measurement, if n == 2 { 15.0 } else { 10.0 });
                session.undo().unwrap();
                assert_eq!(dimension(session, d).p14.x, 10.0);
                session.redo().unwrap();
                assert_eq!(dimension(session, d).p14.x, edited.p14.x);
            }
        }
    }
}

/// Continue, Baseline and Quick Dimension attach source links only in mode 2.
#[test]
fn indexed_chains_and_qdim_respect_the_mode() {
    for n in [1, 2] {
        for cmd in ["dimcontinue", "dimbaseline", "qdim"] {
            let mut s = Session::new();
            mode(&mut s, n);
            let source = line(&mut s, [0, 0], [10, 0]);
            s.execute("point", &json!({"at": [20, 0]})).unwrap();
            s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 4]})).unwrap();
            let params = if cmd == "qdim" { json!({"handles": [source.hex()], "at": [5, 6]}) } else { json!({"points": [[20, 0]]}) };
            let out = s.execute(cmd, &params).unwrap();
            let hs = out["handles"].as_array().unwrap();
            assert!(!hs.is_empty());
            for h in hs {
                let d = dimension(&s, Handle::parse_hex(h.as_str().unwrap()).unwrap());
                assert_eq!(d.assoc.len(), if n == 2 { 2 } else { 0 }, "mode{n}, {cmd}");
            }
        }
    }
}

/// Even explicitly selected angular source lines produce associations only in mode 2.
#[test]
fn explicit_angular_links_respect_the_mode() {
    for n in [1, 2] {
        let mut s = Session::new();
        mode(&mut s, n);
        let a = line(&mut s, [0, 0], [10, 0]);
        let b = line(&mut s, [0, 0], [0, 10]);
        let d = handle(&s.execute("dimangular", &json!({"lines": [a.hex(), b.hex()], "at": [4, 4]})).unwrap());
        assert_eq!(dimension(&s, d).assoc.len(), if n == 2 { 4 } else { 0 });
    }
}

/// Changing the creation mode preserves old links and does not disable explicit reassociation.
#[test]
fn mode_change_keeps_existing_links_and_allows_explicit_reassociation() {
    let mut s = Session::new();
    let source = line(&mut s, [0, 0], [10, 0]);
    let params = json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 4]});
    let existing = handle(&s.execute("dimlinear", &params).unwrap());
    mode(&mut s, 1);
    let new = handle(&s.execute("dimlinear", &params).unwrap());
    assert_eq!(dimension(&s, existing).assoc.len(), 2);
    assert!(dimension(&s, new).assoc.is_empty());
    s.execute("dimreassociate", &json!({"handles": [new.hex()]})).unwrap();
    assert_eq!(dimension(&s, new).assoc.len(), 2);
    s.execute("properties.set", &json!({"handles": [source.hex()], "end": [15, 0]})).unwrap();
    assert_eq!(dimension(&s, existing).p14.x, 15.0);
    assert_eq!(dimension(&s, new).p14.x, 15.0);
}

/// Picking a polyline arc must not attach the radius to an unrelated arc on the same circle.
#[test]
fn polyline_radius_does_not_follow_a_coincident_arc() {
    let mut s = Session::new();
    mode(&mut s, 2);
    s.script("pline 0,0 A CE 5,0 10,0\n\narc.sca 10,0 5,0 180\n").unwrap();
    let upper = s.doc().unwrap().model.last().unwrap();
    assert!(matches!(&upper.kind, EntityKind::Arc(_)));
    let upper = upper.handle;

    s.script("dimradius 5,-5 5,-8\n").unwrap();
    let h = s.last_dim.expect("the lower polyline arc should accept DIMRADIUS");
    let before = dimension(&s, h);

    s.execute("move", &json!({"handles": [upper.hex()], "delta": [20, 0]})).unwrap();
    let after = dimension(&s, h);
    assert_eq!((after.defpt, after.p15), (before.defpt, before.p15), "moving only the upper arc must not move the lower radius dimension");
    assert!(!after.assoc.iter().any(|link| link.handle == upper), "the radius dimension must not link to the upper arc");
}

/// The other radial entry points must also distinguish a polyline arc from a standalone arc.
#[test]
fn radial_commands_do_not_link_polyline_arcs_to_standalone_arcs() {
    for (cmd, typed_input) in [("dimradius", None), ("dimdiameter", Some("5,-5 5,-8")), ("dimjogged", Some("5,-5 3,-2 5,-8 4,-4"))] {
        let mut s = Session::new();
        mode(&mut s, 2);
        s.script("pline 0,0 A CE 5,0 10,0\n\n").unwrap();
        let lower = s.doc().unwrap().model.last().unwrap().handle;
        s.script("arc.sca 10,0 5,0 180\n").unwrap();
        let upper = s.doc().unwrap().model.last().unwrap().handle;

        if let Some(input) = typed_input {
            s.script(&format!("{cmd} {input}\n")).unwrap();
            assert!(!dimension(&s, s.last_dim.unwrap()).assoc.iter().any(|link| link.handle == upper), "typed {cmd}");
        }
        let from_polyline = handle(&s.execute(cmd, &json!({"handle": lower.hex(), "at": [5, -8], "centerOverride": [3, -2]})).unwrap());
        assert!(!dimension(&s, from_polyline).assoc.iter().any(|link| link.handle == upper), "JSON {cmd}");
        let from_arc = handle(&s.execute(cmd, &json!({"handle": upper.hex(), "at": [5, 8], "centerOverride": [3, 2]})).unwrap());
        assert!(dimension(&s, from_arc).assoc.iter().any(|link| link.handle == upper), "standalone arc {cmd}");
    }
}

/// ROTATE and MIRROR of an arc or circle with its radius or diameter dimension keep the arrows on
/// the curve in the turned direction, and the dimension still follows the curve afterwards.
#[test]
fn radial_dimensions_turn_with_their_curve() {
    let curves = [("arc", json!({"center": [0, 0], "radius": 100, "start": 0, "end": 90})), ("circle", json!({"center": [0, 0], "radius": 100}))];
    let tip = Vec2::new(130.0, 110.0).normalized() * 100.0;
    // About the centre of the curve, where a circle itself does not change, and about another point.
    let edits = [
        ("rotate", json!({"base": [0, 0], "angle": 90})),
        ("rotate", json!({"base": [300, 0], "angle": 90})),
        // About the tip of the arrow, which stays where it is.
        ("rotate", json!({"base": [tip.x, tip.y], "angle": 90})),
        ("mirror", json!({"p1": [200, 0], "p2": [200, 10], "erase": true})),
    ];
    for (curve, shape) in &curves {
        for dim in ["dimradius", "dimdiameter"] {
            for (edit, how) in &edits {
                let what = format!("{curve}, {dim}, {edit} {how}");
                let mut s = Session::new();
                mode(&mut s, 2);
                let source = handle(&s.execute(curve, shape).unwrap());
                let d = handle(&s.execute(dim, &json!({"handle": source.hex(), "at": [130, 110]})).unwrap());
                let before = dimension(&s, d);
                let mut params = how.clone();
                params["handles"] = json!([source.hex(), d.hex()]);
                s.execute(edit, &params).unwrap();
                let turned = dimension(&s, d);
                // The arrow points to the text, as before the edit.
                let gap = |d: &Dimension| d.text_mid.xy().dist(d.p15.xy());
                assert!((gap(&turned) - gap(&before)).abs() < 1e-6, "{what}: the arrow stayed behind: {turned:?}");
                s.execute("scale", &json!({"handles": [source.hex()], "base": [0, 0], "factor": 2})).unwrap();
                assert!((dimension(&s, d).measurement - 2.0 * before.measurement).abs() < 1e-6, "{what}: no longer follows the {curve}");
            }
        }
    }
}

/// A rounded corner between two walls: the arc of radius 100 runs from (900, 0) to (1000, 100).
fn rounded_corner(s: &mut Session) -> Handle {
    let corner = (std::f64::consts::PI / 8.0).tan();
    handle(&s.execute("pline", &json!({"vertices": [[0, 500], [0, 0], {"p": [900, 0], "bulge": corner}, [1000, 100], [1000, 800]]})).unwrap())
}

/// #3744: a radius, diameter or jogged dimension of a polyline's arc segment follows the polyline
/// when it changes, with undo and after a round trip through DXF and DWG.
#[test]
fn radial_dimensions_follow_a_polyline_arc() {
    cadcraft_io::dwg_worker::allow_in_process();
    for (cmd, typed) in [("dimradius", "960,20 1200,-200"), ("dimdiameter", "960,20 1200,-200"), ("dimjogged", "960,20 700,200 1200,-200 1100,-100")]
    {
        for by_pick in [false, true] {
            let what = format!("{cmd}, picked: {by_pick}");
            let mut s = Session::new();
            mode(&mut s, 2);
            let pl = rounded_corner(&mut s);
            let d = if by_pick {
                s.script(&format!("{cmd} {typed}\n")).unwrap();
                s.last_dim.unwrap()
            } else {
                handle(&s.execute(cmd, &json!({"handle": pl.hex(), "at": [1200, -200], "centerOverride": [700, 200]})).unwrap())
            };
            let before = dimension(&s, d);
            let double = json!({"handles": [pl.hex()], "base": [0, 0], "factor": 2});
            s.execute("scale", &double).unwrap();
            let after = dimension(&s, d);
            assert!((after.measurement - 2.0 * before.measurement).abs() < 1e-6, "{what}: {after:?}");
            assert!(after.p15.xy().dist(before.p15.xy() * 2.0) < 1e-6, "{what}: the arrow is not on the arc: {after:?}");
            s.undo().unwrap();
            assert_eq!(dimension(&s, d).p15, before.p15, "{what}: undo");

            for name in ["arc.dxf", "arc.dwg"] {
                let bytes = cadcraft_io::write(s.doc().unwrap(), name).unwrap();
                let mut s = Session::new();
                s.open_drawing(cadcraft_io::read(&bytes, name).unwrap(), name, None);
                s.execute("scale", &double).unwrap();
                assert!((dimension(&s, d).measurement - 2.0 * before.measurement).abs() < 1e-6, "{what}: no longer follows after {name}");
            }
        }
    }
}

/// The dimension stays on its arc when an edit gives the vertices of the polyline other numbers,
/// or leaves only a part of the polyline, and still follows the arc afterwards.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_the_polyline_is_renumbered() {
    let edits = [
        ("fillet", json!({"p1": [0, 250], "p2": [400, 0], "radius": 50})),
        ("reverse", json!({})),
        ("rotate", json!({"base": [0, 0], "angle": 90})),
        ("mirror", json!({"p1": [0, 0], "p2": [0, 10], "erase": true})),
        ("break", json!({"p1": [200, 0], "p2": [500, 0]})),
    ];
    for (edit, how) in &edits {
        let mut s = Session::new();
        mode(&mut s, 2);
        let pl = rounded_corner(&mut s);
        let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "at": [1200, -200]})).unwrap());
        let before = dimension(&s, d);
        let mut params = how.clone();
        params["handles"] = json!([pl.hex(), d.hex()]);
        for key in ["handle", "h1", "h2"] {
            params[key] = json!(pl.hex());
        }
        if let Err(e) = s.execute(edit, &params) {
            panic!("{edit}: {e}");
        }
        let link = dimension(&s, d).assoc.first().map(|a| a.handle).unwrap_or_else(|| panic!("{edit}: the link was dropped"));
        assert!((dimension(&s, d).measurement - before.measurement).abs() < 1e-6, "{edit}: moved to another arc");
        s.execute("scale", &json!({"handles": [link.hex()], "base": [0, 0], "factor": 2})).unwrap();
        assert!((dimension(&s, d).measurement - 2.0 * before.measurement).abs() < 1e-6, "{edit}: no longer follows the arc");
    }
}

/// A polyline mirrored onto its own vertices takes the dimension of its arc along.
#[test]
fn a_radius_dimension_follows_a_symmetric_polyline() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let outline = json!({"vertices": [{"p": [-10, -10], "bulge": 1}, [10, -10], [10, 10], [-10, 10]], "closed": true});
    let pl = handle(&s.execute("pline", &outline).unwrap());
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [0, -20], "at": [0, -25]})).unwrap());
    let before = dimension(&s, d);
    s.execute("mirror", &json!({"handles": [pl.hex()], "p1": [0, 0], "p2": [10, 0], "erase": true})).unwrap();
    let after = dimension(&s, d);
    assert!(!after.assoc.is_empty() && after.defpt.y > 0.0 && before.defpt.y < 0.0, "{after:?}");
}

/// A closed slot turned onto itself looks as before, and so does its dimension.
#[test]
fn a_radius_dimension_stays_when_the_outline_is_turned_onto_itself() {
    let edits = [("rotate", json!({"base": [0, 0], "angle": 180})), ("mirror", json!({"p1": [0, -1], "p2": [0, 1], "erase": true}))];
    for (edit, mut params) in edits {
        let mut s = Session::new();
        mode(&mut s, 2);
        let slot = json!({"vertices": [{"p": [-20, 5], "bulge": 1}, [-20, -5], {"p": [20, -5], "bulge": 1}, [20, 5]], "closed": true});
        let pl = handle(&s.execute("pline", &slot).unwrap());
        let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [-25, 0], "at": [-30, 0]})).unwrap());
        let before = dimension(&s, d);
        params["handles"] = json!([pl.hex()]);
        s.execute(edit, &params).unwrap();
        let after = dimension(&s, d);
        assert!(!after.assoc.is_empty() && after.p15.xy().dist(before.p15.xy()) < 1e-6, "{edit}: {after:?}");
    }
}

/// Coordinates of a survey are millions of units, and an edit there may move a point by a few.
#[test]
fn a_radius_dimension_turns_with_its_arc_at_survey_coordinates() {
    let (x, y) = (5e6, 4e6);
    let arcs = [
        ("arc", json!({"center": [x + 5.0, y], "radius": 5, "start": 180, "end": 360})),
        ("pline", json!({"vertices": [{"p": [x, y], "bulge": 1}, [x + 10.0, y], [x + 10.0, y + 30.0]]})),
    ];
    for (curve, shape) in arcs {
        let mut s = Session::new();
        mode(&mut s, 2);
        let source = handle(&s.execute(curve, &shape).unwrap());
        let d = handle(&s.execute("dimradius", &json!({"handle": source.hex(), "point": [x + 5.0, y - 5.0], "at": [x + 5.0, y - 9.0]})).unwrap());
        s.execute("rotate", &json!({"handles": [source.hex(), d.hex()], "base": [x, y], "angle": 37})).unwrap();
        let after = dimension(&s, d);
        let (to_tip, to_text) = (after.p15.xy() - after.defpt.xy(), after.text_mid.xy() - after.defpt.xy());
        assert!(!after.assoc.is_empty() && to_tip.normalized().dist(to_text.normalized()) < 1e-3, "{curve}: the arrow stayed behind: {after:?}");
    }
}

/// FILLET across a side of a closed polyline numbers its vertices from the first picked side. The
/// dimension of another arc stays on it, and the one of the replaced arc shows the new radius.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_another_corner_is_filleted() {
    let quarter = (std::f64::consts::PI / 8.0).tan();
    let corners = [
        json!([42, 2]),
        json!({"p": [42, 15], "bulge": quarter}),
        json!([37, 20]),
        json!([0, 20]),
        json!([0, 0]),
        json!({"p": [40, 0], "bulge": quarter}),
    ];
    for first in 0..corners.len() {
        let mut vertices = corners.to_vec();
        vertices.rotate_left(first);
        let mut s = Session::new();
        mode(&mut s, 2);
        let pl = handle(&s.execute("pline", &json!({"vertices": vertices, "closed": true})).unwrap());
        let radius =
            |s: &mut Session, on: [f64; 2]| handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": on, "at": [60, 10]})).unwrap());
        let (kept, replaced) = (radius(&mut s, [40.5, 18.5]), radius(&mut s, [41.4, 0.6]));
        let before = dimension(&s, kept);
        s.execute("fillet", &json!({"h1": pl.hex(), "h2": pl.hex(), "p1": [20, 0], "p2": [42, 10], "radius": 3})).unwrap();
        let (after, new) = (dimension(&s, kept), dimension(&s, replaced));
        assert!(!after.assoc.is_empty() && !new.assoc.is_empty(), "from vertex {first}: {after:?} {new:?}");
        assert!(after.defpt.xy().dist(before.defpt.xy()) < 1e-6 && after.p15.xy().dist(before.p15.xy()) < 1e-6, "from vertex {first}: {after:?}");
        assert!((new.defpt.xy().dist(new.p15.xy()) - 3.0).abs() < 1e-6, "from vertex {first}: {new:?}");
    }
}

/// Moving vertices keeps the dimension on its own arc, also when another arc comes to lie where
/// its arc was.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_another_arc_takes_its_place() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let vertices = json!([{"p": [0, 0], "bulge": 1}, [10, 0], {"p": [0, 20], "bulge": 1}, [10, 20], [30, 100]]);
    let pl = handle(&s.execute("pline", &json!({"vertices": vertices})).unwrap());
    let dim = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [5, -5], "at": [5, -8]})).unwrap());
    s.execute("stretch", &json!({"handles": [pl.hex()], "window": [[-1, -1], [11, 21]], "delta": [0, -20]})).unwrap();
    let dm = dimension(&s, dim);
    assert!(!dm.assoc.is_empty() && dm.p15.xy().dist(Vec2::new(5.0, -25.0)) < 1e-6, "{dm:?}");
}

/// An outline turned onto its own vertices, with its arcs on other sides than before, takes each
/// dimension along with its arc.
#[test]
fn radius_dimensions_stay_on_their_arcs_when_a_square_is_turned_a_quarter() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let square = json!([{"p": [-10, -10], "bulge": 1}, {"p": [10, -10], "bulge": 1}, [10, 10], [-10, 10]]);
    let pl = handle(&s.execute("pline", &json!({"vertices": square, "closed": true})).unwrap());
    let dims = [[0, -20], [20, 0]].map(|on| handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": on, "at": on})).unwrap()));
    s.execute("rotate", &json!({"handles": [pl.hex()], "base": [0, 0], "angle": 90})).unwrap();
    for (d, center) in dims.into_iter().zip([[10.0, 0.0], [0.0, 10.0]]) {
        let dm = dimension(&s, d);
        assert!(!dm.assoc.is_empty() && dm.defpt.xy().dist(Vec2::new(center[0], center[1])) < 1e-6, "{dm:?}");
    }
}

/// Moving three of four vertices, two of them onto the other two, is not taken for the
/// renumbering of a FILLET.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_three_vertices_move() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let vertices = json!([{"p": [0, 0], "bulge": 1}, [10, 0], [0, 20], [10, 20]]);
    let pl = handle(&s.execute("pline", &json!({"vertices": vertices, "closed": true})).unwrap());
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [5, -5], "at": [5, -8]})).unwrap());
    let around = json!([[-1, -1], [11, -1], [1, 21], [-1, 21]]);
    s.execute("stretch", &json!({"handles": [pl.hex()], "polygon": around, "delta": [0, 20]})).unwrap();
    let dm = dimension(&s, d);
    assert!(!dm.assoc.is_empty() && dm.defpt.xy().dist(Vec2::new(5.0, 20.0)) < 1e-6, "{dm:?}");
}

/// REVERSE of an outline drawn there and back gives every vertex its old place again, but not
/// every arc.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_a_line_drawn_back_is_reversed() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let pl = handle(&s.execute("pline", &json!({"vertices": [{"p": [0, 0], "bulge": 1}, [10, 0], [0, 0]]})).unwrap());
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [5, -5], "at": [5, -8]})).unwrap());
    s.execute("reverse", &json!({"handles": [pl.hex()]})).unwrap();
    s.execute("move", &json!({"handles": [pl.hex()], "delta": [3, 0]})).unwrap();
    let dm = dimension(&s, d);
    assert!(!dm.assoc.is_empty() && dm.defpt.xy().dist(Vec2::new(8.0, 0.0)) < 1e-6, "{dm:?}");
}

/// When BREAK leaves both ends of an arc, the dimension goes with the end its arrow is on.
#[test]
fn a_radius_dimension_goes_with_the_piece_under_its_arrow() {
    // The arc is the lower half of a circle, cut to the left of the middle and to the right of it.
    for (arrow, cut) in [([18.5, -3.5], [[10.7, -2.5], [12.5, -4.3]]), ([11.5, -3.5], [[17.5, -4.3], [19.3, -2.5]])] {
        let mut s = Session::new();
        mode(&mut s, 2);
        let pl = handle(&s.execute("pline", &json!({"vertices": [{"p": [10, 0], "bulge": 1}, [20, 0]]})).unwrap());
        let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": arrow, "at": [15, -20]})).unwrap());
        let tip = dimension(&s, d).p15.xy();
        s.execute("break", &json!({"handle": pl.hex(), "p1": cut[0], "p2": cut[1]})).unwrap();
        let links = dimension(&s, d).assoc;
        let on = s.doc().unwrap().entity(links.first().expect("still attached").handle).unwrap().kind.clone();
        let EntityKind::LwPolyline(piece) = on else { panic!("{on:?}") };
        let (from, to) = (piece.vertices[0].p, piece.vertices[piece.vertices.len() - 1].p);
        assert!((from.x.min(to.x)..=from.x.max(to.x)).contains(&tip.x), "the arrow at {tip:?} is not on the piece {from:?} to {to:?}");
    }
}

/// A dimension whose arc is cut off stays where it is and is no longer attached, instead of
/// moving to another arc of the polyline.
#[test]
fn a_radius_dimension_is_released_when_its_arc_is_removed() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let pl = handle(
        &s.execute(
            "pline",
            &json!({"vertices": [[0, 0], {"p": [100, 0], "bulge": 1}, [100, 50], {"p": [0, 50], "bulge": -1}, [0, 200], [300, 200]]}),
        )
        .unwrap(),
    );
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [125, 25], "at": [160, 25]})).unwrap());
    let before = dimension(&s, d);
    assert!(!before.assoc.is_empty());
    s.execute("break", &json!({"handle": pl.hex(), "p1": [0, 0], "p2": [50, 50]})).unwrap();
    let after = dimension(&s, d);
    assert!(after.assoc.is_empty(), "{after:?}");
    assert_eq!((after.defpt, after.p15), (before.defpt, before.p15));
}

/// The same when an earlier cut of the same TRIM already gave the arc another number.
#[test]
fn a_radius_dimension_is_released_when_the_second_cut_removes_its_arc() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let pl = handle(&s.execute("pline", &json!({"vertices": [[0, 0], {"p": [10, 0], "bulge": 1}, {"p": [20, 0], "bulge": 1}, [60, 0]]})).unwrap());
    let edges = [line(&mut s, [10, 5], [10, -10]).hex(), line(&mut s, [20, 5], [20, -10]).hex()];
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [15, -5], "at": [15, -10]})).unwrap());
    let before = dimension(&s, d);
    s.execute("trim", &json!({"fence": [[5, 2], [5, -2], [15, -2], [15, -8]], "edges": edges})).unwrap();
    let after = dimension(&s, d);
    assert!(after.assoc.is_empty(), "{after:?}");
    assert_eq!((after.defpt, after.p15), (before.defpt, before.p15));
}

/// A diameter dimension with one end dragged off its place does not follow the circle as a chord.
#[test]
fn a_dragged_end_of_a_diameter_dimension_is_released() {
    // The upper end is dragged a quarter turn, and by a small angle of a very large circle.
    for (radius, angle) in [(5.0, 0.0), (1e6, std::f64::consts::FRAC_PI_2 + 4e-5)] {
        let mut s = Session::new();
        mode(&mut s, 2);
        let c = handle(&s.execute("circle", &json!({"center": [0, 0], "radius": radius})).unwrap());
        let d = handle(&s.execute("dimdiameter", &json!({"handle": c.hex(), "at": [0, -2.0 * radius]})).unwrap());
        let end = dimension(&s, d).defpt;
        let to = Vec2::from_angle(angle) * radius;
        s.execute("grip.stretch", &json!({"handle": d.hex(), "index": 2, "to": [to.x, to.y]})).unwrap();
        assert!(dimension(&s, d).defpt != end, "the grip moves that end");
        s.execute("scale", &json!({"handles": [c.hex()], "base": [0, 0], "factor": 2})).unwrap();
        let links = dimension(&s, d).assoc;
        assert!(links.iter().all(|a| a.point != "defpt"), "{radius}: {links:?}");
    }
}

/// Nor does it move to another arc of the polyline on the circle of the removed one.
#[test]
fn a_radius_dimension_does_not_move_to_the_opposite_arc_of_its_circle() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let quarter = (std::f64::consts::PI / 8.0).tan();
    let vertices = json!([{"p": [10, 0], "bulge": quarter}, [0, 10], {"p": [-10, 0], "bulge": quarter}, [0, -10]]);
    let pl = handle(&s.execute("pline", &json!({ "vertices": vertices })).unwrap());
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": [7, 7], "at": [12, 12]})).unwrap());
    assert!(!dimension(&s, d).assoc.is_empty());
    s.execute("break", &json!({"handle": pl.hex(), "p1": [10, 0], "p2": [0, 10]})).unwrap();
    assert!(dimension(&s, d).assoc.is_empty(), "{:?}", dimension(&s, d).assoc);
}

/// DIMREASSOCIATE attaches a radius dimension to the polyline arc its arrow is on, before a
/// standalone arc that only continues the same circle.
#[test]
fn a_radius_dimension_is_reattached_to_the_arc_under_its_arrow() {
    let mut s = Session::new();
    mode(&mut s, 2);
    // The rest of the circle of the rounded corner.
    let rest = handle(&s.execute("arc", &json!({"center": [900, 100], "radius": 100, "start": 0, "end": 270})).unwrap());
    let pl = rounded_corner(&mut s);
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "at": [1200, -200]})).unwrap());
    s.execute("dimdisassociate", &json!({"handles": [d.hex()]})).unwrap();
    assert!(dimension(&s, d).assoc.is_empty());
    s.execute("dimreassociate", &json!({"handles": [d.hex()]})).unwrap();
    let links = dimension(&s, d).assoc;
    assert!(!links.is_empty() && links.iter().all(|a| a.handle == pl && a.handle != rest), "{links:?}");
}

/// Check that each dimension in `dims` still shows the arc it did, and follows it afterwards.
fn stay_on_their_arcs(s: &mut Session, dims: &[(Handle, Dimension)], what: &str) {
    for (d, before) in dims {
        let after = dimension(s, *d);
        let same = after.defpt.xy().dist(before.defpt.xy()) < 1e-6 && after.p15.xy().dist(before.p15.xy()) < 1e-6;
        assert!(same, "{what}: moved to another arc: {after:?}");
        let source = after.assoc.first().unwrap_or_else(|| panic!("{what}: the link was dropped")).handle;
        s.execute("scale", &json!({"handles": [source.hex()], "base": [0, 0], "factor": 2})).unwrap();
        assert!((dimension(s, *d).measurement - 2.0 * before.measurement).abs() < 1e-6, "{what}: no longer follows the arc");
        s.undo().unwrap();
    }
}

/// A radius dimension of the arc of `pl` at `on`, and how it is now.
fn radius_at(s: &mut Session, pl: Handle, on: [f64; 2]) -> (Handle, Dimension) {
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "point": on, "at": on})).unwrap());
    (d, dimension(s, d))
}

/// FILLET that uses up a whole side, rounds two corners in one command or replaces the arc that
/// closes the polyline leaves the dimension of another arc on that arc.
#[test]
fn a_radius_dimension_stays_on_its_arc_when_a_fillet_keeps_the_vertex_count() {
    let b = (std::f64::consts::PI / 8.0).tan();
    let cases = [
        ("FILLET R 15 100,15 50,20\n", json!([{"p": [95, 0], "bulge": b}, [100, 5], [100, 20], [0, 20], [0, 0]]), [98.5355, 1.4645]),
        (
            "FILLET M R 20 100,50 50,100 50,100 0,50 \n",
            json!([[0, 0], {"p": [90, 0], "bulge": b}, [100, 10], [100, 90], [90, 100], [10, 100], [0, 90]]),
            [97.0711, 2.9289],
        ),
        (
            "FILLET R 20 P 100,30\n",
            json!([[100, 10], {"p": [100, 50], "bulge": b}, {"p": [60, 90], "bulge": b}, [-30, 0], {"p": [90, 0], "bulge": b}]),
            [-3.6396, 63.6396],
        ),
    ];
    for (script, vertices, on) in cases {
        let mut s = Session::new();
        mode(&mut s, 2);
        let pl = handle(&s.execute("pline", &json!({"vertices": vertices, "closed": true})).unwrap());
        let dims = [radius_at(&mut s, pl, on)];
        let old = s.doc().unwrap().entity(pl).unwrap().kind.clone();
        s.script(script).unwrap();
        assert!(s.doc().unwrap().entity(pl).unwrap().kind != old, "{script}: no fillet");
        stay_on_their_arcs(&mut s, &dims, script);
    }
}

/// CHAMFER of a whole polyline and then of one corner, in one command: both add vertices in front of
/// the dimensioned arc.
#[test]
fn a_radius_dimension_stays_on_its_arc_through_the_steps_of_one_chamfer() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let vertices = json!([[0, 5], [0, 0], [100, 0], {"p": [100, 100], "bulge": 1}, {"p": [120, 100], "bulge": 1}, [160, 100]]);
    let pl = handle(&s.execute("pline", &json!({ "vertices": vertices })).unwrap());
    let dims = [radius_at(&mut s, pl, [140.0, 80.0]), radius_at(&mut s, pl, [110.0, 90.0])];
    s.script("CHAMFER M D 10 10 P 50,0 D 2 2 0,3 50,0 \n").unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(pl).unwrap().kind else { panic!("no polyline") };
    assert_eq!(p.vertices.len(), 8, "both corners are cut");
    stay_on_their_arcs(&mut s, &dims, "CHAMFER");
}

/// PEDIT may give the vertices other numbers several times in one command, and take that back.
#[test]
fn radius_dimensions_stay_on_their_arcs_through_the_steps_of_one_pedit() {
    let scripts = [
        "PEDIT 5,0 R E M 80,10 X \n",
        "PEDIT 5,0 R E I 70,3 X \n",
        "PEDIT 5,0 R E I 70,3 X U E M 80,10 X \n",
        "PEDIT 5,0 R U E M 0,10 X \n",
        "PEDIT M 5,0  R \n",
        "PEDIT M 5,0  R U \n",
        // Break: the second arc goes to the piece split off, and comes back with Undo.
        "PEDIT 5,0 E N N B N G X \n",
        "PEDIT 5,0 E N N B N G X U R E M 80,10 X \n",
    ];
    for script in scripts {
        let mut s = Session::new();
        mode(&mut s, 2);
        let vertices = json!([[0, 0], {"p": [10, 0], "bulge": 1}, [20, 0], {"p": [40, 0], "bulge": 1}, [60, 0], [80, 0]]);
        let pl = handle(&s.execute("pline", &json!({ "vertices": vertices })).unwrap());
        let dims = [radius_at(&mut s, pl, [15.0, -5.0]), radius_at(&mut s, pl, [50.0, -10.0])];
        s.script(script).unwrap();
        stay_on_their_arcs(&mut s, &dims, script);
    }
}

/// PEDIT Join in front of the arc gives its vertices other numbers. Undo gives back the old ones, and
/// the joined polyline with the dimension of its own arc.
#[test]
fn radius_dimensions_stay_on_their_arcs_through_a_pedit_join_and_its_undo() {
    for undo in [false, true] {
        let mut s = Session::new();
        mode(&mut s, 2);
        let pl = handle(&s.execute("pline", &json!({"vertices": [[0, 0], {"p": [10, 0], "bulge": 1}, [20, 0], [40, 0]]})).unwrap());
        let front = handle(&s.execute("pline", &json!({"vertices": [[-60, 0], {"p": [-50, 0], "bulge": 1}, [-30, 0], [0, 0]]})).unwrap());
        let own = radius_at(&mut s, pl, [15.0, -5.0]);
        let joined = radius_at(&mut s, front, [-40.0, -10.0]);
        s.script(if undo { "PEDIT 5,0 J -15,0  U \n" } else { "PEDIT 5,0 J -15,0  \n" }).unwrap();
        assert_eq!(s.doc().unwrap().entity(front).is_some(), undo, "the front polyline is joined on, and comes back with Undo");
        stay_on_their_arcs(&mut s, &[own, joined], if undo { "Join, Undo" } else { "Join" });
    }
}

/// FILLET that joins another polyline on and drops the end with the arc releases the dimension; it
/// does not take an arc of the other polyline that gets the same number.
#[test]
fn a_radius_dimension_is_released_when_a_fillet_drops_its_end_of_the_polyline() {
    let mut s = Session::new();
    mode(&mut s, 2);
    let pl = handle(&s.execute("pline", &json!({"vertices": [{"p": [0, 0], "bulge": 1}, [10, 0], [20, 0], [50, 0]]})).unwrap());
    let other = handle(&s.execute("pline", &json!({"vertices": [{"p": [30, 50], "bulge": 1}, [30, 40], [30, -20]]})).unwrap());
    let (d, before) = radius_at(&mut s, pl, [5.0, -5.0]);
    let kept = radius_at(&mut s, other, [25.0, 45.0]);
    s.script("FILLET R 0 45,0 30,20\n").unwrap();
    stay_on_their_arcs(&mut s, &[kept], "the arc of the other polyline");
    let after = dimension(&s, d);
    assert!(after.assoc.is_empty(), "{after:?}");
    assert_eq!((after.defpt, after.p15), (before.defpt, before.p15));
}

/// The lower half of a circle of radius 5 and its radius dimension, as handles 100 and 101.
fn half_circle(s: &mut Session) -> (Handle, Handle) {
    mode(s, 2);
    let pl = handle(&s.execute("pline", &json!({"vertices": [{"p": [0, 0], "bulge": 1}, [10, 0]]})).unwrap());
    let d = handle(&s.execute("dimradius", &json!({"handle": pl.hex(), "at": [5, -8]})).unwrap());
    (pl, d)
}

/// EXPLODE of a turned block reference leaves the dimension on the arc of the piece.
#[test]
fn a_radius_dimension_follows_its_arc_out_of_a_turned_block() {
    for (reference, what) in [(json!({"rotation": 90}), "turned"), (json!({"scale": [-1, 1]}), "mirrored")] {
        let mut s = Session::new();
        let (pl, d) = half_circle(&mut s);
        s.execute("block", &json!({"name": "B", "handles": [pl.hex(), d.hex()], "base": [0, 0]})).unwrap();
        let mut insert = json!({"name": "B", "at": [30, 0]});
        insert.as_object_mut().unwrap().extend(reference.as_object().unwrap().clone());
        let insert = handle(&s.execute("insert", &insert).unwrap());
        s.execute("explode", &json!({"handles": [insert.hex()]})).unwrap();
        let of_kind = |s: &Session, dim: bool| {
            let found = |k: &EntityKind| if dim { matches!(k, EntityKind::Dimension(_)) } else { matches!(k, EntityKind::LwPolyline(_)) };
            s.doc().unwrap().model.iter().filter(|e| found(&e.kind)).last().unwrap().handle
        };
        let (arc, dim) = (of_kind(&s, false), of_kind(&s, true));
        let before = dimension(&s, dim);
        s.execute("scale", &json!({"handles": [arc.hex()], "base": [30, 0], "factor": 2})).unwrap();
        let after = dimension(&s, dim);
        assert!((after.measurement - 2.0 * before.measurement).abs() < 1e-6, "{what}: {before:?} {after:?}");
    }
}

/// PEDIT Join and JOIN take the dimension of an arc along, whichever polyline is picked first.
#[test]
fn a_radius_dimension_goes_into_the_joined_polyline() {
    for (cmd, arc_first) in [("pedit", true), ("pedit", false), ("join", true), ("join", false), ("multiple", false)] {
        let what = format!("{cmd}, arc first: {arc_first}");
        let mut s = Session::new();
        let (pl, d) = half_circle(&mut s);
        let line = handle(&s.execute("pline", &json!({"points": [[-10, 0], [0, 0]]})).unwrap());
        let (a, b) = if arc_first { (pl, line) } else { (line, pl) };
        match cmd {
            "pedit" => drop(s.execute("pedit", &json!({"handle": a.hex(), "option": "join", "join": [b.hex()]})).unwrap()),
            "join" => drop(s.execute("join", &json!({"handles": [a.hex(), b.hex()]})).unwrap()),
            _ => s.script("pedit m -5,0 1.4644661,-3.5355339  j 0  \n").unwrap(),
        }
        let left: Vec<Handle> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_))).map(|e| e.handle).collect();
        let [joined] = left[..] else { panic!("{what}: not joined: {left:?}") };
        s.execute("scale", &json!({"handles": [joined.hex()], "base": [0, 0], "factor": 2})).unwrap();
        let after = dimension(&s, d);
        assert!((after.measurement - 10.0).abs() < 1e-6, "{what}: {after:?}");
    }
}

/// Undo of a PEDIT Join leaves alone the dimension of an object that was picked but not joined.
#[test]
fn pedit_join_undo_keeps_a_later_change_to_an_object_it_did_not_take() {
    let mut s = Session::new();
    let (_, d) = half_circle(&mut s);
    for x in [-60, -50] {
        s.execute("pline", &json!({"points": [[x, 0], [x + 10, 0]]})).unwrap();
    }
    let lines = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_))).count();
    s.start("pedit").unwrap();
    for i in [
        Input::Point(Vec2::new(-55.0, 0.0)),
        Input::Keyword("Join".into()),
        Input::Point(Vec2::new(-45.0, 0.0)),
        Input::Point(Vec2::new(1.4644661, -3.5355339)),
        Input::Enter,
    ] {
        s.input(i).unwrap();
    }
    assert_eq!(lines(&s), 2, "two are joined and the arc is not");
    s.execute("dimdisassociate", &json!({"handles": [d.hex()]})).unwrap();
    s.input(Input::Keyword("Undo".into())).unwrap();
    assert_eq!(lines(&s), 3, "the join is undone");
    assert!(dimension(&s, d).assoc.is_empty(), "{:?}", dimension(&s, d).assoc);
}

/// Nor does Undo take back a later change to a dimension that the undone step did change: of an
/// arc that went into the polyline, or of one of the polyline's own.
#[test]
fn pedit_undo_keeps_a_later_change_to_a_dimension_the_step_changed() {
    for join in [true, false] {
        let mut s = Session::new();
        let (pl, d) = half_circle(&mut s);
        let line = handle(&s.execute("pline", &json!({"points": [[-10, 0], [0, 0]]})).unwrap());
        s.start("pedit").unwrap();
        let steps = if join {
            vec![Input::Point(Vec2::new(-5.0, 0.0)), Input::Keyword("Join".into()), Input::Point(Vec2::new(1.4644661, -3.5355339)), Input::Enter]
        } else {
            // The line goes in front of the arc, so the join gives the arc another number.
            vec![Input::Point(Vec2::new(1.4644661, -3.5355339)), Input::Keyword("Join".into()), Input::Point(Vec2::new(-5.0, 0.0)), Input::Enter]
        };
        for i in steps {
            s.input(i).unwrap();
        }
        assert!(s.doc().unwrap().entity(if join { pl } else { line }).is_none(), "joined: {join}");
        s.execute("dimdisassociate", &json!({"handles": [d.hex()]})).unwrap();
        s.input(Input::Keyword("Undo".into())).unwrap();
        assert!(s.doc().unwrap().entity(pl).is_some() && s.doc().unwrap().entity(line).is_some(), "the join is undone: {join}");
        assert!(dimension(&s, d).assoc.is_empty(), "joined on: {join}: {:?}", dimension(&s, d).assoc);
    }
}

/// Of two arcs lying on each other, the dimension of the one joined on can't tell which is its own,
/// so it is released; the dimension of the polyline that stays keeps its arc.
#[test]
fn a_radius_dimension_is_released_when_its_joined_arc_lies_on_another() {
    let mut s = Session::new();
    let (pl, own) = half_circle(&mut s);
    let back = handle(&s.execute("pline", &json!({"vertices": [[10, 0], {"p": [0, 0], "bulge": 1}, [10, 0]]})).unwrap());
    let (theirs, _) = radius_at(&mut s, back, [5.0, -5.0]);
    let before = dimension(&s, own).assoc;
    s.execute("pedit", &json!({"handle": pl.hex(), "option": "join", "join": [back.hex()]})).unwrap();
    assert!(s.doc().unwrap().entity(back).is_none(), "joined");
    assert_eq!(dimension(&s, own).assoc, before);
    assert!(dimension(&s, theirs).assoc.is_empty(), "{:?}", dimension(&s, theirs).assoc);
}

/// Edit a block in place with `add` in the working set.
fn edit_in_place(s: &mut Session, add: &[Handle]) {
    let c = handle(&s.execute("circle", &json!({"center": [100, 0], "radius": 1})).unwrap());
    s.execute("block", &json!({"name": "B", "base": [100, 0], "handles": [c.hex()]})).unwrap();
    let ins = handle(&s.execute("insert", &json!({"name": "B", "at": [100, 50]})).unwrap());
    s.execute("refedit", &json!({"handle": ins.hex()})).unwrap();
    s.execute("refset", &json!({"add": add.iter().map(|h| h.hex()).collect::<Vec<_>>()})).unwrap();
}

/// While a block is edited in place, JOIN of objects in the working set works though a dimension on
/// one of them is outside it.
#[test]
fn a_join_in_place_works_with_a_dimension_outside_the_working_set() {
    let mut s = Session::new();
    let (pl, _) = half_circle(&mut s);
    let line = handle(&s.execute("pline", &json!({"points": [[-10, 0], [0, 0]]})).unwrap());
    edit_in_place(&mut s, &[pl, line]);
    s.execute("join", &json!({"handles": [line.hex(), pl.hex()]})).unwrap();
    assert!(s.doc().unwrap().entity(pl).is_none(), "joined");
}

/// BREAK moves the links of a dimension, which would then measure what is left of the line: with
/// the dimension outside the working set the command is refused.
#[test]
fn a_break_in_place_is_refused_when_it_would_change_a_dimension_outside_the_working_set() {
    let mut s = Session::new();
    mode(&mut s, 2);
    s.execute("line", &json!({"points": [[0, 0], [100, 0]]})).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle;
    s.script("dimlinear 0,0 100,0 50,20 ").unwrap();
    let d = s.doc().unwrap().model.last().unwrap().handle;
    edit_in_place(&mut s, &[line]);
    let before = dimension(&s, d);
    assert!(before.assoc.iter().any(|a| a.handle == line), "{before:?}");
    let done = s.execute("break", &json!({"handle": line.hex(), "p1": [40, 0], "p2": [60, 0]}));
    assert!(done.is_err(), "{done:?}");
    assert_eq!(dimension(&s, d).measurement, before.measurement);
}

/// FILLET, CHAMFER and PEDIT Join are refused while a block is edited in place when they would
/// change the link of a dimension outside the working set that is on the polyline that stays. Its
/// arc is dropped here and the polyline ends with as many vertices as it had, so a link left as it
/// was would name the arc of the other polyline.
#[test]
fn a_corner_or_pedit_in_place_does_not_move_a_dimension_outside_the_working_set_to_another_arc() {
    let corner = json!([{"p": [30, 60], "bulge": 1}, [30, 40], [30, -20]]);
    let front = json!([{"p": [-30, 0], "bulge": 1}, [-10, 0], [0, 0]]);
    for (command, other) in
        [("FILLET R 0 45,0 30,20\n", &corner), ("CHAMFER D 0 0 45,0 30,20\n", &corner), ("PEDIT 15,0 J -5,0  E N S N N N G X \n", &front)]
    {
        for in_place in [false, true] {
            let what = format!("{command}, in place: {in_place}");
            let mut s = Session::new();
            mode(&mut s, 2);
            let pl = handle(&s.execute("pline", &json!({"vertices": [{"p": [0, 0], "bulge": 1}, [10, 0], [20, 0], [50, 0]]})).unwrap());
            let other = handle(&s.execute("pline", &json!({"vertices": other})).unwrap());
            let (d, before) = radius_at(&mut s, pl, [5.0, -5.0]);
            if in_place {
                edit_in_place(&mut s, &[pl, other]);
            }
            let _ = s.script(command);
            let after = dimension(&s, d);
            assert_eq!(after.measurement, before.measurement, "{what}: {after:?}");
            assert_eq!(s.doc().unwrap().entity(other).is_some(), in_place, "{what}: joined only outside REFEDIT");
            assert_eq!(after.assoc, if in_place { before.assoc } else { Vec::new() }, "{what}");
        }
    }
}

/// While a block is edited in place, PEDIT Join and its Undo leave the dimensions outside the
/// working set as they were, on the polyline that stays and on the one that goes into it.
#[test]
fn undo_of_a_pedit_join_in_place_keeps_the_links_outside_the_working_set() {
    let mut s = Session::new();
    let (pl, own) = half_circle(&mut s);
    let end = handle(&s.execute("pline", &json!({"vertices": [[10, 0], {"p": [20, 0], "bulge": 1}, [40, 0]]})).unwrap());
    let (theirs, _) = radius_at(&mut s, end, [30.0, -10.0]);
    let before = [own, theirs].map(|d| dimension(&s, d).assoc);
    edit_in_place(&mut s, &[pl, end]);
    s.start("pedit").unwrap();
    for i in [Input::Point(Vec2::new(1.4644661, -3.5355339)), Input::Keyword("Join".into()), Input::Point(Vec2::new(15.0, 0.0)), Input::Enter] {
        s.input(i).unwrap();
    }
    assert!(s.doc().unwrap().entity(end).is_none(), "joined");
    // The width shows that the command itself was not refused.
    for i in [Input::Keyword("Undo".into()), Input::Keyword("Width".into()), Input::Text("1".into()), Input::Enter] {
        s.input(i).unwrap();
    }
    let EntityKind::LwPolyline(p) = s.doc().unwrap().entity(pl).unwrap().kind.clone() else { panic!() };
    assert_eq!((p.vertices.len(), p.const_width), (2, 1.0), "{p:?}");
    assert!(s.doc().unwrap().entity(end).is_some(), "the join is undone");
    assert_eq!([own, theirs].map(|d| dimension(&s, d).assoc), before);
}
