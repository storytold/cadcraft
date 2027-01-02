//! Plot style tables in plots and exports (issue #410): the PDF content stream carries the
//! table's colours and pen widths, layout SVG exports follow "Display plot styles", and the
//! page setup's table and flag survive a DXF round trip.

use cadcraft_color::Color;
use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{read_dxf, svg, write_dxf};
use serde_json::json;

fn layout_with_red_line() -> Drawing {
    let mut d = Drawing::new_metric();
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(100.0, 10.0, 0.0) });
    d.add(&Space::Paper("Layout1".into()), Common { color: Color::Index(1), ..Default::default() }, line).unwrap();
    d
}

/// The page content of Layout1's PDF with extra plot options.
fn pdf_text(d: &Drawing, extra: serde_json::Value) -> String {
    let mut opts = json!({"compress": false});
    if let (Some(o), Some(e)) = (opts.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    let bytes = cadcraft_io::plot(d, &Space::Paper("Layout1".into()), &opts).unwrap();
    crate::pdf_read::read(&bytes).content().to_string()
}

#[test]
fn pdf_uses_the_page_setup_table() {
    let mut d = layout_with_red_line();
    assert!(pdf_text(&d, json!({})).contains("1 0 0 RG"), "no table: red");
    d.layouts[0].page.plot_style_table = "monochrome.ctb".into();
    let mono = pdf_text(&d, json!({}));
    assert!(mono.contains("0 0 0 RG") && !mono.contains("1 0 0 RG"), "{mono}");
    // The plot's own option replaces the page setup's; "None" plots object colours.
    assert!(pdf_text(&d, json!({"plotStyleTable": "None"})).contains("1 0 0 RG"));
    let gray = pdf_text(&d, json!({"plotStyleTable": "grayscale.ctb"}));
    assert!(!gray.contains("1 0 0 RG") && !gray.contains("0 0 0 RG"), "red prints mid grey: {gray}");
}

#[test]
fn layout_svg_follows_display_plot_styles() {
    let mut d = layout_with_red_line();
    d.layouts[0].page.plot_style_table = "monochrome.ctb".into();
    let space = Space::Paper("Layout1".into());
    assert!(svg::export(&d, &space).contains("#ff0000"));
    d.layouts[0].page.show_plot_styles = true;
    let s = svg::export(&d, &space);
    assert!(!s.contains("#ff0000") && s.contains("#000000"), "{s}");
}

#[test]
fn layout_svg_plot_follows_display_plot_styles() {
    let mut d = layout_with_red_line();
    d.layouts[0].page.plot_style_table = "monochrome.ctb".into();
    let space = Space::Paper("Layout1".into());
    // The whole sheet, then the page setup's saved window (#1791).
    for (show, area) in [(false, "layout"), (true, "layout"), (false, "layout"), (false, "window"), (true, "window")] {
        d.layouts[0].page.show_plot_styles = show;
        d.layouts[0].page.plot_area = area.into();
        d.layouts[0].page.plot_window = [0.0, 0.0, 100.0, 100.0];
        let bytes = cadcraft_io::plotter::plot(&d, &space, &json!({"output": "svg"})).unwrap();
        let svg = String::from_utf8(bytes).unwrap();
        assert_eq!(svg.contains("#ff0000"), !show, "Display plot styles {show}, {area}: {svg}");
        if show {
            assert!(svg.contains("#000000"), "monochrome layout plot: {svg}");
        }
    }
}

#[test]
fn page_setup_table_and_display_flag_round_trip() {
    let mut d = layout_with_red_line();
    d.layouts[0].page.plot_style_table = "grayscale.ctb".into();
    d.layouts[0].page.show_plot_styles = true;
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    let page = &back.layout("Layout1").unwrap().page;
    assert_eq!(page.plot_style_table, "grayscale.ctb");
    assert!(page.show_plot_styles);
    assert!(!read_dxf(write_dxf(&layout_with_red_line()).as_bytes()).unwrap().layout("Layout1").unwrap().page.show_plot_styles);
}

#[test]
fn named_plot_styles_round_trip_through_the_plot_style_dictionary() {
    use cadcraft_doc::{Layer, PlotStyle, PlotStyleTable};
    let mut d = layout_with_red_line();
    d.layers.push(Layer { plot_style: "Black".into(), ..Layer::new("Walls") });
    let line = |y: f64| EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) });
    let named = d.add(&Space::Model, Common { plot_style: "Thick".into(), ..Default::default() }, line(0.0)).unwrap();
    let by_layer = d.add(&Space::Model, Common::default(), line(1.0)).unwrap();
    let mut pens = PlotStyleTable::named("pens.stb", "ours", vec![PlotStyle { name: "Thick".into(), lineweight: Some(70), ..PlotStyle::default() }]);
    pens.description = "office pens".into();
    d.plot_style_tables.push(pens.clone());
    let text = write_dxf(&d);
    assert!(text.contains("ACAD_PLOTSTYLENAME") && text.contains("ACDBPLACEHOLDER") && text.contains("ACDBDICTIONARYWDFLT"));
    assert!(text.contains("CADCRAFT_PLOTSTYLES"));
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.layer("Walls").unwrap().plot_style, "Black");
    assert_eq!(back.layer("0").unwrap().plot_style, "Normal");
    assert_eq!(back.entity(named).unwrap().common.plot_style, "Thick");
    assert_eq!(back.entity(by_layer).unwrap().common.plot_style, "ByLayer");
    assert_eq!(back.plot_style_tables, vec![pens]);
    // A drawing without named styles still writes the dictionary with Normal, and no tables.
    let plain = write_dxf(&Drawing::new_metric());
    assert!(plain.contains("ACAD_PLOTSTYLENAME") && !plain.contains("CADCRAFT_PLOTSTYLES"));
}

/// #2242: a ByBlock plot style is group 380 = 1 (AcDb::PlotStyleNameType); it was written like
/// ByLayer (no group at all) and read back as ByLayer.
#[test]
fn by_block_plot_style_round_trips() {
    let mut d = Drawing::new_metric();
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1.0, 0.0, 0.0) });
    let h = d.add(&Space::Model, Common { plot_style: "ByBlock".into(), ..Default::default() }, line).unwrap();
    let text = write_dxf(&d);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.windows(2).any(|w| w[0].trim() == "380" && w[1].trim() == "1"), "group 380 = 1 written");
    assert_eq!(read_dxf(text.as_bytes()).unwrap().entity(h).unwrap().common.plot_style, "ByBlock");
}

#[test]
fn pdf_applies_a_named_table_from_the_drawing() {
    use cadcraft_doc::{PlotStyle, PlotStyleTable};
    let mut d = layout_with_red_line();
    let blue = PlotStyleTable::named(
        "blue.stb",
        "",
        vec![PlotStyle { name: "Blue".into(), color: Some(cadcraft_color::Rgb(0, 0, 255)), ..PlotStyle::default() }],
    );
    d.plot_style_tables.push(blue);
    let space = Space::Paper("Layout1".into());
    let h = d.space(&space).unwrap().iter().next().unwrap().handle;
    d.modify_entity(h, |e| e.common.plot_style = "Blue".into()).unwrap();
    d.layouts[0].page.plot_style_table = "blue.stb".into();
    let text = pdf_text(&d, json!({}));
    assert!(text.contains("0 0 1 RG") && !text.contains("1 0 0 RG"), "{text}");
}

/// A table with exact `#RRGGBB` entries is saved as payload version 2, so a build that knows only
/// version 1 doesn't read it as its 255 indexed styles; tables without them stay at version 1, in
/// the record that build reads.
#[test]
fn exact_rgb_tables_are_written_as_a_newer_payload_version() {
    use cadcraft_doc::{PlotStyle, PlotStyleTable};
    let mut d = Drawing::new_metric();
    d.plot_style_tables.push(PlotStyleTable::builtin("monochrome.ctb").unwrap());
    assert!(write_dxf(&d).contains("{\"version\":1,"));
    let mut exact = PlotStyleTable::builtin("grayscale.ctb").unwrap();
    exact.styles.push(PlotStyle { name: "#3478B6".into(), color: Some(cadcraft_color::Rgb(1, 2, 3)), ..PlotStyle::default() });
    d.plot_style_tables.push(exact);
    let text = write_dxf(&d);
    let (first, second) = (text.find("{\"version\":1,").unwrap(), text.find("{\"version\":2,").unwrap());
    assert!(text[first..second].contains("monochrome.ctb") && !text[first..second].contains("grayscale.ctb"));
    assert_eq!(read_dxf(text.as_bytes()).unwrap().plot_style_tables, d.plot_style_tables);
    // The DWG bridge is unavailable on wasm and FreeBSD ARM64.
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        cadcraft_io::dwg_worker::allow_in_process();
        let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
        assert_eq!(cadcraft_io::read(&dwg, "x.dwg").unwrap().plot_style_tables, d.plot_style_tables);
    }
}

/// A file can hold two tables of one name (the app makes no such pair), and page setups use the
/// first. Saving keeps it the first, whichever of them has exact `#RRGGBB` entries.
#[test]
fn saving_keeps_which_of_two_tables_of_one_name_is_used() {
    use cadcraft_doc::{PlotStyle, PlotStyleTable, plot_style_table};
    let plain = PlotStyleTable::color_dependent("own.ctb", "", |_| None);
    let mut exact = PlotStyleTable::color_dependent("OWN.CTB", "", |_| None);
    exact.styles.push(PlotStyle { name: "#3478B6".into(), ..PlotStyle::default() });
    let other = PlotStyleTable::builtin("monochrome.ctb").unwrap();
    for [first, second] in [[&exact, &plain], [&plain, &exact]] {
        let mut d = Drawing::new_metric();
        d.plot_style_tables = vec![first.clone(), second.clone(), other.clone()];
        let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
        assert_eq!(plot_style_table(&back, "own.ctb").as_ref(), Some(first));
        // None of them is lost, and saving again changes nothing.
        assert_eq!(back.plot_style_tables.len(), 3);
        assert_eq!(read_dxf(write_dxf(&back).as_bytes()).unwrap().plot_style_tables, back.plot_style_tables);
    }
}

/// The reader trims table names, so two names that differ only by surrounding spaces are one name
/// to the writer too.
#[test]
fn saving_keeps_which_of_two_tables_is_used_when_names_differ_by_spaces() {
    use cadcraft_doc::{PlotStyle, PlotStyleTable, plot_style_table};
    let mut exact = PlotStyleTable::color_dependent("own.ctb", "", |_| None);
    exact.styles.push(PlotStyle { name: "#3478B6".into(), ..PlotStyle::default() });
    let plain = PlotStyleTable::color_dependent(" own.ctb ", "", |_| None);
    let mut d = Drawing::new_metric();
    d.plot_style_tables = vec![exact.clone(), plain];
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(back.plot_style_tables.len(), 2);
    assert_eq!(plot_style_table(&back, "own.ctb").as_ref(), Some(&exact));
}

/// A 3D polyline and a polyface mesh are saved as POLYLINE records, whose common properties the
/// reader takes a second time; that dropped the plot style.
#[test]
fn objects_saved_as_polyline_records_keep_their_plot_style() {
    use cadcraft_doc::{PolyfaceMesh, Polyline3d};
    let points = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0), Vec3::new(1.0, 1.0, 2.0)];
    let mut d = Drawing::new_metric();
    let mut saved = Vec::new();
    for style in ["ByBlock", "Thick"] {
        for kind in [
            EntityKind::Polyline3d(Polyline3d { points: points.clone(), closed: false }),
            EntityKind::PolyfaceMesh(PolyfaceMesh { vertices: points.clone(), faces: vec![[1, 2, 3, 0]] }),
        ] {
            let h = d.add(&Space::Model, Common { plot_style: style.into(), ..Default::default() }, kind).unwrap();
            saved.push((h, style));
        }
    }
    let check = |back: Drawing, route: &str| {
        for (h, style) in &saved {
            let e = back.entity(*h).unwrap();
            assert_eq!(e.common.plot_style, *style, "{route}: {:?}", e.kind);
        }
    };
    check(read_dxf(write_dxf(&d).as_bytes()).unwrap(), "DXF");
    // The DWG bridge is unavailable on wasm and FreeBSD ARM64.
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        cadcraft_io::dwg_worker::allow_in_process();
        let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
        check(cadcraft_io::read(&dwg, "x.dwg").unwrap(), "DWG");
    }
}

/// The old 2D POLYLINE of another program's file: its plot style is read, and stays when the
/// drawing is saved again (as an LWPOLYLINE).
#[test]
fn a_2d_polyline_record_keeps_its_plot_style() {
    let text = "0\nSECTION\n2\nENTITIES\n\
                0\nPOLYLINE\n5\n100\n100\nAcDbEntity\n8\n0\n380\n1\n100\nAcDb2dPolyline\n66\n1\n70\n0\n\
                0\nVERTEX\n8\n0\n10\n0\n20\n0\n\
                0\nVERTEX\n8\n0\n10\n5\n20\n0\n\
                0\nSEQEND\n8\n0\n\
                0\nENDSEC\n0\nEOF\n";
    let read = read_dxf(text.as_bytes()).unwrap();
    let styles = |d: &Drawing| d.model.iter().map(|e| e.common.plot_style.clone()).collect::<Vec<_>>();
    assert_eq!(styles(&read), ["ByBlock"]);
    assert_eq!(styles(&read_dxf(write_dxf(&read).as_bytes()).unwrap()), styles(&read));
}
