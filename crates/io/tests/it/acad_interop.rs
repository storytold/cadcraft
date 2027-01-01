//! What AutoCAD reads from CADCraft's DWG and DXF as it is, without recomputing it: justified
//! text's insertion point (#1050), DIMPOST (#1053), the current dimension style and its header
//! variables (#1051), the colours of a dimension's `*D` block (#1052) and the stored measurement
//! of a rotated linear dimension (#1054) and of angular dimensions.

use cadcraft_color::Color;
use cadcraft_doc::{Common, DimKind, DimStyle, Dimension, Drawing, EntityKind, HAlign, Space, Text, VAlign};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read, write_dxf, write_with};

fn dwg_roundtrip(d: &Drawing) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = write_with(d, "case.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    read(&dwg, "case.dwg").unwrap()
}

/// `(code, value)` pairs of a DXF, values trimmed.
fn tags(dxf: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = dxf.lines().collect();
    lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim().to_string()))).collect()
}

fn text(value: &str, at: Vec3, h: HAlign, v: VAlign) -> EntityKind {
    EntityKind::Text(Text {
        insert: at,
        align_pt: Some(at),
        height: 5.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: h,
        valign: v,
        backwards: false,
        upside_down: false,
    })
}

#[test]
fn justified_text_is_written_with_its_baseline_start_as_insertion_point() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), text("MIDDLE CENTER", Vec3::new(100.0, 50.0, 0.0), HAlign::Center, VAlign::Middle)).unwrap();
    d.add(&Space::Model, Common::default(), text("BOTTOM RIGHT", Vec3::new(100.0, 30.0, 0.0), HAlign::Right, VAlign::Bottom)).unwrap();
    let width = |s: &str| cadcraft_fonts::line_width(s, 5.0, 1.0);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    // DXF: group 10 is where the baseline starts, group 11 the alignment point.
    let t = tags(&write_dxf(&d));
    let texts: Vec<usize> = t.iter().enumerate().filter(|(_, (c, v))| *c == 0 && v == "TEXT").map(|(i, _)| i).collect();
    let group = |start: usize, code: i32| -> f64 { t[start..].iter().find(|(c, _)| *c == code).unwrap().1.parse().unwrap() };
    assert_eq!(texts.len(), 2);
    assert!(near(group(texts[0], 10), 100.0 - width("MIDDLE CENTER") / 2.0), "{}", group(texts[0], 10));
    assert!(near(group(texts[0], 11), 100.0));
    assert!(near(group(texts[1], 10), 100.0 - width("BOTTOM RIGHT")), "{}", group(texts[1], 10));

    // DWG: the same, through the bridge.
    let back = dwg_roundtrip(&d);
    let starts: Vec<(f64, f64)> = back
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Text(t) => Some((t.insert.x, t.align_pt.map_or(f64::NAN, |a| a.x))),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert!(near(starts[0].0, 100.0 - width("MIDDLE CENTER") / 2.0) && near(starts[0].1, 100.0), "{starts:?}");
    assert!(near(starts[1].0, 100.0 - width("BOTTOM RIGHT")) && near(starts[1].1, 100.0), "{starts:?}");
}

/// A metric drawing whose current style is S25 (text 0.25, 2 decimals, DIMSCALE 25, red lines,
/// green text), with one dimension.
fn s25(kind: DimKind, p13: Vec3, p14: Vec3, defpt: Vec3) -> Drawing {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(DimStyle {
        name: "S25".into(),
        scale: 25.0,
        text_height: 0.25,
        decimals: 2,
        dim_line_color: Color::from_aci(1),
        ext_line_color: Color::from_aci(1),
        text_color: Color::from_aci(3),
        ..DimStyle::default()
    });
    d.header.set_str("DIMSTYLE", "S25");
    let dm = Dimension {
        kind,
        defpt,
        text_mid: Vec3::ZERO,
        p13,
        p14,
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "S25".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    d
}

fn linear(d_rotation: f64) -> Drawing {
    s25(DimKind::Linear { rotation: d_rotation }, Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), Vec3::new(50.0, -20.0, 0.0))
}

#[test]
fn the_current_dimension_style_and_its_variables_reach_autocad() {
    let d = linear(0.0);
    let t = tags(&write_dxf(&d));
    let var = |name: &str| t.windows(2).find(|w| w[0] == (9, name.to_string())).map(|w| w[1].1.clone());
    assert_eq!(var("$DIMSTYLE").as_deref(), Some("S25"));
    assert_eq!(var("$DIMTXT").and_then(|v| v.parse::<f64>().ok()), Some(0.25));
    assert_eq!(var("$DIMDEC").as_deref(), Some("2"));
    assert_eq!(var("$DIMCLRT").as_deref(), Some("3"));
    // DIMPOST is written even when empty (#1053).
    let back = dwg_roundtrip(&d);
    assert_eq!(back.header.str("DIMSTYLE", ""), "S25", "the DWG keeps the current style");
    for s in &back.dim_styles {
        assert_eq!(s.post, "", "{}: DIMPOST stays empty, not \"<>\"", s.name);
    }
}

#[test]
fn a_dimension_block_takes_the_style_colours() {
    let d = linear(0.0);
    let t = tags(&write_dxf(&d));
    let blocks = t.iter().position(|(c, v)| *c == 2 && v == "BLOCKS").unwrap();
    let start = blocks + t[blocks..].iter().position(|(c, v)| *c == 2 && v.starts_with("*D")).unwrap();
    let end = start + t[start..].iter().position(|(c, v)| *c == 0 && v == "ENDBLK").unwrap();
    let mut colors: Vec<(String, i64)> = Vec::new();
    let mut kind = String::new();
    for (c, v) in &t[start..end] {
        match c {
            0 => kind = v.clone(),
            62 => colors.push((kind.clone(), v.parse().unwrap())),
            _ => {}
        }
    }
    assert!(colors.iter().any(|(k, c)| k == "LINE" && *c == 1), "{colors:?}");
    assert!(colors.iter().any(|(k, c)| k == "MTEXT" && *c == 3), "{colors:?}");
    assert!(!colors.iter().any(|(_, c)| *c == 0), "nothing ByBlock: {colors:?}");
}

#[test]
fn a_rotated_linear_dimension_stores_its_projected_length() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = s25(
        DimKind::Linear { rotation: std::f64::consts::FRAC_PI_2 },
        Vec3::new(-5.0, 0.0, 0.0),
        Vec3::new(0.0, 210.0, 0.0),
        Vec3::new(-40.0, 105.0, 0.0),
    );
    let dwg = write_with(&d, "case.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    let dxf = String::from_utf8(craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap();
    let t = tags(&dxf);
    let dim = t.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    let m: f64 = t[dim..].iter().find(|(c, _)| *c == 42).unwrap().1.parse().unwrap();
    assert!((m - 210.0).abs() < 1e-9, "group 42 = {m}");
}

/// Group 10 and the value of every TEXT in a DXF, in file order.
fn text_starts(dxf: &str) -> Vec<(String, cadcraft_geom::Vec2)> {
    let t = tags(dxf);
    let mut out = Vec::new();
    for (i, (c, v)) in t.iter().enumerate() {
        if *c == 0 && v == "TEXT" {
            let end = t[i + 1..].iter().position(|(c, _)| *c == 0).map_or(t.len(), |k| i + 1 + k);
            let g = |code: i32| t[i + 1..end].iter().find(|(c, _)| *c == code).map(|(_, v)| v.clone());
            let num = |code: i32| g(code).and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN);
            out.push((g(1).unwrap_or_default(), cadcraft_geom::Vec2::new(num(10), num(20))));
        }
    }
    out
}

/// Justified TEXT made in CADCraft (insertion point = alignment point) is written with its
/// baseline start in group 10, for every justification and rotated too: placed baseline-left at
/// the written group 10, each text covers what CADCraft draws for the justified one. Left Middle
/// and Left Bottom were kept at the alignment point, half or a third of a height off, because
/// that point passed for AutoCAD's own (test by @lee-cyrille-maskell, from their fix for #1050).
#[test]
fn justified_text_made_here_writes_its_baseline_start_for_every_justification() {
    use HAlign::{Center, Left, Right};
    use VAlign::{Baseline, Bottom, Top};
    let just = [
        (Left, Baseline),
        (Center, Baseline),
        (Right, Baseline),
        (HAlign::Middle, Baseline),
        (Left, Top),
        (Center, Top),
        (Right, Top),
        (Left, VAlign::Middle),
        (Center, VAlign::Middle),
        (Right, VAlign::Middle),
        (Left, Bottom),
        (Center, Bottom),
        (Right, Bottom),
    ];
    let mut d = Drawing::new_imperial();
    let mut made = Vec::new();
    for (i, &(h, v)) in just.iter().enumerate() {
        for rotation in [0.0, 0.5] {
            let at = Vec3::new(100.0, 400.0 - 22.0 * i as f64, 0.0);
            let left = h == Left && v == Baseline;
            let t = Text {
                insert: at,
                align_pt: if left { None } else { Some(at) },
                height: 5.0,
                value: format!("{h:?} {v:?} {rotation} Hxg"),
                rotation,
                width_factor: 0.8,
                oblique: 0.0,
                style: "Standard".into(),
                halign: h,
                valign: v,
                backwards: false,
                upside_down: false,
            };
            d.add(&Space::Model, Common::default(), EntityKind::Text(t.clone())).unwrap();
            made.push(t);
        }
    }
    let dxf = write_dxf(&d);
    let starts = text_starts(&dxf);
    assert_eq!(starts.len(), made.len());
    let near = |a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
    for (t, (value, p)) in made.iter().zip(&starts) {
        assert_eq!(&t.value, value);
        let (_, want) = cadcraft_render::place_text_entity(&d, t, &t.value);
        let start = Text { insert: Vec3::new(p.x, p.y, 0.0), align_pt: None, halign: Left, valign: Baseline, ..t.clone() };
        let (_, got) = cadcraft_render::place_text_entity(&d, &start, &start.value);
        assert!(near(got.min, want.min) && near(got.max, want.max), "{value}: drawn {want:?}, from group 10 {got:?}");
    }
    // Read back and saved again, group 10 stays put.
    let back = read(dxf.as_bytes(), "t.dxf").unwrap();
    assert_eq!(text_starts(&write_dxf(&back)), starts);
}

fn with_linear_factor(mut d: Drawing, factor: f64) -> Drawing {
    d.dim_styles.last_mut().expect("S25").linear_factor = factor;
    d
}

#[test]
fn stored_linear_measurements_include_dimlfac_but_angles_stay_in_radians() {
    let linear_case = with_linear_factor(linear(0.0), 100.0);
    assert!((stored_measurement(&linear_case) - 10000.0).abs() < 1e-7, "linear and its DIMLFAC=100 style");
    let aligned = with_linear_factor(s25(DimKind::Aligned, Vec3::ZERO, Vec3::new(3.0, 4.0, 0.0), Vec3::new(0.0, -5.0, 0.0)), 100.0);
    assert!((stored_measurement(&aligned) - 500.0).abs() < 1e-7, "aligned");
    let radius = with_linear_factor(s25(DimKind::Radius, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO), 100.0);
    let radius = {
        let mut d = radius;
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.p15 = Vec3::new(2.5, 0.0, 0.0);
            }
        })
        .unwrap();
        d
    };
    assert!((stored_measurement(&radius) - 250.0).abs() < 1e-7, "radius");
    let diameter = with_linear_factor(s25(DimKind::Diameter, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO), 100.0);
    let diameter = {
        let mut d = diameter;
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.p15 = Vec3::new(5.0, 0.0, 0.0);
            }
        })
        .unwrap();
        d
    };
    assert!((stored_measurement(&diameter) - 500.0).abs() < 1e-7, "diameter");
    let ordinate = with_linear_factor(
        s25(DimKind::Ordinate { x_type: true, rotation: 0.0 }, Vec3::new(4.0, 0.0, 0.0), Vec3::new(5.0, 1.0, 0.0), Vec3::ZERO),
        100.0,
    );
    let ordinate_measurement = stored_measurement_dxf(&ordinate);
    assert!((ordinate_measurement - 400.0).abs() < 1e-7, "ordinate: {ordinate_measurement}");
    let arc = with_linear_factor(
        s25(
            DimKind::ArcLength,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(std::f64::consts::SQRT_2, std::f64::consts::SQRT_2, 0.0),
        ),
        100.0,
    );
    assert!((stored_measurement_dxf(&arc) - std::f64::consts::PI * 100.0).abs() < 1e-7, "arc length");
    let overridden = with_linear_factor(linear(0.0), 100.0);
    let overridden = {
        let mut d = overridden;
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.overrides.insert("DIMLFAC".into(), serde_json::json!(2.0));
            }
        })
        .unwrap();
        d
    };
    assert!((stored_measurement(&overridden) - 200.0).abs() < 1e-9, "a dimension's own DIMLFAC override wins");
    let angular = with_linear_factor(s25(DimKind::Angular3P, polar(0.0, 20.0), polar(90.0, 20.0), polar(45.0, 15.0)), 100.0);
    assert!((stored_measurement(&angular) - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "DIMLFAC never scales an angle");
    let control = with_linear_factor(linear(0.0), 1.0);
    assert!((stored_measurement(&control) - 100.0).abs() < 1e-9, "DIMLFAC=1 keeps the raw measurement");
}

#[test]
fn negative_dimlfac_follows_the_dimension_space() {
    let model = with_linear_factor(linear(0.0), -2.0);
    assert!((stored_measurement(&model) - 100.0).abs() < 1e-9, "model space uses 1.0 when DIMLFAC is negative");

    let entity = model.model.iter().next().expect("the linear dimension");
    let mut paper = Drawing::new_metric();
    paper.dim_styles = model.dim_styles.clone();
    paper.add(&Space::Paper("Layout1".into()), entity.common.clone(), entity.kind.clone()).unwrap();
    assert!((stored_measurement(&paper) - 200.0).abs() < 1e-9, "paper space uses the absolute DIMLFAC");
}

/// The number in the text of the dimension block CADCraft's direct DXF output writes.
fn block_text_value(d: &Drawing) -> f64 {
    block_text_value_in(&write_dxf(d))
}

/// The same number in the DXF read back from `d`'s DWG.
fn block_text_value_dwg(d: &Drawing) -> f64 {
    block_text_value_in(&dxf_of_dwg(d))
}

fn block_text_value_in(dxf: &str) -> f64 {
    let t = tags(dxf);
    let mtext = t.iter().position(|(c, v)| *c == 0 && v == "MTEXT").expect("the dimension block's text");
    let text = &t[mtext..].iter().find(|(c, _)| *c == 1).expect("its group 1").1;
    let value = text.rsplit(';').next().unwrap_or(text);
    value.chars().filter(|c| c.is_ascii_digit() || matches!(c, '-' | '.')).collect::<String>().parse().unwrap()
}

#[test]
fn negative_dimlfac_text_follows_the_dimension_space() {
    let model = with_linear_factor(linear(0.0), -2.0);
    let raw = block_text_value(&with_linear_factor(linear(0.0), 1.0));
    assert!(raw > 0.0);
    let in_model = block_text_value(&model);
    assert!((in_model - raw).abs() < 1e-9, "model space writes the measurement unscaled, not {in_model}");

    let entity = model.model.iter().next().expect("the linear dimension");
    let mut paper = Drawing::new_metric();
    paper.dim_styles = model.dim_styles.clone();
    paper.add(&Space::Paper("Layout1".into()), entity.common.clone(), entity.kind.clone()).unwrap();
    let in_paper = block_text_value(&paper);
    assert!((in_paper - 2.0 * raw).abs() < 1e-9, "paper space writes it times the absolute DIMLFAC, not {in_paper}");

    // DWG goes through the same writer.
    let (in_model, in_paper) = (block_text_value_dwg(&model), block_text_value_dwg(&paper));
    assert!((in_model - raw).abs() < 1e-9 && (in_paper - 2.0 * raw).abs() < 1e-9, "DWG: model {in_model}, paper {in_paper}, unscaled {raw}");
}

#[test]
fn negative_dimlfac_text_midpoint_follows_the_dimension_space() {
    // Text over the first extension line (DIMJUST 3) sits further along it the longer it is.
    let in_paper = |factor: f64| {
        let mut model = with_linear_factor(linear(0.0), factor);
        model.dim_styles.last_mut().expect("S25").text_just = 3;
        let entity = model.model.iter().next().expect("the linear dimension");
        let mut paper = Drawing::new_metric();
        paper.dim_styles = model.dim_styles.clone();
        paper.add(&Space::Paper("Layout1".into()), entity.common.clone(), entity.kind.clone()).unwrap();
        text_midpoint_dxf(&paper)
    };
    let (scaled, negative, unscaled) = (in_paper(1000.0), in_paper(-1000.0), in_paper(1.0));
    assert!((scaled.1 - unscaled.1).abs() > 1e-6, "the longer number moves the text: {scaled:?} vs {unscaled:?}");
    assert!(
        (negative.0 - scaled.0).abs() < 1e-9 && (negative.1 - scaled.1).abs() < 1e-9,
        "paper space places it as DIMLFAC 1000: {negative:?} vs {scaled:?}"
    );
}

#[test]
fn negative_dimlfac_on_a_later_layout_writes_paper_space_values() {
    // Layouts after the first are written inside their *Paper_Space blocks, not in ENTITIES.
    let on_layout = |layout: &str| {
        let mut model = with_linear_factor(linear(0.0), -1000.0);
        model.dim_styles.last_mut().expect("S25").text_just = 3;
        let entity = model.model.iter().next().expect("the linear dimension");
        let mut paper = Drawing::new_metric();
        paper.dim_styles = model.dim_styles.clone();
        paper.add(&Space::Paper(layout.into()), entity.common.clone(), entity.kind.clone()).unwrap();
        (stored_measurement_dxf(&paper), text_midpoint_dxf(&paper), block_text_value(&paper))
    };
    let (first, later) = (on_layout("Layout1"), on_layout("Layout2"));
    assert!((first.0 - 100_000.0).abs() < 1e-6 && (first.2 - first.0).abs() < 1e-6, "the first layout: {first:?}");
    assert!((later.2 - later.0).abs() < 1e-6, "group 42 and the block text agree on a later layout: {later:?}");
    assert!((later.0 - first.0).abs() < 1e-6, "group 42 as on the first layout: {later:?} vs {first:?}");
    assert!((later.1.0 - first.1.0).abs() < 1e-9 && (later.1.1 - first.1.1).abs() < 1e-9, "group 11 as on the first layout: {later:?} vs {first:?}");
}

/// Group 11 (the text midpoint) in CADCraft's direct DXF output.
fn text_midpoint_dxf(d: &Drawing) -> (f64, f64) {
    let t = tags(&write_dxf(d));
    let dim = t.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    let group = |code: i32| t[dim..].iter().find(|(c, _)| *c == code).unwrap().1.parse::<f64>().unwrap();
    (group(11), group(21))
}

/// Group 42 in CADCraft's direct DXF output.
fn stored_measurement_dxf(d: &Drawing) -> f64 {
    let t = tags(&write_dxf(d));
    let dim = t.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    t[dim..].iter().find(|(c, _)| *c == 42).unwrap().1.parse().unwrap()
}

/// The DXF of `d`'s DWG.
fn dxf_of_dwg(d: &Drawing) -> String {
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = write_with(d, "case.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    String::from_utf8(craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap()
}

/// Group 42 of a dimension in the DXF AutoCAD reads from `d`'s DWG.
fn stored_measurement(d: &Drawing) -> f64 {
    let t = tags(&dxf_of_dwg(d));
    let dim = t.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    t[dim..].iter().find(|(c, _)| *c == 42).unwrap().1.parse().unwrap()
}

fn polar(deg: f64, r: f64) -> Vec3 {
    let a = deg.to_radians();
    Vec3::new(r * a.cos(), r * a.sin(), 0.0)
}

/// Angular dimensions store their angle too, in radians as AutoCAD does (0.0 in 0.6.2).
#[test]
fn an_angular_dimension_stores_its_angle_in_radians() {
    // Three points: vertex (p15) at the origin, legs through p13 and p14, the arc through defpt.
    for deg in [60.0, 174.0] {
        let d = s25(DimKind::Angular3P, polar(0.0, 20.0), polar(deg, 20.0), polar(deg / 2.0, 15.0));
        let m = stored_measurement(&d);
        assert!((m - f64::to_radians(deg)).abs() < 1e-9, "{deg}°: group 42 = {m}");
    }
    // Two lines, 120° apart: p13-p14 and defpt-p15, the arc through p16.
    let mut d = s25(DimKind::Angular, polar(0.0, 5.0), polar(0.0, 20.0), polar(120.0, 5.0));
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.p15 = polar(120.0, 20.0);
            dm.p16 = polar(60.0, 15.0);
        }
    })
    .unwrap();
    let m = stored_measurement(&d);
    assert!((m - f64::to_radians(120.0)).abs() < 1e-9, "two lines: group 42 = {m}");
}

/// A justified text read from AutoCAD keeps AutoCAD's insertion point (exact for its own fonts)
/// when it is near CADCraft's; only a stale one (the alignment point, or a text that has since
/// changed length) is replaced.
#[test]
fn an_insertion_point_from_autocad_is_kept() {
    let mut d = Drawing::new_metric();
    let at = Vec3::new(100.0, 50.0, 0.0);
    let ours = 100.0 - cadcraft_fonts::line_width("MIDDLE CENTER", 5.0, 1.0) / 2.0;
    let mut k = text("MIDDLE CENTER", at, HAlign::Center, VAlign::Middle);
    if let EntityKind::Text(t) = &mut k {
        // AutoCAD's font is a little narrower than CADCraft's.
        t.insert = Vec3::new(ours + 2.5, 47.5, 0.0);
    }
    d.add(&Space::Model, Common::default(), k).unwrap();
    let t = tags(&write_dxf(&d));
    let i = t.iter().position(|(c, v)| *c == 0 && v == "TEXT").unwrap();
    let x: f64 = t[i..].iter().find(|(c, _)| *c == 10).unwrap().1.parse().unwrap();
    assert!((x - (ours + 2.5)).abs() < 1e-9, "kept: {x}");
}

/// A justified text read from a file and then changed is written with the baseline start of what
/// it now shows, however small the change; one left untouched keeps the group 10 it was read
/// with, even where that differs a little from CADCraft's own (#3729). A string one letter longer
/// moves the start by less than the tolerance that keeps another program's group 10.
#[test]
fn an_edited_justified_text_writes_its_new_baseline_start() {
    use HAlign::{Center, Right};
    use VAlign::Baseline;
    let just = [(Center, Baseline), (HAlign::Middle, Baseline), (Right, Baseline), (Center, VAlign::Middle)];
    let mut d = Drawing::new_metric();
    for (i, &(h, v)) in just.iter().enumerate() {
        d.add(&Space::Model, Common::default(), text("ABCDEFGHIJ", Vec3::new(100.0, 20.0 * i as f64, 0.0), h, v)).unwrap();
    }
    // Another program's font: its baseline starts a little off CADCraft's.
    let ours = text_starts(&write_dxf(&d));
    let handles: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    for (h, (_, p)) in handles.iter().zip(&ours) {
        d.modify_entity(*h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.insert = Vec3::new(p.x + 0.3, p.y - 0.1, 0.0)
            }
        })
        .unwrap();
    }
    for back in [read(write_dxf(&d).as_bytes(), "t.dxf").unwrap(), dwg_roundtrip(&d)] {
        let read_starts = text_starts(&write_dxf(&back));
        let mut edited = back.clone();
        let handles: Vec<_> = edited.model.iter().map(|e| e.handle).collect();
        for h in &handles {
            edited
                .modify_entity(*h, |e| {
                    if let EntityKind::Text(t) = &mut e.kind {
                        t.value = "ABCDEFGHIJK".into()
                    }
                })
                .unwrap();
        }
        let texts: Vec<Text> = edited.model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.clone()) } else { None }).collect();
        let written = write_dxf(&edited);
        let starts = text_starts(&written);
        let near = |a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
        assert_eq!(starts.len(), texts.len());
        for ((t, (_, p)), (_, stale)) in texts.iter().zip(&starts).zip(&read_starts) {
            let (_, want) = cadcraft_render::place_text_entity(&edited, t, &t.value);
            let start = Text { insert: Vec3::new(p.x, p.y, 0.0), align_pt: None, halign: HAlign::Left, valign: Baseline, ..t.clone() };
            let (_, got) = cadcraft_render::place_text_entity(&edited, &start, &start.value);
            assert!(near(got.min, want.min) && near(got.max, want.max), "{:?}: drawn {want:?}, from group 10 {got:?}", t.halign);
            assert!(!near(*p, *stale), "{:?}: group 10 still {stale:?}", t.halign);
        }
        // Group 11 is the text's own alignment point, unchanged by the edit.
        let seconds = |s: &str| tags(s).into_iter().filter(|(c, _)| *c == 11).collect::<Vec<_>>();
        assert_eq!(seconds(&written), seconds(&write_dxf(&back)));
        // Untouched, the text keeps the group 10 it was read with.
        let starts_before: Vec<_> =
            d.model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.insert.xy()) } else { None }).collect();
        for ((_, p), q) in read_starts.iter().zip(&starts_before) {
            assert!(near(*p, *q), "untouched: {p:?}, read {q:?}");
        }
        // Moved and turned as a whole, it keeps that group 10, moved and turned with it.
        let turn = |q: Vec3| {
            let r = q.xy().rotate(0.5) + cadcraft_geom::Vec2::new(30.0, -40.0);
            Vec3::new(r.x, r.y, q.z)
        };
        let mut moved = back.clone();
        for h in &handles {
            moved
                .modify_entity(*h, |e| {
                    if let EntityKind::Text(t) = &mut e.kind {
                        t.insert = turn(t.insert);
                        t.align_pt = t.align_pt.map(turn);
                        t.rotation += 0.5;
                    }
                })
                .unwrap();
        }
        for ((_, p), q) in text_starts(&write_dxf(&moved)).iter().zip(&starts_before) {
            let q = turn(Vec3::new(q.x, q.y, 0.0)).xy();
            assert!(near(*p, q), "moved: {p:?}, read and moved {q:?}");
        }
    }
}

/// `dxf` with the group 10 of every TEXT moved by `dx`.
fn shift_text_starts(dxf: &str, dx: f64) -> String {
    let lines: Vec<&str> = dxf.lines().collect();
    let mut out = String::new();
    let mut in_text = false;
    for pair in lines.chunks(2) {
        let (code, value) = (pair[0].trim(), pair.get(1).copied().unwrap_or(""));
        if code == "0" {
            in_text = value.trim() == "TEXT";
        }
        let moved = if in_text && code == "10" { value.trim().parse::<f64>().ok().map(|x| (x + dx).to_string()) } else { None };
        out.push_str(pair[0]);
        out.push('\n');
        out.push_str(moved.as_deref().unwrap_or(value));
        out.push('\n');
    }
    out
}

/// A text nobody touched keeps the group 10 its file gave it, however far that is from where
/// CADCraft's font would start the baseline: another program's font can be much narrower or
/// wider, and an empty attribute has no width here at all. Only a text that has changed, or one
/// nothing is known about, is judged by that distance.
#[test]
fn an_untouched_justified_text_keeps_a_far_insertion_point() {
    let just = [(HAlign::Center, VAlign::Baseline), (HAlign::Right, VAlign::Baseline), (HAlign::Middle, VAlign::Baseline)];
    let mut d = Drawing::new_metric();
    for (i, &(h, v)) in just.iter().enumerate() {
        d.add(&Space::Model, Common::default(), text("ABCDEFGHIJ", Vec3::new(100.0, 20.0 * i as f64, 0.0), h, v)).unwrap();
    }
    // The file as another program might have written it: every baseline starts three text
    // heights further along than CADCraft's font puts it.
    let own = write_dxf(&d);
    let ours = text_starts(&own);
    let far = read(shift_text_starts(&own, 15.0).as_bytes(), "far.dxf").unwrap();
    for (name, back) in [("dxf", far.clone()), ("dwg", dwg_roundtrip(&far))] {
        let kept = text_starts(&write_dxf(&back));
        assert_eq!(kept.len(), ours.len());
        for ((_, p), (_, q)) in kept.iter().zip(&ours) {
            assert!((p.x - (q.x + 15.0)).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "{name}: written {p:?}, the file's own {:?}", (q.x + 15.0, q.y));
        }
    }
}

/// A justified text whose file stores its alignment point as its insertion point too (group 10
/// equal to group 11) is written with its baseline start, untouched or not: that point is no
/// program's baseline start, and a program that draws from group 10 would draw the text from the
/// wrong end (#1050).
#[test]
fn an_untouched_text_stored_at_its_alignment_point_is_given_its_baseline_start() {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n100.0\n20\n5.0\n40\n2.5\n1\nABCDEFGH\n72\n1\n11\n100.0\n21\n5.0\n0\nENDSEC\n0\nEOF\n";
    let d = read(dxf.as_bytes(), "t.dxf").unwrap();
    let starts = text_starts(&write_dxf(&d));
    assert_eq!(starts.len(), 1);
    let half = cadcraft_fonts::line_width("ABCDEFGH", 2.5, 1.0) / 2.0;
    assert!(starts[0].1.x < 100.0 - half / 2.0, "centred on x = 100, the baseline starts well left of it: {:?}", starts[0].1);
}

/// A stored point that all but coincides with the alignment point cannot show that the text's
/// height changed, since the two lie together at any height: such a text is given its baseline
/// start for the height it has now. So is one a little further off whose height changed a little.
#[test]
fn a_new_height_is_seen_on_a_text_stored_almost_at_its_alignment_point() {
    for (stored_x, new_height) in [(100.0000001, 10.0), (100.0001, 5.25)] {
        let dxf = format!(
            "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n{stored_x}\n20\n50.0\n40\n5.0\n1\nABCDEFGH\n72\n1\n11\n100.0\n21\n50.0\n0\nENDSEC\n0\nEOF\n"
        );
        let mut d = read(dxf.as_bytes(), "t.dxf").unwrap();
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).expect("a TEXT").handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.height = new_height
            }
        })
        .unwrap();
        let starts = text_starts(&write_dxf(&d));
        let half = cadcraft_fonts::line_width("ABCDEFGH", new_height, 1.0) / 2.0;
        assert!(starts[0].1.x < 100.0 - half / 2.0, "stored at {stored_x}, height now {new_height}: written {:?}", starts[0].1);
    }
}

/// Scaled as a whole (both points and the height), a text keeps the group 10 it was read with,
/// scaled with it: that is no change of the text.
#[test]
fn a_text_scaled_as_a_whole_keeps_its_stored_point() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), text("ABCDEFGHIJ", Vec3::new(100.0, 20.0, 0.0), HAlign::Center, VAlign::Baseline)).unwrap();
    let own = write_dxf(&d);
    let (_, ours) = text_starts(&own)[0].clone();
    let mut far = read(shift_text_starts(&own, 15.0).as_bytes(), "far.dxf").unwrap();
    let h = far.model.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).expect("a TEXT").handle;
    far.modify_entity(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            let twice = |p: Vec3| Vec3::new(p.x * 2.0, p.y * 2.0, p.z);
            (t.insert, t.align_pt, t.height) = (twice(t.insert), t.align_pt.map(twice), t.height * 2.0);
        }
    })
    .unwrap();
    let (_, written) = text_starts(&write_dxf(&far))[0].clone();
    assert!((written.x - 2.0 * (ours.x + 15.0)).abs() < 1e-6 && (written.y - 2.0 * ours.y).abs() < 1e-6, "written {written:?}");
}

/// The read-time record of an attribute follows the attribute, not its position in the INSERT:
/// with the attribute before it removed, an untouched one still keeps its far stored point.
#[test]
fn an_untouched_attribute_keeps_its_stored_point_when_one_before_it_is_removed() {
    let attrib = |x: f64, y: f64, value: &str, tag: &str| {
        format!("0\nATTRIB\n8\n0\n10\n{x}\n20\n{y}\n30\n0\n40\n2.5\n1\n{value}\n2\n{tag}\n70\n0\n72\n1\n11\n100.0\n21\n{y}\n31\n0\n")
    };
    let dxf = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n{}{}0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n",
        attrib(60.0, 5.0, "FIRST", "T1"),
        attrib(70.0, 15.0, "SECOND VALUE", "T2"),
    );
    let attrib_starts = |d: &Drawing| -> Vec<f64> {
        d.model
            .iter()
            .filter_map(
                |e| if let EntityKind::Insert(i) = &e.kind { Some(i.attribs.iter().map(|a| a.text.insert.x).collect::<Vec<_>>()) } else { None },
            )
            .flatten()
            .collect()
    };
    let mut d = read(dxf.as_bytes(), "t.dxf").unwrap();
    assert_eq!(attrib_starts(&d), [60.0, 70.0], "both centred on x = 100, each stored far from where this font starts it");
    let insert = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("an INSERT").handle;
    d.modify_entity(insert, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.remove(0);
        }
    })
    .unwrap();
    let back = attrib_starts(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
    assert!(back.len() == 1 && (back[0] - 70.0).abs() < 1e-6, "the attribute left is untouched and keeps its point: {back:?}");
}

/// The same for an Aligned or Fit attribute, whose height and width factor are the file's own
/// measure of the string (#3927): with an attribute before it removed, or one put before it, an
/// untouched one keeps them as read.
#[test]
fn an_untouched_fitted_attribute_keeps_its_read_size_when_one_before_it_is_removed_or_added() {
    // `fit` is group 72: 3 Aligned, 5 Fit, between x = 100 and x = 130.
    let attrib = |y: f64, value: &str, tag: &str, fit: u8, height: f64, width: f64| {
        format!(
            "0\nATTRIB\n8\n0\n10\n100.0\n20\n{y}\n30\n0\n40\n{height}\n1\n{value}\n41\n{width}\n2\n{tag}\n70\n0\n72\n{fit}\n11\n130.0\n21\n{y}\n31\n0\n"
        )
    };
    let dxf = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n\
         0\nATTRIB\n8\n0\n10\n60.0\n20\n5.0\n30\n0\n40\n2.5\n1\nFIRST\n2\nT1\n70\n0\n72\n1\n11\n100.0\n21\n5.0\n31\n0\n{}{}0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n",
        attrib(15.0, "FITTED", "T2", 5, 2.5, 0.6),
        attrib(25.0, "ALIGNED", "T3", 3, 1.25, 1.0),
    );
    // Tag, height and width factor of the two fitted attributes.
    let sizes = |d: &Drawing| -> Vec<(String, f64, f64)> {
        let attribs = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.attribs) } else { None }).flatten();
        attribs.filter(|a| a.tag != "T1").map(|a| (a.tag.clone(), a.text.height, a.text.width_factor)).collect()
    };
    let read_in = read(dxf.as_bytes(), "t.dxf").unwrap();
    let as_read = sizes(&read_in);
    assert_eq!(as_read.len(), 2);
    let insert = read_in.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("an INSERT").handle;
    let mut differ = Vec::new();
    for removed in [true, false] {
        let mut d = read_in.clone();
        d.modify_entity(insert, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                if removed {
                    i.attribs.remove(0);
                } else {
                    let again = i.attribs[0].clone();
                    i.attribs.insert(0, again);
                }
            }
        })
        .unwrap();
        let back = sizes(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
        assert_eq!(back.len(), 2, "removed {removed}");
        for ((tag, height, width), (_, h, w)) in as_read.iter().zip(&back) {
            if (height - h).abs() > 1e-9 || (width - w).abs() > 1e-9 {
                differ.push(format!(
                    "{tag} with the first {}: read {height} x {width}, written {h} x {w}",
                    if removed { "removed" } else { "doubled" }
                ));
            }
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}

/// Two Aligned attributes with the same string need not agree on its size (a file can say
/// anything): each keeps its own. With the attribute between them removed, the record of the
/// first is nearer to the second than its own, and read at another distance between the points;
/// the second must still take its own, not the first's scaled. Nor the first's as it is, where
/// the two were read at one distance and at two heights.
#[test]
fn an_aligned_attribute_takes_its_own_record_before_a_neighbours_scaled_one() {
    // The first attribute's second point and the second attribute's height.
    for (first_to_x, second_height) in [(105.0, 2.0), (110.0, 3.0)] {
        let mut d = read(two_aligned_attributes(first_to_x, second_height, true).as_bytes(), "t.dxf").unwrap();
        let as_read = aligned_heights(&d);
        assert_eq!(as_read.len(), 2);
        let insert = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("an INSERT").handle;
        d.modify_entity(insert, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.remove(1);
            }
        })
        .unwrap();
        let back = aligned_heights(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
        assert_eq!(back.len(), 2);
        for ((tag, height), (_, h)) in as_read.iter().zip(&back) {
            assert!((height - h).abs() < 1e-9, "{tag}: read with height {height}, written with {h} (first to {first_to_x})");
        }
    }
}

/// An Aligned attribute whose second point was moved has the height of its own record, scaled
/// with the distance. Not that of the attribute after it, which has the same string and was read
/// with its points as far apart as the first's are now: at a height of its own, or at the
/// height the first has, which makes the first look like the second untouched.
#[test]
fn a_moved_aligned_attribute_scales_its_own_record_not_a_neighbours_at_that_distance() {
    for second_height in [7.0, 2.0] {
        let mut d = read(two_aligned_attributes(105.0, second_height, false).as_bytes(), "t.dxf").unwrap();
        let as_read = aligned_heights(&d);
        let insert = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("an INSERT").handle;
        d.modify_entity(insert, |e| {
            if let EntityKind::Insert(i) = &mut e.kind
                && let Some(second) = &mut i.attribs[0].text.align_pt
            {
                second.x = 110.0;
            }
        })
        .unwrap();
        let back = aligned_heights(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
        assert_eq!((as_read.len(), back.len()), (2, 2));
        let (read_height, written) = (as_read[0].1, back[0].1);
        assert!((written - 2.0 * read_height).abs() < 1e-9, "twice as far apart, twice the height read ({read_height}): {written}");
        assert!((back[1].1 - as_read[1].1).abs() < 1e-9, "the second is untouched: {} then {}", as_read[1].1, back[1].1);
    }
}

/// The height last used with a text style (group 42) does not change how its texts are drawn: when
/// only that differs, an Aligned text is still as it was read and keeps the height of its file.
#[test]
fn an_aligned_attribute_keeps_its_height_whatever_height_its_style_last_had() {
    let mut d = read(two_aligned_attributes(105.0, 3.0, false).as_bytes(), "t.dxf").unwrap();
    let as_read = aligned_heights(&d);
    assert_eq!(as_read.len(), 2);
    d.text_styles.iter_mut().for_each(|s| s.last_height = 3.7);
    let back = aligned_heights(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
    assert_eq!(back.len(), 2);
    for ((tag, height), (_, h)) in as_read.iter().zip(&back) {
        assert!((height - h).abs() < 1e-9, "{tag}: read with height {height}, written with {h}");
    }
}

/// An INSERT with two Aligned attributes of one string, A and B, both from x = 100: A to
/// `first_to_x` at height 2, B to x = 110 at `second_height`. `between` puts a left-justified
/// attribute P between them.
fn two_aligned_attributes(first_to_x: f64, second_height: f64, between: bool) -> String {
    let aligned = |y: f64, to_x: f64, height: f64, tag: &str| {
        format!("0\nATTRIB\n8\n0\n10\n100.0\n20\n{y}\n30\n0\n40\n{height}\n1\nSAME\n2\n{tag}\n70\n0\n72\n3\n11\n{to_x}\n21\n{y}\n31\n0\n")
    };
    let p = "0\nATTRIB\n8\n0\n10\n60.0\n20\n15.0\n30\n0\n40\n2.5\n1\nBETWEEN\n2\nP\n70\n0\n72\n1\n11\n100.0\n21\n15.0\n31\n0\n";
    format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n{}{}{}0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n",
        aligned(5.0, first_to_x, 2.0, "A"),
        if between { p } else { "" },
        aligned(25.0, 110.0, second_height, "B"),
    )
}

/// Tag and height of the attributes [`two_aligned_attributes`] calls A and B.
fn aligned_heights(d: &Drawing) -> Vec<(String, f64)> {
    let attribs = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.attribs) } else { None }).flatten();
    attribs.filter(|a| a.tag != "P").map(|a| (a.tag.clone(), a.text.height)).collect()
}

/// An attribute with no value draws nothing, so nothing is drawn from the wrong end when its
/// stored point is its alignment point (group 10 equal to group 11). Untouched, it keeps that
/// point like other untouched text, whatever its justification.
#[test]
fn an_untouched_empty_attribute_stored_at_its_alignment_point_keeps_it() {
    // Centre, Right and Middle on the baseline; then Centre with Bottom, Middle and Top.
    let just = [(1, 0), (2, 0), (4, 0), (1, 1), (1, 2), (1, 3)];
    let attribs: String = just
        .iter()
        .enumerate()
        .map(|(i, (h, v))| {
            let y = 10.0 * i as f64;
            format!("0\nATTRIB\n8\n0\n10\n100.0\n20\n{y}\n30\n0\n40\n2.5\n1\n\n2\nT{i}\n70\n0\n72\n{h}\n74\n{v}\n11\n100.0\n21\n{y}\n31\n0\n")
        })
        .collect();
    let dxf = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n{attribs}0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n"
    );
    let starts = |d: &Drawing| -> Vec<(f64, f64)> {
        let attribs = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.attribs) } else { None }).flatten();
        attribs.map(|a| (a.text.insert.x, a.text.insert.y)).collect()
    };
    let d = read(dxf.as_bytes(), "t.dxf").unwrap();
    let stored = starts(&d);
    assert_eq!(stored.len(), just.len());
    let back = starts(&read(write_dxf(&d).as_bytes(), "t.dxf").unwrap());
    for (i, (p, q)) in stored.iter().zip(&back).enumerate() {
        assert!((p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9, "justification {:?}: stored {p:?}, written {q:?}", just[i]);
    }
}

/// Texts that name one style share its read-time copy: a sheet with thousands of attributes in
/// one style holds that style once.
#[test]
fn read_time_records_share_one_copy_of_a_style() {
    let text = |y: f64| format!("0\nTEXT\n8\n0\n10\n90.0\n20\n{y}\n40\n2.5\n1\nABC\n72\n1\n11\n100.0\n21\n{y}\n");
    let dxf = format!("0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nEOF\n", text(0.0), text(10.0));
    let d = read(dxf.as_bytes(), "t.dxf").unwrap();
    let styles: Vec<_> = d.foreign.text_fits.values().flatten().map(|(_, style)| style).collect();
    assert_eq!(styles.len(), 2, "a record for each centred text");
    assert!(std::sync::Arc::ptr_eq(styles[0], styles[1]));
}
