//! `execute point` and `execute line` keep the third number of a point (#4679). The JSON parameters
//! used to drop it and draw at Z 0 without a message.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.new_drawing(false);
    s.settings.osmode = 0;
    s.settings.otrack = false;
    s.settings.polarmode = false;
    s.settings.orthomode = false;
    s.settings.snapmode = false;
    s
}

/// The vertices of every point and line in model space, in the order drawn.
fn drawn(s: &Session) -> Vec<Vec<[f64; 3]>> {
    let v = |p: cadcraft_engine::geom::Vec3| [p.x, p.y, p.z];
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Point(p) => Some(vec![v(p.p)]),
            EntityKind::Line(l) => Some(vec![v(l.a), v(l.b)]),
            _ => None,
        })
        .collect()
}

fn same(got: &[Vec<[f64; 3]>], want: &[Vec<[f64; 3]>]) {
    let close = |a: &[[f64; 3]], b: &[[f64; 3]]| a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9);
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(a, b)), "{got:?} against {want:?}");
}

#[test]
fn point_and_line_take_a_third_number() {
    let mut s = session();
    s.execute("point", &json!({"at": [1, 2, 3]})).unwrap();
    s.execute("point", &json!({"points": [[1, 2], {"x": 3, "y": 4, "z": 5}, "5,6,7"]})).unwrap();
    s.execute("point", &json!({"at": "1,2,3"})).unwrap();
    s.execute("line", &json!({"points": [[0, 0, 3], [1, 0, 6]]})).unwrap();
    // The last point is above the first: the closing segment is not a repeated point.
    s.execute("line", &json!({"points": [[0, 0, 0], [1, 0, 0], [0, 0, 5]], "closed": true})).unwrap();
    // One above the other is a line, not a repeated point.
    s.execute("line", &json!({"points": [[0, 0, 0], [0, 0, 5]]})).unwrap();
    same(
        &drawn(&s),
        &[
            vec![[1.0, 2.0, 3.0]],
            vec![[1.0, 2.0, 0.0]],
            vec![[3.0, 4.0, 5.0]],
            vec![[5.0, 6.0, 7.0]],
            vec![[1.0, 2.0, 3.0]],
            vec![[0.0, 0.0, 3.0], [1.0, 0.0, 6.0]],
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [0.0, 0.0, 5.0]],
            vec![[0.0, 0.0, 5.0], [0.0, 0.0, 0.0]],
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]],
        ],
    );
    s.undo().unwrap();
    assert_eq!(drawn(&s).len(), 9);
}

#[test]
fn a_bad_third_number_is_refused_and_draws_nothing() {
    let mut s = session();
    let bad: [(&str, Value); 9] = [
        // Text with a bad Z is refused too, not passed over for `points`.
        ("point", json!({"at": "1,2,nan", "points": [[4, 5]]})),
        ("point", json!({"points": [[0, 0], "1,0,2,3"]})),
        ("line", json!({"points": ["0,0,0", "1,0,a"]})),
        ("point", json!({"at": [1, 2, "a"]})),
        ("point", json!({"at": [1, 2, null]})),
        ("point", json!({"at": [1, 2, 3, 4]})),
        ("point", json!({"points": [[0, 0], [1, 0, "3"]]})),
        ("point", json!({"at": {"x": 1, "y": 2, "z": "3"}})),
        ("line", json!({"points": [[0, 0, 0], [1, 0, true]]})),
    ];
    for (cmd, params) in bad {
        let message = s.execute(cmd, &params).expect_err(&params.to_string()).to_string();
        assert!(message.contains("[x, y, z]") || message.contains("Z of a point"), "{params}: {message}");
        assert!(drawn(&s).is_empty(), "{params}");
    }
}
