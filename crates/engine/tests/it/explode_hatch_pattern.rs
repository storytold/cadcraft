//! EXPLODE of a mirrored or unevenly scaled block reference leaves hatches that draw the lines the
//! reference drew.

use cadcraft_engine::Session;
use cadcraft_engine::doc::library::{USER_PATTERN, user_defined_lines};
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, Hatch, Space};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// Mirrors, uneven scales, and both.
const SCALES: [[f64; 2]; 5] = [[2.0, 1.0], [1.0, 3.0], [-1.0, 1.0], [1.0, -1.0], [-2.0, 1.5]];

/// Two families that are no mirror image of themselves, with dashes and shifted lines.
const CUSTOM: &str = "*EXPLODE5541,Lopsided\n17,0.2,0.4,0.3,0.8,0.5,-0.2\n67,0.1,0.3,0.2,0.9,0.1,-0.4\n";

/// A model with only a turned hatch in it, its origin and corners away from the pattern's lines.
fn hatched(metric: bool, pattern: &Value) -> Session {
    let mut s = Session::empty();
    s.new_drawing(metric);
    let outline = s.execute("rectang", &json!({"p1": [1.37, 2.11], "p2": [17.93, 11.71]})).unwrap()["handle"].clone();
    let mut params = json!({"handles": [outline], "associative": false, "angle": 20, "origin": [3.3, 1.7]});
    params.as_object_mut().unwrap().extend(pattern.as_object().unwrap().clone());
    s.execute("hatch", &params).unwrap();
    s.execute("erase", &json!({"handles": [outline]})).unwrap();
    s
}

/// The model's only hatch.
fn hatch(d: &Drawing) -> (Handle, Hatch) {
    let mut found = d.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle, h.clone())) } else { None });
    let only = found.next().expect("a hatch");
    assert!(found.next().is_none(), "one hatch");
    only
}

/// Put the hatch in a block and insert it at `scale`; the reference's handle.
fn insert(s: &mut Session, scale: [f64; 2]) -> Value {
    let h = hatch(s.doc().unwrap()).0.hex();
    s.execute("block", &json!({"name": "B", "base": [1, 2], "handles": [h], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [100, 50], "scale": scale, "rotation": 30})).unwrap()["handle"].clone()
}

/// The two ends of every stroke (a dot's are one point) drawn in the model.
fn strokes(d: &Drawing) -> Vec<(Vec2, Vec2)> {
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    list.prims.iter().filter_map(|p| Some((*list.points(p).first()?, *list.points(p).last()?))).collect()
}

/// Every stroke of `expected` is in `got`, in either direction, and there are no others.
fn assert_same_strokes(got: &[(Vec2, Vec2)], expected: &[(Vec2, Vec2)], case: &str) {
    assert!(expected.len() > 3, "{case}: the reference draws the pattern");
    assert_eq!(got.len(), expected.len(), "{case}: strokes");
    let near = |a: Vec2, b: Vec2| a.near(b, 1e-6);
    for (a, b) in expected {
        let found = got.iter().any(|(p, q)| (near(*p, *a) && near(*q, *b)) || (near(*p, *b) && near(*q, *a)));
        assert!(found, "{case}: nothing drawn from {a:?} to {b:?}");
    }
}

fn reopened(d: &Drawing) -> Drawing {
    cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap()
}

/// Explode the only reference of `s`, inserted at `scale`, and compare the strokes, also once saved.
fn check(mut s: Session, scale: [f64; 2], case: &str) -> Session {
    let reference = insert(&mut s, scale);
    let expected = strokes(s.doc().unwrap());
    s.execute("explode", &json!({"handles": [reference]})).unwrap();
    let d = s.doc().unwrap();
    hatch(d);
    assert_same_strokes(&strokes(d), &expected, case);
    assert_same_strokes(&strokes(&reopened(d)), &expected, &format!("{case}, saved"));
    s
}

#[test]
fn an_exploded_hatch_draws_the_lines_of_its_reference() {
    // The library's patterns are 25.4 times larger in a metric drawing.
    for (metric, scale) in [(false, 10.0), (true, 0.4)] {
        for pattern in ["ANSI31", "ANSI36", "HONEY"] {
            for at in SCALES {
                let s = hatched(metric, &json!({"pattern": pattern, "scale": scale}));
                check(s, at, &format!("{pattern} at {at:?}, metric {metric}"));
            }
        }
    }
}

#[test]
fn an_exploded_hatch_with_its_own_lines_draws_those_of_its_reference() {
    for at in SCALES {
        let custom = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
        check(custom, at, &format!("custom at {at:?}"));
        // A library pattern has its own lines once read from a file.
        let mut s = hatched(false, &json!({"pattern": "ANSI36", "scale": 10}));
        let d = reopened(s.doc().unwrap());
        assert!(!hatch(&d).1.pattern_lines.is_empty());
        s.open_drawing(d, "reopened.dxf", None);
        check(s, at, &format!("reopened at {at:?}"));
    }
}

#[test]
fn an_exploded_user_defined_hatch_keeps_its_angle_and_spacing_readable() {
    for at in SCALES {
        for double in [false, true] {
            let case = format!("user-defined at {at:?}, double {double}");
            let mut s = hatched(false, &json!({"pattern": "ANSI31", "scale": 1.3}));
            let h = hatch(s.doc().unwrap()).0;
            let set = |k: &mut EntityKind| {
                if let EntityKind::Hatch(h) = k {
                    h.pattern = USER_PATTERN.into();
                    h.pattern_lines = user_defined_lines(double);
                }
            };
            s.doc_mut().unwrap().modify_entity(h, |e| set(&mut e.kind)).unwrap();
            let mut s = check(s, at, &case);
            if double {
                continue;
            }
            // Its angle and scale alone still say what it draws, as they do for a new one.
            let drawn = strokes(s.doc().unwrap());
            let h = hatch(s.doc().unwrap()).0;
            s.doc_mut().unwrap().modify_entity(h, |e| set(&mut e.kind)).unwrap();
            assert_same_strokes(&strokes(s.doc().unwrap()), &drawn, &format!("{case}, lines made again"));
        }
    }
}

#[test]
fn an_evenly_scaled_reference_leaves_a_library_hatch_without_lines_of_its_own() {
    let s = check(hatched(false, &json!({"pattern": "ANSI31", "scale": 5})), [2.0, 2.0], "even");
    let h = hatch(s.doc().unwrap()).1;
    assert!(h.pattern_lines.is_empty(), "{:?}", h.pattern_lines);
    assert!((h.scale - 10.0).abs() < 1e-9, "{}", h.scale);
}
