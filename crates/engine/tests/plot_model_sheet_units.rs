//! #4190 follow-up: a Model sheet plotted at a fixed scale keeps its paper's units.
//!
//! The Plot dialog and Multi-Plot send a standard sheet by its paper name with the page's own
//! margins. A 10-unit line on ANSI A or an ARCH sheet, at 1:1 with "Fit to paper" off and no
//! plotter, must come out 10 inches long (720 pt), not 10 mm: the paper's name must reach
//! `page_for` through `plot_options`, with or without a plotter device.
//!
//! Its own test binary: it installs the real plotter, and the io hooks are process-wide.

use std::sync::Mutex;

use cadcraft_doc::{Common, Drawing, EntityKind, Line, PageSetup, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, set_plotter_store};
use cadcraft_geom::Vec3;
use cadcraft_io::PdfOptions;
use cadcraft_io::pdf;
use cadcraft_render::paper;
use serde_json::{Value, json};

/// The options the plotter hook got, for the last plot.
static OPTS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
/// One test at a time: they share the hook's captured options.
static SERIAL: Mutex<()> = Mutex::new(());

fn recording_plot(d: &Drawing, space: &Space, opts: &Value) -> Result<Vec<u8>, String> {
    OPTS.lock().unwrap().push(opts.clone());
    cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())
}

/// An imperial drawing with one 10-unit line, opened in a session with the real plotter.
fn inch_session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_io(IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |_, _| Err("no writer in this test".into()),
        plot: Some(recording_plot),
    });
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })).unwrap();
    let mut s = Session::new();
    s.open_drawing(d, "inch.dxf", None);
    s
}

/// The Model plot parameters for a standard paper at 1:1: the paper's name with the page's own
/// margins, as `plot_params` and `multiplot_sheet_params` send them.
fn model_params(device: &str, paper_name: &str, margins: [f64; 4]) -> Value {
    json!({
        "layout": "Model",
        "device": device,
        "paper": paper_name,
        "margins": margins,
        "landscape": false,
        "fit": false,
        "scale": 1.0,
        "lineweights": false,
        "plotTransparency": false,
        "plotStyleTable": "None",
        "plotArea": "extents",
        "center": true,
        "output": "pdf",
        "compress": false,
    })
}

/// Plot `params` through the real engine and plotter, and return the page the plotter drew on.
fn plotted_page(s: &mut Session, params: &Value) -> PageSetup {
    OPTS.lock().unwrap().clear();
    let r = s.execute("plot", params).unwrap();
    assert!(r.get("data").is_some(), "the plot returned a file: {r}");
    let opts = OPTS.lock().unwrap().pop().expect("the plotter was called");
    let o = PdfOptions::from_json(&opts);
    pdf::page_for(s.doc().unwrap(), &Space::Model, &o).unwrap()
}

fn assert_ten_inches(page: &PageSetup, paper_name: &str) {
    assert_eq!(page.paper, paper_name, "the paper keeps its name");
    assert_eq!(page.paper_mm, Some(false), "an inch paper stays in inches: 10 units = 10 inches, not 10 mm");
    let unit_mm = paper::page_unit_mm(&Drawing::new_imperial(), page);
    assert!((unit_mm - 25.4).abs() < 1e-9, "{unit_mm} mm per paper unit");
    // 10 drawing units × 25.4 mm = 254 mm = 720 pt.
    assert!((10.0 * unit_mm / 25.4 * 72.0 - 720.0).abs() < 1e-6);
}

#[test]
fn an_ansi_a_model_sheet_keeps_inches_with_no_plotter() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = inch_session();
    let ansi = paper::paper_size("ANSI A").unwrap().name;
    let page = plotted_page(&mut s, &model_params("None", ansi, [6.35; 4]));
    assert_ten_inches(&page, ansi);
}

#[test]
fn an_arch_model_sheet_at_a_fixed_scale_keeps_inches() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = inch_session();
    let arch = paper::paper_size("ARCH B").unwrap().name;
    // Multi-Plot's frame sheet: the paper with no margins at a fixed scale.
    let page = plotted_page(&mut s, &model_params("None", arch, [0.0; 4]));
    assert_ten_inches(&page, arch);
}

#[test]
fn an_ansi_a_model_sheet_with_a_plotter_device_keeps_inches_too() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = inch_session();
    let ansi = paper::paper_size("ANSI A").unwrap().name;
    let mut p = model_params("CADCraft PNG", ansi, [6.35; 4]);
    p["output"] = json!("png");
    p["resolution"] = json!(72);
    let page = plotted_page(&mut s, &p);
    assert_ten_inches(&page, ansi);
}
