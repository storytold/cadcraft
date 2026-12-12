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

/// The bridge `$CADCRAFT_SUMMARY` variable (the DWG SummaryInfo percent-encoded, which a DXF
/// cannot otherwise carry) is written back like read, in DXF and through the DWG bridge, so
/// a DWG->DXF->DWG cycle keeps the drawing's custom properties (corpus: `template`).
#[test]
fn bridge_summary_variable_is_written_back() {
    cadcraft_io::dwg_worker::allow_in_process();
    let payload = "Base%20Sheet|||||||template=A-Base-Sheet.dwt%20-%20v1.5";
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$CADCRAFT_SUMMARY\n1\n{payload}\n0\nENDSEC\n0\nEOF\n"
    );
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert!(cadcraft_io::write_dxf(&d).contains("$CADCRAFT_SUMMARY"), "DXF keeps it");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert!(cadcraft_io::write_dxf(&back).contains("$CADCRAFT_SUMMARY"), "DWG keeps it");
}

/// A legacy `$DIMATFIT` bitcode the dimension style cannot hold (R14 `$DIMFIT` was bit-coded;
/// 5 = two bits set, where the modern style fit is 0–3) is written back as read, through DXF
/// and DWG, instead of being replaced by the current style's fit. Corpus files mgh and
/// environment_canada carry header DIMFIT 5 with a style fit of 3.
#[test]
fn a_legacy_dimatfit_header_value_is_written_back() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.header.set_i64("DIMATFIT", 5);
    let dxf = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(dxf.header.i64("DIMATFIT", -1), 5, "DXF keeps the header value");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let r = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(r.header.i64("DIMATFIT", -1), 5, "DWG keeps the header value");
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

/// Header variables CADCraft does not model (a file's `$OSMODE`, `$MAXACTVP`, `$LASTSAVEDBY`…)
/// are written back as read instead of dropped: the round-trip report lost ~10k of them,
/// about 50 per DWG file, because only the modelled list was written.
#[test]
fn unmodelled_header_variables_are_written_back() {
    let mut d = Drawing::new_metric();
    let h = &mut d.header;
    h.set_i64("OSMODE", 7);
    h.set_i64("MAXACTVP", 13);
    h.set_i64("USERI1", 42);
    h.set_i64("XCLIPFRAME", 2);
    h.set_i64("DIMALTTD", 3);
    h.set_i64("ACADMAINTVER", 5);
    h.set_f64("SKETCHINC", 0.25);
    h.set_f64("USERR1", 3.5);
    h.set_f64("PELEVATION", 1.5);
    h.set_str("LASTSAVEDBY", "someone");
    h.set_str("DIMLTEX1", "DASHED");
    let dxf = cadcraft_io::write_dxf(&d);
    for var in [
        "$OSMODE",
        "$MAXACTVP",
        "$USERI1",
        "$XCLIPFRAME",
        "$DIMALTTD",
        "$ACADMAINTVER",
        "$SKETCHINC",
        "$USERR1",
        "$PELEVATION",
        "$LASTSAVEDBY",
        "$DIMLTEX1",
    ] {
        assert!(dxf.contains(var), "{var} written");
    }
    let r = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    for (var, want) in [("OSMODE", 7), ("MAXACTVP", 13), ("USERI1", 42), ("XCLIPFRAME", 2), ("DIMALTTD", 3), ("ACADMAINTVER", 5)] {
        assert_eq!(r.header.i64(var, -99), want, "${var} after a DXF save");
    }
    for (var, want) in [("SKETCHINC", 0.25), ("USERR1", 3.5), ("PELEVATION", 1.5)] {
        assert!((r.header.f64(var, -99.0) - want).abs() < 1e-12, "${var} after a DXF save");
    }
    assert_eq!(r.header.str("LASTSAVEDBY", "?"), "someone", "$LASTSAVEDBY after a DXF save");
    assert_eq!(r.header.str("DIMLTEX1", "?"), "DASHED", "$DIMLTEX1 after a DXF save");
}

/// CADCraft-internal and hostile header values are not written back: `$CECOLOR_RGB` is
/// session state (a true colour's RGB twin), a non-finite point has no DXF text form, and
/// an integer a 70 group cannot hold would come back dropped by other readers. A finite
/// 2D point (`$SNAPBASE`) goes out without a 30 group.
#[test]
fn internal_and_hostile_header_values_are_not_written() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("CECOLOR_RGB", 0xFF_FFFF);
    d.header.set_i64("USERI1", 9_999_999_999);
    d.header.set("SNAPUNITX", HVal::Point(Vec3::new(f64::INFINITY, 0.0, 0.0)));
    let dxf = cadcraft_io::write_dxf(&d);
    assert!(!dxf.contains("$CECOLOR_RGB"), "internal var written:\n{dxf}");
    assert!(!dxf.contains("$USERI1"), "oversized int written:\n{dxf}");
    assert!(!dxf.contains("$SNAPUNITX"), "non-finite point written:\n{dxf}");
    let tags = craft_dxf::parse(dxf.as_bytes()).unwrap();
    let header = craft_dxf::sections(&tags).into_iter().find(|s| s.name == "HEADER").unwrap();
    let snapbase = header.tags.iter().position(|t| t.code == 9 && t.str() == "$SNAPBASE").unwrap();
    let codes: Vec<i32> = header.tags[snapbase + 1..].iter().take_while(|t| t.code != 9).map(|t| t.code).collect();
    assert_eq!(codes, [10, 20], "$SNAPBASE groups");
}

/// APPID records the file carried (and their xdata) are written back: the section writer
/// emitted only its five fixed applications, so another program's registered application
/// and the data on its record (960 groups in one corpus file) were dropped on save.
#[test]
fn file_appids_and_their_record_xdata_survive_a_save() {
    let dxf = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nAPPID\n5\n10\n100\nAcDbSymbolTable\n70\n1\n\
        0\nAPPID\n5\n11\n330\n10\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n2\nGENIUSXYZ\n70\n0\n\
        1001\nGENIUSXYZ\n1000\nconfig-data\n1040\n2.5\n0\nENDTAB\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n20\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n1001\nGENIUSXYZ\n1000\nentity-data\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert!(d.foreign.appids.iter().any(|a| a == "GENIUSXYZ"), "read: {:?}", d.foreign.appids);
    let written = cadcraft_io::write_dxf(&d);
    assert!(written.contains("GENIUSXYZ"), "record written");
    assert!(written.contains("config-data"), "record xdata written");
    let back = cadcraft_io::read_dxf(written.as_bytes()).unwrap();
    assert!(back.foreign.appids.iter().any(|a| a == "GENIUSXYZ"), "reopened: {:?}", back.foreign.appids);
    let extra = back.foreign.records.get(&("APPID".into(), "GENIUSXYZ".into())).expect("record extra kept");
    assert!(extra.xdata.iter().any(|t| t.value == "config-data"), "xdata kept: {:?}", extra.xdata);
}

/// The file's own `$EXTMIN`/`$EXTMAX` are written back as read when present: they are
/// AutoCAD's extents (which include things CADCraft's own bounds do not), and recomputing
/// them moved both on every save.
#[test]
fn stored_extents_are_written_back() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$EXTMIN\n10\n-100\n20\n-200\n30\n-300\n9\n$EXTMAX\n10\n100\n20\n200\n30\n300\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n10\n8\n0\n10\n0\n20\n0\n11\n1000\n21\n1000\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(d.header.point("EXTMIN"), Some(Vec3::new(-100.0, -200.0, -300.0)));
    let written = cadcraft_io::write_dxf(&d);
    let back = cadcraft_io::read_dxf(written.as_bytes()).unwrap();
    assert_eq!(back.header.point("EXTMIN"), Some(Vec3::new(-100.0, -200.0, -300.0)), "$EXTMIN");
    assert_eq!(back.header.point("EXTMAX"), Some(Vec3::new(100.0, 200.0, 300.0)), "$EXTMAX");
}

/// A viewport inside a block definition keeps its clipping boundary: the clip entity
/// lives in the same block, which `Drawing::entity` (model and layouts only) never finds,
/// so the writer dropped the 340 link and the clip flag (corpus ovh, block A$C5A9A6E30).
#[test]
fn block_internal_viewport_keeps_its_clip() {
    let text = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\nFFFF\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nTABLE\n2\nBLOCK_RECORD\n5\nA0\n330\n0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n70\n1\n\
0\nBLOCK_RECORD\n5\nA1\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nTESTBLK\n70\n0\n280\n1\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\nB1\n330\nA1\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\nTESTBLK\n70\n0\n\
0\nVIEWPORT\n5\n2D\n330\nB1\n100\nAcDbEntity\n8\n0\n100\nAcDbViewport\n90\n98304\n340\n2C\n10\n0\n20\n0\n40\n10\n41\n10\n\
0\nLWPOLYLINE\n5\n2C\n330\nB1\n100\nAcDbEntity\n8\n0\n100\nAcDbPolyline\n90\n0\n70\n1\n10\n0\n20\n0\n10\n5\n20\n5\n\
0\nENDBLK\n5\nB2\n330\nA1\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n8\n0\n2\nTESTBLK\n10\n100\n20\n200\n\
0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let out = cadcraft_io::write_dxf(&d);
    let pairs: Vec<(&str, &str)> = out.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
    let vp = pairs.iter().position(|p| *p == ("0", "VIEWPORT")).expect("viewport written");
    let rec = &pairs[vp..vp + 30];
    assert!(rec.contains(&("340", "2C")), "clip link written: {rec:?}");
    assert!(rec.contains(&("90", "98304")), "clip flag written: {rec:?}");
}

/// The BYLAYER pseudo-linetype record's own spelling survives: older files spell it
/// `BYLAYER` in the LTYPE table and in `$CELTYPE`, and the DWG carries no `$CELTYPE`
/// string (only the handle), so the record name is the spelling that comes back.
#[test]
fn bylayer_record_spelling_survives_a_dwg_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$CELTYPE\n6\nBYLAYER\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLTYPE\n70\n1\n0\nLTYPE\n2\nBYLAYER\n70\n0\n3\n\n72\n65\n73\n0\n40\n0\n0\nENDTAB\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(d.linetype("BYLAYER").map(|l| l.name.as_str()), Some("BYLAYER"), "record spelling kept");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(back.header.get("CELTYPE").and_then(HVal::as_str), Some("BYLAYER"), "$CELTYPE read back");
}

/// A view with width 0 (AutoCAD sheet/section views carry height only) is kept, with its
/// extension dictionary: the reader required width > 0 and dropped the whole record
/// (corpus stfx: views "1", "2", "S15", "T").
#[test]
fn a_view_with_zero_width_is_kept_with_its_xdictionary() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\nFFFF\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nTABLE\n2\nVIEW\n5\nA0\n330\n0\n100\nAcDbSymbolTableRecord\n100\nAcDbViewTableRecord\n70\n1\n\
0\nVIEW\n5\nC1\n102\n{ACAD_XDICTIONARY\n360\n20\n102\n}\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbViewTableRecord\n2\n1\n70\n0\n40\n2.76\n10\n0\n20\n0\n41\n0\n11\n0\n21\n0\n31\n1\n50\n0\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n\
0\nDICTIONARY\n5\n20\n330\nC1\n100\nAcDbDictionary\n281\n1\n3\nACAD_XREC_ROUNDTRIP\n360\n21\n\
0\nXRECORD\n5\n21\n330\n20\n100\nAcDbXrecord\n280\n1\n102\nRTVSPropertyOp33\n70\n1\n\
0\nENDSEC\n0\nEOF\n";
    let has_view_xdict = |text: &str| -> bool {
        let pairs: Vec<(&str, &str)> = text.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
        pairs.iter().enumerate().any(|(i, p)| *p == ("2", "1") && pairs[i.saturating_sub(6)..i].iter().any(|q| *q == ("102", "{ACAD_XDICTIONARY")))
    };
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert!(d.views.iter().any(|v| v.name == "1"), "the width-0 view is kept: {:?}", d.views.iter().map(|v| &v.name).collect::<Vec<_>>());
    assert!(has_view_xdict(&cadcraft_io::write_dxf(&d)), "DXF: view keeps its xdictionary");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert!(has_view_xdict(&cadcraft_io::write_dxf(&back)), "DWG: view keeps its xdictionary");
}

/// An entity's empty extension dictionary is kept with its link: the dictionary carries
/// nothing, but AutoCAD wrote the `{ACAD_XDICTIONARY}` pointing at it (corpus fsi_FSI-0229
/// proxy entities in a title block), and dropping the empty dictionary loses the link.
#[test]
fn an_empty_entity_xdictionary_is_kept() {
    let classes = "0\nSECTION\n2\nCLASSES\n\
0\nCLASS\n1\nCLS0\n2\nCls0\n3\nTest\n90\n0\n91\n0\n280\n0\n281\n1\n\
0\nCLASS\n1\nCLS1\n2\nCls1\n3\nTest\n90\n0\n91\n0\n280\n0\n281\n1\n\
0\nENDSEC\n";
    let dxf = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\nFFFF\n0\nENDSEC\n{classes}\
0\nSECTION\n2\nTABLES\n\
0\nTABLE\n2\nBLOCK_RECORD\n5\nA0\n330\n0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n70\n1\n\
0\nBLOCK_RECORD\n5\nA1\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nTESTBLK\n70\n0\n280\n1\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\nB1\n330\nA1\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\nTESTBLK\n70\n0\n\
0\nACAD_PROXY_ENTITY\n5\n2A\n330\nB1\n102\n{{ACAD_XDICTIONARY\n360\n2B\n102\n}}\n100\nAcDbEntity\n8\n0\n100\nAcDbProxyEntity\n90\n498\n91\n501\n70\n0\n160\n0\n\
0\nENDBLK\n5\nB2\n330\nA1\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n\
0\nDICTIONARY\n5\n2B\n330\n2A\n100\nAcDbDictionary\n280\n1\n281\n1\n\
0\nENDSEC\n0\nEOF\n");
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let text = cadcraft_io::write_dxf(&d);
    let pairs: Vec<(&str, &str)> = text.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
    let kept = pairs.iter().enumerate().any(|(i, p)| *p == ("100", "AcDbProxyEntity") && pairs[i.saturating_sub(8)..i].iter().any(|q| *q == ("102", "{ACAD_XDICTIONARY")));
    assert!(kept, "the empty xdictionary link survives a DXF save");
}

/// A numbered paper-space block record (`*PAPER_SPACE7`) keeps its extension dictionary:
/// the record is written back under its layout-order name (`*Paper_Space0`), so the kept
/// extra must be aliased to that name or the name-keyed lookup misses it.
#[test]
fn numbered_paper_space_block_record_keeps_its_xdictionary() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\nFFFF\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nTABLE\n2\nBLOCK_RECORD\n5\nA0\n330\n0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n70\n3\n\
0\nBLOCK_RECORD\n5\nA1\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n340\n30\n70\n0\n280\n1\n\
0\nBLOCK_RECORD\n5\nA2\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Paper_Space\n340\n31\n70\n0\n280\n1\n\
0\nBLOCK_RECORD\n5\nA3\n102\n{ACAD_XDICTIONARY\n360\n20\n102\n}\n330\nA0\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*PAPER_SPACE7\n340\n32\n70\n0\n280\n1\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\nB1\n330\nA1\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n*Model_Space\n70\n0\n\
0\nENDBLK\n5\nB2\n330\nA1\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nBLOCK\n5\nB3\n330\nA2\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n*Paper_Space\n70\n0\n\
0\nENDBLK\n5\nB4\n330\nA2\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nBLOCK\n5\nB5\n330\nA3\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockBegin\n2\n*PAPER_SPACE7\n70\n0\n\
0\nENDBLK\n5\nB6\n330\nA3\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n\
0\nLAYOUT\n5\n30\n330\nC\n100\nAcDbLayout\n1\nModel\n71\n0\n330\nA1\n\
0\nLAYOUT\n5\n31\n330\nC\n100\nAcDbLayout\n1\nLayout1\n71\n1\n330\nA2\n\
0\nLAYOUT\n5\n32\n330\nC\n100\nAcDbLayout\n1\nLayout2\n71\n2\n330\nA3\n\
0\nDICTIONARY\n5\n20\n330\nA3\n100\nAcDbDictionary\n281\n1\n3\nACAD_XREC_ROUNDTRIP\n360\n21\n\
0\nXRECORD\n5\n21\n330\n20\n100\nAcDbXrecord\n280\n1\n102\nRTVSPropertyOp33\n70\n1\n\
0\nENDSEC\n0\nEOF\n";
    let has_xdict_on = |text: &str| -> bool {
        let pairs: Vec<(&str, &str)> = text.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
        pairs.iter().enumerate().any(|(i, p)| *p == ("2", "*PAPER_SPACE7") && pairs[i.saturating_sub(6)..i].iter().any(|q| *q == ("102", "{ACAD_XDICTIONARY")))
    };
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert!(has_xdict_on(&cadcraft_io::write_dxf(&d)), "DXF: *PAPER_SPACE7 keeps its name and xdictionary");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert!(has_xdict_on(&cadcraft_io::write_dxf(&back)), "DWG: *PAPER_SPACE7 keeps its name and xdictionary");
}

/// The CONTINUOUS record's own spelling survives the same way: a DWG rendition spells the
/// seeded Continuous `CONTINUOUS`, and the seeded entry must not flip it to title case on
/// save (the corpus mgh file lost $CELTYPE "CONTINUOUS" -> "Continuous" that way).
#[test]
fn continuous_record_spelling_survives_a_dwg_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$CELTYPE\n6\nCONTINUOUS\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLTYPE\n70\n1\n0\nLTYPE\n2\nCONTINUOUS\n70\n0\n3\n\n72\n65\n73\n0\n40\n0\n0\nENDTAB\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(d.linetype("CONTINUOUS").map(|l| l.name.as_str()), Some("CONTINUOUS"), "record spelling kept");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(back.header.get("CELTYPE").and_then(HVal::as_str), Some("CONTINUOUS"), "$CELTYPE read back");
}

/// `$SNAPANG` goes out with group code 50 (an angle), not the real fallback 40:
/// AutoCAD rejects the whole DXF (Error 50, drawing discarded) when a known
/// header variable carries the wrong code. `$CANNOSCALE` is not a DXF header
/// variable at all (TrueView warns "unknown header variable"); it is session
/// state the annotation record carries, so it is not written as one.
#[test]
fn snapang_uses_code_50_and_cannoscale_is_not_a_header_variable() {
    let d = drawing();
    let text = cadcraft_io::write_dxf(&d);
    let pairs: Vec<(&str, &str)> = text.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
    let snap = pairs.iter().position(|(n, v)| *n == "9" && *v == "$SNAPANG").expect("$SNAPANG written");
    assert_eq!(pairs[snap + 1].0, "50", "$SNAPANG group code");
    assert!(!text.contains("$CANNOSCALE"), "no $CANNOSCALE header variable");
}

/// A class record with no instances in the drawing (an AEC application class whose objects
/// CADCraft did not keep) is still written back: dropping it loses the application's class
/// registration on every DWG save, and strict readers key proxy/object decoding off it.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_class_without_instances_is_kept_and_reaches_the_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let base = cadcraft_io::write_dxf(&Drawing::new_metric());
    let pairs: Vec<(String, String)> = base
        .lines()
        .collect::<Vec<_>>()
        .chunks(2)
        .filter_map(|c| c.get(1).map(|v| (c[0].trim().to_string(), v.to_string())))
        .collect();
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    let classes_at = pairs.iter().position(|q| q.0 == "2" && q.1 == "CLASSES").unwrap() + 1;
    let mut pairs = pairs;
    pairs.splice(
        classes_at..classes_at,
        [
            p("0", "CLASS"),
            p("1", "AEC_WIDGET"),
            p("2", "AecDbWidget"),
            p("3", "AecArchBase80|Product Desc: Test"),
            p("90", "1153"),
            p("91", "0"),
            p("280", "0"),
            p("281", "0"),
        ],
    );
    let dxf: Vec<u8> = pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes();
    let d = cadcraft_io::read_dxf(&dxf).unwrap();
    let written = cadcraft_io::write_dxf(&d);
    assert!(written.contains("AEC_WIDGET"), "the class record survives a DXF save");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let names: Vec<String> = back
        .foreign
        .classes
        .iter()
        .filter_map(|c| c.iter().find(|t| t.code == 1).map(|t| t.value.trim().to_ascii_uppercase()))
        .collect();
    assert!(names.iter().any(|n| n == "AEC_WIDGET"), "the class record reaches the DWG: {names:?}");
}

/// A block with an empty name (some DWGs carry one orphan BLOCK_RECORD with no
/// name) is not written: AutoCAD rejects a DXF whose BLOCK_RECORD name is empty
/// ("Invalid symbol table record name"), discarding the whole file.
#[test]
fn empty_name_block_is_not_written() {
    use cadcraft_doc::{Block, Common, EntityKind, Line, Space};
    use std::sync::Arc;
    let mut d = Drawing::new_metric();
    let mut b = Block::new("");
    b.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(0x9000), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    d.blocks.insert(String::new(), Arc::new(b));
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 0.0, 0.0) })).unwrap();
    let text = cadcraft_io::write_dxf(&d);
    let pairs: Vec<(&str, &str)> = text.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| c.get(1).map(|v| (c[0].trim(), *v))).collect();
    assert!(!pairs.iter().any(|(c, v)| *c == "2" && v.is_empty()), "no empty block name written");
    assert!(cadcraft_io::read_dxf(text.as_bytes()).is_ok(), "written DXF reads back");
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
