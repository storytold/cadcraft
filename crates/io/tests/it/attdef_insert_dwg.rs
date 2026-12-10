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

/// The tag of an ATTDEF with no default value is what is drawn. After the tag changes, the stored
/// point no longer starts its baseline: a write computes it for the new tag, though the text
/// itself (its empty value) is as it was read.
#[test]
fn centred_attdef_with_an_empty_value_follows_a_new_tag() {
    let width = |tag: &str| cadcraft_fonts::line_width(tag, 2.5, 1.0);
    let (old, new) = ("LONGTAG", "A_MUCH_LONGER_TAG_THAN_BEFORE");
    let start = 100.0 - width(old) / 2.0 - 1.0;
    let x = x_after_a_new_tag(start, old, new);
    // The longer tag starts further left of the alignment point: by about half the added width.
    assert!(start - x > (width(new) - width(old)) / 4.0, "insertion point {x} for the new tag, {start} for the old");
}

/// One more letter moves the start by less than a stored point may be off its computed place, so
/// the distance alone would keep the old point. The tag as read is kept with the file's other
/// read-time text, and the write sees that it changed.
#[test]
fn centred_attdef_with_an_empty_value_follows_a_tag_one_letter_longer() {
    let width = |tag: &str| cadcraft_fonts::line_width(tag, 2.5, 1.0);
    let (old, new) = ("LONGTAG", "LONGTAGS");
    let start = 100.0 - width(old) / 2.0;
    let x = x_after_a_new_tag(start, old, new);
    assert!(start - x > (width(new) - width(old)) / 4.0, "insertion point {x} for the new tag, {start} for the old");
}

/// An untouched definition keeps its stored point however far that is from where this program
/// would start the tag, as other untouched text does.
#[test]
fn centred_attdef_far_from_its_tags_start_is_kept_while_untouched() {
    assert_kept(60.0);
}

/// A definition stored at its alignment point (group 10 equal to group 11) is where its empty
/// text would start, so no distance tells it apart. A new tag is still a change: the write gives
/// the tag its start, left of the point it is centred on.
#[test]
fn centred_attdef_stored_at_its_alignment_point_follows_a_new_tag() {
    let x = x_after_a_new_tag(100.0, "LONGTAG", "LONGTAGS");
    assert!(100.0 - x > cadcraft_fonts::line_width("LONGTAGS", 2.5, 1.0) / 4.0, "insertion point {x} for a tag centred on x = 100");
}

/// Stored at its alignment point, a definition is no further from it at another height or angle,
/// so its distance in heights hides the edit (review of #3796). A new height or rotation is still
/// a change: the tag gets its start, away from the point it is centred on. Untouched, the
/// definition stays where it was stored.
#[test]
fn centred_attdef_stored_at_its_alignment_point_follows_a_new_height_or_rotation() {
    let width = |height: f64| cadcraft_fonts::line_width("LONGTAG", height, 1.0);
    let untouched = start_to_alignment_after(|_| {});
    assert!(untouched < 1e-6, "untouched, the stored point is kept: {untouched} from the alignment point");
    let taller = start_to_alignment_after(|t| t.height *= 2.0);
    assert!(taller > width(5.0) / 4.0, "a taller tag starts {taller} from the point it is centred on");
    let turned = start_to_alignment_after(|t| t.rotation += std::f64::consts::FRAC_PI_2);
    assert!(turned > width(2.5) / 4.0, "a turned tag starts {turned} from the point it is centred on");
}

/// A centred ATTDEF with an empty default value and the tag "LONGTAG", stored at its alignment
/// point, is read, has `edit` applied to its text and is written: how far its insertion point is
/// from its alignment point when read back.
fn start_to_alignment_after(edit: impl FnOnce(&mut cadcraft_doc::Text)) -> f64 {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nATTDEF\n8\n0\n10\n100.0\n20\n5.0\n40\n2.5\n1\n\n7\nSTANDARD\n72\n1\n11\n100.0\n21\n5.0\n3\nprompt\n2\nLONGTAG\n70\n8\n0\nENDSEC\n0\nEOF\n";
    let mut d = read(dxf.as_bytes(), "t.dxf").unwrap();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).expect("an ATTDEF").handle;
    d.modify_entity(h, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            edit(&mut a.text)
        }
    })
    .unwrap();
    let back = read(&cadcraft_io::write(&d, "t.dxf").unwrap(), "t.dxf").unwrap();
    back.model
        .iter()
        .find_map(|e| if let EntityKind::AttDef(a) = &e.kind { a.text.align_pt.map(|p| p.xy().dist(a.text.insert.xy())) } else { None })
        .expect("an ATTDEF with an alignment point")
}

/// A centred ATTDEF with an empty default value, the tag `old` and group 10 at `start` (group 11
/// at x = 100) is read, given the tag `new` and written: its insertion x when read back.
fn x_after_a_new_tag(start: f64, old: &str, new: &str) -> f64 {
    let dxf = format!(
        "0\nSECTION\n2\nENTITIES\n0\nATTDEF\n8\n0\n10\n{start}\n20\n5.0\n40\n2.5\n1\n\n7\nSTANDARD\n72\n1\n11\n100.0\n21\n5.0\n3\nprompt\n2\n{old}\n70\n8\n0\nENDSEC\n0\nEOF\n"
    );
    let mut d = read(dxf.as_bytes(), "t.dxf").unwrap();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).expect("an ATTDEF").handle;
    d.modify_entity(h, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.tag = new.into()
        }
    })
    .unwrap();
    attdef_x(&read(&cadcraft_io::write(&d, "t.dxf").unwrap(), "t.dxf").unwrap())
}
