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
    assert_eq!(d.foreign.kept_version, None, "an MTEXT's groups need none");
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
