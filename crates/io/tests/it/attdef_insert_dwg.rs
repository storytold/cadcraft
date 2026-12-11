//! A centre-justified ATTDEF keeps its insertion point in a DWG (#2464): AutoCAD puts it where the
//! baseline of the displayed tag starts, which for an attribute with an empty default value is
//! further from the alignment point than half a height.

use cadcraft_doc::EntityKind;
use cadcraft_io::{SaveOptions, Version, read, write_with};

/// The `insert` x of the only ATTDEF in `d`.
fn attdef_x(d: &cadcraft_doc::Drawing) -> f64 {
    d.model.iter().find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.insert.x) } else { None }).expect("an ATTDEF")
}

#[test]
fn centred_attdef_with_an_empty_value_keeps_its_insertion_point() {
    // The tag "LONGTAG" at height 2.5, centred on x = 100: its baseline starts half a width left.
    // The stored point is 1 off that start (within the tolerance), so a write that recomputed
    // it from the tag would not pass for keeping it.
    let width = cadcraft_fonts::line_width("LONGTAG", 2.5, 1.0);
    let start = 100.0 - width / 2.0 - 1.0;
    assert!(100.0 - start > 3.0, "the point is well over a height from the alignment point");
    assert_kept(start);
}

/// A stored point that a tag-width baseline would move is kept too (review of #2466): the check
/// does not rely on the font's width of the tag, so this one is only 0.5 from the alignment point.
#[test]
fn centred_attdef_point_near_the_alignment_point_is_kept() {
    assert_kept(99.5);
}

/// An ATTRIB that carries no colour/linetype/lineweight groups of its own takes its
/// definition's on reopening — and reads back with none of its own again, instead of the
/// writer's spelled-out inheritance becoming its own properties on the first save.
#[test]
fn attrib_without_own_properties_keeps_none_of_them() {
    let text = "0\nSECTION\n2\nBLOCKS\n\
        0\nBLOCK\n2\nB\n10\n0\n20\n0\n\
        0\nATTDEF\n8\n0\n62\n2\n6\nDASHED\n370\n35\n10\n0\n20\n0\n40\n2.5\n1\ndef\n7\nSTANDARD\n72\n0\n2\nT1\n70\n8\n\
        0\nENDBLK\n10\n0\n20\n0\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nINSERT\n8\n0\n2\nB\n10\n100\n20\n200\n66\n1\n\
        0\nATTRIB\n8\n0\n10\n0\n20\n0\n40\n2.5\n1\nval\n7\nSTANDARD\n72\n0\n2\nT1\n70\n0\n\
        0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let props = |d: &cadcraft_doc::Drawing| {
        let ins = d.model.iter().find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        }).expect("the INSERT");
        let p = &ins.attribs[0].props;
        (p.color, p.linetype.clone(), p.lineweight)
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(props(&d), (None, None, None), "as read");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(props(&read(&as_dxf, "t.dxf").unwrap()), (None, None, None), "kept as DXF");
}

/// An ATTDEF (or justified TEXT) read with its insertion at its alignment point holds
/// the computed baseline start from the read on: the writer treats insert == align as
/// "compute on export", so holding the alignment point in the model flips it on save.
/// Locally made text still has insert == align until written.
#[test]
fn attdef_at_its_alignment_point_holds_the_computed_baseline() {
    let text = "0\nSECTION\n2\nBLOCKS\n\
        0\nBLOCK\n2\nB\n10\n0\n20\n0\n\
        0\nATTDEF\n8\n0\n10\n10\n20\n0\n40\n2.5\n1\nAB\n7\nSTANDARD\n72\n1\n11\n10\n21\n0\n2\nT1\n70\n8\n\
        0\nENDBLK\n10\n0\n20\n0\n0\nENDSEC\n0\nENDSEC\n0\nEOF\n";
    let insert_x = |d: &cadcraft_doc::Drawing| {
        d.block("B")
            .unwrap()
            .entities
            .iter()
            .find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.insert.x) } else { None })
            .expect("the ATTDEF")
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert!(insert_x(&d) < 10.0, "computed baseline spent at read: {}", insert_x(&d));
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(insert_x(&read(&as_dxf, "t.dxf").unwrap()), insert_x(&d), "stable through a save");
}

/// An entity's linetype takes the drawing's spelling of its name (case-insensitively):
/// a DWG rendition spells the seeded Continuous CONTINUOUS, and the writer's own records
/// spell it Continuous, so the spelling flipped on every DWG save (5k properties diffs).
#[test]
fn entity_linetypes_take_the_drawings_spelling() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n10\n8\n0\n6\nCONTINUOUS\n10\n0\n20\n0\n11\n1\n21\n1\n0\nLINE\n5\n11\n8\n0\n6\nBYBLOCK\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n";
    let linetypes = |d: &cadcraft_doc::Drawing| d.model.iter().map(|e| e.common.linetype.clone()).collect::<Vec<_>>();
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(linetypes(&d), ["Continuous", "ByBlock"], "as read");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(linetypes(&read(&as_dxf, "t.dxf").unwrap()), ["Continuous", "ByBlock"], "kept as DXF");
}

/// An ATTRIB (and its ATTDEF) whose stored insertion point is where the file's own font puts
/// the baseline start — further from CADCraft's computed start than the closeness tolerance,
/// because the fonts' widths differ — keeps that point exactly: the file's point is
/// authoritative for the text it holds, and re-fitting it to CADCraft's font moved ~57k
/// attribute inserts in the round-trip report.
#[test]
fn attrib_insert_far_from_the_computed_start_is_kept() {
    cadcraft_io::dwg_worker::allow_in_process();
    // Centred on x = 10 at height 2.5: CADCraft's start for "." is about x = 9.6, the stored
    // one (the file font's) is x = 7, well outside the closeness tolerance.
    let text = "0\nSECTION\n2\nBLOCKS\n\
        0\nBLOCK\n2\nB\n10\n0\n20\n0\n\
        0\nATTDEF\n8\n0\n10\n7\n20\n0\n40\n2.5\n1\n.\n7\nSTANDARD\n72\n1\n11\n10\n21\n0\n3\nPrompt\n2\nT1\n70\n8\n\
        0\nENDBLK\n10\n0\n20\n0\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nINSERT\n8\n0\n2\nB\n10\n100\n20\n200\n66\n1\n\
        0\nATTRIB\n8\n0\n10\n7\n20\n0\n40\n2.5\n1\n.\n7\nSTANDARD\n72\n1\n11\n10\n21\n0\n2\nT1\n70\n0\n\
        0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let inserts = |d: &cadcraft_doc::Drawing| -> Vec<f64> {
        let mut v = Vec::new();
        if let Some(b) = d.block("B") {
            v.extend(b.entities.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.insert.x) } else { None }));
        }
        v.extend(d.model.iter().filter_map(|e| {
            if let EntityKind::Insert(i) = &e.kind { i.attribs.iter().map(|a| a.text.insert.x).collect::<Vec<_>>().into_iter().next() } else { None }
        }));
        v
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(inserts(&d), [7.0, 7.0].map(f64::from).to_vec()[..], "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(inserts(&read(&as_dxf, "t.dxf").unwrap()), [7.0, 7.0].map(f64::from).to_vec()[..], "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(inserts(&read(&dwg, "t.dwg").unwrap()), [7.0, 7.0].map(f64::from).to_vec()[..], "kept as DWG");
}

/// An empty Middle ATTRIB whose file points stand together (group 10 = group 11, as the
/// DWG bridge rendition writes them) keeps that point: the computed start of an empty
/// string sits half a height away and moved every such attrib in the round-trip report.
#[test]
fn empty_middle_attrib_keeps_its_insertion_point() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = "0\nSECTION\n2\nBLOCKS\n\
        0\nBLOCK\n2\nB\n10\n0\n20\n0\n\
        0\nENDBLK\n10\n0\n20\n0\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nINSERT\n8\n0\n2\nB\n10\n100\n20\n200\n66\n1\n\
        0\nATTRIB\n8\n0\n10\n7\n20\n3\n40\n2.5\n1\n\n7\nSTANDARD\n72\n4\n73\n0\n11\n7\n21\n3\n2\nT2\n70\n0\n\
        0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let points = |d: &cadcraft_doc::Drawing| -> Vec<(f64, f64)> {
        d.model
            .iter()
            .flat_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attribs.iter().map(|a| (a.text.insert.x, a.text.insert.y)).collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect()
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(points(&d), [(7.0, 3.0)].to_vec()[..], "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(points(&read(&as_dxf, "t.dxf").unwrap()), [(7.0, 3.0)].to_vec()[..], "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(points(&read(&dwg, "t.dwg").unwrap()), [(7.0, 3.0)].to_vec()[..], "kept as DWG");
}

/// An empty Middle TEXT whose file points stand together (group 10 = group 11) keeps
/// that point, as an empty ATTRIB does: the computed start of an empty string sits
/// half a height away.
#[test]
fn empty_middle_text_keeps_its_insertion_point() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = "0\nSECTION\n2\nENTITIES\n\
        0\nTEXT\n8\n0\n10\n7\n20\n3\n40\n2.5\n1\n\n7\nSTANDARD\n72\n4\n73\n0\n11\n7\n21\n3\n\
        0\nENDSEC\n0\nEOF\n";
    let points = |d: &cadcraft_doc::Drawing| -> Vec<(f64, f64)> {
        d.model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some((t.insert.x, t.insert.y)),
                _ => None,
            })
            .collect()
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(points(&d), [(7.0, 3.0)].to_vec()[..], "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(points(&read(&as_dxf, "t.dxf").unwrap()), [(7.0, 3.0)].to_vec()[..], "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(points(&read(&dwg, "t.dwg").unwrap()), [(7.0, 3.0)].to_vec()[..], "kept as DWG");
}

/// A justified TEXT whose file points stand together (group 10 = group 11, as some
/// producers write centered text) keeps that point: it is the file's own baseline start,
/// and re-fitting it to CADCraft's font widths moves every such stamp text sideways
/// (corpus msh/prhc titleblock TEXTs).
#[test]
fn justified_text_with_insert_at_its_alignment_point_is_kept() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = "0\nSECTION\n2\nENTITIES\n\
        0\nTEXT\n8\n0\n10\n10\n20\n3\n40\n2.5\n1\nWW\n7\nSTANDARD\n72\n1\n11\n10\n21\n3\n\
        0\nENDSEC\n0\nEOF\n";
    let points = |d: &cadcraft_doc::Drawing| -> Vec<(f64, f64)> {
        d.model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some((t.insert.x, t.insert.y)),
                _ => None,
            })
            .collect()
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(points(&d), [(10.0, 3.0)].to_vec()[..], "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(points(&read(&as_dxf, "t.dxf").unwrap()), [(10.0, 3.0)].to_vec()[..], "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(points(&read(&dwg, "t.dwg").unwrap()), [(10.0, 3.0)].to_vec()[..], "kept as DWG");
}

/// An ATTDEF's vertical alignment is group 74; group 73 there is the field length (the
/// DWG rendition writes both). Reading 73 first lost the alignment (baseline instead of
/// middle) on every DWG round trip of such a definition (corpus hpha ELEV-TAG).
#[test]
fn attdef_vertical_alignment_comes_from_group_74() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = "0\nSECTION\n2\nBLOCKS\n\
        0\nBLOCK\n2\nB\n10\n0\n20\n0\n\
        0\nATTDEF\n8\n0\n10\n7\n20\n3\n40\n2.5\n1\ndef\n7\nSTANDARD\n72\n0\n73\n0\n74\n2\n11\n7\n21\n3\n3\nPrompt\n2\nT1\n70\n8\n\
        0\nENDBLK\n10\n0\n20\n0\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nINSERT\n8\n0\n2\nB\n10\n100\n20\n200\n66\n1\n\
        0\nATTRIB\n8\n0\n10\n7\n20\n3\n40\n2.5\n1\ndef\n7\nSTANDARD\n72\n0\n74\n2\n11\n7\n21\n3\n2\nT1\n70\n0\n\
        0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let valigns = |d: &cadcraft_doc::Drawing| -> Vec<cadcraft_doc::VAlign> {
        let mut v = Vec::new();
        if let Some(b) = d.block("B") {
            v.extend(b.entities.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.valign) } else { None }));
        }
        v.extend(d.model.iter().filter_map(|e| {
            if let EntityKind::Insert(i) = &e.kind { i.attribs.iter().map(|a| a.text.valign).collect::<Vec<_>>().into_iter().next() } else { None }
        }));
        v
    };
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    assert_eq!(valigns(&d), [cadcraft_doc::VAlign::Middle, cadcraft_doc::VAlign::Middle].to_vec()[..], "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(valigns(&read(&as_dxf, "t.dxf").unwrap()), [cadcraft_doc::VAlign::Middle, cadcraft_doc::VAlign::Middle].to_vec()[..], "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(valigns(&read(&dwg, "t.dwg").unwrap()), [cadcraft_doc::VAlign::Middle, cadcraft_doc::VAlign::Middle].to_vec()[..], "kept as DWG");
}

/// A justified TEXT whose stored insertion point is the file font's baseline start (group
/// 10 ≠ group 11, further from CADCraft's computed start than the closeness tolerance)
/// keeps that point exactly, as an ATTRIB does: locally made justified text has its
/// insertion at its alignment point and takes the computed start instead.
#[test]
fn justified_text_insert_far_from_the_computed_start_is_kept() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n5\n10\n8\n0\n10\n7\n20\n0\n40\n2.5\n1\n.\n7\nSTANDARD\n72\n1\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
    let insert_x = |d: &cadcraft_doc::Drawing| {
        d.model
            .iter()
            .find_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.insert.x) } else { None })
            .expect("the TEXT")
    };
    let d = read(dxf.as_bytes(), "t.dxf").unwrap();
    assert_eq!(insert_x(&d), 7.0, "read as stored");
    let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
    assert_eq!(insert_x(&read(&as_dxf, "t.dxf").unwrap()), 7.0, "kept as DXF");
    let dwg = write_with(&d, "t.dwg", &SaveOptions::default()).unwrap();
    assert_eq!(insert_x(&read(&dwg, "t.dwg").unwrap()), 7.0, "kept as DWG");
}

/// A centred ATTDEF with an empty default value and group 10 at `start`, group 11 at x = 100 is
/// read from DXF and kept by a write as DXF and as DWG (both versions). The displayed text is the
/// tag whatever the prompt: with a prompt, an empty one (group 3 empty) and none (no group 3).
fn assert_kept(start: f64) {
    cadcraft_io::dwg_worker::allow_in_process();
    for prompt in ["3\nprompt\n", "3\n\n", ""] {
        let dxf = format!(
            "0\nSECTION\n2\nENTITIES\n0\nATTDEF\n8\n0\n10\n{start}\n20\n5.0\n40\n2.5\n1\n\n7\nSTANDARD\n72\n1\n11\n100.0\n21\n5.0\n{prompt}2\nLONGTAG\n70\n8\n0\nENDSEC\n0\nEOF\n"
        );
        let d = read(dxf.as_bytes(), "t.dxf").unwrap();
        assert!((attdef_x(&d) - start).abs() < 1e-6, "read from DXF");
        let as_dxf = cadcraft_io::write(&d, "t.dxf").unwrap();
        assert!((attdef_x(&read(&as_dxf, "t.dxf").unwrap()) - start).abs() < 1e-6, "DXF, prompt {prompt:?}: insertion point changed");
        for version in [Version::R2000, Version::R2018] {
            let dwg = write_with(&d, "t.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
            let back = read(&dwg, "t.dwg").unwrap();
            assert!((attdef_x(&back) - start).abs() < 1e-6, "{version:?}, prompt {prompt:?}: insertion point {} instead of {start}", attdef_x(&back));
        }
    }
}
