//! Synthetic version of the source-free last point described in acadrust's
//! tests/fixtures/associative/README.md (dimassoc-perpendicular.dwg).
use super::{Handle, OUTPUTS, Session, TestResult, check_notice, dimassoc_warning, dimension, fixture, from_input, record_for, round_trip};
use serde_json::json;

fn input(second: bool, editable: bool, blank: bool) -> String {
    let mixed = fixture::mixed();
    let (prefix, _) = mixed.rsplit_once("AcDbDimAssoc\n330\n51\n").unwrap();
    let prefix = if second { prefix.replace("13\n0\n23\n20\n33\n0\n14\n10", "13\n10\n23\n20\n33\n0\n14\n0") } else { prefix.to_owned() };
    let flags = if editable {
        3
    } else if second {
        2
    } else {
        1
    };
    let end = if editable { "1\nAcDbOsnapPointRef\n72\n1\n331\n52\n73\n0\n91\n0\n40\n1\n10\n10\n20\n20\n30\n0\n75\n0\n" } else { "" };
    let at = if blank { "0\n20\n0\n30\n2e50" } else { "7\n20\n20\n30\n3" };
    let perp = format!(
        "1\nAcDbOsnapPointRef\n72\n8\n331\n50\n73\n2\n91\n4\n40\n0.5\n10\n0\n20\n20\n30\n0\n75\n1\n\
         1\nAcDbOsnapPointRef\n72\n1\n40\n1\n10\n{at}\n75\n0\n"
    );
    let (a, b) = if second { (end, perp.as_str()) } else { (perp.as_str(), end) };
    format!("{prefix}AcDbDimAssoc\n330\n51\n90\n{flags}\n70\n0\n71\n0\n{a}{b}0\nENDSEC\n0\nEOF\n")
}

fn cases() -> impl Iterator<Item = (bool, bool, bool)> {
    (0..8).map(|bits| (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0))
}

// Read the actual standard record before the application can infer links from xdata.
fn check(s: &Session, path: &str, owner: &str, expected: &str) -> TestResult {
    cadcraft_io::dwg_worker::allow_in_process();
    let bytes = cadcraft_io::write(s.doc()?, path)?;
    let decoded = if path.ends_with(".dwg") { craft_dwg::decode(&bytes, craft_dwg::Limits::DEFAULT)?.0 } else { bytes };
    let got = record_for(&decoded, owner)?;
    let want = record_for(expected.as_bytes(), "51")?;
    assert_eq!(got.len(), want.len(), "{path} {got:?}");
    for ((code, value), (c, v)) in got.iter().zip(&want) {
        assert_eq!(code, c, "{path} {got:?}");
        if matches!(code, 10 | 20 | 30 | 40) {
            assert!((value.parse::<f64>()? - v.parse::<f64>()?).abs() < 1e-8, "{path} {got:?} {want:?}");
        } else {
            assert_eq!(value, v, "{path} {got:?}");
        }
    }
    Ok(())
}

// A zero stored foot can stand for either origin slot. The free case
// includes flags 2 and Z = 2e50 as in the public perpendicular example.
fn zero_feet() -> impl Iterator<Item = String> {
    cases().map(|(second, linked, nearest)| {
        let mut src = input(second, linked, true).replace("40\n0.5\n10\n0\n20\n20", "40\n0.5\n10\n0\n20\n0");
        if nearest {
            src = src.replace("72\n8\n331\n50", "72\n10\n331\n50");
        }
        if linked {
            src = src
                .replace("72\n1\n40\n1", "72\n1\n331\n52\n73\n0\n91\n0\n40\n1")
                .replace("30\n2e50\n75", "30\n0\n75")
                .replace("40\n1\n10\n10\n20\n20", "40\n1\n10\n0\n20\n0");
        }
        src
    })
}

#[test]
fn blank_feet_use_the_origin_after_two_saves_and_source_edits() -> TestResult {
    for src in zero_feet() {
        for path in OUTPUTS {
            let mut s = from_input(&src)?;
            for _ in 0..2 {
                assert_eq!(dimassoc_warning(s.doc()?, path), None);
                check(&s, path, "51", &src)?;
                s.open_drawing(round_trip(&s, path)?, "foot", None);
            }
            s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
            check_notice(&s, false)?;
            check(&s, path, "51", &src)?;
            s.execute("move", &json!({"handles":["50"],"delta":[5,0]}))?;
            check_notice(&s, true)?;
            check(&s, path, "51", &src)?;
        }
    }
    Ok(())
}

#[test]
fn blank_feet_stay_blank_through_group_edits() -> TestResult {
    let handles = ["50", "51", "52"];
    for src in zero_feet() {
        for (cmd, args) in [
            ("move", json!({"handles":handles,"delta":[7,9]})),
            ("rotate", json!({"handles":handles,"base":[5,5],"angle":90})),
            ("mirror", json!({"handles":handles,"p1":[2,0],"p2":[2,1],"erase":true})),
        ] {
            let mut s = from_input(&src)?;
            s.execute(cmd, &args)?;
            check_notice(&s, false)?;
            for path in OUTPUTS {
                check(&s, path, "51", &src)?;
            }
            if cmd == "move" {
                s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
                check_notice(&s, false)?;
                for path in OUTPUTS {
                    check(&s, path, "51", &src)?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn editable_midpoint_and_circle_use_the_standard_writer() -> TestResult {
    use cadcraft_doc::AssocSnap;
    let src = fixture::source().replace("40\n0.0\n10\n0\n20\n20", "40\n0.0\n10\n0\n20\n0");
    let mid = src.replace("13\n0\n23\n20", "13\n5\n23\n20").replace("72\n8\n331\n50", "72\n2\n331\n50");
    let rim = src
        .replace("13\n0\n23\n20", "13\n15\n23\n20")
        .replace("72\n8\n331\n50", "72\n10\n331\n50")
        .replace(&fixture::line("50", "1F", 20.), "0\nCIRCLE\n5\n50\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbCircle\n10\n5\n20\n20\n40\n10\n");
    for (src, snap) in [(mid, AssocSnap::Mid), (rim, AssocSnap::OnCircle { angle: 0. })] {
        let s = from_input(&src)?;
        let links = &dimension(s.doc()?, Handle(0x51))?.assoc;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].snap, snap);
        assert!(!s.doc()?.foreign.has_dimassoc(Handle(0x51)));
        check_notice(&s, false)?;
        for path in OUTPUTS {
            let back = super::without_xdata(&s, path)?;
            assert_eq!(&dimension(&back, Handle(0x51))?.assoc, links, "{path}");
        }
    }
    Ok(())
}

#[test]
fn a_real_zero_foot_moves_from_the_pre_transform_origin() -> TestResult {
    for src in zero_feet() {
        let src = src
            .replace("13\n0\n23\n20", "13\n0\n23\n0")
            .replace("14\n0\n24\n20", "14\n0\n24\n0")
            .replace("10\n0\n20\n10\n30\n0\n11\n0\n21\n30", "10\n0\n20\n-10\n30\n0\n11\n0\n21\n10")
            .replace("14\n10\n24\n20", "14\n10\n24\n0")
            .replace("13\n10\n23\n20", "13\n10\n23\n0")
            .replace(&fixture::line("52", "1F", 20.), &fixture::line("52", "1F", 0.));
        let mut s = from_input(&src)?;
        s.execute("move", &json!({"handles":["50","51","52"],"delta":[7,9]}))?;
        check_notice(&s, false)?;
        let expected = src.replace("40\n0.5\n10\n0\n20\n0", "40\n0.5\n10\n7\n20\n9");
        for path in OUTPUTS {
            check(&s, path, "51", &expected)?;
        }
        s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
        check_notice(&s, false)?;
    }
    Ok(())
}

#[test]
fn both_slots_survive_two_saves_with_or_without_an_editable_end() -> TestResult {
    for (second, editable, blank) in cases() {
        let src = input(second, editable, blank);
        for path in OUTPUTS {
            let mut s = from_input(&src)?;
            for _ in 0..2 {
                let links = &dimension(s.doc()?, Handle(0x51))?.assoc;
                assert_eq!(links.len(), usize::from(editable));
                if editable {
                    assert_eq!(links[0].point, if second { "p13" } else { "p14" });
                }
                assert_eq!(dimassoc_warning(s.doc()?, path), None);
                check(&s, path, "51", &src)?;
                s.open_drawing(round_trip(&s, path)?, "reopened", None);
            }
        }
    }
    Ok(())
}

#[test]
fn a_blank_free_start_does_not_follow_the_next_editable_end() -> TestResult {
    let src = input(false, true, true).replace("72\n1\n40\n1", "72\n13\n40\n1");
    let mut s = from_input(&src)?;
    s.execute("move", &json!({"handles":["50","51","52"],"delta":[5,8]}))?;
    s.execute("move", &json!({"handles":["52"],"delta":[0,3]}))?;
    check_notice(&s, false)?;
    let expected = src.replace("10\n0\n20\n20\n30\n0", "10\n5\n20\n28\n30\n0").replace("10\n10\n20\n20\n30\n0", "10\n15\n20\n31\n30\n0");
    for path in OUTPUTS {
        check(&s, path, "51", &expected)?;
    }
    Ok(())
}

#[test]
fn source_moves_check_the_foot_and_only_known_last_points() -> TestResult {
    for (second, editable, blank) in cases() {
        let src = input(second, editable, blank);
        for (cmd, args, stale) in [
            ("move", json!({"handles":["50"],"delta":[0,3]}), false),
            ("move", json!({"handles":["50"],"delta":[5,0]}), true),
            ("rotate", json!({"handles":["50"],"base":[0,20],"angle":90}), !blank),
        ] {
            let mut s = from_input(&src)?;
            s.execute(cmd, &args)?;
            check_notice(&s, stale)?;
            for path in OUTPUTS {
                check(&s, path, "51", &src)?;
            }
        }
    }
    Ok(())
}

#[test]
fn group_edits_carry_only_real_coordinates() -> TestResult {
    for (second, editable, blank) in cases() {
        let src = input(second, editable, blank);
        let handles = if editable { vec!["50", "51", "52"] } else { vec!["50", "51"] };
        for (cmd, args, foot, last, end) in [
            ("move", json!({"handles":handles,"delta":[5,8]}), [5, 28], [12, 28], [15, 28]),
            ("rotate", json!({"handles":handles,"base":[0,0],"angle":90}), [-20, 0], [-20, 7], [-20, 10]),
            ("mirror", json!({"handles":handles,"p1":[2,0],"p2":[2,1],"erase":true}), [4, 20], [-3, 20], [-6, 20]),
            ("copy", json!({"handles":handles,"delta":[5,8]}), [5, 28], [12, 28], [15, 28]),
        ] {
            let mut s = from_input(&src)?;
            let result = s.execute(cmd, &args)?;
            check_notice(&s, false)?;
            let mut expected = src.clone();
            for (x, [a, b]) in [(0, foot), (7, last), (10, end)] {
                expected = expected.replace(&format!("\n10\n{x}\n20\n20\n30\n"), &format!("\n10\n{a}\n20\n{b}\n30\n"));
            }
            let copied = |i: usize| result["handles"][i].as_str().ok_or("missing copy");
            let owner = if cmd == "copy" {
                expected = expected.replace("331\n50\n", &format!("331\n{}\n", copied(0)?));
                if editable {
                    expected = expected.replace("331\n52\n", &format!("331\n{}\n", copied(2)?));
                }
                copied(1)?
            } else {
                "51"
            };
            for path in OUTPUTS {
                check(&s, path, owner, &expected)?;
                if cmd == "copy" {
                    check(&s, path, "51", &src)?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn erase_undo_redo_restore_the_record_or_its_loss_warning() -> TestResult {
    for (second, editable, blank) in cases() {
        let src = input(second, editable, blank);
        let mut s = from_input(&src)?;
        for cmd in ["erase", "undo", "redo"] {
            s.execute(cmd, &if cmd == "erase" { json!({"handles":["50"]}) } else { json!({}) })?;
            for path in OUTPUTS {
                if cmd == "undo" {
                    assert_eq!(dimassoc_warning(s.doc()?, path), None);
                    check(&s, path, "51", &src)?;
                } else {
                    assert!(dimassoc_warning(s.doc()?, path).is_some_and(|n| n.contains("Lost imported links on 1 dimension(s)")));
                    let back = round_trip(&s, path)?;
                    assert!(!back.foreign.has_dimassoc(Handle(0x51)));
                    assert_eq!(dimension(&back, Handle(0x51))?.assoc.len(), usize::from(editable));
                }
            }
        }
    }
    Ok(())
}
