//! System-clipboard events must reach the right input owner, not stale copied objects.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Key, Modifiers};
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;

fn frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>) {
    let _ = frame_commands(app, ctx, events);
}

fn frame_commands(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>) -> Vec<egui::OutputCommand> {
    let installed = egui::Id::unique("command_line_paste_headless_framework");
    if !ctx.data(|d| d.get_temp::<bool>(installed).unwrap_or(false)) {
        cadcraft_ui_egui::framework::install_headless(ctx);
        ctx.data_mut(|d| d.insert_temp(installed, true));
    }
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.platform_output.commands
}

const UNMIRRORABLE_LINE_X: f64 = -12345.0;

fn install_clipboard_io() {
    use cadcraft_doc::EntityKind;
    use cadcraft_engine::cmd::file;
    file::set_io(file::IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |drawing, name| {
            if name == "clipboard.dxf" && drawing.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(line) if line.a.x == UNMIRRORABLE_LINE_X)) {
                return Err("synthetic clipboard DXF write failure".into());
            }
            cadcraft_io::write(drawing, name).map_err(|e| e.to_string())
        },
        plot: None,
    });
}

#[test]
fn drawing_paste_consumes_dxf_for_own_and_foreign_windows_including_paste_as_block() {
    use cadcraft_engine::cmd::clipboard;
    install_clipboard_io();
    for foreign in [false, true] {
        for as_block in [false, true] {
            let mut app = CadApp::new(Session::new(), Services::default());
            app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
            app.session.set_selection(app.session.doc().unwrap().model.handles());
            let mut ctx = egui::Context::default();
            frame(&mut app, &ctx, Vec::new());
            frame(&mut app, &ctx, vec![Event::Copy]);
            assert_eq!(app.session.clipboard.len(), 1);
            frame(&mut app, &ctx, Vec::new()); // mirror the copy to this window's system clipboard
            let dxf = clipboard::system_text(&app.session).unwrap().replace("\r\n", "\n");
            if foreign {
                app = CadApp::new(Session::new(), Services::default());
                ctx = egui::Context::default();
                frame(&mut app, &ctx, Vec::new());
            }
            let before = app.session.doc().unwrap().model.len();
            let modifiers = if as_block { Modifiers::SHIFT } else { Modifiers::NONE };
            frame(&mut app, &ctx, vec![Event::ModifiersChanged(modifiers), Event::Paste(dxf)]);
            assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some(if as_block { "pasteblock" } else { "pasteclip" }));
            assert!(app.cmd.buffer.is_empty(), "DXF must not leak into the command line");
            app.cmdline("20,30");
            assert_eq!(app.session.doc().unwrap().model.len(), before + 1);
            let handle = app.session.selection().into_iter().next().unwrap();
            let entity = app.session.doc().unwrap().model.get(handle).unwrap();
            assert_eq!(matches!(entity.kind, cadcraft_doc::EntityKind::Insert(_)), as_block);
        }
    }
}

#[test]
fn failed_dxf_mirror_pastes_local_objects_without_swallowing_new_text() {
    use cadcraft_engine::cmd::clipboard;
    install_clipboard_io();
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.run("line", json!({"points": [[UNMIRRORABLE_LINE_X, 0.0], [UNMIRRORABLE_LINE_X + 10.0, 0.0]]})).unwrap();
    app.session.set_selection(app.session.doc().unwrap().model.handles());

    // Simulate the OS clipboard: if the app never writes new text, the old text remains.
    let old_text = "old clipboard text";
    let mut system_text = old_text.to_string();
    let commands = frame_commands(&mut app, &ctx, vec![Event::Copy]);
    for command in commands.into_iter().chain(frame_commands(&mut app, &ctx, Vec::new())) {
        if let egui::OutputCommand::CopyText(text) = command {
            system_text = text;
        }
    }
    assert_eq!(app.session.clipboard.len(), 1);
    assert!(clipboard::system_text(&app.session).is_none(), "fixture must fail to serialize to DXF");

    frame(&mut app, &ctx, vec![Event::Paste(system_text.clone())]);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"), "paste must use the copied object, not old text");
    assert!(app.cmd.buffer.is_empty());
    app.cmdline("20,30");
    assert_eq!(app.session.doc().unwrap().model.len(), 2);

    // A real text copy replaces the marker, even if it has the same contents as the earlier text.
    frame(&mut app, &ctx, vec![Event::Paste(old_text.into())]);
    assert_eq!(app.cmd.buffer, old_text);
    assert!(app.session.running.is_none());

    // A different window must neither paste its own drawing objects nor type an opaque marker.
    let mut other = CadApp::new(Session::new(), Services::default());
    let other_ctx = egui::Context::default();
    frame(&mut other, &other_ctx, Vec::new());
    frame(&mut other, &other_ctx, vec![Event::Paste(system_text)]);
    assert!(other.cmd.buffer.is_empty());
    assert!(other.session.running.is_none());
    assert!(other.session.doc().unwrap().model.is_empty());
}

fn enter() -> Event {
    Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn pasted_command_waits_for_enter_even_with_hidden_command_line_and_stale_objects() {
    for visible in [true, false] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.ui.show_command_line = visible;
        app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let handles = app.session.doc().unwrap().model.handles();
        app.run("copyclip", json!({"handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>()})).unwrap();
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, Vec::new());
        let text = "zoom w 620800,3825200 626300,3829500";
        // Some frontends deliver both the key and clipboard payload in the same frame.
        let modifiers = Modifiers::COMMAND;
        frame(
            &mut app,
            &ctx,
            vec![Event::Key { key: Key::V, physical_key: None, pressed: true, repeat: false, modifiers }, Event::Paste(text.into())],
        );
        assert_eq!(app.cmd.buffer, text, "visible={visible}");
        assert!(app.session.running.is_none(), "paste must not start PASTECLIP or execute the command");
        assert_eq!(app.session.doc().unwrap().model.len(), 1);
        assert_eq!(app.session.clipboard.len(), 1, "text must not replace the drawing clipboard");

        frame(&mut app, &ctx, vec![enter()]);
        assert!(app.cmd.buffer.is_empty());
        assert_eq!(app.cmd.history.last().map(String::as_str), Some(text));
        let view = app.session.state().unwrap().view();
        assert!((view.center.x - 623550.0).abs() < 1e-6);
        assert!((view.center.y - 3827350.0).abs() < 1e-6);
    }
}

#[test]
fn pasted_script_path_waits_for_enter() {
    let files = temp_dir::TempDir::new("script-command-line-paste");
    let path = files.file("draw a line.scr", "LINE 0,0 10,0\n\n");
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.cmdline("SCRIPT");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("script"));

    frame(&mut app, &ctx, vec![Event::Paste(path.clone())]);
    assert_eq!(app.cmd.buffer, path, "a pasted path with spaces stays in the command line");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("script"));
    assert!(app.session.doc().unwrap().model.is_empty(), "paste must not run the script");

    frame(&mut app, &ctx, vec![enter()]);
    assert!(app.cmd.buffer.is_empty());
    assert!(app.session.running.is_none());
    assert_eq!(app.session.doc().unwrap().model.len(), 1, "Enter must run the selected script");
}

#[test]
fn paste_appends_unicode_and_whitespace_without_submitting_or_picking_options() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.cmdline("line 0,0");
    frame(&mut app, &ctx, vec![Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(app.cmd.options.is_some());
    app.cmd.buffer = "前缀".into();
    frame(&mut app, &ctx, vec![Event::Paste(" 缺陷\t说明\r\n第二行\r第三行\n".into())]);
    assert_eq!(app.cmd.buffer, "前缀 缺陷 说明 第二行 第三行 ");
    assert!(app.cmd.options.is_none(), "pasting is typing, not accepting the highlighted keyword");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    assert_eq!(app.session.doc().unwrap().model.len(), 0);
    assert!(app.cmd.history.is_empty());
}

#[test]
fn oversized_paste_leaves_the_command_and_buffer_unchanged() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.cmdline("line 0,0");
    app.cmd.buffer = "10,".into();
    frame(&mut app, &ctx, vec![Event::Paste("x".repeat(1024 * 1024))]);
    assert_eq!(app.cmd.buffer, "10,");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    assert!(app.session.log.iter().any(|line| line.contains("Clipboard text is too long")));
    assert_eq!(app.session.doc().unwrap().model.len(), 0);
}

#[test]
fn paste_capacity_follows_earlier_events_in_the_same_frame() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.cmdline("line 0,0");
    app.cmd.buffer = "x".repeat(64 * 1024);
    let backspace = Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(&mut app, &ctx, vec![backspace, Event::Paste("y".into())]);
    assert_eq!(app.cmd.buffer.len(), 64 * 1024, "the byte freed by Backspace takes the paste");
    assert!(app.cmd.buffer.ends_with('y'));

    // Still full: the paste is refused, however it is batched.
    frame(&mut app, &ctx, vec![Event::Paste("z".into())]);
    assert!(app.cmd.buffer.ends_with('y'));
    assert!(app.session.log.iter().any(|line| line.contains("Clipboard text is too long")));
}

#[test]
fn table_paste_after_typing_in_the_same_frame_stays_command_line_text() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    assert!(app.cmd.buffer.is_empty());
    frame(&mut app, &ctx, vec![Event::Text("x".into()), Event::Paste("a\tb\nc\td".into())]);
    assert_eq!(app.cmd.buffer, "xa b c d");
    assert!(app.session.running.is_none(), "typed text owns the paste: no table placement starts");
}

#[test]
fn focused_text_edit_keeps_its_paste_event() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    let mut text = String::new();
    let mut edit_frame = |events| {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            app.logic(ui.ctx());
            let response = ui.text_edit_singleline(&mut text);
            response.request_focus();
            cadcraft_ui_egui::cmdline::keyboard(&mut app, ui.ctx());
        });
        out.textures_delta.clear();
    };
    edit_frame(Vec::new());
    edit_frame(vec![Event::Paste("缺陷说明".into())]);
    assert_eq!(text, "缺陷说明");
    assert!(app.cmd.buffer.is_empty());
    assert!(app.session.running.is_none());
}

#[test]
fn empty_paste_after_copy_still_pastes_the_copied_objects() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let handles = app.session.doc().unwrap().model.handles();
    app.session.set_selection(handles);
    frame(&mut app, &ctx, vec![Event::Copy]);
    assert_eq!(app.session.clipboard.len(), 1);
    frame(&mut app, &ctx, Vec::new());

    // The pinned egui fork sends an empty Paste when the OS clipboard holds neither text nor a picture.
    frame(&mut app, &ctx, vec![Event::Paste(String::new())]);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    assert!(app.cmd.buffer.is_empty());
}

#[test]
fn dynamic_input_paste_edits_the_active_first_box() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.settings.dynmode = true;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.cmdline("line");
    app.cmdline("0,0");
    assert!(cadcraft_ui_egui::cmdline::dyn_frame(&app).is_some());
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(&mut app, &ctx, vec![Event::Text("40".into())]);
    frame(&mut app, &ctx, vec![tab.clone()]);
    frame(&mut app, &ctx, vec![Event::Text("90".into())]);
    frame(&mut app, &ctx, vec![tab]);
    assert!(app.cmd.first_active(), "buffer {:?}", app.cmd.buffer);
    let before = app.cmd.buffer.clone();

    frame(&mut app, &ctx, vec![Event::Paste("50".into())]);
    let separator = before.chars().find(|c| *c == ',' || *c == '<').unwrap();
    assert_eq!(app.cmd.buffer, format!("4050{separator}90"));
    assert!(app.cmd.first_active());
}
