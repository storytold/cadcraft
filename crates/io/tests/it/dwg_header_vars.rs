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

/// `SPLINESEGS` survives both DXF and DWG round trips. DXF keeps all six chamfer settings
/// (`CHAMFERA`–`CHAMFERD`, `CHAMMODE` and `SPLINESEGS`), while DWG leaves `CHAMMODE` at the
/// default (as `main` does) so it never restores method 1 without `CHAMFERC`/`CHAMFERD`.
#[test]
fn chamfer_and_splinesegs_round_trip_in_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.header.set_f64("CHAMFERA", 2.0);
    d.header.set_f64("CHAMFERB", 3.0);
    d.header.set_f64("CHAMFERC", 5.0);
    d.header.set_f64("CHAMFERD", std::f64::consts::FRAC_PI_6);
    d.header.set_i64("CHAMMODE", 1);
    d.header.set_i64("SPLINESEGS", 16);

    let as_dxf = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!((as_dxf.header.f64("CHAMFERA", -1.0) - 2.0).abs() < 1e-9, "DXF CHAMFERA");
    assert!((as_dxf.header.f64("CHAMFERB", -1.0) - 3.0).abs() < 1e-9, "DXF CHAMFERB");
    assert!((as_dxf.header.f64("CHAMFERC", -1.0) - 5.0).abs() < 1e-9, "DXF CHAMFERC");
    assert!((as_dxf.header.f64("CHAMFERD", -1.0) - std::f64::consts::FRAC_PI_6).abs() < 1e-9, "DXF CHAMFERD");
    assert_eq!(as_dxf.header.i64("CHAMMODE", -1), 1, "DXF CHAMMODE");
    assert_eq!(as_dxf.header.i64("SPLINESEGS", -1), 16, "DXF SPLINESEGS");

    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let as_dwg = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert!((as_dwg.header.f64("CHAMFERA", -1.0) - 2.0).abs() < 1e-9, "DWG CHAMFERA");
    assert!((as_dwg.header.f64("CHAMFERB", -1.0) - 3.0).abs() < 1e-9, "DWG CHAMFERB");
    assert_eq!(as_dwg.header.i64("CHAMMODE", 0), 0, "DWG must not restore CHAMMODE=1 without C/D");
    assert_eq!(as_dwg.header.i64("SPLINESEGS", -1), 16, "DWG SPLINESEGS");

    // Out-of-i16 SPLINESEGS is omitted rather than writing an invalid group 70 value.
    let mut big = Drawing::new_metric();
    big.header.set_i64("SPLINESEGS", i64::from(i16::MAX) + 1);
    let dxf = cadcraft_io::write_dxf(&big);
    assert!(!dxf.contains("$SPLINESEGS"), "out-of-range SPLINESEGS must be skipped");
    assert_eq!(cadcraft_io::read_dxf(dxf.as_bytes()).unwrap().header.i64("SPLINESEGS", 8), 8);
}

/// Standard arrowheads set for new dimensions beside the current style (SETVAR DIMBLK…) come back
/// from a DWG, which names an arrowhead only by the handle of its block, whatever their spelling.
#[test]
fn arrowheads_set_beside_the_style_come_back_from_a_dwg() {
    use cadcraft_render::Arrowhead;
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    let vars = ["DIMBLK", "DIMBLK1", "DIMBLK2", "DIMLDRBLK"];
    for names in [["_DOT", "Oblique", "_Origin", "OPEN30"], ["Architectural tick", "Closed blank", "Dot small", "tick"]] {
        for (var, name) in vars.iter().zip(names) {
            d.header.set_str(var, name);
        }
        for version in [cadcraft_io::Version::R2000, cadcraft_io::Version::R2018] {
            let dwg = cadcraft_io::write_with(&d, "x.dwg", &cadcraft_io::SaveOptions { version: Some(version), binary: false }).unwrap();
            let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
            for (var, name) in vars.iter().zip(names) {
                assert_eq!(Arrowhead::parse(&back.header.str(var, "")), Arrowhead::parse(name), "{version:?} {var} {name}");
            }
        }
    }
}

/// An arrowhead whose block is saved under another name, as a sheet has its own, is named so in
/// the header too: it is the block a style with the same arrowhead refers to by handle.
#[test]
fn an_arrowhead_set_beside_the_style_follows_its_renamed_block() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    let mut sheet = cadcraft_doc::Layout::new("Sheet", 2);
    sheet.block_name = Some("_DOT".into());
    d.layouts.push(sheet);
    d.dim_styles.push(cadcraft_doc::DimStyle { name: "DOTS".into(), arrow_block: "_DOT".into(), ..Default::default() });
    d.header.set_str("DIMBLK", "_DOT");
    // A DWG's header comes back without the leading underscore.
    let bare = |name: &str| name.trim_start_matches('_').to_ascii_uppercase();
    for file in ["x.dxf", "x.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(&d, file).unwrap(), file).unwrap();
        let by_handle = &back.dim_style("DOTS").unwrap().arrow_block;
        assert!(!bare(by_handle).is_empty(), "{file}: the style has an arrowhead");
        assert_ne!(bare(by_handle), "DOT", "{file}: the sheet has that name");
        assert_eq!(bare(&back.header.str("DIMBLK", "")), bare(by_handle), "{file}");
    }
}

/// Blocks can differ only in the case of their names; the header keeps the one it spells.
#[test]
fn an_arrowhead_set_beside_the_style_keeps_the_case_of_its_block() {
    let mut d = Drawing::new_metric();
    for name in ["TAG", "tag"] {
        d.blocks.insert(name.into(), std::sync::Arc::new(cadcraft_doc::Block::new(name)));
    }
    for name in ["TAG", "tag"] {
        d.header.set_str("DIMBLK", name);
        let back = cadcraft_io::read(&cadcraft_io::write(&d, "x.dxf").unwrap(), "x.dxf").unwrap();
        assert_eq!(back.header.str("DIMBLK", ""), name);
    }
}
