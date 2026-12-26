//! Original, hand-written aligned dimension and standard point references, without xdata.
use cadcraft_doc::{AssocSnap, Drawing, EntityKind, Handle};
use cadcraft_io::{read, read_dxf, write};

fn source([a, b]: [f64; 2], [p, q]: [f64; 2], refs: [(u8, f64); 2]) -> String {
    let mut text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nLINE\n5\nA1\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{a}\n20\n0\n11\n{b}\n21\n0\n\
         0\nDIMENSION\n5\nA2\n102\n{{ACAD_XDICTIONARY\n360\nA3\n102\n}}\n100\nAcDbEntity\n8\n0\n100\nAcDbDimension\n\
         10\n{q}\n20\n9\n70\n33\n100\nAcDbAlignedDimension\n13\n{p}\n23\n0\n14\n{q}\n24\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n\
         0\nDICTIONARY\n5\nA3\n330\nA2\n100\nAcDbDictionary\n280\n1\n3\nACAD_DIMASSOC\n360\nA4\n\
         0\nDIMASSOC\n5\nA4\n330\nA3\n100\nAcDbDimAssoc\n330\nA2\n90\n3\n70\n0\n71\n0\n"
    );
    for (code, x) in refs {
        text.push_str(&format!("1\nAcDbOsnapPointRef\n72\n{code}\n331\nA1\n73\n0\n91\n0\n40\n0\n10\n{x}\n20\n0\n30\n0\n75\n0\n"));
    }
    text + "0\nENDSEC\n0\nEOF\n"
}

fn check(d: &Drawing, [p, q]: [f64; 2], [first, second]: &[AssocSnap; 2], case: &str) {
    let EntityKind::Dimension(dm) = &d.entity(Handle(0xA2)).unwrap().kind else { panic!("expected dimension") };
    assert_eq!(dm.assoc.len(), 2, "{case}");
    for (slot, point, x, snap) in [("p13", dm.p13, p, first), ("p14", dm.p14, q, second)] {
        assert!((point.x - x).abs() < 1e-9 && point.y.abs() < 1e-9, "{case}: opening moved {slot}");
        let link = dm.assoc.iter().find(|a| a.point == slot).unwrap();
        assert_eq!((link.handle, &link.snap), (Handle(0xA1), snap), "{case}: {slot}");
    }
}

#[test]
fn each_origin_picks_its_line_end_in_dxf_and_dwg() {
    use AssocSnap::{End, Start};
    cadcraft_io::dwg_worker::allow_in_process();
    let forward = [12., 72.];
    let reverse = [72., 12.];
    for (case, line, points, refs, expected) in [
        ("stale picks", forward, forward, [(13, 80.), (1, -30.)], [Start, End]),
        ("reversed origins", forward, reverse, [(1, -30.), (13, 80.)], [End, Start]),
        ("reversed line", reverse, forward, [(1, 80.), (13, -30.)], [End, Start]),
        ("both code 1", forward, forward, [(1, 12.), (1, 72.)], [Start, End]),
        ("near the start", forward, [12.00001, 72.], [(1, 0.), (1, 72.)], [Start, End]),
        ("explicit start", forward, reverse, [(13, 72.), (1, 72.)], [Start, Start]),
    ] {
        let text = source(line, points, refs);
        check(&read_dxf(text.as_bytes()).unwrap(), points, &expected, case);
        let dwg = craft_dwg::dxf_to_dwg_as(text.as_bytes(), "AC1032").unwrap();
        check(&read(&dwg, "line.dwg").unwrap(), points, &expected, case);
    }
}

#[test]
fn ambiguous_origins_keep_the_stored_pick_or_default_to_end() {
    for (case, line, points) in [("neither", [12., 72.], [90., 4.]), ("both", [12., 12.000005], [12.000005, 12.])] {
        let text = source(line, points, [(1, 10.), (1, 0.)]);
        check(&read_dxf(text.as_bytes()).unwrap(), points, &[AssocSnap::Start, AssocSnap::End], case);
    }
}

#[test]
fn saved_standard_references_name_distinct_ends() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = source([12., 72.], [12., 72.], [(13, 80.), (1, -30.)]);
    let d = read_dxf(text.as_bytes()).unwrap();
    for name in ["line.dxf", "line.dwg"] {
        let bytes = write(&d, name).unwrap();
        let dxf = if name.ends_with(".dwg") { craft_dwg::dwg_to_dxf(&bytes).unwrap() } else { bytes };
        let tags = craft_dxf::parse(&dxf).unwrap();
        let objects = craft_dxf::sections(&tags).into_iter().find(|s| s.name == "OBJECTS").unwrap();
        let (_, assoc) = craft_dxf::records(&objects.tags).into_iter().find(|(kind, _)| kind == "DIMASSOC").unwrap();
        let codes: Vec<_> = assoc.iter().filter(|t| t.code == 72).map(|t| t.i64()).collect();
        assert_eq!(codes, [13, 1], "{name}");
    }
}
