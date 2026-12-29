//! A window plot writes only what can reach the window: geometry the page clip hides, and
//! layers that have nothing inside it, are left out of the PDF (#4293).

use cadcraft_doc::{Common, Drawing, EntityKind, Hatch, HatchLoop, Image, Layer, Line, Lineweight, Raster, Space};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use cadcraft_io::plotter;
use serde_json::json;

/// An ANSI31 pattern hatch filling the square between `(x0, y0)` and `(x1, y1)`.
fn hatch((x0, y0, x1, y1): (f64, f64, f64, f64), scale: f64) -> Hatch {
    let vertices = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    Hatch {
        pattern: "ANSI31".into(),
        solid: false,
        loops: vec![HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }],
        scale,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
    }
}

#[test]
fn a_window_plot_writes_only_what_reaches_the_window() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Inside".into(), ..Layer::default() });
    d.layers.push(Layer { name: "Outside".into(), ..Layer::default() });
    let line = |x0: f64, x1: f64, y: f64| EntityKind::Line(Line { a: Vec3::new(x0, y, 0.0), b: Vec3::new(x1, y, 0.0) });
    // Inside the window, crossing its left and right edges, and far beside it.
    d.add(&Space::Model, Common::default(), line(10.0, 50.0, 50.0)).unwrap();
    d.add(&Space::Model, Common::default(), line(-30.0, 90.0, 20.0)).unwrap();
    d.add(&Space::Model, Common { layer: "Outside".into(), ..Common::default() }, line(-3000.0, -2990.0, 50.0)).unwrap();
    // A hatch inside the window and a dense hatch on a layer with nothing inside it.
    d.add(&Space::Model, Common { layer: "Inside".into(), ..Common::default() }, EntityKind::Hatch(hatch((5.0, 60.0, 15.0, 70.0), 0.2))).unwrap();
    d.add(&Space::Model, Common { layer: "Outside".into(), ..Common::default() }, EntityKind::Hatch(hatch((200.0, 0.0, 300.0, 100.0), 0.1))).unwrap();
    let window = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
    let bytes = plotter::plot(&d, &Space::Model, &window).unwrap();
    let doc = crate::pdf_read::read(&bytes);
    let clip = crate::pdf_read::clip_rect(doc.content()).expect("the window is the page clip");
    // Every drawn point stays within the window's clip, up to a stroke's width of margin: the
    // far line and the outside hatch are not written at all.
    let ops = crate::pdf_read::drawn(doc.content());
    let margin = 3.0;
    for op in &ops {
        let points: Vec<(f64, f64)> = match op.op.as_str() {
            "m" | "l" => op.nums.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect(),
            "re" => vec![(op.nums[0], op.nums[1]), (op.nums[0] + op.nums[2], op.nums[1] + op.nums[3])],
            _ => Vec::new(),
        };
        for (x, y) in points {
            assert!(
                x >= clip[0] - margin && x <= clip[2] + margin && y >= clip[1] - margin && y <= clip[3] + margin,
                "drawn point ({x}, {y}) is outside the window clip {clip:?}"
            );
        }
    }
    // The line crossing the window from outside both ends is kept, cut at the window's edges.
    let y = clip[1] + (20.0 - 0.0) / 100.0 * (clip[3] - clip[1]);
    let xs: Vec<f64> =
        ops.iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).filter(|o| (o.nums[1] - y).abs() < margin).map(|o| o.nums[0]).collect();
    assert!(
        xs.iter().any(|x| (x - clip[0]).abs() < margin) && xs.iter().any(|x| (x - clip[2]).abs() < margin),
        "the crossing line is missing an end at the window edge: {xs:?}, clip {clip:?}"
    );
    // Layers with nothing inside the window get no PDF layer.
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(ocgs.contains(&"Inside") && ocgs.contains(&"0"), "the window's layers: {ocgs:?}");
    assert!(!ocgs.contains(&"Outside"), "a layer outside the window was written: {ocgs:?}");
    // The same drawing plotted whole still writes the outside hatch, so the window plot is far smaller.
    let full = plotter::plot(&d, &Space::Model, &json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]})).unwrap();
    assert!(bytes.len() * 2 < full.len(), "windowed {} bytes vs full {} bytes", bytes.len(), full.len());
    // The corners picked in the other order give the same normalized window.
    let reversed = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[60, 100], [0, 0]]});
    let rev = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &reversed).unwrap());
    assert_eq!(crate::pdf_read::clip_rect(rev.content()), Some(clip));
    assert_eq!(crate::pdf_read::drawn(rev.content()).len(), ops.len());
}

/// Hatch lines just outside the window still leave ink inside it when their lineweight reaches
/// back in: the view given to hatch generation is widened by the widest stroke this plot has
/// (#4293), for hairline and standard/beyond-standard lineweights alike.
#[test]
fn a_thick_hatch_line_just_outside_the_window_is_kept() {
    for lineweight in [0u16, 50, 211, 500] {
        let mut d = Drawing::new_metric();
        d.layers.push(Layer { name: "Hatch".into(), ..Layer::default() });
        let mut h = hatch((0.0, 100.005, 10.0, 100.02), 1.0);
        h.pattern_lines =
            vec![cadcraft_doc::library::PatternLine { angle: 0.0, origin: (0.0, 100.01), delta: (0.0, 1000.0), dashes: Vec::new(), file: None }];
        let common = Common { layer: "Hatch".into(), lineweight: cadcraft_doc::Lineweight::Mm100(lineweight), ..Common::default() };
        d.add(&Space::Model, common, EntityKind::Hatch(h)).unwrap();
        let o = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 100], [10, 0]]});
        let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
        let clip = crate::pdf_read::clip_rect(doc.content()).expect("the window is the page clip");
        let ops = crate::pdf_read::drawn(doc.content());
        let want_y = clip[3] + 0.01 * (clip[3] - clip[1]) / 100.0;
        let ys: Vec<f64> = ops.iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).filter_map(|o| o.nums.get(1).copied()).collect();
        assert!(ys.iter().any(|y| (y - want_y).abs() < 0.05), "lineweight {lineweight}: no ink at y={want_y}: {ys:?}");
    }
}

/// A hatch line just outside the window on paper at a fixed 1:100 scale is still generated; the
/// view margin is converted from lineweight points to drawing units by that scale (#4293).
#[test]
fn a_thick_hatch_line_just_outside_the_window_at_a_fixed_scale_is_kept() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Hatch".into(), ..Layer::default() });
    let mut h = hatch((0.0, 104.0, 100.0, 106.0), 1.0);
    h.pattern_lines =
        vec![cadcraft_doc::library::PatternLine { angle: 0.0, origin: (0.0, 105.0), delta: (0.0, 1000.0), dashes: Vec::new(), file: None }];
    let common = Common { layer: "Hatch".into(), lineweight: cadcraft_doc::Lineweight::Mm100(50), ..Common::default() };
    d.add(&Space::Model, common, EntityKind::Hatch(h)).unwrap();
    let o = json!({
        "compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
        "window": [[0, 0], [100, 100]], "fit": false, "scale": 0.01
    });
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
    let clip = crate::pdf_read::clip_rect(doc.content()).expect("the window is the page clip");
    let ops = crate::pdf_read::drawn(doc.content());
    let want_y = clip[3] + 5.0 * (clip[3] - clip[1]) / 100.0;
    let ys: Vec<f64> = ops.iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).filter_map(|o| o.nums.get(1).copied()).collect();
    assert!(ys.iter().any(|y| (y - want_y).abs() < 0.05), "no ink at y={want_y}: {ys:?}");
}

/// A line, solid fill and wipeout whose boxes overlap a window corner while the geometry itself
/// stays outside do not register their layers as optional content: OCG membership comes from
/// clipped output (#4293).
#[test]
fn geometry_outside_the_window_with_an_overlapping_box_opens_no_layer() {
    let mut d = Drawing::new_metric();
    for name in ["Corner", "Solid", "Mask"] {
        d.layers.push(Layer { name: name.into(), ..Layer::default() });
    }
    let line = EntityKind::Line(Line { a: Vec3::new(-10.0, 5.0, 0.0), b: Vec3::new(5.0, 20.0, 0.0) });
    d.add(&Space::Model, Common { layer: "Corner".into(), ..Common::default() }, line).unwrap();
    let tri: Vec<PolyVertex> = [(-10.0, 5.0), (5.0, 20.0), (-10.0, 20.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    let mut solid = hatch((-10.0, 5.0, 5.0, 20.0), 1.0);
    solid.pattern = "SOLID".into();
    solid.solid = true;
    solid.loops = vec![HatchLoop { vertices: tri.clone(), outer: true, boundary_flags: None, sources: Vec::new() }];
    d.add(&Space::Model, Common { layer: "Solid".into(), ..Common::default() }, EntityKind::Hatch(solid)).unwrap();
    let mask = cadcraft_doc::Wipeout { boundary: tri.iter().map(|v| v.p).collect() };
    d.add(&Space::Model, Common { layer: "Mask".into(), ..Common::default() }, EntityKind::Wipeout(mask)).unwrap();
    let o = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [10, 10]]});
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(!ocgs.iter().any(|n| matches!(*n, "Corner" | "Solid" | "Mask")), "an empty layer was opened as optional content: {ocgs:?}");
    let marks = crate::pdf_read::drawn(doc.content()).iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).count();
    assert_eq!(marks, 0, "geometry outside the window was written");
}

/// A window plot on a paper-space layout applies the same rules: layers with nothing inside the
/// layout's saved window get no OCG, an off layer stays hidden, and a frozen layer is not plotted.
#[test]
fn a_layout_window_plot_culls_layers_and_keeps_off_layers_hidden() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Outside".into(), ..Layer::default() });
    d.layers.push(Layer { name: "Off".into(), on: false, ..Layer::default() });
    d.layers.push(Layer { name: "Frozen".into(), frozen: true, ..Layer::default() });
    let mut l = cadcraft_doc::Layout::new("L1", 3);
    l.page = cadcraft_doc::PageSetup {
        width_mm: 297.0,
        height_mm: 210.0,
        landscape: true,
        margins_mm: [0.0; 4],
        plot_area: "window".into(),
        plot_window: [20.0, 5.0, 836.0, 589.0],
        scale_to_fit: true,
        center: true,
        ..Default::default()
    };
    d.layouts.push(l);
    let sp = Space::Paper("L1".into());
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    d.add(&sp, Common::default(), line((100.0, 100.0), (200.0, 100.0))).unwrap();
    d.add(&sp, Common { layer: "Outside".into(), ..Common::default() }, line((-500.0, -500.0), (-490.0, -500.0))).unwrap();
    d.add(&sp, Common { layer: "Off".into(), ..Common::default() }, line((150.0, 150.0), (250.0, 150.0))).unwrap();
    d.add(&sp, Common { layer: "Frozen".into(), ..Common::default() }, line((150.0, 160.0), (250.0, 160.0))).unwrap();
    let o = json!({"compress": false, "offLayers": true});
    let doc = crate::pdf_read::read(&plotter::plot(&d, &sp, &o).unwrap());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(ocgs.contains(&"0") && ocgs.contains(&"Off"), "layout window OCGs: {ocgs:?}");
    assert!(!ocgs.contains(&"Outside") && !ocgs.contains(&"Frozen"), "culled/frozen layers got a PDF layer: {ocgs:?}");
    let off: Vec<&str> = doc.ocgs.iter().filter(|g| g.off).map(|g| g.name.as_str()).collect();
    assert_eq!(off, ["Off"], "the off layer must start hidden");
    let marks = crate::pdf_read::drawn(doc.content()).iter().filter(|o| o.op == "m").count();
    assert_eq!(marks, 2, "only the inside line and the off layer's line are drawn");
}

/// A raster image whose own rectangle covers the window but whose `img.clips` keep only a part
/// outside the window emits neither an image mark nor a PDF layer (#4293).
#[test]
fn a_fully_clipped_raster_image_emits_no_mark_or_layer() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Clipped".into(), ..Layer::default() });
    d.rasters.insert("clipped.png", std::sync::Arc::new(Raster::new(2, 2, vec![255; 16]).expect("raster")));
    // The image spans world x -20..180, y -20..120, enclosing the window x 0..60, y 0..100 and
    // with its frame outside the window. Its clip keeps the right half (world x 80..180), which
    // leaves nothing of the picture inside the window.
    let img =
        raster_image("clipped.png", (-20.0, -20.0), (100.0, 0.0), (0.0, 70.0), (2.0, 2.0), vec![Vec2::new(0.5, -0.5), Vec2::new(1.5, 1.5)], true);
    d.add(&Space::Model, Common { layer: "Clipped".into(), ..Common::default() }, EntityKind::Image(img)).unwrap();
    let window = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &window).unwrap());
    let images = crate::pdf_read::drawn(doc.content()).iter().filter(|o| o.op == "Do").count();
    assert_eq!(images, 0, "a fully clipped image emitted an image mark: {}", doc.content());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(!ocgs.contains(&"Clipped"), "the culled image's layer was opened as optional content: {ocgs:?}");
    // Control: a whole-drawing plot still emits the image, so the fixture carries it.
    let full = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]});
    let full = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &full).unwrap());
    assert!(crate::pdf_read::drawn(full.content()).iter().any(|o| o.op == "Do"), "the raster image is in the drawing");
}

/// A rotated raster image whose axis-aligned box overlaps the window corner while its rotated
/// quad stays outside emits neither an image mark nor a PDF layer (#4293).
#[test]
fn a_rotated_raster_image_with_an_overlapping_box_emits_no_mark_or_layer() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Rotated".into(), ..Layer::default() });
    d.rasters.insert("rotated.png", std::sync::Arc::new(Raster::new(1, 1, vec![255; 4]).expect("raster")));
    // A diamond centred at (66, 106) with half-diagonal 8: its box [58,74]x[98,114] overlaps the
    // window corner (60,100), but the closest window point to the diamond's edge is 6/sqrt(2)
    // drawing units away (the corner's L1 distance is 12 > 8), so the image itself misses it.
    let img = raster_image("rotated.png", (66.0, 98.0), (8.0, 8.0), (-8.0, 8.0), (1.0, 1.0), Vec::new(), false);
    d.add(&Space::Model, Common { layer: "Rotated".into(), ..Common::default() }, EntityKind::Image(img)).unwrap();
    let window = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &window).unwrap());
    let images = crate::pdf_read::drawn(doc.content()).iter().filter(|o| o.op == "Do").count();
    assert_eq!(images, 0, "a rotated image outside the window emitted an image mark: {}", doc.content());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(!ocgs.contains(&"Rotated"), "the culled image's layer was opened as optional content: {ocgs:?}");
    // Control: a whole-drawing plot still emits the image, so the fixture carries it.
    let full = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]});
    let full = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &full).unwrap());
    assert!(crate::pdf_read::drawn(full.content()).iter().any(|o| o.op == "Do"), "the raster image is in the drawing");
}

/// A mark culled just outside the window must not leave an invisible link annotation whose
/// 2 pt click padding reaches into the plot area.
#[test]
fn a_culled_mark_does_not_get_a_link_annotation() {
    let mut d = Drawing::new_metric();
    // 1.5 pt above the window's top edge at the fit scale: outside the hairline's ink and the
    // wider clipping reach keeps it out of `visible`, but its old 2 pt padding would cross in.
    let y = 100.0 + 1.5 / (1.9 * 72.0 / 25.4);
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, y, 0.0), b: Vec3::new(50.0, y, 0.0) });
    let common = Common { lineweight: Lineweight::Mm100(0), ..Common::default() };
    let handle = d.add(&Space::Model, common, line).unwrap();
    let o = json!({
        "compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
        "window": [[0, 0], [60, 100]],
        "links": [{"handle": handle.hex(), "url": "https://example.com/plan"}],
    });
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
    let marks = crate::pdf_read::drawn(doc.content()).iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).count();
    assert_eq!(marks, 0, "the mark outside the window must be culled");
    assert!(
        doc.pages[0].links.is_empty(),
        "a culled mark got an invisible link annotation: {:?}",
        doc.pages[0].links.iter().map(|l| l.rect).collect::<Vec<_>>()
    );
}

/// A window picked in a turned view is square to that view: the plot turns by the window's
/// twist, so hatch generation must cover the drawing area the turned window shows (#4320).
#[test]
fn a_window_with_its_own_twist_keeps_its_hatch() {
    // The window in each view covers the same drawing area [100, 200] x [0, 50].
    for (twist, window) in [(0.0, [[100.0, 0.0], [200.0, 50.0]]), (90.0, [[-50.0, 100.0], [0.0, 200.0]]), (-90.0, [[0.0, -200.0], [50.0, -100.0]])] {
        let mut d = Drawing::new_metric();
        d.layers.push(Layer { name: "Hatch".into(), ..Layer::default() });
        d.add(&Space::Model, Common { layer: "Hatch".into(), ..Common::default() }, EntityKind::Hatch(hatch((110.0, 10.0, 120.0, 20.0), 1.0)))
            .unwrap();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(105.0, 15.0, 0.0), b: Vec3::new(125.0, 15.0, 0.0) })).unwrap();
        let o = json!({
            "compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
            "window": window, "twist": twist,
        });
        let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
        let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
        assert!(ocgs.contains(&"Hatch"), "twist {twist}: the hatch's layer was culled: {ocgs:?}");
        // The line is one path; the hatch's pattern lines add many more.
        let marks = crate::pdf_read::drawn(doc.content()).iter().filter(|o| o.op == "m").count();
        assert!(marks > 1, "twist {twist}: the hatch was not generated ({marks} marks)");
    }
}

/// A mark inside the plot rectangle's corner but outside the turned window polygon opens no PDF
/// layer, while a thick stroke reaching the polygon's edge from outside is kept (#4320).
#[test]
fn a_mark_in_the_clip_corner_outside_the_turned_window_opens_no_layer() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Corner".into(), ..Layer::default() });
    d.layers.push(Layer { name: "Edge".into(), ..Layer::default() });
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    // The 45-degree turned window [0, 100]^2 is a diamond in the plot rectangle: (-40, 50) is
    // inside the rectangle's bounds but 40 drawing units outside the diamond.
    d.add(&Space::Model, Common { layer: "Corner".into(), ..Common::default() }, line((-40.0, 50.0), (-38.0, 52.0))).unwrap();
    // 0.3 drawing units (1.14 pt at the fit scale) below the window edge, with a 1 mm stroke
    // whose half-width (1.42 pt) reaches the polygon: kept, not a false cull.
    let thick = Common { layer: "Edge".into(), lineweight: Lineweight::Mm100(100), ..Common::default() };
    d.add(&Space::Model, thick, line((40.0, -0.3), (60.0, -0.3))).unwrap();
    let o = json!({
        "compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
        "window": [[0, 0], [100, 100]], "modelView": {"twist": std::f64::consts::FRAC_PI_4, "center": [0.0, 0.0]},
    });
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(!ocgs.contains(&"Corner"), "a mark in the rectangle's corner outside the turned window opened a layer: {ocgs:?}");
    assert!(ocgs.contains(&"Edge"), "a stroke reaching the turned window from outside was culled: {ocgs:?}");
}

fn raster_image(path: &str, insert: (f64, f64), u: (f64, f64), v: (f64, f64), size: (f64, f64), clip: Vec<Vec2>, clipping: bool) -> Image {
    Image {
        insert: Vec3::new(insert.0, insert.1, 0.0),
        u: Vec3::new(u.0, u.1, 0.0),
        v: Vec3::new(v.0, v.1, 0.0),
        size: Vec2::new(size.0, size.1),
        path: path.into(),
        name: path.into(),
        clip,
        clipping,
        display: 1,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: Vec2::ZERO,
        resolution_units: 0,
    }
}

/// A plot without a window keeps the old behavior: primitives and layers outside the printable
/// area are still written, even though the page clip hides their ink (#4293).
#[test]
fn a_non_window_plot_keeps_layers_outside_the_page() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "In".into(), ..Layer::default() });
    d.layers.push(Layer { name: "OffPage".into(), ..Layer::default() });
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    d.add(&Space::Model, Common { layer: "In".into(), ..Common::default() }, line((10.0, 10.0), (20.0, 10.0))).unwrap();
    d.add(&Space::Model, Common { layer: "OffPage".into(), ..Common::default() }, line((500.0, 500.0), (510.0, 500.0))).unwrap();
    let o = json!({
        "compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
        "fit": false, "scale": 1.0, "center": false, "offset": [0, 0]
    });
    let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
    let ocgs: Vec<&str> = doc.ocgs.iter().map(|g| g.name.as_str()).collect();
    assert!(ocgs.contains(&"In") && ocgs.contains(&"OffPage"), "non-window OCGs changed: {ocgs:?}");
    let marks = crate::pdf_read::drawn(doc.content()).iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).count();
    assert_eq!(marks, 4, "both lines are still written");
}

/// A page with PDF layers off, in a file that draws its off layers, still gives an off layer no
/// earlier page grouped a hidden group (there is room for it): the layer's marks are written,
/// inside that group, so the recipient can switch it on (#4293).
#[test]
fn a_page_without_layers_gives_an_ungrouped_off_layer_a_hidden_group() {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Off".into(), on: false, ..Layer::default() });
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    d.add(&Space::Model, Common::default(), line((210.0, 210.0), (250.0, 210.0))).unwrap();
    d.add(&Space::Model, Common::default(), line((10.0, 20.0), (50.0, 20.0))).unwrap();
    d.add(&Space::Model, Common { layer: "Off".into(), ..Common::default() }, line((10.0, 50.0), (50.0, 50.0))).unwrap();
    let page = |window: serde_json::Value, layers: bool| {
        let o = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": window, "layers": layers});
        (Space::Model, cadcraft_io::PdfOptions::from_json(&o))
    };
    // The first window shows none of the off layer's line; the second shows it, without layers.
    let items = [page(json!([[200, 200], [260, 300]]), true), page(json!([[0, 0], [60, 100]]), false)];
    let file = cadcraft_io::PdfOptions { compress: false, include_off_layers: true, ..cadcraft_io::PdfOptions::default() };
    let doc = crate::pdf_read::read(&cadcraft_io::pdf::pdf_items(&d, &items, &file).unwrap());
    let off: Vec<&str> = doc.ocgs.iter().filter(|g| g.off).map(|g| g.name.as_str()).collect();
    assert_eq!(off, ["Off"], "the off layer starts hidden in a group of its own");
    let content = &doc.pages[1].content;
    assert_eq!(crate::pdf_read::drawn(content).iter().filter(|o| o.op == "m").count(), 2, "both lines are written: {content}");
    assert!(doc.pages[1].properties.iter().any(|(_, g)| g == "Off"), "the off layer's line is inside its group");
}

/// At the layer cap a page with PDF layers off cannot give an off layer no earlier page grouped a
/// hidden group, so it leaves the layer's marks out rather than write them where they show at
/// open (#4293).
#[test]
fn a_page_without_layers_leaves_out_an_off_layer_no_earlier_page_grouped() {
    let mut d = Drawing::new_metric();
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    // The first page's window shows 4096 drawing layers: every PDF layer the file may have.
    for i in 0..4096 {
        let name = format!("L{i}");
        d.layers.push(Layer { name: name.clone(), ..Layer::default() });
        let y = 210.0 + f64::from(i) * 0.01;
        d.add(&Space::Model, Common { layer: name, ..Common::default() }, line((210.0, y), (250.0, y))).unwrap();
    }
    d.layers.push(Layer { name: "Off".into(), on: false, ..Layer::default() });
    d.add(&Space::Model, Common { layer: "Off".into(), ..Common::default() }, line((10.0, 50.0), (50.0, 50.0))).unwrap();
    let page = |window: serde_json::Value, layers: bool| {
        let o = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": window, "layers": layers});
        (Space::Model, cadcraft_io::PdfOptions::from_json(&o))
    };
    // The second page shows only the off layer's line, and has no layers of its own.
    let items = [page(json!([[200, 200], [260, 260]]), true), page(json!([[0, 0], [60, 100]]), false)];
    let file = cadcraft_io::PdfOptions { compress: false, include_off_layers: true, ..cadcraft_io::PdfOptions::default() };
    let doc = crate::pdf_read::read(&cadcraft_io::pdf::pdf_items(&d, &items, &file).unwrap());
    assert!(doc.ocgs.iter().all(|g| g.name != "Off"), "no PDF layer is left for the off layer");
    let content = &doc.pages[1].content;
    assert_eq!(crate::pdf_read::drawn(content).iter().filter(|o| o.op == "m").count(), 0, "the off layer's line is written ungrouped: {content}");
}
