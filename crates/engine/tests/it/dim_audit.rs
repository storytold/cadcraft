//! Dimension overrides can be intentional. The audit reports discrepancies without
//! changing the drawing, its selection, or the next Undo/Redo.
use std::sync::Arc;

use cadcraft_engine::{EngineError, Session};
use serde_json::{Value, json};

fn linear(s: &mut Session, from: f64, to: f64, text: &str) -> Value {
    s.execute("dimlinear", &json!({"p1":[from,0], "p2":[to,0], "at":[from,10], "text":text})).unwrap()["handle"].clone()
}

fn audit(s: &mut Session, params: Value) -> Value {
    s.execute("dimaudit", &params).unwrap()
}

#[test]
fn detects_one_inch_at_the_threshold_without_changing_selection_or_redo() {
    let mut s = Session::new();
    let h = linear(&mut s, 0., 555., "46'-4\"");
    s.execute("dimoverride", &json!({"handles":[h], "DIMLUNIT":4, "DIMDEC":2})).unwrap();
    linear(&mut s, 0., 555., "46'-3\"");
    s.execute("select", &json!({"handles":[h]})).unwrap();
    s.execute("line", &json!({"points":[[2,1],[3,1]]})).unwrap();
    s.undo().unwrap();
    let before = s.state().unwrap().doc.clone();
    let selection = s.selection();
    let result = audit(&mut s, json!({"tolerance":1.0}));
    assert_eq!(result["checked"], 2);
    assert_eq!(result["flagged"].as_array().unwrap().len(), 1);
    let row = &result["flagged"][0];
    assert_eq!(row["handle"], h);
    assert_eq!(row["shown"], "46'-4\"");
    assert_eq!(row["measuredText"], "46'-3\"");
    assert_eq!(row["measured"], 555.);
    assert_eq!(row["delta"], 1.);
    assert!(audit(&mut s, json!({"tolerance":1.1}))["flagged"].as_array().unwrap().is_empty());
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(s.selection(), selection);
    assert!(s.redo().unwrap().is_some());
    assert_eq!(s.doc().unwrap().model.len(), 3);
}

#[test]
fn translating_a_dimension_preserves_the_inclusive_threshold() {
    let mut s = Session::new();
    let near = linear(&mut s, 0.1, 555.1, "46'-4\"");
    let far = linear(&mut s, 65000.1, 65555.1, "46'-4\"");
    // This also displays as 46'-3", but the actual difference is only 0.99".
    let below = linear(&mut s, 65000.1, 65555.11, "46'-4\"");
    s.execute("dimoverride", &json!({"handles":[near, far, below], "DIMLUNIT":4, "DIMDEC":2})).unwrap();
    let scaled = linear(&mut s, 65555.1, 65000.1, "1111");
    s.execute("dimoverride", &json!({"handles":[scaled], "DIMLFAC":2})).unwrap();
    // Even when adjacent coordinates are more than 0.01 apart, an exact
    // 555-unit span must not turn a 0.99-unit difference into a finding.
    let origin = 1e14;
    linear(&mut s, origin, origin + 555., "555.99");
    linear(&mut s, origin + 0.25, origin + 555.75, "556.49");
    let result = audit(&mut s, json!({"tolerance":1.0}));
    let flagged: Vec<_> = result["flagged"].as_array().unwrap().iter().map(|row| &row["handle"]).collect();
    assert_eq!(flagged, [&near, &far, &scaled]);
    assert_eq!(audit(&mut s, json!({"tolerance":1.000001}))["flaggedCount"], 0);
}

#[test]
fn finer_overrides_match_the_geometry_at_zero_tolerance_after_translation() {
    let mut s = Session::new();
    for origin in [0.1, 65000.1, 16_777_016.1] {
        for (unit, exact) in [(4, "46'-3 1/16\""), (2, "555.0625")] {
            let h = linear(&mut s, origin, origin + 555.0625, exact);
            s.execute("dimoverride", &json!({"handles":[h], "DIMLUNIT":unit, "DIMDEC":2})).unwrap();
        }
    }
    // A real difference smaller than the displayed precision still counts.
    let changed = linear(&mut s, 65000.1, 65555.1625, "555.0626");
    s.execute("dimoverride", &json!({"handles":[changed], "DIMLUNIT":2, "DIMDEC":2})).unwrap();
    let result = audit(&mut s, json!({}));
    assert_eq!(result["reviewCount"], 0);
    assert_eq!(result["flaggedCount"], 1, "{result}");
    assert_eq!(result["flagged"][0]["handle"], changed);
}

#[test]
fn finer_overrides_preserve_the_threshold_after_translation() {
    let mut s = Session::new();
    let mut expected = Vec::new();
    for origin in [0.1, 65000.1, 16_777_016.1] {
        for (unit, over) in [(4, "46'-4 1/16\""), (2, "556.0625")] {
            let at = linear(&mut s, origin, origin + 555.0625, over);
            let below = linear(&mut s, origin, origin + 555.0635, over);
            s.execute("dimoverride", &json!({"handles":[at, below], "DIMLUNIT":unit, "DIMDEC":2})).unwrap();
            expected.push(at);
        }
    }
    let result = audit(&mut s, json!({"tolerance":1.0}));
    let flagged: Vec<_> = result["flagged"].as_array().unwrap().iter().map(|row| row["handle"].clone()).collect();
    assert_eq!(flagged, expected);
    assert_eq!(audit(&mut s, json!({"tolerance":1.000001}))["flaggedCount"], 0);
}

#[test]
fn override_text_is_checked_as_a_whole_and_only_when_it_replaces_the_number() {
    let mut s = Session::new();
    for t in ["", "<>", "6 1/2", "6\\S1#2;\"", "{\\H0.7x;6.5}"] {
        linear(&mut s, 0., 6.5, t);
    }
    for t in ["EQ", "VERIFY 8", "<> TYP", " ", "6 1/0", "12\\P20"] {
        linear(&mut s, 0., 6.5, t);
    }
    let h = linear(&mut s, 0., 6.5, "6\\S1/4;\"");
    let r = audit(&mut s, json!({}));
    assert_eq!(r["checked"], 12);
    assert_eq!(r["review"].as_array().unwrap().len(), 6, "{r}");
    assert_eq!(r["flagged"].as_array().unwrap().len(), 1);
    assert_eq!(r["flagged"][0]["handle"], h);
    assert_eq!(r["flagged"][0]["delta"], 0.25);
}

#[test]
fn layer_filters_and_pages_use_the_scaled_measurement_in_each_space() {
    let mut s = Session::new();
    linear(&mut s, 0., 5., "99");
    s.execute("layer.new", &json!({"name":"Dim-A", "current":true})).unwrap();
    let model = linear(&mut s, 0., 10., "11");
    s.execute("dimoverride", &json!({"handles":[model], "DIMLFAC":-2})).unwrap();
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    let paper = linear(&mut s, 0., 10., "11");
    s.execute("dimoverride", &json!({"handles":[paper], "DIMLFAC":-2})).unwrap();
    let r = audit(&mut s, json!({"layers":["Other","dIM-?"], "limit":1}));
    assert_eq!(r["checked"], 2, "{r}");
    assert_eq!(r["flaggedCount"], 2);
    assert_eq!(r["flagged"][0]["handle"], model);
    assert_eq!(r["flagged"][0]["delta"], 1.);
    assert_eq!(r["truncated"], true);
    let next = audit(&mut s, json!({"layers":["DIM*"], "offset":1, "limit":1}));
    let row = &next["flagged"][0];
    assert_eq!(row["handle"], paper);
    assert_eq!(row["layout"], "Layout1");
    assert_eq!(row["layer"], "Dim-A");
    assert_eq!(row["delta"], 9.);
    let count = audit(&mut s, json!({"layout": "layout1", "limit": 0}));
    assert_eq!(count["checked"], 1);
    assert_eq!(count["flaggedCount"], 1);
    assert_eq!(count["truncated"], true);
    assert!(count["flagged"].as_array().unwrap().is_empty());
}

#[test]
fn a_formatted_measurement_is_not_an_error_and_the_geometry_wins_over_a_stale_value() {
    let mut s = Session::new();
    let ok = linear(&mut s, 0., 4.72, "9,4 mm");
    let wrong = linear(&mut s, 0., 4.72, "9,8 mm");
    s.execute("dimoverride", &json!({"handles":[ok,wrong], "DIMLFAC":2,"DIMDEC":1,"DIMDSEP":",","DIMPOST":"<> mm"})).unwrap();
    // A cached group 42 can agree with the override even when the definition points don't.
    let h = cadcraft_engine::doc::Handle::parse_hex(wrong.as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_engine::doc::EntityKind::Dimension(dm) = &mut e.kind {
                dm.measurement = 9.8;
            }
        })
        .unwrap();
    let r = audit(&mut s, json!({}));
    assert_eq!(r["flagged"].as_array().unwrap().len(), 1, "{r}");
    let row = &r["flagged"][0];
    assert_eq!(row["handle"], wrong);
    assert_eq!(row["measuredText"], "9,4 mm");
    assert!((row["delta"].as_f64().unwrap() - 0.36).abs() < 1e-10);
    assert_eq!(r["reviewCount"], 0);
}

fn override_text(s: &mut Session, h: &Value, text: &str) {
    s.execute("dimedit", &json!({"handles":[h], "mode":"new", "text":text})).unwrap();
}

#[test]
fn angles_have_their_own_threshold_and_radius_and_diameter_symbols_are_not_notes() {
    let mut s = Session::new();
    let angle = s.execute("dimangular", &json!({"vertex":[0,0],"p1":[5,0],"p2":[0,5],"at":[2,2]})).unwrap();
    let arc = &angle["handle"];
    override_text(&mut s, arc, "89°30'");
    for (cmd, label) in [("dimradius", "R6"), ("dimdiameter", "%%c10")] {
        let d = s.execute(cmd, &json!({"center":[0,0],"point":[5,0]})).unwrap();
        override_text(&mut s, &d["handle"], label);
    }
    let r = audit(&mut s, json!({"tolerance": 3, "angleTolerance":0.5}));
    assert_eq!(r["reviewCount"], 0, "{r}");
    assert_eq!(r["flaggedCount"], 1, "{r}");
    assert_eq!(r["flagged"][0]["handle"], *arc);
    assert_eq!(r["flagged"][0]["unit"], "degrees");
    let r = audit(&mut s, json!({"angleTolerance":0.6}));
    assert_eq!(r["flaggedCount"], 1, "{r}");
    assert_eq!(r["flagged"][0]["shown"], "R6");
    assert_eq!(r["flagged"][0]["delta"], 1.);
}

#[test]
fn ambiguous_angles_require_review_even_if_the_command_line_accepts_them() {
    let mut s = Session::new();
    let d = s.execute("dimangular", &json!({"vertex": [0,0], "p1": [5,0], "p2": [0,5], "at": [2,2]})).unwrap();
    for label in ["--12°", "-+30d", "12°'", "25°30'15\"\"", "90°+5'", "N 90d E"] {
        override_text(&mut s, &d["handle"], label);
        let r = audit(&mut s, json!({}));
        assert_eq!(r["reviewCount"], 1, "{label}: {r}");
        assert_eq!(r["flaggedCount"], 0);
    }
    override_text(&mut s, &d["handle"], "89°30′36″");
    let r = audit(&mut s, json!({}));
    assert!((r["flagged"][0]["delta"].as_f64().unwrap() - 0.49).abs() < 1e-10);
}

#[test]
fn unattached_checks_the_actual_links_even_for_labels_without_overrides() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"DIMASSOC","value":2})).unwrap();
    s.execute("line", &json!({"points":[[0,0],[20,0]]})).unwrap();
    let attached = linear(&mut s, 0., 20., "21");
    let free = linear(&mut s, 30., 50., "");
    let r = audit(&mut s, json!({"checkAssociativity":true}));
    assert_eq!(r["flagged"][0]["handle"], attached);
    assert_eq!(r["flagged"][0]["associative"], true);
    assert_eq!(r["nonAssociativeCount"], 1);
    assert_eq!(r["nonAssociative"][0]["handle"], free);
    s.execute("dimdisassociate", &json!({"handles":[attached]})).unwrap();
    let r = audit(&mut s, json!({"checkAssociativity":true}));
    assert_eq!(r["nonAssociativeCount"], 2);
    assert_eq!(r["flagged"][0]["associative"], false);
}

#[test]
fn compares_joined_parts_with_a_baseline_in_either_direction() {
    let mut s = Session::new();
    let first = linear(&mut s, 0., 10., "11");
    let second = s.execute("dimcontinue", &json!({"points":[[18,0]]})).unwrap()["handles"][0].clone();
    let third = linear(&mut s, 26., 18., "");
    let overall = linear(&mut s, 26., 0., "");
    let r = audit(&mut s, json!({"checkChains":true}));
    assert_eq!(r["chainsChecked"], 1, "{r}");
    let chain = &r["chains"][0];
    assert_eq!(chain["handle"], overall);
    assert_eq!(chain["parts"], json!([first, second, third]));
    assert_eq!(chain["sum"], 27.);
    assert_eq!(chain["overall"], 26.);
    assert_eq!(chain["delta"], 1.);
    override_text(&mut s, &first, "10");
    let r = audit(&mut s, json!({"checkChains":true}));
    assert_eq!(r["chainsChecked"], 1);
    assert_eq!(r["chainCount"], 0);
}

#[test]
fn an_aligned_baseline_compares_displayed_lengths_even_when_each_part_rounded_correctly() {
    let mut s = Session::new();
    // Each diagonal has length 2.75. Individually these labels round to 3,
    // but together they disagree with the 5.5-unit baseline.
    let first = s.execute("dimaligned", &json!({"p1": [0,0], "p2": [1.65,2.2], "at": [0,3]})).unwrap();
    let total = s.execute("dimbaseline", &json!({"points": [[3.3,4.4]]})).unwrap();
    let second = s.execute("dimaligned", &json!({"p1": [3.3,4.4], "p2": [1.65,2.2], "at": [0,3]})).unwrap();
    s.execute("dimoverride", &json!({"handles": [first["handle"], second["handle"]], "DIMDEC": 0})).unwrap();
    let r = audit(&mut s, json!({"checkChains": true}));
    assert_eq!(r["flaggedCount"], 0);
    assert_eq!(r["chains"][0]["handle"], total["handles"][0], "{r}");
    assert_eq!(r["chains"][0]["delta"], 0.5);
    assert_eq!(audit(&mut s, json!({"checkChains": true, "tolerance": 0.6}))["chainCount"], 0);
}

#[test]
fn long_chains_keep_small_real_differences_but_not_accumulated_roundoff() {
    let mut s = Session::new();
    linear(&mut s, 0., 0.1, "");
    let pts: Vec<_> = (2..=1000).map(|i| [f64::from(i) / 10., 0.]).collect();
    s.execute("dimcontinue", &json!({"points":pts})).unwrap();
    let overall = linear(&mut s, 0., 100., "");
    let r = audit(&mut s, json!({"checkChains":true}));
    assert_eq!(r["chainsChecked"], 1);
    assert_eq!(r["chainCount"], 0);
    override_text(&mut s, &overall, "100.001");
    let r = audit(&mut s, json!({"checkChains":true}));
    assert_eq!(r["chains"][0]["handle"], overall);
    assert_eq!(r["chains"][0]["partCount"], 1000);
    assert_eq!(r["chains"][0]["partsTruncated"], true);
    assert!((r["chains"][0]["delta"].as_f64().unwrap() - 0.001).abs() < 1e-10);
}

#[test]
fn chain_checks_never_bridge_a_gap_or_resolve_an_ambiguous_part_by_drawing_order() {
    let mut s = Session::new();
    linear(&mut s, 0., 20., "25");
    linear(&mut s, 0., 10., "");
    linear(&mut s, 10.01, 20., "");
    s.execute("layer.new", &json!({"name":"Other", "current":true})).unwrap();
    linear(&mut s, 10., 20., "");
    s.execute("layer.current", &json!({"name":"0"})).unwrap();
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    linear(&mut s, 10., 20., "");
    let check = json!({"checkChains":true,"tolerance":0.1});
    assert_eq!(audit(&mut s, check.clone())["chainsChecked"], 0);
    s.execute("layout.set", &json!({"name":"Model"})).unwrap();
    linear(&mut s, 10., 20., "10");
    assert_eq!(audit(&mut s, check.clone())["chainCount"], 1);
    linear(&mut s, 10., 20., "15");
    assert_eq!(audit(&mut s, check)["chainsChecked"], 0);
}

#[test]
fn notes_and_stacked_limits_cannot_be_mistaken_for_a_single_numeric_override() {
    let mut s = Session::new();
    for text in ["1' - 6 1/2\"", "1′-6 1/2″", "1'6.5\"", "1'-6-1/2\"", "18-1/2\""] {
        linear(&mut s, 0., 18.5, text);
    }
    for text in ["1'--6\"", "1'-", "6\\X4", "\\S12^10;", "1/0", "12 ± 2"] {
        linear(&mut s, 0., 18.5, text);
    }
    let long = format!("{}123", "字".repeat(2000));
    linear(&mut s, 0., 18.5, &long);
    let r = audit(&mut s, json!({}));
    assert_eq!(r["flaggedCount"], 0, "{r}");
    assert_eq!(r["reviewCount"], 7, "{r}");
    assert_eq!(r["review"][6]["textTruncated"], true);
    assert_eq!(r["review"][6]["shownValue"], Value::Null);
}

#[test]
fn projections_and_oblique_extension_lines_use_the_same_length_as_the_drawing() {
    let mut s = Session::new();
    let sloped = json!({"p1":[3,1],"p2":[6,5],"at":[0,8],"rotation":0,"text":"5"});
    let projected = s.execute("dimlinear", &sloped).unwrap();
    s.execute("dimedit", &json!({"handles":[projected["handle"]],"mode":"oblique","angle":60})).unwrap();
    s.execute("dimaligned", &sloped).unwrap();
    let r = audit(&mut s, json!({}));
    assert_eq!(r["flaggedCount"], 1, "{r}");
    assert_eq!(r["flagged"][0]["handle"], projected["handle"]);
    assert_eq!(r["flagged"][0]["measured"], 3.);
    assert_eq!(r["flagged"][0]["delta"], 2.);
}

#[test]
fn bad_filters_are_refused_instead_of_running_an_unfiltered_scan() {
    let mut s = Session::new();
    for p in [
        json!({"tolerance":-1}),
        json!({"angleTolerance":"2"}),
        json!({"layers":[5]}),
        json!({"layers":[""]}),
        json!({"layout":"No such layout"}),
        json!({"limit":-1}),
        json!({"offset":0.5}),
        json!({"checkChains":1}),
        json!({"tol":1}),
    ] {
        let result = s.execute("dimaudit", &p);
        assert!(matches!(result, Err(EngineError::BadParams { .. })), "{p} returned {result:?}");
    }
}
