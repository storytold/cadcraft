//! `convert` to DXF says what the file leaves out, as SAVEAS does: a region whose geometry is only
//! SAT text has no place in a DXF of 2013 or later (#4933).

use std::process::Command;

#[test]
fn convert_to_dxf_says_what_the_file_leaves_out() {
    let dir = std::env::temp_dir().join(format!("cc-cli-dxf-lost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (version, says) in [("AC1032", true), ("AC1024", false)] {
        let source = dir.join("region.dxf");
        let header = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\n{version}\n0\nENDSEC\n");
        let entities =
            "0\nSECTION\n2\nENTITIES\n0\nREGION\n5\n1F0\n100\nAcDbEntity\n8\n0\n100\nAcDbModelerGeometry\n70\n1\n1\n400 1 1 0\n0\nENDSEC\n0\nEOF\n";
        std::fs::write(&source, header + entities).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).arg("convert").arg(&source).arg(dir.join("copy.dxf")).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        assert_eq!(err.lines().any(|l| l.contains("Not saved in the DXF file") && l.contains("1 REGION")), says, "{version}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
