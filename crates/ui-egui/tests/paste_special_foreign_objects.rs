//! Paste Special with objects copied in another window: they are read from the system clipboard's
//! DXF text, and the window offers them, with the real DXF reader and writer.
//!
//! In its own test binary, not `tests/it`, because it installs the real DXF io hooks: they are
//! process-wide and set once (`set_io` keeps the first value), so in `tests/it` the other tests'
//! hooks would decide by test order whether the text can be read.

use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn install_io() {
    set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |drawing, name| cadcraft_io::write(drawing, name).map_err(|e| e.to_string()),
        plot: None,
    });
}

#[test]
fn objects_copied_in_another_window_are_read_from_the_text_and_offered() {
    install_io();
    // The other window: a line copied, as the DXF text it puts on the system clipboard.
    let mut other = Session::new();
    let line = other.execute("line", &json!({ "points": [[3, 4], [13, 4]] })).unwrap();
    other.execute("copyclip", &json!({ "handles": line["handles"] })).unwrap();
    let dxf = clipboard::system_text(&other).expect("the copy is written as DXF text");

    // This window has copied nothing.
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("circle", json!({ "center": [0, 0], "radius": 1 })).unwrap();
    assert!(app.session.clipboard.is_empty() && app.session.clipboard_source.is_none());
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1300.0, 850.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);

    menus::activate(h.state_mut(), "pastespec");
    h.run_steps(2);
    assert!(h.query_by_label("Paste Special").is_none(), "the clipboard is read first");
    h.event(Event::Paste(dxf));
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_some());

    // The objects came from the text, not from a copy made here.
    let session = &h.state().session;
    assert_eq!(session.clipboard.len(), 1, "the objects were read from the text");
    assert_eq!(session.clipboard_source.as_ref().map(|c| c.uid), Some(None), "they came from the system clipboard");
    let node = h.get_by_role_and_label(Role::RadioButton, "Drawing Objects");
    assert!(node.accesskit_node().toggled() == Some(Toggled::True) && node.accesskit_node().is_focused(), "what an ordinary paste gives");
    assert!(h.query_by_role_and_label(Role::RadioButton, "Block").is_some());
    assert!(h.query_by_role_and_label(Role::RadioButton, "Drawing Objects at Original Coordinates").is_some(), "they are from another drawing");
    assert!(h.query_by_role_and_label(Role::RadioButton, "Multiline Text").is_none(), "the text is only how the objects travel");

    // Enter pastes them where the point says.
    h.key_press_modifiers(Modifiers::NONE, Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_none());
    h.state_mut().session.input(Input::Point(Vec2::new(20.0, 30.0))).unwrap();
    let made: Vec<_> = h.state().session.doc().unwrap().model.iter().skip(1).map(|e| e.kind.clone()).collect();
    assert!(matches!(made.as_slice(), [EntityKind::Line(_)]), "{made:?}");
}
