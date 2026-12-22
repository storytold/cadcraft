//! A tab, line break or caret that falls on the 250-character cut between MTEXT's group 3 chunks
//! and group 1 survives a DWG save: the pair `^J` is never split into `^` and `J`.

use cadcraft_doc::{Common, Drawing, EntityKind, MText, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read, write_with};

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

fn cases() -> Vec<String> {
    let a = "A".repeat(249);
    vec![format!("{a}\nB"), format!("{a}\tB"), format!("{a}^C"), format!("{}\nB", "A".repeat(499))]
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_caret_pair_at_the_chunk_cut_survives_dwg() -> TestResult {
    cadcraft_io::dwg_worker::allow_in_process();
    for contents in cases() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(mtext(&contents)))?;
        for version in [Version::R2000, Version::R2018] {
            let bytes = write_with(&d, "cut.dwg", &SaveOptions { version: Some(version), binary: false })?;
            let back = read(&bytes, "cut.dwg")?;
            let got: Vec<String> = back
                .model
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::MText(t) => Some(t.contents.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(got, std::slice::from_ref(&contents), "{version:?}");
        }
    }
    Ok(())
}

#[test]
fn no_dxf_group_3_chunk_ends_in_a_caret() -> TestResult {
    // CADCraft joins the groups before decoding, but a reader that decodes each group on its own
    // needs every pair whole in one group.
    for contents in cases() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::MText(mtext(&contents)))?;
        let dxf = cadcraft_io::write_dxf(&d);
        let lines: Vec<&str> = dxf.lines().collect();
        let chunks: Vec<&str> = lines.windows(2).filter(|w| w.first().map(|c| c.trim()) == Some("3")).filter_map(|w| w.get(1).copied()).collect();
        assert!(!chunks.is_empty(), "long contents are written in group 3 chunks");
        assert!(chunks.iter().all(|c| !c.ends_with('^')), "a chunk ends in a caret: {contents:?}");
        assert_eq!(read(dxf.as_bytes(), "cut.dxf")?.model.len(), 1);
    }
    Ok(())
}
