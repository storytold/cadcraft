//! DIMTFILL (group 69) and DIMTFILLCLR (group 70) survive DXF: as DIMSTYLE groups from R2007,
//! after the record's own flags (also 70) and only when set, and in the style's `CADCRAFT`
//! "DIMVARS" xdata in older files. The `*D` block of a dimension with DIMTFILL 2 holds the background as a SOLID.

use cadcraft_color::Color;
use cadcraft_doc::{Common, DimKind, DimStyle, Dimension, Drawing, EntityKind, Space};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::{SaveOptions, Version};
use cadcraft_render::{DisplayList, Kind};

fn filled() -> DimStyle {
    DimStyle { name: "Fill".into(), text_fill: 2, text_fill_color: Color::Index(3), ..DimStyle::default() }
}

fn drawing() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(filled());
    d
}

fn dxf(d: &Drawing, v: Version) -> String {
    String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &SaveOptions { version: Some(v), binary: false }).unwrap()).unwrap()
}

/// The DIMSTYLE record named `name`, as trimmed lines.
fn record<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let l: Vec<&str> = text.lines().map(str::trim).collect();
    let at = l.windows(2).position(|w| w == ["2", name]).unwrap();
    let end = l[at..].windows(2).position(|w| w == ["0", "DIMSTYLE"] || w == ["0", "ENDTAB"]).map_or(l.len(), |e| at + e);
    l[at..end].to_vec()
}

#[test]
fn text_fill_roundtrips_in_the_dimstyle_table() {
    let d = drawing();
    for v in [Version::R2007, Version::R2018] {
        let text = dxf(&d, v);
        let rec = record(&text, "Fill");
        let groups: Vec<(&str, &str)> = rec.chunks(2).filter_map(|p| Some((*p.first()?, *p.get(1)?))).collect();
        assert!(groups.contains(&("69", "2")), "{v:?}: DIMTFILL as group 69");
        let seventies: Vec<&str> = groups.iter().filter(|g| g.0 == "70").map(|g| g.1).collect();
        assert_eq!(seventies, ["0", "3"], "{v:?}: the flags, then DIMTFILLCLR");
        assert!(!rec.contains(&"DIMVARS"), "{v:?}: no xdata");
        let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
        assert_eq!(back.dim_style("Fill").unwrap(), &filled(), "{v:?}");
    }
    for v in [Version::R2000, Version::R2004] {
        let text = dxf(&d, v);
        let rec = record(&text, "Fill");
        assert!(!rec.chunks(2).any(|p| p[0] == "69"), "{v:?}: no group 69");
        assert!(rec.windows(4).any(|w| w == ["1070", "69", "1070", "2"]), "{v:?}: DIMTFILL in the xdata");
        assert!(rec.windows(4).any(|w| w == ["1070", "70", "1070", "3"]), "{v:?}: DIMTFILLCLR in the xdata");
        let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
        assert_eq!(back.dim_style("Fill").unwrap(), &filled(), "{v:?}");
    }
}

#[test]
fn unset_text_fill_writes_no_groups() {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(DimStyle { name: "Plain".into(), ..DimStyle::default() });
    d.dim_styles.push(DimStyle { name: "Canvas".into(), text_fill: 1, ..DimStyle::default() });
    let text = dxf(&d, Version::R2018);
    let groups = |name| -> Vec<(String, String)> {
        record(&text, name).chunks(2).filter_map(|p| Some((p.first()?.to_string(), p.get(1)?.to_string()))).collect()
    };
    let plain = groups("Plain");
    // The record's flags are its only 70.
    assert_eq!(plain.iter().filter(|g| g.0 == "70").count(), 1, "{plain:?}");
    assert!(!plain.iter().any(|g| g.0 == "69"), "{plain:?}");
    let canvas = groups("Canvas");
    assert!(canvas.contains(&("69".into(), "1".into())), "{canvas:?}");
    assert_eq!(canvas.iter().filter(|g| g.0 == "70").count(), 1, "the default DIMTFILLCLR is not written: {canvas:?}");
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.dim_style("Plain").unwrap().text_fill, 0);
    assert_eq!(back.dim_style("Canvas").unwrap().text_fill, 1);
}

#[test]
fn hostile_text_fill_groups_fall_back_to_defaults() {
    let text = dxf(&drawing(), Version::R2018);
    for (fill, color) in [("99", "3"), ("-5", "3"), ("2", "40000"), ("2", "-7")] {
        let edited = text.replacen(" 69\r\n2\r\n 70\r\n3\r\n", &format!(" 69\r\n{fill}\r\n 70\r\n{color}\r\n"), 1);
        assert_ne!(edited, text, "groups replaced");
        let back = cadcraft_io::read_dxf(edited.as_bytes()).unwrap();
        let st = back.dim_style("Fill").unwrap();
        assert!(st.text_fill <= 2, "{fill}/{color}: {}", st.text_fill);
    }
}

#[test]
fn record_flags_are_not_read_as_dimtfillclr() {
    let text = dxf(&drawing(), Version::R2018);
    // Flags 64 (referenced) and no DIMTFILLCLR group: the color stays ByBlock.
    let edited =
        text.replacen("  2\r\nFill\r\n 70\r\n0\r\n", "  2\r\nFill\r\n 70\r\n64\r\n", 1).replacen(" 69\r\n2\r\n 70\r\n3\r\n", " 69\r\n2\r\n", 1);
    assert!(edited.contains("  2\r\nFill\r\n 70\r\n64\r\n"), "flags edited");
    assert!(edited.contains(" 69\r\n2\r\n") && !edited.contains(" 69\r\n2\r\n 70\r\n3\r\n"), "DIMTFILLCLR removed");
    let back = cadcraft_io::read_dxf(edited.as_bytes()).unwrap();
    let st = back.dim_style("Fill").unwrap();
    assert_eq!((st.text_fill, st.text_fill_color), (2, Color::ByBlock));
}

#[test]
fn reopened_dimension_keeps_its_background_mask() {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(DimStyle { name: "Fill".into(), text_fill: 1, ..DimStyle::default() });
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(Dimension { style: "Fill".into(), ..linear() })).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::Dimension(dm) if dm.block.is_some())), "read with its block");
    let list = cadcraft_render::build(&back, &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.prims.iter().filter(|p| p.kind == cadcraft_render::Kind::Mask).count(), 1);
}

#[test]
fn reopened_color_fill_is_drawn_once() {
    let mut d = drawing();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(Dimension { style: "Fill".into(), ..linear() })).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let list = cadcraft_render::build(&back, &Space::Model, &cadcraft_render::Options::default());
    // The block's SOLID in DIMTFILLCLR (color 3, green) is the background; no second one is added.
    let green = list.prims.iter().filter(|p| p.kind == cadcraft_render::Kind::Tris && p.color == cadcraft_color::Rgb(0, 255, 0)).count();
    assert_eq!(green, 1);
}

#[test]
fn reopened_inspection_frame_stays_over_the_background() {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(DimStyle { name: "Fill".into(), text_fill: 1, ..DimStyle::default() });
    let mut dm = Dimension { style: "Fill".into(), ..linear() };
    dm.marks.inspect = Some(cadcraft_doc::Inspection { shape: 1, label: "A".into(), rate: String::new() });
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let dm = back
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm.clone()),
            _ => None,
        })
        .unwrap();
    assert!(dm.block.is_some(), "read with its block");
    let corners = cadcraft_render::dimension_in(&back, &dm).text_fill;
    let (lo, hi) = corners.iter().fold((corners[0], corners[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let inside = |q: &cadcraft_geom::Vec2| q.x >= lo.x - 1e-6 && q.x <= hi.x + 1e-6 && q.y >= lo.y - 1e-6 && q.y <= hi.y + 1e-6;
    let list = cadcraft_render::build(&back, &Space::Model, &cadcraft_render::Options::default());
    let mask = list.prims.iter().position(|p| p.kind == cadcraft_render::Kind::Mask).unwrap();
    // The separator after the label, the frame's top and bottom: lines inside the background.
    let marks: Vec<usize> = list
        .prims
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == cadcraft_render::Kind::Polyline && list.points(p).len() == 2 && list.points(p).iter().all(inside))
        .map(|(i, _)| i)
        .collect();
    assert!(marks.len() >= 3 && marks.iter().all(|i| *i > mask), "{marks:?} after the mask at {mask}");
}

/// A linear dimension from (0, 0) to (10, 0) with its line at y = 5.
fn linear() -> Dimension {
    Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 5.0, 0.0),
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
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    }
}

#[test]
fn dimension_block_holds_the_text_background() {
    let mut d = drawing();
    // An inspection frame (top, bottom and two angular ends: six segments) goes over the background.
    let mut dm = Dimension { style: "Fill".into(), ..linear() };
    dm.marks.inspect = Some(cadcraft_doc::Inspection { shape: 1, label: String::new(), rate: String::new() });
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let name = back
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => dm.block.clone(),
            _ => None,
        })
        .unwrap();
    let ents: Vec<_> = back.block(&name).unwrap().entities.iter().cloned().collect();
    let solid = ents.iter().position(|e| matches!(e.kind, EntityKind::Solid(_)) && e.common.color == Color::Index(3));
    let mtext = ents.iter().position(|e| matches!(e.kind, EntityKind::MText(_)));
    assert!(solid.is_some() && solid < mtext, "the background before the text: {solid:?}, {mtext:?}");
    // Top and bottom are a LINE each, an end is one polyline of two segments.
    let segments = |e: &cadcraft_doc::Entity| match &e.kind {
        EntityKind::Line(_) => 1,
        EntityKind::LwPolyline(p) => p.vertices.len() - 1,
        _ => 0,
    };
    let segments_after: usize = ents.iter().skip(solid.unwrap_or(0)).map(|e| segments(e)).sum();
    assert_eq!(segments_after, 6, "the frame after the background, the other lines before it");
}

/// Saved as DXF and reopened, see [`a_dashed_arc_symbol_stays_as_drawn`].
#[test]
fn a_dashed_arc_symbol_survives_a_dxf_round_trip() {
    a_dashed_arc_symbol_stays_as_drawn("x.dxf");
}

/// The same as DWG.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_dashed_arc_symbol_survives_a_dwg_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    a_dashed_arc_symbol_stays_as_drawn("x.dwg");
}

/// Saves an arc length dimension with a dashed symbol over its text and DIMTFILL 1 as `file` and
/// reads it back: the symbol is one polyline of the `*D` block, drawn from that block it comes
/// after the text's background and the dimension line before it, and every line and dash lies
/// where the unsaved dimension draws it.
fn a_dashed_arc_symbol_stays_as_drawn(file: &str) {
    let mut d = Drawing::new_imperial();
    let dashed = cadcraft_doc::library::standard_linetypes_for(&d).into_iter().find(|l| l.name == "DASHED").unwrap();
    d.linetypes.push(dashed);
    // Text large enough that the symbol over it is several dashes long.
    let style = DimStyle { name: "Fill".into(), text_fill: 1, arc_symbol: 1, dim_linetype: "DASHED".into(), text_height: 4.0, ..DimStyle::default() };
    d.dim_styles.push(style);
    let dm = Dimension {
        kind: DimKind::ArcLength,
        defpt: Vec3::new(0.0, 60.0, 0.0),
        p13: Vec3::new(50.0, 0.0, 0.0),
        p14: Vec3::new(-50.0, 0.0, 0.0),
        style: "Fill".into(),
        ..linear()
    };
    let g = cadcraft_render::dimension_in(&d, &dm);
    let [symbol] = g.text_marks.as_slice() else { panic!("one mark: {:?}", g.text_marks) };
    let dim_lines: Vec<_> = g.curves.iter().filter(|i| *i != symbol).map(|i| &g.lines[*i]).collect();
    let symbol = &g.lines[*symbol];
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();

    let back = cadcraft_io::read(&cadcraft_io::write(&d, file).unwrap(), file).unwrap();
    let name = back
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => dm.block.clone(),
            _ => None,
        })
        .expect("read with its block");
    let same = |a: &[Vec2], b: &[Vec2]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.dist(*b) < 1e-6);
    let polylines = back
        .block(&name)
        .unwrap()
        .entities
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::LwPolyline(p) if same(&p.vertices.iter().map(|v| v.p).collect::<Vec<_>>(), symbol)))
        .count();
    assert_eq!(polylines, 1, "the symbol is one polyline of the block");

    // The places in the drawing order of the lines drawn along `run`.
    let along = |list: &DisplayList, run: &[Vec2]| -> Vec<usize> {
        let on_run = |q: &Vec2| {
            run.windows(2).any(|s| {
                let v = s[1] - s[0];
                let t = ((*q - s[0]).dot(v) / v.dot(v)).clamp(0.0, 1.0);
                q.dist(s[0] + v * t) < 1e-4
            })
        };
        list.prims.iter().enumerate().filter(|(_, p)| p.kind == Kind::Polyline && list.points(p).iter().all(on_run)).map(|(i, _)| i).collect()
    };
    let list = cadcraft_render::build(&back, &Space::Model, &cadcraft_render::Options::default());
    let mask = list.prims.iter().position(|p| p.kind == Kind::Mask).expect("a background");
    let marks = along(&list, symbol);
    assert!(!marks.is_empty() && marks.iter().all(|i| *i > mask), "the symbol {marks:?} after the background {mask}");
    let before: Vec<usize> = dim_lines.iter().flat_map(|run| along(&list, run)).collect();
    assert!(!before.is_empty() && before.iter().all(|i| *i < mask), "the dimension line {before:?} before the background {mask}");

    // Text left out: every line, so each dash of a patterned one.
    let options = cadcraft_render::Options { text: false, ..Default::default() };
    let lines = |d: &Drawing| -> Vec<Vec<Vec2>> {
        let list = cadcraft_render::build(d, &Space::Model, &options);
        list.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| list.points(p).to_vec()).collect()
    };
    let unsaved = cadcraft_render::build(&d, &Space::Model, &options);
    assert!(along(&unsaved, symbol).len() > 1, "the symbol is dashed");
    let (unsaved, reopened) = (lines(&d), lines(&back));
    let missing = |a: &[Vec<Vec2>], b: &[Vec<Vec2>]| a.iter().filter(|a| !b.iter().any(|b| same(a, b))).count();
    assert_eq!(
        (unsaved.len(), missing(&unsaved, &reopened), missing(&reopened, &unsaved)),
        (reopened.len(), 0, 0),
        "lines unsaved, not drawn after reopening, and new after reopening"
    );
}
