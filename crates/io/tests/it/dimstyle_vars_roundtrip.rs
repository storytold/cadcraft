//! The dimension variables added for fit, suppression, fixed extension lines, tolerance
//! justification, angular zeros, arc symbols, leader arrows, linetypes, lineweights and the jog
//! angle survive DXF: in DIMSTYLE records (group codes of the DXF Reference) and as per-dimension
//! `ACAD` DSTYLE overrides. Linetypes are LTYPE handles. DIMJOGANG is in degrees in
//! DIMSTYLE group 50, and in radians in xdata and `$DIMJOGANG`.

use cadcraft_doc::{Common, DimKind, DimStyle, Dimension, Drawing, EntityKind, Linetype, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read_dxf, write_dxf};

fn styled() -> DimStyle {
    DimStyle {
        name: "Detail".into(),
        suppress_dim1: true,
        suppress_dim2: false,
        fit: 1,
        text_inside: true,
        suppress_outside_arrows: true,
        force_line_inside: true,
        text_move: 2,
        text_vertical_pos: -1.25,
        tol_just: 2,
        angular_zero_suppression: 3,
        arc_symbol: 1,
        leader_arrow_block: "_DOT".into(),
        dim_linetype: "DASHED".into(),
        ext_linetype1: "CENTER".into(),
        ext_linetype2: "DASHED".into(),
        dim_lineweight: 35,
        ext_lineweight: -1,
        fixed_ext: true,
        fixed_ext_length: 0.75,
        jog_angle: 30.0,
        ..DimStyle::default()
    }
}

fn drawing() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.linetypes.push(Linetype::simple("DASHED", "Dashed", &[0.5, -0.25]));
    d.linetypes.push(Linetype::simple("CENTER", "Center", &[1.25, -0.25, 0.25, -0.25]));
    d.dim_styles.push(styled());
    d
}

fn dimension(overrides: serde_json::Value) -> EntityKind {
    EntityKind::Dimension(Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 3.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: overrides.as_object().cloned().unwrap_or_default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    })
}

#[test]
fn new_dimstyle_variables_roundtrip_in_the_table() {
    let d = drawing();
    let text = write_dxf(&d);
    // Variables newer than R2000 go in the style's CADCRAFT "DIMVARS" xdata (`1070 <code>`, value):
    // DIMJOGANG 30° in radians, DIMLTYPE as an LTYPE handle. R2000 variables stay groups.
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let rec = lines.windows(2).position(|w| w == ["2", "Detail"]).unwrap();
    let end = lines[rec..].windows(2).position(|w| w == ["0", "DIMSTYLE"] || w == ["0", "ENDTAB"]).map_or(lines.len(), |e| rec + e);
    let rec = &lines[rec..end];
    assert!(rec.windows(2).any(|w| w == ["289", "1"]), "DIMATFIT as a group");
    assert!(rec.windows(4).any(|w| w == ["1001", "CADCRAFT", "1000", "DIMVARS"]));
    let after = |code: &str| rec.windows(4).find(|w| w[0] == "1070" && w[1] == code).map(|w| (w[2].to_string(), w[3].to_string())).unwrap();
    let (g, jog) = after("50");
    assert!(g == "1040" && (jog.parse::<f64>().unwrap() - 30f64.to_radians()).abs() < 1e-9, "{jog}");
    let (g, lt) = after("345");
    assert_eq!(g, "1005");
    assert!(lines.windows(4).any(|w| w[0] == "LTYPE" && w[1] == "5" && w[2] == lt), "points at an LTYPE record: {lt}");
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.dim_style("Detail").unwrap(), &styled());
    assert_eq!(back.dim_style("Standard").unwrap(), &DimStyle::default());
}

#[test]
fn new_variables_roundtrip_as_dimension_overrides() {
    let mut d = drawing();
    let ov = serde_json::json!({
        "DIMTOFL": 1, "DIMATFIT": 2, "DIMTIX": 1, "DIMSOXD": 1, "DIMTMOVE": 1, "DIMTVP": 0.5,
        "DIMTOLJ": 0, "DIMAZIN": 1, "DIMARCSYM": 2, "DIMLDRBLK": "_DOT", "DIMLTYPE": "DASHED",
        "DIMLTEX1": "CENTER", "DIMLTEX2": "DASHED", "DIMLWD": 50, "DIMLWE": -3, "DIMFXLON": 1,
        "DIMFXL": 0.25, "DIMJOGANG": 60, "DIMSD1": 1, "DIMSD2": 1,
    });
    d.add(&Space::Model, Common::default(), dimension(ov.clone())).unwrap();
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    let dm = back
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm.clone()),
            _ => None,
        })
        .unwrap();
    let want = DimStyle::default().with_overrides(ov.as_object().unwrap());
    assert_eq!(DimStyle::default().with_overrides(&dm.overrides), want);
    assert!((want.jog_angle - 60.0).abs() < 1e-9 && want.dim_linetype == "DASHED" && want.ext_lineweight == -3);
}

#[test]
fn header_jog_angle_is_read_in_degrees_and_hostile_values_are_dropped() {
    let d = drawing();
    let text = write_dxf(&d).replacen("HEADER\r\n", "HEADER\r\n  9\r\n$DIMJOGANG\r\n 40\r\n0.7853981633974483\r\n", 1);
    let back = read_dxf(text.as_bytes()).unwrap();
    assert!((back.header.f64("DIMJOGANG", 0.0) - 45.0).abs() < 1e-9);
    assert!(back.dim_overrides().is_empty(), "{:?}", back.dim_overrides());
    // Unknown handles and out-of-range values in the style's groups and xdata keep the defaults.
    let text = write_dxf(&d);
    let jog = format!("{}", 30f64.to_radians());
    let bad = text.replacen("1070\r\n345\r\n1005\r\n", "1070\r\n345\r\n1005\r\nFFFFF\r\n1000\r\n", 1).replacen(&jog, "1e300", 1).replacen(
        "\r\n289\r\n1\r\n",
        "\r\n289\r\n99\r\n",
        1,
    );
    assert_ne!(bad, text);
    let back = read_dxf(bad.as_bytes()).unwrap();
    let st = back.dim_style("Detail").unwrap();
    assert_eq!((st.dim_linetype.as_str(), st.jog_angle, st.fit), ("", 45.0, 3), "{st:?}");
    assert_eq!(st.ext_linetype1, "CENTER");
}

/// [`drawing`] as a 2018 DXF, whose "Detail" style has its 30° jog angle in group 50.
fn dxf_2018() -> String {
    let opts = SaveOptions { version: Some(Version::R2018), binary: false };
    String::from_utf8(cadcraft_io::write_with(&drawing(), "x.dxf", &opts).unwrap()).unwrap()
}

/// `text` without the style's `CADCRAFT` "DIMVARS" xdata, which holds only the jog angle in radians.
fn without_jog_xdata(text: &str) -> String {
    let lines: Vec<&str> = text.split("\r\n").collect();
    let at = lines.windows(4).position(|w| w.iter().map(|s| s.trim()).eq(["1001", "CADCRAFT", "1000", "DIMVARS"])).expect("DIMVARS xdata");
    let end = at + lines[at..].iter().position(|s| s.trim() == "}").expect("end of the list");
    assert_eq!(lines[at + 4..end].iter().map(|s| s.trim()).collect::<Vec<_>>()[..5], ["1002", "{", "1070", "50", "1040"]);
    assert_eq!(end - at, 11, "the jog angle is the only entry");
    [&lines[..at], &lines[end + 1..]].concat().join("\r\n")
}

#[test]
fn jog_angle_is_also_written_in_radians_in_xdata_from_2004() {
    // A CADCraft that reads group 50 as radians applies the xdata over it, so it keeps the angle.
    let text = dxf_2018();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.windows(4).position(|w| w == ["1001", "CADCRAFT", "1000", "DIMVARS"]).expect("DIMVARS xdata");
    let entry = lines[at..].windows(4).find(|w| w[0] == "1070" && w[1] == "50").expect("jog angle entry");
    assert_eq!(entry[2], "1040");
    assert!((entry[3].parse::<f64>().unwrap() - 30f64.to_radians()).abs() < 1e-9, "{}", entry[3]);
    // The group is still degrees, and a reader finds the angle from either.
    let read = |t: &str| read_dxf(t.as_bytes()).unwrap().dim_style("Detail").unwrap().jog_angle;
    assert!((read(&text) - 30.0).abs() < 1e-9);
    assert!((read(&without_jog_xdata(&text)) - 30.0).abs() < 1e-9);
    let no_group = text.replacen("\r\n 50\r\n30.0\r\n", "\r\n 50\r\n1e300\r\n", 1);
    assert_ne!(no_group, text);
    assert!((read(&no_group) - 30.0).abs() < 1e-9);
    // A group edited by another program wins over the xdata it left as it was.
    let edited = text.replacen("\r\n 50\r\n30.0\r\n", "\r\n 50\r\n60.0\r\n", 1);
    assert_ne!(edited, text);
    assert!((read(&edited) - 60.0).abs() < 1e-9);
    // A default angle needs no xdata.
    let mut plain = drawing();
    plain.dim_styles.iter_mut().for_each(|s| s.jog_angle = 45.0);
    let opts = SaveOptions { version: Some(Version::R2018), binary: false };
    let text = String::from_utf8(cadcraft_io::write_with(&plain, "x.dxf", &opts).unwrap()).unwrap();
    assert!(!text.contains("DIMVARS"));
}

#[test]
fn jog_angle_saved_in_radians_in_a_group_still_reads() {
    // CADCraft wrote group 50 in radians before #4757, and no xdata.
    let text = without_jog_xdata(&dxf_2018());
    let detail = |value: &str| {
        let old = text.replacen("\r\n 50\r\n30.0\r\n", &format!("\r\n 50\r\n{value}\r\n"), 1);
        assert_ne!(old, text);
        read_dxf(old.as_bytes()).unwrap().dim_style("Detail").unwrap().clone()
    };
    for deg in [5.0, 30.0, 60.0, 90.0_f64] {
        assert_eq!(detail(&deg.to_radians().to_string()), DimStyle { jog_angle: deg, ..styled() });
    }
    // An angle no style takes in either unit keeps the default.
    for value in ["0.0", "2.0", "120.0", "-30.0", "1e300"] {
        assert_eq!(detail(value), DimStyle { jog_angle: 45.0, ..styled() }, "{value}");
    }
}

#[test]
fn header_jog_angle_is_written_in_radians() {
    let text = dxf_2018();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.iter().position(|l| *l == "$DIMJOGANG").expect("$DIMJOGANG is written");
    let jog = lines[at + 2].parse::<f64>().unwrap();
    assert!((jog - 45f64.to_radians()).abs() < 1e-9, "{jog}");
}

/// The DXF a DWG is read through has group 50 in degrees too. The DWG is made from our 2018 DXF
/// without the xdata, so the angle is in its DIMSTYLE object, not in CADCraft's xdata.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_style_jog_angle_is_read() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = craft_dwg::dxf_to_dwg_as(without_jog_xdata(&dxf_2018()).as_bytes(), Version::R2018.code()).unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let jog = back.dim_style("Detail").unwrap().jog_angle;
    assert!((jog - 30.0).abs() < 1e-6, "{jog}");
}
