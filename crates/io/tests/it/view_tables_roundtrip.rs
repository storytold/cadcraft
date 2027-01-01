//! DXF save → reopen keeps the VIEW table's paper space flag (with the view's layout), the view
//! twist and the layer snapshot, and the VPORT table's tiled model viewports and saved viewport
//! configurations (#463).

use cadcraft_doc::geom::Vec2;
use cadcraft_doc::{Common, Drawing, EntityKind, Line, NamedView, RawTag, Space, Table, TableCell, Unknown, VportConfig, VportTile};
use cadcraft_io::{read_dxf, write_dxf};

fn round_trip(d: &Drawing) -> Drawing {
    read_dxf(write_dxf(d).as_bytes()).expect("reopen")
}

#[test]
fn model_and_paper_views_round_trip() {
    let mut d = Drawing::new_imperial();
    let layout = d.layouts.first().map(|l| l.name.clone()).expect("a layout");
    d.views.push(NamedView { name: "Plan".into(), center: Vec2::new(5.0, 5.0), height: 20.0, width: 30.0, twist: 0.5, ..Default::default() });
    d.views.push(NamedView {
        name: "Sheet".into(),
        center: Vec2::new(4.0, 3.0),
        height: 8.0,
        width: 11.0,
        layer_state: Some("*VIEW Sheet".into()),
        layout: Some(layout),
        ..Default::default()
    });
    // A paper space view of an unknown layout stays a paper space view.
    d.views.push(NamedView { name: "Loose".into(), center: Vec2::ZERO, height: 1.0, width: 1.0, layout: Some(String::new()), ..Default::default() });
    let r = round_trip(&d);
    assert_eq!(r.views.len(), 3);
    for (a, b) in d.views.iter().zip(&r.views) {
        assert_eq!((&a.name, a.height, a.width, &a.layer_state, &a.layout), (&b.name, b.height, b.width, &b.layer_state, &b.layout));
        // A twisted view's centre is stored turned by the twist, and turned back on reading.
        assert!((a.center - b.center).len() < 1e-9, "{}: {:?} vs {:?}", a.name, a.center, b.center);
        assert!((a.twist - b.twist).abs() < 1e-12, "{}: {} vs {}", a.name, a.twist, b.twist);
    }
}

/// Another program's paper space view (flag 70 = 1, no CADCraft xdata) and a hostile twist.
#[test]
fn foreign_paper_view_and_hostile_twist() {
    let tags: &[(i32, &str)] = &[
        (0, "SECTION"),
        (2, "TABLES"),
        (0, "TABLE"),
        (2, "VIEW"),
        (0, "VIEW"),
        (2, "PaperOne"),
        (70, "1"),
        (40, "10"),
        (41, "16"),
        (10, "3"),
        (20, "4"),
        (50, "90"),
        (0, "VIEW"),
        (2, "Odd"),
        (70, "0"),
        (40, "2"),
        (41, "2"),
        (50, "nan"),
        (0, "ENDTAB"),
        (0, "ENDSEC"),
        (0, "EOF"),
    ];
    let dxf: String = tags.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect();
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let paper = d.views.iter().find(|v| v.name == "PaperOne").expect("PaperOne");
    assert_eq!(paper.layout.as_deref(), Some(""));
    assert!((paper.twist - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let odd = d.views.iter().find(|v| v.name == "Odd").expect("Odd");
    assert_eq!((odd.twist, odd.layout.as_deref()), (0.0, None));
    let again = round_trip(&d);
    assert_eq!(again.views, d.views);
}

/// The groups of a twisted, off-centre 3D view with perspective and front clipping, as another
/// program writes them.
const ISO: &[(i32, &str)] = &[
    (40, "60"),
    (10, "5"),
    (20, "6"),
    (41, "90"),
    (11, "1"),
    (21, "-1"),
    (31, "0.5"),
    (12, "100"),
    (22, "200"),
    (32, "30"),
    (42, "35"),
    (43, "12"),
    (44, "-7"),
    (50, "30"),
    (71, "3"),
];

/// A drawing whose one view has the groups of [`ISO`], with those in `changed` replaced.
fn iso_view(changed: &[(i32, &str)]) -> Drawing {
    let mut dxf = String::from("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVIEW\n0\nVIEW\n2\nISO\n70\n0\n");
    for (code, value) in ISO {
        let value = changed.iter().find(|(c, _)| c == code).map_or(*value, |(_, v)| *v);
        dxf.push_str(&format!("{code}\n{value}\n"));
    }
    dxf.push_str("0\nENDTAB\n0\nENDSEC\n0\nEOF\n");
    let d = read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(d.views.len(), 1, "{changed:?}");
    d
}

/// The numbers of the first VIEW record of `d` saved as DXF, for the codes of [`ISO`].
fn saved_view(d: &Drawing) -> Vec<f64> {
    let dxf = write_dxf(d);
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
    let start = pairs.iter().position(|p| *p == ("0", "VIEW")).expect("a VIEW record");
    let record: Vec<_> = pairs[start + 1..].iter().take_while(|(code, _)| *code != "0").collect();
    let value = |code: i32| record.iter().find(|(c, _)| *c == code.to_string()).and_then(|(_, v)| v.parse().ok());
    ISO.iter().map(|(code, _)| value(*code).unwrap_or_else(|| panic!("group {code}"))).collect()
}

/// Checks that `d` saves the groups of [`ISO`], with those in `changed` replaced.
fn assert_iso(d: &Drawing, changed: &[(i32, &str)], format: &str) {
    for ((code, value), got) in ISO.iter().zip(saved_view(d)) {
        let want = changed.iter().find(|(c, _)| c == code).map_or(*value, |(_, v)| *v);
        assert!((got - want.parse::<f64>().unwrap()).abs() < 1e-9, "{format}: group {code} is {got}, not {want}");
    }
}

#[test]
fn a_3d_view_is_saved_as_the_file_gave_it() {
    cadcraft_io::dwg_worker::allow_in_process();
    // Perspective and front clipping; then also back clipping (4) and front clip not at the eye (16).
    for mode in ["3", "23"] {
        let changed = [(71, mode)];
        let d = iso_view(&changed);
        assert_iso(&d, &changed, "DXF");
        let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
        assert_iso(&cadcraft_io::read(&dwg, "x.dwg").unwrap(), &changed, "DWG");
    }
    let d = iso_view(&[]);
    // On screen it is still the plan view of the same record.
    let plan = iso_view(&[(11, "0"), (21, "0"), (31, "1")]);
    assert_eq!((d.views[0].center, d.views[0].twist), (plan.views[0].center, plan.views[0].twist));
}

/// A direction that is no 3D view (straight down at any length, zero or not a number), or one
/// whose target is not a number, is saved as a plan view.
#[test]
fn a_view_without_a_usable_3d_direction_is_saved_as_a_plan_view() {
    let plan = [(11, "0"), (21, "0"), (31, "1")];
    let want = saved_view(&iso_view(&plan));
    for direction in [["0", "0", "5"], ["0", "0", "0"], ["nan", "1", "1"], ["1", "1e999", "1"]] {
        let changed = [(11, direction[0]), (21, direction[1]), (31, direction[2])];
        assert_eq!(saved_view(&iso_view(&changed)), want, "{direction:?}");
    }
    let target = [(32, "inf")];
    assert_eq!(saved_view(&iso_view(&target)), want);
    // A perspective without a lens keeps the direction only.
    let flat = saved_view(&iso_view(&[(42, "0")]));
    let group = |code: i32| ISO.iter().position(|(c, _)| *c == code).map(|i| flat[i]).unwrap();
    assert_eq!((group(11), group(71)), (1.0, 0.0));
    assert!(group(42) > 0.0);
}

fn tile(min: (f64, f64), max: (f64, f64), center: (f64, f64), height: f64) -> VportTile {
    VportTile { min: Vec2::new(min.0, min.1), max: Vec2::new(max.0, max.1), center: Vec2::new(center.0, center.1), height, aspect: 0.75, twist: 0.0 }
}

#[test]
fn tiled_viewports_and_saved_configurations_round_trip() {
    let mut d = Drawing::new_imperial();
    d.header.set("SNAPBASE", cadcraft_doc::HVal::Point(cadcraft_doc::geom::Vec3::new(1.0, 2.0, 0.0)));
    let active = VportConfig {
        name: VportConfig::ACTIVE.into(),
        tiles: vec![tile((0.5, 0.0), (1.0, 1.0), (5.0, 5.0), 10.0), tile((0.0, 0.0), (0.5, 1.0), (-3.0, 4.0), 2.5)],
    };
    let quad = VportConfig {
        name: "Quad".into(),
        tiles: vec![
            tile((0.0, 0.5), (0.5, 1.0), (1.0, 1.0), 1.0),
            tile((0.5, 0.5), (1.0, 1.0), (2.0, 2.0), 2.0),
            tile((0.0, 0.0), (0.5, 0.5), (3.0, 3.0), 3.0),
            tile((0.5, 0.0), (1.0, 0.5), (4.0, 4.0), 4.0),
        ],
    };
    d.vports = vec![active, quad];
    let r = round_trip(&d);
    assert_eq!(r.vports, d.vports);
    // The first *ACTIVE record still carries the snap base.
    assert_eq!(r.header.point("SNAPBASE").map(|p| p.xy()), Some(Vec2::new(1.0, 2.0)));
    // No tiling: one *ACTIVE record, read back as no configuration.
    let mut single = Drawing::new_imperial();
    single.vports = vec![VportConfig { name: VportConfig::ACTIVE.into(), tiles: vec![tile((0.0, 0.0), (1.0, 1.0), (0.0, 0.0), 1.0)] }];
    assert!(round_trip(&single).vports.is_empty());
    // But the record written for it keeps the stored tile's display aspect
    // (group 41) instead of the synthesized fit aspect.
    let text = write_dxf(&single);
    let pairs: Vec<&str> = text.lines().collect();
    let from = pairs.iter().position(|l| l.trim() == "*Active").expect("*Active record");
    let at = from + pairs[from..].iter().position(|l| l.trim() == "41").expect("aspect group");
    assert_eq!(pairs[at + 1].trim(), "0.75", "the single tile's aspect survives: {:?}", &pairs[at.saturating_sub(6)..at + 2]);
}

/// With drawing content but no saved view, the extents fallback fits height
/// through the stored tile's aspect (0.75 here), untwisted and twisted alike:
/// a 100x10 drawing fits to 146.67 tall untwisted (100/0.75*1.1) and, turned
/// 45 degrees, to 114.08 tall — not the 68.75/85.56 the fixed 1.6 would give.
#[test]
fn extents_fallback_fits_through_the_stored_aspect() {
    let height_of = |text: &str| -> f64 {
        let pairs: Vec<&str> = text.lines().map(str::trim).collect();
        let from = pairs.iter().position(|l| *l == "*Active").expect("*Active record");
        let at = from + pairs[from..].iter().position(|l| *l == "40").expect("height group");
        pairs[at + 1].parse().unwrap()
    };
    let aspect_of = |text: &str| -> f64 {
        let pairs: Vec<&str> = text.lines().map(str::trim).collect();
        let from = pairs.iter().position(|l| *l == "*Active").expect("*Active record");
        let at = from + pairs[from..].iter().position(|l| *l == "41").expect("aspect group");
        pairs[at + 1].parse().unwrap()
    };
    let drawing = |twist: f64| {
        let mut d = Drawing::new_imperial();
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(100.0, 10.0, 0.0) }),
        )
        .unwrap();
        let tile = VportTile { twist, ..tile((0.0, 0.0), (1.0, 1.0), (0.0, 0.0), 1.0) };
        d.vports = vec![VportConfig { name: VportConfig::ACTIVE.into(), tiles: vec![tile] }];
        d
    };
    let untwisted = height_of(&write_dxf(&drawing(0.0)));
    assert!((untwisted - 146.6667).abs() < 0.01, "untwisted fit through 0.75: {untwisted}");
    // At 45 degrees the rotated box is 77.78 x 77.78: fitting through 0.75 gives
    // 114.08 tall where the old fixed 1.6 would give 85.56, so this case
    // discriminates the aspect (a quarter turn would not: both give 110).
    let twisted = height_of(&write_dxf(&drawing(std::f64::consts::FRAC_PI_4)));
    assert!((twisted - 114.08).abs() < 0.01, "45-degree fit through 0.75: {twisted}");
    // A stored aspect too tiny to fit through (1e-307: a normal number that still
    // overflows) retries the fit with the normal fallback aspect and writes that
    // same aspect, not an infinite height or a height of 9 beside an unusable
    // aspect. (A subnormal 1e-320 is unusable before the fit; see
    // `empty_extents_ignore_a_subnormal_stored_aspect`.)
    let mut tiny = drawing(0.0);
    tiny.vports[0].tiles[0].aspect = 1e-307;
    let tiny_text = write_dxf(&tiny);
    let fallback = height_of(&tiny_text);
    let fallback_aspect = aspect_of(&tiny_text);
    assert_eq!(fallback_aspect, 1.6, "the overflow fallback writes the normal aspect: {fallback_aspect}");
    assert!((fallback - 68.75).abs() < 0.01, "the fit retries through 1.6: {fallback}");
    let mut tiny_twisted = drawing(std::f64::consts::FRAC_PI_4);
    tiny_twisted.vports[0].tiles[0].aspect = 1e-307;
    let tiny_twisted_text = write_dxf(&tiny_twisted);
    let twisted_fallback = height_of(&tiny_twisted_text);
    let twisted_fallback_aspect = aspect_of(&tiny_twisted_text);
    assert_eq!(twisted_fallback_aspect, 1.6, "the twisted overflow fallback writes the normal aspect: {twisted_fallback_aspect}");
    assert!((twisted_fallback - 85.56).abs() < 0.01, "the twisted fit retries through 1.6: {twisted_fallback}");
}

/// An empty drawing with no saved view and a stored aspect too tiny to use
/// (subnormal 1e-320) writes the normal fallback aspect with height 9,
/// instead of height 9 beside the unusable aspect.
#[test]
fn empty_extents_ignore_a_subnormal_stored_aspect() {
    let mut d = Drawing::new_imperial();
    d.vports = vec![VportConfig {
        name: VportConfig::ACTIVE.into(),
        tiles: vec![VportTile { aspect: 1e-320, ..tile((0.0, 0.0), (1.0, 1.0), (0.0, 0.0), 1.0) }],
    }];
    let groups = |text: &str| -> (f64, f64) {
        let pairs: Vec<&str> = text.lines().map(str::trim).collect();
        let from = pairs.iter().position(|l| *l == "*Active").expect("*Active record");
        let group = |code: &str| -> f64 {
            let at = from + pairs[from..].iter().position(|l| *l == code).expect("group");
            pairs[at + 1].parse().unwrap()
        };
        (group("40"), group("41"))
    };
    let (height, aspect) = groups(&write_dxf(&d));
    assert_eq!(height, 9.0, "empty extents height");
    assert_eq!(aspect, 1.6, "a subnormal stored aspect falls back to the normal aspect");
    // A normal stored aspect is still kept on an empty drawing.
    d.vports[0].tiles[0].aspect = 0.75;
    let (height, aspect) = groups(&write_dxf(&d));
    assert_eq!((height, aspect), (9.0, 0.75), "a normal stored aspect is kept");
}

/// VPORT records with corners outside 0..1, no area (or turned around), or an unusable view
/// height are skipped.
#[test]
fn hostile_vport_records_are_skipped() {
    let rec = |name: &str, x0: &str, x1: &str, h: &str| -> Vec<(i32, String)> {
        [(0, "VPORT"), (2, name), (10, x0), (20, "0"), (11, x1), (21, "1"), (12, "1"), (22, "1"), (40, h), (41, "1.5")]
            .iter()
            .map(|(c, v)| (*c, v.to_string()))
            .collect()
    };
    let mut tags: Vec<(i32, String)> = vec![(0, "SECTION".into()), (2, "TABLES".into()), (0, "TABLE".into()), (2, "VPORT".into())];
    tags.extend(rec("*ACTIVE", "0", "0.5", "4"));
    tags.extend(rec("*ACTIVE", "0.5", "1", "8"));
    tags.extend(rec("*ACTIVE", "-3", "0.5", "4"));
    tags.extend(rec("*ACTIVE", "0.2", "0.2", "4"));
    tags.extend(rec("*ACTIVE", "0.9", "0.1", "nan"));
    tags.extend(rec("Saved", "0", "1", "0"));
    tags.extend(rec("Saved", "0", "1", "inf"));
    tags.extend([(0, "ENDTAB".into()), (0, "ENDSEC".into()), (0, "EOF".into())]);
    let dxf: String = tags.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect();
    let d = read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(d.vports.len(), 1, "{:?}", d.vports);
    let active = d.vports.first().expect("*Active");
    assert!(active.is_active());
    assert_eq!(active.tiles.iter().map(|t| t.height).collect::<Vec<_>>(), [4.0, 8.0]);
    assert_eq!(round_trip(&d).vports, d.vports);
}

/// The active layout owns `*Paper_Space` on writing, whatever name it was read under: a
/// reader takes that record as the active layout, so the layout that held the name when
/// read (now inactive) is written numbered instead, and names stay unique.
#[test]
fn active_layout_owns_paper_space_when_names_are_stored() {
    let mut d = Drawing::new_imperial();
    let first = d.layouts.first_mut().expect("a layout");
    first.block_name = Some("*Paper_Space".into());
    let first_name = first.name.clone();
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*Paper_Space0".into());
    d.layouts.push(second);
    d.active_layout = Some("Second".into());
    let r = round_trip(&d);
    assert_eq!(r.active_layout.as_deref(), Some("Second"), "the active layout survives the save");
    let name_of = |n: &str| r.layouts.iter().find(|l| l.name == n).and_then(|l| l.block_name.clone());
    assert_eq!(name_of("Second").as_deref(), Some("*Paper_Space"));
    assert_eq!(name_of(&first_name).as_deref(), Some("*Paper_Space0"));
}

/// Raw (unmodelled) entities follow their layout's final allocated block name: an
/// OLE2FRAME in a layout stored as `*PAPER_SPACE229` is written under that name, not
/// dropped for want of a positional `*Paper_Space0`.
#[test]
fn raw_entities_follow_the_stored_layout_name() {
    let mut d = Drawing::new_imperial();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*PAPER_SPACE229".into());
    d.layouts.push(second);
    d.add(
        &Space::Paper("Second".into()),
        Common::default(),
        EntityKind::Unknown(Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![
                RawTag { code: 8, value: "0".into() },
                RawTag { code: 100, value: "AcDbEntity".into() },
                RawTag { code: 100, value: "AcDbOle2Frame".into() },
            ],
            graphics: Vec::new(),
        }),
    )
    .unwrap();
    let text = write_dxf(&d);
    assert!(text.contains("*PAPER_SPACE229"), "the stored block name is written");
    assert!(text.contains("OLE2FRAME"), "the raw entity is written with it");
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let layout = r.layouts.iter().find(|l| l.name == "Second").expect("the second layout");
    assert_eq!(
        layout.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "OLE2FRAME")).count(),
        1,
        "the OLE2FRAME survives in its layout"
    );
}

/// An unnamed block (blank BLOCK_RECORD name) is kept under the generated name indexed
/// by its record's handle, entities included, and written back under that name.
#[test]
fn an_unnamed_block_is_kept_under_the_generated_name() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nBLOCK_RECORD\n5\n5EED\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n70\n4\n280\n0\n2\n\n340\n0\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\n5F01\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n\n70\n0\n10\n0\n20\n0\n30\n0\n3\n\n1\n\n\
0\nLINE\n5\n5F02\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n\
0\nENDBLK\n5\n5F03\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n\
0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n5\n5F10\n330\n0\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\n\n10\n0\n20\n0\n30\n0\n\
0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let b = d.block("$TD_AUDIT_GENERATED_(5EED)").expect("unnamed block kept under generated name");
    assert_eq!(b.entities.len(), 1);
    // The one blank-name INSERT in the file resolves to that one unnamed block.
    let ins = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the blank INSERT");
    assert_eq!(ins.block, "$TD_AUDIT_GENERATED_(5EED)", "blank reference resolved to the sole unnamed block");
    assert_eq!((b.units, b.explodable), (4, false), "its BLOCK_RECORD properties resolve under the generated name");
    let text = write_dxf(&d);
    assert!(text.contains("$TD_AUDIT_GENERATED_(5EED)"), "written back named");
    let again = read_dxf(text.as_bytes()).expect("reopen");
    assert_eq!(again.block("$TD_AUDIT_GENERATED_(5EED)").expect("kept").entities.len(), 1);
    // The xref variant: flags 4 with a path — the path resolves under the generated
    // name too, instead of leaving an empty xref path.
    let dxf = dxf.replace("AcDbBlockBegin\n2\n\n70\n0\n", "AcDbBlockBegin\n2\n\n70\n4\n1\nref.dxf\n");
    let d = read_dxf(dxf.as_bytes()).expect("read xref");
    let b = d.block("$TD_AUDIT_GENERATED_(5EED)").expect("unnamed xref block kept");
    assert_eq!(b.xref_path.as_deref(), Some("ref.dxf"), "its xref path resolves under the generated name");
}

/// A blank INSERT inside the sole unnamed block itself stays blank: remapping it
/// would make the block reference itself. A blank INSERT in model space still
/// resolves to that block.
#[test]
fn a_blank_insert_inside_the_unnamed_block_itself_stays_blank() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nBLOCK_RECORD\n5\n5EED\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n\n340\n0\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\n5F01\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n\n70\n0\n10\n0\n20\n0\n30\n0\n3\n\n1\n\n\
0\nINSERT\n5\n5F02\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n66\n0\n2\n\n10\n0\n20\n0\n30\n0\n\
0\nENDBLK\n5\n5F03\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n5\n5F10\n330\n0\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n66\n0\n2\n\n10\n0\n20\n0\n30\n0\n\
0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let model_ins = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the model INSERT");
    assert_eq!(model_ins.block, "$TD_AUDIT_GENERATED_(5EED)", "top-level blank reference resolves");
    let inner = d.block("$TD_AUDIT_GENERATED_(5EED)").expect("the unnamed block");
    let inner_ins = inner
        .entities
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the inner INSERT");
    assert_eq!(inner_ins.block, "", "self-reference stays blank (no cycle created)");
}

/// A layout whose record was unnamed (kept under the generated name) still owns its
/// block: the entities land in the layout on reopen, not in a user block of the same
/// generated name (which the writer would then emit twice).
#[test]
fn generated_layout_name_keeps_its_block_in_the_layout() {
    let mut d = Drawing::new_imperial();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("$TD_AUDIT_GENERATED_(5EED)".into());
    d.layouts.push(second);
    d.add(
        &Space::Paper("Second".into()),
        Common::default(),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(3.0, 4.0, 0.0) }),
    )
    .unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let layout = r.layouts.iter().find(|l| l.name == "Second").expect("the second layout");
    assert_eq!(layout.block_name.as_deref(), Some("$TD_AUDIT_GENERATED_(5EED)"));
    assert_eq!(layout.entities.iter().count(), 1, "its block's entities stayed in the layout");
    assert!(r.block("$TD_AUDIT_GENERATED_(5EED)").is_none(), "no duplicate user block under the generated name");
    // With the BLOCK marker spelled differently from its owner record, the
    // owner handle still routes the block into the layout.
    let blocks_at = text.find("\nBLOCKS").expect("BLOCKS section");
    let marker_at = blocks_at + text[blocks_at..].find("$TD_AUDIT_GENERATED_(5EED)").expect("the generated marker");
    let renamed = format!("{}CUSTOM{}", &text[..marker_at], &text[marker_at + "$TD_AUDIT_GENERATED_(5EED)".len()..]);
    let r = read_dxf(renamed.as_bytes()).expect("reopen renamed");
    let layout = r.layouts.iter().find(|l| l.name == "Second").expect("the second layout");
    assert_eq!(layout.entities.iter().count(), 1, "owner-routed entities stayed in the layout");
    assert!(r.block("CUSTOM").is_none(), "the differently named marker made no user block");
}

/// Two layouts whose block records are both unnamed keep distinct generated names
/// (indexed by their record handles): each layout's block entities land in its own
/// layout, and no empty-name key routes one layout's block into the other.
#[test]
fn blank_record_layouts_keep_distinct_generated_names() {
    let record = |handle: &str, name: &str| {
        format!("0\nBLOCK_RECORD\n5\n{handle}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n{name}\n340\n0\n")
    };
    let block = |handle: &str, owner: &str, name: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let layout = |handle: &str, name: &str, order: u32, br: &str| {
        format!("0\nLAYOUT\n5\n{handle}\n330\nC0\n100\nAcDbLayout\n1\n{name}\n71\n{order}\n330\n{br}\n")
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n{}\n{}\n{}\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}\n{}\n{}\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n{}\n{}\n{}\n0\nENDSEC\n0\nEOF\n",
        record("A1", "*Paper_Space"),
        record("5EED", ""),
        record("5EFE", ""),
        block("B1", "A1", "*Paper_Space", 0),
        block("B2", "5EED", "", 2),
        block("B3", "5EFE", "", 4),
        layout("L1", "Layout1", 1, "A1"),
        layout("L2", "Second", 2, "5EED"),
        layout("L3", "Third", 3, "5EFE"),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let named = |n: &str| d.layouts.iter().find(|l| l.name == n).unwrap_or_else(|| panic!("layout {n}"));
    assert_eq!(named("Layout1").entities.iter().count(), 1);
    assert_eq!(named("Second").block_name.as_deref(), Some("$TD_AUDIT_GENERATED_(5EED)"));
    assert_eq!(named("Second").entities.iter().count(), 1, "the first blank layout keeps its own block");
    assert_eq!(named("Third").block_name.as_deref(), Some("$TD_AUDIT_GENERATED_(5EFE)"));
    assert_eq!(named("Third").entities.iter().count(), 1, "the second blank layout keeps its own block");
    // Ownership, not just counts: the fixture's lines start at x=2 (Second's block)
    // and x=4 (Third's), so a swap between the layouts would fail here.
    let line_x = |n: &str| {
        named(n).entities.iter().find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.a.x),
            _ => None,
        })
    };
    assert_eq!(line_x("Second"), Some(2.0), "Second holds its own line");
    assert_eq!(line_x("Third"), Some(4.0), "Third holds its own line");
    assert!(d.block("$TD_AUDIT_GENERATED_(5EED)").is_none());
    assert!(d.block("$TD_AUDIT_GENERATED_(5EFE)").is_none());
}

/// Generated table blocks (*T{n}) must not take a preserved layout block name: a
/// layout stored as *T1 keeps its name, the table's block is allocated *T2, and on
/// reopen the table geometry stays a table block instead of landing in the layout.
#[test]
fn table_blocks_do_not_take_a_layouts_preserved_name() {
    let mut d = Drawing::new_imperial();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*T1".into());
    d.layouts.push(second);
    let table = Table {
        insert: cadcraft_doc::geom::Vec3::new(5.0, 20.0, 0.0),
        col_widths: vec![2.0],
        row_heights: vec![0.5],
        cells: vec![vec![TableCell { text: "A".into(), merged: None, ..TableCell::default() }]],
        style: "Standard".into(),
        text_height: 0.2,
        title: false,
        header: false,
        row_styles: Default::default(),
        breaks: Default::default(),
        data_link: Default::default(),
        kept: None,
        origin: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let text = write_dxf(&d);
    let t1_records = text.lines().filter(|l| l.trim() == "*T1").count();
    assert_eq!(t1_records, 3, "one *T1 BLOCK_RECORD, BLOCK and ENDBLK, no table block: {text}");
    assert!(text.lines().any(|l| l.trim() == "*T2"), "the table block took the next free name");
    let r = read_dxf(text.as_bytes()).expect("reopen");
    assert!(r.model.iter().any(|e| matches!(e.kind, EntityKind::Table(_))), "the table survived as a table");
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the second layout");
    assert!(second.entities.is_empty(), "no table geometry routed into the *T1 layout");
}

/// A blank-target INSERT resolves to the sole unnamed block before attribute-layer
/// normalization: its ATTRIB's explicit layer (the INSERT's own, differing from the
/// definition's) survives the read instead of being cleared as following a
/// definition that was never found.
#[test]
fn blank_insert_resolves_before_attrib_layer_normalization() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nBLOCK_RECORD\n5\n5EED\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n\n340\n0\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\n5F01\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n\n70\n0\n10\n0\n20\n0\n30\n0\n3\n\n1\n\n\
0\nATTDEF\n5\n5F02\n330\n5EED\n100\nAcDbEntity\n8\nDEF\n100\nAcDbText\n8\nDEF\n10\n0\n20\n0\n30\n0\n40\n2.5\n1\ndefval\n2\nA\n70\n0\n72\n0\n73\n0\n50\n0\n71\n0\n\
0\nENDBLK\n5\n5F03\n330\n5EED\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n5\n5F10\n330\n0\n100\nAcDbEntity\n8\nREF\n100\nAcDbBlockReference\n66\n1\n2\n\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n5\n5F11\n330\n5F10\n100\nAcDbEntity\n8\nREF\n100\nAcDbText\n8\nREF\n10\n0\n20\n0\n30\n0\n40\n2.5\n2\nA\n1\naval\n70\n0\n72\n0\n73\n0\n50\n0\n71\n0\n\
0\nSEQEND\n5\n5F12\n330\n5F10\n100\nAcDbEntity\n8\nREF\n\
0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let ins = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the blank INSERT");
    assert_eq!(ins.block, "$TD_AUDIT_GENERATED_(5EED)");
    assert_eq!(ins.attribs.len(), 1);
    assert_eq!(ins.attribs[0].props.layer.as_deref(), Some("REF"), "explicit layer survives normalization");
}

/// With one ordinary unnamed block and one unnamed layout block, a blank INSERT
/// resolves to the ordinary block: the layout's block routes into its layout at
/// placement, so it is not a candidate target.
#[test]
fn blank_insert_resolves_to_the_unnamed_block_not_the_unnamed_layout() {
    let record = |handle: &str| format!("0\nBLOCK_RECORD\n5\n{handle}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n\n340\n0\n");
    let block = |handle: &str, owner: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n{}\n{}\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}\n{}\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nLAYOUT\n5\nL3\n330\nC0\n100\nAcDbLayout\n1\nThird\n71\n3\n330\n5EFE\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nINSERT\n5\n5F10\n330\n0\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n66\n0\n2\n\n10\n0\n20\n0\n30\n0\n\
         0\nENDSEC\n0\nEOF\n",
        record("5EED"),
        record("5EFE"),
        block("B2", "5EED", 2),
        block("B3", "5EFE", 4),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let ins = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the blank INSERT");
    assert_eq!(ins.block, "$TD_AUDIT_GENERATED_(5EED)", "the ordinary unnamed block is the target");
    let third = d.layouts.iter().find(|l| l.name == "Third").expect("the third layout");
    assert_eq!(third.entities.iter().count(), 1, "the layout block's line stayed in the layout");
    assert!(d.block("$TD_AUDIT_GENERATED_(5EFE)").is_none());
}

/// Generated dimension (*D{n}) and arrow blocks must not take preserved layout
/// block names: layouts stored as *D1 and _DOT keep theirs, the dimension's
/// picture is allocated *D2 and its _DOT arrow a fresh variant, and on reopen
/// nothing routes into those layouts.
#[test]
fn generated_dim_and_arrow_blocks_avoid_preserved_layout_names() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*D1".into());
    d.layouts.push(second);
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    d.dim_styles.first_mut().unwrap().arrow_block = "_DOT".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let named = |n: &str| text.lines().filter(|l| l.trim() == n).count();
    assert_eq!(named("*D1"), 3, "the layout's *D1 record, marker and end only: {text}");
    assert!(text.lines().any(|l| l.trim() == "*D2"), "the dimension picture took the next free name");
    assert_eq!(named("_DOT"), 3, "the layout's _DOT record, marker and end only");
    assert!(text.lines().any(|l| l.trim() == "_DOT_"), "the arrow definition took a fresh variant name");
    let r = read_dxf(text.as_bytes()).expect("reopen");
    // The renamed arrow keeps its identity: _DOT_ parses back to Dot, not the
    // ClosedFilled default a digit suffix would give.
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} reads back as Dot");
    assert!(r.model.iter().any(|e| matches!(e.kind, EntityKind::Dimension(_))), "the dimension survived in model space");
    for n in ["Second", "Third"] {
        let l = r.layouts.iter().find(|l| l.name == n).expect("layout");
        assert!(l.entities.is_empty(), "nothing routed into {n}");
    }
}

/// Two arrow requests that canonicalize to the same block (`_DOT` and `Dot`)
/// share one definition even when the canonical name is taken by a preserved
/// layout name: the variant is defined once, not once per spelling.
#[test]
fn differently_cased_arrow_requests_share_one_variant_definition() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    d.dim_styles.first_mut().unwrap().arrow_block = "_DOT".into();
    let mut second = d.dim_styles.first().unwrap().clone();
    second.name = "Second".into();
    second.arrow_block = "Dot".into();
    d.dim_styles.push(second);
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let named = |n: &str| text.lines().filter(|l| l.trim() == n).count();
    assert_eq!(named("_DOT_"), 3, "one variant definition (record, marker, end)");
    assert_eq!(named("_DOT__"), 0, "no second definition under the next variant");
}

/// A numbered paper-space layout keeps its record name when the BLOCK marker spells it
/// in different case: the block's entities still land in that layout, and a save writes
/// the record name back.
#[test]
fn numbered_layout_name_survives_a_differently_cased_block_marker() {
    let mut d = Drawing::new_imperial();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*PAPER_SPACE229".into());
    d.layouts.push(second);
    d.add(
        &Space::Paper("Second".into()),
        Common::default(),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(3.0, 4.0, 0.0) }),
    )
    .unwrap();
    let text = write_dxf(&d);
    let blocks_at = text.find("\nBLOCKS").expect("BLOCKS section");
    let marker_at = blocks_at + text[blocks_at..].find("*PAPER_SPACE229").expect("the numbered marker");
    let mixed = format!("{}*Paper_Space229{}", &text[..marker_at], &text[marker_at + "*PAPER_SPACE229".len()..]);
    let r = read_dxf(mixed.as_bytes()).expect("reopen");
    let layout = r.layouts.iter().find(|l| l.name == "Second").expect("the second layout");
    assert!(layout.block_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("*PAPER_SPACE229")), "record name kept: {:?}", layout.block_name);
    assert_eq!(layout.entities.iter().count(), 1, "the marker-case block's entities landed in Second");
    let again = read_dxf(write_dxf(&r).as_bytes()).expect("reopen again");
    let layout = again.layouts.iter().find(|l| l.name == "Second").expect("the second layout again");
    assert!(
        layout.block_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("*PAPER_SPACE229")),
        "still kept after a save: {:?}",
        layout.block_name
    );
    assert_eq!(layout.entities.iter().count(), 1);
}

/// A DXF with no block handles at all (no 330 on the BLOCK markers, no
/// BLOCK_RECORD table): two blank blocks must not collapse onto one generated
/// name, and the blank INSERT between them stays blank rather than guessing.
#[test]
fn two_blank_blocks_without_handles_both_survive() {
    let block = |handle: &str, lines: &[i32]| {
        let mut s = format!("0\nBLOCK\n5\n{handle}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n\n70\n0\n10\n0\n20\n0\n30\n0\n");
        for (i, x) in lines.iter().enumerate() {
            s += &format!("0\nLINE\n5\n{handle}L{i}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n");
        }
        s += &format!("0\nENDBLK\n5\n{handle}E\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n");
        s
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}{}0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nINSERT\n5\n200\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n66\n1\n2\n\n10\n0\n20\n0\n30\n0\n\
         0\nSEQEND\n0\nENDSEC\n0\nEOF\n",
        block("B1", &[0]),
        block("B2", &[5, 6]),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let first = d.block("$TD_AUDIT_GENERATED_()").expect("the first blank block");
    assert_eq!(first.entities.iter().count(), 1, "the first blank block keeps its line");
    let second = d.block("$TD_AUDIT_GENERATED_(#1)").expect("the second blank block");
    assert_eq!(second.entities.iter().count(), 2, "the second blank block keeps its lines");
    let insert = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the blank INSERT");
    assert_eq!(insert.block, "", "with two candidates the blank reference is not guessed");
}

/// A LAYOUT whose 330 points at the *Model_Space block record is malformed: the
/// layout takes no block name from it, and model-space entities stay in model space.
#[test]
fn a_layout_pointing_at_the_model_space_record_takes_no_block_name() {
    let record = |handle: &str, name: &str| {
        format!("0\nBLOCK_RECORD\n5\n{handle}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n{name}\n340\n0\n")
    };
    let layout = |handle: &str, name: &str, order: u32, br: &str| {
        format!("0\nLAYOUT\n5\n{handle}\n330\nC0\n100\nAcDbLayout\n1\n{name}\n71\n{order}\n330\n{br}\n")
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n{}{}0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nLINE\n5\n300\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n9\n21\n9\n31\n0\n\
         0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n{}{}0\nENDSEC\n0\nEOF\n",
        record("MS", "*Model_Space"),
        record("PS", "*Paper_Space"),
        layout("L1", "Layout1", 1, "PS"),
        layout("L2", "Odd", 2, "MS"),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), 1, "model entities stay in model space");
    let odd = d.layouts.iter().find(|l| l.name == "Odd").expect("the Odd layout");
    assert_eq!(odd.block_name, None, "the *Model_Space record is not a layout block name");
    assert_eq!(odd.entities.iter().count(), 0);
}

/// Stored numbered names from the file (not positional assignment): the second
/// layout's *Paper_Space0 block lands in the second layout, with its own line.
#[test]
fn stored_numbered_layout_names_route_blocks_as_stored() {
    let record = |handle: &str, name: &str| {
        format!("0\nBLOCK_RECORD\n5\n{handle}\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n{name}\n340\n0\n")
    };
    let block = |handle: &str, owner: &str, name: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let layout = |handle: &str, name: &str, order: u32, br: &str| {
        format!("0\nLAYOUT\n5\n{handle}\n330\nC0\n100\nAcDbLayout\n1\n{name}\n71\n{order}\n330\n{br}\n")
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n{}{}0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}{}0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n{}{}0\nENDSEC\n0\nEOF\n",
        record("A1", "*Paper_Space"),
        record("A2", "*Paper_Space0"),
        block("B1", "A1", "*Paper_Space", 0),
        block("B2", "A2", "*Paper_Space0", 7),
        layout("L1", "Layout1", 1, "A1"),
        layout("L2", "Second", 2, "A2"),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let named = |n: &str| d.layouts.iter().find(|l| l.name == n).unwrap_or_else(|| panic!("layout {n}"));
    assert_eq!(named("Second").block_name.as_deref(), Some("*Paper_Space0"));
    let line_x = |n: &str| {
        named(n).entities.iter().find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.a.x),
            _ => None,
        })
    };
    assert_eq!(line_x("Layout1"), Some(0.0));
    assert_eq!(line_x("Second"), Some(7.0), "the numbered block's line lands in its own layout");
}

/// An explicit BLOCK carrying a generated-style name keeps it, and a blank block
/// owned by the same handle takes the next generated variant instead of
/// replacing the explicit block's definition.
#[test]
fn explicit_generated_style_name_is_reserved_from_blank_blocks() {
    let block = |handle: &str, owner: &str, name: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}{}0\nENDSEC\n0\nEOF\n",
        block("B1", "5EED", "$TD_AUDIT_GENERATED_(5EED)", 1),
        block("B2", "5EED", "", 2),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let line_x = |n: &str| {
        d.block(n).and_then(|b| {
            b.entities.iter().find_map(|e| match &e.kind {
                EntityKind::Line(l) => Some(l.a.x),
                _ => None,
            })
        })
    };
    assert_eq!(line_x("$TD_AUDIT_GENERATED_(5EED)"), Some(1.0), "the explicit block keeps its name and line");
    assert_eq!(line_x("$TD_AUDIT_GENERATED_(5EED#1)"), Some(2.0), "the blank block takes the next variant");
}

/// An explicit block carrying a generated-style name is not a blank-INSERT
/// candidate: with one genuinely blank block beside it, the blank reference
/// still resolves to the blank block.
#[test]
fn explicit_generated_name_block_does_not_block_blank_insert_remapping() {
    let block = |handle: &str, owner: &str, name: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}{}0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nINSERT\n5\n200\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n66\n1\n2\n\n10\n0\n20\n0\n30\n0\n\
         0\nSEQEND\n0\nENDSEC\n0\nEOF\n",
        block("B1", "9999", "$TD_AUDIT_GENERATED_(5EED)", 1),
        block("B2", "5EED", "", 2),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let ins = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the blank INSERT");
    assert_eq!(ins.block, "$TD_AUDIT_GENERATED_(5EED#1)", "the blank reference resolves to the genuinely blank block");
    let target = d.block(&ins.block).expect("the resolved block");
    assert!(target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.x == 2.0)), "the blank block's line");
    let explicit = d.block("$TD_AUDIT_GENERATED_(5EED)").expect("the explicit block");
    assert!(explicit.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.x == 1.0)), "the explicit block keeps its line");
}

/// The same collision through the BLOCK_RECORD path: a blank record indexed
/// under the generated name must not hand that name to its blank block when an
/// explicit block already carries it.
#[test]
fn explicit_generated_name_survives_a_blank_record_with_the_same_handle() {
    let block = |handle: &str, owner: &str, name: &str, x: i32| {
        format!(
            "0\nBLOCK\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n{name}\n70\n0\n10\n0\n20\n0\n30\n0\n\
             0\nLINE\n5\n{handle}L\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{x}\n20\n0\n30\n0\n11\n{x}\n21\n1\n31\n0\n\
             0\nENDBLK\n5\n{handle}E\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n0\nBLOCK_RECORD\n5\n5EED\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n\n340\n0\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n{}{}0\nENDSEC\n0\nEOF\n",
        block("B1", "9999", "$TD_AUDIT_GENERATED_(5EED)", 1),
        block("B2", "5EED", "", 2),
    );
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let line_x = |n: &str| {
        d.block(n).and_then(|b| {
            b.entities.iter().find_map(|e| match &e.kind {
                EntityKind::Line(l) => Some(l.a.x),
                _ => None,
            })
        })
    };
    assert_eq!(line_x("$TD_AUDIT_GENERATED_(5EED)"), Some(1.0), "the explicit block keeps its name and line");
    assert_eq!(line_x("$TD_AUDIT_GENERATED_(5EED#1)"), Some(2.0), "the blank block takes the next variant");
}

/// A dimension still linked to its *D1 picture does not reuse that name when a
/// layout holds it: the picture is allocated fresh (*D2) and *D1 is the layout's.
#[test]
fn dimension_picture_reuse_avoids_a_layouts_preserved_name() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*D1".into());
    d.layouts.push(second);
    let mut picture = cadcraft_doc::Block::new("*D1");
    picture.base = cadcraft_doc::geom::Vec3::new(3.0, 4.0, 0.0);
    picture.description = "pic".into();
    picture.units = 4;
    picture.explodable = false;
    picture.scale_uniformly = true;
    picture.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x777),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(picture.name.clone(), std::sync::Arc::new(picture));
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D1".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let named = |n: &str| text.lines().filter(|l| l.trim() == n).count();
    assert_eq!(named("*D1"), 3, "only the layout's *D1 record, marker and end: {text}");
    assert!(text.lines().any(|l| l.trim() == "*D2"), "the dimension picture took a fresh name");
    // The picture keeps its original contents under the fresh name (renamed, not
    // regenerated): the single line it was read with.
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let pic = r.block("*D2").expect("the renamed picture block");
    assert_eq!(pic.entities.iter().count(), 1, "the picture keeps its one line");
    let line = pic
        .entities
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a, l.b)),
            _ => None,
        })
        .expect("the picture's line");
    assert_eq!((line.0.x, line.0.y, line.1.x, line.1.y), (0.0, 0.0, 1.0, 0.0), "the picture's own geometry, not regenerated dimension linework");
    assert_eq!((pic.base.x, pic.base.y), (3.0, 4.0), "the picture's base point survives the rename");
    assert_eq!(pic.description, "pic", "the picture's description survives the rename");
    assert_eq!((pic.units, pic.explodable, pic.scale_uniformly), (4, false, true), "the picture's record properties survive the rename");
    // And on a second save (ordinary reuse of the renamed picture).
    let text2 = write_dxf(&r);
    let r2 = read_dxf(text2.as_bytes()).expect("reopen again");
    let pic2 = r2.block("*D2").expect("the picture block after the second save");
    assert_eq!((pic2.base.x, pic2.base.y), (3.0, 4.0), "base point preserved on subsequent saves");
    assert_eq!(pic2.description, "pic", "description preserved on subsequent saves");
    assert_eq!((pic2.units, pic2.explodable, pic2.scale_uniformly), (4, false, true), "record properties preserved on subsequent saves");
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert!(second.entities.is_empty(), "nothing routed into Second");
}

/// An arrow request naming a user block that a layout also holds does not reuse
/// the user block under the layout's name: the arrow takes the variant (_DOT_).
#[test]
fn arrow_reuse_avoids_a_layouts_preserved_name() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    let mut user = cadcraft_doc::Block::new("_DOT");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x778),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    d.dim_styles.first_mut().unwrap().arrow_block = "_DOT".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let named = |n: &str| text.lines().filter(|l| l.trim() == n).count();
    assert_eq!(named("_DOT_"), 3, "one arrow variant definition (record, marker, end)");
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} reads back as Dot");
    // The user's custom _DOT geometry survives under the variant name instead
    // of being replaced by the standard Dot arrowhead.
    let custom = r.block("_DOT_").expect("the renamed user block");
    assert!(
        custom.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.x == 0.0 && l.a.y == 0.0 && l.b.x == 1.0 && l.b.y == 0.0)),
        "custom arrow line kept: {:?}",
        custom.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
}

/// When `_DOT_` is itself already a user block, the reserved `_DOT` renames to
/// `_DOT__` — and the arrow must point at that renamed block, not at the
/// pre-existing `_DOT_`.
#[test]
fn arrow_target_is_the_renamed_block_when_the_variant_name_is_taken() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    let user = |name: &str, handle: u64, len: f64| {
        let mut b = cadcraft_doc::Block::new(name);
        b.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(handle),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(len, 0.0, 0.0) }),
        ));
        std::sync::Arc::new(b)
    };
    d.blocks.insert("_DOT".into(), user("_DOT", 0x780, 2.0));
    d.blocks.insert("_DOT_".into(), user("_DOT_", 0x781, 3.0));
    d.dim_styles.first_mut().unwrap().arrow_block = "_DOT".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    let target = r.block(arrow).expect("the arrow's target block");
    assert!(
        target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 2.0)),
        "arrow {arrow:?} points at the renamed custom block, not the pre-existing _DOT_: {:?}",
        target.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
}

/// The canonical request spelling (`Dot`, no underscore) also resolves to the
/// renamed block, not to whatever occupies the canonical variant slot.
#[test]
fn arrow_target_is_the_renamed_block_for_a_canonical_request() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    let user = |name: &str, handle: u64, len: f64| {
        let mut b = cadcraft_doc::Block::new(name);
        b.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(handle),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(len, 0.0, 0.0) }),
        ));
        std::sync::Arc::new(b)
    };
    d.blocks.insert("_DOT".into(), user("_DOT", 0x782, 2.0));
    d.blocks.insert("_DOT_".into(), user("_DOT_", 0x783, 3.0));
    d.dim_styles.first_mut().unwrap().arrow_block = "Dot".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} reads back as Dot");
    let target = r.block(arrow).expect("the arrow's target block");
    assert!(
        target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 2.0)),
        "arrow {arrow:?} points at the renamed custom block: {:?}",
        target.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
}

/// When a layout reserves `_DOT` and no user `_DOT` exists, a `Dot` arrow must
/// not reuse an unrelated user block named `_DOT_` as its geometry: suffixed
/// variants fall through to the generated standard definition (`_DOT__` here,
/// since `_DOT_` is the user's).
#[test]
fn dot_arrow_does_not_reuse_an_unrelated_variant_user_block() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT".into());
    d.layouts.push(third);
    let mut user_block = cadcraft_doc::Block::new("_DOT_");
    user_block.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x784),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(3.0, 0.0, 0.0) }),
    ));
    d.blocks.insert("_DOT_".into(), std::sync::Arc::new(user_block));
    d.dim_styles.first_mut().unwrap().arrow_block = "_DOT".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} reads back as Dot");
    let target = r.block(arrow).expect("the arrow's target block");
    assert!(
        !target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 3.0)),
        "arrow {arrow:?} does not reuse the unrelated user _DOT_ block: {:?}",
        target.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    let user_kept = r.block("_DOT_").expect("the user's own block survives");
    assert!(user_kept.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 3.0)), "the user block keeps its geometry");
}

/// Unknown entities of a renamed user block are planned into the renamed
/// block (its BLOCK_RECORD owner and ENDBLK), not into the layout block that
/// holds the original name.
#[test]
fn renamed_user_blocks_unknown_entities_follow_the_rename() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x788),
        EntityKind::Unknown(cadcraft_doc::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![
                cadcraft_doc::RawTag { code: 5, value: "788".into() },
                cadcraft_doc::RawTag { code: 330, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbEntity".into() },
                cadcraft_doc::RawTag { code: 8, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbOle2Frame".into() },
            ],
            graphics: Vec::new(),
        }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let renamed = r.block("B1").expect("the renamed user block");
    assert!(
        renamed.entities.iter().any(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "OLE2FRAME")),
        "the unknown entity lands in the renamed block: {:?}",
        renamed.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert!(second.entities.is_empty(), "nothing routed into Second");
}

/// An arrowhead block is not allocated under the name of a dimension picture: a
/// layout holds `_DOT`, so the style's `_DOT` arrow takes the next variant, which
/// the linked picture `_DOT_` already holds, and goes on to `_DOT__`.
#[test]
fn arrow_allocation_avoids_a_dimension_pictures_name() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("_DOT".into());
    d.layouts.push(second);
    let mut picture = cadcraft_doc::Block::new("_DOT_");
    picture.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x777),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(picture.name.clone(), std::sync::Arc::new(picture));
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("_DOT_".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    d.dim_styles.iter_mut().for_each(|s| s.arrow_block = "_DOT".into());
    let text = write_dxf(&d);
    let records = text.lines().map(str::trim).collect::<Vec<_>>();
    let block_records = |name: &str| {
        records
            .iter()
            .enumerate()
            .filter(|(i, l)| **l == "BLOCK_RECORD" && records.get(i + 1..i + 14).is_some_and(|w| w.windows(2).any(|p| p[0] == "2" && p[1] == name)))
            .count()
    };
    assert_eq!(block_records("_DOT_"), 1, "one record for the picture: {text}");
    assert_eq!(block_records("_DOT__"), 1, "the arrowhead took the next variant");
    assert_eq!(block_records("_DOT"), 1, "the layout's record");
}

/// A layout without a stored name never takes the numbered name a later layout
/// stored: the stored names are reserved before the fallbacks are allocated.
#[test]
fn fallback_layout_names_stay_clear_of_later_stored_names() {
    let a = cadcraft_doc::Layout::new("A", 2);
    let mut b = cadcraft_doc::Layout::new("B", 3);
    b.block_name = Some("*Paper_Space0".into());
    let mut c = cadcraft_doc::Layout::new("C", 4);
    c.block_name = Some("*PAPER_SPACE0".into());
    let active = cadcraft_doc::Layout::new("Active", 1);
    let names = cadcraft_doc::Layout::block_record_names(&[&active, &a, &b, &c]);
    assert_eq!(names, ["*Paper_Space", "*Paper_Space1", "*Paper_Space0", "*Paper_Space2"]);
    // Without a stored name anywhere, the layout-order names are unchanged.
    let plain = cadcraft_doc::Layout::new("P", 5);
    assert_eq!(cadcraft_doc::Layout::block_record_names(&[&active, &a, &plain]), ["*Paper_Space", "*Paper_Space0", "*Paper_Space1"]);
}

/// Unknown entities of a layout that keeps a name a user block also had stay in
/// that layout: the renamed block's source role does not take over the layout
/// record's own owner handle.
#[test]
fn layout_unknown_entities_keep_their_layout_owner_when_a_user_block_renames() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    second.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x788),
        EntityKind::Unknown(cadcraft_doc::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![
                cadcraft_doc::RawTag { code: 5, value: "788".into() },
                cadcraft_doc::RawTag { code: 330, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbEntity".into() },
                cadcraft_doc::RawTag { code: 8, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbOle2Frame".into() },
            ],
            graphics: Vec::new(),
        }),
    ));
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x789),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert!(
        second.entities.iter().any(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "OLE2FRAME")),
        "the unknown entity stays in its layout: {:?}",
        second.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    let renamed = r.block("B1").expect("the renamed user block");
    assert!(!renamed.entities.iter().any(|e| matches!(e.kind, EntityKind::Unknown(_))), "nothing unknown in the renamed block");
    // The written owner (330) of the unknown entity is the layout's record `B`, not
    // the renamed block's `B1`.
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let record_handle = |name: &str| {
        let at = (0..lines.len())
            .find(|&i| lines[i] == "BLOCK_RECORD" && lines.get(i + 1..i + 14).is_some_and(|w| w.windows(2).any(|p| p[0] == "2" && p[1] == name)))?;
        lines.get(at + 1..).and_then(|w| w.windows(2).find(|p| p[0] == "5")).map(|p| p[1].to_string())
    };
    let ole = (0..lines.len()).find(|&i| lines[i] == "OLE2FRAME").expect("the unknown entity is written");
    let owner = lines.get(ole + 1..).and_then(|w| w.windows(2).find(|p| p[0] == "330")).map(|p| p[1].to_string());
    assert_eq!(owner, record_handle("B"), "owned by the layout's record");
    assert_ne!(owner, record_handle("B1"), "not by the renamed block's record");
}

/// A renamed user block keeps its foreign BLOCK extras (looked up by source
/// name), and the layout record keeping the original name does not inherit them.
#[test]
fn renamed_user_block_keeps_its_foreign_block_extras() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x789),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    std::sync::Arc::make_mut(&mut d.foreign).records.insert(
        ("BLOCK".into(), "B".into()),
        cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "PAYLOAD".into() }], ..Default::default() },
    );
    let text = write_dxf(&d);
    // The props land on the renamed block's BLOCK marker, not the layout's.
    let record_segment = |name: &str| {
        let lines: Vec<&str> = text.lines().collect();
        let start = (0..lines.len()).find(|&i| {
            lines[i].trim() == "BLOCK" && lines.get(i + 1..i + 14).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == name))
        })?;
        let end = (start + 1..lines.len()).find(|&i| lines[i].trim() == "ENDBLK").map(|i| i + 2).unwrap_or(lines.len());
        Some(lines[start..end].join("\n"))
    };
    let renamed_segment = record_segment("B1").expect("the renamed BLOCK");
    assert!(renamed_segment.contains("PAYLOAD"), "the renamed block keeps its foreign extras:\n{renamed_segment}");
    assert!(!record_segment("B").is_some_and(|s| s.contains("PAYLOAD")), "the layout block does not inherit them");
}

/// Unknown entities of a dimension picture renamed for a layout collision
/// land in the emitted picture block, not in the layout block holding the
/// picture's read name.
#[test]
fn renamed_dimension_picture_keeps_its_unknown_entities() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut picture = cadcraft_doc::Block::new("B");
    picture.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x78A),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    picture.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x78B),
        EntityKind::Unknown(cadcraft_doc::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![
                cadcraft_doc::RawTag { code: 5, value: "78B".into() },
                cadcraft_doc::RawTag { code: 330, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbEntity".into() },
                cadcraft_doc::RawTag { code: 8, value: "0".into() },
                cadcraft_doc::RawTag { code: 100, value: "AcDbOle2Frame".into() },
            ],
            graphics: Vec::new(),
        }),
    ));
    d.blocks.insert(picture.name.clone(), std::sync::Arc::new(picture));
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("B".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let dm = r
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm),
            _ => None,
        })
        .expect("the dimension");
    let pic_name = dm.block.clone().expect("the picture name");
    assert_ne!(pic_name, "B", "the picture was renamed");
    let pic = r.block(&pic_name).expect("the emitted picture block");
    assert!(
        pic.entities.iter().any(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "OLE2FRAME")),
        "the unknown entity is in the emitted picture {pic_name:?}: {:?}",
        pic.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert!(second.entities.is_empty(), "nothing routed into Second");
}

/// The rename guard on BLOCK extras must not suppress independent entity
/// extras inside the layout block that kept the original name.
#[test]
fn layout_block_entities_keep_their_foreign_extras_when_a_user_block_renames() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    d.add(
        &Space::Paper("Second".into()),
        Common::default(),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    )
    .unwrap();
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x789),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        foreign.records.insert(
            ("BLOCK".into(), "B".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "PAYLOAD".into() }], ..Default::default() },
        );
        let line_handle = d.layouts.iter().find(|l| l.name == "Second").unwrap().entities.handles()[0];
        foreign.entities.insert(
            line_handle,
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "LAYOUTPAYLOAD".into() }], ..Default::default() },
        );
    }
    let text = write_dxf(&d);
    assert!(text.contains("PAYLOAD"), "the renamed block keeps its BLOCK extras");
    assert!(text.contains("LAYOUTPAYLOAD"), "the layout entity keeps its own extras");
}

/// A dimension picture renamed for a layout collision keeps its foreign
/// BLOCK extras on the emitted picture, not on the layout block.
#[test]
fn renamed_dimension_picture_keeps_its_foreign_block_extras() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut picture = cadcraft_doc::Block::new("B");
    picture.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x78A),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(picture.name.clone(), std::sync::Arc::new(picture));
    std::sync::Arc::make_mut(&mut d.foreign).records.insert(
        ("BLOCK".into(), "B".into()),
        cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "PAYLOAD".into() }], ..Default::default() },
    );
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("B".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let dm = r
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm),
            _ => None,
        })
        .expect("the dimension");
    let pic_name = dm.block.clone().expect("the picture name");
    let block_segment = |name: &str| {
        let lines: Vec<&str> = text.lines().collect();
        let start = (0..lines.len()).find(|&i| {
            lines[i].trim() == "BLOCK" && lines.get(i + 1..i + 14).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == name))
        })?;
        let end = (start + 1..lines.len()).find(|&i| lines[i].trim() == "ENDBLK").map(|i| i + 2).unwrap_or(lines.len());
        Some(lines[start..end].join("\n"))
    };
    let pic_segment = block_segment(&pic_name).expect("the emitted picture BLOCK");
    assert!(pic_segment.contains("PAYLOAD"), "the emitted picture {pic_name:?} keeps its foreign extras:\n{pic_segment}");
    assert!(!block_segment("B").is_some_and(|s| s.contains("PAYLOAD")), "the layout block does not inherit them");
}

/// An array whose source block was renamed for a layout collision serializes
/// the renamed source (and replaced-item blocks) in its array parameters, so
/// ARRAYEDIT reset still finds the source after reopen.
#[test]
fn renamed_array_source_is_remapped_in_array_xdata() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x78C),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    let mut array_block = cadcraft_doc::Block::new("*U1");
    array_block.array = Some(cadcraft_doc::ArrayParams {
        source: "B".into(),
        kind: cadcraft_doc::ArrayKind::Rect(cadcraft_doc::RectArray {
            cols: 1,
            rows: 1,
            col_spacing: 5.0,
            row_spacing: 5.0,
            axis_angle: 0.0,
            row_elevation: 0.0,
        }),
        levels: 1,
        level_spacing: 0.0,
        replaced: vec![cadcraft_doc::ReplacedItem { i: 0, j: 0, level: 0, block: "B".into() }],
        editing: None,
    });
    array_block.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x78D),
        EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), ..Default::default() }),
    ));
    d.blocks.insert(array_block.name.clone(), std::sync::Arc::new(array_block));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "*U1".into(), ..Default::default() })).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let array = r.block("*U1").expect("the array block").array.clone().expect("array parameters survive");
    assert_eq!(array.source, "B1", "the stored source follows the rename");
    assert_eq!(array.replaced.first().map(|i| i.block.as_str()), Some("B1"), "replaced items follow too");
}

/// A renamed user block's BLOCK_RECORD foreign extras (xdata/props keyed by
/// the source name) land on the emitted record, not on the layout record
/// that kept the original name.
#[test]
fn renamed_block_record_keeps_its_foreign_extras() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x792),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    std::sync::Arc::make_mut(&mut d.foreign).records.insert(
        ("BLOCK_RECORD".into(), "B".into()),
        cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "PAYLOAD".into() }], ..Default::default() },
    );
    let text = write_dxf(&d);
    // The written BLOCK_RECORD segments, by their group-2 name.
    let lines: Vec<&str> = text.lines().collect();
    let segment = |name: &str| {
        let at = (0..lines.len())
            .find(|&i| {
                lines[i].trim() == "BLOCK_RECORD"
                    && lines.get(i + 1..i + 20).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == name))
            })
            .unwrap_or_else(|| panic!("no BLOCK_RECORD {name}"));
        let end = (at + 2..lines.len())
            .find(|&j| lines[j].trim() == "0" && lines.get(j + 1).is_some_and(|v| !v.trim().is_empty() && v.trim().parse::<f64>().is_err()))
            .unwrap_or(lines.len());
        lines[at..end].join("\n")
    };
    assert!(segment("B1").contains("PAYLOAD"), "the renamed B1 record keeps its extras:\n{}", segment("B1"));
    assert!(!segment("B").contains("PAYLOAD"), "the layout's B record does not inherit them:\n{}", segment("B"));
}

/// An active layout whose stored block-record name is not `*Paper_Space` is
/// written under `*Paper_Space`; its own foreign BLOCK and BLOCK_RECORD extras
/// follow the layout to that written name.
#[test]
fn active_layout_with_stored_source_name_keeps_its_source_extras() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("SheetSource".into());
    {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        foreign.records.insert(
            ("BLOCK_RECORD".into(), "SHEETSOURCE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "RECORDPAYLOAD".into() }], ..Default::default() },
        );
        foreign.records.insert(
            ("BLOCK".into(), "SHEETSOURCE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "BLOCKPAYLOAD".into() }], ..Default::default() },
        );
    }
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    let record_at = lines
        .windows(2)
        .position(|w| w[0].trim() == "0" && w[1].trim() == "BLOCK_RECORD")
        .and_then(|at| {
            (at..lines.len()).find(|&i| {
                lines[i].trim() == "BLOCK_RECORD"
                    && lines.get(i + 1..i + 20).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == "*Paper_Space"))
            })
        })
        .expect("the BLOCK_RECORD *Paper_Space");
    let record = lines[record_at..(record_at + 40).min(lines.len())].join("\n");
    assert!(record.contains("RECORDPAYLOAD"), "the layout BLOCK_RECORD keeps its source extras:\n{record}");
    let block_at = (0..lines.len())
        .find(|&i| {
            lines[i].trim() == "BLOCK"
                && lines.get(i + 1..i + 24).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == "*Paper_Space"))
        })
        .expect("the BLOCK *Paper_Space");
    let block = lines[block_at..(block_at + 40).min(lines.len())].join("\n");
    assert!(block.contains("BLOCKPAYLOAD"), "the layout BLOCK keeps its source extras:\n{block}");
}

/// When a layout takes the name of a user block (the user block is renamed
/// away), each record keeps its own foreign extras: the layout its source-name
/// extras, the renamed user block its own.
#[test]
fn layout_keeping_a_user_blocks_name_keeps_its_own_source_extras() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("LayoutSource".into());
    let mut user = cadcraft_doc::Block::new("*Paper_Space");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x795),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        foreign.records.insert(
            ("BLOCK_RECORD".into(), "LAYOUTSOURCE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "LAYOUTRECORD".into() }], ..Default::default() },
        );
        foreign.records.insert(
            ("BLOCK".into(), "LAYOUTSOURCE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "LAYOUTBLOCK".into() }], ..Default::default() },
        );
        foreign.records.insert(
            ("BLOCK_RECORD".into(), "*PAPER_SPACE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "USERRECORD".into() }], ..Default::default() },
        );
        foreign.records.insert(
            ("BLOCK".into(), "*PAPER_SPACE".into()),
            cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 300, value: "USERBLOCK".into() }], ..Default::default() },
        );
    }
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    let segment = |kind: &str, name: &str| -> String {
        let at = (0..lines.len())
            .find(|&i| {
                lines[i].trim() == kind && lines.get(i + 1..i + 24).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == name))
            })
            .unwrap_or_else(|| panic!("no {kind} {name}"));
        let end = (at + 2..lines.len())
            .find(|&j| lines[j].trim() == "0" && lines.get(j + 1).is_some_and(|v| !v.trim().is_empty() && v.trim().parse::<f64>().is_err()))
            .map(|j| lines.len().min(j))
            .unwrap_or(lines.len());
        lines[at..end.min(at + 60)].join("\n")
    };
    assert!(segment("BLOCK_RECORD", "*Paper_Space").contains("LAYOUTRECORD"), "layout record keeps its source extras");
    assert!(!segment("BLOCK_RECORD", "*Paper_Space").contains("USERRECORD"), "layout record does not inherit the user block's extras");
    assert!(segment("BLOCK_RECORD", "*Paper_Space1").contains("USERRECORD"), "renamed user record keeps its extras");
    assert!(!segment("BLOCK_RECORD", "*Paper_Space1").contains("LAYOUTRECORD"), "renamed user record does not inherit the layout's extras");
    assert!(segment("BLOCK", "*Paper_Space").contains("LAYOUTBLOCK"), "layout BLOCK keeps its source extras");
    assert!(!segment("BLOCK", "*Paper_Space").contains("USERBLOCK"), "layout BLOCK does not inherit the user block's extras");
    assert!(segment("BLOCK", "*Paper_Space1").contains("USERBLOCK"), "renamed user BLOCK keeps its extras");
    assert!(!segment("BLOCK", "*Paper_Space1").contains("LAYOUTBLOCK"), "renamed user BLOCK does not inherit the layout's extras");
}

/// A retained pointer to a renamed layout's source BLOCK_RECORD role resolves
/// to the written layout record.
#[test]
fn retained_references_follow_a_renamed_layout_record() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("SheetSource".into());
    let layout_name = d.layouts[0].name.clone();
    d.add(
        &Space::Paper(layout_name),
        Common::default(),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    )
    .unwrap();
    let line_handle = d.layouts[0].entities.handles()[0];
    {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        foreign.targets.insert(cadcraft_doc::Handle(0x14), ("BLOCK_RECORD".into(), "SHEETSOURCE".into()));
        foreign
            .entities
            .insert(line_handle, cadcraft_doc::foreign::ForeignExtra { props: vec![RawTag { code: 330, value: "14".into() }], ..Default::default() });
    }
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    let record_handle = {
        let at = (0..lines.len())
            .find(|&i| {
                lines[i].trim() == "BLOCK_RECORD"
                    && lines.get(i + 1..i + 20).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == "*Paper_Space"))
            })
            .expect("the BLOCK_RECORD *Paper_Space");
        (at + 1..at + 12).find(|&j| lines[j].trim() == "5").map(|j| lines[j + 1].trim().to_string()).expect("record handle")
    };
    let line_at = (0..lines.len()).find(|&i| lines[i].trim() == "LINE").expect("the layout line");
    let entity_at = line_at + lines[line_at..].iter().position(|l| l.trim() == "AcDbEntity").expect("AcDbEntity");
    let pointer = (entity_at..entity_at + 8)
        .find(|&j| lines[j].trim() == "330")
        .map(|j| lines[j + 1].trim().to_string())
        .expect("the kept extra's pointer group");
    assert_eq!(pointer, record_handle, "the retained pointer resolves to the written layout record");
}

/// A paper layout whose stored block name is `*Model_Space` (caller-set
/// through the public API) must not duplicate the model space record: the
/// allocator reserves that name and numbers the layout instead.
#[test]
fn model_space_name_on_a_paper_layout_is_reserved_for_model_space() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*Model_Space".into());
    d.layouts.push(second);
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    let record_names: Vec<String> = (0..lines.len())
        .filter(|&i| lines[i].trim() == "BLOCK_RECORD")
        .filter_map(|i| lines.get(i + 1..i + 12).and_then(|w| w.windows(2).find(|p| p[0].trim() == "2").map(|p| p[1].trim().to_string())))
        .collect();
    assert_eq!(record_names.iter().filter(|n| n.eq_ignore_ascii_case("*Model_Space")).count(), 1, "exactly one model space record: {record_names:?}");
    assert!(record_names.iter().any(|n| n.eq_ignore_ascii_case("*Paper_Space0")), "the layout takes the numbered fallback: {record_names:?}");
}

/// A retained pointer to a renamed user block's record keeps pointing at that
/// block (under its new name), not at the layout's record that took the
/// original name: the pointer rides in a kept entity extra on an entity
/// inside the renamed block.
#[test]
fn retained_references_follow_a_renamed_block_record() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x791),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        // The source file's BLOCK_RECORD handle for the user block, and a kept
        // extra on the block's line that points at it (330, as read).
        foreign.targets.insert(cadcraft_doc::Handle(0x12), ("BLOCK_RECORD".into(), "B".into()));
        foreign.targets.insert(cadcraft_doc::Handle(0x13), ("ENDBLK".into(), "B".into()));
        foreign.entities.insert(
            cadcraft_doc::Handle(0x791),
            cadcraft_doc::foreign::ForeignExtra {
                props: vec![RawTag { code: 330, value: "12".into() }, RawTag { code: 331, value: "13".into() }],
                ..Default::default()
            },
        );
    }
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    let record_handle = |name: &str| {
        let at = (0..lines.len())
            .find(|&i| {
                lines[i].trim() == "BLOCK_RECORD"
                    && lines.get(i + 1..i + 12).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == name))
            })
            .unwrap_or_else(|| panic!("no BLOCK_RECORD {name}"));
        (at + 1..at + 12).find(|&j| lines[j].trim() == "5").map(|j| lines[j + 1].trim().to_string()).expect("record handle")
    };
    // The kept extra's remapped pointer: the 330 group written into the LINE's
    // AcDbEntity groups inside the renamed B1 block.
    let block_at = (0..lines.len())
        .find(|&i| {
            lines[i].trim() == "BLOCK" && lines.get(i + 1..i + 14).is_some_and(|w| w.windows(2).any(|p| p[0].trim() == "2" && p[1].trim() == "B1"))
        })
        .expect("the renamed B1 BLOCK");
    let line_at = block_at + lines[block_at..].iter().position(|l| l.trim() == "LINE").expect("the block's LINE");
    let entity_at = line_at + lines[line_at..].iter().position(|l| l.trim() == "AcDbEntity").expect("the line's AcDbEntity group");
    let pointer = (entity_at..entity_at + 8)
        .find(|&j| lines[j].trim() == "330")
        .map(|j| lines[j + 1].trim().to_string())
        .expect("the kept extra's pointer group");
    assert_eq!(pointer, record_handle("B1"), "the retained pointer resolves to the renamed block's record");
    assert_ne!(pointer, record_handle("B"), "and not to the layout's record");
    // The same for a pointer to the source ENDBLK (identity role ("ENDBLK", "B")).
    let endblk_at = line_at + lines[line_at..].iter().position(|l| l.trim() == "ENDBLK").expect("the block's ENDBLK");
    let endblk_handle =
        (endblk_at + 1..endblk_at + 8).find(|&j| lines[j].trim() == "5").map(|j| lines[j + 1].trim().to_string()).expect("the ENDBLK handle");
    let endblk_pointer = (entity_at..entity_at + 10)
        .find(|&j| lines[j].trim() == "331")
        .map(|j| lines[j + 1].trim().to_string())
        .expect("the kept extra's ENDBLK pointer group");
    assert_eq!(endblk_pointer, endblk_handle, "the retained ENDBLK pointer resolves to the renamed block's ENDBLK");
}

/// A multileader whose content block was renamed for a layout collision keeps
/// its block handle (group 341) pointing at the renamed record, so the
/// content survives the round trip.
#[test]
fn renamed_mleader_block_keeps_its_handle() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x787),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    let m = cadcraft_doc::MLeader {
        leaders: vec![vec![cadcraft_doc::geom::Vec3::ZERO, cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0)]],
        landing: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(cadcraft_doc::Insert {
            block: "B".into(),
            insert: cadcraft_doc::geom::Vec3::new(11.0, 0.0, 0.0),
            scale: cadcraft_doc::geom::Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
        underline: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    let bytes = cadcraft_io::write(&d, "a.dxf").unwrap();
    let r = cadcraft_io::read(&bytes, "a.dxf").unwrap();
    let ml = r
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::MLeader(m) => Some(m),
            _ => None,
        })
        .expect("the multileader");
    let content = ml.block.as_ref().expect("the multileader keeps its block content");
    assert_eq!(content.block, "B1", "content points at the renamed block");
    assert!(
        r.block("B1").is_some_and(|b| b.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 1.0))),
        "the content block's geometry kept"
    );
}

/// A 255-byte arrow name of underscores renames by variants of its core, so
/// the result still parses as the same arrowhead instead of truncating into
/// a different identity.
#[test]
fn long_arrow_names_rename_by_core_variants() {
    let long = format!("_DOT{}", "_".repeat(251));
    assert_eq!(long.len(), 255);
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some(long.clone());
    d.layouts.push(third);
    let mut user = cadcraft_doc::Block::new(&long);
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x784),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(2.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(long.clone(), std::sync::Arc::new(user));
    d.dim_styles.first_mut().unwrap().arrow_block = long.clone();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} still reads back as Dot");
    let target = r.block(arrow).expect("the arrow's target block");
    assert!(
        target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 2.0)),
        "the custom geometry survives under {arrow:?}: {:?}",
        target.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
}

/// The canonical lookup keys on the canonical name itself: with `_DOT_`
/// layout-held (so a user `_DOT_` renamed to `_DOT__`), a `Dot` request still
/// resolves to the plain `_DOT` user block, not the renamed variant.
#[test]
fn arrow_canonical_request_skips_unrelated_renamed_same_kind_blocks() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut third = cadcraft_doc::Layout::new("Third", 3);
    third.block_name = Some("_DOT_".into());
    d.layouts.push(third);
    let user = |name: &str, handle: u64, len: f64| {
        let mut b = cadcraft_doc::Block::new(name);
        b.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(handle),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(len, 0.0, 0.0) }),
        ));
        std::sync::Arc::new(b)
    };
    d.blocks.insert("_DOT".into(), user("_DOT", 0x785, 2.0));
    d.blocks.insert("_DOT_".into(), user("_DOT_", 0x786, 3.0));
    d.dim_styles.first_mut().unwrap().arrow_block = "Dot".into();
    let dim = cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let arrow = r.dim_styles.first().map(|s| s.arrow_block.as_str()).unwrap_or("");
    assert_eq!(cadcraft_render::Arrowhead::parse(arrow), cadcraft_render::Arrowhead::Dot, "arrow {arrow:?} reads back as Dot");
    let target = r.block(arrow).expect("the arrow's target block");
    assert!(
        target.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 2.0)),
        "arrow {arrow:?} points at the plain _DOT user block: {:?}",
        target.entities.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
}

/// Generated dimension names reserve renamed user-block output names too: a
/// user `*D1` under a `*D1` layout renames to `*D11`, and the tenth fresh
/// dimension must not also allocate `*D11`.
#[test]
fn generated_dimension_names_avoid_renamed_user_blocks() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("*D1".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("*D1");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x77A),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "*D1".into(), insert: cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    let dim = || cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
        defpt: cadcraft_doc::geom::Vec3::new(20.0, 10.0, 0.0),
        text_mid: cadcraft_doc::geom::Vec3::ZERO,
        p13: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0),
        p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
        p15: cadcraft_doc::geom::Vec3::ZERO,
        p16: cadcraft_doc::geom::Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: cadcraft_doc::geom::Vec3::ZERO,
    };
    for _ in 0..10 {
        d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim())).unwrap();
    }
    let text = write_dxf(&d);
    let named = |n: &str| text.lines().filter(|l| l.trim() == n).count();
    // 4 = the renamed user block's record, marker and end, plus the INSERT reference.
    assert_eq!(named("*D11"), 4, "only the renamed user block defines *D11: {text}");
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let renamed = r.block("*D11").expect("the renamed user block");
    assert!(renamed.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 1.0)), "the user geometry kept");
    assert_eq!(r.model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).count(), 10, "all ten dimensions kept");
}

/// An xref block renamed at write time (its name is a layout's) keeps its
/// external reference path and flags on the renamed record; the layout's own
/// record stays a plain layout block.
#[test]
fn renamed_xref_block_keeps_its_reference() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut xref = cadcraft_doc::Block::new("B");
    xref.xref_path = Some("parts.dxf".into());
    xref.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x77B),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(xref.name.clone(), std::sync::Arc::new(xref));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), insert: cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let renamed = r.block("B1").expect("the renamed xref block");
    assert_eq!(renamed.xref_path.as_deref(), Some("parts.dxf"), "the xref path lands on the renamed block");
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert_eq!(second.block_name.as_deref(), Some("B"));
    assert!(second.entities.is_empty(), "nothing routed into Second");
}

/// A renamed user block's generated name fits the 255-byte block-name limit
/// even when the colliding name is already at it.
#[test]
fn renamed_user_block_names_fit_the_block_name_limit() {
    let long = "B".repeat(255);
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some(long.clone());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new(&long);
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x77C),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: long.clone(), insert: cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let ins = r
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the INSERT");
    assert!(ins.block.len() <= 255 && ins.block != long, "renamed within the limit: {} bytes", ins.block.len());
    assert!(r.block(&ins.block).is_some(), "the renamed block exists");
    assert!(r.layouts.iter().find(|l| l.name == "Second").unwrap().entities.is_empty());
}

/// A user block carrying a layout's stored name is renamed at write time (and
/// its INSERTs with it), so the file holds one definition under the layout
/// name (the layout's) and the user's geometry under the fresh name.
#[test]
fn user_block_under_a_layout_name_is_renamed_with_its_references() {
    let mut d = Drawing::new_metric();
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    d.layouts.push(second);
    let mut user = cadcraft_doc::Block::new("B");
    user.entities.push(cadcraft_doc::Entity::new(
        cadcraft_doc::Handle(0x779),
        EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
    ));
    d.blocks.insert(user.name.clone(), std::sync::Arc::new(user));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), insert: cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0), ..Default::default() }),
    )
    .unwrap();
    let text = write_dxf(&d);
    let r = read_dxf(text.as_bytes()).expect("reopen");
    let ins = r
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("the INSERT");
    assert_ne!(ins.block, "B", "the reference follows the rename");
    let renamed = r.block(&ins.block).expect("the renamed user block");
    assert!(renamed.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.x == 1.0)), "the user geometry kept");
    let second = r.layouts.iter().find(|l| l.name == "Second").expect("the Second layout");
    assert!(second.entities.is_empty(), "nothing routed into Second: {text}");
}

/// An unchanged read empty ATTDEF keeps its stored point on save even when it sits
/// at its alignment point: the tag-based baseline applies only to changed or
/// in-session definitions, not to an untouched read one.
#[test]
fn unchanged_empty_attdef_keeps_its_stored_point() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\nB1\n330\n0\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\nTESTBLK\n70\n0\n10\n0\n20\n0\n30\n0\n\
0\nATTDEF\n5\nA1\n330\nB1\n100\nAcDbEntity\n8\n0\n100\nAcDbText\n8\n0\n10\n0\n20\n3\n30\n0\n40\n1.0\n1\n\n2\nLONGTAG\n70\n0\n72\n1\n73\n0\n11\n0\n21\n3\n31\n0\n50\n0\n71\n0\n\
0\nENDBLK\n5\nB2\n330\nB1\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockEnd\n\
0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let text = write_dxf(&d);
    let pairs: Vec<&str> = text.lines().map(str::trim).collect();
    let at = pairs.iter().position(|l| *l == "ATTDEF").expect("ATTDEF record");
    let gx: f64 = pairs[at..].windows(2).find(|w| w[0] == "10").and_then(|w| w[1].parse().ok()).expect("group 10");
    assert_eq!(gx, 0.0, "stored point preserved, not shifted by half the tag width");
}
