//! Layer and colour set on one attribute of a block reference: -ATTEDIT Layer/Color, drawn in
//! place of the definition's, reset by ATTSYNC.

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::{Color, Rgb};
use cadcraft_engine::doc::{AttribProps, EntityKind, Handle, Space};
use cadcraft_engine::render::{Options, build};
use serde_json::json;

/// Block B (attributes T and U on layer 0) inserted at 100,0; layer A exists.
fn setup() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "one", "at": [0, 1]})).unwrap();
    s.execute("attdef", &json!({"tag": "U", "default": "u", "at": [0, 2]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let r = s.execute("insert", &json!({"name": "B", "at": [100, 0]})).unwrap();
    s.doc_mut().unwrap().ensure_layer("A");
    (s, Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap())
}

fn props(s: &Session, h: Handle, tag: &str) -> AttribProps {
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
    i.attribs.iter().find(|a| a.tag == tag).unwrap().props.clone()
}

fn drawn_in(s: &Session, rgb: Rgb) -> bool {
    let l = build(s.doc().unwrap(), &Space::Model, &Options::default());
    l.prims.iter().any(|p| p.color == rgb)
}

#[test]
fn dash_attedit_sets_layer_and_colour_of_one_attribute() {
    let (mut s, h) = setup();
    let blue = Rgb(0, 128, 255);
    assert!(!drawn_in(&s, blue));
    for t in ["-attedit", "y", "", "T", "", "105,0", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("[Value/Position/Height/Angle/Style/Layer/Color/Next] <N>"), "{}", s.prompt_text());
    s.cmdline("l").unwrap();
    assert!(s.prompt_text().contains("Enter new layer name <0>"), "{}", s.prompt_text());
    // An unknown layer is refused and asked again.
    s.cmdline("nope").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Cannot find layer \"nope\"")), "{:?}", s.log);
    for t in ["a", "c", "1", "c"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("<Red>"), "{}", s.prompt_text());
    for t in ["t", "0,128,255"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
    s.cmdline("n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());

    let p = props(&s, h, "T");
    assert_eq!((p.layer.as_deref(), p.color), (Some("A"), Some(Color::True(blue))));
    assert!(props(&s, h, "U").is_empty(), "only the edited attribute changes");
    assert!(drawn_in(&s, blue), "the attribute's own colour is drawn");

    // ATTSYNC brings the attributes back to their definitions, as in AutoCAD.
    s.execute("attsync", &json!({"name": "B"})).unwrap();
    assert!(props(&s, h, "T").is_empty());
    assert!(!drawn_in(&s, blue));
}

#[test]
fn hostile_answers_do_not_panic() {
    let (mut s, h) = setup();
    for t in ["-attedit", "y", "", "", "", "105,0", "", "c", "999", "co", "t", "1,2", "300,0,0", "", "l", "", "n", "n"] {
        let _ = s.cmdline(t);
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(props(&s, h, "T").is_empty() && props(&s, h, "U").is_empty());
}

/// Block `Q` with an attribute definition on `def_layer` (the current layer while it is drawn),
/// inserted on layer 0 as the reference. Return the session and the reference.
fn on_layer(def_layer: &str) -> (Session, Handle) {
    let mut s = Session::new();
    s.doc_mut().unwrap().ensure_layer(def_layer);
    s.doc_mut().unwrap().header.set_str("CLAYER", def_layer);
    s.execute("attdef", &json!({"tag": "T", "default": "one", "at": [0, 1]})).unwrap();
    s.doc_mut().unwrap().header.set_str("CLAYER", "0");
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "Q", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let r = s.execute("insert", &json!({"name": "Q", "at": [100, 0]})).unwrap();
    (s, Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap())
}

fn texts_layer(s: &mut Session) -> String {
    let r = s.execute("texts", &json!({})).unwrap();
    let row = r["texts"].as_array().unwrap().iter().find(|t| t["type"] == "Attribute").unwrap().clone();
    row["layer"].as_str().unwrap().to_string()
}

fn effective_layer(s: &mut Session, h: Handle) -> String {
    let r = s.execute("entities", &json!({"type": "insert"})).unwrap();
    let e = r["entities"].as_array().unwrap().iter().find(|e| e["handle"] == h.hex()).unwrap().clone();
    e["geometry"]["attribs"][0]["effectiveLayer"].as_str().unwrap().to_string()
}

#[test]
fn an_attributes_reported_layer_is_its_definitions_not_the_references() {
    let (mut s, h) = on_layer("SPECNOTES");
    let reference = s.doc().unwrap().entity(h).unwrap().common.layer.clone();
    let layer = texts_layer(&mut s);
    assert_ne!(layer, reference, "the attribute is not on its reference's layer");
    assert_eq!(layer, "SPECNOTES");
    assert_eq!(effective_layer(&mut s, h), layer, "texts and entities agree for a fresh insert");
    // Nothing is stored on the attribute: ATTSYNC would still reset it to the definition.
    assert!(props(&s, h, "T").is_empty());
}

#[test]
fn an_attributes_own_layer_wins_over_its_definitions() {
    let (mut s, h) = on_layer("SPECNOTES");
    s.doc_mut().unwrap().ensure_layer("A");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].props.layer = Some("A".into());
            }
        })
        .unwrap();
    assert_eq!(effective_layer(&mut s, h), "A");
    assert_eq!(texts_layer(&mut s), "A");
}

#[test]
fn a_definition_on_layer_0_takes_the_references_layer() {
    let (mut s, h) = on_layer("0");
    s.doc_mut().unwrap().ensure_layer("Ref");
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.layer = "Ref".into()).unwrap();
    assert_eq!(effective_layer(&mut s, h), "Ref");
    assert_eq!(texts_layer(&mut s), "Ref");
}

#[test]
fn find_text_filters_by_the_layer_it_reports() {
    let (mut s, _) = on_layer("SPECNOTES");
    let rows = |s: &mut Session, layer: &str| s.execute("texts", &json!({"layer": layer})).unwrap()["texts"].as_array().unwrap().clone();
    let reported = texts_layer(&mut s);
    let hit = rows(&mut s, &reported);
    assert!(hit.iter().any(|t| t["type"] == "Attribute"), "filtering by the reported layer finds the attribute");
    assert!(hit.iter().all(|t| t["layer"] == reported.as_str()), "every row returned under a filter reports that layer");
    // The reference is on layer 0, but the attribute is not.
    assert!(rows(&mut s, "0").iter().all(|t| t["type"] != "Attribute"));
}
