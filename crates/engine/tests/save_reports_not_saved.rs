//! Saving a drawing with entities of types CADCraft doesn't model (read from another program's
//! file) as DWG says which ones the file doesn't keep, instead of dropping them silently. DXF
//! writes them back as read: nothing to report.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, set_io, set_write_as};
use cadcraft_engine::doc::{Block, Common, Drawing, EntityKind, RawTag, Space, Unknown};
use serde_json::json;

fn unknown(kind: &str) -> EntityKind {
    EntityKind::Unknown(Unknown { dxf_type: kind.into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() })
}

#[test]
fn save_lists_the_entities_the_file_does_not_keep() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let mut d = Drawing::new_imperial();
    for k in ["MLINE", "3DSOLID", "MLINE"] {
        d.add(&Space::Model, Common::default(), unknown(k)).unwrap();
    }
    let mut b = Block::new("Part");
    let h = d.new_handle();
    b.entities.push(cadcraft_engine::doc::Entity { handle: h, common: Common::default(), kind: unknown("REGION") });
    d.blocks.insert("Part".into(), std::sync::Arc::new(b));
    let mut s = Session::empty();
    s.open_drawing(d, "foreign.dxf", None);

    let path = std::env::temp_dir().join(format!("cadcraft-not-saved-{}.dwg", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy() })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(r["notSaved"], json!({ "3DSOLID": 1, "MLINE": 2, "REGION": 1 }));
    let msg = "Not saved in the DWG file (its writer can't write these object types yet; DXF keeps them, solids only when saved as 2010 or earlier): 1 3DSOLID, 2 MLINE, 1 REGION";
    assert!(s.log.iter().any(|l| l == msg), "{:?}", s.log);

    // DXF keeps them.
    let dxf = std::env::temp_dir().join(format!("cadcraft-not-saved-{}.dxf", std::process::id()));
    let n = s.log.len();
    let r = s.execute("saveas", &json!({ "path": dxf.to_string_lossy() })).unwrap();
    let _ = std::fs::remove_file(&dxf);
    assert!(r.get("notSaved").is_none() && s.log.len() == n);

    // Exporting an image isn't a save of the drawing: no report.
    let png = std::env::temp_dir().join(format!("cadcraft-not-saved-{}.png", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": png.to_string_lossy() })).unwrap();
    let _ = std::fs::remove_file(&png);
    assert!(r.get("notSaved").is_none());

    // A drawing the file keeps completely: nothing to report.
    s.open_drawing(Drawing::new_imperial(), "plain.dxf", None);
    let n = s.log.len();
    let r = s.execute("document.bytes", &json!({})).unwrap();
    assert!(r.get("notSaved").is_none() && s.log.len() == n);
}

#[test]
fn export_and_wblock_say_what_a_dwg_leaves_out() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let mut d = Drawing::new_imperial();
    let h = d.add(&Space::Model, Common::default(), unknown("ACME_WIDGET")).unwrap().hex();
    let mut s = Session::empty();
    s.open_drawing(d, "foreign.dxf", None);
    let file = |ext: &str| std::env::temp_dir().join(format!("cadcraft-leaves-out-{}.{ext}", std::process::id())).to_string_lossy().into_owned();
    let said = |l: &String| l.starts_with("Not saved in the DWG file") && l.ends_with(": 1 ACME_WIDGET");

    let (dwg, dxf) = (file("dwg"), file("dxf"));
    for (cmd, p) in [("export", json!({ "path": dwg })), ("wblock", json!({ "path": dwg, "handles": [h] }))] {
        s.log.clear();
        let r = s.execute(cmd, &p).unwrap();
        assert_eq!(r["notSaved"], json!({ "ACME_WIDGET": 1 }), "{cmd}");
        assert!(s.log.iter().any(said), "{cmd}: {:?}", s.log);
    }
    // -WBLOCK takes the objects out of the drawing, so last.
    let r = s.execute("-wblock", &json!({ "path": dwg, "handles": [h] })).unwrap();
    assert_eq!(r["notSaved"], json!({ "ACME_WIDGET": 1 }));
    let _ = std::fs::remove_file(&dwg);

    // DXF keeps them.
    s.execute("undo", &json!({})).unwrap();
    for (cmd, p) in [("export", json!({ "path": dxf })), ("wblock", json!({ "path": dxf, "handles": [h] }))] {
        s.log.clear();
        assert!(s.execute(cmd, &p).unwrap().get("notSaved").is_none(), "{cmd}");
        assert!(!s.log.iter().any(said), "{cmd}: {:?}", s.log);
    }
    let _ = std::fs::remove_file(&dxf);
}

#[test]
fn templates_report_what_dwg_does_not_keep() {
    use cadcraft_engine::cmd::file::drops_unknown;
    assert!(drops_unknown("a.dwg") && drops_unknown("B.DWT"));
    assert!(!drops_unknown("a.dxf"));
}

#[test]
fn solids_whose_geometry_the_data_store_keeps_are_not_reported_from_2013() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    use cadcraft_engine::doc::Handle;
    use cadcraft_engine::doc::foreign::Foreign;
    let mut d = Drawing::new_imperial();
    let kept = d.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    d.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    d.add(&Space::Model, Common::default(), unknown("REGION")).unwrap();
    let record = |h: Handle| {
        vec![
            RawTag { code: 0, value: "ACDSRECORD".into() },
            RawTag { code: 320, value: h.hex() },
            RawTag { code: 2, value: "ASM_Data".into() },
            RawTag { code: 310, value: "00".into() },
        ]
    };
    d.foreign = std::sync::Arc::new(Foreign { data_store: record(kept), ..Foreign::default() });
    // The solid with a data store record keeps its geometry from 2013 on; the others don't.
    assert_eq!(not_saved_as(&d, Version::R2018), [("3DSOLID".to_string(), 1), ("REGION".to_string(), 1)].into_iter().collect());
    // Before 2013 a file has no data store: every solid loses its geometry.
    assert_eq!(not_saved_as(&d, Version::R2010), [("3DSOLID".to_string(), 2), ("REGION".to_string(), 1)].into_iter().collect());
}

/// Another program's proxy entity reaches a DWG from 2013 with the class its group 91
/// names; before 2013 the pinned bridge still leaves it out, so it is reported. When
/// the file has no such class, the DWG leaves it out and says so at every version.
#[test]
fn proxy_entities_are_reported_only_when_their_class_is_unnamed() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    use cadcraft_engine::doc::foreign::Foreign;
    let proxy = |class: i64| {
        EntityKind::Unknown(Unknown {
            dxf_type: "ACAD_PROXY_ENTITY".into(),
            tags: vec![
                RawTag { code: 8, value: "0".into() },
                RawTag { code: 90, value: "498".into() },
                RawTag { code: 91, value: class.to_string() },
            ],
            graphics: Vec::new(),
        })
    };
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), proxy(500)).unwrap();
    d.add(&Space::Model, Common::default(), unknown("MLINE")).unwrap();
    d.foreign = std::sync::Arc::new(Foreign { class_order: vec!["MYAPP_THING".into()], ..Foreign::default() });
    for v in [Version::R2004, Version::R2010, Version::R2013, Version::R2018] {
        let expected = if v < Version::R2013 {
            [("ACAD_PROXY_ENTITY".to_string(), 1), ("MLINE".to_string(), 1)].into_iter().collect()
        } else {
            [("MLINE".to_string(), 1)].into_iter().collect()
        };
        assert_eq!(not_saved_as(&d, v), expected, "{v:?}");
    }
    // A class number the file's CLASSES don't have, or none at all: the DWG can't name the class,
    // leaves the proxy out, and says so from 2013 on too.
    d.add(&Space::Model, Common::default(), proxy(501)).unwrap();
    d.add(&Space::Model, Common::default(), unknown("ACAD_PROXY_ENTITY")).unwrap();
    assert_eq!(not_saved_as(&d, Version::R2018), [("ACAD_PROXY_ENTITY".to_string(), 2), ("MLINE".to_string(), 1)].into_iter().collect());
}

/// Another program's proxy objects are kept in a DWG like its proxy entities, and said so
/// only when the file names no class for them (#2471 review).
#[test]
fn proxy_objects_are_reported_like_proxy_entities() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    use cadcraft_engine::doc::Handle;
    use cadcraft_engine::doc::foreign::{Foreign, ForeignObject};
    let object = |h: u64, class: i64| ForeignObject {
        handle: Handle(h),
        kind: "ACAD_PROXY_OBJECT".into(),
        tags: vec![
            RawTag { code: 5, value: format!("{h:X}") },
            RawTag { code: 90, value: "499".into() },
            RawTag { code: 91, value: class.to_string() },
        ],
    };
    let mut d = Drawing::new_imperial();
    d.foreign = std::sync::Arc::new(Foreign {
        class_order: vec!["MYAPP_DATA".into()],
        objects: vec![object(0x500, 500), object(0x501, 501)],
        ..Foreign::default()
    });
    let lost = |v| not_saved_as(&d, v).get("ACAD_PROXY_OBJECT").copied().unwrap_or(0);
    assert_eq!(lost(Version::R2004), 2, "before 2013 the pinned bridge leaves both out");
    assert_eq!(lost(Version::R2010), 2);
    assert_eq!(lost(Version::R2018), 1, "only the one whose class the file doesn't name");
}

/// A proxy object whose data is DXF groups (70 is 1) is left out of a DWG of any version, so the save
/// says so; one with binary data is kept from 2013, whatever its 70 (#4601).
#[test]
fn proxy_objects_with_dxf_data_are_reported() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    use cadcraft_engine::doc::Handle;
    use cadcraft_engine::doc::foreign::{Foreign, ForeignObject};
    let lost = |data: &[(i32, &str)]| {
        let head = [(5, "500"), (100, "AcDbProxyObject"), (90, "499"), (91, "500"), (71, "33"), (97, "0")];
        let tags = head.iter().chain(data).map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect();
        let mut d = Drawing::new_imperial();
        d.foreign = std::sync::Arc::new(Foreign {
            class_order: vec!["MYAPP_DATA".into()],
            objects: vec![ForeignObject { handle: Handle(0x500), kind: "ACAD_PROXY_OBJECT".into(), tags }],
            ..Foreign::default()
        });
        not_saved_as(&d, Version::R2018).get("ACAD_PROXY_OBJECT").copied().unwrap_or(0)
    };
    assert_eq!(lost(&[(70, "1"), (100, "AcDbData"), (90, "2"), (70, "0")]), 1, "the object's own groups");
    assert_eq!(lost(&[(70, "1")]), 1, "no data");
    assert_eq!(lost(&[(70, "1"), (160, "0"), (161, "16"), (310, "AABB"), (94, "0")]), 0, "binary data");
    assert_eq!(lost(&[(70, "0"), (160, "0"), (161, "16"), (310, "AABB"), (94, "0")]), 0, "binary data in DWG format");
}

/// A DXF of 2013 or later can't hold a solid's SAT-text geometry (it lives in the data store
/// there), so the save leaves it out and says so; 2010 and earlier keep it (#2334).
#[test]
fn saving_sat_text_solids_as_dxf_2013_reports_them() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let mut d = Drawing::new_imperial();
    let sat = EntityKind::Unknown(Unknown {
        dxf_type: "REGION".into(),
        tags: vec![
            RawTag { code: 8, value: "0".into() },
            RawTag { code: 1, value: "400 1 1 0".into() },
            RawTag { code: 3, value: "End-of-ACIS-data".into() },
        ],
        graphics: Vec::new(),
    });
    d.add(&Space::Model, Common::default(), sat).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "region.dxf", None);

    let path = std::env::temp_dir().join(format!("cadcraft-sat-note-{}.dxf", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2018 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "REGION": 1 }));
    assert!(s.log.iter().any(|l| l.contains("Not saved in the DXF file") && l.contains("1 REGION")), "{:?}", s.log);

    // QSAVE takes no version: a `version` passed to it doesn't change what it writes (the
    // drawing's own 2018), so the note still comes.
    let r = s.execute("qsave", &json!({ "path": path.to_string_lossy(), "version": 2010 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "REGION": 1 }));

    let n = s.log.len();
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2010 })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(r.get("notSaved").is_none() && s.log.len() == n);
}

/// LAYOUT SAveas says what a DXF leaves out, as SAVEAS does, not only what a DWG does (#4933).
#[test]
fn a_layout_saved_as_a_dxf_reports_what_it_leaves_out() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let path = std::env::temp_dir().join(format!("cadcraft-layout-note-{}.dxf", std::process::id()));
    for (version, lost) in [("AC1032", Some(json!({ "REGION": 1 }))), ("AC1024", None)] {
        let mut d = Drawing::new_imperial();
        d.header.set_str("ACADVER", version);
        let sat = Unknown { dxf_type: "REGION".into(), tags: vec![RawTag { code: 1, value: "400 1 1 0".into() }], graphics: Vec::new() };
        d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Unknown(sat)).unwrap();
        let mut s = Session::empty();
        s.open_drawing(d, "region.dxf", None);
        let r = s.execute("layout.saveas", &json!({ "name": "Layout1", "path": path.to_string_lossy() })).unwrap();
        assert_eq!(r.get("notSaved"), lost.as_ref(), "{version}");
        assert_eq!(s.log.iter().any(|l| l.contains("Not saved in the DXF file")), lost.is_some(), "{version}: {:?}", s.log);
    }
    let _ = std::fs::remove_file(&path);
}

/// The interactive save asks with the same list, and EXPORT reports it, so overwriting a 2013+
/// DXF never drops solids on a command-line note alone (#2334).
#[test]
fn a_dxf_2013_loss_is_known_before_saving() {
    use cadcraft_engine::cmd::file::loss_on_save;
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let sat = |d: &mut Drawing| {
        let tags = vec![RawTag { code: 8, value: "0".into() }, RawTag { code: 1, value: "400 1 1 0".into() }];
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(Unknown { dxf_type: "REGION".into(), tags, graphics: Vec::new() })).unwrap();
    };
    let mut modern = Drawing::new_imperial();
    modern.header.set_str("ACADVER", "AC1032");
    sat(&mut modern);
    let mut s = Session::empty();
    s.open_drawing(modern, "region.dxf", None);
    assert_eq!(loss_on_save(&s, "region.dxf"), [("REGION".to_string(), 1)].into_iter().collect());

    let path = std::env::temp_dir().join(format!("cadcraft-sat-export-{}.dxf", std::process::id()));
    let r = s.execute("export", &json!({ "path": path.to_string_lossy() })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(r["notSaved"], json!({ "REGION": 1 }));
    assert!(s.log.iter().any(|l| l.contains("Not saved in the DXF file")), "{:?}", s.log);

    let mut old = Drawing::new_imperial();
    old.header.set_str("ACADVER", "AC1024");
    sat(&mut old);
    s.open_drawing(old, "region.dxf", None);
    assert!(loss_on_save(&s, "region.dxf").is_empty(), "2010 keeps SAT text");
}

/// In the Block Editor the file still holds the host drawing: its solids and version decide the
/// note, not the edited block's (#2334).
#[test]
fn the_note_counts_the_host_drawing_while_a_block_is_edited() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let mut d = Drawing::new_imperial();
    let sat = EntityKind::Unknown(Unknown {
        dxf_type: "REGION".into(),
        tags: vec![
            RawTag { code: 8, value: "0".into() },
            RawTag { code: 1, value: "400 1 1 0".into() },
            RawTag { code: 3, value: "End-of-ACIS-data".into() },
        ],
        graphics: Vec::new(),
    });
    d.add(&Space::Model, Common::default(), sat).unwrap();
    d.blocks.insert("Door".into(), std::sync::Arc::new(Block::new("Door")));
    let mut s = Session::empty();
    s.open_drawing(d, "region.dxf", None);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    let path = std::env::temp_dir().join(format!("cadcraft-sat-edit-{}.dxf", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2018 })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(r["notSaved"], json!({ "REGION": 1 }));
}

/// REFEDIT puts a working copy of the block's objects in the drawing, which no file holds: an
/// export while it is open lists the block's object once.
#[test]
fn an_export_during_refedit_does_not_count_the_working_copies() {
    use cadcraft_engine::cmd::file::left_out_message;
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("Part");
    let h = d.new_handle();
    b.entities.push(cadcraft_engine::doc::Entity { handle: h, common: Common::default(), kind: unknown("MLINE") });
    d.blocks.insert("Part".into(), std::sync::Arc::new(b));
    let mut s = Session::empty();
    s.open_drawing(d, "part.dwg", None);
    s.execute("insert", &json!({ "name": "Part", "at": [0, 0] })).unwrap();
    let before = left_out_message(s.doc().unwrap(), "part.dwg");
    assert!(before.as_ref().is_some_and(|m| m.contains("1 MLINE")), "{before:?}");
    s.execute("refedit", &json!({ "name": "Part" })).unwrap();
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Unknown(_))), "a working copy is in the drawing");
    assert_eq!(left_out_message(s.doc().unwrap(), "part.dwg"), before);

    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"x".to_vec()), plot: None });
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let path = std::env::temp_dir().join(format!("cadcraft-refedit-export-{}.dwg", std::process::id()));
    let r = s.execute("export", &json!({ "path": path.to_string_lossy() }));
    let _ = std::fs::remove_file(&path);
    assert_eq!(r.unwrap()["notSaved"], json!({ "MLINE": 1 }));
}

/// A DWG before 2013 writes a solid's SAT text of ACIS 7.0 and later, so a save there doesn't list
/// a solid that holds it; from 2013 the geometry must be in the data store and SAT text alone is
/// lost, so the save lists it. Older SAT (ACIS 4.0) and a solid with neither are always listed
/// (#2334).
#[test]
fn a_dwg_keeps_sat_text_solids_only_before_2013() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let solid = |tags: Vec<RawTag>| EntityKind::Unknown(Unknown { dxf_type: "3DSOLID".into(), tags, graphics: Vec::new() });
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), solid(vec![tag(100, "AcDbModelerGeometry"), tag(1, "700 0 1 0")])).unwrap();
    d.add(&Space::Model, Common::default(), solid(vec![tag(100, "AcDbModelerGeometry"), tag(70, "1")])).unwrap();
    assert_eq!(not_saved_as(&d, Version::R2010), [("3DSOLID".to_string(), 1)].into_iter().collect(), "2010 keeps the SAT-text solid");
    assert_eq!(not_saved_as(&d, Version::R2018), [("3DSOLID".to_string(), 2)].into_iter().collect(), "2018 loses it");
    d.add(&Space::Model, Common::default(), solid(vec![tag(100, "AcDbModelerGeometry"), tag(1, "400 85 1 0")])).unwrap();
    assert_eq!(not_saved_as(&d, Version::R2010), [("3DSOLID".to_string(), 2)].into_iter().collect(), "ACIS 4.0 SAT is listed");
    // The same versions encoded, as a DXF before 2013 holds them: 700 is kept, 400 is listed.
    d.add(&Space::Model, Common::default(), solid(vec![tag(100, "AcDbModelerGeometry"), tag(1, "hoo o n o")])).unwrap();
    assert_eq!(not_saved_as(&d, Version::R2010), [("3DSOLID".to_string(), 2)].into_iter().collect(), "encoded ACIS 7.0 SAT is kept");
    d.add(&Space::Model, Common::default(), solid(vec![tag(100, "AcDbModelerGeometry"), tag(1, "koo gj n o")])).unwrap();
    assert_eq!(not_saved_as(&d, Version::R2010), [("3DSOLID".to_string(), 3)].into_iter().collect(), "encoded ACIS 4.0 SAT is listed");
}

/// A DWG saved from the Block Editor holds the host drawing too, so the question before the save,
/// the save's note and `document.bytes` list what the host loses, and nothing of the open block.
#[test]
fn a_dwg_lists_what_the_host_drawing_loses_while_a_block_is_edited() {
    use cadcraft_engine::cmd::file::loss_on_save;
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"x".to_vec()), plot: None });
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), unknown("MLINE")).unwrap();
    d.blocks.insert("Door".into(), std::sync::Arc::new(Block::new("Door")));
    let mut s = Session::empty();
    s.open_drawing(d, "host.dwg", None);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    let st = s.state_mut().unwrap();
    std::sync::Arc::make_mut(&mut st.doc).add(&Space::Model, Common::default(), unknown("ACAD_TABLE_X")).unwrap();

    let host: std::collections::BTreeMap<_, _> = [("MLINE".to_string(), 1)].into_iter().collect();
    assert_eq!(loss_on_save(&s, "host.dwg"), host, "the question");
    let bytes = s.execute("document.bytes", &json!({ "format": "dwg" })).unwrap();
    assert_eq!(bytes["notSaved"], json!(host), "document.bytes");
    let path = std::env::temp_dir().join(format!("cadcraft-bedit-loss-{}.dwg", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy() }));
    let _ = std::fs::remove_file(&path);
    assert_eq!(r.unwrap()["notSaved"], json!(host), "the save");
}

/// The DWG bridge writes OLE objects (`ole2frame_roundtrip` in the io tests), so saving one as
/// DWG reports nothing for them, at any version, while other unmodelled types are still listed.
/// The type is matched as stored: the bridge gets it as stored too, and acadrust reads only the
/// upper-case spelling into its OLE entity, so any other spelling is still reported.
#[test]
fn ole_objects_are_not_reported() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), unknown("OLE2FRAME")).unwrap();
    d.add(&Space::Model, Common::default(), unknown("MLINE")).unwrap();
    d.add(&Space::Model, Common::default(), unknown("ole2frame")).unwrap();
    let mut b = Block::new("Logo");
    let h = d.new_handle();
    b.entities.push(cadcraft_engine::doc::Entity { handle: h, common: Common::default(), kind: unknown("OLE2FRAME") });
    d.blocks.insert("Logo".into(), std::sync::Arc::new(b));
    for v in [Version::R2000, Version::R2010, Version::R2018] {
        assert_eq!(not_saved_as(&d, v), [("MLINE".to_string(), 1), ("ole2frame".to_string(), 1)].into_iter().collect(), "{v:?}");
    }
}

/// Express Tools arc-aligned text (ARCALIGNEDTEXT) with its CLASS reaches a DWG of every version
/// the save offers through the bridge (#4180): what the save reports as not saved and what the
/// DWG read back holds agree.
#[test]
fn arc_aligned_text_is_reported_only_if_the_dwg_loses_it() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    cadcraft_io::dwg_worker::allow_in_process();
    let text = |handle: &str, words: &str| {
        format!(
            "0\nARCALIGNEDTEXT\n5\n{handle}\n100\nAcDbEntity\n8\n0\n100\nAcDbArcAlignedText\n1\n{words}\n2\ntxt.shx\n7\nStandard\n\
             10\n55\n20\n30\n30\n0\n40\n25\n41\n1\n42\n4.5\n50\n30\n51\n210\n79\n1\n90\n7\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nARCALIGNEDTEXT\n2\nAcDbArcAlignedText\n3\nACAD Express Tools\n90\n127\n91\n2\n280\n0\n281\n1\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nEOF\n",
        text("2A", "Arc text"),
        text("2B", "More text")
    );
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let arc_texts = |d: &Drawing| d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "ARCALIGNEDTEXT")).count();
    assert_eq!(arc_texts(&d), 2);
    for v in [Version::R2000, Version::R2010, Version::R2018] {
        let dwg = cadcraft_io::write_with(&d, "x.dwg", &cadcraft_io::SaveOptions { version: Some(v), binary: false }).unwrap();
        let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
        let reported = not_saved_as(&d, v).get("ARCALIGNEDTEXT").copied().unwrap_or(0);
        assert_eq!(arc_texts(&d) - arc_texts(&back), reported, "{v:?}: kept {} of {}", arc_texts(&back), arc_texts(&d));
    }
}

/// A solid whose geometry only the data store keeps (read from a 2013+ file) has nothing to write
/// to a DXF of 2010 or earlier, which has no data store: the save leaves it out and says so, and
/// the interactive save knows it beforehand; 2013 and later keep it (#2334).
#[test]
fn saving_data_store_solids_as_dxf_2010_reports_them() {
    use cadcraft_engine::cmd::file::loss_on_save;
    use cadcraft_engine::doc::foreign::Foreign;
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let mut d = Drawing::new_imperial();
    d.header.set_str("ACADVER", "AC1032");
    let h = d.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    let record = vec![
        RawTag { code: 0, value: "ACDSRECORD".into() },
        RawTag { code: 320, value: h.hex() },
        RawTag { code: 2, value: "ASM_Data".into() },
        RawTag { code: 310, value: "00".into() },
    ];
    d.foreign = std::sync::Arc::new(Foreign { data_store: record, ..Foreign::default() });
    let mut s = Session::empty();
    s.open_drawing(d, "solid.dxf", None);
    assert!(loss_on_save(&s, "solid.dxf").is_empty(), "2018 keeps it");

    let path = std::env::temp_dir().join(format!("cadcraft-ds-note-{}.dxf", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2010 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "3DSOLID": 1 }));
    assert!(s.log.iter().any(|l| l.contains("2010 and earlier have no data store") && l.contains("1 3DSOLID")), "{:?}", s.log);
    assert_eq!(loss_on_save(&s, "solid.dxf"), [("3DSOLID".to_string(), 1)].into_iter().collect(), "now a 2010 drawing");

    let n = s.log.len();
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2018 })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(r.get("notSaved").is_none() && s.log.len() == n);
}

/// A proxy entity (as a 2010 file has it) whose string stream is `strings` long (group 162).
fn proxy_entity(strings: &str) -> EntityKind {
    let tags = [(8, "0"), (100, "AcDbProxyEntity"), (90, "498"), (91, "500"), (162, strings), (161, "16"), (310, "AABB")];
    EntityKind::Unknown(Unknown {
        dxf_type: "ACAD_PROXY_ENTITY".into(),
        tags: tags.iter().map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect(),
        graphics: Vec::new(),
    })
}

/// A DXF before 2007 has no form for a proxy's separate string stream: the writer leaves such a
/// proxy out, and the save says so instead of dropping it silently (#3229).
#[test]
fn a_dxf_before_2007_reports_the_proxies_it_leaves_out() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    // SAVEAS at a chosen version goes through this hook (each test may run in its own process).
    set_write_as(|_, _, _: &SaveAs| Ok(b"x".to_vec()));
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), proxy_entity("8")).unwrap();
    d.add(&Space::Model, Common::default(), proxy_entity("0")).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "proxy.dxf", None);
    let path = std::env::temp_dir().join(format!("cadcraft-proxy-r2000-{}.dxf", std::process::id()));
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2000 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "ACAD_PROXY_ENTITY": 1 }), "only the one with strings");
    assert!(s.log.iter().any(|l| l.contains("DXF before 2007") && l.contains("1 ACAD_PROXY_ENTITY")), "{:?}", s.log);
    let r = s.execute("saveas", &json!({ "path": path.to_string_lossy(), "version": 2007 })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(r.get("notSaved").is_none(), "2007 keeps it");
}

/// The interactive QSAVE asks before a pre-2007 DXF replaces a file and leaves such proxies out,
/// with the same list (#3229).
#[test]
fn a_pre_2007_dxf_proxy_loss_is_known_before_saving() {
    use cadcraft_engine::cmd::file::loss_on_save;
    let drawing = |acadver: &str| {
        let mut d = Drawing::new_imperial();
        d.header.set_str("ACADVER", acadver);
        d.add(&Space::Model, Common::default(), proxy_entity("8")).unwrap();
        d
    };
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015"), "proxy.dxf", None);
    assert_eq!(loss_on_save(&s, "proxy.dxf"), [("ACAD_PROXY_ENTITY".to_string(), 1)].into_iter().collect());
    s.open_drawing(drawing("AC1021"), "proxy.dxf", None);
    assert!(loss_on_save(&s, "proxy.dxf").is_empty(), "2007 keeps it");
}

/// EXPORT writes a DXF at the drawing's own version: before 2007 it leaves the same proxies out
/// and says so, like a save (#3229).
#[test]
fn exporting_a_dxf_before_2007_reports_the_proxies_it_leaves_out() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let drawing = |acadver: &str| {
        let mut d = Drawing::new_imperial();
        d.header.set_str("ACADVER", acadver);
        d.add(&Space::Model, Common::default(), proxy_entity("8")).unwrap();
        d.add(&Space::Model, Common::default(), proxy_entity("0")).unwrap();
        d
    };
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015"), "proxy.dxf", None);
    let r = s.execute("export", &json!({ "format": "dxf" })).unwrap();
    assert_eq!(r["notSaved"], json!({ "ACAD_PROXY_ENTITY": 1 }), "only the one with strings");
    assert!(s.log.iter().any(|l| l.contains("DXF before 2007") && l.contains("1 ACAD_PROXY_ENTITY")), "{:?}", s.log);
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1021"), "proxy.dxf", None);
    let r = s.execute("export", &json!({ "format": "dxf" })).unwrap();
    assert!(r.get("notSaved").is_none(), "2007 keeps it");
}
