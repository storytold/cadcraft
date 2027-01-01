//! RECTANG's JSON form refuses a parameter name it does not take, naming it, instead of drawing
//! the rectangle without it (#1225).

use cadcraft_engine::Session;
use serde_json::json;

fn drawn(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

#[test]
fn rectang_refuses_unknown_parameter_names_and_draws_nothing() {
    let mut s = Session::new();
    for (key, params) in
        [("widht", json!({"p1": [0, 0], "p2": [100, 50], "widht": 5})), ("bogus", json!({"p1": [0, 0], "p2": [100, 50], "bogus": true}))]
    {
        let err = s.execute("rectang", &params).expect_err("an unknown parameter is an error").to_string();
        assert!(err.contains(key), "the error names `{key}`: {err}");
        assert_eq!(drawn(&s), 0, "nothing is drawn for {params}");
    }
    // Every option RECTANG documents is still taken, together, in one call.
    s.execute(
        "rectang",
        &json!({"p1": [0, 0], "p2": [1, 1], "center": false, "dimensions": [4, 3], "rotation": 0, "fillet": 0.5,
                "chamfer": [0, 0], "width": 0.1, "elevation": 0, "thickness": 0}),
    )
    .unwrap();
    s.execute("rectang", &json!({"p1": [0, 0], "area": 12, "length": 4})).unwrap();
    s.execute("rectang", &json!({"p1": [0, 0], "area": 12, "breadth": 4})).unwrap();
    assert_eq!(drawn(&s), 3);
}
