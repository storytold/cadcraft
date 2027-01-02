//! Records the DXF reader can't place are counted by the section they came from (#865), so a
//! damaged file no longer loses part of the drawing silently. End markers in the wrong place
//! (ENDSEC, ENDBLK, SEQEND) carry nothing and are not counted.

use std::collections::BTreeMap;

use cadcraft_doc::*;

/// ASCII DXF from one `code value` group per line.
fn dxf(groups: &str) -> Vec<u8> {
    let mut out = String::new();
    for g in groups.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (code, value) = g.split_once(' ').unwrap_or((g, ""));
        out.push_str(&format!("{code}\n{value}\n"));
    }
    out.into_bytes()
}

const DAMAGED: &str = "
    0 SECTION
    2 HEADER
    9 $ACADVER
    1 AC1015
    0 ENDSEC
    0 LINE
    8 0
    10 9
    20 9
    11 8
    21 8
    0 ENDSEC
    0 SECTION
    2 BLOCKS
    0 CIRCLE
    8 0
    10 0
    20 0
    40 1
    0 BLOCK
    8 0
    2 B
    70 0
    10 0
    20 0
    0 VERTEX
    8 0
    10 1
    20 1
    0 LINE
    8 0
    10 0
    20 0
    11 1
    21 1
    0 ENDBLK
    8 0
    0 ENDBLK
    0 ENDSEC
    0 SECTION
    2 ENTITIES
    0 LINE
    8 0
    10 0
    20 0
    11 5
    21 5
    0 VERTEX
    8 0
    10 1
    20 1
    0 ATTRIB
    8 0
    2 TAG
    1 V
    10 0
    20 0
    40 1
    0 SEQEND
    0 HATCH
    8 0
    2 SOLID
    70 1
    0 POLYLINE
    8 0
    66 1
    70 64
    0 SEQEND
    0 ENDSEC
    0 EOF
";

#[test]
fn records_the_reader_cannot_place_are_counted_by_section() {
    let d = cadcraft_io::read_dxf(&dxf(DAMAGED)).unwrap();
    // ENTITIES: a VERTEX and an ATTRIB with no POLYLINE/INSERT before them, a HATCH without
    // boundary data, a polyface mesh without faces. BLOCKS: a CIRCLE before any BLOCK, a VERTEX
    // inside one. Outside sections: the LINE between HEADER and BLOCKS.
    let expected = BTreeMap::from([("(no section)".to_string(), 1), ("BLOCKS".to_string(), 2), ("ENTITIES".to_string(), 4)]);
    assert_eq!(d.skipped_records, expected);
    // What could be placed still is.
    assert_eq!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), 1);
    assert_eq!(d.blocks.get("B").map(|b| b.entities.len()), Some(1));
}

#[test]
fn a_file_cadcraft_wrote_skips_nothing() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Default::default(), b: cadcraft_geom::Vec3::new(1.0, 1.0, 0.0) })).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!(back.skipped_records.is_empty(), "{:?}", back.skipped_records);
    assert!(back.read_notes.is_empty(), "{:?}", back.read_notes);
}

#[test]
fn a_cut_between_complete_pairs_keeps_the_lines_before_it_and_warns_once() {
    let first = "0 SECTION\n2 ENTITIES\n0 LINE\n10 1\n20 2\n11 3\n21 4\n";
    let both = format!("{first}0 LINE\n10 5\n20 6\n11 7\n21 8\n0 ENDSEC\n0 EOF\n");
    for (groups, lines) in [(both.as_str(), 2), (first, 1)] {
        let ascii = dxf(groups);
        let binary = craft_dxf::write_binary(&craft_dxf::parse(&ascii).unwrap(), true).unwrap();
        for bytes in [ascii, binary] {
            let d = cadcraft_io::read_dxf(&bytes).unwrap();
            assert_eq!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), lines);
            assert!(d.skipped_records.is_empty());
            if lines == 2 {
                assert!(d.read_notes.is_empty(), "{:?}", d.read_notes);
            } else {
                assert!(matches!(d.read_notes.as_slice(), [note] if note.contains("EOF")), "{:?}", d.read_notes);
            }
        }
    }
}

#[test]
fn a_missing_section_end_or_file_end_is_reported_even_when_the_other_is_present() {
    for (tail, missing) in [
        ("0\nENDSEC\n999\nEOF\n", "EOF"),
        ("0\nEOF\n", "ENDSEC"),
        ("0\nSECTION\n2\nOBJECTS\n0\nENDSEC\n0\nEOF\n", "ENDSEC"),
        ("0\nENDSEC  \n0\nEOF  \n", ""),
    ] {
        let d = cadcraft_io::read_dxf(format!("0\nSECTION\n2\nENTITIES\n{tail}").as_bytes()).unwrap();
        if missing.is_empty() {
            assert!(d.read_notes.is_empty(), "{:?}", d.read_notes);
        } else {
            assert!(matches!(d.read_notes.as_slice(), [note] if note.contains(missing)), "{tail:?}: {:?}", d.read_notes);
        }
    }
}

#[test]
fn unreadable_coordinates_keep_the_line_and_raise_one_note() {
    let groups = "0 SECTION\n2 ENTITIES\n0 LINE\n10 9,5\n20 bad\n11 3\n21 4\n0 ENDSEC\n0 EOF";
    let d = cadcraft_io::read_dxf(&dxf(groups)).unwrap();
    let EntityKind::Line(line) = &d.model.iter().next().unwrap().kind else { panic!("missing line") };
    assert_eq!(
        d.read_notes,
        ["The DXF file had 2 unreadable numbers, starting at group 10 (tag 4). Some values may have been read as zero."],
        "{line:?}"
    );
    assert!(d.skipped_records.is_empty());
}
