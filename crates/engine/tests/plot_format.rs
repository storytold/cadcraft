//! PLOT chooses the output format from the extension of `path` when no device is named (#2556),
//! like EXPORT does; a device that writes another format is refused.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_decode, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, set_plotter_store};
use cadcraft_geom::Vec2;
use serde_json::json;

fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_io(IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |_, _| Err("no writer in this test".into()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s
}

fn magic(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).unwrap().into_iter().take(5).collect()
}

#[test]
fn the_extension_picks_the_format() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-plot-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases: [(&str, &[u8], &str); 6] = [
        ("a.png", b"\x89PNG\r", "png"),
        ("b.svg", b"<svg ", "svg"),
        ("c.pdf", b"%PDF-", "pdf"),
        ("D.PNG", b"\x89PNG\r", "png"),
        ("e.jpg", b"\xff\xd8\xff\xe0\0", "jpg"),
        ("F.JPEG", b"\xff\xd8\xff\xe0\0", "jpg"),
    ];
    for (name, head, format) in cases {
        let out = dir.join(name);
        let r = s.execute("plot", &json!({ "path": out.to_string_lossy(), "layout": "Model" })).unwrap();
        assert_eq!(r["format"], format, "{name}: the reply names the format");
        assert_eq!(magic(&out), head, "{name}: the file holds that format");
    }
    // No path: PDF data as before. An extension that names no format is refused, like EXPORT.
    assert_eq!(s.execute("plot", &json!({ "layout": "Model" })).unwrap()["format"], "pdf");
    assert_eq!(s.execute("plot", &json!({ "layout": "Model", "output": "jpeg" })).unwrap()["format"], "jpg", "one name for the format");
    let other = dir.join("e.plt");
    let e = s.execute("plot", &json!({ "path": other.to_string_lossy(), "layout": "Model" })).unwrap_err().to_string();
    assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
    assert!(!other.exists(), "nothing is written under a name that is not a format");
    // EXPORTPDF always writes PDF.
    let pdf = dir.join("f.png");
    s.execute("exportpdf", &json!({ "path": pdf.to_string_lossy(), "layout": "Model" })).unwrap();
    assert_eq!(magic(&pdf), b"%PDF-");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_device_that_disagrees_with_the_extension_is_refused() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-plot-format-mismatch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("m.pdf");
    let e = s.execute("plot", &json!({ "path": out.to_string_lossy(), "layout": "Model", "device": "CADCraft PNG" })).unwrap_err();
    assert!(e.to_string().contains("CADCraft PNG") && e.to_string().contains("pdf"), "{e}");
    assert!(!out.exists(), "nothing is written");
    // A device that agrees works, and "None" leaves the extension in charge.
    let ok = dir.join("m.png");
    let r = s.execute("plot", &json!({ "path": ok.to_string_lossy(), "layout": "Model", "device": "CADCraft PNG" })).unwrap();
    assert_eq!((r["format"].as_str(), magic(&ok)), (Some("png"), b"\x89PNG\r".to_vec()));
    let none = dir.join("n.svg");
    s.execute("plot", &json!({ "path": none.to_string_lossy(), "layout": "Model", "device": "None" })).unwrap();
    assert_eq!(magic(&none), b"<svg ");
    std::fs::remove_dir_all(&dir).ok();
}

fn model_svg_view_box(s: &mut Session) -> Vec<f64> {
    let r = s.execute("plot", &json!({ "layout": "Model", "output": "svg" })).unwrap();
    let svg = String::from_utf8(base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    let vb: Vec<f64> = svg
        .split("viewBox=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .map(|s| s.split_whitespace().filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default();
    assert_eq!(vb.len(), 4, "the SVG viewBox: {svg}");
    vb
}

/// PLOT plots the Model tab in its live view: on a tiled Model tab that is the active tile's
/// twist and centre, not the drawing's saved first `*Active` tile.
#[test]
fn plot_follows_the_active_tiled_model_view() {
    let mut s = session();
    s.execute("-vports", &json!({ "option": "2", "arrangement": "vertical" })).unwrap();
    let active = s.model_tiles().iter().position(|t| t.active).unwrap();
    let other = 1 - active;
    // Twist the active tile after splitting: the saved tiles still hold the earlier view.
    s.execute("dview", &json!({ "twist": 90 })).unwrap();
    let vb = model_svg_view_box(&mut s);
    assert!(vb[3] > vb[2] * 10.0, "the twisted active tile plots turned: {vb:?}");
    s.activate_tile(other).unwrap();
    let vb = model_svg_view_box(&mut s);
    assert!(vb[2] > vb[3] * 10.0, "the untwisted other tile plots unturned: {vb:?}");
    // Split while twisted, then make the other tile current and untwist it: the saved first
    // tile is still twisted, so reading it would rotate the untwisted active tile.
    let mut s = session();
    s.execute("dview", &json!({ "twist": 90 })).unwrap();
    s.execute("-vports", &json!({ "option": "2", "arrangement": "vertical" })).unwrap();
    let other = s.model_tiles().iter().position(|t| !t.active).unwrap();
    s.activate_tile(other).unwrap();
    s.execute("dview", &json!({ "twist": 0 })).unwrap();
    let vb = model_svg_view_box(&mut s);
    assert!(vb[2] > vb[3] * 10.0, "the untwisted active tile is not turned by the saved tile: {vb:?}");
}

#[test]
fn publish_single_pdf_respects_each_layout_page_setup_and_subset() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "Layout3"})).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A3", "landscape": true, "scaleToFit": true })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout2", "paper": "A4", "landscape": false, "scaleToFit": false, "scale": 0.5 })).unwrap();
    assert!(s.doc().unwrap().layout("Layout1").unwrap().page.scale_to_fit);
    assert!(!s.doc().unwrap().layout("Layout2").unwrap().page.scale_to_fit);

    let dir = std::env::temp_dir().join(format!("cadcraft-publish-single-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("subset.pdf");
    let r = s.execute("publish", &json!({ "path": out.to_string_lossy(), "layouts": ["Layout1", "Layout2"], "singlePdf": true })).unwrap();
    assert_eq!(r["pages"].as_u64(), Some(2));
    let raw = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    let boxes: Vec<(f64, f64)> = raw
        .match_indices("/MediaBox")
        .filter_map(|(i, _)| {
            let rest = &raw[i + 9..];
            let start = rest.find('[')?;
            let end = rest[start..].find(']')?;
            let nums: Vec<f64> = rest[start + 1..start + end].split_whitespace().filter_map(|t| t.parse::<f64>().ok()).collect();
            (nums.len() == 4).then(|| (nums[2] - nums[0], nums[3] - nums[1]))
        })
        .collect();
    assert_eq!(boxes.len(), 2, "expected 2 pages in combined PDF, got {boxes:?}");
    // A3 landscape = 420 x 297 mm (~1190.55 x 841.89 pt), A4 portrait = 210 x 297 mm (~595.28 x 841.89 pt).
    let pt_per_mm = 72.0 / 25.4;
    assert!((boxes[0].0 - 420.0 * pt_per_mm).abs() < 2.0 && (boxes[0].1 - 297.0 * pt_per_mm).abs() < 2.0, "page 1 A3: {:?}", boxes[0]);
    assert!((boxes[1].0 - 210.0 * pt_per_mm).abs() < 2.0 && (boxes[1].1 - 297.0 * pt_per_mm).abs() < 2.0, "page 2 A4: {:?}", boxes[1]);
    std::fs::remove_dir_all(&dir).ok();
}

/// PDFBOOK pages are world-aligned sheet frames: a twisted Model view must not turn, rescale or
/// clip them, so the book is byte for byte the one an untwisted view gives (each page fits its
/// frame at 1:1).
#[test]
fn pdfbook_pages_ignore_the_model_view_twist() {
    let book = |twist: i32| {
        let mut s = session();
        for c in ["pline 0,0 297,0 297,210 0,210 c", "pline 297,0 594,0 594,210 297,210 c"] {
            s.cmdline(c).unwrap();
            s.cmdline("").unwrap();
        }
        s.execute("dview", &json!({ "twist": twist })).unwrap();
        let dir = std::env::temp_dir().join(format!("cadcraft-pdfbook-twist-{}-{twist}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("book.pdf");
        let r = s.execute("pdfbook", &json!({ "path": out.to_string_lossy(), "frameHeight": 210 })).unwrap();
        assert_eq!(r["books"][0]["pages"], 2);
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        bytes
    };
    let plan = book(0);
    assert!(plan.starts_with(b"%PDF-"));
    assert!(book(90) == plan, "a 90 degree view twist changes the book");
    assert!(book(45) == plan, "a 45 degree view twist changes the book");
}

/// #3401: a window picked in a turned view turns the plot once, by the view it was picked in,
/// whether that view is still current (and saved in the drawing), has turned back, or was plan
/// when picked: the sheet is that of the same drawing and window lying level in plan.
#[test]
fn a_picked_window_turns_the_plot_once_whatever_view_is_current() {
    let formats = ["svg", "png", "pdf"];
    // A line and a text along the X axis of a view turned by `turn`; the window is picked in a view
    // turned by `turn` and plotted in one turned by `then`, both centred off the origin.
    let plots = |turn: f64, then: f64| -> Vec<Vec<u8>> {
        session();
        let mut s = Session::new();
        let at = |x: f64, y: f64| Vec2::new(x, y).rotate(-turn.to_radians());
        let (a, b, c) = (at(10.0, 20.0), at(90.0, 20.0), at(20.0, 30.0));
        s.cmdline(&format!("line {},{} {},{}", a.x, a.y, b.x, b.y)).unwrap();
        s.cmdline("").unwrap();
        s.execute("text", &json!({ "at": [c.x, c.y], "height": 5, "rotation": -turn, "text": "LEVEL" })).unwrap();
        s.execute("view.set", &json!({ "center": [60, -20], "height": 200, "twist": turn })).unwrap();
        let (p1, p2) = (at(0.0, 0.0), at(100.0, 60.0));
        let picked = s.execute("plotwindow", &json!({ "p1": [p1.x, p1.y], "p2": [p2.x, p2.y] })).unwrap();
        s.execute("view.set", &json!({ "center": [60, -20], "height": 200, "twist": then })).unwrap();
        let plot = |f: &&str| {
            let o = json!({ "layout": "Model", "output": f, "resolution": 60, "compress": false, "plotArea": "window", "window": picked["window"], "twist": picked["twist"] });
            base64_decode(s.execute("plot", &o).unwrap()["data"].as_str().unwrap()).unwrap()
        };
        formats.iter().map(plot).collect()
    };
    let plan = plots(0.0, 0.0);
    let svg_numbers = |svg: &[u8]| -> Vec<f64> {
        let svg = String::from_utf8_lossy(svg).into_owned();
        svg.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e'))).filter_map(|n| n.parse().ok()).collect()
    };
    let turned = plots(30.0, 30.0);
    let (got, want) = (svg_numbers(&turned[0]), svg_numbers(&plan[0]));
    assert!(got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-2), "level, as in plan:\n{got:?}\n{want:?}");
    let (turned_back, picked_in_plan) = (plots(30.0, 0.0), plots(0.0, 30.0));
    for (i, f) in formats.iter().enumerate() {
        assert!(turned_back[i] == turned[i], "{f}: the view turning back changes nothing");
        assert!(picked_in_plan[i] == plan[i], "{f}: a window picked in plan plots in plan");
    }
}

/// A turned display is a rectangle in view coordinates, not a world-space window.
#[test]
fn plot_display_uses_the_visible_rectangle_in_a_turned_view() {
    use cadcraft_color::Color;
    use cadcraft_doc::{Common, EntityKind, Line, Lineweight, Space};
    use cadcraft_engine::View;
    use cadcraft_geom::{Vec2, Vec3};
    use serde_json::Value;

    let mut s = session();
    s.viewport_px = (400.0, 400.0);
    let view = View { center: Vec2::new(10.0, 20.0), height: 100.0, twist: std::f64::consts::FRAC_PI_4 };
    assert!(s.state_mut().unwrap().set_view(view));
    // Relative to the view centre, red at (55, 0) is visible after the turn but
    // lies outside the equivalent world window. Blue at (45, 45) does the reverse.
    for (x, y, color) in [(65.0, 20.0, 1), (55.0, 65.0, 5)] {
        let line = Line { a: Vec3::new(x, y - 2.0, 0.0), b: Vec3::new(x, y + 2.0, 0.0) };
        let common = Common { color: Color::Index(color), lineweight: Lineweight::Mm100(100), ..Default::default() };
        s.doc_mut().unwrap().add(&Space::Model, common, EntityKind::Line(line)).unwrap();
    }
    let mut colors = |area: &str, window: Value| {
        let opts = json!({ "layout": "Model", "device": "CADCraft PNG", "plotArea": area, "window": window,
            "width": 140, "height": 140, "margins": [5, 5, 5, 5], "resolution": 100, "lineweights": true });
        let result = s.execute("plot", &opts).unwrap();
        let png = base64_decode(result["data"].as_str().unwrap()).unwrap();
        let raster = cadcraft_io::raster::decode(&png).unwrap();
        let pixels = raster.rgba().as_chunks::<4>().0;
        let red = pixels.iter().any(|&[r, g, b, _]| r > 200 && g < 100 && b < 100);
        let blue = pixels.iter().any(|&[r, g, b, _]| b > 200 && r < 100 && g < 100);
        (red, blue)
    };
    assert_eq!(colors("window", json!([[-40, -30], [60, 70]])), (false, true), "an explicit window still uses world coordinates");
    assert_eq!(colors("display", Value::Null), (true, false), "Display must plot the red mark visible in the turned view, not the blue mark");
}

/// The detail the Plot Preview draws when zoomed in (a PNG `crop`) is that part of the whole-sheet
/// plot, also for a Display area in a turned view.
#[test]
fn a_crop_of_a_display_plot_in_a_turned_view_is_that_part_of_the_whole_plot() {
    // At 300 dpi the 127 mm sheet is 1500 pixels, so a crop of its middle half starts on whole pixels.
    use cadcraft_color::Color;
    use cadcraft_doc::{Common, EntityKind, Line, Lineweight, Space};
    use cadcraft_engine::View;
    use cadcraft_geom::{Vec2, Vec3};

    let mut s = session();
    s.viewport_px = (400.0, 400.0);
    let view = View { center: Vec2::new(10.0, 20.0), height: 100.0, twist: std::f64::consts::FRAC_PI_4 };
    assert!(s.state_mut().unwrap().set_view(view));
    for (x, y, color) in [(65.0, 20.0, 1), (55.0, 65.0, 5), (10.0, 20.0, 3)] {
        let line = Line { a: Vec3::new(x, y - 8.0, 0.0), b: Vec3::new(x, y + 8.0, 0.0) };
        let common = Common { color: Color::Index(color), lineweight: Lineweight::Mm100(100), ..Default::default() };
        s.doc_mut().unwrap().add(&Space::Model, common, EntityKind::Line(line)).unwrap();
    }
    let mut plot = |crop: Option<[f64; 4]>| {
        let mut opts = json!({ "layout": "Model", "device": "CADCraft PNG", "plotArea": "display",
            "width": 127, "height": 127, "margins": [5, 5, 5, 5], "resolution": 300, "lineweights": true });
        if let Some(c) = crop {
            opts["crop"] = json!(c);
        }
        let result = s.execute("plot", &opts).unwrap();
        let png = base64_decode(result["data"].as_str().unwrap()).unwrap();
        cadcraft_io::raster::decode(&png).unwrap()
    };
    let full = plot(None);
    let part = plot(Some([0.25, 0.25, 0.75, 0.75]));
    let (w, h) = (full.width() as usize, full.height() as usize);
    assert_eq!((part.width() as usize, part.height() as usize), (w / 2, h / 2), "half the sheet each way");
    let (full_px, part_px) = (full.rgba().as_chunks::<4>().0, part.rgba().as_chunks::<4>().0);
    let (mut drawn, mut differing) = (0, 0);
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let (a, b) = (part_px[y * (w / 2) + x], full_px[(y + h / 4) * w + x + w / 4]);
            drawn += usize::from(a[0] < 200 || a[1] < 200 || a[2] < 200);
            differing += usize::from(a.iter().zip(b).take(3).any(|(p, q)| p.abs_diff(q) > 8));
        }
    }
    assert!(drawn > 20, "the crop shows part of the drawing ({drawn} inked pixels)");
    assert_eq!(differing, 0, "the crop is that part of the whole plot");
}

#[test]
fn a_plot_never_replaces_a_drawing_with_plot_bytes() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-plot-drawing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (cmd, name, mut params) in [
        ("plot", "plan.DwG", json!({ "output": "pdf" })),
        ("-plot", "plan.dxf", json!({ "device": "CADCraft PNG" })),
        ("exportpdf", "plan.dwt", json!({})),
        ("publish", "plan.dwg", json!({ "singlePdf": true, "layouts": ["Model"] })),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, b"original").unwrap();
        params["path"] = json!(path);
        let result = s.execute(cmd, &params);
        assert_eq!(std::fs::read(&path).unwrap(), b"original", "{cmd}: {result:?}");
        let error = result.unwrap_err().to_string();
        assert!(error.contains("drawing") && error.contains(name), "{error}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
