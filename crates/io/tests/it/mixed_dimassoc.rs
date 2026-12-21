//! Synthetic geometry from the 2024 DXF Reference (DIMENSION, DICTIONARY, DIMASSOC).
//! https://help.autodesk.com/cloudhelp/2024/ENU/AutoCAD-DXF/files/GUID-C0B96256-A911-4B4D-85E6-EB4AF2C91E27.htm
#![cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]

type TestResult = Result<(), Box<dyn std::error::Error>>;

// Both cases measure from (11,24) to (63,24). The perpendicular foot on B2
// coincides with its midpoint, so a changed snap would leave the same length.
fn source(perpendicular: bool) -> String {
    let start = "1\nAcDbOsnapPointRef\n72\n13\n331\nB1\n73\n0\n91\n0\n40\n0\n10\n11\n20\n24\n30\n0\n75\n0\n";
    let (snap, more, last) = if perpendicular { (8, 1, start) } else { (2, 0, "") };
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nDIMASSOC\n2\nAcDbDimAssoc\n3\nObjectDBX Classes\n90\n0\n280\n0\n281\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n70\n1\n\
         0\nBLOCK_RECORD\n5\n1F\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n\
         0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nLINE\n5\nB1\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n11\n20\n24\n30\n0\n11\n11\n21\n38\n31\n0\n\
         0\nLINE\n5\nB2\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n63\n20\n6\n30\n0\n11\n63\n21\n42\n31\n0\n\
         0\nDIMENSION\n5\nB3\n102\n{{ACAD_REACTORS\n330\nB5\n102\n}}\n102\n{{ACAD_XDICTIONARY\n360\nB4\n102\n}}\n330\n1F\n\
         100\nAcDbEntity\n8\n0\n100\nAcDbDimension\n10\n63\n20\n50\n30\n0\n11\n37\n21\n50\n31\n0\n70\n32\n3\nStandard\n\
         100\nAcDbAlignedDimension\n13\n11\n23\n24\n33\n0\n14\n63\n24\n24\n34\n0\n50\n0\n100\nAcDbRotatedDimension\n\
         0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n\
         0\nDICTIONARY\n5\nB4\n330\nB3\n100\nAcDbDictionary\n280\n1\n281\n1\n3\nACAD_DIMASSOC\n360\nB5\n\
         0\nDIMASSOC\n5\nB5\n102\n{{ACAD_REACTORS\n330\nB4\n102\n}}\n330\nB4\n100\nAcDbDimAssoc\n330\nB3\n90\n3\n70\n0\n71\n0\n\
         {start}1\nAcDbOsnapPointRef\n72\n{snap}\n331\nB2\n73\n0\n91\n0\n40\n0.5\n10\n63\n20\n24\n30\n0\n75\n{more}\n{last}\
         0\nENDSEC\n0\nEOF\n"
    )
}

// Synthetic paths use repeated 331s, outermost insert first. The DXF table
// does not prescribe the order. This test checks that the writer preserves it.
#[derive(Clone, Copy)]
enum Links {
    Both,
    Reversed,
    SecondOnly,
}

fn point_ref(path: &[u64], x: i32) -> String {
    let ids: String = path.iter().map(|id| format!("331\n{id:X}\n")).collect();
    format!("1\nAcDbOsnapPointRef\n72\n1\n{ids}73\n0\n91\n0\n40\n1\n10\n{x}\n20\n17\n30\n0\n75\n0\n")
}

// The right line ends at (79,17) in world coordinates in every case.
// Each extra INSERT takes part of its x coordinate as a translation.
fn endpoints(links: Links) -> String {
    let right = |owner: &str, x: i32| {
        format!("0\nLINE\n5\nA2\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n4\n30\n0\n11\n{x}\n21\n17\n31\n0\n")
    };
    let insert = |id: &str, owner: &str, name: &str, x: i32| {
        format!("0\nINSERT\n5\n{id}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\n{name}\n10\n{x}\n20\n0\n30\n0\n")
    };
    let mut records = String::new();
    let mut blocks = String::new();
    let mut block = |id: u8, name: &str, content: String| {
        records.push_str(&format!("0\nBLOCK_RECORD\n5\n{id:X}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n{name}\n"));
        blocks.push_str(&format!(
            "0\nBLOCK\n5\n{:X}\n330\n{id:X}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n3\n{name}\n1\n\n\
             {content}0\nENDBLK\n5\n{:X}\n330\n{id:X}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n",
            id + 1,
            id + 2
        ));
    };
    let direct = matches!(links, Links::SecondOnly);
    let (model, count, path): (_, _, &[u64]) = if direct {
        (right("1F", 79), 1, &[0xA2])
    } else {
        block(0x20, "LEAF", right("20", 9));
        block(0x30, "PAIR", insert("A3", "30", "LEAF", 23));
        (insert("A4", "1F", "PAIR", 47), 3, &[0xA4, 0xA3, 0xA2])
    };
    let reverse = matches!(links, Links::Reversed);
    let left: &[u64] = &[0xA1];
    let (a, b) = if reverse { (path, left) } else { (left, path) };
    let (x, y) = if reverse { (79, 13) } else { (13, 79) };
    let (flags, first) = match links {
        Links::SecondOnly => (2, String::new()),
        _ => (3, point_ref(a, x)),
    };
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nDIMASSOC\n2\nAcDbDimAssoc\n3\nObjectDBX Classes\n90\n0\n280\n0\n281\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n70\n{}\n\
         0\nBLOCK_RECORD\n5\n1F\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n\
         {records}0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n{blocks}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nLINE\n5\nA1\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n13\n20\n2\n30\n0\n11\n13\n21\n17\n31\n0\n\
         {model}0\nDIMENSION\n5\nB3\n102\n{{ACAD_REACTORS\n330\nB5\n102\n}}\n102\n{{ACAD_XDICTIONARY\n360\nB4\n102\n}}\n330\n1F\n\
         100\nAcDbEntity\n8\n0\n100\nAcDbDimension\n10\n{y}\n20\n36\n30\n0\n11\n46\n21\n36\n31\n0\n70\n32\n3\nStandard\n\
         100\nAcDbAlignedDimension\n13\n{x}\n23\n17\n33\n0\n14\n{y}\n24\n17\n34\n0\n50\n0\n100\nAcDbRotatedDimension\n\
         0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n\
         0\nDICTIONARY\n5\nB4\n330\nB3\n100\nAcDbDictionary\n280\n1\n281\n1\n3\nACAD_DIMASSOC\n360\nB5\n\
         0\nDIMASSOC\n5\nB5\n102\n{{ACAD_REACTORS\n330\nB4\n102\n}}\n330\nB4\n100\nAcDbDimAssoc\n330\nB3\n90\n{flags}\n70\n0\n71\n0\n\
         {first}{}0\nENDSEC\n0\nEOF\n",
        count,
        point_ref(b, y)
    )
}

#[test]
fn nested_picks_in_either_order_and_a_single_second_pick_survive() -> TestResult {
    cadcraft_io::dwg_worker::allow_in_process();
    for links in [Links::Both, Links::Reversed, Links::SecondOnly] {
        let input = endpoints(links);
        round_trip("paths.dxf", &input)?;
        round_trip("paths.dwg", &input)?;
    }
    Ok(())
}

// Compare the original slot flags, snap kinds, ordered handles and last-point flags.
// DWG is inspected through the same bridge CADCraft uses, not an independent reader.
fn links(bytes: &[u8]) -> Result<Vec<(i32, String)>, Box<dyn std::error::Error>> {
    let tags = craft_dxf::parse(bytes)?;
    let records = craft_dxf::records(&tags);
    let mut refs = records.iter().filter(|(k, _)| k == "DIMASSOC");
    let (_, assoc) = refs.next().ok_or("missing association")?;
    assert!(refs.next().is_none());
    let body = assoc.iter().skip_while(|t| t.str() != "AcDbDimAssoc");
    Ok(body.filter(|t| matches!(t.code, 330..=332 | 72 | 75 | 90)).map(|t| (t.code, t.str())).collect())
}

fn round_trip(name: &str, input: &str) -> TestResult {
    let original = links(input.as_bytes())?;
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    for pass in 1..=2 {
        if pass == 2 {
            d.header.set_str("LASTSAVEDBY", "test");
        }
        let bytes = cadcraft_io::write(&d, name)?;
        d = cadcraft_io::read(&bytes, name)?;
        let dxf = if craft_dwg::is_dwg(&bytes) { craft_dwg::decode(&bytes, craft_dwg::Limits::DEFAULT)?.0 } else { bytes };
        assert_eq!(links(&dxf)?, original, "{name} save {pass}");
    }
    Ok(())
}

#[test]
fn dependent_pick_and_its_midpoint_control_keep_their_slots() -> TestResult {
    cadcraft_io::dwg_worker::allow_in_process();
    for perpendicular in [false, true] {
        let input = source(perpendicular);
        round_trip("mixed.dxf", &input)?;
        round_trip("mixed.dwg", &input)?;
    }
    Ok(())
}
