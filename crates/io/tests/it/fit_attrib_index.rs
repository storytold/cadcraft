//! A Fit attribute is measured again when its string is edited to a sibling's text (#3927).
//! The two can share a height, span, style and width factor. The sibling's read-time record is
//! not this attribute's.

use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_io::{read_dxf, write_dxf};

/// (height, width factor) of the attribute tagged `tag` in a written DXF.
fn written_fit(drawing: &Drawing, tag: &str) -> (f64, f64) {
    let lines: Vec<_> = write_dxf(drawing).lines().map(str::trim).map(str::to_string).collect();
    let mut records = Vec::new();
    let mut attrib = false;
    for pair in lines.chunks(2) {
        let (code, value) = (&pair[0], &pair[1]);
        if code == "0" {
            attrib = value == "ATTRIB" || value == "ATTDEF";
            if attrib {
                records.push(Vec::new());
            }
        } else if attrib && let Some(record) = records.last_mut() {
            record.push((code.clone(), value.clone()));
        }
    }
    let record = records.iter().find(|record| record.iter().any(|(code, value)| code == "2" && value == tag)).expect("attribute");
    let number =
        |code: &str, default: f64| record.iter().find(|(group, _)| group == code).map(|(_, value)| value.parse::<f64>().unwrap()).unwrap_or(default);
    (number("40", 0.0), number("41", 1.0))
}

/// Two Fit attributes with the same height, span, style and width factor. Editing the first
/// string to the second's text must remeasure: the sibling's snapshot is not this attribute.
#[test]
fn editing_a_fit_string_to_a_siblings_text_remeasures() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nINSERT\n5\n10\n8\n0\n66\n1\n2\nBL\n10\n0\n20\n0\n30\n0\n\
         0\nATTRIB\n5\n11\n8\n0\n10\n100\n20\n15\n30\n0\n40\n2.5\n1\nFITTED\n41\n0.6\n72\n5\n11\n130\n21\n15\n31\n0\n2\nOLD\n70\n0\n\
         0\nATTRIB\n5\n12\n8\n0\n10\n100\n20\n25\n30\n0\n40\n2.5\n1\nOTHER\n41\n0.6\n72\n5\n11\n130\n21\n25\n31\n0\n2\nNEW\n70\n0\n\
         0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let mut drawing = read_dxf(dxf.as_bytes()).unwrap();
    let handle = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    drawing
        .modify_entity(handle, |entity| {
            let EntityKind::Insert(insert) = &mut entity.kind else { panic!("insert") };
            insert.attribs[0].text.value = "OTHER".into();
        })
        .unwrap();
    let (_, changed) = written_fit(&drawing, "OLD");
    assert!((changed - 0.6).abs() > 0.05, "editing OLD to the sibling's text kept width factor {changed}");
    let (_, sibling) = written_fit(&drawing, "NEW");
    assert!((sibling - 0.6).abs() < 1e-9, "the untouched sibling width factor became {sibling}");
}

/// `CHANGE` can rename a definition from `OLD` to `old` without editing its text. Those tags are
/// the same attribute, so a Fit definition keeps the width factor it was read with.
#[test]
fn a_case_only_tag_edit_keeps_the_fit_width_factor() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nATTDEF\n5\n11\n8\n0\n10\n100\n20\n15\n30\n0\n40\n2.5\n1\nFITTED\n41\n0.6\n3\nPrompt\n2\nOLD\n70\n0\n72\n5\n11\n130\n21\n15\n31\n0\n\
         0\nENDSEC\n0\nEOF\n";
    let mut drawing = read_dxf(dxf.as_bytes()).unwrap();
    let handle = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    drawing
        .modify_entity(handle, |entity| {
            let EntityKind::AttDef(def) = &mut entity.kind else { panic!("attdef") };
            def.tag = "old".into();
        })
        .unwrap();
    let (_, width) = written_fit(&drawing, "old");
    assert!((width - 0.6).abs() < 1e-9, "a case-only tag edit remeasured the width factor to {width}");
}
