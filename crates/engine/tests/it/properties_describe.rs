//! `properties.describe`: the Properties palette's rows for text, mtext, dimensions and layout
//! viewports, with shared values, *VARIES*, units, and the reason a row can't be edited.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn handle(r: &Value) -> String {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string()
}

fn last(s: &Session) -> String {
    s.doc().unwrap().model.last().unwrap().handle.hex()
}

fn describe(s: &mut Session, p: Value) -> Value {
    s.execute("properties.describe", &p).unwrap()
}

/// The row `key` in group `group`.
fn row<'a>(desc: &'a Value, group: &str, key: &str) -> &'a Value {
    let g = desc["groups"].as_array().unwrap().iter().find(|g| g["name"] == group).unwrap_or_else(|| panic!("no group {group}: {desc}"));
    g["rows"].as_array().unwrap().iter().find(|r| r["key"] == key).unwrap_or_else(|| panic!("no row {key} in {group}: {g}"))
}

fn group_names(desc: &Value) -> Vec<String> {
    desc["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().to_string()).collect()
}

/// A selection can name a curve twice. Only the distinct splines in the
/// described set count, and a mixed set has no total (#3976).
#[test]
fn spline_length_counts_each_filtered_curve_once() {
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::{Spline, Vec2};
    let mut s = Session::new();
    let [a, b] =
        [Vec2::new(3.0, 4.0), Vec2::new(0.0, 12.0)].map(|end| s.add_entity(EntityKind::Spline(Spline::from_line(Vec2::ZERO, end, 2))).unwrap().hex());
    let circle = handle(&s.execute("circle", &json!({ "center": [0, 0], "radius": 4 })).unwrap());
    let one = describe(&mut s, json!({ "handles": [a, a] }));
    let length = row(&one, "Geometry", "length");
    assert!((length["value"].as_f64().unwrap() - 5.0).abs() < 1e-10);
    assert_eq!(length["editable"], false);
    let mut mixed = json!({ "handles": [a, b, circle, a] });
    assert_eq!(group_names(&describe(&mut s, mixed.clone())), ["General"]);
    mixed["type"] = json!("spline");
    let filtered = describe(&mut s, mixed);
    assert_eq!(filtered["count"], 2);
    let sum = row(&filtered, "Geometry", "totalLength");
    assert_eq!(sum["display"], "17.0000");
    assert_eq!(sum["editable"], false);
    assert_eq!(sum["varies"], false);
}

/// Extra knots outside the active interval cannot hide a valid measurement.
#[test]
fn spline_length_checks_only_the_active_span() {
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::{Spline, Vec2};
    let mut s = Session::new();
    for (knots, expected) in [(vec![-1e-16, 0.0, 1.0, 1.0], "5.0000"), (vec![0.0; 4], "Not available")] {
        let mut line = Spline::from_line(Vec2::ZERO, Vec2::new(3.0, 4.0), 1);
        line.knots = knots;
        let h = s.add_entity(EntityKind::Spline(line)).unwrap().hex();
        let one = describe(&mut s, json!({ "handles": [h] }));
        assert_eq!(row(&one, "Geometry", "length")["display"], expected);
    }
}

/// The curve doubles back at t = 10/17, where x = 100/17. The length
/// includes the return from there to x = 3, even in a selection total.
#[test]
fn spline_length_counts_both_sides_of_a_fold() {
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::{Spline, Vec2};
    let mut s = Session::new();
    let fold = Spline::from_control(vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(3.0, 0.0)], 2);
    let line = Spline::from_control(vec![Vec2::ZERO, Vec2::new(3.0, 4.0)], 1);
    let [a, b] = [fold, line].map(|curve| s.add_entity(EntityKind::Spline(curve)).unwrap().hex());
    let one = describe(&mut s, json!({ "handles": [a] }));
    let both = describe(&mut s, json!({ "handles": [a, b] }));
    let length = row(&one, "Geometry", "length")["value"].as_f64().unwrap();
    let sum = row(&both, "Geometry", "totalLength")["value"].as_f64().unwrap();
    assert!((length - 149.0 / 17.0).abs() < 1e-9);
    assert!((sum - length - 5.0).abs() < 1e-9);
}

/// A finite integral can be a false zero, a missed turn, or an unfinished
/// approximation. None of those lengths belongs in a selection total.
#[test]
fn spline_length_rejects_unreliable_measurements_but_keeps_a_real_zero() {
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::{Spline, Vec2};
    let mut s = Session::new();
    let line = Spline::from_control(vec![Vec2::ZERO, Vec2::new(3.0, 4.0)], 1);
    let good = s.add_entity(EntityKind::Spline(line.clone())).unwrap().hex();
    let mut point = Spline::from_control(vec![Vec2::ZERO; 2], 1);
    point.weights = vec![1.0, 2.0];
    let zero = s.add_entity(EntityKind::Spline(point)).unwrap().hex();
    let one = describe(&mut s, json!({ "handles": [zero] }));
    assert_eq!(row(&one, "Geometry", "length")["value"].as_f64(), Some(0.0));
    let mut missing = line.clone();
    missing.weights = vec![0.0, 0.0];
    let mut skewed = line;
    skewed.weights = vec![1.0, 1e8];
    let mut shifted = Spline::from_control(vec![Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)], 2);
    shifted.weights = vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
    shifted.knots = vec![1e16, 1e16, 1e16, 1e16 + 2.0, 1e16 + 2.0, 1e16 + 2.0];
    let mut weighted_fold = Spline::from_control(vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::ZERO], 2);
    weighted_fold.weights = vec![1.0, 1e5, 1.0];
    let mut abrupt = Spline::from_control(vec![Vec2::ZERO, Vec2::X, Vec2::new(1.0, 1.0)], 2);
    abrupt.weights = vec![1.0, 1e9, 1e9];
    for curve in [missing, shifted, skewed, weighted_fold, abrupt] {
        let h = s.add_entity(EntityKind::Spline(curve)).unwrap().hex();
        for (handles, key) in [(json!([h]), "length"), (json!([good, h]), "totalLength")] {
            let desc = describe(&mut s, json!({ "handles": handles }));
            let value = row(&desc, "Geometry", key);
            assert!(value["value"].is_null() && value["note"].is_string(), "{value}");
            assert_eq!(value["display"], "Not available");
        }
    }
}

/// Never add just the curves we could measure (#3976). A full budget of
/// cubic control points fits on its own, but not with another curve.
#[test]
fn spline_length_is_unavailable_for_the_whole_set_if_one_cannot_be_measured() {
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::{Spline, Vec2};
    let mut s = Session::new();
    let line = Spline::from_line(Vec2::ZERO, Vec2::new(3.0, 4.0), 1);
    let mut tiny = line.clone();
    tiny.knots = vec![0.0, 0.0, 1e-16, 1e-16];
    let large = Spline::from_control((0..1024).map(|i| Vec2::new(f64::from(i), 0.0)).collect(), 3);
    let huge = Spline::from_control(vec![Vec2::new(-1e308, 0.0), Vec2::new(1e308, 0.0)], 1);
    let [a, b, t, h] = [line, large, tiny, huge].map(|spline| s.add_entity(EntityKind::Spline(spline)).unwrap().hex());
    let one = describe(&mut s, json!({ "handles": [b] }));
    assert_eq!(row(&one, "Geometry", "length")["display"], "1023.0000");
    for (other, reason) in [(b, "too complex"), (t, "knot"), (h, "cannot")] {
        let desc = describe(&mut s, json!({ "handles": [a, other] }));
        let total = row(&desc, "Geometry", "totalLength");
        assert_eq!(total["display"], "Not available");
        assert!(total["value"].is_null() && total["editable"] == false && total["varies"] == false);
        assert!(total["note"].as_str().unwrap().contains(reason), "{total}");
    }
}

#[test]
fn text_rows_share_values_and_vary() {
    let mut s = Session::new();
    let a = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 2.5 })).unwrap());
    let b = handle(&s.execute("text", &json!({ "at": [0, 5], "text": "B", "height": 1, "justify": "MC" })).unwrap());
    let one = describe(&mut s, json!({ "handles": [a] }));
    assert_eq!(group_names(&one), ["General", "Text", "Geometry", "Misc"]);
    let h = row(&one, "Text", "height");
    assert_eq!((h["value"].as_f64(), h["display"].as_str(), h["kind"].as_str()), (Some(2.5), Some("2.5000"), Some("distance")));
    assert_eq!(row(&one, "Text", "justify")["display"], "Left");
    assert_eq!(row(&one, "Text", "style")["value"], "Standard");
    assert!(row(&one, "Text", "style")["options"].as_array().unwrap().iter().any(|o| o["value"] == "Standard"));
    assert_eq!(row(&one, "Text", "text")["value"], "A");

    let both = describe(&mut s, json!({ "handles": [a, b] }));
    assert_eq!(both["count"], 2);
    let h = row(&both, "Text", "height");
    assert_eq!((h["varies"].as_bool(), h["display"].as_str(), h["value"].is_null()), (Some(true), Some("*VARIES*"), true));
    // Both are rotated 0 and in the same style.
    assert_eq!(row(&both, "Text", "rotation")["varies"], false);
    assert_eq!(row(&both, "Text", "style")["display"], "Standard");
    assert_eq!(row(&both, "Text", "justify")["varies"], true);
}

#[test]
fn mixed_selections_show_general_rows_unless_filtered() {
    let mut s = Session::new();
    let t = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 1 })).unwrap());
    s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    let c = last(&s);
    let mixed = describe(&mut s, json!({ "handles": [t, c] }));
    assert_eq!(group_names(&mixed), ["General"]);
    assert_eq!(mixed["types"], json!([{ "type": "Text", "count": 1 }, { "type": "Circle", "count": 1 }]));
    assert_eq!(row(&mixed, "General", "layer")["value"], "0");
    let texts = describe(&mut s, json!({ "handles": [t, c], "type": "text" }));
    assert_eq!((texts["filter"].as_str(), texts["count"].as_u64()), (Some("Text"), Some(1)));
    assert_eq!(group_names(&texts), ["General", "Text", "Geometry", "Misc"]);
    // An unknown filter describes everything.
    assert_eq!(describe(&mut s, json!({ "handles": [t, c], "type": "nope" }))["count"], 2);
    // Nothing selected, or handles that name nothing: no rows.
    assert_eq!(describe(&mut s, json!({ "handles": [] }))["groups"], json!([]));
    assert_eq!(describe(&mut s, json!({ "handles": ["FFFFFF"] }))["count"], 0);
}

#[test]
fn mtext_rows() {
    let mut s = Session::new();
    let r = s.execute("mtext", &json!({ "at": [0, 0], "text": "one\\Ptwo", "height": 3, "width": 40, "justify": "MC", "lineSpacing": 1.5 })).unwrap();
    let m = handle(&r);
    let d = describe(&mut s, json!({ "handles": [m] }));
    assert_eq!(group_names(&d), ["General", "Text", "Geometry"]);
    assert_eq!(row(&d, "Text", "justify")["value"], "MC");
    assert_eq!(row(&d, "Text", "justify")["display"], "Middle center");
    assert_eq!(row(&d, "Text", "text")["kind"], "contents");
    assert_eq!(row(&d, "Text", "lineSpacing")["value"], 1.5);
    // Line space distance: factor × height × 5/3.
    let dist = row(&d, "Text", "lineSpacingDistance")["value"].as_f64().unwrap();
    assert!((dist - 1.5 * 3.0 * 5.0 / 3.0).abs() < 1e-9, "{dist}");
    assert_eq!(row(&d, "Text", "lineSpacingStyle")["value"], "atLeast");
    assert_eq!(row(&d, "Text", "width")["value"], 40.0);
    let cols = row(&d, "Text", "columns");
    assert_eq!((cols["display"].as_str(), cols["editable"].as_bool()), (Some("None"), Some(false)));
}

#[test]
fn dimension_rows_come_from_the_style_and_its_overrides() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let dm = last(&s);
    let d = describe(&mut s, json!({ "handles": [dm] }));
    assert_eq!(group_names(&d), ["General", "Misc", "Lines & Arrows", "Text", "Fit", "Primary Units", "Alternate Units", "Tolerances"]);
    let th = row(&d, "Text", "textHeight");
    assert_eq!((th["value"].as_f64(), th["editable"].as_bool(), th.get("overridden")), (Some(0.18), Some(true), None));
    assert_eq!(row(&d, "Misc", "dimStyle")["value"], "Standard");
    assert_eq!(row(&d, "Text", "textAbove")["display"], "Centered");
    assert_eq!(row(&d, "Primary Units", "decimals")["display"], "0.0000");
    assert_eq!(row(&d, "Lines & Arrows", "arrowBlock1")["display"], "Closed filled");
    assert_eq!(row(&d, "Lines & Arrows", "dimLineColor")["value"], "ByBlock");
    let m = row(&d, "Text", "measurement");
    assert_eq!((m["editable"].as_bool(), m["display"].as_str()), (Some(false), Some("10.0000")));
    assert_eq!(row(&d, "Text", "textOverride")["value"], "");

    // A Properties edit is an override of this dimension; the row says so.
    let r = s.execute("properties.set", &json!({ "handles": [dm], "textHeight": 0.3 })).unwrap();
    assert_eq!(r["ignored"], json!([]));
    let d = describe(&mut s, json!({ "handles": [dm] }));
    let th = row(&d, "Text", "textHeight");
    assert_eq!((th["value"].as_f64(), th["overridden"].as_bool()), (Some(0.3), Some(true)));
    // The style itself is unchanged.
    let st = s.execute("dimstyle.list", &json!({ "name": "Standard" })).unwrap();
    assert_eq!(st["variables"]["DIMTXT"], 0.18);
}

#[test]
fn a_fixed_height_text_style_decides_dimension_text_height() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Fixed", "height": 0.5, "current": false })).unwrap();
    s.execute("dimstyle", &json!({ "name": "FixedDims", "textStyle": "Fixed" })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let dm = last(&s);
    let d = describe(&mut s, json!({ "handles": [dm] }));
    let th = row(&d, "Text", "textHeight");
    assert_eq!((th["editable"].as_bool(), th["display"].as_str()), (Some(false), Some("0.5000")));
    assert!(th["note"].as_str().unwrap().contains("Fixed"), "{th}");
    // Fixed heights that differ vary, whatever their DIMTXT says.
    s.execute("style", &json!({ "name": "Large", "height": 0.75, "current": false })).unwrap();
    s.execute("dimstyle", &json!({ "name": "LargeDims", "textStyle": "Large" })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 10], "p2": [10, 10], "at": [5, 13] })).unwrap();
    let large = last(&s);
    let d = describe(&mut s, json!({ "handles": [dm, large] }));
    let th = row(&d, "Text", "textHeight");
    assert_eq!((th["editable"].as_bool(), th["display"].as_str()), (Some(false), Some("*VARIES*")));
}

#[test]
fn measurements_read_as_each_dimension_writes_them() {
    let mut s = Session::new();
    let shown =
        |s: &mut Session, hs: Value| row(&describe(s, json!({ "handles": hs })), "Text", "measurement")["display"].as_str().unwrap().to_string();
    s.execute("dimangular", &json!({ "vertex": [0, 0], "p1": [10, 0], "p2": [0, 10], "at": [3, 3] })).unwrap();
    let angle = last(&s);
    assert_eq!(shown(&mut s, json!([angle])), "90°");
    // In the dimension's angle format.
    s.execute("properties.set", &json!({ "handles": [angle], "angularUnit": 3, "angularDecimals": 2 })).unwrap();
    assert_eq!(shown(&mut s, json!([angle])), "1.57r");
    // The same length written at two precisions varies.
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let a = last(&s);
    s.execute("dimlinear", &json!({ "p1": [0, 20], "p2": [10, 20], "at": [5, 23] })).unwrap();
    let b = last(&s);
    assert_eq!(shown(&mut s, json!([a, b])), "10.0000");
    s.execute("properties.set", &json!({ "handles": [b], "precision": 1 })).unwrap();
    assert_eq!(shown(&mut s, json!([a, b])), "*VARIES*");
}

#[test]
fn rows_show_lengths_in_the_drawing_units() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "LUNITS", "value": 4 })).unwrap();
    let t = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 18 })).unwrap());
    let d = describe(&mut s, json!({ "handles": [t] }));
    assert_eq!(row(&d, "Text", "height")["display"], "1'-6\"");
    assert_eq!(row(&d, "Text", "height")["value"], 18.0);
}

#[test]
fn hostile_requests_never_panic() {
    let mut s = Session::new();
    let t = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 1 })).unwrap());
    for p in [json!({}), json!({ "handles": "x" }), json!({ "handles": [t, t, t] }), json!({ "handles": [t], "type": 5 }), json!({ "type": "Text" })]
    {
        let _ = s.execute("properties.describe", &p);
    }
    // Duplicates count once.
    assert_eq!(describe(&mut s, json!({ "handles": [t, t] }))["count"], 1);
}

#[test]
fn rotations_show_as_the_drawing_measures_directions() {
    let mut s = Session::new();
    s.execute("text", &json!({ "at": [0, 0], "text": "N", "height": 1, "rotation": 2.22729505553431 })).unwrap();
    // Clockwise from north (ANGBASE 90, ANGDIR 1): AutoCAD shows the text turned 2.23° as 87.77
    // (#1275); the value stays from +X counterclockwise, as properties.set takes it.
    for (name, value) in [("ANGDIR", json!(1)), ("ANGBASE", json!(90)), ("AUPREC", json!(2))] {
        s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
    }
    let h = last(&s);
    let desc = describe(&mut s, json!({ "handles": [h] }));
    let r = row(&desc, "Text", "rotation");
    assert_eq!(r["kind"], "direction");
    assert_eq!(r["display"], "87.77");
    assert!((r["value"].as_f64().unwrap() - 2.22729505553431).abs() < 1e-9);
}

#[test]
fn empty_arrowheads_read_as_the_ones_drawn() {
    use cadcraft_engine::doc::DimStyle;
    use cadcraft_engine::properties::{DIM_PROPS, dim_value};
    let st = serde_json::to_value(DimStyle { arrow_block: "_DOT".into(), ..DimStyle::default() }).unwrap();
    let p = |field: &str| DIM_PROPS.iter().find(|p| p.field == field).unwrap();
    // An empty per-end arrowhead draws DIMBLK's; an empty leader arrowhead is closed filled.
    assert_eq!(dim_value(p("arrowBlock1"), &st), json!("_DOT"));
    assert_eq!(dim_value(p("arrowBlock"), &st), json!("_DOT"));
    assert_eq!(dim_value(p("leaderArrowBlock"), &st), json!(""));
}

/// Float noise is no difference between two objects' values (7 and 7.0000000000001), but values
/// the display rounds alike still vary (7 and 7.000001 both show as 7.0000).
#[test]
fn float_noise_does_not_vary_but_a_real_difference_does() {
    let mut s = Session::new();
    let a = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 7.0 })).unwrap());
    let b = handle(&s.execute("text", &json!({ "at": [0, 5], "text": "B", "height": 7.0 + 1e-13 })).unwrap());
    let both = describe(&mut s, json!({ "handles": [a.clone(), b.clone()] }));
    let h = row(&both, "Text", "height");
    assert_eq!((h["varies"].as_bool(), h["display"].as_str()), (Some(false), Some("7.0000")));
    s.execute("properties.set", &json!({ "handles": [b.clone()], "height": 7.000001 })).unwrap();
    let both = describe(&mut s, json!({ "handles": [a, b] }));
    assert_eq!(row(&both, "Text", "height")["varies"], true);
}

/// A viewport on Layout1 at 1:50, by handle.
fn viewport(s: &mut Session) -> String {
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    s.execute("viewport.set", &json!({ "handle": vp, "scale": "1:50" })).unwrap();
    vp
}

fn scale_of(s: &mut Session, vp: &str) -> Value {
    row(&describe(s, json!({ "handles": [vp] })), "Misc", "scale").clone()
}

#[test]
fn a_viewport_scale_reads_as_a_ratio_and_takes_one() {
    let mut s = Session::new();
    let vp = viewport(&mut s);
    let r = scale_of(&mut s, &vp);
    assert_eq!((r["display"].as_str(), r["kind"].as_str(), r["editable"].as_bool()), (Some("1:50"), Some("scale"), Some(true)));
    assert!((r["value"].as_f64().unwrap() - 0.02).abs() < 1e-12);
    // A ratio, as the row shows it, and a number of paper units per model unit are both taken.
    for (given, shown) in [(json!("1:20"), "1:20"), (json!(2), "2:1"), (json!("1:37.5"), "1:37.5")] {
        let done = s.execute("properties.set", &json!({ "handles": [vp], "scale": given })).unwrap();
        assert_eq!(done["ignored"], json!([]), "{given}");
        assert_eq!(scale_of(&mut s, &vp)["display"], shown);
    }
    // A scale that is none, asked for alone, is refused: nothing to undo, and Redo is kept.
    s.execute("undo", &json!({})).unwrap();
    let before = scale_of(&mut s, &vp)["value"].clone();
    for unusable in [json!("1:0"), json!(-2), json!("-1:-50"), json!("fit")] {
        s.execute("properties.set", &json!({ "handles": [vp], "scale": unusable })).unwrap_err();
        assert_eq!(scale_of(&mut s, &vp)["value"], before, "{unusable}");
    }
    s.execute("redo", &json!({})).unwrap();
    assert_ne!(scale_of(&mut s, &vp)["value"], before);
    // Beside a change that is made, it is reported as ignored.
    let done = s.execute("properties.set", &json!({ "handles": [vp], "scale": "fit", "locked": true })).unwrap();
    assert_eq!(done["ignored"], json!(["scale"]));
    assert_eq!(row(&describe(&mut s, json!({ "handles": [vp] })), "Misc", "locked")["value"], true);
    // No scale at all is no request, as for an insert.
    let done = s.execute("properties.set", &json!({ "handles": [vp], "scale": null })).unwrap();
    assert_eq!(done["ignored"], json!(["scale"]));
}

#[test]
fn a_scale_beside_another_object_is_not_a_viewport_scale() {
    use cadcraft_engine::doc::{EntityKind, Handle};
    let mut s = Session::new();
    let vp = viewport(&mut s);
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [line], "keep": "delete" })).unwrap();
    let ins = handle(&s.execute("insert", &json!({ "name": "B", "at": [0, 0] })).unwrap());
    let ins_scale = |s: &Session| match &s.doc().unwrap().entity(Handle::parse_hex(&ins).unwrap()).unwrap().kind {
        EntityKind::Insert(i) => i.scale.x,
        _ => unreachable!(),
    };
    // `scale` is an insert's key too: with one in the call it is the insert's, and the viewport
    // keeps its own, locked or not.
    let done = s.execute("properties.set", &json!({ "handles": [ins, vp], "scale": 2 })).unwrap();
    assert_eq!(done["ignored"], json!([]));
    assert_eq!((ins_scale(&s), scale_of(&mut s, &vp)["display"].clone()), (2.0, json!("1:50")));
    s.execute("properties.set", &json!({ "handles": [vp], "locked": true })).unwrap();
    s.execute("properties.set", &json!({ "handles": [ins, vp], "scale": 3 })).unwrap();
    assert_eq!((ins_scale(&s), scale_of(&mut s, &vp)["display"].clone()), (3.0, json!("1:50")));
    s.execute("properties.set", &json!({ "handles": [vp], "locked": false })).unwrap();
    // An object the call leaves out, on a locked layer, still makes it a mixed call.
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    s.execute("properties.set", &json!({ "handles": [ins], "layer": "L" })).unwrap();
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    let done = s.execute("properties.set", &json!({ "handles": [ins, vp], "scale": 4 })).unwrap();
    assert_eq!((done["locked"].clone(), done["ignored"].clone()), (json!(1), json!(["scale"])));
    assert_eq!((ins_scale(&s), scale_of(&mut s, &vp)["display"].clone()), (3.0, json!("1:50")));
    // Beside an object that has no scale, the key is no one's, usable or not.
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    for given in [json!("1:20"), json!("fit")] {
        let done = s.execute("properties.set", &json!({ "handles": [vp, line], "scale": given })).unwrap();
        assert_eq!(done["ignored"], json!(["scale"]), "{given}");
        assert_eq!(scale_of(&mut s, &vp)["display"], "1:50");
    }
}

#[test]
fn a_locked_viewport_keeps_its_scale_until_it_is_unlocked() {
    let mut s = Session::new();
    let vp = viewport(&mut s);
    let other = s.execute("mview", &json!({ "p1": [0, 120], "p2": [200, 220] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    s.execute("viewport.set", &json!({ "handle": other, "scale": "1:50" })).unwrap();
    s.execute("properties.set", &json!({ "handles": [vp], "locked": true })).unwrap();
    let r = scale_of(&mut s, &vp);
    assert_eq!((r["editable"].as_bool(), r["note"].is_string()), (Some(false), true));
    // With an unlocked viewport beside it the row still can't be edited, and neither is changed.
    let both = describe(&mut s, json!({ "handles": [other, vp] }));
    assert_eq!(row(&both, "Misc", "scale")["editable"], false);
    assert_eq!(row(&both, "Misc", "locked")["varies"], true);
    let e = s.execute("properties.set", &json!({ "handles": [other, vp], "scale": "1:20" })).unwrap_err();
    assert!(e.to_string().contains(&vp), "{e}");
    assert_eq!((scale_of(&mut s, &vp)["display"].clone(), scale_of(&mut s, &other)["display"].clone()), (json!("1:50"), json!("1:50")));
    // Unlocking in the same call lets the scale through.
    s.execute("properties.set", &json!({ "handles": [vp], "locked": false, "scale": "1:20" })).unwrap();
    let r = scale_of(&mut s, &vp);
    assert_eq!((r["display"].as_str(), r["editable"].as_bool()), (Some("1:20"), Some(true)));
}

#[test]
fn a_scale_goes_to_every_selected_viewport_or_to_none() {
    use cadcraft_engine::doc::{EntityKind, Handle, Viewport};
    let mut s = Session::new();
    let vp = viewport(&mut s);
    let other = s.execute("mview", &json!({ "p1": [0, 120], "p2": [200, 220] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    let h = Handle::parse_hex(&other).unwrap();
    let get = |s: &Session| match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        _ => unreachable!(),
    };
    let edit = |s: &mut Session, h: Handle, f: fn(&mut Viewport)| {
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    f(v);
                }
            })
            .unwrap();
    };
    // A viewport without a height, as a file can hold one, has no scale to show or take.
    edit(&mut s, h, |v| v.height = 0.0);
    assert!(scale_of(&mut s, &other)["value"].is_null());
    // Beside one that has a scale, the row varies, whichever is first.
    for order in [[&vp, &other], [&other, &vp]] {
        assert_eq!(row(&describe(&mut s, json!({ "handles": order })), "Misc", "scale")["varies"], true);
    }
    let e = s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:20" })).unwrap_err();
    assert!(e.to_string().contains(&other), "{e}");
    assert_eq!(scale_of(&mut s, &vp)["display"], "1:50");
    // Nor has one too low on the sheet for `mspace` to enter, though it shows a scale.
    edit(&mut s, h, |v| (v.height, v.view_height) = (1e-12, 5e-11));
    assert_eq!(scale_of(&mut s, &other)["display"], "1:50");
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:20" })).unwrap_err();
    assert_eq!(scale_of(&mut s, &vp)["display"], "1:50");
    // Nor does a scale that leaves the smaller one a view `mspace` can't enter (40 / 4e13 is
    // the height it stops at): neither changes.
    edit(&mut s, h, |v| v.height = 40.0);
    let was = (scale_of(&mut s, &vp)["value"].clone(), scale_of(&mut s, &other)["value"].clone());
    let e = s.execute("properties.set", &json!({ "handles": [vp, other], "scale": 4e13 })).unwrap_err();
    assert!(e.to_string().contains(&other), "{e}");
    assert_eq!((scale_of(&mut s, &vp)["value"].clone(), scale_of(&mut s, &other)["value"].clone()), was);
    // Nor one so small that the viewport, though its view is one a number holds, would have no
    // scale to show.
    edit(&mut s, h, |v| v.height = 1.0);
    s.execute("properties.set", &json!({ "handles": [other], "scale": 1e-308 })).unwrap_err();
    edit(&mut s, h, |v| v.height = 40.0);
    assert_eq!((scale_of(&mut s, &vp)["value"].clone(), scale_of(&mut s, &other)["value"].clone()), was);
    // Scales that differ read as varying whichever viewport is first, though the middle one
    // of three is a rounding from each of the others.
    let third = s.execute("mview", &json!({ "p1": [0, 240], "p2": [200, 340] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    for (handle, scale) in [(&vp, "1:1250000"), (&other, "1:1250000.000001"), (&third, "1:1250000.000002")] {
        s.execute("properties.set", &json!({ "handles": [handle], "scale": scale })).unwrap();
    }
    for order in [[&vp, &other, &third], [&other, &vp, &third]] {
        assert_eq!(row(&describe(&mut s, json!({ "handles": order })), "Misc", "scale")["varies"], true);
    }
    // However small they are.
    s.execute("properties.set", &json!({ "handles": [vp], "scale": 1e-13 })).unwrap();
    s.execute("properties.set", &json!({ "handles": [other], "scale": 5e-13 })).unwrap();
    assert_eq!(row(&describe(&mut s, json!({ "handles": [vp, other] })), "Misc", "scale")["varies"], true);
    // Viewports of different heights take a scale together, and it is one scale: the heights
    // divide to numbers a rounding apart.
    for given in ["1:20", "183:128", "12800003:128", "1:100000.0000185"] {
        s.execute("properties.set", &json!({ "handles": [vp, other], "scale": given })).unwrap();
        let both = describe(&mut s, json!({ "handles": [vp, other] }));
        assert_eq!(
            (row(&both, "Misc", "scale")["varies"].clone(), scale_of(&mut s, &vp)["display"].clone()),
            (json!(false), scale_of(&mut s, &other)["display"].clone()),
            "{given}"
        );
    }
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:20" })).unwrap();
    // The sheet's own viewport, at another scale, is not described and keeps its view.
    edit(&mut s, h, |v| (v.height, v.id) = (20.0, 1));
    let sheet = get(&s).view_height;
    let both = describe(&mut s, json!({ "handles": [vp, other] }));
    assert_eq!(row(&both, "Misc", "scale")["display"], "1:20");
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:5" })).unwrap();
    assert_eq!(scale_of(&mut s, &vp)["display"], "1:5");
    assert_eq!(get(&s).view_height, sheet);
    // Beside the sheet's viewport a scale that is none is still refused.
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:0" })).unwrap_err();
}

#[test]
fn dimension_precision_options_follow_unit_format() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let dm = last(&s);
    let labels = |r: &Value| r["options"].as_array().unwrap().iter().map(|o| o["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    // Architectural primary units: feet-inch fractions for both Precision and Tolerance precision.
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "linearUnit": 4 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    let dec = row(&d, "Primary Units", "decimals");
    assert_eq!(dec["display"], "0'-0 1/16\"");
    assert_eq!(
        labels(dec),
        ["0'-0\"", "0'-0 1/2\"", "0'-0 1/4\"", "0'-0 1/8\"", "0'-0 1/16\"", "0'-0 1/32\"", "0'-0 1/64\"", "0'-0 1/128\"", "0'-0 1/256\""]
    );
    let tol = row(&d, "Tolerances", "tolDecimals");
    assert_eq!(tol["display"], "0'-0 1/16\"");
    assert_eq!(labels(tol)[1], "0'-0 1/2\"");

    // Fractional, Engineering, and Scientific primary units.
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "linearUnit": 5, "decimals": 3 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    let dec = row(&d, "Primary Units", "decimals");
    assert_eq!(dec["display"], "0 1/8");
    assert_eq!(labels(dec)[0], "0");
    assert_eq!(labels(dec)[8], "0 1/256");

    s.execute("properties.set", &json!({ "handles": [dm.clone()], "linearUnit": 3, "decimals": 2 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Primary Units", "decimals")["display"], "0'-0.00\"");

    s.execute("properties.set", &json!({ "handles": [dm.clone()], "linearUnit": 1, "decimals": 2 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Primary Units", "decimals")["display"], "0.00E+00");

    // Alternate units (stacked and unstacked Architectural / Fractional).
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "altUnit": 6, "altDecimals": 4 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Alternate Units", "altDecimals")["display"], "0'-0 1/16\"");
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "altUnit": 7, "altDecimals": 2 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Alternate Units", "altDecimals")["display"], "0 1/4");

    // Angular precision follows angularUnit (DMS, Gradians, Radians), as the dimension renders it.
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "angularUnit": 1, "angularDecimals": 3 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Primary Units", "angularDecimals")["display"], "0°0'0\"");
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "angularUnit": 2, "angularDecimals": 2 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Primary Units", "angularDecimals")["display"], "0.00g");
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "angularUnit": 3, "angularDecimals": 2 })).unwrap();
    let d = describe(&mut s, json!({ "handles": [dm.clone()] }));
    assert_eq!(row(&d, "Primary Units", "angularDecimals")["display"], "0.00r");

    // Mixed linear units across selected dimensions fall back to generic decimal labels.
    s.execute("dimlinear", &json!({ "p1": [0, 20], "p2": [10, 20], "at": [5, 23] })).unwrap();
    let other = last(&s);
    s.execute("properties.set", &json!({ "handles": [dm.clone()], "linearUnit": 4, "decimals": 4 })).unwrap();
    let both = describe(&mut s, json!({ "handles": [dm, other] }));
    assert_eq!(row(&both, "Primary Units", "decimals")["display"], "0.0000");
}
