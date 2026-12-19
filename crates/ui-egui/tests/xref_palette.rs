//! The External References palette (#525): XREF opens it; its rows and buttons act through the
//! engine's -XREF commands.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, Handle, Layer, Line, XrefStatus};
use cadcraft_ui_egui::{CadApp, Services, docking::Panel, menus};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// Test drawings: any file holds one line on layer Walls.
fn read(bytes: &[u8], _name: &str) -> Result<Drawing, String> {
    let mut d = Drawing::new_metric();
    if bytes == b"parent" {
        let mut child = cadcraft_engine::doc::Block::new("Survey");
        child.xref_path = Some("survey.dxf".into());
        let insert = cadcraft_engine::doc::Insert {
            block: "Survey".into(),
            insert: Vec3::new(100., 0., 0.),
            scale: Vec3::new(1., 1., 1.),
            rotation: 0.,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.,
            row_spacing: 0.,
            clip: None,
        };
        d.model.push(Entity::new(Handle(0x61), EntityKind::Insert(insert)));
        d.blocks.insert(child.name.clone(), std::sync::Arc::new(child));
    }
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

#[test]
fn nested_reference_views_changes_and_layer_scope() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let dir = TempDir::new("xref-tree");
    dir.file("survey.dxf", "child");
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("xattach", json!({"path":dir.file("site.dxf","parent"),"at":[0,0]})).unwrap();
    app.cmdline("XREF");
    app.ui.in_window_menu = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 960.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    let session = &h.state().session;
    let child_only = cadcraft_render::build_xref_highlight(session.doc().unwrap(), &session.space(), "site|Survey", &Default::default(), &[]);
    assert!(!child_only.verts.is_empty());
    assert!(child_only.verts.iter().all(|p| p.x >= 100.), "parent line must not appear in the nested highlight");
    let parent = h.get_by_label("site").rect();
    let child = h.get_by_label("Survey").rect();
    assert!(child.left() > parent.left() + parent.height() * 0.5, "{parent:?} {child:?}");
    h.get_by_label("site").click();
    h.run_steps(3);
    assert_eq!(h.state().session.selection().len(), 1);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().session.selection().is_empty());
    h.get_by_label("site").click();
    h.run_steps(3);
    h.get_by_label("Survey").click();
    h.run_steps(3);
    assert!(h.state().session.selection().is_empty(), "nested clicks never select the host insert");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("▼").click();
    h.run_steps(3);
    assert!(h.query_by_label("Survey").is_none());
    h.get_by_label("List view").click();
    h.run_steps(3);
    h.get_by_label("site|Survey");
    dir.file("survey.dxf", "child edited");
    h.get_by_label("Check for Changes").click();
    h.run_steps(3);
    h.get_by_label("Reload Changed (1)").click();
    h.run_steps(3);
    h.get_by_label("Check for Changes").click();
    h.run_steps(3);
    h.get_by_label("No changes detected");
    h.state_mut().run("-xref", json!({"option":"unload","names":"site","exact":true})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("site|Survey").is_none());
    h.get_by_label("site").click_secondary();
    h.run_steps(3);
    h.get_by_label("Select in Drawing");
    h.get_all_by_label("Reload").last().unwrap().click();
    h.run_steps(4);
    assert_eq!(status(h.state()), Some(XrefStatus::Loaded));
    h.get_by_label("site|Survey").click_secondary();
    h.run_steps(3);
    h.get_all_by_label("Reload parent").next().unwrap();
    h.get_all_by_label("Show Layers").last().unwrap().click();
    h.run_steps(4);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("layers"));
    h.get_by_label("site|Survey|Walls");
    assert!(h.query_by_label("site|Walls").is_none());
    h.get_by_label("All").click();
    h.run_steps(3);
    h.get_by_label("site|Walls");
}

#[test]
fn linked_image_and_pdf_share_the_palette_and_reload_only_changed_sources() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new("xref-media");
    let mut app = CadApp::new(Session::default(), Services::default());
    let png = |width| cadcraft_io::raster::encode_png(&cadcraft_engine::doc::Raster::new(width, 1, vec![255; width as usize * 4]).unwrap()).unwrap();
    let map = dir.file("map.png", png(2));
    let pdf = dir.file("plan.pdf", cadcraft_io::write(&read(b"line", "").unwrap(), "plan.pdf").unwrap());
    for path in [&map, &pdf] {
        app.run("imageattach", json!({"path":path,"width":12.})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(600., 540.))
        .build_ui_state(|ui, app: &mut CadApp| cadcraft_ui_egui::xrefs::section(app, ui), app);
    h.run_steps(3);
    h.get_by_label("plan.pdf").click();
    h.run_steps(3);
    assert_eq!(h.state().session.selection().len(), 1);
    h.get_by_label("Linked PDF · Page 1");
    h.get_by_label("Unload").click();
    h.run_steps(3);
    h.get_by_label("Unloaded");
    dir.file("map.png", png(12));
    h.get_by_label("map.png").click_secondary();
    h.run_steps(3);
    h.get_by_label("Reload All Changed").click();
    h.run_steps(3);
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.rasters.get(&map).unwrap().width(), 12);
    assert!(d.rasters.get(&pdf).is_none(), "an intentionally unloaded preview stays unloaded");
    h.get_by_label("plan.pdf").click_secondary();
    h.run_steps(3);
    h.get_all_by_label("Reload").last().unwrap().click();
    h.run_steps(3);
    assert!(h.state().session.doc().unwrap().rasters.get(&pdf).is_some());
}

#[test]
fn narrow_palette_keeps_details_below_the_tree_and_properties_separate() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut app = CadApp::new(Session::default(), Services::default());
    let dir = TempDir::new("xref-narrow");
    app.run("xattach", json!({"path":dir.file("site.dxf","parent"),"at":[0,0]})).unwrap();
    app.cmdline("XR");
    let separate = app.ui.docking.layout().clone();
    app.run("ui.dock", json!({"operation":"move","panel":"externalReferences","target":"properties","zone":"tab"})).unwrap();
    assert_ne!(app.ui.docking.layout(), &separate);
    app.cmdline("XREF");
    assert_eq!(app.ui.docking.layout(), &separate);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en");
        })
        .with_size(vec2(250., 540.))
        .build_ui_state(|ui, app: &mut CadApp| cadcraft_ui_egui::xrefs::section(app, ui), app);
    h.run_steps(4);
    let child = h.get_by_label("Survey").rect();
    assert!(child.left() > h.get_by_label("site").rect().left());
    for label in ["Details", "Status", "Loaded", "Type", "Overlay", "Saved Path"] {
        let rect = h.get_by_label(label).rect();
        assert!(rect.top() >= child.bottom() && rect.right() <= 250., "{label} at {rect:?}");
    }
}
