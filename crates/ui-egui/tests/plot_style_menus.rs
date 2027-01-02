//! The plot style table menus of Page Setup, the Plot dialog and the Properties palette lead to
//! the Plot Style Manager (#3387): "New..." makes a table and uses it there, "Edit..." opens the
//! manager on the chosen table, and closing the manager brings back the dialog it came from.
//!
//! Its own test binary: the plot style folder is process-wide and must be the in-memory one
//! before anything reads the real settings folder (as in the engine's `plot_style_folder.rs`).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::plotstyle_folder::{self, PlotStyleStore, set_plot_style_store};
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    // The page setup rows' combo boxes have no accessible name yet; that is not what these test.
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One test at a time, each with an empty plot style folder: the folder is process-wide, and a
/// table another test adds would change the menus under this one.
fn isolated() -> std::sync::MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    set_plot_style_store(PlotStyleStore::memory());
    for t in plotstyle_folder::reload() {
        plotstyle_folder::delete(&t.name).unwrap();
    }
    plotstyle_folder::reload();
    guard
}

fn app() -> CadApp {
    let mut app = CadApp::new(Session::new(), Services::default());
    // The Properties palette has a plot style table menu of its own.
    app.run("ui.dock", json!({ "operation": "close", "panel": "properties" })).unwrap();
    app
}

/// Open a dialog's plot style table menu.
fn open_menu(h: &mut Harness<'_, CadApp>) {
    h.get_by_label("Plot style table").click();
    h.run_steps(2);
}

fn layout_table(h: &Harness<'_, CadApp>) -> String {
    h.state().session.doc().unwrap().layout("Layout1").unwrap().page.plot_style_table.clone()
}

/// Make a table in the manager's New window: `name`, kept in the folder or in the drawing.
fn create(h: &mut Harness<'_, CadApp>, name: &str, folder: bool) {
    h.get_by_label("Name").type_text(name);
    h.run_steps(2);
    h.get_by_label(if folder { "Plot styles folder: every drawing can use it" } else { "This drawing only" }).click();
    h.run_steps(2);
    h.get_by_label("Create").click();
    h.run_steps(5);
}

/// Close the manager with its window's close button.
fn close_manager(h: &mut Harness<'_, CadApp>) {
    use egui::accesskit::Role;
    h.get_by_role_and_label(Role::Dialog, "Plot Style Manager").get_by_role_and_label(Role::Button, "Close").click();
    h.run_steps(5);
}

#[test]
fn new_in_page_setup_makes_a_table_the_layout_then_uses() {
    let _serial = isolated();
    let mut app = app();
    app.run("pagesetup", json!({ "layout": "Layout1", "plotStyleTable": "monochrome.ctb" })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    open_menu(&mut h);
    h.get_by_label("New...").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("stylesmanager:pagesetup"));
    create(&mut h, "fromsetup", true);
    assert_eq!(layout_table(&h), "fromsetup.ctb", "the layout uses the new table");
    let d = h.state().session.doc().unwrap();
    assert!(d.plot_style_tables.iter().any(|t| t.name == "fromsetup.ctb"), "a folder table is copied into the drawing the layout plots with");
    close_manager(&mut h);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("pagesetup"), "Page Setup comes back");
}

#[test]
fn edit_in_page_setup_opens_the_manager_on_the_layouts_table() {
    let _serial = isolated();
    let mut app = app();
    app.run("stylesmanager", json!({ "action": "new", "name": "edited.ctb", "from": "monochrome.ctb" })).unwrap();
    app.run("pagesetup", json!({ "layout": "Layout1", "plotStyleTable": "edited.ctb" })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    h.get_by_label("Edit...").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("stylesmanager:pagesetup"));
    assert!(h.query_by_value("edited.ctb  (drawing)").is_some(), "the manager shows the layout's table");
}

#[test]
fn new_in_the_plot_dialog_is_kept_with_its_settings() {
    let _serial = isolated();
    let mut app = app();
    app.start("plot");
    let mut h = harness(app);
    open_menu(&mut h);
    h.get_by_label("New...").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("stylesmanager:plot"));
    create(&mut h, "forplot", false);
    assert!(h.state().session.doc().unwrap().model_page.is_none(), "nothing is set before the plot");
    close_manager(&mut h);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("plot"), "the Plot dialog comes back");
    assert!(h.query_by_value("forplot.ctb").is_some(), "with the new table chosen");
}

#[test]
fn new_in_the_properties_palette_is_used_by_model() {
    let _serial = isolated();
    // Nothing selected in Model: the palette shows Model's plot style table.
    let mut h = harness(CadApp::new(Session::new(), Services::default()));
    // The selector shows Model's table, which starts as None.
    h.get(egui_kittest::kittest::by().role(egui::accesskit::Role::ComboBox).label("Plot style table").value("None")).click();
    h.run_steps(3);
    h.get_by_label("New...").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("stylesmanager"));
    create(&mut h, "formodel", false);
    let model = h.state().session.doc().unwrap().model_page.as_ref().map(|m| m.plot_style_table.clone());
    assert_eq!(model.as_deref(), Some("formodel.ctb"), "Model plots with the new table");
}

#[test]
fn a_manager_opened_from_plot_still_brings_plot_back_after_the_palette_uses_it() {
    let _serial = isolated();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("pagesetup", json!({ "layout": "Model", "plotStyleTable": "monochrome.ctb" })).unwrap();
    // The manager, opened from the Plot dialog's menu, is open.
    app.ui.dialog = Some("stylesmanager:plot".into());
    let mut h = harness(app);
    // The Properties palette's Edit... opens the manager again, on Model's table.
    h.get_by_label("Edit...").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("stylesmanager:plot"));
    close_manager(&mut h);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("plot"), "the Plot dialog comes back");
}

/// Rename the manager's selected table to `to` with its Rename window.
fn rename(h: &mut Harness<'_, CadApp>, to: &str) {
    h.get_by_label("Rename...").click();
    h.run_steps(3);
    h.get_by_label("New name").focus();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_label("New name").type_text(to);
    h.run_steps(2);
    {
        let mut buttons = h
            .get_all(egui_kittest::kittest::by().role(egui::accesskit::Role::Button).label("Rename"))
            .filter(|button| !button.accesskit_node().is_hidden());
        let apply = buttons.next().expect("Rename in the active table dialog");
        assert!(buttons.next().is_none(), "only one visible Rename button");
        apply.click();
    }
    h.run_steps(5);
}

#[test]
fn renaming_the_table_plot_chose_keeps_plot_on_it() {
    let _serial = isolated();
    let mut app = app();
    app.start("plot");
    let mut h = harness(app);
    open_menu(&mut h);
    h.get_by_label("New...").click();
    h.run_steps(5);
    create(&mut h, "forplot", false);
    rename(&mut h, "renamed.ctb");
    assert!(h.state().session.doc().unwrap().plot_style_tables.iter().any(|t| t.name == "renamed.ctb"), "the table is renamed");
    close_manager(&mut h);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("plot"));
    assert!(h.query_by_value("renamed.ctb").is_some(), "Plot chooses the table by its new name");
}

#[test]
fn renaming_the_drawings_table_plot_chose_moves_plot_even_when_the_folder_has_the_old_name() {
    let _serial = isolated();
    let mut app = app();
    // The folder and the drawing both hold both.ctb; the drawing's is the one Model plots with.
    app.run("stylesmanager", json!({ "action": "new", "name": "both.ctb", "where": "folder" })).unwrap();
    app.run("stylesmanager", json!({ "action": "new", "name": "both.ctb", "from": "monochrome.ctb" })).unwrap();
    app.run("pagesetup", json!({ "layout": "Model", "plotStyleTable": "both.ctb" })).unwrap();
    app.start("plot");
    let mut h = harness(app);
    h.get_by_label("Edit...").click();
    h.run_steps(5);
    assert!(h.query_by_value("both.ctb  (drawing)").is_some(), "the manager shows the drawing's table");
    rename(&mut h, "moved.ctb");
    close_manager(&mut h);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("plot"));
    assert!(h.query_by_value("moved.ctb").is_some(), "Plot keeps the drawing's table, now moved.ctb");
}

#[test]
fn renaming_the_folder_table_plot_chose_refuses_a_name_the_drawing_holds() {
    refuses_a_name_the_drawing_holds("plot");
}

#[test]
fn renaming_the_folder_table_export_to_pdf_chose_refuses_a_name_the_drawing_holds() {
    refuses_a_name_the_drawing_holds("exportpdf");
}

fn refuses_a_name_the_drawing_holds(dialog: &str) {
    let _serial = isolated();
    let mut app = app();
    app.run("stylesmanager", json!({ "action": "new", "name": "onlyfolder.ctb", "where": "folder" })).unwrap();
    app.run("stylesmanager", json!({ "action": "new", "name": "drawings.ctb", "from": "monochrome.ctb" })).unwrap();
    app.start(dialog);
    let mut h = harness(app);
    // The dialog chooses the folder table, which the drawing doesn't hold until it plots.
    open_menu(&mut h);
    h.get_by_label("onlyfolder.ctb").click();
    h.run_steps(3);
    h.get_by_label("Edit...").click();
    h.run_steps(5);
    rename(&mut h, "drawings.ctb");
    assert!(cadcraft_doc::plot_style_folder_table("onlyfolder.ctb").is_some(), "the folder table keeps its name");
    assert!(h.query_by_label_contains("which it would use instead").is_some(), "the Rename window says why");
}

#[test]
fn renaming_a_folder_table_plot_doesnt_use_is_not_held_back_by_the_drawing() {
    let _serial = isolated();
    let mut app = app();
    // Both hold samename.ctb, and Plot uses the drawing's; the drawing also holds taken.ctb.
    app.run("stylesmanager", json!({ "action": "new", "name": "samename.ctb", "where": "folder" })).unwrap();
    app.run("stylesmanager", json!({ "action": "new", "name": "samename.ctb", "from": "monochrome.ctb" })).unwrap();
    app.run("stylesmanager", json!({ "action": "new", "name": "taken.ctb" })).unwrap();
    app.run("pagesetup", json!({ "layout": "Model", "plotStyleTable": "samename.ctb" })).unwrap();
    app.start("plot");
    let mut h = harness(app);
    h.get_by_label("Edit...").click();
    h.run_steps(5);
    // The folder's samename.ctb, renamed taken.ctb: Plot keeps the drawing's samename.ctb.
    h.get_by_value("samename.ctb  (drawing)").click();
    h.run_steps(2);
    h.get_by_label("samename.ctb  (folder)").click();
    h.run_steps(3);
    rename(&mut h, "taken.ctb");
    assert!(cadcraft_doc::plot_style_folder_table("taken.ctb").is_some(), "the folder table is renamed");
    close_manager(&mut h);
    assert!(h.query_by_value("samename.ctb").is_some(), "Plot keeps the drawing's table");
}
