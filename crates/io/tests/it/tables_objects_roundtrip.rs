//! DXF save → reopen keeps table and object-section data: complex linetype elements,
//! multileader styles, layout page setups, named views, UCSs and groups.

use cadcraft_doc::geom::{Vec2, Vec3};
use cadcraft_doc::{
    Common, DashElement, Drawing, EntityKind, Group, Line, Linetype, MLeaderStyle, NamedView, Space, TableStyle, TextStyle, Ucs, library,
};
use cadcraft_io::{read_dxf, write_dxf};

fn round_trip(d: &Drawing) -> Drawing {
    read_dxf(write_dxf(d).as_bytes()).expect("reopen")
}

#[test]
fn linetype_text_and_shape_elements_round_trip() {
    let mut d = Drawing::new_imperial();
    let fence = library::standard_linetypes().into_iter().find(|l| l.name == "FENCELINE1").expect("FENCELINE1");
    d.linetypes.push(fence.clone());
    let gas = Linetype {
        name: "GAS".into(),
        description: "Gas line ----GAS----".into(),
        pattern: vec![
            DashElement::dash(0.5),
            DashElement {
                text: Some("GAS".into()),
                style: Some("Standard".into()),
                scale: 0.1,
                rotation: 0.25,
                offset: Vec2::new(-0.1, -0.05),
                ..DashElement::dash(-0.2)
            },
        ],
    };
    // A shape from a shape file (not a text style), with an absolute rotation.
    let shape = Linetype {
        name: "BATTING".into(),
        description: String::new(),
        pattern: vec![
            DashElement::dash(0.0001),
            DashElement {
                shape: Some(132),
                style: Some("ltypeshp.shx".into()),
                scale: 0.2,
                rotation: 1.5,
                absolute: true,
                offset: Vec2::new(0.0, 0.1),
                ..DashElement::dash(-0.3)
            },
        ],
    };
    d.linetypes.extend([gas.clone(), shape.clone()]);
    let dxf = write_dxf(&d);
    // The shape file is written as an unnamed shape style (STYLE flag 1).
    assert!(dxf.contains("ltypeshp.shx"), "no shape style record");
    let r = read_dxf(dxf.as_bytes()).expect("reopen");
    for lt in [&fence, &gas, &shape] {
        assert_eq!(r.linetype(&lt.name), Some(lt), "{}", lt.name);
    }
    // The shape style isn't a text style.
    assert!(r.text_styles.iter().all(|s| !s.name.is_empty()));
}

/// LTYPE group 50, the rotation of an element's text or shape, is in degrees (#2253).
#[test]
fn linetype_element_rotations_are_degrees_in_the_file() {
    const DXF: &str = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLTYPE\n0\nLTYPE\n2\nUP\n73\n2\n49\n0.5\n74\n0\n49\n-0.2\n74\n2\n46\n0.1\n50\n90\n9\nX\n0\nENDTAB\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(DXF.as_bytes()).expect("read");
    let rotation = d.linetype("UP").expect("UP").pattern[1].rotation;
    assert!((rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{rotation}");
    let written = write_dxf(&d);
    let lines: Vec<&str> = written.lines().map(str::trim).collect();
    let groups: Vec<(&str, &str)> = lines.chunks(2).filter_map(|p| Some((*p.first()?, *p.get(1)?))).collect();
    let at = groups.iter().position(|g| *g == ("2", "UP")).expect("UP written");
    let (_, degrees) = groups[at..].iter().find(|g| g.0 == "50").expect("group 50");
    assert!(degrees.parse::<f64>().is_ok_and(|v| (v - 90.0).abs() < 1e-9), "{degrees}");
}

#[test]
fn multileader_styles_and_current_style_round_trip() {
    let mut d = Drawing::new_imperial();
    d.text_styles.push(TextStyle { name: "Slanted".into(), oblique: 0.2, ..TextStyle::default() });
    let callout = MLeaderStyle {
        name: "Callout".into(),
        arrow_size: 2.0,
        text_height: 3.0,
        landing_gap: 1.0,
        dogleg: 5.0,
        text_style: "Slanted".into(),
        annotative: false,
    };
    d.mleader_styles.push(callout);
    d.header.set_str("CMLEADERSTYLE", "Callout");
    let text = write_dxf(&d);
    let tags = craft_dxf::parse(text.as_bytes()).expect("parse written DXF");
    let header = craft_dxf::sections(&tags).into_iter().find(|s| s.name == "HEADER").expect("HEADER");
    assert!(header.tags.iter().all(|t| t.code != 9 || t.str() != "$CMLEADERSTYLE"));
    let r = read_dxf(text.as_bytes()).expect("reopen");
    assert_eq!(r.mleader_styles, d.mleader_styles);
    assert_eq!(r.header.str("CMLEADERSTYLE", ""), "Callout");
}

/// A DWG holds the current table style only in its variable dictionary, which is kept as read: it
/// is read from there, and a later change is written there.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn current_table_style_round_trips_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let reopen = |d: &Drawing| cadcraft_io::read(&cadcraft_io::write(d, "t.dwg").expect("save"), "t.dwg").expect("reopen");
    let mut d = Drawing::new_metric();
    d.table_styles.push(TableStyle { name: "Doors".into(), ..TableStyle::default() });
    d.table_styles.push(TableStyle { name: "Rooms".into(), ..TableStyle::default() });
    d.header.set_str("CTABLESTYLE", "Doors");
    let mut back = reopen(&d);
    assert_eq!(back.header.str("CTABLESTYLE", ""), "Doors");
    back.header.set_str("CTABLESTYLE", "Rooms");
    let back = reopen(&back);
    assert_eq!(back.header.str("CTABLESTYLE", ""), "Rooms");
    // A header an earlier CADCraft wrote comes before the dictionary, which can be older.
    let saved = write_dxf(&back);
    let written = saved.replacen("  9\r\n$CLAYER\r\n", "  9\r\n$CTABLESTYLE\r\n  7\r\nRooms\r\n  9\r\n$CLAYER\r\n", 1);
    assert_ne!(written, saved);
    let var = |style: &str| format!("DictionaryVariables\r\n280\r\n0\r\n  1\r\n{style}\r\n");
    let dxf = written.replace(&var("Rooms"), &var("Doors"));
    assert_ne!(dxf, written);
    for dxf in [dxf.replace("$CTABLESTYLE", "$ctablestyle"), dxf.clone()] {
        assert_eq!(read_dxf(dxf.as_bytes()).expect("reopen").header.str("CTABLESTYLE", ""), "Rooms");
    }
    // A header that names no style of the file leaves it to the dictionary.
    let at = dxf.find("$CTABLESTYLE").expect("header variable");
    for name in ["", "Windows"] {
        let unknown = format!("{}{}", &dxf[..at], dxf[at..].replacen("Rooms", name, 1));
        assert_eq!(read_dxf(unknown.as_bytes()).expect("reopen").header.str("CTABLESTYLE", ""), "Doors", "{name:?}");
    }
}

#[test]
fn current_table_style_round_trips() {
    let mut d = Drawing::new_imperial();
    d.table_styles.push(TableStyle { name: "TS".into(), ..TableStyle::default() });
    d.header.set_str("CTABLESTYLE", "TS");
    let r = round_trip(&d);
    assert_eq!(r.header.str("CTABLESTYLE", ""), "TS");
}

/// #3972: a DXF keeps the current table style in the variable dictionary, not in HEADER, also when
/// the dictionary it was read with had no record for it.
#[test]
fn current_table_style_is_kept_in_the_variable_dictionary() {
    let mut d = Drawing::new_metric();
    d.table_styles.push(TableStyle { name: "Doors".into(), ..TableStyle::default() });
    d.header.set_str("CTABLESTYLE", "Doors");
    let dxf = write_dxf(&d);
    assert!(!dxf.contains("$CTABLESTYLE"));
    assert!(dxf.contains("AcDbDictionaryVar\r\n"), "the record's class is declared");
    let mut back = read_dxf(dxf.as_bytes()).expect("reopen");
    assert_eq!(back.header.str("CTABLESTYLE", ""), "Doors");

    // A dictionary that lists another variable only: it keeps that one and takes the style.
    let foreign = std::sync::Arc::make_mut(&mut back.foreign);
    let listed = foreign.objects.iter_mut().flat_map(|o| o.tags.iter_mut()).find(|t| t.code == 3 && t.value == "CTABLESTYLE");
    listed.expect("entry").value = "OTHERVARIABLE".into();
    let dxf = write_dxf(&back);
    let again = read_dxf(dxf.as_bytes()).expect("reopen");
    assert_eq!(again.header.str("CTABLESTYLE", ""), "Doors");
    assert!(dxf.contains("OTHERVARIABLE"));
    assert_eq!(dxf.matches("\r\nAcDbVariableDictionary\r\n").count(), 1);
}

#[test]
fn layout_page_setup_and_paper_view_round_trip() {
    let mut d = Drawing::new_imperial();
    let first = d.layouts.get_mut(0).expect("Layout1");
    first.page.scale = 0.5;
    first.page.plot_style_table = "monochrome.ctb".into();
    first.page.center = true;
    first.page.plot_area = "extents".into();
    first.view = Some((Vec2::new(5.0, 4.0), 12.0));
    let second = d.layouts.get_mut(1).expect("Layout2");
    second.page.scale_to_fit = true;
    second.page.scale = 0.25;
    second.page.lineweights = false;
    second.page.plot_area = "window".into();
    // The plot origin offset (groups 46, 47) comes back as saved (#3821).
    second.page.plot_offset = [12.5, -3.0];
    second.page.device = "DWG To PDF.pc3".into();
    let r = round_trip(&d);
    for (a, b) in d.layouts.iter().zip(&r.layouts) {
        assert_eq!(a.name, b.name);
        // The groups 44, 45 and 73 the file stored are provenance, not a setting.
        let read = cadcraft_doc::PageSetup {
            file_plot_settings: None,
            file_paper: None,
            file_plot_flags: None,
            file_standard_scale: None,
            ..b.page.clone()
        };
        assert_eq!(a.page, read, "{}", a.name);
        assert_eq!(a.view, b.view, "{}", a.name);
    }
    assert_eq!(r.layouts.len(), d.layouts.len());
}

/// `text` with the value of the one group `code` holding `old` replaced by `new`.
fn set_group(text: &str, code: &str, old: f64, new: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let hits: Vec<usize> =
        (0..lines.len() - 1).filter(|&i| lines[i].trim() == code && lines[i + 1].trim().parse::<f64>().ok() == Some(old)).collect();
    assert_eq!(hits.len(), 1, "group {code} = {old}");
    let mut out = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    out[hits[0] + 1] = new.into();
    out.join("\n") + "\n"
}

/// Whether `text` holds a group `code` whose value is written exactly `raw`.
fn has_raw_group(text: &str, code: &str, raw: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len() - 1).any(|i| lines[i].trim() == code && lines[i + 1].trim() == raw)
}

/// Whether `text` holds a group `code` with the number `value`.
fn has_group(text: &str, code: &str, value: f64) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len() - 1).any(|i| lines[i].trim() == code && lines[i + 1].trim().parse::<f64>().ok() == Some(value))
}

/// A plot offset with one value no plot accepts reads as none, as a pair (not 12.5 and 0), and a
/// setup left alone is written back as the file had it, bad value included (#3821).
#[test]
fn a_plot_offset_pair_with_a_bad_value_reads_as_none_and_is_written_back_unchanged() {
    let mut d = Drawing::new_imperial();
    d.layouts.get_mut(0).expect("Layout1").page.plot_offset = [12.5, 3.25];
    let text = write_dxf(&d);
    let bad = set_group(&text, "47", 3.25, "1e12");
    let r = read_dxf(bad.as_bytes()).expect("reopen");
    assert_eq!(r.layouts[0].page.plot_offset, [0.0, 0.0], "a pair with a bad value is no offset");
    let again = write_dxf(&r);
    assert!(has_group(&again, "46", 12.5) && has_group(&again, "47", 1e12), "the file's own values are kept");
    // A good pair is read whole.
    let good = read_dxf(text.as_bytes()).expect("reopen");
    assert_eq!(good.layouts[0].page.plot_offset, [12.5, 3.25]);
    // A negative value past the limit reads as none too.
    let past_limit = read_dxf(set_group(&text, "46", 12.5, "-1e12").as_bytes()).expect("reopen");
    assert_eq!(past_limit.layouts[0].page.plot_offset, [0.0, 0.0]);
    // A value that is there but is not a finite number drops the pair too, whichever group holds
    // it; an unchanged setup writes the file's own text back.
    for raw in ["nan", "inf", "-inf", "abc"] {
        for code in ["46", "47"] {
            let (old, other) = if code == "46" { (12.5, ("47", 3.25)) } else { (3.25, ("46", 12.5)) };
            let file = set_group(&text, code, old, raw);
            let r = read_dxf(file.as_bytes()).expect("reopen");
            assert_eq!(r.layouts[0].page.plot_offset, [0.0, 0.0], "group {code} = {raw}");
            let again = write_dxf(&r);
            assert!(has_raw_group(&again, code, raw) && has_group(&again, other.0, other.1), "group {code} = {raw} is written back as it was");
        }
    }
    // A changed offset is written whatever the file held, also where one value equals the zero the
    // bad pair read as.
    for file in [&bad, &set_group(&text, "47", 3.25, "nan"), &set_group(&text, "46", 12.5, "inf")] {
        for set in [[5.0, 0.0], [0.0, 3.25], [7.0, 8.0]] {
            let mut r = read_dxf(file.as_bytes()).expect("reopen");
            r.layouts[0].page.plot_offset = set;
            let back = read_dxf(write_dxf(&r).as_bytes()).expect("reopen");
            assert_eq!(back.layouts[0].page.plot_offset, set, "the offset set after reading a bad pair");
        }
    }
}

#[test]
fn named_views_ucss_and_groups_round_trip() {
    let mut d = Drawing::new_imperial();
    let line = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })).expect("line");
    d.views.push(NamedView {
        name: "Front".into(),
        center: Vec2::new(5.0, 5.0),
        height: 20.0,
        width: 30.0,
        layer_state: Some("Plan".into()),
        ..Default::default()
    });
    d.ucss.push(Ucs { name: "Tilted".into(), origin: Vec3::new(1.0, 2.0, 0.0), x_axis: Vec3::new(0.6, 0.8, 0.0), y_axis: Vec3::new(-0.8, 0.6, 0.0) });
    d.groups.push(Group { name: "G1".into(), description: "grp".into(), selectable: false, members: vec![line] });
    // A member that no longer exists is not written.
    let gone = d.new_handle();
    d.groups.push(Group { name: "*A1".into(), description: String::new(), selectable: true, members: vec![line, gone] });
    let r = round_trip(&d);
    assert_eq!(r.views, d.views);
    assert_eq!(r.ucss, d.ucss);
    assert_eq!(r.groups.len(), 2);
    assert_eq!(r.groups.first(), d.groups.first());
    let anon = r.groups.get(1).expect("*A1");
    assert_eq!((anon.name.as_str(), anon.members.as_slice()), ("*A1", [line].as_slice()));
}

/// A minimal file in the shape other programs write: an unnamed shape style, a VIEW, a UCS and a
/// GROUP in ACAD_GROUP. Hostile values (NaN, out-of-range shape numbers, missing groups) are
/// skipped without panicking.
#[test]
fn foreign_and_hostile_tables_objects() {
    let tags: &[(i32, &str)] = &[
        (0, "SECTION"),
        (2, "TABLES"),
        (0, "TABLE"),
        (2, "STYLE"),
        (0, "STYLE"),
        (5, "11"),
        (2, ""),
        (70, "1"),
        (3, "shapes.shx"),
        (0, "ENDTAB"),
        (0, "TABLE"),
        (2, "LTYPE"),
        (0, "LTYPE"),
        (5, "12"),
        (2, "ODD"),
        (73, "3"),
        (49, "0.5"),
        (74, "4"),
        (75, "70000"),
        (340, "11"),
        (46, "nan"),
        (49, "-0.25"),
        (74, "2"),
        (340, "FFFF"),
        (9, "X"),
        (45, "1e400"),
        (0, "ENDTAB"),
        (0, "TABLE"),
        (2, "VIEW"),
        (0, "VIEW"),
        (2, "Top"),
        (40, "10"),
        (41, "16"),
        (10, "3"),
        (20, "4"),
        (0, "VIEW"),
        (2, "Bad"),
        (40, "-1"),
        (41, "nan"),
        (0, "ENDTAB"),
        (0, "TABLE"),
        (2, "UCS"),
        (0, "UCS"),
        (2, "Side"),
        (10, "1"),
        (20, "2"),
        (30, "3"),
        (11, "0"),
        (21, "1"),
        (31, "0"),
        (12, "0"),
        (22, "0"),
        (32, "1"),
        (0, "ENDTAB"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "ENTITIES"),
        (0, "LINE"),
        (5, "2A"),
        (8, "0"),
        (10, "0"),
        (20, "0"),
        (11, "1"),
        (21, "1"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "OBJECTS"),
        (0, "DICTIONARY"),
        (5, "C"),
        (3, "ACAD_GROUP"),
        (350, "D"),
        (3, "ACAD_MLEADERSTYLE"),
        (350, "E"),
        (0, "DICTIONARY"),
        (5, "D"),
        (3, "Doors"),
        (350, "20"),
        (0, "GROUP"),
        (5, "20"),
        (330, "D"),
        (300, "the doors"),
        (70, "0"),
        (71, "1"),
        (340, "2A"),
        (340, "zz"),
        (340, "99"),
        (0, "DICTIONARY"),
        (5, "E"),
        (3, "Odd"),
        (350, "21"),
        (0, "MLEADERSTYLE"),
        (5, "21"),
        (42, "-2"),
        (43, "nan"),
        (45, "-3"),
        (342, "404"),
        (0, "ENDSEC"),
        (0, "EOF"),
    ];
    let dxf: String = tags.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect();
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let odd = d.linetype("ODD").expect("ODD");
    let first = odd.pattern.first().expect("shape element");
    assert_eq!((first.shape, first.style.as_deref()), (Some(0), Some("shapes.shx")));
    assert!(first.scale.is_finite());
    let second = odd.pattern.get(1).expect("text element");
    assert_eq!((second.text.as_deref(), second.style.as_deref()), (Some("X"), None));
    assert_eq!(d.views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Top"]);
    assert_eq!(d.ucss.first().map(|u| u.origin), Some(Vec3::new(1.0, 2.0, 3.0)));
    let g = d.groups.first().expect("group");
    assert_eq!((g.name.as_str(), g.description.as_str(), g.members.len()), ("Doors", "the doors", 1));
    let odd_style = d.mleader_styles.iter().find(|s| s.name == "Odd").expect("mleader style");
    // Unusable values fall back to the defaults (NaN reads as 0).
    assert_eq!(odd_style, &MLeaderStyle { name: "Odd".into(), dogleg: 0.0, ..MLeaderStyle::default() });
    // Saving it again keeps everything readable.
    let again = round_trip(&d);
    assert_eq!(again.groups, d.groups);
    assert_eq!(again.views, d.views);
}

fn soft_insulation_roundtrip(dwg: bool) {
    use cadcraft_render::{Kind, Options, build};
    let mut d = Drawing::new_metric();
    let lt = library::standard_linetypes_for(&d).into_iter().find(|l| l.name == "SOFT_INSULATION_100").unwrap();
    let name = lt.name.clone();
    let length = lt.pattern_length() * 11.7;
    d.linetypes.push(lt);
    d.add(
        &Space::Model,
        Common { linetype: name.clone(), ..Default::default() },
        EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(length, 0.0, 0.0) }),
    )
    .unwrap();
    let reopened = if dwg {
        cadcraft_io::dwg_worker::allow_in_process();
        let bytes =
            cadcraft_io::write_with(&d, "insulation.dwg", &cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false })
                .unwrap();
        cadcraft_io::read(&bytes, "insulation.dwg").unwrap()
    } else {
        let dxf = write_dxf(&d);
        assert!(dxf.contains(library::SOFT_INSULATION_SHAPE_FILE));
        read_dxf(dxf.as_bytes()).unwrap()
    };
    let pat = &reopened.linetype(&name).unwrap().pattern;
    assert!(pat[0].length == 0.0 && library::is_soft_insulation_gap(&pat[1]));
    let marks = |d: &Drawing| {
        let l = build(d, &Space::Model, &Options::default());
        l.prims
            .iter()
            .filter(|p| p.kind == Kind::Polyline)
            .map(|p| l.points(p))
            .filter(|pts| pts.iter().any(|p| p.y.abs() > 1e-6))
            .map(|pts| cadcraft_doc::geom::Bounds2::from_points(pts.iter().copied()))
            .collect::<Vec<_>>()
    };
    let before = marks(&d);
    let after = marks(&reopened);
    assert_eq!(before.len(), 11);
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        assert!((a.min - b.min).len() < 1e-6 && (a.max - b.max).len() < 1e-6);
    }
}

#[test]
fn soft_insulation_dxf_roundtrip_keeps_shape_reference_and_rendering() {
    soft_insulation_roundtrip(false);
}

#[test]
fn soft_insulation_dwg_roundtrip_keeps_shape_reference_and_rendering() {
    soft_insulation_roundtrip(true);
}
