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

/// An A3 sheet in millimetres with three viewports on it, each at its own scale over its own line
/// of the model (red, green, blue), and a page setup that plots the sheet at 1:1.
fn three_viewports() -> Session {
    use cadcraft_doc::{Common, EntityKind, Line, Lineweight, Space};
    use cadcraft_geom::Vec3;
    let mut s = session();
    let page = json!({ "layout": "Layout1", "paper": "A3", "landscape": true, "paperUnits": "mm", "margins": [5, 5, 5, 5], "scaleToFit": false, "scale": 1 });
    s.execute("pagesetup", &page).unwrap();
    let d = s.doc_mut().unwrap();
    d.model = Default::default();
    d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().entities = Default::default();
    // Each line is 80 mm long on the sheet: 80, 160 and 400 units at 1:1, 1:2 and 1:5.
    for (color, x, len) in [(1, 0.0, 80.0), (3, 1000.0, 160.0), (5, 2000.0, 400.0)] {
        let common = Common { color: cadcraft_color::Color::Index(color), lineweight: Lineweight::Mm100(200), ..Default::default() };
        d.add(&Space::Model, common, EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x + len, 0.0, 0.0) })).unwrap();
    }
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    for (at, x, scale) in [(20.0, 40.0, "1:1"), (140.0, 1080.0, "1:2"), (260.0, 2200.0, "1:5")] {
        let r = s.execute("mview", &json!({ "layout": "Layout1", "p1": [at, 100], "p2": [at + 100.0, 200] })).unwrap();
        s.execute("viewport.set", &json!({ "handle": r["viewports"][0], "scale": scale, "center": [x, 0] })).unwrap();
    }
    s
}

/// The plot of Layout1 with `opts`, as `format`.
fn layout_plot(s: &mut Session, format: &str, opts: &serde_json::Value) -> Vec<u8> {
    let mut o = json!({ "layout": "Layout1", "output": format, "resolution": 60, "compress": false });
    o.as_object_mut().unwrap().extend(opts.as_object().unwrap().clone());
    base64_decode(s.execute("plot", &o).unwrap()["data"].as_str().unwrap()).unwrap()
}

/// How wide the red, green and blue marks of a PNG are, in millimetres on the sheet.
fn widths(png: &[u8]) -> [f64; 3] {
    let raster = cadcraft_io::raster::decode(png).unwrap();
    let (rgba, width) = (raster.rgba(), raster.width() as usize);
    let mut span = [(usize::MAX, 0); 3];
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let strong = [px[0] > 200, px[1] > 200, px[2] > 200];
        if let Some(c) = [[true, false, false], [false, true, false], [false, false, true]].iter().position(|c| *c == strong) {
            span[c] = (span[c].0.min(i % width), span[c].1.max(i % width + 1));
        }
    }
    span.map(|(a, b)| if a < b { (b - a) as f64 * 25.4 / 60.0 } else { 0.0 })
}

/// #5351: one window of a layout plots, with all the viewports in it, each at its own scale.
#[test]
fn a_window_of_a_layout_plots_the_viewports_in_it() {
    let mut s = three_viewports();
    let mut plot = |x1: f64, x2: f64, scale: f64| {
        let o = json!({ "plotArea": "window", "window": [[x1, 90], [x2, 210]], "fit": false, "scale": scale, "center": true });
        widths(&layout_plot(&mut s, "png", &o))
    };
    // Round ends make a line a little longer than it is.
    let near = |got: [f64; 3], want: [f64; 3]| got.iter().zip(want).all(|(g, w)| if w == 0.0 { *g == 0.0 } else { (g - w).abs() < 4.0 });
    let one = plot(10.0, 130.0, 1.0);
    assert!(near(one, [80.0, 0.0, 0.0]), "the first viewport alone: {one:?}");
    let two = plot(130.0, 370.0, 1.0);
    assert!(near(two, [0.0, 80.0, 80.0]), "the second and the third: {two:?}");
    let all = plot(10.0, 370.0, 1.0);
    assert!(near(all, [80.0, 80.0, 80.0]), "all three: {all:?}");
    // A frame around half a viewport cuts it there, and the plot's scale is that of the sheet.
    let half = plot(10.0, 70.0, 2.0);
    assert!(near(half, [80.0, 0.0, 0.0]), "half of the first, twice as large: {half:?}");
}

/// A plot area sent for a layout plots as the page setup that stores it, in every format, and
/// leaves the page setup alone.
#[test]
fn a_plot_area_sent_for_a_layout_is_the_page_setup_that_stores_it() {
    let formats = ["pdf", "png", "svg"];
    let areas = [
        json!({ "plotArea": "layout" }),
        json!({ "plotArea": "extents" }),
        json!({ "plotArea": "window", "window": [[130, 90], [370, 210]] }),
        json!({ "plotArea": "window", "window": [[70, 210], [10, 90]] }),
    ];
    let placing = [
        json!({ "scaleToFit": false, "scale": 1, "center": true }),
        json!({ "scaleToFit": false, "scale": 0.5, "center": false, "plotOffset": [7, 3] }),
        json!({ "scaleToFit": true, "center": false }),
    ];
    let mut s = three_viewports();
    let set = |s: &mut Session, p: &serde_json::Value| {
        let mut o = p.clone();
        o["layout"] = json!("Layout1");
        s.execute("pagesetup", &o).unwrap();
    };
    for place in &placing {
        set(&mut s, place);
        let mut plots = Vec::new();
        for area in &areas {
            set(&mut s, area);
            plots.push(formats.map(|f| layout_plot(&mut s, f, &json!({}))));
        }
        // From each stored area, the others.
        let from_file = [json!({ "plotArea": "display" }), json!({ "plotArea": "limits" })];
        for stored in areas.iter().chain(&from_file) {
            if from_file.contains(stored) {
                let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
                page.plot_area = stored["plotArea"].as_str().unwrap().into();
            } else {
                set(&mut s, stored);
            }
            let before = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
            for (area, want) in areas.iter().zip(&plots) {
                for (f, want) in formats.iter().zip(want) {
                    assert!(layout_plot(&mut s, f, area) == *want, "{f}: {area} over {stored}, {place}");
                }
            }
            assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page, before);
        }
        for f in 0..2 {
            assert!(plots[0][f] != plots[1][f] && plots[1][f] != plots[2][f] && plots[2][f] != plots[3][f], "the areas differ");
        }
    }
}

/// A window sent with the fit off and no scale plots at the page setup's scale.
#[test]
fn a_layout_window_without_a_scale_takes_the_page_setups() {
    let mut s = three_viewports();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "scale": 0.5 })).unwrap();
    let window = json!({ "plotArea": "window", "window": [[10, 90], [130, 210]], "fit": false });
    let mut scaled = window.clone();
    scaled["scale"] = json!(0.5);
    assert!(layout_plot(&mut s, "png", &window) == layout_plot(&mut s, "png", &scaled));
}

#[test]
fn a_layout_window_is_checked() {
    let mut s = three_viewports();
    let window = json!([[10, 90], [130, 210]]);
    let mut refused = |cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap_err().to_string();
    for cmd in ["plot", "pagesetup"] {
        for bad in [json!(null), json!([[1, 2]]), json!([[1, 2], [1, 9]]), json!("x")] {
            refused(cmd, json!({ "layout": "Layout1", "plotArea": "window", "window": bad }));
        }
        refused(cmd, json!({ "layout": "Layout1", "plotArea": "window", "window": window, "twist": "30" }));
        refused(cmd, json!({ "layout": "Layout1", "plotArea": "display" }));
    }
    assert!(refused("pagesetup", json!({ "layout": "Layout1", "window": window })).contains("plotArea"));
    // One window belongs to one sheet, whichever tab shows.
    let two = json!({ "layouts": ["Layout1", "Layout2"], "plotArea": "window", "window": window });
    assert!(refused("plot", two.clone()).contains("one layout at a time"));
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_area, "layout", "nothing refused is stored");
    // A single sheet in `layouts` is that sheet, also from the Model tab.
    let named = layout_plot(&mut s, "pdf", &json!({ "plotArea": "window", "window": window }));
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    let extents = json!({ "layouts": ["Layout1", "Layout2"], "plotArea": "extents" });
    for several in [two, extents] {
        let e = s.execute("plot", &several).unwrap_err().to_string();
        assert!(e.contains("one layout at a time"), "{several}: {e}");
    }
    assert!(s.execute("plot", &json!({ "layouts": ["Layout1"], "plotArea": "display" })).is_err());
    // With Model among the sheets, the window is Model's.
    s.execute("plot", &json!({ "layouts": ["Model", "Layout1"], "plotArea": "window", "window": window })).unwrap();
    let r = s.execute("plot", &json!({ "layouts": ["Layout1"], "compress": false, "plotArea": "window", "window": window })).unwrap();
    assert!(base64_decode(r["data"].as_str().unwrap()).unwrap() == named);
}

/// The window Apply to Layout stores is still there after a save.
#[test]
fn a_stored_layout_window_survives_dxf() {
    let mut s = three_viewports();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "plotArea": "window", "window": [[130, 90], [370, 210]] })).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let page = &back.layout("Layout1").unwrap().page;
    assert_eq!((page.plot_area.as_str(), page.plot_window), ("window", [130.0, 90.0, 370.0, 210.0]));
}

/// One name in `layouts` plots as the same name in `layout`, whatever tab shows: the margins of the
/// call are that sheet's, and the window is fitted to them.
#[test]
fn one_sheet_in_layouts_plots_as_layout_does() {
    let mut s = three_viewports();
    s.execute("pagesetup", &json!({ "layout": "Layout2", "paper": "A4", "landscape": false, "margins": [30, 40, 50, 60] })).unwrap();
    let mut plot = |tab: &str, sheet: serde_json::Value, output: &str| {
        s.execute("layout.set", &json!({ "name": tab })).unwrap();
        let mut o = json!({ "output": output, "resolution": 60, "compress": false, "plotArea": "window", "window": [[10, 90], [130, 210]],
            "fit": true, "margins": [15, 25, 35, 45] });
        o.as_object_mut().unwrap().extend(sheet.as_object().unwrap().clone());
        s.execute("plot", &o).unwrap()["data"].as_str().unwrap().to_string()
    };
    for output in ["pdf", "png", "svg"] {
        let named = plot("Layout1", json!({ "layout": "Layout1" }), output);
        for tab in ["Layout1", "Model", "Layout2"] {
            assert!(plot(tab, json!({ "layouts": ["Layout1"] }), output) == named, "{output} from {tab}");
        }
    }
}

/// A window as small as a file can store is still one, and a turned pick without an area in its own
/// view is none, though the turn widens it on the sheet.
#[test]
fn a_layout_window_is_measured_as_it_was_picked() {
    let mut s = three_viewports();
    for cmd in ["plot", "pagesetup"] {
        for (window, twist, taken) in [
            (json!([[0, 0], [5e-10, 1]]), 0, true),
            (json!([[0, 0], [0, 1]]), 0, false),
            (json!([[0, 0], [10, 10]]), 45, false),
            (json!([[0, 0], [10, 10]]), -45, false),
            (json!([[0, 0], [10, 10]]), 30, true),
        ] {
            let mut o = json!({ "layout": "Layout1", "plotArea": "window", "window": window });
            if twist != 0 {
                o["twist"] = json!(twist);
            }
            let r = s.execute(cmd, &o);
            assert_eq!(r.is_ok(), taken, "{cmd} {o}: {:?}", r.err());
        }
    }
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
