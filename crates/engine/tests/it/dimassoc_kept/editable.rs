//! An association the standard writer can reproduce must behave just like
//! the same one saved with explicit pick coordinates.
use super::{Handle, OUTPUTS, TestResult, enable_io, fixture, from_input, without_xdata};
use cadcraft_doc::{AssocSnap, DimAssoc, EntityKind};
use serde_json::{Value, json};

fn linear(blank: u8) -> String {
    let start = if blank & 1 == 0 { 20 } else { 0 };
    let (x, y) = if blank & 2 == 0 { (10, 20) } else { (0, 0) };
    let end = format!("1\nAcDbOsnapPointRef\n72\n1\n331\n52\n73\n0\n91\n0\n40\n1\n10\n{x}\n20\n{y}\n30\n0\n75\n0\n");
    fixture::source()
        .replace("0\nLINE\n5\n50\n", "0\nLINE\n5\n52\n")
        .replace("70\n33\n3\nStandard", "70\n32\n3\nStandard")
        .replace("330\n51\n90\n1", "330\n51\n90\n3")
        .replace("72\n8\n331\n50", "72\n13\n331\n52")
        .replace("40\n0.0\n10\n0\n20\n20", &format!("40\n0.0\n10\n0\n20\n{start}"))
        .replace("75\n0\n0\nENDSEC", &format!("75\n0\n{end}0\nENDSEC"))
}

#[derive(Debug, PartialEq)]
struct Saved {
    warnings: Value,
    links: Vec<(Handle, Vec<DimAssoc>)>,
}

fn save_after(blank: u8, edits: &[(&str, Value)], path: &str) -> TestResult<Saved> {
    let mut s = from_input(&linear(blank))?;
    for (cmd, args) in edits {
        s.execute(cmd, args)?;
    }
    let result = s.execute("document.bytes", &json!({"format":path.trim_start_matches("out.")}))?;
    let back = without_xdata(&s, path)?;
    let links = back
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some((e.handle, dm.assoc.clone())),
            _ => None,
        })
        .collect();
    Ok(Saved { warnings: result["warnings"].clone(), links })
}

#[test]
fn editable_blank_ends_match_stored_ends_through_edits() -> TestResult {
    enable_io();
    let erase = ("erase", json!({"handles":["52"]}));
    let mut differences = Vec::new();
    for (name, edits) in [
        ("untouched", vec![]),
        ("move source", vec![("move", json!({"handles":["52"],"delta":[5,3]}))]),
        ("move dimension", vec![("move", json!({"handles":["51"],"delta":[5,3]}))]),
        ("copy dimension", vec![("copy", json!({"handles":["51"],"delta":[5,3]}))]),
        ("copy both", vec![("copy", json!({"handles":["51","52"],"delta":[5,3]}))]),
        ("erase", vec![erase.clone()]),
        ("undo erase", vec![erase.clone(), ("undo", json!({}))]),
        ("break", vec![("break", json!({"handle":"52","p1":[3,20],"p2":[7,20]}))]),
        ("grip", vec![("grip.move", json!({"handle":"51","index":0,"to":[-3,20]}))]),
        ("move then erase", vec![("move", json!({"handles":["51","52"],"delta":[5,3]})), erase]),
    ] {
        for path in OUTPUTS {
            let stored = save_after(0, &edits, path)?;
            assert!(!stored.warnings.to_string().contains("DIMASSOC"), "{name} {path} {stored:?}");
            if matches!(name, "untouched" | "move dimension") {
                let link = |point: &str, snap| DimAssoc { point: point.to_owned(), handle: Handle(0x52), snap };
                assert_eq!(stored.links, [(Handle(0x51), vec![link("p13", AssocSnap::Start), link("p14", AssocSnap::End)])]);
            }
            for blank in 1..=3 {
                let actual = save_after(blank, &edits, path)?;
                if actual != stored {
                    differences.push(format!("{name} {path} blank {blank}: {actual:?} vs {stored:?}"));
                }
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    Ok(())
}

// p14 is a retained perpendicular with a last point. The two-line case
// also retains p16, so p15 must be inserted between two kept picks.
fn angular(three: bool, paper: bool) -> String {
    let (kind, subclass, flags) = if three { (37, "AcDb3PointAngularDimension", 2) } else { (34, "AcDb2LineAngularDimension", 10) };
    let xdata = "1001\nCADCRAFT\n1000\nASSOC\n1002\n{\n1002\n{\n1000\np13\n1005\n52\n1070\n1\n1002\n}\n1002\n{\n1000\np15\n1005\n52\n1070\n0\n1002\n}\n1002\n}\n";
    let last = "1\nAcDbOsnapPointRef\n72\n1\n331\n52\n73\n0\n91\n0\n40\n1\n10\n10\n20\n20\n30\n0\n75\n0\n";
    let fourth = if three { "" } else { "1\nAcDbOsnapPointRef\n72\n10\n331\n50\n73\n0\n91\n0\n40\n1\n10\n0\n20\n30\n30\n0\n75\n0\n" };
    let src = fixture::mixed()
        .replace("70\n33\n3\nStandard\n100\nAcDbAlignedDimension\n13\n0\n23\n20\n33\n0\n14\n10\n24\n20\n34\n0\n0\nENDSEC",
            &format!("70\n{kind}\n3\nStandard\n100\n{subclass}\n13\n10\n23\n20\n33\n0\n14\n0\n24\n20\n34\n0\n15\n0\n25\n20\n35\n0\n16\n0\n26\n30\n36\n0\n{xdata}0\nENDSEC"))
        .replace("330\n51\n90\n3", &format!("330\n51\n90\n{flags}"))
        .replace(&format!("{last}{last}"), &format!("1\nAcDbOsnapPointRef\n72\n1\n40\n1\n10\n10\n20\n20\n30\n0\n75\n0\n{fourth}"));
    if paper { src.replace("330\n1F\n100\nAcDbEntity", "100\nAcDbEntity\n67\n1") } else { src }
}

#[test]
fn angular_vacancies_keep_slot_order_continuations_and_reactors() -> TestResult {
    enable_io();
    for three in [false, true] {
        for paper in [false, true] {
            let s = from_input(&angular(three, paper))?;
            let owner = Handle(0x51);
            let dm = super::dimension(s.doc()?, owner)?;
            assert_eq!(dm.kind, if three { cadcraft_doc::DimKind::Angular3P } else { cadcraft_doc::DimKind::Angular });
            assert_eq!(dm.assoc.len(), 2);
            for path in OUTPUTS {
                let back = without_xdata(&s, path)?;
                assert_eq!(super::dimension(&back, owner)?.assoc, dm.assoc, "{three} {paper} {path}");
                let bytes = cadcraft_io::write(s.doc()?, path)?;
                let dxf = if craft_dwg::is_dwg(&bytes) { craft_dwg::decode(&bytes, craft_dwg::Limits::DEFAULT)?.0 } else { bytes };
                let body = super::record_for(&dxf, "51")?;
                assert_eq!(body[0], (90, if three { "7" } else { "15" }.into()));
                let picks: Vec<_> = body.iter().filter(|(c, _)| matches!(c, 72 | 331 | 75)).map(|(_, v)| v.as_str()).collect();
                let mut expected = vec!["1", "52", "0", "8", "50", "1", "1", "0", "13", "52", "0"];
                if !three {
                    expected.extend(["10", "50", "0"]);
                }
                assert_eq!(picks, expected, "{three} {paper} {path}");
                let tags = craft_dxf::parse(&dxf)?;
                let records = craft_dxf::records(&tags);
                let assoc =
                    records.iter().find(|(k, r)| k == "DIMASSOC" && r.iter().any(|t| t.code == 330 && t.str() == "51")).ok_or("association")?;
                let id = assoc.1.iter().find(|t| t.code == 5).ok_or("association ID")?.str();
                for h in ["50", "52"] {
                    let line = records.iter().find(|(k, r)| k == "LINE" && r.iter().any(|t| t.code == 5 && t.str() == h)).ok_or("line")?;
                    assert_eq!(line.1.iter().filter(|t| t.code == 330 && t.str() == id).count(), 1, "{path} {h}");
                }
            }
        }
    }
    Ok(())
}
