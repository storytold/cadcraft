//! An MTEXT keeps its drawing direction (72) and, while its text and size are unedited, its
//! defined height (46) and extents (42, 43) through a save (#4182). The writer used to write
//! direction 5 ("by style") for every MTEXT and none of the other three.

use cadcraft_doc::{Drawing, EntityKind};

const DIRECTION: i64 = 1;
const DEFINED_HEIGHT: f64 = 7.5;
const EXTENT_WIDTH: f64 = 3.25;
const EXTENT_HEIGHT: f64 = 1.75;

/// A 2013 DXF with one MTEXT: left to right drawing direction, a defined height and extents.
fn source() -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nMTEXT\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbMText\n10\n1\n20\n2\n30\n0\n40\n2.5\n41\n30\n46\n{DEFINED_HEIGHT}\n71\n1\n72\n{DIRECTION}\n\
         1\nFirst line\\PSecond line\n7\nStandard\n42\n{EXTENT_WIDTH}\n43\n{EXTENT_HEIGHT}\n73\n1\n44\n1\n0\nENDSEC\n0\nEOF\n"
    )
}

fn save(d: &Drawing) -> String {
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &opts).unwrap()).unwrap()
}

/// The groups of the first MTEXT record of a DXF text.
fn mtext_groups(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut pairs = lines.chunks(2).filter(|p| p.len() == 2).map(|p| (p[0].parse::<i32>().unwrap_or(-1), p[1].to_string()));
    let mut out = Vec::new();
    let mut inside = false;
    for (code, value) in pairs.by_ref() {
        if code == 0 {
            if inside {
                break;
            }
            inside = value == "MTEXT";
        } else if inside {
            out.push((code, value));
        }
    }
    out
}

fn value(groups: &[(i32, String)], code: i32) -> Option<f64> {
    groups.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.parse().ok())
}

fn edit_mtext(d: &mut Drawing, f: impl FnOnce(&mut cadcraft_doc::MText)) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))).map(|e| e.handle).unwrap();
    d.modify_entity(h, |e| {
        if let EntityKind::MText(t) = &mut e.kind {
            f(t);
        }
    })
    .unwrap();
}

#[test]
fn unedited_mtext_keeps_direction_height_and_extents() {
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "drawing direction as read, not 5");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT));
    assert_eq!(value(&g, 42), Some(EXTENT_WIDTH));
    assert_eq!(value(&g, 43), Some(EXTENT_HEIGHT));
}

/// An MTEXT that is annotative when read is brought to paper size, so the file's sizes, measured
/// at its scale, are not the model's: it falls back to the written values, also once it stops
/// being annotative.
#[test]
fn an_mtext_annotative_when_read_keeps_no_extents() {
    let mut d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    let scale = d.anno_scale("1:10").cloned().unwrap();
    d.header.set_str("CANNOSCALE", "1:10");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))).map(|e| e.handle).unwrap();
    d.modify_entity(h, |e| cadcraft_doc::set_annotative(e, true, &scale)).unwrap();
    // The file as another program has it: the text at 1:10, its sizes there beside it.
    let text = save(&d);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let marker = lines.iter().position(|l| l.trim() == "AcDbMText").unwrap();
    // Codes and values alternate after the marker; the sizes go ahead of the attachment (71).
    let at = (marker + 1..lines.len()).step_by(2).find(|&i| lines[i].trim() == "71").unwrap();
    let sizes = format!("46\n{DEFINED_HEIGHT}\n42\n{EXTENT_WIDTH}\n43\n{EXTENT_HEIGHT}");
    lines.splice(at..at, sizes.lines().map(str::to_string));
    let mut read = cadcraft_io::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
    let h = read.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))).map(|e| e.handle).unwrap();
    read.modify_entity(h, |e| {
        assert!(cadcraft_doc::is_annotative(e), "read as annotative");
        cadcraft_doc::set_annotative(e, false, &scale);
    })
    .unwrap();
    let g = mtext_groups(&save(&read));
    assert!([46, 42, 43].iter().all(|c| value(&g, *c).is_none()), "no size measured at another scale: {g:?}");
    assert_eq!(value(&g, 72), Some(5.0), "the written value, by style");
}

#[test]
fn moving_an_mtext_keeps_its_extents() {
    let mut d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    edit_mtext(&mut d, |t| t.insert.x += 10.0);
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 42), Some(EXTENT_WIDTH), "a move does not change the text's size");
    assert_eq!(value(&g, 72), Some(DIRECTION as f64));
}

#[test]
fn editing_the_text_drops_the_stale_extents_but_keeps_the_direction() {
    let mut d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    edit_mtext(&mut d, |t| t.contents = "A much longer line of text than before".into());
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the direction holds whatever the text says");
    assert!(value(&g, 46).is_none() && value(&g, 42).is_none() && value(&g, 43).is_none(), "extents of the old text are not written: {g:?}");
}

#[test]
fn a_new_mtext_is_written_by_style() {
    let mut d = Drawing::new_metric();
    let m = cadcraft_doc::MText {
        insert: cadcraft_geom::Vec3::ZERO,
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "New".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    d.add(&cadcraft_doc::Space::Model, cadcraft_doc::Common::default(), EntityKind::MText(m)).unwrap();
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(5.0));
    assert!(value(&g, 42).is_none() && value(&g, 46).is_none());
}

#[test]
fn keeping_mtext_groups_sets_no_version() {
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    assert!(!d.foreign.kept.is_empty(), "the groups are kept");
    assert_eq!(d.foreign.version, None, "the version the DWG writer reads is not set for them");
    assert_eq!(d.foreign.kept_version.as_deref(), Some("AC1027"), "the file's version, for the defined height");
}

#[test]
fn changing_the_text_style_drops_the_extents_it_made_stale() {
    let mut d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    // The MTEXT is as read; its style is what changed (a wider font lays the same text out wider).
    d.text_styles.by_name_mut("Standard").unwrap().width_factor = 2.0;
    let g = mtext_groups(&save(&d));
    assert!(value(&g, 42).is_none() && value(&g, 43).is_none(), "extents of the old style's layout are not written: {g:?}");
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the direction holds whatever the style says");
}

#[test]
fn a_group_inside_an_application_group_is_not_the_direction() {
    let one = source();
    let text = one.replace("71\n1\n72\n1\n", "102\n{APP\n72\n3\n46\n99\n102\n}\n71\n1\n72\n1\n");
    assert_ne!(text, one, "the source has the groups patched");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the MTEXT's own direction, not the application's");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT), "the MTEXT's own defined height, not the application's");
}

#[test]
fn a_column_group_inside_an_application_group_does_not_end_the_own_groups() {
    // Ahead of the real 46 and 72: an application group holding a 75 (the column type's code),
    // and another with a 72 and a 46 after it.
    let one = source();
    let text = one.replace("46\n7.5\n71\n1\n72\n1\n", "102\n{APP\n75\n2\n102\n}\n102\n{APP2\n72\n3\n46\n99\n102\n}\n46\n7.5\n71\n1\n72\n1\n");
    assert_ne!(text, one, "the source has the groups patched");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the MTEXT's own direction, past the application's 75");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT), "the MTEXT's own defined height, not the application's");
    assert_eq!(value(&g, 42), Some(EXTENT_WIDTH), "the extents after them are still its own");
}

#[test]
fn a_block_record_does_not_lend_its_groups_to_the_top_level_one_of_its_handle() {
    // A block's MTEXT and a top-level one both with handle 100: the reader keeps 100 for the
    // top-level one, so its groups are the ones kept (the block's is renumbered).
    let one = source();
    let from = one.find("0\nMTEXT").unwrap();
    let to = one.find("0\nENDSEC\n0\nEOF").unwrap();
    let in_block = one[from..to].replace("72\n1\n", "72\n3\n").replace("46\n7.5\n", "46\n9\n");
    let blocks = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n5\n200\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\nB1\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB1\n1\n\n{in_block}\
         0\nENDBLK\n5\n201\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n0\nENDSEC\n"
    );
    let at = one.find("0\nSECTION\n2\nENTITIES").unwrap();
    let text = format!("{}{}{}", &one[..at], blocks, &one[at..]);
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let saved = save(&d);
    // The groups after the section's name, which pair up from their first code.
    let entities = saved[saved.find("ENTITIES").unwrap() + "ENTITIES".len()..].trim_start();
    let g = mtext_groups(entities);
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the top-level record's direction");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT), "the top-level record's defined height");
}

#[test]
fn a_record_repeating_a_handle_does_not_lend_its_groups() {
    // Two records with handle 100: the first keeps it, so its groups are the ones kept.
    let one = source();
    let from = one.find("0\nMTEXT").unwrap();
    let to = one.find("0\nENDSEC\n0\nEOF").unwrap();
    let second = one[from..to].replace("72\n1\n", "72\n3\n").replace("46\n7.5\n", "46\n9\n");
    let text = format!("{}{}{}", &one[..to], second, &one[to..]);
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let g = mtext_groups(&save(&d));
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the first record's direction");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT), "the first record's defined height");
}

#[test]
fn an_embedded_object_tag_inside_an_application_group_does_not_end_the_own_groups() {
    // An application group holding a 101 ahead of the real 72 and 46: it is the application's,
    // not the MTEXT's embedded object.
    let one = source();
    let text = one.replace("46\n7.5\n71\n1\n72\n1\n", "102\n{APP\n101\nEmbedded\n102\n}\n46\n7.5\n71\n1\n72\n1\n");
    assert_ne!(text, one, "the source has the groups patched");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let g = mtext_groups(&save(&d));
    assert!(g.iter().any(|(c, v)| *c == 1 && v.contains("First line")), "the contents are read past the application's 101: {g:?}");
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the MTEXT's own direction, past the application's 101");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT));
    assert_eq!(value(&g, 42), Some(EXTENT_WIDTH));
}

#[test]
fn a_second_entities_section_is_read_for_its_groups_as_the_entity_reader_reads_it() {
    // A block's MTEXT and a top-level one share handle 100, the top-level one in a second ENTITIES
    // section: the entity reader keeps 100 for it, so its groups are the ones kept.
    let one = source();
    let from = one.find("0\nMTEXT").unwrap();
    let to = one.find("0\nENDSEC\n0\nEOF").unwrap();
    let in_block = one[from..to].replace("72\n1\n", "72\n3\n").replace("46\n7.5\n", "46\n9\n");
    let blocks = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n5\n200\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\nB1\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB1\n1\n\n{in_block}\
         0\nENDBLK\n5\n201\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n0\nENDSEC\n"
    );
    let at = one.find("0\nSECTION\n2\nENTITIES").unwrap();
    let text = format!("{}{}0\nSECTION\n2\nENTITIES\n0\nENDSEC\n{}", &one[..at], blocks, &one[at..]);
    assert_eq!(text.matches("2\nENTITIES").count(), 2, "two ENTITIES sections");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let saved = save(&d);
    let entities = saved[saved.find("ENTITIES").unwrap() + "ENTITIES".len()..].trim_start();
    let g = mtext_groups(entities);
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the top-level record's direction");
    assert_eq!(value(&g, 46), Some(DEFINED_HEIGHT), "the top-level record's defined height");
}

fn first_mtext(d: &Drawing) -> cadcraft_doc::MText {
    d.model.iter().find_map(|e| if let EntityKind::MText(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

#[test]
fn a_column_group_inside_an_application_group_does_not_hide_the_rotation() {
    // The application's 75 comes ahead of the MTEXT's own rotation (50).
    let one = source();
    let text = one.replace("40\n2.5\n41\n30\n", "40\n2.5\n102\n{APP\n75\n2\n102\n}\n50\n30\n41\n30\n");
    assert_ne!(text, one, "the source has the groups patched");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    assert!((t.rotation - 30f64.to_radians()).abs() < 1e-9, "the rotation after the application's 75: {}", t.rotation);
}

#[test]
fn values_inside_an_application_group_are_not_the_embedded_columns() {
    // The embedded object's own count is 2 (72) and the application's, ahead of it, is 9.
    let one = source();
    let text = one.replace(
        "73\n1\n44\n1\n0\nENDSEC",
        "101\nEmbedded Object\n102\n{APP\n72\n9\n44\n77\n102\n}\n70\n1\n71\n1\n72\n2\n44\n5\n45\n0.5\n73\n1\n74\n0\n0\nENDSEC",
    );
    assert_ne!(text, one, "the source has the embedded object patched in");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    let c = t.columns.expect("the columns of the embedded object");
    assert_eq!(c.count, 2, "the object's own count, not the application's");
    assert!((t.width - 5.0).abs() < 1e-9, "the object's own column width: {}", t.width);
}

#[test]
fn contents_inside_an_application_group_are_not_the_text() {
    // An application group holding a 101 and a group 3 ahead of the MTEXT's own contents.
    let one = source();
    let text = one.replace("1\nFirst line", "102\n{APP\n101\nx\n3\nLEAK\n102\n}\n1\nFirst line");
    assert_ne!(text, one, "the source has the groups patched");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    assert!(t.contents.starts_with("First line") && !t.contents.contains("LEAK"), "contents: {:?}", t.contents);
}

#[test]
fn an_application_group_never_closed_loses_nothing_after_it() {
    // A record cut short inside an application group: what follows is still the MTEXT's.
    let one = source();
    let text = one.replace("40\n2.5\n41\n30\n", "102\n{APP\n40\n2.5\n41\n30\n");
    assert_ne!(text, one, "the source has the groups patched");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    assert!(t.contents.starts_with("First line"), "contents: {:?}", t.contents);
    assert!((t.height - 2.5).abs() < 1e-9, "height: {}", t.height);
}

#[test]
fn a_group_never_closed_does_not_bring_back_the_closed_ones_before_it() {
    // A closed application group holding a 101, then the text, then a group cut short: the closed
    // group's 101 is the application's, not the embedded object's, so the text is still read.
    let one = source();
    let text = one.replace("40\n2.5\n41\n30\n", "102\n{APP\n101\nx\n102\n}\n40\n2.5\n41\n30\n102\n{Y\n");
    assert_ne!(text, one, "the source has the groups patched");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    assert!(t.contents.starts_with("First line"), "contents: {:?}", t.contents);
    assert!((t.height - 2.5).abs() < 1e-9, "height: {}", t.height);
}

#[test]
fn a_group_never_closed_does_not_bring_back_a_closed_ones_column_group() {
    // The closed group's 75 is the application's: no columns, and the rotation (50) after it is
    // read, as the readers agree on where the own groups end.
    let one = source();
    let text = one.replace("40\n2.5\n41\n30\n", "40\n2.5\n102\n{APP\n75\n2\n102\n}\n50\n30\n41\n30\n102\n{Y\n");
    assert_ne!(text, one, "the source has the groups patched");
    let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
    assert!((t.rotation - 30f64.to_radians()).abs() < 1e-9, "the rotation after the application's 75: {}", t.rotation);
    assert!(t.columns.is_none(), "columns from the application's 75: {:?}", t.columns);
}

#[test]
fn a_group_never_closed_is_not_closed_by_a_later_groups_end() {
    // The first opening is cut short and a later group is closed: only the later one is skipped,
    // whether it sits among the MTEXT's own groups or in the embedded object (after the 101).
    let one = source();
    let cut = one.replace("40\n2.5\n41\n30\n", "102\n{APP\n40\n2.5\n41\n30\n");
    assert_ne!(cut, one, "the source has the groups patched");
    let closed = "102\n{Y\n3\nLEAK\n102\n}\n";
    for tail in [closed.to_string(), format!("101\nEmbedded Object\n{closed}40\n9\n")] {
        let text = cut.replace("0\nENDSEC\n0\nEOF", &format!("{tail}0\nENDSEC\n0\nEOF"));
        assert_ne!(text, cut, "the record has a tail");
        let t = first_mtext(&cadcraft_io::read_dxf(text.as_bytes()).unwrap());
        assert!(t.contents.starts_with("First line") && !t.contents.contains("LEAK"), "contents: {:?}", t.contents);
        assert!((t.height - 2.5).abs() < 1e-9, "height: {}", t.height);
    }
}

#[test]
fn the_defined_height_does_not_go_to_a_version_older_than_the_files() {
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2004), binary: false };
    let g = mtext_groups(&String::from_utf8(cadcraft_io::write_with(&d, "x.dxf", &opts).unwrap()).unwrap());
    assert!(value(&g, 46).is_none(), "no defined height in the older file: {g:?}");
    assert_eq!(value(&g, 72), Some(DIRECTION as f64), "the direction is written all the same");
}

// The reader passes over a record outside every BLOCK, so the MTEXT of that handle is the block's.
#[test]
fn a_record_outside_every_block_lends_nothing_to_the_blocks_mtext() {
    let one = source();
    let from = one.find("0\nMTEXT").unwrap();
    let to = one.find("0\nENDSEC\n0\nEOF").unwrap();
    let record = &one[from..to];
    // The block's text has no direction of its own and no defined height or extents.
    let plain = record.replace("46\n7.5\n", "").replace("72\n1\n", "").replace("42\n3.25\n43\n1.75\n", "");
    let saved_with = |outside: &str| {
        let blocks = format!("0\nSECTION\n2\nBLOCKS\n{outside}0\nBLOCK\n2\nB1\n70\n0\n10\n0\n20\n0\n30\n0\n{plain}0\nENDBLK\n0\nENDSEC\n0\nEOF\n");
        let header = &one[..one.find("0\nSECTION\n2\nENTITIES").unwrap()];
        let d = cadcraft_io::read_dxf(format!("{header}{blocks}").as_bytes()).unwrap();
        mtext_groups(&save(&d))
    };
    let alone = saved_with("");
    assert!(!alone.is_empty(), "the block's text is written");
    assert_eq!(saved_with(&record.replace("72\n1\n", "72\n3\n")), alone, "the stray record changes nothing");
}
