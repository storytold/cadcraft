//! DIMTEDIT at the command line and in scripts: "Select dimension", then a new text location or
//! Left/Right/Center/Home/Angle.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;

fn the_dim(s: &Session) -> Dimension {
    s.doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(d) => Some(d.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn dimtedit_moves_justifies_rotates_and_homes_typed_text() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 10,0 5,3\n").unwrap();
    // Pick the dimension on its dimension line, then a new text location.
    s.script("dimtedit 2,3\n").unwrap();
    let p = s.prompt_text();
    assert!(p.contains("Specify new location for dimension text") && p.contains("[Left/Right/Center/Home/Angle]"), "{p}");
    s.script("7,6\n").unwrap();
    assert!(s.running.is_none());
    let d = the_dim(&s);
    assert!(d.user_text_pos && d.text_mid.xy().dist(Vec2::new(7.0, 6.0)) < 1e-9, "{:?}", d.text_mid);
    // DIMTMOVE 0 (the default): the dimension line moved with the text, now through y = 6.
    assert!((d.defpt.y - 6.0).abs() < 1e-9, "{:?}", d.defpt);

    s.script("dimtedit 2,6 h\n").unwrap();
    assert!(!the_dim(&s).user_text_pos, "Home puts the text back");

    s.script("dimtedit 2,6 l\n").unwrap();
    assert_eq!(the_dim(&s).overrides.get("textJust").and_then(|v| v.as_i64()), Some(1));

    s.script("dimtedit 2,6 a 30\n").unwrap();
    assert!(s.running.is_none());
    assert!((the_dim(&s).text_rotation - 30f64.to_radians()).abs() < 1e-9);

    // Something other than a dimension is refused and the prompt stays.
    s.script("line 20,20 30,20\n\ndimtedit 25,20\n").unwrap();
    assert!(s.prompt_text().contains("Select dimension"), "{}", s.prompt_text());
    s.script("2,6 c\n").unwrap();
    assert!(s.running.is_none());
    assert_eq!(the_dim(&s).overrides.get("textJust").and_then(|v| v.as_i64()), Some(0));
}

/// The text position the dimension is drawn with.
fn text_pos(s: &Session) -> Vec2 {
    cadcraft_engine::render::dimension_in(s.doc().unwrap(), &the_dim(s)).text_pos
}

#[test]
fn center_brings_text_that_does_not_fit_back_between_the_extension_lines() {
    let mut s = Session::new();
    // "1.0000" does not fit between extension lines 1 apart: best fit puts it outside (#3114).
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    assert!(text_pos(&s).x > 1.0, "{:?}", text_pos(&s));
    s.script("dimtedit 0.5,1 c\n").unwrap();
    assert!(s.running.is_none());
    let p = text_pos(&s);
    assert!((p.x - 0.5).abs() < 1e-9 && (p.y - 1.0).abs() < 1e-9, "Center puts the text mid-line: {p:?}");
    // Home is the default place again, outside.
    s.script("dimedit h 0.5,1\n\n").unwrap();
    assert!(text_pos(&s).x > 1.0, "{:?}", text_pos(&s));
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.script("dimtedit 0.5,1 h\n").unwrap();
    assert!(text_pos(&s).x > 1.0, "{:?}", text_pos(&s));
}

#[test]
fn home_keeps_a_text_inside_override_the_dimension_already_had() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    // The dimension's own DIMTIX, as the Properties panel or a DXF file sets it.
    let h = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("dimoverride", &serde_json::json!({ "handles": [h], "textInside": true })).unwrap();
    let inside = |s: &Session| (0.0..1.0).contains(&text_pos(s).x);
    assert!(inside(&s), "{:?}", text_pos(&s));
    s.script("dimtedit 0.5,1 r\n").unwrap();
    s.script("dimtedit 0.5,1 h\n").unwrap();
    assert!(inside(&s), "DIMTEDIT Home keeps it: {:?}", text_pos(&s));
    s.script("dimtedit 0.5,1 l\n").unwrap();
    s.script("dimedit h 0.5,1\n\n").unwrap();
    assert!(inside(&s), "DIMEDIT Home keeps it: {:?}", text_pos(&s));
}

#[test]
fn home_keeps_explicit_text_inside_edits_after_justify() {
    use serde_json::json;

    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle.hex();
    let inside = |s: &Session| (0.0..1.0).contains(&text_pos(s).x);

    // 1. textInside=false -> Center -> dimoverride sets textInside=true -> DIMTEDIT Home keeps true.
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": false })).unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": true })).unwrap();
    s.script("dimtedit 0.5,1 h\n").unwrap();
    assert!(inside(&s) && the_dim(&s).overrides.get("textInside") == Some(&json!(true)), "{:?}", the_dim(&s).overrides);

    // 2. textInside=false -> Center -> properties.set sets textInside=true -> DIMEDIT Home keeps true.
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": false })).unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.execute("properties.set", &json!({ "handles": [&h], "textInside": true })).unwrap();
    s.script("dimedit h 0.5,1\n\n").unwrap();
    assert!(inside(&s) && the_dim(&s).overrides.get("textInside") == Some(&json!(true)), "{:?}", the_dim(&s).overrides);

    // 3. textInside=false -> Center -> properties.set clears textInside -> DIMTEDIT Home does not recreate it.
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": false })).unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.execute("properties.set", &json!({ "handles": [&h], "clear": ["textInside"] })).unwrap();
    s.script("dimtedit 0.5,1 h\n").unwrap();
    assert!(!inside(&s) && the_dim(&s).overrides.get("textInside").is_none(), "{:?}", the_dim(&s).overrides);

    // 4. textInside=true -> Center -> properties.set clears DIMTIX -> DIMEDIT Home leaves it cleared.
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": true })).unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.execute("properties.set", &json!({ "handles": [&h], "clear": ["DIMTIX"] })).unwrap();
    s.script("dimedit h 0.5,1\n\n").unwrap();
    assert!(!inside(&s) && the_dim(&s).overrides.get("textInside").is_none(), "{:?}", the_dim(&s).overrides);

    // 5. textInside=false -> Center -> unrelated dimoverride -> DIMTEDIT Home still restores false.
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": false })).unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    s.execute("dimoverride", &json!({ "handles": [&h], "textHeight": 0.25 })).unwrap();
    s.script("dimtedit 0.5,1 h\n").unwrap();
    assert!(!inside(&s) && the_dim(&s).overrides.get("textInside") == Some(&json!(false)), "{:?}", the_dim(&s).overrides);
}

#[test]
fn home_restores_text_inside_across_dxf_roundtrip() {
    use serde_json::json;

    let reopen_dxf = |s: &Session| {
        let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
        let mut reopened = Session::new();
        reopened.open_drawing(cadcraft_io::read_dxf(dxf.as_bytes()).unwrap(), "roundtrip.dxf", None);
        (dxf, reopened)
    };
    let inside = |s: &Session| (0.0..1.0).contains(&text_pos(s).x);

    // 1. textInside=false -> Left -> save/reopen -> DIMTEDIT Home restores false.
    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": false })).unwrap();
    s.script("dimtedit 0.5,1 l\n").unwrap();
    let (dxf, mut reopened) = reopen_dxf(&s);
    assert!(dxf.contains("TIXBEFORE") && !dxf.contains(Dimension::TEXT_INSIDE_BEFORE));
    assert!(inside(&reopened));
    reopened.script("dimtedit 0.5,1 h\n").unwrap();
    let dm = the_dim(&reopened);
    assert!(!inside(&reopened) && dm.overrides.get("textInside") == Some(&json!(false)), "{:?}", dm.overrides);
    assert!(!dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{:?}", dm.overrides);

    // 2. No textInside override -> Center -> save/reopen -> DIMEDIT Home removes temporary textInside=true.
    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    s.script("dimtedit 0.5,1 c\n").unwrap();
    let (dxf, mut reopened) = reopen_dxf(&s);
    assert!(dxf.contains("TIXBEFORE") && !dxf.contains(Dimension::TEXT_INSIDE_BEFORE));
    assert!(inside(&reopened));
    reopened.script("dimedit h 0.5,1\n\n").unwrap();
    let dm = the_dim(&reopened);
    assert!(!inside(&reopened) && dm.overrides.is_empty(), "{:?}", dm.overrides);

    // 3. textInside=true -> Right -> save/reopen -> DIMTEDIT Home keeps true.
    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": true })).unwrap();
    s.script("dimtedit 0.5,1 r\n").unwrap();
    let (dxf, mut reopened) = reopen_dxf(&s);
    assert!(dxf.contains("TIXBEFORE") && !dxf.contains(Dimension::TEXT_INSIDE_BEFORE));
    reopened.script("dimtedit 0.5,1 h\n").unwrap();
    let dm = the_dim(&reopened);
    assert!(inside(&reopened) && dm.overrides.get("textInside") == Some(&json!(true)), "{:?}", dm.overrides);
    assert!(!dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{:?}", dm.overrides);

    // 4. External DXF edit changing DIMTIX to 0 makes saved TIXBEFORE stale on reopen.
    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("dimoverride", &json!({ "handles": [&h], "textInside": true })).unwrap();
    s.script("dimtedit 0.5,1 l\n").unwrap();
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let edited = dxf.replacen("1070\r\n174\r\n1070\r\n1\r\n", "1070\r\n174\r\n1070\r\n0\r\n", 1);
    assert_ne!(edited, dxf);
    let mut reopened = Session::new();
    reopened.open_drawing(cadcraft_io::read_dxf(edited.as_bytes()).unwrap(), "edited.dxf", None);
    reopened.script("dimtedit 0.5,1 h\n").unwrap();
    let dm = the_dim(&reopened);
    assert!(!inside(&reopened) && dm.overrides.get("textInside") == Some(&json!(false)), "{:?}", dm.overrides);
}

#[test]
fn align_text_angle_menu_entry_asks_for_the_angle() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 10,0 5,3\n").unwrap();
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    // With the dimension preselected, the menu entry (started with no parameters) asks for the angle.
    s.set_selection(vec![h]);
    s.start("dimtedit.angle").unwrap();
    assert!(s.prompt_text().contains("Specify angle for dimension text"), "{}", s.prompt_text());
    s.script("30\n").unwrap();
    assert!(s.running.is_none());
    assert!((the_dim(&s).text_rotation - 30f64.to_radians()).abs() < 1e-9);

    // Without a selection it asks for the dimension first.
    s.set_selection(vec![]);
    s.start("dimtedit.angle").unwrap();
    assert!(s.prompt_text().contains("Select dimension"), "{}", s.prompt_text());
}

fn dim_by_handle(s: &Session, hex: &str) -> Dimension {
    let h = Handle::parse_hex(hex).unwrap();
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("expected dimension, got {other:?}"),
    }
}

fn text_pos_of(s: &Session, hex: &str) -> Vec2 {
    cadcraft_engine::render::dimension_in(s.doc().unwrap(), &dim_by_handle(s, hex)).text_pos
}

#[test]
fn left_and_right_on_short_dimension_stay_on_their_side() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 1.2,0 0.6,1\n").unwrap();
    s.script("dimtedit 0.6,1 l\n").unwrap();
    let left = text_pos(&s).x;
    s.script("dimtedit 0.6,1 c\n").unwrap();
    let center = text_pos(&s).x;
    s.script("dimtedit 0.6,1 r\n").unwrap();
    let right = text_pos(&s).x;
    assert!(left > 0.0 && left < 0.6, "left={left}");
    assert!((center - 0.6).abs() < 1e-9, "center={center}");
    assert!(right > 0.6 && right < 1.2, "right={right}");
    assert!(left < center && center < right, "left={left} center={center} right={right}");

    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    s.script("dimtedit 0.5,1 l\n").unwrap();
    let left = text_pos(&s).x;
    s.script("dimtedit 0.5,1 r\n").unwrap();
    let right = text_pos(&s).x;
    assert!((0.0..=0.5 + 1e-9).contains(&left), "left={left}");
    assert!((0.5 - 1e-9..=1.0).contains(&right), "right={right}");
    assert!(left <= right + 1e-9, "left={left} right={right}");
}

#[test]
fn matchprop_does_not_copy_the_saved_text_inside_to_the_target() {
    use serde_json::json;

    let mut s = Session::new();
    s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
    s.script("dimlinear 0,5 1,5 0.5,6\n").unwrap();
    let handles: Vec<String> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).map(|e| e.handle.hex()).collect();
    let (src, dst) = (&handles[0], &handles[1]);
    s.execute("dimoverride", &json!({ "handles": [src], "textInside": false })).unwrap();
    s.execute("dimtedit", &json!({ "handles": [src], "mode": "left" })).unwrap();
    assert_eq!(dim_by_handle(&s, src).overrides.get(Dimension::TEXT_INSIDE_BEFORE), Some(&json!(false)));

    s.execute("matchprop", &json!({ "source": src, "targets": [dst] })).unwrap();
    let copy = dim_by_handle(&s, dst);
    assert_eq!(copy.overrides.get("textInside"), Some(&json!(true)), "{:?}", copy.overrides);
    assert!(!copy.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{:?}", copy.overrides);

    // Home on the target leaves the copied override alone; Home on the source restores its own.
    s.execute("dimtedit", &json!({ "handles": [dst], "mode": "home" })).unwrap();
    assert_eq!(dim_by_handle(&s, dst).overrides.get("textInside"), Some(&json!(true)));
    s.execute("dimtedit", &json!({ "handles": [src], "mode": "home" })).unwrap();
    assert_eq!(dim_by_handle(&s, src).overrides.get("textInside"), Some(&json!(false)));
    assert_eq!(dim_by_handle(&s, dst).overrides.get("textInside"), Some(&json!(true)));
}

#[test]
fn dimcontinue_and_dimbaseline_drop_forced_text_inside_and_restore_marker() {
    use serde_json::json;

    // 1. Source with no prior textInside -> Center -> DIMCONTINUE / DIMBASELINE keeps short segments outside.
    for (cmd, next_pt, outside_x) in [("dimcontinue", [10.5, 0.0], 10.5), ("dimbaseline", [0.5, 0.0], 0.5)] {
        let mut s = Session::new();
        s.script("dimlinear 0,0 10,0 5,3\n").unwrap();
        s.script("dimtedit 2,3 c\n").unwrap();
        let r = s.execute(cmd, &json!({ "points": [next_pt] })).unwrap();
        let next = r["handles"][0].as_str().unwrap();
        let dm = dim_by_handle(&s, next);
        assert!(!dm.overrides.contains_key("textInside"), "{cmd}: {:?}", dm.overrides);
        assert!(!dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{cmd}: {:?}", dm.overrides);
        assert!(text_pos_of(&s, next).x > outside_x, "{cmd}: {:?}", text_pos_of(&s, next));
    }

    // 2. Source with textInside=false -> Center -> chained dim strips TEXT_INSIDE_BEFORE and Home works independently.
    for (cmd, next_pt, outside_x) in [("dimcontinue", [2.0, 0.0], 2.0), ("dimbaseline", [0.8, 0.0], 0.8)] {
        let mut s = Session::new();
        s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
        let orig = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("dimoverride", &json!({ "handles": [&orig], "textInside": false })).unwrap();
        s.execute("dimtedit", &json!({ "handles": [&orig], "mode": "center" })).unwrap();

        let r = s.execute(cmd, &json!({ "points": [next_pt] })).unwrap();
        let next = r["handles"][0].as_str().unwrap();
        let dm = dim_by_handle(&s, next);
        assert!(!dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{cmd}: {:?}", dm.overrides);
        assert_eq!(dm.overrides.get("textInside"), Some(&json!(false)), "{cmd}: {:?}", dm.overrides);
        assert!(text_pos_of(&s, next).x > outside_x, "{cmd}: {:?}", text_pos_of(&s, next));

        // Home on the chained dimension leaves orig untouched.
        s.execute("dimtedit", &json!({ "handles": [next], "mode": "home" })).unwrap();
        assert_eq!(dim_by_handle(&s, next).overrides.get("textInside"), Some(&json!(false)));
        assert!(text_pos_of(&s, next).x > outside_x);
        let o = dim_by_handle(&s, &orig);
        assert_eq!(o.overrides.get("textInside"), Some(&json!(true)));
        assert_eq!(o.overrides.get(Dimension::TEXT_INSIDE_BEFORE), Some(&json!(false)));
        assert!((0.0..1.0).contains(&text_pos_of(&s, &orig).x));

        // Explicit textInside=true on next stays true after Home (no inherited restore marker).
        s.execute("dimoverride", &json!({ "handles": [next], "textInside": true })).unwrap();
        s.execute("dimtedit", &json!({ "handles": [next], "mode": "home" })).unwrap();
        assert_eq!(dim_by_handle(&s, next).overrides.get("textInside"), Some(&json!(true)));

        // Home on orig restores orig's false without disturbing next.
        s.execute("dimtedit", &json!({ "handles": [&orig], "mode": "home" })).unwrap();
        let o = dim_by_handle(&s, &orig);
        assert_eq!(o.overrides.get("textInside"), Some(&json!(false)));
        assert!(!o.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE));
        assert!(text_pos_of(&s, &orig).x > 1.0);
        assert_eq!(dim_by_handle(&s, next).overrides.get("textInside"), Some(&json!(true)));
    }

    // 3. Source with user's own textInside=true -> Center -> chained dim keeps textInside=true without restore marker.
    for (cmd, next_pt, inside_range) in [("dimcontinue", [2.0, 0.0], 1.0..2.0), ("dimbaseline", [0.8, 0.0], 0.0..0.8)] {
        let mut s = Session::new();
        s.script("dimlinear 0,0 1,0 0.5,1\n").unwrap();
        let orig = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("dimoverride", &json!({ "handles": [&orig], "textInside": true })).unwrap();
        s.execute("dimtedit", &json!({ "handles": [&orig], "mode": "center" })).unwrap();

        let r = s.execute(cmd, &json!({ "points": [next_pt] })).unwrap();
        let next = r["handles"][0].as_str().unwrap();
        let dm = dim_by_handle(&s, next);
        assert!(!dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{cmd}: {:?}", dm.overrides);
        assert_eq!(dm.overrides.get("textInside"), Some(&json!(true)), "{cmd}: {:?}", dm.overrides);
        assert!(inside_range.contains(&text_pos_of(&s, next).x), "{cmd}: {:?}", text_pos_of(&s, next));

        s.execute("dimtedit", &json!({ "handles": [next], "mode": "home" })).unwrap();
        assert_eq!(dim_by_handle(&s, next).overrides.get("textInside"), Some(&json!(true)));
    }
}
