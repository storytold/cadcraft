//! ALIGN takes the heights of its points.

use cadcraft_engine::doc::{EntityKind, Handle, Line, LwPolyline, RawTag, Space, Unknown};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
use cadcraft_engine::pointmod::{Axes, Frame};
use cadcraft_engine::snap;
use cadcraft_engine::{EnteredZ, Session};
use serde_json::{Value, json};

/// A line from 0,0,2 to 12,0,11.
fn sloping() -> (Session, String) {
    let mut s = Session::new();
    let l = Line { a: Vec3::new(0.0, 0.0, 2.0), b: Vec3::new(12.0, 0.0, 11.0) };
    let h = s.add_entity(EntityKind::Line(l)).unwrap().hex();
    (s, h)
}

fn ends(s: &Session) -> [Vec3; 2] {
    let EntityKind::Line(l) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    [l.a, l.b]
}

fn assert_ends(s: &Session, want: [[f64; 3]; 2], what: &str) {
    let got = ends(s);
    let same = got.iter().zip(want).all(|(p, w)| (*p - Vec3::new(w[0], w[1], w[2])).len() < 1e-9);
    assert!(same, "{what}: {got:?}, not {want:?}");
}

/// Moved by one pair, turned by two, and scaled as well: each source point lands on its
/// destination, at its height, from JSON and typed.
#[test]
fn align_puts_the_points_at_the_heights_given() {
    let cases = [
        (json!({ "s1": [0, 0, 2], "d1": [4, 5, 8] }), "0,0,2 4,5,8", "\n", [[4.0, 5.0, 8.0], [16.0, 5.0, 17.0]]),
        (
            json!({ "s1": [0, 0, 2], "d1": [1, 1, 0], "s2": [12, 0, 11], "d2": [1, 13, 9] }),
            "0,0,2 1,1,0 12,0,11 1,13,9",
            "\nN\n",
            [[1.0, 1.0, 0.0], [1.0, 13.0, 9.0]],
        ),
        (
            json!({ "s1": [0, 0, 2], "d1": [0, 0, 2], "s2": [12, 0, 11], "d2": [24, 0, 20], "scale": true }),
            "0,0,2 0,0,2 12,0,11 24,0,20",
            "\nY\n",
            [[0.0, 0.0, 2.0], [24.0, 0.0, 20.0]],
        ),
        // Without a second destination height, the plan scale still doubles the rise.
        (
            json!({ "s1": [0, 0, 2], "d1": [0, 0, 2], "s2": [12, 0, 11], "d2": [24, 0], "scale": true }),
            "0,0,2 0,0,2 12,0,11 24,0",
            "\nY\n",
            [[0.0, 0.0, 2.0], [24.0, 0.0, 20.0]],
        ),
    ];
    for (mut params, typed, end, want) in cases {
        let (mut s, h) = sloping();
        params["handles"] = json!([h]);
        s.execute("align", &params).unwrap();
        assert_ends(&s, want, &params.to_string());
        let (mut s, h) = sloping();
        s.set_selection(vec![cadcraft_engine::doc::Handle::parse_hex(&h).unwrap()]);
        s.script(&format!("ALIGN {typed}\n{end}")).unwrap();
        assert!(s.running.is_none(), "{typed}: {}", s.prompt_text());
        assert_ends(&s, want, typed);
    }
}

#[test]
fn align_checks_the_transform_for_the_chosen_scale() {
    let (mut s, h) = sloping();
    let before = ends(&s);
    let mut params = json!({ "handles": [h], "s1": [0, 0, 2], "d1": [1, 1, 0], "s2": [12, 0, 11], "d2": [1, 25, 18] });
    s.execute("align", &params).unwrap_err();
    assert_eq!(ends(&s), before);
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN 0,0,2 1,1,0 12,0,11 1,25,18\n\n").unwrap();
    assert!(s.prompt_text().contains("Scale objects"));
    let _ = s.cmdline("No");
    assert_eq!(ends(&s), before);
    assert!(s.prompt_text().contains("second destination point"));
    s.script("1,25,9\n\nNo\n").unwrap();
    assert_ends(&s, [[1.0, 1.0, 0.0], [1.0, 13.0, 9.0]], "unscaled retry");

    let (mut s, _) = sloping();
    params["d2"] = json!([1, 25, 9]);
    params["scale"] = json!(true);
    s.execute("align", &params).unwrap_err();
    assert_eq!(ends(&s), before);
    params["scale"] = json!(false);
    params["s2"] = json!([0.0001, 0, 11]);
    s.execute("align", &params).unwrap();
    assert_ends(&s, [[1.0, 1.0, 0.0], [1.0, 13.0, 9.0]], "unscaled JSON with a nearly upright source");
}

#[test]
fn align_keeps_the_arity_of_lisp_command_points() {
    for (command, point, z) in [("command", "(4 5)", 2.0), ("command-s", "(4 5 0)", 0.0), ("vl-cmdf", "(4 5 8)", 8.0)] {
        let (mut s, h) = sloping();
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        let code = format!("({command} \"ALIGN\" '(0 0 2) '{point} \"\")");
        s.execute("lisp", &json!({ "code": code })).unwrap();
        assert_ends(&s, [[4.0, 5.0, z], [16.0, 5.0, z + 9.0]], command);
    }
}

#[test]
fn relative_align_uses_the_height_from_the_latest_lastpoint_write() {
    for (cmd, params) in [("id", json!({ "at": [10, 20] })), ("dist", json!({ "p1": [10, 20], "p2": [30, 40] }))] {
        let (mut s, h) = sloping();
        s.cmdline("ID 10,20,5").unwrap();
        s.execute(cmd, &params).unwrap();
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        s.script("ALIGN @10,0 24,25,8\n\n").unwrap();
        assert_ends(&s, [[4.0, 5.0, 2.0], [16.0, 5.0, 11.0]], cmd);
    }
    let (mut s, h) = sloping();
    s.cmdline("DIST 10,20,5 10,20,9").unwrap();
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN @10,0 24,25,8\n\n").unwrap();
    assert_ends(&s, [[4.0, 5.0, 5.0], [16.0, 5.0, 14.0]], "interactive DIST restores its first point");
}

/// A second pair that would tilt the objects is refused and nothing moves; at the command line
/// another destination point can be given.
#[test]
fn align_refuses_to_tilt() {
    let (mut s, h) = sloping();
    let before = ends(&s);
    let params: Value = json!({ "handles": [h], "s1": [0, 0, 2], "d1": [0, 0, 2], "s2": [12, 0, 11], "d2": [12, 0, 2] });
    s.execute("align", &params).unwrap_err();
    assert_eq!(ends(&s), before);
    s.set_selection(vec![cadcraft_engine::doc::Handle::parse_hex(&h).unwrap()]);
    let _ = s.cmdline("ALIGN 0,0,2 0,0,2 12,0,11 12,0,2");
    assert_eq!(ends(&s), before);
    let _ = s.cmdline("0,12,11");
    s.script("\nN\n").unwrap();
    assert_ends(&s, [[0.0, 0.0, 2.0], [0.0, 12.0, 11.0]], "after another point");
}

/// A polyline facing down holds its height negated.
#[test]
fn align_moves_a_polyline_facing_down_to_the_height() {
    let mut s = Session::new();
    let vertices = [(0.0, 0.0), (5.0, 0.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: -2.0, plinegen: false };
    let h = s.add_entity(EntityKind::LwPolyline(pl)).unwrap();
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion.z = -1.0).unwrap();
    s.execute("align", &json!({ "handles": [h.hex()], "s1": [0, 0, 2], "d1": [0, 0, 8] })).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert!((p.elevation + 8.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn align_refuses_a_tilted_polyline_before_moving_the_line() {
    let (mut s, h) = sloping();
    let before = ends(&s);
    let vertices = [Vec2::ZERO, Vec2::X].map(PolyVertex::new).to_vec();
    let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 2.0, plinegen: false };
    let tilted = s.add_entity(EntityKind::LwPolyline(pl)).unwrap();
    s.doc_mut().unwrap().modify_entity(tilted, |e| e.common.extrusion = Vec3::new(0.0, 0.6, 0.8)).unwrap();
    let mut params = json!({ "handles": [h, tilted.hex()], "s1": [0, 0, 2], "d1": [0, 0, 8] });
    s.execute("align", &params).unwrap_err();
    assert_eq!(ends(&s), before);
    params["d1"] = json!([4, 5, 2]);
    s.execute("align", &params).unwrap();
    assert_ends(&s, [[4.0, 5.0, 2.0], [16.0, 5.0, 11.0]], "same height");
}

/// A point given without a height leaves the heights of its pair out: snapped ends at height 5
/// and free picks turn and move the line at the height it has.
#[test]
fn a_point_without_a_height_leaves_the_objects_at_theirs() {
    let cases = [
        ("0,0,5 20,0\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,5 (list 20 0)\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,5 20,0,5 10,0,5 20,10\n\nN\n", [[20.0, 0.0, 5.0], [20.0, 10.0, 5.0]]),
        ("0,0 20,0 10,0 20,20\n\nY\n", [[20.0, 0.0, 5.0], [20.0, 20.0, 5.0]]),
        ("0,0,5 M2P 0,0 40,0,5\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,5 FROM 10,0,5 @10,0,0\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,5 FROM 10,0 @10,0,0\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        // A relative point has the height of the point it is measured from.
        ("0,0,5 FROM 10,0,8 @10,0,0\n\n", [[20.0, 0.0, 8.0], [30.0, 0.0, 8.0]]),
        ("0,0,5 FROM 10,0,8 @10,0,3\n\n", [[20.0, 0.0, 11.0], [30.0, 0.0, 11.0]]),
        ("0,0,5 M2P 10,0,8 @20,0\n\n", [[20.0, 0.0, 8.0], [30.0, 0.0, 8.0]]),
        ("0,0,0 @20,0,0 10,0,5 40,0,10\n\nY\n", [[20.0, 0.0, 10.0], [40.0, 0.0, 10.0]]),
        ("0,0,5 FROM 10,0 *@10,0,0\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,0 *@20,0 10,0,5 40,0,10\n\nY\n", [[20.0, 0.0, 10.0], [40.0, 0.0, 10.0]]),
        ("0,0,5 tk 20,0\n\n\n", [[20.0, 0.0, 5.0], [30.0, 0.0, 5.0]]),
        ("0,0,5 tk 20,0,0\n\n\n", [[20.0, 0.0, 0.0], [30.0, 0.0, 0.0]]),
        // Given, a height of 0 counts.
        ("0,0,5 @20,0,-5\n\n", [[20.0, 0.0, 0.0], [30.0, 0.0, 0.0]]),
        ("0,0,5 20,0,0\n\n", [[20.0, 0.0, 0.0], [30.0, 0.0, 0.0]]),
        ("0,0,5 (list 20 0 0)\n\n", [[20.0, 0.0, 0.0], [30.0, 0.0, 0.0]]),
    ];
    for (typed, want) in cases {
        let mut s = Session::new();
        let l = Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(10.0, 0.0, 5.0) };
        let h = s.add_entity(EntityKind::Line(l)).unwrap();
        s.set_selection(vec![h]);
        s.script(&format!("ALIGN {typed}")).unwrap();
        assert_ends(&s, want, typed);
    }
    let (mut s, h) = sloping();
    s.execute("align", &json!({ "handles": [h], "s1": [0, 0, 2], "d1": [4, 5] })).unwrap();
    assert_ends(&s, [[4.0, 5.0, 2.0], [16.0, 5.0, 11.0]], "JSON");
}

/// Points rounded to the decimals the command line shows still fit; an upright pair turns
/// nothing, and one that leans by a whole unit is refused, however long it is.
#[test]
fn align_judges_a_tilt_by_the_distance_it_misses_by() {
    let line = |s: &mut Session| s.add_entity(EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 3.0) })).unwrap().hex();
    let mut s = Session::new();
    let h = line(&mut s);
    s.execute("align", &json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [10, 0, 3], "d2": [7.0711, 7.0711, 3] })).unwrap();
    assert!((ends(&s)[1] - Vec3::new(7.0711, 7.0711, 3.0)).len() < 1e-3, "{:?}", ends(&s));

    let mut s = Session::new();
    let h = line(&mut s);
    s.execute("align", &json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [0, 0, 100], "d2": [0, 1e-6, 100] })).unwrap();
    assert_ends(&s, [[0.0, 0.0, 0.0], [10.0, 0.0, 3.0]], "upright");
    let lean = json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [0, 0, 100_000], "d2": [1, 0, 100_000], "scale": true });
    s.execute("align", &lean).unwrap_err();
    // Leaning alike on both sides, it says which way to turn.
    s.execute("align", &json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [5, 0, 100_000], "d2": [0, 5, 100_000] })).unwrap();
    assert_ends(&s, [[0.0, 0.0, 0.0], [0.0, 10.0, 3.0]], "leaning alike");
    // The rounding of the source points grows with the scale.
    let grown = json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [10, 0, 3.3333], "d2": [3000, 0, 1000], "scale": true });
    s.execute("align", &grown).unwrap();
}

/// Enter after a refused point ends the command: the first pair alone is not what was asked for.
#[test]
fn enter_after_a_refused_tilt_moves_nothing() {
    let (mut s, h) = sloping();
    let before = ends(&s);
    s.set_selection(vec![cadcraft_engine::doc::Handle::parse_hex(&h).unwrap()]);
    let _ = s.cmdline("ALIGN 0,0,2 5,5,2 12,0,11 5,17,2");
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(ends(&s), before);
}

/// A spline has no height to change, which the answer says.
#[test]
fn align_names_the_objects_that_keep_their_height() {
    let (mut s, h) = sloping();
    let sp = s.execute("spline", &json!({ "fit": [[0, 0], [5, 5], [10, 0]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let r = s.execute("align", &json!({ "handles": [h, sp], "s1": [0, 0, 0], "d1": [0, 0, 8] })).unwrap();
    assert_eq!(r["height_kept"], json!([sp]));
}

#[test]
fn align_reports_ole_heights_that_cannot_be_scaled_or_shifted() {
    let (mut s, h) = sloping();
    let tags =
        [(10, "30"), (20, "10"), (30, "4"), (11, "35"), (21, "5"), (31, "4")].map(|(code, value)| RawTag { code, value: value.into() }).to_vec();
    let ole = s.add_entity(EntityKind::Unknown(Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() })).unwrap();
    let mut params = json!({ "handles": [h, ole.hex()], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [5, 0, 0], "d2": [10, 0, 0], "scale": true });
    let scaled = s.execute("align", &params).unwrap();
    assert_eq!(scaled["height_kept"], json!([ole.hex()]));
    params = json!({ "handles": [h, ole.hex()], "s1": [0, 0, 0], "d1": [0, 0, 8] });
    let raised = s.execute("align", &params).unwrap();
    assert_eq!(raised["height_kept"], json!([ole.hex()]));
    params["d1"] = json!([2, 0, 0]);
    let plan_move = s.execute("align", &params).unwrap();
    assert_eq!(plan_move["height_kept"], json!([]));
}

#[test]
fn relative_offset_cannot_supply_an_unknown_snap_height() {
    for (modifier, osnapz, elevation, tracking_step) in [
        ("", false, 0.0, None),
        ("", false, 12.0, None),
        ("", true, 12.0, None),
        (" M2P", false, 12.0, None),
        (" TK", false, 12.0, None),
        (" TK", false, 12.0, Some("<0 0")),
    ] {
        let (mut s, h) = sloping();
        s.execute("mline", &json!({ "points": [[50, 50], [90, 50]] })).unwrap();
        s.doc_mut().unwrap().header.set_f64("ELEVATION", elevation);
        s.settings.osnapz = osnapz;
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        s.script(&format!("ALIGN 0,0,2 FROM{modifier}\n")).unwrap();
        let hit = snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(50.0, 50.2), 2.0, snap::mode::END, None, false).unwrap();
        let p = hit.point;
        let at = p + Vec2::new(20.0, 0.0);
        s.input_snapped(hit).unwrap();
        match modifier {
            " M2P" => s.script(&format!("'ID 10,20,5\n{},{},{elevation}\n", p.x, p.y)).unwrap(),
            " TK" => {
                if let Some(step) = tracking_step {
                    s.cmdline(step).unwrap();
                }
                s.cmdline("").unwrap();
            }
            _ => {}
        }
        s.script("@20,0,1\n\n").unwrap();
        let numeric = elevation + 1.0;
        let height = if osnapz { numeric } else { 2.0 };
        assert_ends(&s, [[at.x, at.y, height], [at.x + 12.0, at.y, height + 9.0]], modifier);
        assert!((s.last_point3().z - numeric).abs() < 1e-9, "numeric snap fallback");
    }
}

#[test]
fn align_accepts_a_tracking_frame_with_a_public_entered_z_literal() {
    let (mut s, h) = sloping();
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN 0,0,2\n").unwrap();
    let z = EnteredZ { z: 8.0, given: true };
    s.point_mods.push(Frame::Track { last: Some(Vec2::new(4.0, 5.0)), z });
    s.script("\n\n").unwrap();
    assert_ends(&s, [[4.0, 5.0, 8.0], [16.0, 5.0, 17.0]], "public tracking frame");
}

/// A snap to an object whose height is not known, a multiline, gives the pair none, also when it is
/// in a block, whose reference, facing up or down, does have a height.
#[test]
fn a_snap_to_an_object_without_a_known_height_leaves_the_objects_at_theirs() {
    for facing in [0.0, 1.0, -1.0] {
        let mut s = Session::new();
        let m = s.execute("mline", &json!({ "points": [[50, 50], [90, 50]] })).unwrap()["handle"].clone();
        if facing != 0.0 {
            s.execute("block", &json!({ "name": "Wall", "base": [0, 0], "handles": [m], "keep": "convert" })).unwrap();
            let d = s.doc_mut().unwrap();
            let h = d.model.iter().next().unwrap().handle;
            d.modify_entity(h, |e| {
                e.common.extrusion.z = facing;
                let EntityKind::Insert(i) = &mut e.kind else { panic!() };
                i.insert.z = 8.0;
            })
            .unwrap();
        }
        let l = Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(10.0, 0.0, 5.0) };
        let h = s.add_entity(EntityKind::Line(l)).unwrap();
        s.set_selection(vec![h]);
        s.script("ALIGN 0,0,5\n").unwrap();
        let d = s.doc().unwrap();
        let hit = snap::osnap(d, &Space::Model, Vec2::new(50.0, 50.2), 2.0, snap::mode::END, None, false).expect("the end of the multiline");
        s.input_snapped(hit).unwrap();
        s.cmdline("").unwrap();
        let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
        assert!(l.a.x > 40.0 && l.a.z == 5.0 && l.b.z == 5.0, "block facing {facing}: {l:?}");
    }
}

/// The start and alignment points of justified text can have different heights in a DXF.
#[test]
fn align_snaps_to_the_height_of_the_text_alignment_point() {
    let (mut s, h) = sloping();
    let text = s.execute("text", &json!({ "at": [95, 20], "height": 2, "text": "TOP", "justify": "Center" })).unwrap();
    let id = cadcraft_engine::doc::Handle::parse_hex(text["handle"].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(id, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!() };
            t.align_pt = Some(Vec3::new(100.0, 20.0, 5.0));
        })
        .unwrap();
    s.set_selection(vec![cadcraft_engine::doc::Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN 0,0,2 INS 100,20\n\n").unwrap();
    assert_ends(&s, [[100.0, 20.0, 5.0], [112.0, 20.0, 14.0]], "INS");
}

/// A tilted polyline or hatch holds its height along its normal: a plan alignment that leaves
/// every height as it is passes, whatever the roundoff of the elevation, and one that scales or
/// moves heights is refused, also when the elevation itself would stay.
#[test]
fn align_judges_a_tilted_polyline_by_the_height_map() {
    let tilted = |s: &mut Session, elevation: f64| {
        let vertices = [Vec2::ZERO, Vec2::X].map(PolyVertex::new).to_vec();
        let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation, plinegen: false };
        let h = s.add_entity(EntityKind::LwPolyline(pl)).unwrap();
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion = Vec3::new(0.0, 0.6, 0.8)).unwrap();
        h
    };
    let elevation = |s: &Session, h: Handle| match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::LwPolyline(p) => p.elevation,
        _ => panic!(),
    };
    // Subtracting and adding the same reference height can round 0.1 or erase it entirely.
    for z in [2.0, 1e16] {
        let (mut s, _) = sloping();
        let h = tilted(&mut s, 0.1);
        let before = elevation(&s, h);
        s.execute("align", &json!({ "handles": [h.hex()], "s1": [0, 0, z], "d1": [4, 5, z] })).unwrap();
        assert_eq!(elevation(&s, h), before, "reference height {z}");
    }
    // Scaled about the height 2, the origin of the elevation 2 is at 1.6 and would go to 1.2.
    let (mut s, _) = sloping();
    let h = tilted(&mut s, 2.0);
    let scaled = json!({ "handles": [h.hex()], "s1": [0, 0, 2], "d1": [0, 0, 2], "s2": [1, 0, 2], "d2": [2, 0, 2], "scale": true });
    s.execute("align", &scaled).unwrap_err();
    assert_eq!(elevation(&s, h), 2.0);
}

/// When the first pair changes the height, no answer to the scale question gets a tilted polyline
/// past the refusal, so the command ends with nothing moved; with the height kept, it can go on.
#[test]
fn align_ends_when_a_tilted_polyline_is_refused_after_the_scale_question() {
    for (points, answer, ends_command) in [
        ("5,5,8 12,0,2 17,5,8", "n", true),
        ("5,5,8 12,0,2 17,5,8", "y", true),
        // The heights stay: "No" would go through, so "Yes" is refused and the question stays.
        ("5,5,2 12,0,2 27,5,2", "y", false),
    ] {
        let (mut s, _) = sloping();
        let vertices = [Vec2::ZERO, Vec2::X].map(PolyVertex::new).to_vec();
        let pl = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 2.0, plinegen: false };
        let h = s.add_entity(EntityKind::LwPolyline(pl)).unwrap();
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion = Vec3::new(0.0, 0.6, 0.8)).unwrap();
        s.set_selection(vec![h]);
        s.cmdline(&format!("ALIGN 0,0,2 {points}")).unwrap();
        s.cmdline("").unwrap();
        let _ = s.cmdline(answer);
        assert_eq!(s.running.is_none(), ends_command, "{points} {answer}: {}", s.prompt_text());
        let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
        assert_eq!(p.elevation, 2.0, "{points} {answer}");
    }
}

/// A distance typed at "Next point" of TK is measured from the tracking point and keeps its height.
#[test]
fn a_distance_at_tk_keeps_the_height_of_the_tracking_point() {
    for (first, step, z) in [
        ("20,0,8", "10", 8.0),
        ("20,0,8", "<45 10", 8.0),
        ("20,0,8", "NON 10", 8.0),
        ("20,0,8", "END -8", 11.0),
        ("20,0,8", "<0 <0 10", 8.0),
        ("20,0,0", "<45 10", 0.0),
        ("20,0", "<45 10", 2.0),
        ("20,0,8", "<45 30,0", 2.0),
    ] {
        let (mut s, h) = sloping();
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        s.cmdline(&format!("ALIGN 0,0,2 tk {first}")).unwrap();
        s.cursor = Vec2::new(40.0, 0.0);
        s.script(&format!("{step}\n\n\n")).unwrap();
        let [a, b] = ends(&s);
        assert!((a.z - z).abs() < 1e-9 && (b.z - z - 9.0).abs() < 1e-9, "{first} {step}: {a:?} {b:?}");
        assert!((a.xy() - Vec2::new(20.0, 0.0)).len() > 1.0, "{first} {step}: moved in plan too: {a:?}");
    }
}

#[test]
fn a_tk_distance_keeps_its_height_while_lisp_waits_for_a_point() {
    for step in ["10", "<0 10"] {
        let mut s = Session::new();
        s.cmdline(r#"(progn (command "LINE" "0,0,2" "TK" "20,0,8") (getpoint "Where: "))"#).unwrap();
        assert!(s.prompt_text().starts_with("Where"), "{}", s.prompt_text());
        s.cursor = Vec2::new(40.0, 0.0);
        s.cmdline(step).unwrap();
        assert!(s.prompt_text().starts_with("Where"), "{step}: {}", s.prompt_text());
        let p = s.last_point3();
        assert!((p - Vec3::new(30.0, 0.0, 8.0)).len() < 1e-9, "{step}: {p:?}");
    }
}

/// A list of two numbers names no height for ALIGN, but a command that reads the number gets the
/// plane of the UCS the point lies in.
#[test]
fn a_two_number_list_keeps_the_plane_of_an_elevated_ucs() {
    let mut s = Session::new();
    s.execute("ucs", &json!({ "option": "origin", "origin": [0, 0, 8] })).unwrap();
    s.cmdline("POINT").unwrap();
    s.cmdline("(list 4 5)").unwrap();
    let points: Vec<Vec3> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert_eq!(points.len(), 1, "{points:?}");
    assert!((points[0] - Vec3::new(4.0, 5.0, 8.0)).len() < 1e-9, "{points:?}");
}

/// Two upright pairs that lean opposite ways miss each other by more than rounding explains: the
/// unscaled alignment turns the objects to meet the second destination too.
#[test]
fn align_turns_unscaled_upright_pairs_that_lean_opposite_ways() {
    let (mut s, h) = sloping();
    let params = json!({ "handles": [h], "s1": [0, 0, 0], "d1": [0, 0, 0], "s2": [0.0003, 0, 100], "d2": [-0.0003, 0, 100] });
    s.execute("align", &params).unwrap();
    assert!(ends(&s)[1].x < 0.0, "{:?}", ends(&s));
}

/// `.z`, `.xz` and `.yz` carry the first point's Z (and whether it was supplied) onto the combined
/// point; `.x`, `.y` and `.xy` keep the second input's Z.
#[test]
fn coordinate_filters_keep_the_selected_height() {
    let align_cases = [
        // First point supplies Z: overrides the second input's Z (or lack of Z).
        (".z 0,0,8 20,0,3", [[20.0, 0.0, 8.0], [32.0, 0.0, 17.0]]),
        (".z 0,0,8 20,0", [[20.0, 0.0, 8.0], [32.0, 0.0, 17.0]]),
        (".z 0,0,0 20,0,3", [[20.0, 0.0, 0.0], [32.0, 0.0, 9.0]]),
        (".xz 20,99,8 99,5,3", [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]]),
        (".yz 99,5,8 20,99,3", [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]]),
        // First point lacks a supplied Z: ALIGN leaves the object's height alone despite the second input's Z.
        (".z 0,0 20,0,8", [[20.0, 0.0, 2.0], [32.0, 0.0, 11.0]]),
        (".xz 20,99 99,5,8", [[20.0, 5.0, 2.0], [32.0, 5.0, 11.0]]),
        (".yz 99,5 20,99,8", [[20.0, 5.0, 2.0], [32.0, 5.0, 11.0]]),
        // Filters without Z keep the second input's height (and whether it was supplied).
        (".x 20,99,8 99,5,3", [[20.0, 5.0, 3.0], [32.0, 5.0, 12.0]]),
        (".y 99,5,8 20,99,3", [[20.0, 5.0, 3.0], [32.0, 5.0, 12.0]]),
        (".xy 20,5,8 99,99,3", [[20.0, 5.0, 3.0], [32.0, 5.0, 12.0]]),
        (".xy 20,5,8 99,99", [[20.0, 5.0, 2.0], [32.0, 5.0, 11.0]]),
        // Nested filters and combinations with FROM / M2P.
        (".z 0,0,8 .x 20,99,1 99,5,3", [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]]),
        (".x 20,99,1 .z 0,0,8 99,5,3", [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]]),
        ("FROM .z 0,0,8 10,0,3 @10,5,2", [[20.0, 5.0, 10.0], [32.0, 5.0, 19.0]]),
        ("M2P .z 0,0,8 10,5,3 30,5,10", [[20.0, 5.0, 9.0], [32.0, 5.0, 18.0]]),
        (".z 0,0,8 TK 20,5,3 ", [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]]),
    ];
    for (dest, want) in align_cases {
        let (mut s, h) = sloping();
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        s.script(&format!("ALIGN 0,0,2 {dest}\n\n")).unwrap();
        assert_ends(&s, want, dest);
    }

    // Numeric Z consumers (POINT and 3DPOLY) also receive the selected Z.
    for (typed, want) in [
        (".z 0,0,8 20,5,3", Vec3::new(20.0, 5.0, 8.0)),
        (".xz 20,99,8 99,5", Vec3::new(20.0, 5.0, 8.0)),
        (".z 0,0 20,5,3", Vec3::new(20.0, 5.0, 0.0)),
        (".xy 20,5,8 99,99,3", Vec3::new(20.0, 5.0, 3.0)),
    ] {
        let mut s = Session::new();
        s.script(&format!("POINT {typed}\n")).unwrap();
        let pts: Vec<Vec3> =
            s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
        assert_eq!(pts.len(), 1, "{typed}: {pts:?}");
        assert!((pts[0] - want).len() < 1e-9, "{typed}: {:?}, not {want:?}", pts[0]);
    }
    let mut s = Session::new();
    s.script("3DPOLY .yz 99,5,8 20,99,3 30,5,8\n\n").unwrap();
    let poly =
        s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Polyline3d(p) = &e.kind { Some(p.points.clone()) } else { None }).unwrap();
    assert!((poly[0] - Vec3::new(20.0, 5.0, 8.0)).len() < 1e-9, "{poly:?}");

    // Elevated UCS: a 2D LISP point keeps the UCS plane for POINT, while ALIGN treats it as no height.
    let mut s = Session::new();
    s.execute("ucs", &json!({ "option": "origin", "origin": [0, 0, 10] })).unwrap();
    s.cmdline("POINT .z 0,0,5 20,5,1").unwrap();
    s.cmdline("POINT .z (list 0 0) 20,5,1").unwrap();
    let pts: Vec<Vec3> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert_eq!(pts.len(), 2, "{pts:?}");
    assert!((pts[0] - Vec3::new(20.0, 5.0, 15.0)).len() < 1e-9, "{pts:?}");
    assert!((pts[1] - Vec3::new(20.0, 5.0, 10.0)).len() < 1e-9, "{pts:?}");

    let (mut s, h) = sloping();
    s.execute("ucs", &json!({ "option": "origin", "origin": [0, 0, 10] })).unwrap();
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN 0,0,2 .z (list 0 0) 20,5,1\n\n").unwrap();
    assert_ends(&s, [[20.0, 5.0, 2.0], [32.0, 5.0, 11.0]], "elevated UCS 2D LISP .z");

    // A public Frame::Filter literal supplies its stored EnteredZ directly.
    let (mut s, h) = sloping();
    s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
    s.script("ALIGN 0,0,2\n").unwrap();
    s.point_mods.push(Frame::Filter { keep: Axes::parse(".z").unwrap(), first: Some(Vec2::ZERO), z: EnteredZ { z: 8.0, given: true } });
    s.script("20,5,3\n\n").unwrap();
    assert_ends(&s, [[20.0, 5.0, 8.0], [32.0, 5.0, 17.0]], "public filter frame");
}

#[test]
fn coordinate_filter_preserves_unknown_snap_fallback() {
    for (osnapz, elevation) in [(false, 12.0), (true, 12.0)] {
        let (mut s, h) = sloping();
        s.execute("mline", &json!({ "points": [[50, 50], [90, 50]] })).unwrap();
        s.doc_mut().unwrap().header.set_f64("ELEVATION", elevation);
        s.settings.osnapz = osnapz;
        s.set_selection(vec![Handle::parse_hex(&h).unwrap()]);
        s.script("ALIGN 0,0,2 FROM .z\n").unwrap();
        let hit = snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(50.0, 50.2), 2.0, snap::mode::END, None, false).unwrap();
        s.input_snapped(hit).unwrap();
        // Second point of `.z` gives XY and a decoy Z; `.z` keeps the unknown snap fallback from the first.
        s.script("10,0,99\n@20,0,1\n\n").unwrap();
        let numeric = elevation + 1.0;
        let height = if osnapz { numeric } else { 2.0 };
        assert_ends(&s, [[30.0, 0.0, height], [42.0, 0.0, height + 9.0]], &format!("osnapz={osnapz}"));
        assert!((s.last_point3().z - numeric).abs() < 1e-9, "numeric snap fallback: {:?}", s.last_point3());
    }
}
