//! Attribute modes beyond invisible and constant survive a save and reopen: Verify and Preset
//! (flags 4 and 8) and Lock position (group 280 after the tag, AutoCAD 2007 and later).

use std::sync::Arc;

use cadcraft_doc::*;
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read_dxf, write_dxf, write_with};

fn attrib(tag: &str, modes: AttribModes) -> Attrib {
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 1.0,
        value: tag.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    Attrib { tag: tag.into(), text, invisible: false, constant: false, prompt: String::new(), props: Default::default(), multiline: None, modes }
}

const ALL: AttribModes = AttribModes { verify: true, preset: true, lock_position: true, hidden: false, field_length: 0 };
const LOCKED: AttribModes = AttribModes { verify: false, preset: false, lock_position: true, hidden: false, field_length: 0 };

/// Block TAG with definitions A (every mode) and B (none), and a reference whose A is locked.
fn drawing() -> Drawing {
    drawing_c(false)
}

fn drawing_c(constant: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    let mut b = Block::new("TAG");
    for a in [attrib("A", ALL), attrib("B", AttribModes::default())] {
        let h = d.new_handle();
        b.entities.push(Entity::new(h, EntityKind::AttDef(a)));
    }
    d.blocks.insert("TAG".into(), Arc::new(b));
    let ins = Insert {
        block: "TAG".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![Attrib { constant, ..attrib("A", LOCKED) }, attrib("B", AttribModes::default())],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).expect("add");
    d
}

/// The modes of the definitions and of the reference's attributes.
fn modes(d: &Drawing) -> (Vec<AttribModes>, Vec<AttribModes>) {
    let defs = d
        .block("TAG")
        .expect("block")
        .entities
        .iter()
        .filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.modes) } else { None })
        .collect();
    let refs =
        d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.attribs.iter().map(|a| a.modes).collect()) } else { None });
    (defs, refs.unwrap_or_default())
}

fn pairs(bytes: &[u8]) -> Vec<(i32, String)> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim().to_string()))).collect()
}

#[test]
fn modes_survive_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = drawing();
    let want = (vec![ALL, AttribModes::default()], vec![LOCKED, AttribModes::default()]);
    assert_eq!(modes(&d), want);
    // DXF 2018 (the default): AutoCAD's layout, subclass version first and Lock position after
    // the flags.
    let dxf = cadcraft_io::write(&d, "x.dxf").expect("dxf");
    let p = pairs(&dxf);
    let at = p.iter().position(|(c, v)| *c == 100 && v == "AcDbAttributeDefinition").expect("ATTDEF");
    let tail: Vec<(i32, String)> = p[at + 1..].iter().take_while(|(c, _)| *c != 0 && *c != 1001).cloned().collect();
    let s = |v: &[(i32, &str)]| v.iter().map(|(c, x)| (*c, x.to_string())).collect::<Vec<_>>();
    assert_eq!(tail, s(&[(280, "0"), (3, ""), (2, "A"), (70, "12"), (280, "1")]));
    assert_eq!(modes(&read_dxf(&String::from_utf8_lossy(&dxf).into_owned().into_bytes()).expect("read")), want);
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("dwg");
    assert_eq!(modes(&cadcraft_io::read(&dwg, "x.dwg").expect("read dwg")), want, "dwg");
    // DXF 2000 has no Lock position; the flags stay.
    let old = modes(&read_dxf(write_dxf(&d).as_bytes()).expect("read"));
    let unlocked = AttribModes { lock_position: false, ..ALL };
    assert_eq!(old, (vec![unlocked, AttribModes::default()], vec![AttribModes::default(), AttribModes::default()]));
}

#[test]
fn a_280_before_the_tag_is_the_version_not_lock_position() {
    let mut p = pairs(&cadcraft_io::write(&drawing(), "x.dxf").expect("dxf"));
    // A's subclass version made 1 and its Lock position cleared: nothing is locked.
    let at = p.iter().position(|(c, v)| *c == 100 && v == "AcDbAttributeDefinition").expect("ATTDEF");
    let lock = at + p[at..].iter().position(|(c, v)| *c == 70 && v == "12").expect("flags") + 1;
    assert_eq!((p[at + 1].clone(), p[lock].clone()), ((280, "0".to_string()), (280, "1".to_string())));
    p[at + 1].1 = "1".into();
    p[lock].1 = "0".into();
    let text: String = p
        .iter()
        .map(|(c, v)| {
            format!(
                "{c}
{v}
"
            )
        })
        .collect();
    assert!(!modes(&read_dxf(text.as_bytes()).expect("read")).0[0].lock_position);
}

fn dxf_text(p: &[(i32, String)]) -> String {
    p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

/// The 73 right after the flags in each attribute's own subclass, one per ATTDEF and ATTRIB.
fn field_lengths(p: &[(i32, String)]) -> Vec<Option<String>> {
    let subclass = |(c, v): &(i32, String)| *c == 100 && v.starts_with("AcDbAttribute");
    let mut out = Vec::new();
    for (at, _) in p.iter().enumerate().filter(|(_, g)| subclass(g)) {
        let flags = p[at..].iter().position(|(c, _)| *c == 70).map(|k| at + k).expect("flags");
        out.push(p.get(flags + 1).filter(|(c, _)| *c == 73).map(|(_, v)| v.clone()));
    }
    out
}

/// The field length (group 73 after the flags) of ATTDEFs and ATTRIBs is kept on a save, and is
/// not their vertical alignment, which stays in 74 (#4176).
#[test]
fn field_length_survives_a_save() {
    let mut d = drawing();
    // Definition A and the reference's A are top-aligned, so a 73 misread as the alignment shows.
    let top = |t: &mut Text| {
        t.valign = VAlign::Top;
        t.align_pt = Some(t.insert);
    };
    let block = Arc::make_mut(d.blocks.get_mut("TAG").expect("block"));
    let mut def = block.entities.iter().next().expect("definition").as_ref().clone();
    if let EntityKind::AttDef(a) = &mut def.kind {
        top(&mut a.text);
    }
    assert!(block.entities.replace(def));
    let mut reference = d.model.iter().next().expect("reference").as_ref().clone();
    if let EntityKind::Insert(i) = &mut reference.kind {
        top(&mut i.attribs[0].text);
    }
    assert!(d.model.replace(reference));
    let mut p = pairs(&cadcraft_io::write(&d, "x.dxf").expect("dxf"));
    assert_eq!(field_lengths(&p), [None, None, None, None], "nothing to write before it is set");
    // Another program's file: every attribute has field length 6. Application-defined groups
    // with a 73 of their own are before it, one of them ahead of the subclass marker with a
    // marker of its own.
    let marks: Vec<usize> = p.iter().enumerate().filter(|(_, (c, v))| *c == 100 && v.starts_with("AcDbAttribute")).map(|(i, _)| i).collect();
    for at in marks.into_iter().rev() {
        let flags = at + p[at..].iter().position(|(c, _)| *c == 70).expect("flags");
        p.insert(flags + 1, (73, "6".into()));
        for g in [(102, "{ACME_APP"), (73, "19"), (102, "}")].into_iter().rev() {
            p.insert(at + 1, (g.0, g.1.into()));
        }
        let marker = p[at].1.clone();
        for g in [(102, "{ACME_APP"), (100, marker.as_str()), (73, "23"), (102, "}")].into_iter().rev() {
            p.insert(at, (g.0, g.1.into()));
        }
    }
    let read = read_dxf(dxf_text(&p).as_bytes()).expect("read");
    let (defs, refs) = modes(&read);
    assert!(defs.iter().chain(&refs).all(|m| m.field_length == 6), "read: {defs:?} {refs:?}");
    let valigns = |d: &Drawing| -> Vec<VAlign> {
        let defs = d
            .block("TAG")
            .expect("block")
            .entities
            .iter()
            .filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.valign) } else { None });
        let refs = d
            .model
            .iter()
            .filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.attribs.iter().map(|a| a.text.valign)) } else { None })
            .flatten();
        defs.chain(refs).collect()
    };
    assert_eq!(valigns(&read), valigns(&d), "a field length is not a vertical alignment");
    let saved = cadcraft_io::write(&read, "x.dxf").expect("save");
    let six = Some("6".to_string());
    assert_eq!(field_lengths(&pairs(&saved)), [six.clone(), six.clone(), six.clone(), six], "saved");
    let again = cadcraft_io::read(&saved, "x.dxf").expect("reopen");
    assert_eq!(modes(&again), modes(&read), "reopened");
    assert_eq!(valigns(&again), valigns(&d), "reopened");
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = cadcraft_io::write(&read, "x.dwg").expect("dwg");
    assert_eq!(modes(&cadcraft_io::read(&dwg, "x.dwg").expect("reopen dwg")), modes(&read), "dwg");
}

/// The Constant mode (flag 2) of an ATTRIB attached to an INSERT, not only of an ATTDEF (#2246).
#[test]
fn constant_attached_attrib_survives_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = drawing_c(true);
    let constants = |d: &Drawing| -> Vec<bool> {
        d.model
            .iter()
            .find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.attribs.iter().map(|a| a.constant).collect()) } else { None })
            .unwrap_or_default()
    };
    assert_eq!(constants(&d), [true, false]);
    let dxf = cadcraft_io::write(&d, "x.dxf").expect("dxf");
    assert_eq!(constants(&cadcraft_io::read(&dxf, "x.dxf").expect("read dxf")), [true, false], "dxf");
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("dwg");
    assert_eq!(constants(&cadcraft_io::read(&dwg, "x.dwg").expect("read dwg")), [true, false], "dwg");
    // Every save version, in both DXF encodings and in DWG.
    for version in Version::ALL {
        for (name, binary) in [("x.dxf", false), ("x.dxf", true), ("x.dwg", false)] {
            let bytes = write_with(&d, name, &SaveOptions { version: Some(version), binary }).expect("write");
            assert_eq!(constants(&cadcraft_io::read(&bytes, name).expect("read")), [true, false], "{version:?} {name} binary={binary}");
        }
    }
}
