//! A window plot writes only what can reach the window: geometry the page clip hides, and
//! layers that have nothing inside it, are left out of the PDF (#4293).

use cadcraft_doc::{Common, Drawing, EntityKind, Hatch, HatchLoop, Layer, Line, Space};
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
