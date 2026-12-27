//! ALIGN takes the heights of its points.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Line, LwPolyline};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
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
