//! FILLET on two parallel lines: a half circle whose diameter is the gap joins them, whatever the
//! fillet radius. The first line is left as it is and the arc starts at its end nearest the pick;
//! the second line keeps its end on the picked side and its other end moves onto the arc.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, EntityKind, Handle, Line, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use serde_json::{Value, json};

const EPS: f64 = 1e-9;

fn h(r: &Value) -> String {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string()
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    h(&s.execute("line", &json!({ "points": [a, b] })).unwrap())
}

fn ends(s: &Session, h: &str) -> (Vec2, Vec2) {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Line(l) => (l.a.xy(), l.b.xy()),
        k => panic!("not a line: {k:?}"),
    }
}

/// Both full 3D ends of line `h`, for checks that a refused command left the line as it was.
fn full(s: &Session, h: &str) -> (Vec3, Vec3) {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Line(l) => (l.a, l.b),
        k => panic!("not a line: {k:?}"),
    }
}

/// The arcs in the drawing as (centre, radius, start point, end point, middle point), CCW.
fn arcs(s: &Session) -> Vec<(Vec2, f64, Vec2, Vec2, Vec2)> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Arc(a) => {
                let c = a.center.xy();
                let at = |t: f64| c + Vec2::new(t.cos(), t.sin()) * a.radius;
                let mut sweep = a.end - a.start;
                if sweep <= 0.0 {
                    sweep += std::f64::consts::TAU;
                }
                Some((c, a.radius, at(a.start), at(a.end), at(a.start + sweep / 2.0)))
            }
            _ => None,
        })
        .collect()
}

fn same_ends(got: (Vec2, Vec2), want: (Vec2, Vec2)) -> bool {
    (got.0.near(want.0, EPS) && got.1.near(want.1, EPS)) || (got.0.near(want.1, EPS) && got.1.near(want.0, EPS))
}

/// Checks the result of filleting `first` (picked at `p1`, ends `l1` before) with `second`
/// (picked at `p2`, ends `l2` before), all expectations worked out from those inputs.
fn check_round(s: &Session, (first, l1, p1): (&str, (Vec2, Vec2), Vec2), (second, l2, p2): (&str, (Vec2, Vec2), Vec2)) {
    let dir = (l1.1 - l1.0).normalized();
    // The signed gap from the first line to the second, and the normal towards it.
    let side = dir.cross(l2.0 - l1.0);
    let gap = side.abs();
    let n = Vec2::new(-dir.y, dir.x) * side.signum();
    let (end1, far1) = if l1.0.dist(p1) <= l1.1.dist(p1) { (l1.0, l1.1) } else { (l1.1, l1.0) };
    let out = (end1 - far1).normalized();
    let end2 = end1 + n * gap;
    let kept2 = if (l2.0 - end2).dot(p2 - end2) >= (l2.1 - end2).dot(p2 - end2) { l2.0 } else { l2.1 };

    assert!(same_ends(ends(s, first), l1), "the first line is unchanged: {:?}", ends(s, first));
    assert!(same_ends(ends(s, second), (kept2, end2)), "second line {:?}, want {kept2:?} {end2:?}", ends(s, second));
    let a = arcs(s);
    assert_eq!(a.len(), 1, "{a:?}");
    let (c, r, from, to, mid) = a[0];
    assert!((r - gap / 2.0).abs() < EPS, "radius {r} for a gap of {gap}");
    assert!(c.near(end1 + n * (gap / 2.0), EPS), "centre {c:?}");
    assert!(same_ends((from, to), (end1, end2)), "arc ends {from:?} {to:?}");
    assert!(mid.near(c + out * r, EPS), "the arc bulges out past the picked end: {mid:?}");
}

#[test]
fn json_fillet_rounds_parallel_lines_at_any_radius() {
    // The second line shorter than the first (extended to the arc), longer and drawn the other
    // way on the other side (trimmed), picked at the other end, a sloped pair, and the second
    // line picked beyond the arc (that part is kept); radius 1 and radius 0 alike.
    let cases: [([[f64; 2]; 2], [f64; 2], [[f64; 2]; 2], [f64; 2], f64); 5] = [
        ([[0.0, 0.0], [10.0, 0.0]], [9.0, 0.0], [[0.0, 4.0], [8.0, 4.0]], [7.0, 4.0], 1.0),
        ([[0.0, 0.0], [10.0, 0.0]], [9.0, 0.0], [[15.0, -3.0], [-2.0, -3.0]], [5.0, -3.0], 0.0),
        ([[0.0, 0.0], [10.0, 0.0]], [1.0, 0.0], [[2.0, 4.0], [8.0, 4.0]], [7.0, 4.0], 1.0),
        ([[1.0, 1.0], [7.0, 5.0]], [6.0, 4.3], [[0.0, 3.0], [9.0, 9.0]], [3.0, 5.0], 2.5),
        ([[0.0, 0.0], [10.0, 0.0]], [9.0, 0.0], [[0.0, 4.0], [20.0, 4.0]], [15.0, 4.0], 1.0),
    ];
    for (a1, p1, a2, p2, radius) in cases {
        let mut s = Session::new();
        s.doc_mut().unwrap().header.set_f64("FILLETRAD", 7.0);
        let (first, second) = (line(&mut s, a1[0], a1[1]), line(&mut s, a2[0], a2[1]));
        let (l1, l2) = (ends(&s, &first), ends(&s, &second));
        let q = json!({ "h1": first, "p1": p1, "h2": second, "p2": p2, "radius": radius });
        let made = s.execute("fillet", &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        assert!(made["arc"].is_string(), "{made}");
        let v = |p: [f64; 2]| Vec2::new(p[0], p[1]);
        check_round(&s, (&first, l1, v(p1)), (&second, l2, v(p2)));
        assert_eq!(s.doc().unwrap().header.f64("FILLETRAD", 0.0), 7.0, "the radius setting is left alone");
    }
}

#[test]
fn fillet_parallel_lines_at_the_command_line() {
    let mut s = Session::new();
    let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 4.0], [8.0, 4.0]));
    let (l1, l2) = (ends(&s, &first), ends(&s, &second));
    s.script("FILLET 9,0 7,4\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    check_round(&s, (&first, l1, Vec2::new(9.0, 0.0)), (&second, l2, Vec2::new(7.0, 4.0)));

    // No trim: both lines stay, the arc is added; Undo inside Multiple takes it back.
    let mut s = Session::new();
    let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 4.0], [8.0, 4.0]));
    let (l1, l2) = (ends(&s, &first), ends(&s, &second));
    s.script("FILLET T N 9,0 7,4\n").unwrap();
    assert!(same_ends(ends(&s, &first), l1) && same_ends(ends(&s, &second), l2));
    assert_eq!(arcs(&s).len(), 1);
    s.script("FILLET T T M 1,0 1,4 U\n").unwrap();
    assert!(s.running.is_some(), "Multiple keeps asking");
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(same_ends(ends(&s, &first), l1) && same_ends(ends(&s, &second), l2), "Undo put the lines back");
    assert_eq!(arcs(&s).len(), 1, "only the no-trim arc is left");
}

#[test]
fn fillet_picked_at_the_tangent_does_not_depend_on_the_end_order() {
    // The first line ends at (10,0), so the arc ends at (10,4) on the second line's side, and the
    // second line is picked right there. Each case gives the second line both ways round.
    let tangent = [10.0, 4.0];
    // A second line that already ends at the tangent is kept as it is.
    let joined: [[f64; 2]; 2] = [[5.0, 4.0], tangent];
    // A second line with the tangent half way along keeps its end along the first line.
    let across: [[f64; 2]; 2] = [[5.0, 4.0], [15.0, 4.0]];
    for (second_ends, want) in [(joined, joined), (across, [[5.0, 4.0], tangent])] {
        let mut results = vec![];
        for (a, b) in [(second_ends[0], second_ends[1]), (second_ends[1], second_ends[0])] {
            let mut s = Session::new();
            let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, a, b));
            let l1 = ends(&s, &first);
            let q = json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": tangent });
            let made = s.execute("fillet", &q).unwrap_or_else(|e| panic!("{q}: {e}"));
            assert!(made["arc"].is_string(), "{made}");
            assert!(same_ends(ends(&s, &first), l1), "the first line is unchanged");
            let v = |p: [f64; 2]| Vec2::new(p[0], p[1]);
            assert!(same_ends(ends(&s, &second), (v(want[0]), v(want[1]))), "{q}: second line {:?}", ends(&s, &second));
            let arc = arcs(&s);
            assert_eq!(arc.len(), 1, "{arc:?}");
            results.push(arc[0]);
        }
        let ((c0, r0, f0, t0, m0), (c1, r1, f1, t1, m1)) = (results[0], results[1]);
        assert!(c0.near(c1, EPS) && (r0 - r1).abs() < EPS && same_ends((f0, t0), (f1, t1)) && m0.near(m1, EPS), "{results:?}");
    }
}

/// A second line with one end exactly on the tangent and the other end a hair away from it (less
/// than the distance tie-break): the pick on the tangent still keeps the end that is off it, so the
/// line is not refused as a zero-length remainder. Both orders of the ends give the same result.
#[test]
fn fillet_picked_at_the_tangent_keeps_the_end_that_is_off_it_even_when_it_is_a_hair_away() {
    let tangent = Vec2::new(10.0, 4.0);
    let hair = Vec2::new(10.000_000_000_5, 4.0);
    let mut results = vec![];
    for (a, b) in [(hair, tangent), (tangent, hair)] {
        let mut s = Session::new();
        let first = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
        let second = line(&mut s, [a.x, a.y], [b.x, b.y]);
        let q = json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [10, 4] });
        let made = s.execute("fillet", &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        assert!(made["arc"].is_string(), "{made}");
        assert!(same_ends(ends(&s, &second), (hair, tangent)), "{q}: second line {:?}", ends(&s, &second));
        let arc = arcs(&s);
        assert_eq!(arc.len(), 1, "{arc:?}");
        results.push(arc[0]);
    }
    let ((c0, r0, f0, t0, m0), (c1, r1, f1, t1, m1)) = (results[0], results[1]);
    assert!(c0.near(c1, EPS) && (r0 - r1).abs() < EPS && same_ends((f0, t0), (f1, t1)) && m0.near(m1, EPS), "{results:?}");
}

/// Moves both ends of line `h` to elevation `z`.
fn lift(s: &mut Session, h: &str, z: f64) {
    s.doc_mut()
        .unwrap()
        .modify_entity(Handle::parse_hex(h).unwrap(), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                (l.a.z, l.b.z) = (z, z);
            }
        })
        .unwrap();
}

#[test]
fn fillet_rounds_raised_parallel_lines_at_their_elevation() {
    let mut s = Session::new();
    let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 4.0], [8.0, 4.0]));
    lift(&mut s, &first, 10.0);
    lift(&mut s, &second, 10.0);
    s.execute("fillet", &json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [7, 4] })).unwrap();
    assert_eq!(arcs(&s).len(), 1);
    let doc = s.doc().unwrap();
    let mut zs: Vec<f64> = doc
        .model
        .iter()
        .flat_map(|e| match &e.kind {
            EntityKind::Line(l) => vec![l.a.z, l.b.z],
            EntityKind::Arc(a) => vec![a.center.z],
            _ => vec![],
        })
        .collect();
    zs.dedup();
    assert_eq!(zs, vec![10.0], "lines and arc stay at the lines' elevation");

    // Lines at different elevations are not in one plane.
    let mut s = Session::new();
    let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 4.0], [8.0, 4.0]));
    lift(&mut s, &second, 5.0);
    let before = (full(&s, &first), full(&s, &second));
    assert!(s.execute("fillet", &json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [7, 4] })).is_err());
    assert_eq!((full(&s, &first), full(&s, &second)), before);
    assert!(arcs(&s).is_empty());
}

/// A line from `a` to `b` added straight to `space`, whatever space is current.
fn line_in(s: &mut Session, space: &Space, a: [f64; 2], b: [f64; 2]) -> String {
    let kind = EntityKind::Line(Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) });
    s.doc_mut().unwrap().add(space, Common::default(), kind).unwrap().hex()
}

fn arcs_in(s: &Session, space: &Space) -> usize {
    s.doc().unwrap().space(space).map_or(0, |st| st.iter().filter(|e| matches!(e.kind, EntityKind::Arc(_))).count())
}

#[test]
fn fillet_puts_the_arc_in_the_space_of_the_lines() {
    // Two paper space lines filleted through the JSON form while model space is current.
    let mut s = Session::new();
    let paper = Space::Paper("Layout1".into());
    let first = line_in(&mut s, &paper, [0.0, 0.0], [10.0, 0.0]);
    let second = line_in(&mut s, &paper, [0.0, 4.0], [8.0, 4.0]);
    s.execute("fillet", &json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [7, 4] })).unwrap();
    assert_eq!(arcs_in(&s, &paper), 1);
    assert_eq!(arcs_in(&s, &Space::Model), 0);

    // Lines in two spaces have no common place for the arc: refused, nothing changes.
    let mut s = Session::new();
    let first = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let second = line_in(&mut s, &paper, [0.0, 4.0], [8.0, 4.0]);
    let before = (full(&s, &first), full(&s, &second));
    let err = s.execute("fillet", &json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [7, 4] })).unwrap_err().to_string();
    assert!(err.contains("same space"), "{err}");
    assert_eq!((full(&s, &first), full(&s, &second)), before);
    assert_eq!(arcs_in(&s, &paper) + arcs_in(&s, &Space::Model), 0);
}

#[test]
fn fillet_refuses_collinear_lines_and_parallel_rays() {
    let mut s = Session::new();
    let (a, b) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [12.0, 0.0], [20.0, 0.0]));
    let before = (full(&s, &a), full(&s, &b));
    let q = json!({ "h1": a, "p1": [9, 0], "h2": b, "p2": [13, 0], "radius": 1 });
    assert!(s.execute("fillet", &q).is_err());
    assert_eq!((full(&s, &a), full(&s, &b)), before);
    assert!(arcs(&s).is_empty());

    s.script("RAY 0,4 5,4\n\n").unwrap();
    let ray = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Ray(_))).unwrap().handle.hex();
    let q = json!({ "h1": a, "p1": [9, 0], "h2": ray, "p2": [3, 4], "radius": 1 });
    let line_before = full(&s, &a);
    let err = s.execute("fillet", &q).unwrap_err().to_string();
    assert!(err.contains("not supported"), "{err}");
    assert_eq!(full(&s, &a), line_before, "the line is unchanged by the refused ray pair");
    assert!(arcs(&s).is_empty());

    // The second line's kept end would be the arc's end, leaving it no length.
    let short = line(&mut s, [5.0, 4.0], [10.0, 4.0]);
    let before = (full(&s, &a), full(&s, &short));
    let q = json!({ "h1": a, "p1": [9, 0], "h2": short, "p2": [12, 4] });
    assert!(s.execute("fillet", &q).is_err());
    assert_eq!((full(&s, &a), full(&s, &short)), before);
    assert!(arcs(&s).is_empty());

    // CHAMFER still has no corner to cut between parallel lines.
    let c = line(&mut s, [0.0, 4.0], [8.0, 4.0]);
    let before = (full(&s, &a), full(&s, &c));
    assert!(s.execute("chamfer", &json!({ "h1": a, "p1": [9, 0], "h2": c, "p2": [7, 4], "d1": 1 })).is_err());
    assert_eq!((full(&s, &a), full(&s, &c)), before);
}

/// The first line ends at (10,0), so the arc ends at (10,4). The second line already ends there and
/// is picked just beyond that end, at (10.02,4), so the end it keeps is the one on the arc. Trimming
/// would leave that line with no length, so Trim refuses (the command line then asks for the first
/// object again); with No trim neither line changes and the arc is valid. The same pick is used in
/// all four cases (command line and JSON, Trim and No trim), with the second line stored both ways.
#[test]
fn no_trim_makes_the_arc_where_trim_would_leave_the_line_no_length() {
    let tangent = Vec2::new(10.0, 4.0);
    let far = Vec2::new(5.0, 4.0);
    // Inside the pick aperture of the second line's end, and beyond the tangent.
    let pick = [10.02, 4.0];
    for (a, b) in [(far, tangent), (tangent, far)] {
        for command_line in [true, false] {
            // Trim: refused, the drawing is not modified and no undo step is added.
            let mut s = Session::new();
            let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [a.x, a.y], [b.x, b.y]));
            let (l1, l2) = (full(&s, &first), full(&s, &second));
            let (objects, undo) = (s.doc().unwrap().model.iter().count(), s.state().unwrap().undo.len());
            if command_line {
                s.log.clear();
                let _ = s.script("FILLET 9,0 10.02,4\n");
                assert!(!s.log.iter().any(|l| l.contains("Invalid selection")), "the pick missed: {:?}", s.log);
                assert!(s.log.iter().any(|l| l.contains("no length left")), "{:?}", s.log);
                // The refusal ends the pair: FILLET asks for the first object again; Enter ends it.
                assert!(s.prompt_text().contains("Select first object"), "{}", s.prompt_text());
                s.cmdline("").unwrap();
                assert!(s.running.is_none(), "{}", s.prompt_text());
            } else {
                let q = json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": pick });
                let err = s.execute("fillet", &q).unwrap_err().to_string();
                assert!(err.contains("no length left"), "{err}");
            }
            assert_eq!((full(&s, &first), full(&s, &second)), (l1, l2), "Trim leaves both lines as they were");
            assert_eq!(s.doc().unwrap().model.iter().count(), objects, "no object was added");
            assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step was added");

            // No trim, the same pick: both lines stay exactly as they were, end order included,
            // and the arc joins them: a half circle of radius 2 about (10,2), bulging past the
            // first line's end towards +x.
            let mut s = Session::new();
            let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [a.x, a.y], [b.x, b.y]));
            let (l1, l2) = (ends(&s, &first), ends(&s, &second));
            if command_line {
                s.script("FILLET T N 9,0 10.02,4\n").unwrap();
                assert!(s.running.is_none(), "{}", s.prompt_text());
            } else {
                let q = json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": pick, "trim": false });
                let made = s.execute("fillet", &q).unwrap();
                assert!(made["arc"].is_string(), "{made}");
            }
            let (e1, e2) = (ends(&s, &first), ends(&s, &second));
            assert!(e1.0 == l1.0 && e1.1 == l1.1, "the first line is exactly as it was: {e1:?}");
            assert!(e2.0 == l2.0 && e2.1 == l2.1, "the second line is exactly as it was, end order included: {e2:?}");
            let made = arcs(&s);
            assert_eq!(made.len(), 1, "{made:?}");
            let (c, r, from, to, mid) = made[0];
            assert!(c.near(Vec2::new(10.0, 2.0), EPS) && (r - 2.0).abs() < EPS, "centre {c:?} radius {r}");
            assert!(same_ends((from, to), (Vec2::new(10.0, 0.0), tangent)), "arc ends {from:?} {to:?}");
            assert!(mid.near(Vec2::new(12.0, 2.0), EPS), "the arc bulges past the first line's end: {mid:?}");
        }
    }
}

/// No trim still refuses what is wrong with the pair itself, whatever happens to the lines.
#[test]
fn no_trim_still_refuses_lines_that_cannot_be_rounded() {
    let q = |first: &str, second: &str| json!({ "h1": first, "p1": [9, 0], "h2": second, "p2": [7, 4], "trim": false });
    let mut s = Session::new();
    let (first, second) = (line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 4.0], [8.0, 4.0]));
    // Another elevation: compare both full 3D lines right after the refusal.
    lift(&mut s, &second, 3.0);
    let before = (full(&s, &first), full(&s, &second));
    let err = s.execute("fillet", &q(&first, &second)).unwrap_err().to_string();
    assert!(err.contains("not in the same plane"), "{err}");
    assert_eq!((full(&s, &first), full(&s, &second)), before, "the elevated pair is unchanged");
    lift(&mut s, &second, 0.0);
    // In line: no gap to round.
    let inline = line(&mut s, [12.0, 0.0], [20.0, 0.0]);
    let before = (full(&s, &first), full(&s, &inline));
    let err = s.execute("fillet", &json!({ "h1": first, "p1": [9, 0], "h2": inline, "p2": [13, 0], "trim": false })).unwrap_err().to_string();
    assert!(err.contains("no gap"), "{err}");
    assert_eq!((full(&s, &first), full(&s, &inline)), before, "the in-line pair is unchanged");
    // A locked layer.
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&second).unwrap(), |e| e.common.layer = "L".into()).unwrap();
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    let before = (full(&s, &first), full(&s, &second));
    let err = s.execute("fillet", &q(&first, &second)).unwrap_err().to_string();
    assert!(err.contains("locked"), "{err}");
    assert_eq!((full(&s, &first), full(&s, &second)), before, "the locked pair is unchanged");
    assert!(arcs(&s).is_empty(), "nothing was added");
}
