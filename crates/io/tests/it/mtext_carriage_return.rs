//! A carriage return in MTEXT contents is `^M` in a DXF file, as AutoCAD writes the CR of a CR LF
//! line break, and reads back as a CR (#4179). Single-line strings keep `^M` as two characters.

use cadcraft_doc::{Common, Drawing, EntityKind, MText, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{read_dxf, write_dxf};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn mtext(contents: &str) -> MText {
    MText {
        insert: Vec3::ZERO,
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

fn contents(d: &Drawing) -> Vec<String> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::MText(t) => Some(t.contents.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_carriage_return_is_written_as_caret_m() -> TestResult {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("A\r\nB")))?;
    let dxf = write_dxf(&d);
    assert!(dxf.contains("  1\r\nA^M^JB\r\n"), "CR LF is written as ^M^J");
    assert_eq!(contents(&read_dxf(dxf.as_bytes())?), ["A\r\nB"]);
    Ok(())
}

#[test]
fn caret_m_in_a_file_reads_as_a_carriage_return() -> TestResult {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("PLACEHOLDER")))?;
    let dxf = write_dxf(&d).replace("PLACEHOLDER", "LINE A^M^JLINE B");
    let read = read_dxf(dxf.as_bytes())?;
    assert_eq!(contents(&read), ["LINE A\r\nLINE B"]);
    // Saved again, it keeps its CR instead of turning into a literal "^ M".
    let again = write_dxf(&read);
    assert!(again.contains("LINE A^M^JLINE B"), "the CR is written back as ^M, not as a literal `^ M`");
    Ok(())
}

#[test]
fn a_lone_carriage_return_round_trips_through_dxf() -> TestResult {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("A\rB")))?;
    let dxf = write_dxf(&d);
    assert!(dxf.contains("  1\r\nA^MB\r\n"));
    assert_eq!(contents(&read_dxf(dxf.as_bytes())?), ["A\rB"]);
    Ok(())
}
