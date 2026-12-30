//! Unit, angle and drafting settings in the drawing header survive saving as DXF or DWG and
//! reopening. The DWG bridge converts with acadrust, whose DXF writer leaves some header
//! variables out; the snap grid's origin and rotation live in the `*ACTIVE` VPORT record.

use cadcraft_doc::{Drawing, HVal};
use cadcraft_geom::Vec3;

fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    let h = &mut d.header;
    h.set_i64("AUNITS", 3);
    h.set_i64("AUPREC", 5);
    h.set_i64("LUNITS", 4);
    h.set_i64("LUPREC", 6);
    h.set_f64("ANGBASE", 0.5);
    h.set_i64("ANGDIR", 1);
    h.set_i64("INSUNITS", 6);
    h.set_i64("MEASUREMENT", 0);
    h.set_f64("LTSCALE", 2.5);
    h.set_f64("DIMSCALE", 4.0);
    h.set_i64("PDMODE", 34);
    h.set_f64("PDSIZE", 1.5);
    h.set_f64("FILLETRAD", 2.0);
    h.set_f64("CHAMFERA", 1.25);
    h.set_f64("CHAMFERB", 0.75);
    h.set_f64("ELEVATION", 3.0);
    h.set_f64("THICKNESS", 0.25);
    h.set("SNAPBASE", HVal::Point(Vec3::new(3.0, 4.0, 0.0)));
    h.set_f64("SNAPANG", 30.0);
    d
}

fn check(name: &str, r: &Drawing) {
    let d = drawing();
    let ints = ["AUNITS", "AUPREC", "LUNITS", "LUPREC", "ANGDIR", "INSUNITS", "MEASUREMENT", "PDMODE"];
    for v in ints {
        assert_eq!(r.header.i64(v, -99), d.header.i64(v, -99), "{name}: ${v}");
    }
    let reals = ["ANGBASE", "LTSCALE", "DIMSCALE", "PDSIZE", "FILLETRAD", "CHAMFERA", "CHAMFERB", "ELEVATION", "THICKNESS", "SNAPANG"];
    for v in reals {
        let (got, want) = (r.header.f64(v, -99.0), d.header.f64(v, -99.0));
        assert!((got - want).abs() < 1e-9, "{name}: ${v} read back as {got}, not {want}");
    }
    let base = r.header.point("SNAPBASE").unwrap_or(Vec3::new(-99.0, -99.0, 0.0));
    assert!((base.x - 3.0).abs() < 1e-9 && (base.y - 4.0).abs() < 1e-9, "{name}: $SNAPBASE read back as {base:?}");
}

#[test]
fn header_settings_round_trip_through_dxf() {
    let d = drawing();
    let r = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    check("DXF", &r);
}

#[test]
fn header_settings_round_trip_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = drawing();
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let r = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    check("DWG", &r);
}

/// `$PSTYLEMODE` (0 = named plot styles, 1 = colour-dependent) is written as read, as DXF and
/// as DWG: left out, readers default to colour-dependent and the drawing plots with the wrong
/// table (#2332).
#[test]
fn plot_style_mode_round_trips() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$PSTYLEMODE\n290\n0\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(d.header.i64("PSTYLEMODE", -1), 0, "read");
    let as_dxf = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(as_dxf.header.i64("PSTYLEMODE", -1), 0, "DXF");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let as_dwg = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(as_dwg.header.i64("PSTYLEMODE", -1), 0, "DWG");
}

/// `$XCLIPFRAME` (whether clipped references show their boundary: 0 no, 1 yes, 2 yes but not
/// plotted) is kept by a save. A DXF from 2010 on holds it as 280 with those values and one of 2004
/// or 2007 as 290, yes or no, or not at all for 2, the default; one of 2000 has no such variable. The
/// DWG bridge is R2000 text for every version, and holds it all the same.
#[test]
fn the_clip_frame_setting_is_kept_in_the_form_of_each_version() {
    use cadcraft_io::{SaveOptions, Version, read, write_with};
    cadcraft_io::dwg_worker::allow_in_process();
    for mode in [0, 1, 2] {
        let dxf = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$XCLIPFRAME\n280\n{mode}\n0\nENDSEC\n0\nEOF\n");
        let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        let switch = (mode < 2).then_some((290, mode));
        for (version, group) in [
            (Version::R2000, None),
            (Version::R2004, switch),
            (Version::R2007, switch),
            (Version::R2010, Some((280, mode))),
            (Version::R2018, Some((280, mode))),
        ] {
            let bytes = write_with(&d, "x.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
            let tags = craft_dxf::parse(&bytes).unwrap();
            let at = tags.iter().position(|t| t.code == 9 && t.str() == "$XCLIPFRAME");
            let written = at.map(|i| (tags[i + 1].code, tags[i + 1].str().trim().parse::<i64>().unwrap()));
            assert_eq!(written, group, "{mode} as {version:?} DXF");
            // 2 is what a drawing without the variable has.
            let kept = if version == Version::R2000 { 2 } else { mode };
            assert_eq!(read(&bytes, "x.dxf").unwrap().header.i64("XCLIPFRAME", 2), kept, "{mode} from {version:?} DXF");
        }
        for version in [Version::R2004, Version::R2018] {
            let bytes = write_with(&d, "x.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
            assert_eq!(read(&bytes, "x.dwg").unwrap().header.i64("XCLIPFRAME", -1), mode, "{mode} as {version:?} DWG");
        }
    }
}

/// The current layer (`$CLAYER`) survives a DWG save and reopen, ASCII or not. A DWG stores a
/// handle to the layer, and the writer used the null handle, so the drawing came back on "0" (#2252).
#[test]
fn the_current_layer_round_trips_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    for name in ["Survey_B", "Survey_\u{c4}"] {
        let mut d = Drawing::new_metric();
        d.layers.push(cadcraft_doc::Layer::new(name));
        d.header.set_str("CLAYER", name);
        let dxf = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
        assert_eq!(dxf.header.str("CLAYER", "?"), name, "DXF keeps it");
        let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
        let r = cadcraft_io::read(&dwg, "x.dwg").unwrap();
        assert_eq!(r.header.str("CLAYER", "?"), name, "DWG");
    }
}

/// `$CLAYER` naming the layer in other letter case still finds it: the DWG comes back on the
/// layer, under the layer's own spelling, not on "0" (#2252).
#[test]
fn a_current_layer_in_other_case_resolves_to_the_layer() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.layers.push(cadcraft_doc::Layer::new("Survey_\u{c4}"));
    d.header.set_str("CLAYER", "Survey_\u{e4}");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let r = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(r.header.str("CLAYER", "?"), "Survey_\u{c4}");
}

/// `$LASTSAVEDBY` (the drawing's "last saved by" property) is written as read, as DXF and as
/// DWG: a DXF converted to DWG kept no last-saved-by at all, so a reader showed it as empty.
#[test]
fn last_saved_by_round_trips() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1018\n9\n$LASTSAVEDBY\n1\nDrafter\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(d.header.str("LASTSAVEDBY", ""), "Drafter", "read");
    let as_dxf = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(as_dxf.header.str("LASTSAVEDBY", ""), "Drafter", "DXF");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let as_dwg = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(as_dwg.header.str("LASTSAVEDBY", ""), "Drafter", "DWG");
}

/// The drawing's properties, standard and custom, survive a save as DXF, DWG and DWT: every custom
/// one with its own name and value, in order, empty values and repeated names included (#3982).
#[test]
fn drawing_properties_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let standard = [
        ("TITLE", "Sheet"),
        ("SUBJECT", "Survey"),
        ("AUTHOR", "Drafter"),
        ("KEYWORDS", "north, south"),
        ("COMMENTS", "1st issue"),
        ("LASTSAVEDBY", "Checker"),
        ("REVISIONNUMBER", "7"),
        ("HYPERLINKBASE", "C:/plans"),
    ];
    let custom = [("Client", "Smith & S\u{f6}hne"), ("Quote No", "0012"), ("Date", ""), ("client", "second"), ("Row spacing", " 22 ")];
    let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n");
    for (name, value) in standard {
        dxf += &format!("9\n${name}\n1\n{value}\n");
    }
    for (name, value) in custom {
        dxf += &format!("9\n$CUSTOMPROPERTYTAG\n1\n{name}\n9\n$CUSTOMPROPERTY\n1\n{value}\n");
    }
    dxf += "0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let check = |d: &Drawing, what: &str| {
        for (name, value) in standard {
            assert_eq!(d.header.str(name, "missing"), value, "{what} {name}");
        }
        let got: Vec<(&str, &str)> = d.header.custom_properties.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(got, custom, "{what}");
    };
    check(&d, "read");
    for name in ["x.dxf", "x.dwg", "x.dwt"] {
        let saved = cadcraft_io::write(&d, name).unwrap();
        check(&cadcraft_io::read(&saved, name).unwrap(), name);
    }
}

/// Comments of several lines, carets and folder names come back as they were typed.
#[test]
fn comments_keep_their_lines_and_paths() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.header.custom_properties.push(("Rate".into(), "2^J".into()));
    for comments in [
        "First line\nSecond, 10^2 at C:\\Plans\\Pump here\nPumps on \\\\server\\Plans",
        "See C:\\My Drawings\\Plans\\Old Pumps\\Parts list\nAnd the notes",
    ] {
        d.header.set_str("COMMENTS", comments);
        for name in ["x.dxf", "x.dwg"] {
            let r = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
            assert_eq!(r.header.str("COMMENTS", ""), comments, "{name}");
            assert_eq!(r.header.custom_properties, d.header.custom_properties, "{name}");
        }
    }
}

/// Custom properties belong after `$LASTSAVEDBY`, which is written for them when the drawing has
/// none; a drawing without properties gets none of these variables, and neither does a 2000 DXF,
/// a version that doesn't have them.
#[test]
fn custom_properties_follow_last_saved_by() {
    let save = |d: &Drawing| String::from_utf8(cadcraft_io::write(d, "x.dxf").unwrap()).unwrap();
    let mut d = Drawing::new_metric();
    assert!(!save(&d).contains("$LASTSAVEDBY"));
    d.header.custom_properties.push(("Client".into(), "Smith".into()));
    assert!(!cadcraft_io::write_dxf(&d).contains("$CUSTOMPROPERTY"));
    let dxf = save(&d);
    let at = |s: &str| dxf.find(s).unwrap_or_else(|| panic!("{s} is written"));
    assert!(at("$LASTSAVEDBY") < at("$CUSTOMPROPERTYTAG"));
}
