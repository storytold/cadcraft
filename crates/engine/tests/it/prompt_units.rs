//! #4493: the lengths the draw, LENGTHEN and radius measure prompts show are in the drawing's
//! units (LUNITS and LUPREC); areas, percentages and angles are not lengths and stay as they are.

use cadcraft_engine::Session;
use serde_json::json;

/// (LUNITS, LUPREC): architectural to 1/16", decimal to four places, decimal to two.
const UNITS: [(i64, i64); 3] = [(4, 4), (2, 4), (2, 2)];

// One length as shown in each of `UNITS`.
const ZERO: [&str; 3] = ["0'-0\"", "0.0000", "0.00"];
const ONE: [&str; 3] = ["0'-1\"", "1.0000", "1.00"];
const TEN: [&str; 3] = ["0'-10\"", "10.0000", "10.00"];
const SIZE: [&str; 3] = ["1'-1 3/8\"", "13.3750", "13.38"];
const TWICE: [&str; 3] = ["2'-2 3/4\"", "26.7500", "26.75"];

/// A drawing in the given units whose remembered lengths are all 13.375, with two lines from the
/// origin, an arc of one radian around 0,50 and a circle around 0,100, each 13.375 in size.
fn session((lunits, luprec): (i64, i64)) -> Session {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "LUNITS", "value": lunits })).unwrap();
    s.execute("setvar", &json!({ "name": "LUPREC", "value": luprec })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [13.375, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [0, 13.375]] })).unwrap();
    s.execute("arc", &json!({ "center": [0, 50], "radius": 13.375, "start": 0, "end": 1f64.to_degrees() })).unwrap();
    s.execute("circle", &json!({ "center": [0, 100], "radius": 13.375 })).unwrap();
    let header = &mut s.doc_mut().unwrap().header;
    for name in ["CIRCLERAD", "OFFSETDIST", "DONUTID", "DONUTOD"] {
        header.set_f64(name, 13.375);
    }
    s
}

#[test]
fn default_lengths_are_shown_in_the_drawings_units() {
    for (script, message, shown) in [
        ("CIRCLE 0,0\n", "Specify radius of circle", SIZE),
        ("CIRCLE T 5,0 0,5\n", "Specify radius of circle", SIZE),
        ("XLINE O\n", "Specify offset distance", SIZE),
        ("DONUT\n", "Specify inside diameter of donut", SIZE),
        ("DONUT 1\n", "Specify outside diameter of donut", SIZE),
        ("RECTANG C\n", "Specify first chamfer distance for rectangles", ZERO),
        ("RECTANG C 13.375\n", "Specify second chamfer distance for rectangles", SIZE),
        ("RECTANG F 13.375 F\n", "Specify fillet radius for rectangles", SIZE),
        ("RECTANG W 13.375 W\n", "Specify line width for rectangles", SIZE),
        ("RECTANG E 13.375 E\n", "Specify the elevation for rectangles", SIZE),
        ("RECTANG T 13.375 T\n", "Specify thickness for rectangles", SIZE),
        ("RECTANG 0,0 D\n", "Specify length for rectangles", TEN),
        ("RECTANG 0,0 D 1\n", "Specify width for rectangles", TEN),
        ("RECTANG 0,0 A 50 L\n", "Enter rectangle length", TEN),
        ("RECTANG 0,0 A 50 W\n", "Enter rectangle width", TEN),
        ("LENGTHEN DE\n", "Enter delta length", ZERO),
        ("LENGTHEN T\n", "Specify total length", ONE),
        // Not lengths.
        ("RECTANG 0,0 A\n", "Enter area of rectangle in current units", ["100.0000"; 3]),
        ("LENGTHEN P\n", "Enter percentage length", ["100.0000"; 3]),
        ("LENGTHEN T A\n", "Specify total angle", ["57"; 3]),
    ] {
        for (units, shown) in UNITS.into_iter().zip(shown) {
            let mut s = session(units);
            s.script(script).unwrap();
            let p = s.current_prompt().unwrap();
            assert_eq!((p.message.as_str(), p.default.as_deref()), (message, Some(shown)), "{script:?} in {units:?}");
        }
    }
}

#[test]
fn measured_lengths_are_shown_in_the_drawings_units() {
    for (script, before, shown, after) in [
        ("LENGTHEN 5,0\n", "Current length: ", SIZE, ""),
        ("LENGTHEN 13.375,50\n", "Current length: ", SIZE, ", included angle: 57"),
        ("MEASUREGEOM R 13.375,100\n", "Radius = ", SIZE, ""),
        ("MEASUREGEOM R 13.375,100\n", "Diameter = ", TWICE, ""),
    ] {
        for (units, shown) in UNITS.into_iter().zip(shown) {
            let mut s = session(units);
            s.script(script).unwrap();
            let line = format!("{before}{shown}{after}");
            assert!(s.log.contains(&line), "{script:?} in {units:?}: {line} not in {:?}", s.log);
        }
    }
}
