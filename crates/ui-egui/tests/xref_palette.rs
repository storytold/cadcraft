//! The External References palette (#525): XREF opens it; its rows and buttons act through the
//! engine's -XREF commands.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, Handle, Layer, Line, XrefStatus};
use cadcraft_ui_egui::{CadApp, Services, docking::Panel, menus};
use egui::{accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// Test drawings: any file holds one line on layer Walls.
fn read(_bytes: &[u8], _name: &str) -> Result<Drawing, String> {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Walls".into(), ..Layer::default() });
    let mut e = Entity::new(Handle(0x60), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(50.0, 20.0, 0.0) }));
    e.common.layer = "Walls".into();
    d.model.push(e);
    Ok(d)
}

fn status(app: &CadApp) -> Option<XrefStatus> {
    app.session.doc().ok()?.block("site").map(|b| b.xref_status)
}

#[test]
fn xref_opens_the_palette_and_its_buttons_manage_the_xref() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut app = CadApp::new(Session::default(), Services::default());
    let dir = TempDir::new("xref-palette");
    app.run("xattach", json!({ "path": dir.file("site.dxf", "site"), "at": [10, 10] })).unwrap();
    assert_eq!(status(&app), Some(XrefStatus::Loaded));
    // Typed (by its alias) it opens the palette instead of listing.
    assert!(app.cmdline("XR").is_none());
    assert!(app.ui.docking.layout().contains(&Panel::ExternalRefs));
    app.ui.in_window_menu = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_label("site");
    h.get_by_label("Loaded");
    h.get_by_label("Unload").click();
    h.run_steps(3);
    assert_eq!(status(h.state()), Some(XrefStatus::Unloaded));
    h.get_by_label("Unloaded");
    h.get_by_label("Reload").click();
    h.run_steps(3);
    assert_eq!(status(h.state()), Some(XrefStatus::Loaded));
    h.get_by_label("Overlay").click();
    h.run_steps(3);
    assert!(h.state().session.doc().unwrap().block("site").unwrap().xref_overlay);
    h.get_by_label("Detach").click();
    h.run_steps(3);
    assert_eq!(status(h.state()), None);
    h.get_by_label("No external references are attached.");
    // Undo brings it back, and the palette lists it again.
    h.state_mut().session.undo().unwrap();
    h.run_steps(3);
    h.get_by_label("site");
}

/// A path typed for one reference and not applied is offered neither for a reference of the same name in
/// another drawing, nor for the one that is selected when the first is detached.
#[test]
fn a_typed_path_stays_with_its_reference() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut app = CadApp::new(Session::default(), Services::default());
    let dir = TempDir::new("xref-typed-path");
    let attach = |app: &mut CadApp, name: &str, file: &str| {
        app.run("xattach", json!({ "path": dir.file(file, file), "name": name, "at": [10, 10] })).unwrap();
    };
    attach(&mut app, "site", "other.dxf");
    app.run("new", json!({})).unwrap();
    attach(&mut app, "site", "site.dxf");
    attach(&mut app, "tower", "tower.dxf");
    assert!(app.cmdline("XR").is_none());
    app.ui.in_window_menu = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    let shown = |h: &Harness<'_, CadApp>| h.get_by_role_and_label(Role::TextInput, "Saved Path").value().unwrap_or_default();
    let saved = |h: &Harness<'_, CadApp>, name: &str| h.state().session.doc().unwrap().block(name).unwrap().xref_path.clone().unwrap();
    assert_eq!(shown(&h), saved(&h, "site"), "the first reference is selected");
    h.get_by_role_and_label(Role::TextInput, "Saved Path").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Saved Path").type_text("typed");
    h.run_steps(3);
    let draft = shown(&h);
    assert_ne!(draft, saved(&h, "site"));
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), saved(&h, "site"), "the other drawing");
    h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), draft, "still there in its own drawing");
    h.state_mut().run("-xref", json!({ "option": "detach", "names": "site" })).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), saved(&h, "tower"), "the reference selected after a detach");
    h.get_by_role_and_label(Role::TextInput, "Saved Path").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Saved Path").type_text("typed");
    h.run_steps(3);
    assert_ne!(shown(&h), saved(&h, "tower"));
    h.state_mut().run("-xref", json!({ "option": "detach", "names": "tower" })).unwrap();
    h.run_steps(3);
    attach(h.state_mut(), "tower", "tower.dxf");
    h.run_steps(3);
    assert_eq!(shown(&h), saved(&h, "tower"), "a new reference of the same name");
    // The same with the palette closed while the reference is replaced.
    h.get_by_role_and_label(Role::TextInput, "Saved Path").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Saved Path").type_text("typed");
    h.run_steps(3);
    assert_ne!(shown(&h), saved(&h, "tower"));
    h.state_mut().run("ui.dock", json!({ "operation": "close", "panel": "externalReferences" })).unwrap();
    h.run_steps(3);
    h.state_mut().run("-xref", json!({ "option": "detach", "names": "tower" })).unwrap();
    attach(h.state_mut(), "tower", "taller.dxf");
    assert!(h.state_mut().cmdline("XR").is_none());
    h.run_steps(3);
    assert_eq!(shown(&h), saved(&h, "tower"), "a new reference attached while the palette was closed");
}

/// Window ▸ Reference Manager closes the palette when it is open, like Window ▸ QuickCalc; typed,
/// XREF only ever opens it (#2273).
#[test]
fn the_window_menu_item_closes_an_open_palette() {
    let mut app = CadApp::new(Session::default(), Services::default());
    let open = |app: &CadApp| app.ui.docking.layout().contains(&Panel::ExternalRefs);
    menus::activate(&mut app, "xref");
    assert!(open(&app), "the menu item opens the palette");
    menus::activate(&mut app, "xref");
    assert!(!open(&app), "the menu item closes the open palette");
    menus::activate(&mut app, "xref");
    assert!(open(&app), "and opens it again");
    assert!(app.cmdline("XREF").is_none());
    assert!(app.cmdline("XR").is_none());
    assert!(open(&app), "typed XREF keeps it open");
}

#[test]
fn json_xref_lists_and_never_opens_the_palette() {
    let mut app = CadApp::new(Session::default(), Services::default());
    let r = app.run("xref", json!({})).unwrap();
    assert_eq!(r["xrefs"], json!([]));
    assert!(!app.ui.docking.layout().contains(&Panel::ExternalRefs));
}
