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

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn block_units_beside_other_acad_xdata_survive_dwg_2004_saves() {
    use cadcraft_io::{SaveOptions, Version, read, write_with};
    cadcraft_io::dwg_worker::allow_in_process();
    let options = SaveOptions { version: Some(Version::R2004), binary: false };
    for group70 in ["", "70\n4\n"] {
        let text = source(group70, &[1, 4]).replace("1001\nACAD\n", "1001\nACAD\n1000\nkept\n");
        let mut d = read_dxf(text.as_bytes()).unwrap();
        for pass in 1..=2 {
            let bytes = write_with(&d, "units.dwg", &options).unwrap();
            d = read(&bytes, "units.dwg").unwrap();
            assert_eq!(units(&d), 4, "{group70:?}, save {pass}");
        }
    }
}

#[test]
fn group_70_wins_and_saved_xdata_agrees() {
    use cadcraft_io::{SaveOptions, Version, write_with};
    // The record holds other `ACAD` data too, which is kept.
    let text = source("70\n4\n", &[1, 1]).replace("1001\nACAD\n", "1001\nACAD\n1000\nkept\n");
    let d = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(units(&d), 4);
    for version in [Version::R2000, Version::R2004] {
        let options = SaveOptions { version: Some(version), binary: false };
        let saved = String::from_utf8(write_with(&d, "units.dxf", &options).unwrap()).unwrap();
        let lines: Vec<&str> = saved.lines().map(str::trim).collect();
        let record: Vec<(&str, &str)> = lines
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[code, value]| (*code, *value))
            .skip_while(|tag| *tag != ("2", "PART"))
            .take_while(|tag| tag.0 != "0")
            .collect();
        let group70 = record.iter().find(|tag| tag.0 == "70").expect("group 70").1;
        // One `ACAD` run, holding what was kept and one units list that agrees with group 70.
        assert_eq!(record.iter().filter(|tag| **tag == ("1001", "ACAD")).count(), 1, "{version:?}: {record:?}");
        assert!(record.contains(&("1000", "kept")), "{version:?}: {record:?}");
        assert_eq!(record.iter().filter(|tag| **tag == ("1000", "DesignCenter Data")).count(), 1, "{version:?}: {record:?}");
        let list: Vec<&str> = record.iter().skip_while(|tag| tag.1 != "DesignCenter Data").filter(|tag| tag.0 == "1070").map(|tag| tag.1).collect();
        assert_eq!(list.get(1), Some(&group70), "{version:?}: {record:?}");
        assert_eq!(units(&read_dxf(saved.as_bytes()).unwrap()), 4);
    }
}

#[test]
fn layout_block_units_lists_are_kept() {
    use cadcraft_io::{SaveOptions, Version, write_with};
    // Model and paper space records hold a units list too; the writer has no units of its own for
    // them, so the list read is written back.
    let record = |handle: &str, name: &str| {
        format!(
            "0\nBLOCK_RECORD\n5\n{handle}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n{name}\n\
             1001\nACAD\n1000\nDesignCenter Data\n1002\n{{\n1070\n1\n1070\n4\n1002\n}}\n"
        )
    };
    let spaces = record("1F", "*Model_Space") + &record("1B", "*Paper_Space");
    let text = source("", &[1, 4]).replace("0\nBLOCK_RECORD\n5\n30\n", &(spaces + "0\nBLOCK_RECORD\n5\n30\n"));
    let d = read_dxf(text.as_bytes()).unwrap();
    let options = SaveOptions { version: Some(Version::R2004), binary: false };
    let saved = String::from_utf8(write_with(&d, "units.dxf", &options).unwrap()).unwrap();
    let lines: Vec<&str> = saved.lines().map(str::trim).collect();
    let tags: Vec<(&str, &str)> = lines.as_chunks::<2>().0.iter().map(|[code, value]| (*code, *value)).collect();
    for name in ["*Model_Space", "*Paper_Space", "PART"] {
        let record: Vec<(&str, &str)> = tags.iter().copied().skip_while(|tag| *tag != ("2", name)).take_while(|tag| tag.0 != "0").collect();
        let list: Vec<&str> = record.iter().skip_while(|tag| tag.1 != "DesignCenter Data").filter(|tag| tag.0 == "1070").map(|tag| tag.1).collect();
        assert_eq!(list.get(1), Some(&"4"), "{name}: {record:?}");
    }
}

#[test]
fn a_layout_record_with_its_own_name_keeps_its_units_list() {
    use cadcraft_io::{SaveOptions, Version, write_with};
    // Only the LAYOUT's pointer says that `SHEET_BLOCK` is a paper space record.
    let record = "0\nBLOCK_RECORD\n5\n1B\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nSHEET_BLOCK\n\
                  1001\nACAD\n1000\nDesignCenter Data\n1002\n{\n1070\n1\n1070\n5\n1002\n}\n";
    let layout = "0\nSECTION\n2\nOBJECTS\n0\nLAYOUT\n5\n40\n100\nAcDbLayout\n1\nSheet\n71\n1\n330\n1B\n0\nENDSEC\n0\nEOF\n";
    let text = source("", &[1, 4]).replace("0\nBLOCK_RECORD\n5\n30\n", &format!("{record}0\nBLOCK_RECORD\n5\n30\n")).replace("0\nEOF\n", layout);
    let d = read_dxf(text.as_bytes()).unwrap();
    let options = SaveOptions { version: Some(Version::R2004), binary: false };
    let saved = String::from_utf8(write_with(&d, "units.dxf", &options).unwrap()).unwrap();
    // The active layout's record is saved as `*Paper_Space`.
    let lines: Vec<&str> = saved.lines().map(str::trim).collect();
    let tags: Vec<(&str, &str)> = lines.as_chunks::<2>().0.iter().map(|[code, value]| (*code, *value)).collect();
    let record: Vec<(&str, &str)> = tags.iter().copied().skip_while(|tag| *tag != ("2", "*Paper_Space")).take_while(|tag| tag.0 != "0").collect();
    let list: Vec<&str> = record.iter().skip_while(|tag| tag.1 != "DesignCenter Data").filter(|tag| tag.0 == "1070").map(|tag| tag.1).collect();
    assert_eq!(list.get(1), Some(&"5"), "{record:?}");
}

#[test]
fn malformed_design_center_units_are_unitless() {
    for values in [&[1][..], &[1, 99], &[1, -1], &[]] {
        let d = read_dxf(source("", values).as_bytes()).unwrap();
        assert_eq!(units(&d), 0, "{values:?}");
    }
}

#[test]
fn group_70_past_the_units_codes_is_read_like_none() {
    for group70 in ["70\n25\n", "70\n255\n"] {
        // The DesignCenter list stands in, as when there is no group 70.
        let d = read_dxf(source(group70, &[1, 4]).as_bytes()).unwrap();
        assert_eq!(units(&d), 4, "{group70:?}");
        let d = read_dxf(source(group70, &[]).as_bytes()).unwrap();
        assert_eq!(units(&d), 0, "{group70:?}");
    }
    // The last code is still a unit.
    let d = read_dxf(source("70\n24\n", &[1, 4]).as_bytes()).unwrap();
    assert_eq!(units(&d), 24);
}
