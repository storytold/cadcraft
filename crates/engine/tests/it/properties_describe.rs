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
    // A scale that is none is left out, and says so.
    for unusable in [json!("1:0"), json!(-2), json!("fit")] {
        let done = s.execute("properties.set", &json!({ "handles": [vp], "scale": unusable })).unwrap();
        assert_eq!(done["ignored"], json!(["scale"]), "{unusable}");
        assert_eq!(scale_of(&mut s, &vp)["display"], "1:37.5");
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
    assert_eq!((r["editable"].as_bool(), r["note"].as_str()), (Some(false), Some("Viewport is locked")));
    // With an unlocked viewport beside it the row still can't be edited, and neither is changed.
    let both = describe(&mut s, json!({ "handles": [other, vp] }));
    assert_eq!(row(&both, "Misc", "scale")["editable"], false);
    assert_eq!(row(&both, "Misc", "locked")["varies"], true);
    let e = s.execute("properties.set", &json!({ "handles": [other, vp], "scale": "1:20" })).unwrap_err();
    assert!(e.to_string().contains("is locked"), "{e}");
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
    let edit = |s: &mut Session, f: fn(&mut Viewport)| {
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
    edit(&mut s, |v| v.height = 0.0);
    assert!(scale_of(&mut s, &other)["value"].is_null());
    let e = s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:20" })).unwrap_err();
    assert!(e.to_string().contains("can't show the model"), "{e}");
    assert_eq!(scale_of(&mut s, &vp)["display"], "1:50");
    // Viewports of different heights take a scale together.
    edit(&mut s, |v| v.height = 40.0);
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:20" })).unwrap();
    assert_eq!((scale_of(&mut s, &vp)["display"].clone(), scale_of(&mut s, &other)["display"].clone()), (json!("1:20"), json!("1:20")));
    // The sheet's own viewport, at another scale, is not described and keeps its view.
    edit(&mut s, |v| (v.height, v.id) = (20.0, 1));
    let sheet = get(&s).view_height;
    let both = describe(&mut s, json!({ "handles": [vp, other] }));
    assert_eq!(row(&both, "Misc", "scale")["display"], "1:20");
    s.execute("properties.set", &json!({ "handles": [vp, other], "scale": "1:5" })).unwrap();
    assert_eq!(scale_of(&mut s, &vp)["display"], "1:5");
    assert_eq!(get(&s).view_height, sheet);
}
