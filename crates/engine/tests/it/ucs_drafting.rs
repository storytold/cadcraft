//! The drafting aids follow the current UCS (#1106): ortho and direct distance entry along its
//! axes, grid snap in its XY plane (SNAPBASE from its origin, SNAPANG from its X axis), polar and
//! object snap tracking measured from its X axis, isometric axes turned with it, and DIMLINEAR's
//! horizontal and vertical along its axes. In the World UCS everything is as before.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{DimKind, EntityKind};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::snap::tracking::{CursorQuery, TrackConfig};
use cadcraft_engine::snap::{self, iso};
use serde_json::json;

const DEG: f64 = std::f64::consts::PI / 180.0;

fn session() -> Session {
    let mut s = Session::new();
    s.new_drawing(false);
    // Nothing running that would snap the cursor elsewhere.
    s.settings.osmode = 0;
    s.settings.otrack = false;
    s.settings.polarmode = false;
    s.settings.orthomode = false;
    s.settings.snapmode = false;
    s
}

/// The UCS at (5, 5) turned `deg` degrees.
fn turned(s: &mut Session, deg: f64) {
    s.execute("ucs", &json!({"option": "origin", "origin": [5, 5]})).unwrap();
    s.execute("ucs", &json!({"option": "z", "angle": deg})).unwrap();
}

fn query(base: Option<Vec2>) -> CursorQuery {
    CursorQuery { base, deferred: false, corner: false, aperture: 0.01, tol: 1.0, now: 0.0, shift: false }
}

fn near(a: Vec2, x: f64, y: f64) -> bool {
    a.dist(Vec2::new(x, y)) < 1e-9
}

fn ang_eq(a: f64, b: f64) -> bool {
    let d = (a - b).rem_euclid(std::f64::consts::TAU);
    d < 1e-9 || std::f64::consts::TAU - d < 1e-9
}

#[test]
fn ortho_follows_the_ucs_axes() {
    let mut s = session();
    s.settings.orthomode = true;
    // World UCS: horizontal.
    let p = s.snap_cursor(Vec2::new(10.0, 4.0), &query(Some(Vec2::ZERO))).point;
    assert!(near(p, 10.0, 0.0), "{p:?}");
    // Turned 30°: along the UCS X axis, as far as the cursor reaches along it.
    turned(&mut s, 30.0);
    let p = s.snap_cursor(Vec2::new(10.0, 4.0), &query(Some(Vec2::ZERO))).point;
    let along = 10.0 * (30.0 * DEG).cos() + 4.0 * (30.0 * DEG).sin();
    assert!(near(p, along * (30.0 * DEG).cos(), along * (30.0 * DEG).sin()), "{p:?}");
    // And along its Y axis when the cursor is nearer that.
    let p = s.snap_cursor(Vec2::new(-4.0, 9.0), &query(Some(Vec2::ZERO))).point;
    let d = p - Vec2::ZERO;
    assert!(ang_eq(d.angle(), 120.0 * DEG) || ang_eq(d.angle(), 300.0 * DEG), "{:?}", d.angle() / DEG);
}

/// Holding Shift turns ortho on (or off) while it is held, along the current UCS's axes too.
#[test]
fn shift_ortho_follows_the_ucs_axes() {
    let mut s = session();
    s.settings.orthomode = false;
    turned(&mut s, 30.0);
    let shifted = CursorQuery { shift: true, ..query(Some(Vec2::ZERO)) };
    let p = s.snap_cursor(Vec2::new(10.0, 4.0), &shifted).point;
    let along = 10.0 * (30.0 * DEG).cos() + 4.0 * (30.0 * DEG).sin();
    assert!(near(p, along * (30.0 * DEG).cos(), along * (30.0 * DEG).sin()), "Shift: ortho on, along the UCS X axis: {p:?}");
    // Without Shift the cursor goes where it is; with ORTHOMODE on, Shift turns it off.
    assert!(near(s.snap_cursor(Vec2::new(10.0, 4.0), &query(Some(Vec2::ZERO))).point, 10.0, 4.0));
    s.settings.orthomode = true;
    assert!(near(s.snap_cursor(Vec2::new(10.0, 4.0), &shifted).point, 10.0, 4.0), "Shift: ortho off");
    assert!(s.settings.orthomode, "ORTHOMODE itself is unchanged");
}

#[test]
fn direct_distance_with_ortho_goes_along_the_ucs_axis() {
    let mut s = session();
    turned(&mut s, 30.0);
    s.settings.orthomode = true;
    s.cmdline("line 0,0").unwrap();
    // The cursor a little off the UCS X axis: 10 along it.
    s.cursor = s.input_ucs().to_wcs(Vec2::new(8.0, 1.0));
    s.cmdline("10").unwrap();
    s.cmdline("").unwrap();
    let l = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.clone()) } else { None }).unwrap();
    let u = s.input_ucs();
    assert!(l.a.xy().dist(u.to_wcs(Vec2::ZERO)) < 1e-9 && l.b.xy().dist(u.to_wcs(Vec2::new(10.0, 0.0))) < 1e-9, "{l:?}");
}

#[test]
fn grid_snap_lies_in_the_ucs() {
    let mut s = session();
    cadcraft_engine::sysvars::set(&mut s, "SNAPUNIT", &json!([1, 1])).unwrap();
    s.settings.snapmode = true;
    let p = s.snap_cursor(Vec2::new(5.3, 6.8), &query(None)).point;
    assert!(near(p, 5.0, 7.0), "World: {p:?}");
    // Turned 90° at (5, 5): the lattice through (5, 5) along the turned axes; with SNAPBASE and
    // SNAPANG measured in the UCS.
    turned(&mut s, 90.0);
    let p = s.snap_cursor(Vec2::new(5.3, 6.8), &query(None)).point;
    assert!(near(p, 5.0, 7.0), "{p:?}");
    s.execute("ucs", &json!({"option": "z", "angle": -45})).unwrap();
    let u = s.input_ucs();
    let p = s.snap_cursor(u.to_wcs(Vec2::new(2.2, -0.9)), &query(None)).point;
    assert!(u.to_ucs(p).dist(Vec2::new(2.0, -1.0)) < 1e-9, "UCS {:?}", u.to_ucs(p));
    let d = s.doc().unwrap();
    let (o, a) = snap::grid_frame_in(d, &s.space());
    assert!(near(o, 5.0, 5.0) && ang_eq(a, 45.0 * DEG), "{o:?} {}", a / DEG);
    // SNAPBASE is a UCS point, SNAPANG an angle from its X axis.
    cadcraft_engine::sysvars::set(&mut s, "SNAPBASE", &json!([1, 0])).unwrap_or(());
    s.doc_mut().unwrap().header.set("SNAPBASE", cadcraft_engine::doc::HVal::Point(Vec3::new(1.0, 0.0, 0.0)));
    s.doc_mut().unwrap().header.set_f64("SNAPANG", 10.0);
    let (o, a) = snap::grid_frame_in(s.doc().unwrap(), &s.space());
    assert!(o.dist(u.to_wcs(Vec2::new(1.0, 0.0))) < 1e-9 && ang_eq(a, 55.0 * DEG), "{o:?} {}", a / DEG);
    // The stored values are unchanged (they are UCS values).
    assert_eq!(snap::grid_frame(s.doc().unwrap()), (Vec2::new(1.0, 0.0), 10.0 * DEG));
}

#[test]
fn polar_tracking_is_measured_from_the_ucs_x_axis() {
    let mut s = session();
    s.settings.polarmode = true;
    s.settings.polarang = 90.0 * DEG;
    let base = Vec2::ZERO;
    let at32 = Vec2::from_angle(32.0 * DEG) * 10.0;
    // World UCS, 90° steps: 32° is on no path.
    assert!(s.snap_cursor(at32, &query(Some(base))).track.is_none());
    // Turned 30°: the path at 30° catches it.
    turned(&mut s, 30.0);
    let snapped = s.snap_cursor(at32, &query(Some(base)));
    let t = snapped.track.expect("on the 30° path");
    let d = t.point - base;
    assert!(ang_eq(d.angle(), 30.0 * DEG), "{}", d.angle() / DEG);
    // The configuration itself: polar angles and the orthogonal tracking paths turn with the UCS.
    let st = s.drafting_settings();
    let cfg = TrackConfig::new(&st, 0.0);
    for want in [30.0, 120.0, 210.0, 300.0] {
        assert!(
            cfg.polar_angles.iter().any(|a| ang_eq(*a, want * DEG)),
            "{want}: {:?}",
            cfg.polar_angles.iter().map(|a| a / DEG).collect::<Vec<_>>()
        );
        assert!(cfg.track_angles.iter().any(|a| ang_eq(*a, want * DEG)), "{want}");
    }
    // ANGBASE adds to it.
    let cfg = TrackConfig::new(&st, 15.0 * DEG);
    assert!(cfg.polar_angles.iter().any(|a| ang_eq(*a, 45.0 * DEG)));
}

#[test]
fn the_world_ucs_drafts_as_before() {
    let s = session();
    let st = s.drafting_settings();
    assert_eq!(st.ucs_angle, 0.0);
    for (b, p) in [(Vec2::ZERO, Vec2::new(10.0, 4.0)), (Vec2::new(3.0, 3.0), Vec2::new(1.0, 20.0)), (Vec2::ZERO, Vec2::new(-5.0, 5.0))] {
        assert_eq!(snap::ortho_at(b, p, 0.0), snap::ortho(b, p));
        assert_eq!(iso::constrain(&st, b, p), snap::ortho(b, p));
    }
    let cfg = TrackConfig::new(&st, 0.0);
    for want in [0.0, 90.0, 180.0, 270.0] {
        assert!(cfg.track_angles.iter().any(|a| ang_eq(*a, want * DEG)));
    }
    assert_eq!(snap::grid_frame_in(s.doc().unwrap(), &s.space()), snap::grid_frame(s.doc().unwrap()));
    // Hostile angles fall back to the world axes.
    assert_eq!(snap::ortho_at(Vec2::ZERO, Vec2::new(3.0, 1.0), f64::NAN), Vec2::new(3.0, 0.0));
    assert_eq!(snap::ortho_at(Vec2::ZERO, Vec2::new(3.0, 1.0), f64::INFINITY), Vec2::new(3.0, 0.0));
}

#[test]
fn isometric_axes_turn_with_the_ucs() {
    let mut s = session();
    s.settings.isodraft = true;
    let st0 = s.drafting_settings();
    turned(&mut s, 40.0);
    let st = s.drafting_settings();
    for v in [Vec2::new(10.0, 3.0), Vec2::new(-2.0, 9.0), Vec2::new(4.0, -7.0)] {
        let base = Vec2::new(1.0, 2.0);
        let r = iso::constrain(&st, base, base + v.rotate(40.0 * DEG)) - base;
        let want = iso::constrain(&st0, Vec2::ZERO, v).rotate(40.0 * DEG);
        assert!(r.dist(want) < 1e-9, "{v:?}: {r:?} vs {want:?}");
    }
}

fn last_dim_rotation(s: &Session) -> f64 {
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm.kind) } else { None }).last();
    match r {
        Some(DimKind::Linear { rotation }) => rotation,
        other => panic!("not a linear dimension: {other:?}"),
    }
}

#[test]
fn dimlinear_horizontal_and_vertical_follow_the_ucs() {
    let mut s = session();
    turned(&mut s, 30.0);
    // Placed above the points (in the UCS): horizontal along the UCS X axis.
    s.cmdline("dimlinear 0,0 10,0 5,5").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 30.0 * DEG), "{}", last_dim_rotation(&s) / DEG);
    // Beside them: vertical along its Y axis.
    s.cmdline("dimlinear 0,0 0,10 5,5").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 120.0 * DEG), "{}", last_dim_rotation(&s) / DEG);
    // The keywords.
    s.cmdline("dimlinear 0,0 10,10 h 5,20").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 30.0 * DEG));
    s.cmdline("dimlinear 0,0 10,10 v 20,5").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 120.0 * DEG));
    // JSON stays in world coordinates: horizontal is world horizontal.
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 5]})).unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 0.0));
    // World UCS: as before.
    s.execute("ucs", &json!({"option": "world"})).unwrap();
    s.cmdline("dimlinear 0,0 10,0 5,5").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 0.0));
    s.cmdline("dimlinear 0,0 0,10 5,5").unwrap();
    assert!(ang_eq(last_dim_rotation(&s), 90.0 * DEG));
}

/// The value of the last ordinate dimension, as drawn.
fn last_ordinate_value(s: &Session) -> String {
    let d = s.doc().unwrap();
    match d.model.iter().filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).last() {
        Some(dm) if matches!(dm.kind, DimKind::Ordinate { .. }) => cadcraft_engine::render::dimension_in(d, dm).value,
        other => panic!("not an ordinate dimension: {other:?}"),
    }
}

/// DIMORDINATE measures from the current UCS origin (#3848): after the origin moves, the
/// datum moves with it and the ordinates are the feature's UCS coordinates.
#[test]
fn dimordinate_measures_from_the_ucs_origin() {
    let mut s = session();
    s.cmdline("dimordinate 30,20 30,40").unwrap();
    let world = last_ordinate_value(&s);
    s.execute("ucs", &json!({"option": "origin", "origin": [100, 50]})).unwrap();
    // Typed points are UCS coordinates: the same typed feature is at (130, 70) in the world.
    s.cmdline("dimordinate 30,20 30,40").unwrap();
    assert_eq!(last_ordinate_value(&s), world, "X datum: the feature's UCS X");
    s.cmdline("dimordinate 30,20 50,20").unwrap();
    let y = last_ordinate_value(&s);
    s.execute("ucs", &json!({"option": "world"})).unwrap();
    s.cmdline("dimordinate 30,20 50,20").unwrap();
    assert_eq!(y, last_ordinate_value(&s), "Y datum: the feature's UCS Y");
}

/// The value and the X or Y type of the last ordinate dimension.
fn last_ordinate(s: &Session) -> (String, bool) {
    let d = s.doc().unwrap();
    match d.model.iter().last().map(|e| &e.kind) {
        Some(EntityKind::Dimension(dm)) => match dm.kind {
            DimKind::Ordinate { x_type, .. } => (cadcraft_engine::render::dimension_in(d, dm).value, x_type),
            other => panic!("not an ordinate dimension: {other:?}"),
        },
        other => panic!("not a dimension: {other:?}"),
    }
}

/// In a UCS moved and turned, ordinates are the feature's coordinates in it (#5265), as typed:
/// the same values and types as in the World UCS. Also after saving and opening the drawing, and
/// after the dimension is turned or mirrored.
#[test]
fn dimordinate_measures_along_the_axes_of_a_turned_ucs() {
    let typed = ["30,20 33,40", "30,20 50,23", "30,20 x 50,23", "30,20 y 33,40"];
    let mut s = session();
    let world = typed.map(|t| {
        s.cmdline(&format!("dimordinate {t}")).unwrap();
        last_ordinate(&s)
    });
    assert_eq!(world.each_ref().map(|w| w.1), [true, false, true, false]);
    assert_ne!(world[0].0, world[1].0);
    cadcraft_io::dwg_worker::allow_in_process();
    // DWG is not in every build.
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    for deg in [30.0, 90.0, 180.0, 250.0] {
        let mut s = session();
        s.execute("ucs", &json!({"option": "origin", "origin": [100, 50]})).unwrap();
        s.execute("ucs", &json!({"option": "z", "angle": deg})).unwrap();
        for (t, want) in typed.iter().zip(&world) {
            s.cmdline(&format!("dimordinate {t}")).unwrap();
            assert_eq!(&last_ordinate(&s), want, "{t} at {deg} degrees");
            for name in ["a.dxf", "a.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
                let bytes = cadcraft_io::write(s.doc().unwrap(), name).unwrap();
                let mut read = Session::new();
                read.open_drawing(cadcraft_io::read(&bytes, name).unwrap(), name, None);
                assert_eq!(&last_ordinate(&read), want, "{t} at {deg} degrees, from {name}");
            }
            let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
            s.execute("rotate", &json!({"handles": [h], "base": [7, 3], "angle": 40})).unwrap();
            assert_eq!(&last_ordinate(&s), want, "{t} at {deg} degrees, rotated");
            s.execute("mirror", &json!({"handles": [h], "p1": [0, 0], "p2": [10, 4], "erase": true})).unwrap();
            assert_eq!(&last_ordinate(&s), want, "{t} at {deg} degrees, mirrored");
        }
    }
}

/// DIMLINEAR on a selected circle measures its diameter along the dimension line, also when the
/// UCS is turned and Horizontal runs along world Y.
#[test]
fn dimlinear_on_a_circle_measures_its_diameter_in_a_turned_ucs() {
    use cadcraft_engine::Input;
    let mut s = session();
    turned(&mut s, 90.0);
    // One circle each, far apart, so a pick never finds an earlier dimension.
    for (i, (key, at)) in [("h", Vec2::new(-10.0, 0.0)), ("v", Vec2::new(0.0, 20.0)), ("", Vec2::new(-10.0, 0.0))].into_iter().enumerate() {
        let c = Vec2::new(100.0 + 100.0 * i as f64, 100.0);
        s.execute("circle", &json!({"center": [c.x, c.y], "radius": 5})).unwrap();
        s.cmdline("dimlinear").unwrap();
        s.cmdline("").unwrap();
        s.input(Input::Point(c + Vec2::new(5.0, 0.0))).unwrap();
        if !key.is_empty() {
            s.cmdline(key).unwrap();
        }
        s.input(Input::Point(c + at)).unwrap();
        let d = s.doc().unwrap();
        let m = d.model.iter().filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm.measurement) } else { None }).last();
        assert!(m.is_some_and(|m| (m - 10.0).abs() < 1e-9), "{key:?}: {m:?}");
    }
}

/// A distance typed at TK's "Next point" with the cursor on the last tracking point runs along
/// the UCS X axis, its full length.
#[test]
fn tracking_distance_with_the_cursor_on_the_point_runs_along_the_ucs_x_axis() {
    let mut s = session();
    turned(&mut s, 30.0);
    s.cmdline("line 0,0 tk").unwrap();
    s.cmdline("0,0").unwrap();
    s.cursor = Vec2::new(5.0, 5.0);
    s.cmdline("10").unwrap();
    let want = Vec2::new(5.0, 5.0) + Vec2::from_angle(30.0 * DEG) * 10.0;
    assert!(s.last_point.dist(want) < 1e-9, "{:?} vs {want:?}", s.last_point);
    s.cancel();
}

/// A point filter takes its coordinates in the UCS: `.X` of one point and `YZ` of another make
/// the point with the first's UCS X and the second's UCS Y.
#[test]
fn point_filters_and_ortho_follow_the_ucs() {
    let mut s = session();
    turned(&mut s, 90.0);
    s.cmdline("line 0,0").unwrap();
    s.cmdline(".x").unwrap();
    s.cmdline("3,4").unwrap();
    s.cmdline("7,9").unwrap();
    s.cmdline("").unwrap();
    let l = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.clone()) } else { None }).unwrap();
    // UCS (3, 9): the UCS at (5, 5) turned 90° puts it at world (5 - 9, 5 + 3).
    assert!(near(l.b.xy(), -4.0, 8.0), "{l:?}");
}

/// What `script` draws, the vertices of a polyline or a construction line's point and direction,
/// in the current UCS.
fn drawn_in_ucs(s: &mut Session, script: &str) -> Vec<Vec2> {
    s.script(script).unwrap();
    assert!(s.running.is_none(), "{script}: {}", s.prompt_text());
    let ucs = s.input_ucs();
    let kind = s.doc().unwrap().model.iter().last().expect("something drawn").kind.clone();
    match kind {
        EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| ucs.to_ucs(v.p)).collect(),
        EntityKind::XLine(x) => vec![ucs.to_ucs(x.base.xy()), ucs.to_ucs(x.base.xy() + x.dir.xy())],
        other => panic!("{other:?}"),
    }
}

/// Shapes whose sides are horizontal and vertical are so in the current UCS: the same input
/// draws the same shape in it as in the World UCS.
#[test]
fn shapes_with_level_sides_follow_the_ucs_axes() {
    for script in [
        "RECTANG 1,2 6,5\n",
        "RECTANG 1,2 D 4 2 -9,9\n",
        "RECTANG 1,2 A 20 L 4\n",
        "RECTANG CE 1,2 6,5\n",
        "RECTANG 1,2 R 30 6,9\n",
        "RECTANG 1,2 R 4,5 6,9\n",
        "RECTANG 1,2 R P 0,0 4,1 6,9\n",
        "RECTANG 1,2 R 1,2 6,9\n",
        "RECTANG 1,2 R P 0,0 0,0 6,9\n",
        "REVCLOUD R 1,2 60,50\n",
        "POLYGON 5 1,2 I 3\n",
        "POLYGON 6 1,2 C 3\n",
        "XLINE H 1,2 \n",
        "XLINE V 1,2 \n",
    ] {
        let world = drawn_in_ucs(&mut session(), script);
        let mut s = session();
        turned(&mut s, 30.0);
        let drawn = drawn_in_ucs(&mut s, script);
        assert_eq!(drawn.len(), world.len(), "{script}");
        assert!(drawn.iter().zip(&world).all(|(a, b)| a.dist(*b) < 1e-9), "{script}: {drawn:?} for {world:?}");
    }
}

/// The rubber band shows the rectangle that the next point draws.
#[test]
fn the_rectangle_shown_while_drawing_follows_the_ucs_axes() {
    let mut s = session();
    turned(&mut s, 30.0);
    s.cmdline("RECTANG").unwrap();
    s.cmdline("0,0").unwrap();
    let corner = s.input_ucs().to_wcs(Vec2::new(4.0, 2.0));
    let shown: Vec<_> = s.preview(corner).into_iter().map(|e| e.kind).collect();
    s.cmdline("4,2").unwrap();
    assert_eq!(shown, vec![s.doc().unwrap().model.iter().last().unwrap().kind.clone()]);
}

/// RECTANG keeps its rotation from the X axis of the UCS it is used in, not a world direction.
#[test]
fn the_rotation_rectang_remembers_follows_the_ucs() {
    let mut s = session();
    turned(&mut s, 30.0);
    // Along the X axis is no rotation: no mode is left on.
    s.script("RECTANG 1,2 R P 0,0 5,0 6,9\nRECTANG 1,2 6,5\n").unwrap();
    assert!(!s.log.iter().any(|l| l.contains("rectangle modes")), "{:?}", s.log);
    s.script("RECTANG 1,2 R 20 6,9\n").unwrap();
    let drawn = drawn_in_ucs(&mut s, "RECTANG 1,2 6,9\n");
    turned(&mut s, 45.0);
    let later = drawn_in_ucs(&mut s, "RECTANG 1,2 6,9\n");
    assert!(drawn.iter().zip(&later).all(|(a, b)| a.dist(*b) < 1e-9), "{later:?} for {drawn:?}");
}
