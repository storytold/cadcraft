//! A leader's arrowhead is edited as a dimension's is: on or off and its size in Properties, and
//! any dimension variable with DIMOVERRIDE, kept as overrides of the leader's dimension style.
use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Leader};
use serde_json::{Value, json};

/// A drawing with one leader, and its handle.
fn with_leader() -> (Session, String) {
    let mut s = Session::new();
    s.execute("leader", &json!({ "points": [[0, 0], [40, 40], [45, 40]] })).unwrap();
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Leader(_))).unwrap().handle.hex();
    (s, h)
}

fn leader(s: &Session, h: &str) -> Leader {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Leader(l) => l.clone(),
        other => panic!("not a leader: {other:?}"),
    }
}

/// The arrowhead size a leader draws with.
fn size(s: &Session, h: &str) -> f64 {
    let l = leader(s, h);
    s.doc().unwrap().dim_style(&l.style).unwrap().with_overrides(&l.overrides).arrow_size
}

/// The `properties.describe` row for `key`.
fn row(s: &mut Session, h: &str, key: &str) -> Value {
    let d = s.execute("properties.describe", &json!({ "handles": [h] })).unwrap();
    let groups = d["groups"].as_array().unwrap();
    groups.iter().flat_map(|g| g["rows"].as_array().unwrap()).find(|r| r["key"] == key).unwrap_or_else(|| panic!("no {key} row: {d}")).clone()
}

#[test]
fn properties_show_and_set_a_leaders_arrow() {
    let (mut s, h) = with_leader();
    let styled = size(&s, &h);
    let before = row(&mut s, &h, "arrowSize");
    assert_eq!((&before["value"], &before["overridden"]), (&json!(styled), &Value::Null), "the style's size: {before}");
    assert_eq!(row(&mut s, &h, "arrow")["value"], true);

    let r = s.execute("properties.set", &json!({ "handles": [h], "arrow": false, "arrowSize": styled * 3.0, "textHeight": 9 })).unwrap();
    assert_eq!((&r["changed"], &r["ignored"]), (&json!(1), &json!(["textHeight"])), "a leader has no text: {r}");
    assert!(!leader(&s, &h).arrow);
    assert_eq!(size(&s, &h), styled * 3.0);
    assert_eq!(row(&mut s, &h, "arrow")["value"], false);
    let after = row(&mut s, &h, "arrowSize");
    assert_eq!((&after["value"], &after["overridden"]), (&json!(styled * 3.0), &json!(true)), "{after}");

    // Both are kept by a save.
    let bytes = cadcraft_io::write(s.doc().unwrap(), "out.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "out.dxf").unwrap();
    let l = back.model.iter().find_map(|e| if let EntityKind::Leader(l) = &e.kind { Some(l.clone()) } else { None }).unwrap();
    assert!(!l.arrow);
    assert_eq!(back.dim_style(&l.style).unwrap().with_overrides(&l.overrides).arrow_size, styled * 3.0);

    // The palette's "Use the style's value" goes back to the style.
    s.execute("properties.set", &json!({ "handles": [h], "clear": ["arrowSize"] })).unwrap();
    assert_eq!(size(&s, &h), styled);
    // A size that can't be drawn is refused and changes nothing.
    assert!(s.execute("properties.set", &json!({ "handles": [h], "arrowSize": -1 })).is_err());
    assert_eq!(size(&s, &h), styled);
}

/// An override read under its variable's name is replaced, not left beside the new one.
#[test]
fn dimoverride_replaces_and_clears_a_leaders_override() {
    let (mut s, h) = with_leader();
    let styled = size(&s, &h);
    let id = Handle::parse_hex(&h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(id, |e| {
            if let EntityKind::Leader(l) = &mut e.kind {
                l.overrides.insert("DIMASZ".into(), json!(styled * 5.0));
            }
        })
        .unwrap();
    let r = s.execute("dimoverride", &json!({ "handles": [h], "DIMASZ": styled * 2.0 })).unwrap();
    assert_eq!(r["changed"], 1, "{r}");
    assert_eq!(size(&s, &h), styled * 2.0);
    assert_eq!(leader(&s, &h).overrides.len(), 1, "{:?}", leader(&s, &h).overrides);

    s.execute("dimoverride", &json!({ "handles": [h], "clear": true })).unwrap();
    assert_eq!(size(&s, &h), styled);
}

/// `text` is for dimensions only; the variables given next to it still reach a leader, and are counted.
#[test]
fn dimoverride_text_leaves_a_leader_and_a_locked_one_is_counted() {
    let (mut s, h) = with_leader();
    let styled = size(&s, &h);
    let plain = leader(&s, &h);
    let r = s.execute("dimoverride", &json!({ "handles": [h], "text": "A" })).unwrap();
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(leader(&s, &h), plain);
    let r = s.execute("dimoverride", &json!({ "handles": [h], "text": "A", "DIMASZ": styled * 2.0 })).unwrap();
    assert_eq!(r["changed"], 1, "{r}");
    assert_eq!(size(&s, &h), styled * 2.0);

    s.execute("properties.set", &json!({ "handles": [h], "layer": "HELD" })).unwrap();
    s.execute("layer.set", &json!({ "name": "HELD", "locked": true })).unwrap();
    for p in [json!({ "DIMASZ": styled }), json!({ "text": "A", "DIMASZ": styled })] {
        let mut p = p;
        p["handles"] = json!([h]);
        let r = s.execute("dimoverride", &p).unwrap();
        assert_eq!((&r["changed"], &r["locked"]), (&json!(0), &json!(1)), "{r}");
        assert_eq!(size(&s, &h), styled * 2.0);
    }
}

#[test]
fn dimstyle_update_gives_a_leader_the_current_style() {
    let (mut s, h) = with_leader();
    let styled = size(&s, &h);
    s.execute("dimstyle", &json!({ "name": "BIG", "current": true, "DIMASZ": styled * 4.0 })).unwrap();
    assert_eq!(size(&s, &h), styled);
    let r = s.execute("dimstyle.update", &json!({ "handles": [h] })).unwrap();
    assert_eq!(r["updated"], 1, "{r}");
    assert_eq!(size(&s, &h), styled * 4.0);
}

/// Of two spellings of one variable the last is the one taken: when it is refused, the other,
/// which was not checked, isn't stored in its place.
#[test]
fn dimoverride_with_a_refused_spelling_keeps_a_leaders_override() {
    let (mut s, h) = with_leader();
    let kept = size(&s, &h) * 2.0;
    s.execute("dimoverride", &json!({ "handles": [h], "DIMASZ": kept })).unwrap();
    let before = leader(&s, &h);

    let r = s.execute("dimoverride", &json!({ "handles": [h], "DIMASZ": -1, "arrowsize": -2 }));
    assert_eq!(leader(&s, &h), before, "{r:?}");
    assert!(r.is_err(), "nothing usable was given: {r:?}");
    // Next to a usable variable, both spellings are reported as not taken.
    let r = s.execute("dimoverride", &json!({ "handles": [h], "DIMASZ": -1, "arrowsize": -2, "DIMGAP": 1 })).unwrap();
    assert_eq!(r["ignored"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(size(&s, &h), kept);
}

/// The same through Properties.
#[test]
fn properties_with_a_refused_spelling_keep_a_leaders_override() {
    let (mut s, h) = with_leader();
    let kept = size(&s, &h) * 2.0;
    s.execute("properties.set", &json!({ "handles": [h], "arrowSize": kept })).unwrap();
    let before = leader(&s, &h);

    let r = s.execute("properties.set", &json!({ "handles": [h], "DIMASZ": -1, "arrowsize": -2 })).unwrap();
    assert_eq!(leader(&s, &h), before, "{r}");
    assert_eq!((&r["changed"], &r["ignored"]), (&json!(0), &json!(["DIMASZ", "arrowsize"])), "{r}");
}
