//! Ctrl+C in one open drawing, Ctrl+V in another: the objects are pasted there.

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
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

#[test]
fn copy_in_one_drawing_and_paste_in_another() {
    // A DXF writer for the clipboard text (the app installs the real one).
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("circle", json!({ "center": [5, 5], "radius": 2 })).unwrap();
    app.run("block", json!({ "name": "DOT", "base": [5, 5], "handles": [app.session.doc().unwrap().model.iter().nth(1).unwrap().handle.hex()], "keep": "convert" }))
        .unwrap();
    let first = app.session.active;
    let all: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    app.session.set_selection(all);
    let mut h = harness(app);
    h.event(Event::Copy);
    // Capture the exact text that the test window mirrored, including its per-copy marker.
    // The output belongs to the last frame, so check it after each step.
    let text = (0..5)
        .find_map(|_| {
            h.step();
            h.output().platform_output.commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
        })
        .expect("the copy is on the system clipboard as text");
    assert_eq!(
        h.state().session.clipboard.len(),
        2,
        "{:?}",
        h.state().session.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect::<Vec<_>>()
    );
    // Another drawing, made active by clicking its tab (which must not keep the keyboard).
    h.state_mut().run("new", json!({})).unwrap();
    h.run_steps(3);
    let second = h.state().session.active;
    let title = h.state().session.docs[second].title.clone();
    h.state_mut().run("document.switch", json!({ "index": first })).unwrap();
    h.run_steps(3);
    h.get_by_label(&title).click();
    h.run_steps(3);
    assert_eq!(h.state().session.active, second);
    assert_ne!(second, first);
    assert!(h.state().session.doc().unwrap().model.is_empty());
    let drawing = h.ctx.memory(|memory| memory.has_focus(egui::Id::unique("cadcraft-drawing")));
    assert!(drawing, "the drawing has the keyboard, not the clicked tab");
    // Ctrl+V: egui reports it as a Paste event with the system clipboard's text.
    h.event(Event::Paste(text));
    h.run_steps(3);
    assert_eq!(
        h.state().session.running.as_ref().map(|r| r.id.as_str()),
        Some("pasteclip"),
        "{:?}",
        h.state().session.log.iter().rev().take(5).collect::<Vec<_>>()
    );
    h.state_mut().session.input(Input::Point(Vec2::new(100.0, 100.0))).unwrap();
    h.run_steps(2);
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.model.len(), 2);
    assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "DOT")));
    assert!(d.block("DOT").is_some());

    // Smart Excel paste: non-DXF TSV clipboard starts `pastetable` and places a native TABLE.
    h.event(Event::Paste("Item\tQty\nBolt\t10\nNut\t20\n".into()));
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pastetable"));
    h.state_mut().session.input(Input::Point(Vec2::new(200.0, 200.0))).unwrap();
    h.run_steps(2);
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.model.len(), 3);
    assert!(
        d.model
            .iter()
            .any(|e| matches!(&e.kind, EntityKind::Table(t) if t.cells.len() == 3 && t.col_widths.len() == 2 && t.cells[1][0].text == "Bolt")),
        "expected 3x2 native Table from pasted TSV"
    );
}

#[test]
fn paste_image_starts_paste_image_instead_of_pasting_cad_objects() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let all: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    app.session.set_selection(all);
    let mut h = harness(app);
    h.event(Event::Copy);
    h.run_steps(2);
    assert_eq!(h.state().session.clipboard.len(), 1);

    h.state_mut().run("new", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.state().session.doc().unwrap().model.is_empty());

    h.event(Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE))));
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pasteimage"));
    assert!(h.state().session.doc().unwrap().model.is_empty());
    assert!(h.state().session.prompt_text().contains("insertion point"), "expected insertion point prompt: {}", h.state().session.prompt_text());
}

#[test]
fn large_copy_mirrors_marker_and_echoes_in_memory_fallback() {
    use cadcraft_engine::doc::{Entity, Point};
    use cadcraft_engine::geom::Vec3;

    let mut app = CadApp::new(Session::new(), Services::default());
    let limit = cadcraft_engine::cmd::clipboard::MAX_SYSTEM_OBJECTS;
    {
        let d = app.session.doc_mut().unwrap();
        let mut handles = Vec::with_capacity(limit + 1);
        for i in 0..=limit {
            let h = d.new_handle();
            d.model.push(Entity::new(h, EntityKind::Point(Point { p: Vec3::new(i as f64, 0.0, 0.0), angle: 0.0 })));
            handles.push(h);
        }
        app.session.set_selection(handles);
    }
    app.run("copyclip", json!({})).unwrap();
    // Switch to an empty drawing before running UI frames so 50k points aren't tessellated.
    app.run("new", json!({})).unwrap();
    let ctx = egui::Context::default();
    let installed = egui::Id::unique("clipboard_between_drawings_headless_framework");
    let frame = |app: &mut CadApp, events: Vec<Event>| -> Vec<egui::OutputCommand> {
        if !ctx.data(|d| d.get_temp::<bool>(installed).unwrap_or(false)) {
            cadcraft_ui_egui::framework::install_headless(&ctx);
            ctx.data_mut(|d| d.insert_temp(installed, true));
        }
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out.platform_output.commands
    };

    let marker = frame(&mut app, Vec::new())
        .into_iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t),
            _ => None,
        })
        .expect("large copy should mirror a marker to the system clipboard");
    assert!(marker.starts_with("CADCraft clipboard ("), "unexpected marker: {marker}");
    assert!(
        app.session.log.iter().any(|l| l.contains("system clipboard limit")),
        "expected system clipboard limit notice in log: {:?}",
        app.session.log
    );

    frame(&mut app, vec![Event::Paste(marker)]);
    for _ in 0..3 {
        frame(&mut app, Vec::new());
    }
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    assert!(
        app.session.log.iter().any(|l| l.contains("Pasting from this window's in-memory clipboard.")),
        "expected in-memory paste notice in log: {:?}",
        app.session.log
    );
}

// Why: Menu/command-line PASTECLIP defers via RequestPaste; when the OS answers with PasteImage,
// pending paste.wait/paste.sent must be cleared so timeout never pastes stale objects and Wayland
// does not swallow the next Ctrl+V paste.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn menu_and_cmdline_paste_with_image_clears_pending_request() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    app.run("new", json!({})).unwrap();

    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        out.viewport_output.into_values().flat_map(|v| v.commands).any(|c| c == egui::ViewportCommand::RequestPaste)
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    // 1. Menu PASTECLIP answered by PasteImage: picture paste starts, timeout never fires stale
    // paste, and a subsequent Ctrl+V within ANSWER_SECS is not swallowed as a late answer.
    app.start("pasteclip");
    assert_eq!(running(&app), None);
    assert!(frame(&mut app, vec![], 0.01));
    assert_eq!(running(&app), None);
    let img = std::sync::Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
    frame(&mut app, vec![Event::PasteImage(img.clone())], 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteimage"));
    assert!(app.session.doc().unwrap().model.is_empty());
    assert!(app.session.prompt_text().contains("insertion point"), "expected insertion point prompt: {}", app.session.prompt_text());
    frame(&mut app, vec![], 1.0);
    assert_eq!(running(&app).as_deref(), Some("pasteimage"), "timeout must not run pasteclip after PasteImage answered RequestPaste");
    // An own-window marker starts a drawing paste even with PASTEIMAGE waiting for a point.
    frame(&mut app, vec![Event::Paste("CADCraft clipboard (1 objects)".into())], 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "subsequent Ctrl+V within ANSWER_SECS must not be swallowed");
    app.session.cancel();

    // 2. Command-line PASTECLIP when PasteImage arrives on the same frame the deadline expires.
    assert_eq!(app.cmdline("PASTECLIP"), None);
    assert!(frame(&mut app, vec![], 0.01));
    frame(&mut app, vec![Event::PasteImage(img)], 1.0);
    assert_eq!(running(&app).as_deref(), Some("pasteimage"), "pump must not fall back to pasteclip when PasteImage arrives on the deadline frame");
    assert!(app.session.doc().unwrap().model.is_empty());
}

// Why: Pasting a large-copy marker from another CADCraft window (where marker_id does not match)
// must inform the user whether this window's own clipboard is used or nothing can be pasted.
#[test]
fn other_window_marker_echoes_cross_window_notice() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let handles: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    app.session.set_selection(handles);
    app.run("copyclip", json!({})).unwrap();
    app.run("new", json!({})).unwrap();
    let mut h = harness(app);
    h.event(Event::Paste("CADCraft clipboard (50001 objects)".into()));
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    assert!(
        h.state().session.log.iter().any(|l| l.contains("another CADCraft window") && l.contains("this window's own clipboard")),
        "expected cross-window local-fallback notice: {:?}",
        h.state().session.log
    );

    let mut empty_h = harness(CadApp::new(Session::new(), Services::default()));
    empty_h.event(Event::Paste("CADCraft clipboard (50001 objects)".into()));
    empty_h.run_steps(3);
    assert_eq!(empty_h.state().session.running.as_ref().map(|r| r.id.as_str()), None);
    assert!(
        empty_h.state().session.log.iter().any(|l| l.contains("another CADCraft window") && l.contains("cannot be pasted across windows")),
        "expected cross-window empty notice: {:?}",
        empty_h.state().session.log
    );
}
