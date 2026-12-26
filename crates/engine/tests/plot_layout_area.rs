//! PLOT / PAGESETUP on a layout: the whole sheet, its extents, a picked window or its live view.
//! These go through the real plotter so the engine's `plotArea` and `window` reach it, and a
//! degenerate window is refused instead of printing a blank page.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use serde_json::{Value, json};

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

fn session() -> Session {
    set_io(IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |_, _| Err("no writer in this test".into()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [100, 0]]})).unwrap();
    s.execute("layout.new", &json!({"name": "Sheet"})).unwrap();
    s
}

fn plot(s: &mut Session, dir: &TempDir, params: Value) -> Value {
    let path = dir.join(format!("{}.pdf", params["plotArea"].as_str().unwrap_or("plot")));
    let mut p = params;
    p["path"] = json!(path.to_string_lossy());
    let r = s.execute("plot", &p).unwrap();
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"), "{r}");
    let _ = std::fs::remove_file(&path);
    r
}

/// The bytes of one plot, for comparing two ways of asking for the same output.
fn plot_bytes(s: &mut Session, dir: &TempDir, tag: &str, params: Value) -> Vec<u8> {
    let path = dir.join(format!("{tag}.pdf"));
    let mut p = params;
    p["path"] = json!(path.to_string_lossy());
    s.execute("plot", &p).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    bytes
}

#[test]
fn a_layout_plots_a_window_extents_or_its_sheet() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-area");
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "window", "window": [[0, 0], [100, 50]]}));
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "extents"}));
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "layout"}));
    plot(&mut s, &dir, json!({"layout": "Sheet"}));
}

#[test]
fn pagesetup_stores_an_ordered_window_and_refuses_a_degenerate_one() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-window");
    // Picked from bottom-right to top-left: the stored corners are ordered.
    s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "window", "window": [[100, 50], [0, 0]], "scaleToFit": true})).unwrap();
    let r = s.execute("layout.list", &json!({})).unwrap();
    let page = r.as_array().unwrap().iter().find(|l| l["name"] == "Sheet").unwrap()["page"].clone();
    assert_eq!(page["plotArea"], json!("window"));
    assert_eq!(page["plotWindow"], json!([0.0, 0.0, 100.0, 50.0]));

    // A window with no area must be refused at the page setup, not at a blank plot.
    let e = s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "window", "window": [[0, 0], [0, 0]]})).unwrap_err().to_string();
    assert!(e.contains("window"), "{e}");

    // The page setup's stored window is used by a plot that does not repeat it.
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "window"}));
}

/// The Page Setup Manager sends only `layout` and `window` when a corner is edited: that alone
/// must still be written to the drawing.
#[test]
fn pagesetup_stores_a_window_only_change() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout": "Sheet", "window": [[10, 20], [60, 45]]})).unwrap();
    let r = s.execute("layout.list", &json!({})).unwrap();
    let page = r.as_array().unwrap().iter().find(|l| l["name"] == "Sheet").unwrap()["page"].clone();
    assert_eq!(page["plotWindow"], json!([10.0, 20.0, 60.0, 45.0]));
}

/// Several sheets share the options, so the current tab's area must not be written into them:
/// from a layout whose stored area is Layout, a Model + Layout plot used to fail.
#[test]
fn a_multi_sheet_plot_resolves_each_sheets_area() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-sheets");
    s.execute("layout.set", &json!({"name": "Sheet"})).unwrap();
    let r = plot(&mut s, &dir, json!({"layouts": ["Model", "Sheet"]}));
    assert_eq!(r["pages"], json!(2), "{r}");
}

/// An explicit window is exactly two corners, or the flat four numbers the DXF stores; any other
/// length is refused instead of silently using its first two values.
#[test]
fn an_explicit_window_needs_exactly_two_corners() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-corners");
    for w in [json!([[0, 0]]), json!([[0, 0], [1, 1], [2, 2]]), json!([0, 0, 1]), json!([0, 0, 1, 1, 2])] {
        let e = s.execute("plot", &json!({"layout": "Sheet", "plotArea": "window", "window": w})).unwrap_err().to_string();
        assert!(e.contains("window"), "{w}: {e}");
    }
    // Both accepted spellings plot.
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "window", "window": [[0, 0], [100, 50]]}));
    plot(&mut s, &dir, json!({"layout": "Sheet", "plotArea": "window", "window": [0, 0, 100, 50]}));
}

/// A sheet list is resolved per sheet, not against the tab that is showing: from Model, a
/// layout-area plot of one sheet is the sheet, and limits is refused for it.
#[test]
fn a_sheet_list_resolves_against_its_sheets_not_the_current_tab() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-list-from-model");
    let r = plot(&mut s, &dir, json!({"layouts": ["Sheet"], "plotArea": "layout"}));
    assert_eq!(r["pages"], json!(1), "{r}");
    let e = s.execute("plot", &json!({"layouts": ["Sheet"], "plotArea": "limits"})).unwrap_err().to_string();
    assert!(e.contains("limits"), "{e}");
}

/// A layout SVG plot supports the whole sheet or a window: extents and display cannot be
/// honoured and are refused, not reported as a success with the sheet exported.
#[test]
fn a_layout_svg_plot_refuses_an_area_it_cannot_honour() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-svg");
    let out = dir.join("w.svg");
    for area in ["extents", "display"] {
        let e =
            s.execute("plot", &json!({"layout": "Sheet", "output": "svg", "plotArea": area, "path": out.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains("SVG") && e.contains(area), "{e}");
        assert!(!out.exists(), "nothing is written");
    }
    // The whole sheet and a window still export.
    let r = s.execute("plot", &json!({"layout": "Sheet", "output": "svg", "plotArea": "layout", "path": out.to_string_lossy()})).unwrap();
    assert_eq!(r["format"], json!("svg"));
    assert!(std::fs::read(&out).unwrap().starts_with(b"<svg"));
    let window_out = dir.join("window.svg");
    let r = s
        .execute(
            "plot",
            &json!({"layout": "Sheet", "output": "svg", "plotArea": "window", "window": [[0, 0], [100, 50]], "path": window_out.to_string_lossy()}),
        )
        .unwrap();
    assert_eq!(r["format"], json!("svg"));
    assert!(std::fs::read(&window_out).unwrap().starts_with(b"<svg"));
}

#[test]
fn a_layout_never_takes_the_model_limits_area() {
    let mut s = session();
    let e = s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "limits"})).unwrap_err().to_string();
    assert!(e.contains("layout") && e.contains("window"), "{e}");
    let e = s.execute("plot", &json!({"layout": "Sheet", "plotArea": "limits"})).unwrap_err().to_string();
    assert!(e.contains("limits"), "{e}");
}

/// PLOT with fit off and no scale kept its old meaning: the plain 1:1 sheet, not the saved
/// window and scale of the layout.
#[test]
fn a_plain_fit_false_plot_keeps_the_one_to_one_sheet() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-plain");
    s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "window", "window": [[0, 0], [100, 50]], "scaleToFit": false, "scale": 0.5}))
        .unwrap();
    let plain = plot_bytes(&mut s, &dir, "plain", json!({"layout": "Sheet", "fit": false}));
    let sheet = plot_bytes(&mut s, &dir, "sheet", json!({"layout": "Sheet", "fit": false, "plotArea": "layout", "scale": 1.0}));
    let window = plot_bytes(&mut s, &dir, "window", json!({"layout": "Sheet", "plotArea": "window"}));
    assert_eq!(plain, sheet, "fit off with no scale is the plain sheet");
    assert_ne!(plain, window, "not the saved window at its scale");
}

/// From Model, a Window plot of several sheets defers to each sheet's saved window instead of
/// failing on Model's (zero) one.
#[test]
fn a_per_sheet_window_plot_from_model_reaches_the_sheets() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-sheet-window");
    s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "window", "window": [[0, 0], [100, 50]]})).unwrap();
    let r = plot(&mut s, &dir, json!({"layouts": ["Sheet"], "plotArea": "window"}));
    assert_eq!(r["pages"], json!(1), "{r}");
}

/// A `layouts` list of just the current sheet resolves its live Display view, as the single
/// `layout` form does; without the fix it plotted the sheet.
#[test]
fn a_single_sheet_layouts_plot_resolves_the_display_view() {
    use cadcraft_engine::View;
    use cadcraft_engine::doc::Space;
    use cadcraft_engine::geom::Vec2;

    let mut s = session();
    let dir = TempDir::new("plot-layout-display");
    s.execute("layout.set", &json!({"name": "Sheet"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "display"})).unwrap();
    s.state_mut().unwrap().views.push((Space::Paper("Sheet".into()), View { center: Vec2::new(50.0, 25.0), height: 20.0, twist: 0.0 }));
    let listed = plot_bytes(&mut s, &dir, "listed", json!({"layouts": ["Sheet"]}));
    let direct = plot_bytes(&mut s, &dir, "direct", json!({"layout": "Sheet", "plotArea": "display"}));
    assert_eq!(listed, direct, "the same sheet and live view");
}

#[test]
fn exportpdf_all_with_layout_area_skips_non_empty_model_and_explicit_model_is_refused() {
    let mut s = session();
    let dir = TempDir::new("exportpdf-all-layout-area");
    let expected_pages = s.doc().unwrap().layouts.len() as u64;
    let first_tab = {
        let mut ls: Vec<_> = s.doc().unwrap().layouts.iter().collect();
        ls.sort_by_key(|l| l.tab_order);
        ls[0].name.clone()
    };

    let out = dir.join("all-layouts.pdf");
    let r = s.execute("exportpdf", &json!({"path": out.to_string_lossy(), "layouts": "all", "plotArea": "layout"})).unwrap();
    assert_eq!(r["pages"].as_u64(), Some(expected_pages), "{r}");
    assert_eq!(r["layout"].as_str(), Some(first_tab.as_str()), "{r}");
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    let _ = std::fs::remove_file(&out);

    let err = s.execute("exportpdf", &json!({"layouts": ["Model", "Sheet"], "plotArea": "layout"})).unwrap_err().to_string();
    assert!(err.contains("model-space") || err.contains("layout sheet"), "{err}");
}

#[test]
fn stored_view_area_on_layout_plots_sheet_without_overwriting_to_display() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-stored-view");
    s.doc_mut().unwrap().layouts.by_name_mut("Sheet").unwrap().page.plot_area = "view".into();
    let by_view = plot_bytes(&mut s, &dir, "stored-view", json!({"layout": "Sheet"}));
    let by_layout = plot_bytes(&mut s, &dir, "explicit-layout", json!({"layout": "Sheet", "plotArea": "layout"}));
    assert_eq!(by_view, by_layout);
    assert_eq!(s.doc().unwrap().layout("Sheet").unwrap().page.plot_area, "view");
}

/// A turned Model window is a rectangle in the view it was picked in: world corners sharing X
/// still plot when the twist makes them a real rectangle, and only a window degenerate in the
/// turned view is refused.
#[test]
fn a_twisted_model_window_with_world_corners_sharing_x_plots() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-twisted-model-window");
    let r = plot(&mut s, &dir, json!({"layout": "Model", "plotArea": "window", "window": [[0, 0], [0, 10]], "twist": 45}));
    assert_eq!(r["pages"], json!(1), "{r}");
    let err = s.execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[0, 0], [1, 1]], "twist": 45})).unwrap_err().to_string();
    assert!(err.contains("window") || err.contains("area"), "{err}");
}

#[test]
fn stored_degenerate_window_falls_back_to_sheet_for_default_plot_and_exportpdf_all() {
    let mut s = session();
    let dir = TempDir::new("plot-layout-degenerate-saved-window");
    {
        let page = &mut s.doc_mut().unwrap().layouts.by_name_mut("Sheet").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [0.0; 4];
    }
    let default_bytes = plot_bytes(&mut s, &dir, "default-degenerate", json!({"layout": "Sheet"}));
    let sheet_bytes = plot_bytes(&mut s, &dir, "explicit-sheet", json!({"layout": "Sheet", "plotArea": "layout"}));
    assert_eq!(default_bytes, sheet_bytes);

    let all_out = dir.join("all-with-degenerate.pdf");
    let r = s.execute("exportpdf", &json!({"path": all_out.to_string_lossy(), "layouts": "all"})).unwrap();
    assert!(r["pages"].as_u64().unwrap_or(0) >= 2, "{r}");
    assert!(std::fs::read(&all_out).unwrap().starts_with(b"%PDF"));
    let _ = std::fs::remove_file(&all_out);

    let err = s.execute("plot", &json!({"layout": "Sheet", "plotArea": "window"})).unwrap_err().to_string();
    assert!(err.contains("window"), "{err}");
}
