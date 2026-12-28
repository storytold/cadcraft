//! System-clipboard DXF events must reach drawing paste, not the command line, with the real DXF
//! reader and writer, and a copy that cannot be written falls back to a local marker.
//!
//! In its own test binary, not `tests/it`, because it installs the real DXF io hooks: they are
//! process-wide and set once (`set_io` keeps the first value), so in `tests/it` they would change
//! what the other tests' saves and reads do, by test order. The rest of the command-line paste
//! tests are in `tests/it/command_line_paste.rs`.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers};
use serde_json::json;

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

fn unmirrorable_line(app: &mut CadApp, end_x: f64) {
    app.run("line", json!({"points": [[UNMIRRORABLE_LINE_X, 0.0], [end_x, 0.0]]})).unwrap();
}

/// Select `handles`, trigger Copy through the UI, and return the text mirrored to the system clipboard.
fn mirrored_copy(app: &mut CadApp, ctx: &egui::Context, handles: Vec<cadcraft_doc::Handle>) -> String {
    app.session.set_selection(handles);
    let mut text = None;
    for command in frame_commands(app, ctx, vec![Event::Copy]).into_iter().chain(frame_commands(app, ctx, Vec::new())) {
        if let egui::OutputCommand::CopyText(t) = command {
            text = Some(t);
        }
    }
    text.expect("the copy mirrors a marker to the system clipboard")
}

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

/// Two windows copying the same number of objects mirror different fallback markers, so one
/// window's marker is foreign to the other and gets the explicit fallback notice.
#[test]
fn equal_count_fallback_markers_from_two_windows_are_not_mistaken_for_each_other() {
    install_clipboard_io();

    let mut first = CadApp::new(Session::new(), Services::default());
    let first_ctx = egui::Context::default();
    frame(&mut first, &first_ctx, Vec::new());
    unmirrorable_line(&mut first, UNMIRRORABLE_LINE_X + 10.0);
    let first_handles = first.session.doc().unwrap().model.handles();
    let marker_a = mirrored_copy(&mut first, &first_ctx, first_handles);

    let mut second = CadApp::new(Session::new(), Services::default());
    let second_ctx = egui::Context::default();
    frame(&mut second, &second_ctx, Vec::new());
    unmirrorable_line(&mut second, UNMIRRORABLE_LINE_X + 25.0);
    let second_handles = second.session.doc().unwrap().model.handles();
    let marker_b = mirrored_copy(&mut second, &second_ctx, second_handles);

    assert_eq!(first.session.clipboard.len(), second.session.clipboard.len(), "both windows copied the same number of objects");
    assert!(marker_a.contains("(1 objects)"), "the marker still shows the object count: {marker_a}");
    assert!(marker_b.contains("(1 objects)"), "the marker still shows the object count: {marker_b}");
    assert_ne!(marker_a, marker_b, "the two copies have unique identities");

    frame(&mut second, &second_ctx, vec![Event::Paste(marker_a)]);
    assert_eq!(second.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    assert!(
        second.session.log.iter().any(|l| l.contains("another CADCraft window") && l.contains("this window's own clipboard")),
        "expected the foreign-marker fallback notice: {:?}",
        second.session.log
    );
    assert!(
        !second.session.log.iter().any(|l| l.contains("Pasting from this window's in-memory clipboard.")),
        "the equal-count foreign marker must not be mistaken for this window's own: {:?}",
        second.session.log
    );
    second.cmdline("20,30");
    let model = &second.session.doc().unwrap().model;
    let pasted = model.last().expect("the paste places an object");
    let cadcraft_doc::EntityKind::Line(line) = &pasted.kind else { panic!("expected a pasted line") };
    assert!(line.b.x - line.a.x > 20.0, "the second window's own longer line is pasted, not the first window's");
}

/// A fallback marker from an older copy in the same window no longer names the current copy.
#[test]
fn stale_fallback_marker_after_newer_copy_uses_current_copy_with_notice() {
    install_clipboard_io();
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    unmirrorable_line(&mut app, UNMIRRORABLE_LINE_X + 10.0);
    unmirrorable_line(&mut app, UNMIRRORABLE_LINE_X + 25.0);
    let handles: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let old_marker = mirrored_copy(&mut app, &ctx, vec![handles[0]]);
    let new_marker = mirrored_copy(&mut app, &ctx, vec![handles[1]]);
    assert_ne!(old_marker, new_marker, "both copies have the same object count but distinct markers");
    assert_eq!(app.session.clipboard.len(), 1, "both copies have one object");

    frame(&mut app, &ctx, vec![Event::Paste(old_marker)]);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    assert!(
        app.session.log.iter().any(|l| l.contains("another CADCraft window") && l.contains("this window's own clipboard")),
        "expected the stale-marker fallback notice: {:?}",
        app.session.log
    );
    assert!(
        !app.session.log.iter().any(|l| l.contains("Pasting from this window's in-memory clipboard.")),
        "the stale marker must not be mistaken for this window's current copy: {:?}",
        app.session.log
    );
    app.cmdline("20,30");
    let model = &app.session.doc().unwrap().model;
    let pasted = model.last().expect("the paste places an object");
    let cadcraft_doc::EntityKind::Line(line) = &pasted.kind else { panic!("expected a pasted line") };
    assert!(line.b.x - line.a.x > 20.0, "the current longer copy is pasted, not the stale shorter one");

    // Without any current objects the stale marker is refused.
    app.session.clipboard.clear();
    let before = app.session.log.len();
    frame(&mut app, &ctx, vec![Event::Paste(new_marker)]);
    assert!(app.session.running.is_none(), "a stale marker with an empty clipboard starts no paste");
    assert!(
        app.session.log[before..].iter().any(|l| l.contains("cannot be pasted across windows")),
        "expected the empty-clipboard refusal notice: {:?}",
        app.session.log
    );
}

/// A paste that ran with this window's copy because the system clipboard answered late: when the
/// answer then brings another window's objects, the open prompt places those, not nothing.
#[test]
fn late_foreign_answer_gives_the_open_paste_the_newer_objects() {
    use cadcraft_doc::EntityKind;
    use cadcraft_engine::cmd::clipboard;
    install_clipboard_io();
    let mut now = 0.0;
    let mut timed = |app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>, dt: f64| {
        now += dt;
        let installed = egui::Id::unique("command_line_paste_headless_framework");
        if !ctx.data(|d| d.get_temp::<bool>(installed).unwrap_or(false)) {
            cadcraft_ui_egui::framework::install_headless(ctx);
            ctx.data_mut(|d| d.insert_temp(installed, true));
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(now),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        })
        .textures_delta
        .clear();
    };

    // Another window's complete copy: a circle.
    let mut other = CadApp::new(Session::new(), Services::default());
    other.run("circle", json!({"center": [5, 5], "radius": 2})).unwrap();
    other.session.set_selection(other.session.doc().unwrap().model.handles());
    other.run("copyclip", json!({})).unwrap();
    let foreign = clipboard::system_text(&other.session).unwrap().replace("\r\n", "\n");

    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.session.set_selection(app.session.doc().unwrap().model.handles());
    app.run("copyclip", json!({})).unwrap();
    timed(&mut app, &ctx, Vec::new(), 0.01);

    // A menu paste asks the window for the clipboard, gives up after the wait and pastes the line.
    app.start("pasteclip");
    timed(&mut app, &ctx, Vec::new(), 0.01);
    timed(&mut app, &ctx, Vec::new(), 0.7);
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "the wait ran out: this window's copy is being pasted");

    // The answer comes afterwards, within the time it stays answerable.
    timed(&mut app, &ctx, vec![Event::Paste(foreign)], 1.0);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "the prompt is open with the newer objects");
    assert!(matches!(app.session.clipboard[0].kind, EntityKind::Circle(_)));
    app.cmdline("20,30");
    let kinds: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| matches!(e.kind, EntityKind::Circle(_))).collect();
    assert_eq!(kinds, [false, true], "the circle is placed; the click does not cancel the paste");
}

/// Two `Paste` events in one frame: this window's own copy cut short, then another window's
/// complete one. The recovery is refused because the second replaced the copy, and that must not
/// stop the second from pasting.
#[test]
fn a_refused_recovery_does_not_drop_the_complete_paste_after_it() {
    use cadcraft_doc::EntityKind;
    use cadcraft_engine::cmd::clipboard;
    install_clipboard_io();
    let mut other = CadApp::new(Session::new(), Services::default());
    other.run("circle", json!({"center": [5, 5], "radius": 2})).unwrap();
    other.session.set_selection(other.session.doc().unwrap().model.handles());
    other.run("copyclip", json!({})).unwrap();
    let foreign = clipboard::system_text(&other.session).unwrap().replace("\r\n", "\n");

    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, Vec::new());
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.session.set_selection(app.session.doc().unwrap().model.handles());
    let mut mirrored = None;
    for command in frame_commands(&mut app, &ctx, vec![Event::Copy]).into_iter().chain(frame_commands(&mut app, &ctx, Vec::new())) {
        if let egui::OutputCommand::CopyText(text) = command {
            mirrored = Some(text);
        }
    }
    let mut cut = mirrored.expect("the copy is mirrored").replace("\r\n", "\n");
    cut.truncate(cut.rfind("0\nEOF").expect("a complete DXF ends in EOF"));

    frame(&mut app, &ctx, vec![Event::Paste(cut), Event::Paste(foreign)]);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"), "the complete paste still starts");
    assert!(matches!(app.session.clipboard[0].kind, EntityKind::Circle(_)));
    app.cmdline("20,30");
    assert!(app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))), "the foreign circle is placed");
}

/// One frame at `*now + dt`, with the headless framework installed.
fn timed_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>, now: &mut f64, dt: f64) {
    *now += dt;
    let installed = egui::Id::unique("command_line_paste_headless_framework");
    if !ctx.data(|d| d.get_temp::<bool>(installed).unwrap_or(false)) {
        cadcraft_ui_egui::framework::install_headless(ctx);
        ctx.data_mut(|d| d.insert_temp(installed, true));
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        time: Some(*now),
        events,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    })
    .textures_delta
    .clear();
}

/// A window whose menu paste gave up waiting for the system clipboard and is open on its own copy (a
/// line), and the text of another window's complete copy (a circle) that may still answer.
fn paste_open_on_own_copy(now: &mut f64) -> (CadApp, egui::Context, String) {
    use cadcraft_engine::cmd::clipboard;
    install_clipboard_io();
    let mut other = CadApp::new(Session::new(), Services::default());
    other.run("circle", json!({"center": [5, 5], "radius": 2})).unwrap();
    other.session.set_selection(other.session.doc().unwrap().model.handles());
    other.run("copyclip", json!({})).unwrap();
    let foreign = clipboard::system_text(&other.session).unwrap().replace("\r\n", "\n");

    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.session.set_selection(app.session.doc().unwrap().model.handles());
    app.run("copyclip", json!({})).unwrap();
    timed_frame(&mut app, &ctx, Vec::new(), now, 0.01);
    app.start("pasteclip");
    timed_frame(&mut app, &ctx, Vec::new(), now, 0.01);
    timed_frame(&mut app, &ctx, Vec::new(), now, 0.7);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    (app, ctx, foreign)
}

/// A command another event of the frame started before the late answer is not replaced by it.
#[test]
fn late_foreign_answer_leaves_a_command_started_before_it_in_the_frame() {
    let mut now = 0.0;
    let (mut app, ctx, foreign) = paste_open_on_own_copy(&mut now);
    app.session.set_selection(app.session.doc().unwrap().model.handles());
    timed_frame(&mut app, &ctx, vec![Event::ModifiersChanged(Modifiers::SHIFT), Event::Copy, Event::Paste(foreign)], &mut now, 1.0);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("copybase"), "the new command keeps the prompt");
}

/// A paste under a transparent command takes the late answer's objects once that command ends.
#[test]
fn late_foreign_answer_reaches_a_paste_suspended_under_a_transparent_command() {
    use cadcraft_doc::EntityKind;
    let mut now = 0.0;
    let (mut app, ctx, foreign) = paste_open_on_own_copy(&mut now);
    app.cmdline("'zoom");
    assert!(app.session.suspended.is_some(), "the paste waits under ZOOM");
    timed_frame(&mut app, &ctx, vec![Event::Paste(foreign)], &mut now, 1.0);
    app.cmdline("e");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"), "ZOOM ended, the paste goes on");
    app.cmdline("20,30");
    assert!(app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))), "the foreign circle is placed");
}

/// An answer to a request other than the one whose wait started the open paste leaves it alone.
#[test]
fn an_answer_to_another_request_leaves_the_open_paste_on_its_copy() {
    use cadcraft_doc::EntityKind;
    let mut now = 0.0;
    let (mut app, ctx, foreign) = paste_open_on_own_copy(&mut now);
    // The paste ended; a later one is escaped before the window answers the first request.
    app.session.cancel();
    app.start("pasteclip");
    timed_frame(&mut app, &ctx, Vec::new(), &mut now, 0.01);
    timed_frame(&mut app, &ctx, Vec::new(), &mut now, 0.7);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    // The first request's answer (the oldest sent) now arrives: it is not the open paste's own.
    timed_frame(&mut app, &ctx, vec![Event::Paste(foreign)], &mut now, 0.1);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"), "the open paste is not restarted");
    app.cmdline("20,30");
    let model = &app.session.doc().unwrap().model;
    assert!(!model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))), "the other window's circle is not placed");
    assert_eq!(model.len(), 2, "the copy the paste started on is placed: the stale answer did not replace it");
}

/// Two answers in one frame, the first to an abandoned request and the second (plain text) to the one
/// that started the open paste: the first one's objects are not given to that paste.
#[test]
fn objects_of_an_older_answer_are_not_given_to_the_paste_a_later_answer_owns() {
    use cadcraft_doc::EntityKind;
    let mut now = 0.0;
    let (mut app, ctx, foreign) = paste_open_on_own_copy(&mut now);
    app.session.cancel();
    app.start("pasteclip");
    timed_frame(&mut app, &ctx, Vec::new(), &mut now, 0.01);
    timed_frame(&mut app, &ctx, Vec::new(), &mut now, 0.7);
    timed_frame(&mut app, &ctx, vec![Event::Paste(foreign), Event::Paste("text from another program".into())], &mut now, 0.1);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteclip"));
    app.cmdline("20,30");
    let model = &app.session.doc().unwrap().model;
    assert!(!model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))));
    assert_eq!(model.len(), 2, "the paste placed its own copy");
}

/// A late incomplete DXF that answers the request whose wait started the open paste ends that paste
/// with a message; a command started since is left alone.
#[test]
fn late_incomplete_foreign_answer_cancels_the_paste_it_owns_only() {
    let mut now = 0.0;
    let (mut app, ctx, foreign) = paste_open_on_own_copy(&mut now);
    let mut cut = foreign.clone();
    cut.truncate(cut.rfind("0\nEOF").expect("a complete DXF ends in EOF"));
    timed_frame(&mut app, &ctx, vec![Event::Paste(cut.clone())], &mut now, 1.0);
    assert!(app.session.running.is_none(), "the older copy is not placed after a clipboard that could not be read");
    assert!(app.session.log.iter().any(|l| l.contains("Paste cancelled")));

    // The paste was ended by something else first: the answer cancels nothing.
    let mut now = 0.0;
    let (mut app, ctx, _) = paste_open_on_own_copy(&mut now);
    app.session.cancel();
    app.start("copybase");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("copybase"));
    timed_frame(&mut app, &ctx, vec![Event::Paste(cut)], &mut now, 1.0);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("copybase"), "an unrelated command keeps running");
}
