//! Layout plot areas through the real plotters: an explicit Window survives `fit: false`, the
//! marks and links are clipped to the window intersected with the printable area, the legacy
//! plain-sheet shortcut keeps 1:1, Extents are placed by their drawn bounds, and PNG masks the
//! same intersection and sizes point symbols from the window.

use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, PageSetup, Point, Space};
use cadcraft_geom::Vec3;
use serde_json::json;

/// A metric A4 portrait layout `L1` with 10 mm margins and one line from (0, y) to (100, y).
fn layout_with_line(page: PageSetup, y: f64) -> (Drawing, Space) {
    let mut d = Drawing::new_metric();
    let mut l = Layout::new("L1", 3);
    l.page = page;
    d.layouts.push(l);
    let sp = Space::Paper("L1".into());
    d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(100.0, y, 0.0) })).unwrap();
    (d, sp)
}

fn a4() -> PageSetup {
    PageSetup { paper: "A4".into(), width_mm: 210.0, height_mm: 297.0, landscape: false, margins_mm: [10.0; 4], ..PageSetup::default() }
}

/// Plotting units (points) of a PDF length in millimetres.
fn mm(pt: f64) -> f64 {
    pt * 25.4 / 72.0
}

#[test]
fn an_explicit_window_survives_fit_off_and_clips_marks_and_links() {
    let (d, sp) = layout_with_line(a4(), 10.0);
    let h = d.layout("L1").unwrap().entities.iter().next().unwrap().handle;
    let o = json!({
        "plotArea": "window", "window": [[0, 0], [50, 20]], "fit": false, "compress": false,
        "links": [{"handle": h.hex(), "url": "https://example.com/window"}],
    });
    let bytes = cadcraft_io::plot(&d, &sp, &o).unwrap();
    let doc = crate::pdf_read::read(&bytes);
    let content = doc.content();
    let clip = crate::pdf_read::clip_rect(content).expect("a plot area clip");
    let width = mm(clip[2] - clip[0]);
    assert!((width - 50.0).abs() < 0.5, "the clip is the 50 mm window, not the printable sheet: {width} mm");
    let link = &doc.pages[0].links[0];
    let link_width = mm(link.rect[2] - link.rect[0]);
    assert!(link_width < 55.0, "the link is clipped to the window too: {link_width} mm");
}

#[test]
fn a_window_with_no_printable_intersection_plots_a_blank_sheet() {
    let (d, sp) = layout_with_line(a4(), 10.0);
    let h = d.layout("L1").unwrap().entities.iter().next().unwrap().handle;
    let o = json!({
        "plotArea": "window", "window": [[1000, 1000], [1050, 1050]], "fit": false, "compress": false,
        "center": false, "offset": [-1000, -1000],
        "links": [{"handle": h.hex(), "url": "https://example.com/off"}],
    });
    let bytes = cadcraft_io::plot(&d, &sp, &o).unwrap();
    let doc = crate::pdf_read::read(&bytes);
    assert_eq!(crate::pdf_read::count(doc.content(), "m"), 0, "no mark is drawn");
    assert!(doc.pages[0].links.is_empty(), "no link annotation survives");
}

#[test]
fn the_legacy_plain_sheet_shortcut_keeps_one_to_one() {
    let page = PageSetup { plot_area: "window".into(), plot_window: [0.0, 0.0, 10.0, 10.0], scale: 0.5, ..a4() };
    let (d, sp) = layout_with_line(page, 5.0);
    let bytes = cadcraft_io::plot(&d, &sp, &json!({ "fit": false, "compress": false })).unwrap();
    let content = crate::pdf_read::read(&bytes).content().to_string();
    let xs: Vec<f64> =
        crate::pdf_read::drawn(&content).iter().filter(|o| o.op == "m" || o.op == "l").filter_map(|o| o.nums.first().copied()).collect();
    assert_eq!(xs.len(), 2, "{content}");
    let length = mm((xs[1] - xs[0]).abs());
    assert!((length - 100.0).abs() < 0.5, "the plain sheet is 1:1, not the saved 0.5: {length} mm");
}

#[test]
fn extents_and_display_without_a_view_are_placed_by_their_drawn_bounds() {
    for area in ["extents", "display"] {
        let mut d = Drawing::new_metric();
        let mut l = Layout::new("L1", 3);
        l.page = PageSetup { plot_area: area.into(), scale_to_fit: false, center: true, ..a4() };
        d.layouts.push(l);
        let sp = Space::Paper("L1".into());
        // Far from the origin, but small enough to fit the sheet at 1:1: without a placement
        // frame it would fall off it.
        d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(1000.0, 1000.0, 0.0), b: Vec3::new(1100.0, 1000.0, 0.0) })).unwrap();
        d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(1000.0, 1000.0, 0.0), b: Vec3::new(1000.0, 1050.0, 0.0) })).unwrap();
        let bytes = cadcraft_io::plot(&d, &sp, &json!({ "compress": false })).unwrap();
        let doc = crate::pdf_read::read(&bytes);
        let media = doc.media();
        let outside: Vec<(f64, f64)> = crate::pdf_read::drawn(doc.content())
            .iter()
            .filter(|o| o.op == "m" || o.op == "l")
            .filter_map(|o| o.nums.as_chunks::<2>().0.first().map(|p| (p[0], p[1])))
            .filter(|(x, y)| *x < 0.0 || *y < 0.0 || *x > media.0 || *y > media.1)
            .collect();
        assert!(outside.is_empty(), "{area}: marks outside the sheet: {outside:?}");
    }
}

fn pixmap(bytes: &[u8]) -> tiny_skia::Pixmap {
    tiny_skia::Pixmap::decode_png(bytes).unwrap()
}

/// Whether any pixel within `radius` of paper point `(x_mm, y_mm)` is inked, on a 210 x 297 sheet.
fn inked(pm: &tiny_skia::Pixmap, x_mm: f64, y_mm: f64, radius: i64) -> bool {
    let ppm = f64::from(pm.width()) / 210.0;
    let x = (x_mm * ppm).round() as i64;
    let y = (f64::from(pm.height()) - y_mm * ppm).round() as i64;
    (-radius..=radius).any(|dy| {
        (-radius..=radius).any(|dx| {
            pm.pixel((x + dx).clamp(0, i64::from(pm.width()) - 1) as u32, (y + dy).clamp(0, i64::from(pm.height()) - 1) as u32)
                .is_some_and(|p| p.red() < 200)
        })
    })
}

#[test]
fn png_masks_the_window_intersected_with_the_printable_area() {
    let mut d = Drawing::new_metric();
    let mut l = Layout::new("L1", 3);
    l.page = a4();
    d.layouts.push(l);
    let sp = Space::Paper("L1".into());
    for x in [7.0, 105.0] {
        d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 90.0, 0.0), b: Vec3::new(x, 110.0, 0.0) })).unwrap();
    }
    // A 200 mm window at 1:1 centred on the printable area reaches 5 mm into each margin.
    let o = json!({
        "output": "png", "resolution": 50, "fit": false, "scale": 1, "plotArea": "window",
        "window": [[5, 50], [205, 150]], "center": true,
    });
    let pm = pixmap(&cadcraft_io::plotter::plot(&d, &sp, &o).unwrap());
    assert!(inked(&pm, 105.0, 148.5, 2), "a mark inside the printable area is drawn");
    assert!(!inked(&pm, 7.0, 148.5, 3), "the paper margin stays blank even inside the window");
}

/// The `viewBox` width and height of an SVG.
fn svg_view_box(svg: &str) -> (f64, f64) {
    let attr = svg.split("viewBox=\"").nth(1).expect("a viewBox").split('"').next().unwrap();
    let mut nums = attr.split_whitespace().skip(2).map(|n| n.parse::<f64>().unwrap());
    (nums.next().unwrap(), nums.next().unwrap())
}

/// Points of a `points="..."` attribute in millimetres from the sheet's lower-left corner, given
/// the SVG's viewBox spans `paper` millimetres.
fn svg_points(points: &str, paper: (f64, f64), view: (f64, f64)) -> Vec<(f64, f64)> {
    points
        .split_whitespace()
        .map(|xy| {
            let (x, y) = xy.split_once(',').unwrap();
            let x: f64 = x.parse().unwrap();
            let y: f64 = y.parse().unwrap();
            (x * paper.0 / view.0, paper.1 - y * paper.1 / view.1)
        })
        .collect()
}

fn svg_attr<'a>(tag: &'a str, name: &str) -> &'a str {
    tag.split(&format!("{name}=\"")).nth(1).unwrap_or_else(|| panic!("no `{name}` in {tag}")).split('"').next().unwrap()
}

/// The polylines an SVG writes, as point lists in sheet millimetres.
fn svg_polylines(svg: &str, paper: (f64, f64)) -> Vec<Vec<(f64, f64)>> {
    let view = svg_view_box(svg);
    svg.split("<polyline").skip(1).map(|rest| svg_points(svg_attr(rest, "points"), paper, view)).collect()
}

/// The `clipPath` polygon an SVG writes, if any, in sheet millimetres.
fn svg_clip(svg: &str, paper: (f64, f64)) -> Option<Vec<(f64, f64)>> {
    let clip = svg.split("<clipPath").nth(1)?.split("</clipPath>").next()?;
    Some(svg_points(svg_attr(clip, "points"), paper, svg_view_box(svg)))
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 1e-4
}

#[test]
fn layout_svg_honors_an_explicit_window_over_the_saved_one() {
    let page = PageSetup { plot_area: "window".into(), plot_window: [0.0, 0.0, 50.0, 20.0], scale_to_fit: false, scale: 1.0, center: true, ..a4() };
    let (d, sp) = layout_with_line(page, 50.0);
    let opts = json!({
        "output": "svg", "plotArea": "window", "window": [[0.0, 40.0], [100.0, 80.0]],
    });
    let svg = String::from_utf8(cadcraft_io::plotter::plot(&d, &sp, &opts).unwrap()).unwrap();
    let paper = (210.0, 297.0);
    let view = svg_view_box(&svg);
    assert!((view.0 - paper.0).abs() < 1e-6 && (view.1 - paper.1).abs() < 1e-6, "the sheet's viewBox, got {view:?}");
    // The 100 x 40 mm new window is centred on the printable area (105, 148.5); the line across its
    // middle runs from x = 55 to 155 at y = 138.5, not at the saved window's placement.
    let expected_line = [(55.0, 138.5), (155.0, 138.5)];
    assert!(
        svg_polylines(&svg, paper).iter().any(|line| { line.len() == 2 && near(line[0], expected_line[0]) && near(line[1], expected_line[1]) }),
        "the line is placed by the explicit window, expected {expected_line:?}: {svg}"
    );
    let clip = svg_clip(&svg, paper).expect("the explicit window clip");
    let expected_clip = [(55.0, 128.5), (155.0, 128.5), (155.0, 168.5), (55.0, 168.5)];
    assert!(
        clip.len() == 4 && expected_clip.iter().all(|p| clip.iter().any(|q| near(*p, *q))),
        "the clip is the explicit window, expected {expected_clip:?}, got {clip:?}"
    );
}

#[test]
fn layout_svg_honors_explicit_layout_over_a_saved_window() {
    let page = PageSetup { plot_area: "window".into(), plot_window: [0.0, 0.0, 50.0, 20.0], scale_to_fit: false, scale: 1.0, center: true, ..a4() };
    let (d, sp) = layout_with_line(page, 30.0);
    let svg = String::from_utf8(cadcraft_io::plotter::plot(&d, &sp, &json!({"output": "svg", "plotArea": "layout"})).unwrap()).unwrap();
    let paper = (210.0, 297.0);
    assert_eq!(svg_view_box(&svg), paper, "the whole sheet");
    assert!(!svg.contains("<clipPath"), "no saved window clip: {svg}");
    let expected = [(0.0, 30.0), (100.0, 30.0)];
    assert!(
        svg_polylines(&svg, paper).iter().any(|line| line.len() == 2 && near(line[0], expected[0]) && near(line[1], expected[1])),
        "the line stays at its sheet coordinates, expected {expected:?}: {svg}"
    );
    // Omitting the area still uses the saved window.
    let saved = String::from_utf8(cadcraft_io::plotter::plot(&d, &sp, &json!({"output": "svg"})).unwrap()).unwrap();
    assert!(saved.contains("<clipPath"), "the saved window still applies by default: {saved}");
}

#[test]
fn png_sizes_point_symbols_from_the_window_height() {
    let mut d = Drawing::new_metric();
    let mut l = Layout::new("L1", 3);
    l.page = a4();
    d.layouts.push(l);
    let sp = Space::Paper("L1".into());
    d.header.set_i64("PDMODE", 3);
    d.header.set_f64("PDSIZE", 0.0);
    d.add(&sp, Common::default(), EntityKind::Point(Point { p: Vec3::new(100.0, 100.0, 0.0), angle: 0.0 })).unwrap();
    // The drawing extents are 1000 high; the window is only 100, so the symbol is 10x smaller.
    d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(0.0, 1000.0, 0.0) })).unwrap();
    let o = json!({
        "output": "png", "resolution": 50, "fit": false, "scale": 1, "plotArea": "window",
        "window": [[50, 50], [150, 150]], "center": true,
    });
    let pm = pixmap(&cadcraft_io::plotter::plot(&d, &sp, &o).unwrap());
    assert!(inked(&pm, 105.0, 148.5, 8), "the point symbol is drawn at the window's scale");
    // 15 mm from the symbol's centre: beyond a 5-unit figure, inside a 50-unit one.
    assert!(!inked(&pm, 120.0, 148.5, 2), "it is not sized from the 1000-unit drawing extents");
}
