//! A block's insertion units, which a file from before R2007 and the DWG reader hold only in the
//! block record's `ACAD` `DesignCenter Data` xdata (#5533).
use cadcraft_io::read_dxf;

/// A block `PART` whose record holds `group70` and the `DesignCenter Data` list values `values`.
fn source(group70: &str, values: &[i32]) -> String {
    let values: String = values.iter().map(|v| format!("1070\n{v}\n")).collect();
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1018\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n70\n1\n\
         0\nBLOCK_RECORD\n5\n30\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nPART\n{group70}\
         1001\nACAD\n1000\nDesignCenter Data\n1002\n{{\n{values}1002\n}}\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n5\n31\n330\n30\n8\n0\n2\nPART\n70\n0\n10\n0\n20\n0\n30\n0\n\
         0\nLINE\n5\n32\n8\n0\n10\n0\n20\n0\n11\n5\n21\n0\n0\nENDBLK\n5\n33\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n"
    )
}

fn units(d: &cadcraft_doc::Drawing) -> u8 {
    d.blocks.get("PART").expect("block PART").units
}

#[test]
fn design_center_units_are_read_without_group_70() {
    for group70 in ["", "70\n0\n"] {
        let d = read_dxf(source(group70, &[1, 4]).as_bytes()).unwrap();
        assert_eq!(units(&d), 4, "{group70:?}");
    }
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn block_units_survive_dwg_2004_saves() {
    use cadcraft_io::{SaveOptions, Version, read, write_with};
    cadcraft_io::dwg_worker::allow_in_process();
    let options = SaveOptions { version: Some(Version::R2004), binary: false };
    for group70 in ["", "70\n4\n"] {
        let mut d = read_dxf(source(group70, &[1, 4]).as_bytes()).unwrap();
        for pass in 1..=2 {
            let bytes = write_with(&d, "units.dwg", &options).unwrap();
            d = read(&bytes, "units.dwg").unwrap();
            assert_eq!(units(&d), 4, "{group70:?}, save {pass}");
        }
    }
}

#[test]
fn group_70_wins_and_saved_xdata_agrees() {
    let d = read_dxf(source("70\n4\n", &[1, 1]).as_bytes()).unwrap();
    assert_eq!(units(&d), 4);
    let saved = cadcraft_io::write_dxf(&d);
    // The record holds no second, disagreeing value of the units.
    assert!(!saved.contains("DesignCenter Data"), "stale units xdata written back");
    assert_eq!(units(&read_dxf(saved.as_bytes()).unwrap()), 4);
}

#[test]
fn malformed_design_center_units_are_unitless() {
    for values in [&[1][..], &[1, 99], &[1, -1], &[]] {
        let d = read_dxf(source("", values).as_bytes()).unwrap();
        assert_eq!(units(&d), 0, "{values:?}");
    }
}
