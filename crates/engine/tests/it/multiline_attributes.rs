//! A block with a multiline attribute definition: its references get the multiline text placed
//! with them, it moves with them, and an attribute edit replaces it.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, Block, Common, Entity, EntityKind, Handle, MText, MultilineAttrib, Text};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

/// A session whose block TAG has a multiline definition LABEL ("SITE" / "NAME") at (10, 3).
fn session() -> Session {
    let mut d = cadcraft_engine::doc::Drawing::new_imperial();
    let text = Text {
        insert: Vec3::new(2.0, 2.0, 0.0),
        align_pt: None,
        height: 2.0,
        value: "SITE\nNAME".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let mtext = MText {
        insert: Vec3::new(10.0, 3.0, 0.0),
        height: 2.0,
        width: 0.0,
        attach: 8,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "SITE\\PNAME".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let def = Attrib {
        tag: "LABEL".into(),
        text,
        invisible: false,
        constant: false,
        prompt: "Site".into(),
        props: Default::default(),
        multiline: Some(MultilineAttrib { mtext, read_as: "SITE\nNAME".into(), single_line: None }),
        modes: Default::default(),
    };
    let mut b = Block::new("TAG");
    let h = d.new_handle();
    b.entities.push(Entity { handle: h, common: Common::default(), kind: EntityKind::AttDef(def) });
    d.blocks.insert("TAG".into(), Arc::new(b));
    let mut s = Session::empty();
    s.open_drawing(d, "tags", None);
    s
}

fn label(s: &Session, h: Handle) -> Attrib {
    match s.doc().unwrap().entity(h).map(|e| &e.kind) {
        Some(EntityKind::Insert(i)) => i.attribs[0].clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn references_get_the_multiline_text_and_carry_it() {
    let mut s = session();
    let r = s.execute("insert", &json!({ "name": "TAG", "at": [10, 5] })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let a = label(&s, h);
    assert_eq!(a.text.value, "SITE\nNAME");
    let m = a.multiline_text().expect("multiline");
    assert_eq!((m.insert.x, m.insert.y, m.contents.as_str()), (20.0, 8.0, "SITE\\PNAME"));

    // MOVE carries it.
    s.execute("move", &json!({ "handles": [h.hex()], "delta": [5, 0] })).unwrap();
    let m = label(&s, h).multiline_text().unwrap();
    assert_eq!((m.insert.x, m.insert.y), (25.0, 8.0));

    // An edited value replaces the multiline text; ATTSYNC keeps the value and the text.
    s.execute("attedit", &json!({ "handle": h.hex(), "values": { "label": "WELL 7" } })).unwrap();
    assert_eq!(label(&s, h).multiline_text().map(|m| m.contents), Some("WELL 7".to_string()));
    s.execute("attsync", &json!({ "name": "TAG" })).unwrap();
    let a = label(&s, h);
    assert_eq!(a.text.value, "WELL 7");
    assert_eq!(a.multiline_text().map(|m| (m.contents, m.insert.x)), Some(("WELL 7".to_string(), 25.0)));
}

#[test]
fn a_value_given_on_insert_replaces_the_definition_text() {
    let mut s = session();
    let r = s.execute("insert", &json!({ "name": "TAG", "at": [0, 0], "attribs": { "LABEL": "NORTH" } })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    assert_eq!(label(&s, h).multiline_text().map(|m| m.contents), Some("NORTH".to_string()));
}

#[test]
fn attedit_among_several_handles_leaves_multiline_attributes_alone_even_without_a_line_break() {
    let mut s = session();
    let mut ids = Vec::new();
    for x in [0.0, 50.0] {
        let r = s.execute("insert", &json!({ "name": "TAG", "at": [x, 0], "attribs": { "LABEL": "NORTH" } })).unwrap();
        ids.push(Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap());
    }
    let handles: Vec<String> = ids.iter().map(|h| h.hex()).collect();
    let r = s.execute("attedit", &json!({ "handles": handles, "values": { "LABEL": "SOUTH" } })).unwrap();
    assert_eq!(r["multilineTags"], json!(["LABEL"]));
    assert!(ids.iter().all(|h| label(&s, *h).text.value == "NORTH"));
    // One reference alone is edited whole, its multiline text with it.
    s.execute("attedit", &json!({ "handle": ids[0].hex(), "values": { "LABEL": "SOUTH" } })).unwrap();
    assert_eq!(label(&s, ids[0]).multiline_text().map(|m| m.contents), Some("SOUTH".to_string()));
}

#[test]
fn a_multiline_attribute_takes_a_line_break_without_a_warning() {
    let mut s = session();
    let r = s.execute("insert", &json!({ "name": "TAG", "at": [0, 0], "attribs": { "LABEL": "NORTH\nSIDE" } })).unwrap();
    assert!(r["warnings"].is_null(), "{r}");
    let r = s.execute("attedit", &json!({ "handle": r["handle"], "values": { "LABEL": "SOUTH\nSIDE" } })).unwrap();
    assert!(r["warnings"].is_null(), "{r}");
}

/// A file with one multiline ATTDEF in model space whose single-line fields (group 1 `FIRST`, the
/// alignment point `5,6,7`) are not what the attribute's value and text would give (#4174).
const STORED_LINE_DXF: &str = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nATTDEF\n5\n31\n100\nAcDbEntity\n8\n0\n100\nAcDbText\n10\n2\n20\n2\n30\n0\n40\n2\n1\nFIRST\n7\nStandard\n\
100\nAcDbAttributeDefinition\n280\n0\n3\nSite\n2\nLABEL\n70\n0\n74\n0\n280\n0\n71\n4\n72\n0\n11\n5\n21\n6\n31\n7\n\
101\nEmbedded Object\n10\n2\n20\n2\n30\n0\n40\n2\n41\n0\n46\n0\n71\n1\n72\n5\n1\n{\\W0.9;FIRST} LINE\\PSECOND\n7\nStandard\n73\n1\n44\n1\n\
0\nENDSEC\n0\nEOF\n";

/// The saved ATTDEF's group 1 and its alignment point's x after the `71 4`.
fn saved_attdef(s: &Session) -> (String, String) {
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    let out = String::from_utf8(cadcraft_io::write_with(s.doc().unwrap(), "x.dxf", &opts).unwrap()).unwrap();
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let start = pairs.iter().position(|p| *p == ("0", "ATTDEF")).expect("an ATTDEF");
    let rec: Vec<_> = pairs.iter().skip(start + 1).take_while(|p| p.0 != "0").collect();
    let line = rec.iter().find(|p| p.0 == "1").map(|p| p.1.to_string()).unwrap_or_default();
    let x = rec.iter().skip_while(|p| ***p != ("71", "4")).find(|p| p.0 == "11").map(|p| p.1.to_string()).unwrap_or_default();
    (line, x)
}

#[test]
fn entmod_of_an_unchanged_multiline_definition_keeps_its_single_line_fields() {
    use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(STORED_LINE_DXF.as_bytes()).unwrap(), "stored", None);
    let h = s.doc().unwrap().model.iter().next().map(|e| e.handle).unwrap().hex();
    assert_eq!(saved_attdef(&s), ("FIRST".to_string(), "5.0".to_string()), "as read");
    // The list as `entget` gave it, given back: no edit.
    let r = s.execute("lisp", &json!({ "code": format!(r#"(entmod (entget (handent "{h}")))"#) })).unwrap();
    assert_ne!(r["value"].as_str(), Some("nil"), "{r}");
    assert_eq!(saved_attdef(&s), ("FIRST".to_string(), "5.0".to_string()), "an unchanged list keeps them");
    // New embedded text is an edit: the line follows the value.
    let code = format!(
        r#"(setq e (entget (handent "{h}")))
           (entmod (mapcar '(lambda (g) (if (and (= (car g) 1) (/= (cdr g) (cdr (assoc 1 e)))) (cons 1 "OTHER") g)) e))"#
    );
    let r = s.execute("lisp", &json!({ "code": code })).unwrap();
    assert_ne!(r["value"].as_str(), Some("nil"), "{r}");
    assert_eq!(saved_attdef(&s).0, "OTHER", "an edited value is saved with its own line");
}
