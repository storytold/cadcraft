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

#[test]
fn a_layout_never_takes_the_model_limits_area() {
    let mut s = session();
    let e = s.execute("pagesetup", &json!({"layout": "Sheet", "plotArea": "limits"})).unwrap_err().to_string();
    assert!(e.contains("layout") && e.contains("window"), "{e}");
    let e = s.execute("plot", &json!({"layout": "Sheet", "plotArea": "limits"})).unwrap_err().to_string();
    assert!(e.contains("limits"), "{e}");
}
