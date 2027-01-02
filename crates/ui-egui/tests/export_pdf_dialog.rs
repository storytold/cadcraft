//! File > Export to PDF opens the Plot dialog for a PDF file (#2710, #3732): the paper, scale and
//! plot styles are chosen there, then OK asks for the file.
//!
//! Its own test binary: the plotter hook and the system printers are process-wide and set once.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cadcraft_doc::{DevicePaper, PlotStyleTable, PlotterConfig};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_decode, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, SystemPrinters, set_plotter_store, set_system_printers};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::{Value, json};

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// A white pixel, for a preview.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4//8/AAX+Av4N70a4AAAAAElFTkSuQmCC";

thread_local! {
    /// What the last plot to a PDF was asked for, by the test on this thread.
    static PLOTTED: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// The jobs sent to the printer.
static JOBS: AtomicUsize = AtomicUsize::new(0);

/// The plotter folder and the count of print jobs are shared by the process: one test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn plotter(_: &cadcraft_doc::Drawing, _: &cadcraft_doc::Space, opts: &Value) -> Result<Vec<u8>, String> {
    if opts["output"] == "png" {
        return base64_decode(PNG).ok_or_else(|| "bad PNG".into());
    }
    PLOTTED.set(Some(opts.clone()));
    Ok(b"%PDF-1.4 test".to_vec())
}

/// The name of a standard size.
const A3: &str = "ISO A3 (297.00 x 420.00 MM)";

/// A printer that has A4, and a paper of its own size under the name of a standard one.
fn printers() -> Vec<PlotterConfig> {
    let paper = |name: &str, width, height| DevicePaper { name: name.into(), width, height, margins: [5.0; 4] };
    let papers = vec![paper("A4", 210.0, 297.0), paper(A3, 290.0, 410.0)];
    vec![PlotterConfig { name: "Office".into(), default_paper: "A4".into(), papers, system: true, ..PlotterConfig::default() }]
}

fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_system_printers(SystemPrinters {
        list: printers,
        print: |_| {
            JOBS.fetch_add(1, Ordering::Relaxed);
            Ok("Office-1".into())
        },
    });
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Err("no writer in this test".into()), plot: Some(plotter) });
    Session::new()
}

/// Export to PDF opened on `s`, and the names its save dialog was asked with. That dialog is
/// cancelled `cancels` times, then answers `file`.
fn export<'a>(s: Session, file: &Path, cancels: usize) -> (Harness<'a, CadApp>, Rc<RefCell<Vec<String>>>) {
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let (log, answer) = (asked.clone(), file.to_string_lossy().to_string());
    let pick_save = move |name: &str| {
        log.borrow_mut().push(name.to_string());
        (log.borrow().len() > cancels).then(|| answer.clone())
    };
    let app = CadApp::new(s, Services { pick_save: Some(Box::new(pick_save)), ..Services::default() });
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    menus::activate(h.state_mut(), "exportpdf");
    h.run_steps(5);
    (h, asked)
}

fn press(h: &mut Harness<'_, CadApp>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(5);
}

/// The options of the PDF just written to `file`, which is removed: the next export writes its own.
fn written(file: &Path) -> Value {
    assert!(std::fs::read(file).unwrap().starts_with(b"%PDF"));
    std::fs::remove_file(file).unwrap();
    PLOTTED.take().unwrap()
}

#[test]
fn export_to_pdf_offers_the_plot_settings_then_asks_for_the_file() {
    let _alone = alone();
    let dir = TempDir::new("export-pdf");
    let file = dir.join("plan.pdf");
    let (mut h, asked) = export(session(), &file, 1);
    assert!(asked.borrow().is_empty(), "the settings come first");
    assert!(h.query_by_role_and_label(Role::Dialog, "Export to PDF").is_some(), "the dialog says what it does");
    assert!(h.query_by_label("Printer/plotter").is_none(), "a PDF file needs no printer");
    press(&mut h, Role::CheckBox, "Plot object lineweights");

    press(&mut h, Role::Button, "OK");
    assert_eq!(*asked.borrow(), ["Drawing1.pdf"]);
    assert!(PLOTTED.take().is_none(), "no file, no plot");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("exportpdf"), "the settings stay open");

    press(&mut h, Role::Button, "OK");
    assert_eq!(asked.borrow().len(), 2);
    assert_eq!(written(&file)["lineweights"], false, "as chosen in the dialog");
    assert_eq!(h.state().ui.dialog, None);
}

/// Whatever device a layout is set up for, its export is a PDF file, and the page setup is left
/// alone.
#[test]
fn a_layouts_own_device_neither_prints_nor_changes_the_export() {
    let _alone = alone();
    for (device, paper) in [("Office", "A4"), ("Office", A3), ("CADCraft PNG", "A4")] {
        let mut s = session();
        s.execute("plottermanager", &json!({})).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "device": device, "paper": paper })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let dir = TempDir::new("export-pdf");
        let file = dir.join("plan.pdf");
        let (mut h, asked) = export(s, &file, 0);
        assert!(h.query_by_label("Apply to Layout").is_none(), "{device}");
        press(&mut h, Role::Button, "OK");
        assert_eq!(*asked.borrow(), ["Drawing1.pdf"], "{device}");
        let opts = written(&file);
        assert!(opts.get("output").is_none_or(|o| o == "pdf"), "{device}: {opts}");
        assert!(opts.get("fit").is_none(), "the layout's saved scale is left to the plot: {opts}");
        assert_eq!(h.state().session.doc().unwrap().layout("Layout1").unwrap().page.device, device);

        // The papers are the standard ones, not those of the printer, which the dialog hides.
        menus::activate(h.state_mut(), "exportpdf");
        h.run_steps(5);
        press(&mut h, Role::ComboBox, "Paper size");
        press(&mut h, Role::ListBoxOption, A3);
        press(&mut h, Role::Button, "OK");
        let opts = written(&file);
        assert!(opts["paper"] == A3 && opts.get("width").is_none(), "{device}, {paper}: {opts}");
    }
    assert_eq!(JOBS.load(Ordering::Relaxed), 0, "nothing is printed");
}

/// The dialog says what an export of the layout as it is set up plots, and that export takes
/// nothing into the drawing.
#[test]
fn a_layouts_saved_plot_area_is_shown_and_its_plot_styles_stay_where_they_are() {
    let _alone = alone();
    cadcraft_doc::set_plot_style_folder(vec![PlotStyleTable::color_dependent("Site.ctb", "", |_| None)]);
    for (area, shown) in [("window", "Window"), ("extents", "Extents"), ("layout", "Layout")] {
        let mut s = session();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        (page.plot_area, page.plot_window, page.plot_style_table) = (area.into(), [0.5, 0.5, 5.0, 3.0], "Site.ctb".into());
        let tables = s.doc().unwrap().plot_style_tables.len();
        let dir = TempDir::new("export-pdf");
        let file = dir.join("plan.pdf");
        let (mut h, _) = export(s, &file, 0);
        let listed = h.get(by().label("Plot area").role(Role::ComboBox)).accesskit_node().value();
        assert_eq!(listed.as_deref(), Some(shown));
        press(&mut h, Role::Button, "OK");
        written(&file);
        assert_eq!(h.state().session.doc().unwrap().plot_style_tables.len(), tables, "the folder's table is not copied in");
    }
}

#[test]
fn the_preview_of_an_export_exports() {
    let _alone = alone();
    let dir = TempDir::new("export-pdf");
    let file = dir.join("plan.pdf");
    let (mut h, asked) = export(session(), &file, 0);
    press(&mut h, Role::Button, "Preview");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("preview"));
    press(&mut h, Role::Button, "Export to PDF...");
    assert_eq!(*asked.borrow(), ["Drawing1.pdf"]);
    written(&file);

    // Plot Preview, opened while an export's preview is still there, is its own.
    menus::activate(h.state_mut(), "exportpdf");
    h.run_steps(5);
    press(&mut h, Role::Button, "Preview");
    menus::activate(h.state_mut(), "preview");
    h.run_steps(5);
    assert!(h.query_by_label("Export to PDF...").is_none() && h.query_by_label("Print...").is_some());
}

/// Model's saved device has no say in Export to PDF: a Model page set up for a PNG device or a
/// system printer still asks for a `.pdf` file, prints nothing, and the saved device stays as it
/// was.
#[test]
fn an_export_ignores_models_saved_device() {
    let _alone = alone();
    for (device, paper, width, height) in [("CADCraft PNG", "ISO A4 (210.00 x 297.00 MM)", 210.0, 297.0), ("Office", "A4", 210.0, 297.0)] {
        let mut s = session();
        s.doc_mut().unwrap().model_page = Some(cadcraft_doc::PageSetup {
            device: device.into(),
            paper: paper.into(),
            width_mm: width,
            height_mm: height,
            ..cadcraft_doc::PageSetup::default()
        });
        let dir = TempDir::new("export-pdf");
        let file = dir.join("plan.pdf");
        let (mut h, asked) = export(s, &file, 0);
        assert!(h.query_by_label("Apply to Model").is_none(), "{device}: no Apply to Model in an export");
        assert!(h.query_by_label("Multi-Plot").is_none(), "{device}: the batch dialog belongs to Plot");
        press(&mut h, Role::Button, "OK");
        assert_eq!(*asked.borrow(), ["Drawing1.pdf"], "{device}: a PDF file is asked for");
        let opts = written(&file);
        assert!(opts.get("output").is_none_or(|o| o == "pdf"), "{device}: {opts}");
        assert!(opts.get("device").is_none_or(|d| d == "None"), "{device}: Model's saved device is not sent: {opts}");
        assert_eq!(h.state().session.doc().unwrap().model_page.as_ref().unwrap().device, device, "{device}: the saved page is left alone");
    }
    assert_eq!(JOBS.load(Ordering::Relaxed), 0, "nothing is printed");
}

#[test]
fn several_sheets_export_to_one_file() {
    let _alone = alone();
    let dir = TempDir::new("export-pdf");
    let file = dir.join("plan.pdf");
    let (mut h, asked) = export(session(), &file, 0);
    press(&mut h, Role::Button, "Plot several sheets");
    press(&mut h, Role::Button, "All layouts");
    press(&mut h, Role::Button, "OK");
    assert_eq!(*asked.borrow(), ["Drawing1.pdf"]);
    assert_eq!(written(&file)["layouts"], json!(["Layout1", "Layout2"]));
}
