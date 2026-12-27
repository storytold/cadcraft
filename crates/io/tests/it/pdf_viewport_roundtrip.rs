//! A viewport changes the length of a model-space line on paper, not its lineweight (#4487).

use cadcraft_color::Color;
use cadcraft_doc::{Common, Drawing, EntityKind, Layer, Layout, Line, Lineweight, PageSetup, Space, Viewport};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::{PdfOptions, SaveOptions, Version, pdf, read, write_with};

use crate::pdf_read;

fn fixture(layout: &Space, denominator: f64) -> Drawing {
    let mut d = Drawing::new_metric();
    let mut sheet = Layout::new("SHEET", 3);
    sheet.page = PageSetup {
        paper: "ISO A4".into(),
        width_mm: 210.0,
        height_mm: 297.0,
        margins_mm: [10.0; 4],
        landscape: false,
        paper_mm: Some(true),
        ..PageSetup::default()
    };
    d.layouts.push(sheet);
    let line = Line { a: Vec3::new(0.0, 30.0, 0.0), b: Vec3::new(100.0, 30.0, 0.0) };
    let red = Common { color: Color::Index(1), lineweight: Lineweight::Mm100(70), ..Default::default() };
    d.add(&Space::Model, red, EntityKind::Line(line)).unwrap();
    let vp = Viewport {
        center: Vec3::new(100.0, 100.0, 0.0),
        width: 140.0,
        height: 80.0,
        view_center: Vec2::new(50.0, 30.0),
        view_height: 80.0 * denominator,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    };
    // Keep the viewport active, but do not plot its frame with the model-space line.
    d.layers.push(Layer { name: "VIEWPORT_FRAME".into(), plot: false, ..Default::default() });
    let frame = Common { layer: "VIEWPORT_FRAME".into(), ..Default::default() };
    d.add(layout, frame, EntityKind::Viewport(vp)).unwrap();
    d
}

fn assert_plot(d: &Drawing, layout: &Space, denominator: f64, route: &str) {
    const MM_PER_POINT: f64 = 25.4 / 72.0;
    let context = format!("{route} at 1:{denominator}");
    let bytes = pdf(d, layout, &PdfOptions { compress: false, lineweights: Some(true), ..Default::default() }).unwrap();
    let doc = pdf_read::read(&bytes);
    assert_eq!(doc.pages.len(), 1, "{context}: expected one sheet");
    let [x0, y0, x1, y1] = doc.pages[0].media;
    let near = |what: &str, actual: f64, expected: f64, tolerance: f64| {
        assert!((actual - expected).abs() < tolerance, "{context}: {what}: expected {expected} mm, got {actual} mm");
    };
    near("page width", (x1 - x0) * MM_PER_POINT, 210.0, 0.05);
    near("page height", (y1 - y0) * MM_PER_POINT, 297.0, 0.05);

    // The viewport border is not plotted: the only stroked path is the fixture's line.
    let ops = pdf_read::drawn(doc.content());
    let path: Vec<_> = ops.iter().filter(|o| matches!(o.op.as_str(), "m" | "l" | "S")).map(|o| o.op.as_str()).collect();
    assert_eq!(path, ["m", "l", "S"], "{context}: expected a single line stroke");
    let start = &ops.iter().find(|o| o.op == "m").unwrap().nums;
    let end = &ops.iter().find(|o| o.op == "l").unwrap().nums;
    near("line length", (end[0] - start[0]).hypot(end[1] - start[1]) * MM_PER_POINT, 100.0 / denominator, 0.05);

    // The test reader transforms path points, not `w`. Check that any PDF transform
    // preserves widths, then measure the last line-width setting before the stroke.
    for op in pdf_read::ops(doc.content()).into_iter().filter(|o| o.op == "cm") {
        let [a, b, c, d, _, _] = op.nums.as_slice() else { panic!("{context}: malformed transform") };
        assert!((a.hypot(*b) - 1.0).abs() < 1e-6 && (c.hypot(*d) - 1.0).abs() < 1e-6 && (a * c + b * d).abs() < 1e-6);
    }
    let width = ops.iter().take_while(|o| o.op != "S").filter(|o| o.op == "w").last().expect("explicit PDF stroke width");
    near("lineweight", width.nums[0] * MM_PER_POINT, 0.70, 0.02);
}

#[test]
fn viewport_plot_keeps_scale_and_lineweight_through_dwg() {
    // This test converts only its own synthetic drawings, not external input.
    cadcraft_io::dwg_worker::allow_in_process();
    let layout = Space::Paper("SHEET".into());
    let opts = SaveOptions { version: Some(Version::R2018), binary: false };
    let roundtrip = |d: &Drawing, name: &str| read(&write_with(d, name, &opts).unwrap(), name).unwrap();
    for denominator in [1.0, 3.0, 10.0] {
        let source = roundtrip(&fixture(&layout, denominator), "source.dxf");
        assert_plot(&source, &layout, denominator, "DXF source");
        // The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526); DXF still works.
        if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
            let dwg = roundtrip(&source, "bridge.dwg");
            let reopened = roundtrip(&dwg, "reopened.dxf");
            assert_plot(&reopened, &layout, denominator, "DXF → DWG → DXF");
        }
    }
}
