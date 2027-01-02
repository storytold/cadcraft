//! The canvas's right-click menu (#325): Repeat, the Clipboard commands with AutoCAD's rules for
//! what is available, and the selection commands.

use cadcraft_engine::Session;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, context_menu};
use serde_json::json;

/// (label, id, enabled) of the items, with submenu items prefixed by "Sub/".
fn items(app: &CadApp) -> Vec<(String, String, bool)> {
    fn walk(prefix: &str, es: &[Entry], out: &mut Vec<(String, String, bool)>) {
        for e in es {
            match e {
                Entry::Item { label, id, enabled, .. } => out.push((format!("{prefix}{label}"), id.clone(), *enabled)),
                Entry::Sub { label, children } => walk(&format!("{prefix}{label}/"), children, out),
            }
        }
    }
    let mut out = Vec::new();
    for g in context_menu::entries(app) {
        walk("", &g, &mut out);
    }
    out
}

fn enabled(app: &CadApp, id: &str) -> bool {
    items(app).iter().find(|(_, i, _)| i == id).is_some_and(|(_, _, e)| *e)
}

#[test]
fn context_menu_offers_the_clipboard() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let labels: Vec<String> = items(&app).into_iter().map(|(l, _, _)| l).collect();
    for l in [
        "Clipboard/Cut",
        "Clipboard/Copy",
        "Clipboard/Copy with Base Point",
        "Clipboard/Paste",
        "Clipboard/Paste as Block",
        "Clipboard/Paste to Original Coordinates",
        "Clipboard/Paste Special...",
        "Undo",
        "Redo",
        "Pan",
        "Zoom",
    ] {
        assert!(labels.iter().any(|x| x == l), "{l} missing from {labels:?}");
    }
    assert!(!labels.iter().any(|l| l.starts_with("Repeat")), "no command yet");
    assert!(enabled(&app, "pasteclip") && enabled(&app, "pasteblock"), "the system clipboard may hold objects from another window");

    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    app.run("copyclip", json!({ "handles": app.session.doc().unwrap().model.handles().iter().map(|h| h.hex()).collect::<Vec<_>>() })).unwrap();
    let repeat = items(&app).into_iter().next().unwrap();
    assert_eq!((repeat.0.as_str(), repeat.1.as_str()), ("Repeat LINE", "line"));
    assert!(enabled(&app, "pasteclip") && enabled(&app, "pasteblock"));
    assert!(!enabled(&app, "pasteorig"), "Paste to Original Coordinates pastes into another drawing");

    app.run("new", json!({})).unwrap();
    assert!(enabled(&app, "pasteorig"));
    context_menu_selection(&mut app);
}

/// With a selection, the editing commands and Deselect All.
fn context_menu_selection(app: &mut CadApp) {
    assert!(!items(app).iter().any(|(_, id, _)| id == "ai_deselect"));
    app.run("pasteorig", json!({})).unwrap();
    assert_eq!(app.session.selection().len(), 1, "pasted objects are selected");
    let ids: Vec<String> = items(app).into_iter().map(|(_, id, _)| id).collect();
    for id in ["erase", "move", "copy", "ai_deselect", "properties"] {
        assert!(ids.iter().any(|x| x == id), "{id} missing from {ids:?}");
    }
    app.run("ai_deselect", json!({})).unwrap();
    assert!(app.session.selection().is_empty());
}

/// Ctrl+V with a picture on the clipboard (a screenshot) is no `Paste` text event: it asks for an
/// insertion point, in a drawing saved or not (the picture goes inside the drawing).
#[test]
fn a_clipboard_picture_asks_for_a_point_in_any_drawing() {
    // The app sets this at start; the tests of this crate don't start it.
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let ctx = egui::Context::default();
    let picture = || egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::RED)));
    let frame = |app: &mut CadApp| {
        ctx.begin_pass(egui::RawInput { events: vec![picture()], ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };

    let mut app = CadApp::new(Session::new(), Services::default());
    frame(&mut app);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pasteimage"));
    assert!(app.session.prompt_text().contains("insertion point"));
}
/// (label, id, enabled) of the object snap menu's items (#393).
fn snap_items(app: &CadApp) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for g in context_menu::snap_entries(app) {
        for e in g {
            match e {
                Entry::Item { label, id, enabled, .. } => out.push((label, id, enabled)),
                Entry::Sub { label, children } => {
                    for c in children {
                        if let Entry::Item { label: l, id, enabled, .. } = c {
                            out.push((format!("{label}/{l}"), id, enabled));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Shift/Ctrl+right-click: the object snap menu types the same overrides as the command line.
#[test]
fn snap_menu_types_point_modifiers_and_snap_overrides() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let items = snap_items(&app);
    let labels: Vec<&str> = items.iter().map(|(l, _, _)| l.as_str()).collect();
    for l in [
        "Temporary track point",
        "From",
        "Mid Between 2 Points",
        "Point Filters/.X",
        "Point Filters/.YZ",
        "Endpoint",
        "Midpoint",
        "Center",
        "Nearest",
        "None",
        "Osnap Settings...",
    ] {
        assert!(labels.contains(&l), "{l} missing from {labels:?}");
    }
    // No point prompt: only the settings item is available.
    assert!(items.iter().all(|(l, _, on)| *on == (l == "Osnap Settings...")), "{items:?}");

    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    app.cmdline("LINE");
    assert!(snap_items(&app).iter().all(|(_, _, on)| *on), "everything at a point prompt");
    context_menu::choose_snap(&mut app, "_endp");
    assert_eq!(app.session.snap_override(), Some(cadcraft_engine::snap::mode::END));
    assert!(app.session.prompt_text().ends_with("Endpoint of:"), "{}", app.session.prompt_text());
    app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(9.98, 0.02))).unwrap();
    assert_eq!(app.session.last_point, cadcraft_geom::Vec2::new(10.0, 0.0));
    context_menu::choose_snap(&mut app, "_non");
    assert_eq!(app.session.snap_override(), Some(0));
    context_menu::choose_snap(&mut app, "_from");
    assert!(app.session.prompt_text().ends_with("Base point:"), "{}", app.session.prompt_text());
    app.cmdline("");
    context_menu::choose_snap(&mut app, "_tt");
    assert!(app.session.prompt_text().ends_with("Specify temporary OTRACK point:"), "{}", app.session.prompt_text());
}

/// The texts painted in one frame and where each was painted, so a test can click one.
fn painted_texts(app: &mut CadApp, ctx: &egui::Context, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<(String, egui::Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(s) => out.push((s.galley.text().to_string(), s.visual_bounding_rect())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    events.insert(0, egui::Event::ModifiersChanged(modifiers));
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), events, ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    let mut texts = Vec::new();
    for s in &output.shapes {
        collect(&s.shape, &mut texts);
    }
    texts
}

/// The text painted in one frame, one painted text per line.
fn painted(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> String {
    painted_texts(app, ctx, events, modifiers).into_iter().map(|(text, _)| text + "\n").collect()
}

/// Shift+right-click on the canvas during a command opens the snap menu instead of acting as Enter.
#[test]
fn shift_right_click_opens_the_snap_menu() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx, Vec::new(), egui::Modifiers::NONE);
    app.cmdline("LINE 0,0");
    let at = egui::pos2(800.0, 500.0);
    let shift = egui::Modifiers::SHIFT;
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: shift };
    let before = painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], shift);
    assert!(!before.contains("Mid Between 2 Points"));
    painted(&mut app, &ctx, vec![button(true)], shift);
    painted(&mut app, &ctx, vec![button(false)], shift);
    let text = painted(&mut app, &ctx, Vec::new(), egui::Modifiers::NONE);
    for l in ["From", "Mid Between 2 Points", "Endpoint", "Perpendicular", "Osnap Settings..."] {
        assert!(text.contains(l), "{l} missing from the painted menu:\n{text}");
    }
    assert!(app.session.prompt_text().contains("Specify next point"), "no Enter: {}", app.session.prompt_text());
}

/// A quick right-click on the canvas at the insertion point of an INSERT the Blocks palette started
/// cancels it; the same click during a typed INSERT is Enter, which asks the point again.
#[test]
fn quick_right_click_cancels_a_palette_placement_only() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx, Vec::new(), egui::Modifiers::NONE);
    app.session.execute("line", &json!({ "points": [[0, 0], [4, 0]] })).unwrap();
    let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    app.session.execute("block", &json!({ "name": "BOLT", "base": [0, 0], "handles": handles, "keep": "delete" })).unwrap();
    let at = egui::pos2(800.0, 500.0);
    let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    let right_click = |app: &mut CadApp| {
        painted(app, &ctx, vec![egui::Event::PointerMoved(at)], egui::Modifiers::NONE);
        painted(app, &ctx, vec![click(true), click(false)], egui::Modifiers::NONE);
        painted(app, &ctx, Vec::new(), egui::Modifiers::NONE);
    };

    app.cmdline("INSERT");
    app.cmdline("BOLT");
    assert!(app.session.prompt_text().contains("Specify insertion point"), "{}", app.session.prompt_text());
    right_click(&mut app);
    assert!(app.session.prompt_text().contains("Specify insertion point"), "a typed INSERT asks again: {}", app.session.prompt_text());
    app.session.cancel();

    app.cmdline("INSERT");
    app.cmdline("BOLT");
    app.canvas.palette_insert = Some(app.session.commands_started);
    app.cmd.buffer = "12,".into();
    right_click(&mut app);
    assert!(!app.session.prompting(), "the palette's placement ends: {}", app.session.prompt_text());
    assert!(app.cmd.buffer.is_empty(), "the half-typed point goes too: {}", app.cmd.buffer);
}

/// Edit > Paste, the context menu and a typed PASTECLIP (#3320) read the system clipboard first:
/// they are offered with nothing copied here, ask the window for its text, and paste what this
/// window holds when none arrives.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn menu_and_typed_paste_ask_the_window_for_the_system_clipboard() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let spec = cadcraft_engine::find_command("pasteclip").unwrap();
    assert!(app.session.clipboard.is_empty());
    assert!(cadcraft_ui_egui::clipboard::offered(&app.session, spec), "offered while the system clipboard may hold objects");
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        out.viewport_output.into_values().flat_map(|v| v.commands).any(|c| c == egui::ViewportCommand::RequestPaste)
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("pasteclip");
    assert_eq!(running(&app), None, "held until the system clipboard has been read");
    assert!(frame(&mut app, vec![], 0.01), "the window is asked for the clipboard text");
    assert_eq!(running(&app), None);
    assert!(!frame(&mut app, vec![egui::Event::Paste("text from another program".into())], 0.01));
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "the text arrived: paste runs");
    app.session.cancel();

    assert_eq!(app.cmdline("pasteblock"), None);
    assert_eq!(running(&app), None);
    assert!(frame(&mut app, vec![], 0.01));
    assert!(!frame(&mut app, vec![], 0.1));
    assert_eq!(running(&app), None, "still waiting for the window");
    frame(&mut app, vec![], 1.0);
    assert_eq!(running(&app).as_deref(), Some("pasteblock"), "no text came: this window's clipboard is pasted");
}

/// A held paste is dropped by Escape, completes on a `Paste` that arrives on the frame its wait
/// runs out, and a `Paste` answering a request already given up on does not paste again, while a
/// later Ctrl+V does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_paste_is_cancelled_by_escape_and_runs_once() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let paste = || vec![egui::Event::Paste("text from another program".into())];

    // Escape while held: the answer and the timeout paste nothing.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    cadcraft_ui_egui::cmdline::escape(&mut app);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app), None, "an escaped paste does not run when the text arrives");
    app.start("pasteclip");
    frame(&mut app, vec![], 5.0);
    cadcraft_ui_egui::cmdline::escape(&mut app);
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app), None, "an escaped paste does not run at the timeout");
    app.start("pasteclip");
    cadcraft_ui_egui::cmdline::escape(&mut app);
    frame(&mut app, vec![], 5.0);
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app), None, "an escaped paste is dropped before it asks");

    // The text arrives on the frame the wait runs out: that completes the paste, once.
    app.start("pasteclip");
    frame(&mut app, vec![], 5.0);
    frame(&mut app, paste(), 0.6);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
    app.session.cancel();
    frame(&mut app, vec![], 0.6);
    assert_eq!(running(&app), None, "one request pastes once");

    // The wait runs out first: this window's clipboard is pasted, and the late text is not a second paste.
    frame(&mut app, vec![], 2.0);
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.6);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
    app.session.cancel();
    frame(&mut app, paste(), 0.1);
    assert_eq!(running(&app), None, "the late answer does not paste again");

    // An ordinary plain-text Ctrl+V after that is command-line text, not a drawing paste.
    frame(&mut app, paste(), 2.0);
    assert_eq!(running(&app), None);
    app.session.cancel();

    // A Ctrl+V that comes before the late answer takes its place: the first is consumed as the
    // late answer, and the next plain-text Ctrl+V is command-line text, not a drawing paste.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.6);
    app.session.cancel();
    frame(&mut app, paste(), 0.1);
    assert_eq!(running(&app), None, "the Ctrl+V is the answer");
    frame(&mut app, paste(), 0.1);
    assert_eq!(running(&app), None, "plain text is command-line text, not a drawing paste");
    app.session.cancel();

    // A slow answer (Wayland reads asynchronously) is still that request's, not a second paste.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.6);
    app.session.cancel();
    frame(&mut app, paste(), 2.0);
    assert_eq!(running(&app), None, "a late answer pastes nothing");

    // The window answers within its delivery budget or never: after that a plain-text `Paste`
    // is ordinary command-line text, not a drawing paste.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.6);
    app.session.cancel();
    frame(&mut app, paste(), 10.0);
    assert_eq!(running(&app), None);
    app.session.cancel();

    // Typing another command, even one of the interface's own, drops a held paste.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    app.cmdline("quickcalc");
    frame(&mut app, paste(), 0.1);
    assert_eq!(running(&app), None);
    app.start("pasteclip");
    app.cmdline("quickcalc");
    frame(&mut app, vec![], 5.0);
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app), None);

    // A stale answer, to a request whose command was escaped, does not complete a newer held
    // command: that one keeps waiting and runs on its own answer, or at its own deadline.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    cadcraft_ui_egui::cmdline::escape(&mut app);
    app.start("pasteblock");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app), None, "the older request's answer is not the newer command's");
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteblock"), "its own answer runs it");
    app.session.cancel();
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    cadcraft_ui_egui::cmdline::escape(&mut app);
    app.start("pasteblock");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app), None);
    frame(&mut app, vec![], 1.0);
    assert_eq!(running(&app).as_deref(), Some("pasteblock"), "its own deadline runs it");
}

/// Where the window answers within two frames or not at all, a request stops being answerable
/// after those: the paste falls back at once and a later plain-text `Paste` is ordinary
/// command-line text, not a drawing paste or an answer.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn without_late_answers_a_paste_after_the_answer_frames_is_ordinary() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.set_clipboard_late_answers(false);
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>| {
        now += 0.01;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let paste = || vec![egui::Event::Paste("text from another program".into())];

    app.start("pasteclip");
    frame(&mut app, vec![]);
    assert_eq!(running(&app), None, "the answer may still come in the next frame");
    frame(&mut app, vec![]);
    assert_eq!(running(&app), None, "or in the one after");
    frame(&mut app, vec![]);
    assert_eq!(running(&app), None);
    frame(&mut app, vec![]);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "no answer: pasted without waiting for the deadline");
    app.session.cancel();
    frame(&mut app, paste());
    assert_eq!(running(&app), None, "a plain-text Ctrl+V after that is not an answer or a drawing paste");
    app.session.cancel();

    // An answer in the next frame completes the paste, once.
    app.start("pasteclip");
    frame(&mut app, vec![]);
    frame(&mut app, paste());
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
    app.session.cancel();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert_eq!(running(&app), None);

    // A plain-text Ctrl+V in the frame the request goes out is not its answer.
    app.start("pasteblock");
    frame(&mut app, paste());
    assert_eq!(running(&app), None, "the Ctrl+V is not its answer and stays command-line text");
}

/// The window reads the clipboard once the frame after the request is painted, so its answer is in the input of the frame
/// after that. It completes the command that asked, however long the frames take: Paste as Block stays that, and text the
/// drawing cannot take is not typed on the command line.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn without_late_answers_the_answer_two_frames_later_completes_the_paste_that_asked() {
    for dt in [0.01, 0.6] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.set_clipboard_late_answers(false);
        app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let h = app.session.doc().unwrap().model.handles();
        app.session.set_selection(h);
        app.run("copyclip", json!({})).unwrap();
        let ctx = egui::Context::default();
        let mut now = 0.0;
        let mut frame = |app: &mut CadApp, events: Vec<egui::Event>| {
            now += dt;
            ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
            cadcraft_ui_egui::menus::shortcuts(app, &ctx);
            cadcraft_ui_egui::cmdline::keyboard(app, &ctx);
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            out.platform_output.commands.into_iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
        };
        let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
        let copied = frame(&mut app, vec![]).expect("the copy is on the system clipboard as text");

        for text in [copied, "text from another program".to_string()] {
            app.start("pasteblock");
            frame(&mut app, vec![]);
            frame(&mut app, vec![]);
            assert_eq!(running(&app), None, "frames of {dt} s: the answer can still come");
            frame(&mut app, vec![egui::Event::Paste(text)]);
            assert_eq!(running(&app).as_deref(), Some("pasteblock"), "frames of {dt} s");
            assert_eq!(app.cmd.buffer, "", "frames of {dt} s");
            app.session.cancel();
        }
    }
}

/// A paste command the user bound to a key of its own reads the system clipboard first, like a
/// menu paste: the key press is not a `Paste` event, so nothing has been read when it fires.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_paste_bound_to_another_key_asks_the_window_for_the_system_clipboard() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    app.ui.shortcuts.insert("pasteclip".into(), "F9".into());
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>| {
        now += 0.01;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        out.viewport_output.into_values().flat_map(|v| v.commands).any(|c| c == egui::ViewportCommand::RequestPaste)
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let f9 = egui::Event::Key { key: egui::Key::F9, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };

    let asked = frame(&mut app, vec![f9]);
    assert_eq!(running(&app), None, "held until the system clipboard has been read");
    assert!(asked || frame(&mut app, vec![]), "the window is asked for the clipboard text");
    frame(&mut app, vec![egui::Event::Paste("text from another program".into())]);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"), "the text arrived: paste runs");
}

/// A held paste belongs to the drawing it was asked for in: when another drawing is shown before
/// the clipboard has been read (a background open finished), neither the answer nor the wait
/// running out pastes into that one.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_paste_does_not_run_in_another_drawing() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let paste = || vec![egui::Event::Paste("text from another program".into())];
    let first = app.session.active;

    // The answer arrives after the switch.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    app.session.new_drawing(false);
    assert_ne!(app.session.active, first, "the new drawing is the one shown");
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app), None, "the answer does not paste into the other drawing");
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app), None, "nor does the wait running out");

    // No answer: the wait runs out after the switch.
    app.session.active = first;
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    app.session.new_drawing(false);
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app), None, "the fallback does not paste into the other drawing");

    // Back in a drawing that stays shown, a paste still runs.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
}

/// Input that answers the prompt of the command still running drops a paste held meanwhile: the
/// command goes on with that input, and neither the clipboard's answer nor the wait running out
/// cancels it to paste.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn input_to_the_running_command_drops_a_held_paste() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let paste = || vec![egui::Event::Paste("text from another program".into())];

    // A typed coordinate, then the clipboard's answer.
    app.start("line");
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    assert_eq!(running(&app).as_deref(), Some("line"), "the paste is held, LINE still runs");
    assert_eq!(app.cmdline("1,1"), None);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app).as_deref(), Some("line"), "the answer does not cancel LINE to paste");
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app).as_deref(), Some("line"), "nor does the wait running out");

    // A picked point, and no answer.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    app.session.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 5.0))).unwrap();
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app).as_deref(), Some("line"));

    // Without input in between, the held paste still takes over.
    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, paste(), 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
}

/// A menu Paste asks the window for the clipboard and holds. When the answer is a picture, it ends that wait: the wait's
/// timeout must not run `pasteclip` over the picture's prompt.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_picture_that_answers_a_held_paste_is_not_pasted_over_when_the_wait_runs_out() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    app.session.state_mut().unwrap().path = Some(std::env::temp_dir().join("cadcraft-paste-held.dwg").to_string_lossy().into_owned());
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    let picture = egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::RED)));
    frame(&mut app, vec![picture], 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteimage"));
    frame(&mut app, vec![], 5.0);
    assert_eq!(running(&app).as_deref(), Some("pasteimage"), "the picture's prompt is still there");
}

/// A picture that answers Paste as Block or Paste to Original Coordinates does not turn it into a picture paste: the
/// command that was asked for runs, as it does when the answer is text.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_picture_that_answers_another_paste_command_runs_that_command() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>| {
        now += 0.01;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());
    let picture = || vec![egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::RED)))];

    let text = || vec![egui::Event::Paste("text from another program".into())];
    // What running the held command leaves, when the clipboard answers with `answer`.
    let mut outcome = |id: &'static str, answer: Vec<egui::Event>| {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let h = app.session.doc().unwrap().model.handles();
        app.session.set_selection(h);
        app.run("copyclip", json!({})).unwrap();
        app.start(id);
        frame(&mut app, vec![]);
        frame(&mut app, answer);
        (running(&app), app.session.doc().unwrap().model.handles().len())
    };
    for id in ["pasteblock", "pasteorig"] {
        let by_text = outcome(id, text());
        let by_picture = outcome(id, picture());
        assert_ne!(by_picture.0.as_deref(), Some("pasteimage"), "{id}: the picture does not turn it into a picture paste");
        assert_eq!(by_picture, by_text, "{id} runs as asked, as it does when the answer is text");
    }
    assert_eq!(outcome("pasteblock", picture()).0.as_deref(), Some("pasteblock"), "Paste as Block asks for its point");
}

/// A picture that arrives late, after the paste that asked for the clipboard was escaped and another command started,
/// answers nothing: it does not cancel the command that is running.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_late_picture_does_not_cancel_a_command_started_after_the_paste_was_given_up() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    cadcraft_ui_egui::cmdline::escape(&mut app);
    app.start("line");
    assert_eq!(running(&app).as_deref(), Some("line"));
    let picture = egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::RED)));
    frame(&mut app, vec![picture], 0.01);
    assert_eq!(running(&app).as_deref(), Some("line"), "the late picture answers a paste that was given up");
}

/// Edit > Paste of TSV text must still start PASTETABLE while a command waits for input.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn explicit_paste_of_tsv_while_a_command_waits_starts_pastetable() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("line");
    assert!(app.session.prompting());
    app.start("pasteclip");
    assert_eq!(running(&app).as_deref(), Some("line"));
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![egui::Event::Paste("A\tB\n1\t2".into())], 0.01);
    assert_eq!(running(&app).as_deref(), Some("pastetable"));
}

/// An explicit paste command still runs its local-object fallback when the clipboard holds another window's marker.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn explicit_paste_with_a_foreign_local_marker_still_pastes_local_objects() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("pasteclip");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![egui::Event::Paste("CADCraft clipboard (local drawing objects): foreign".into())], 0.01);
    assert_eq!(running(&app).as_deref(), Some("pasteclip"));
}

/// Plain text that arrives while a paste request waits in its launch frame is command-line text and cancels that wait.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unsolicited_paste_text_cancels_the_waiting_paste_it_does_not_answer() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.set_clipboard_late_answers(false);
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        cadcraft_ui_egui::cmdline::keyboard(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    let running = |app: &CadApp| app.session.running.as_ref().map(|r| r.id.clone());

    app.start("pasteblock");
    frame(&mut app, vec![egui::Event::Paste("10,20".into())], 0.01);
    assert_eq!(app.cmd.buffer, "10,20");
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.01);
    frame(&mut app, vec![], 0.01);
    assert_eq!(app.cmd.buffer, "10,20", "the old paste's fallback must not clear the pasted text");
    assert_eq!(running(&app), None);
}

/// A rejected local marker still counts as this frame's Paste, so the same frame's Cmd/Ctrl+V chord is not run again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn rejected_paste_marker_still_suppresses_its_keyboard_chord() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = app.session.doc().unwrap().model.handles();
    app.session.set_selection(h);
    app.run("copyclip", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut now = 0.0;
    let mut frame = |app: &mut CadApp, events: Vec<egui::Event>, dt: f64| {
        now += dt;
        ctx.begin_pass(egui::RawInput { events, time: Some(now), ..Default::default() });
        cadcraft_ui_egui::menus::shortcuts(app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        out.viewport_output.into_values().flat_map(|v| v.commands).any(|c| c == egui::ViewportCommand::RequestPaste)
    };

    let key = egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    frame(&mut app, vec![key, egui::Event::Paste("CADCraft clipboard (local drawing objects): foreign".into())], 0.01);
    assert!(!frame(&mut app, vec![], 0.01), "the rejected paste's chord must not start another paste");
    assert!(app.session.running.is_none());
}

/// MBUTTONPAN 0 (#2720): a middle click opens the snap menu, and dragging with the middle button
/// no longer pans. Choosing an item from that menu sets the snap override for the next point.
/// With MBUTTONPAN 1 (the default) the same drag pans and no menu opens.
#[test]
fn middle_button_pans_or_opens_the_snap_menu_by_mbuttonpan() {
    let none = egui::Modifiers::NONE;
    let button = |button, at, pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: none };
    let middle = |at, pressed| button(egui::PointerButton::Middle, at, pressed);
    let (at, to) = (egui::pos2(800.0, 500.0), egui::pos2(900.0, 560.0));
    // A middle drag from `at` to `to` during LINE. Returns the app and its context, so the menu
    // can be clicked, the texts painted on the frame after the press (the pointer still at `at`)
    // and after the drag, and whether the view's centre moved.
    let drag = |mbuttonpan: &str| {
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        cadcraft_ui_egui::framework::install_headless(&ctx);
        app.logic(&ctx);
        painted(&mut app, &ctx, Vec::new(), none);
        app.cmdline(&format!("MBUTTONPAN {mbuttonpan}"));
        app.cmdline("LINE 0,0");
        let before = app.session.state().unwrap().view().center;
        painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], none);
        painted(&mut app, &ctx, vec![middle(at, true)], none);
        let pressed = painted_texts(&mut app, &ctx, Vec::new(), none);
        painted(&mut app, &ctx, vec![egui::Event::PointerMoved(to)], none);
        painted(&mut app, &ctx, vec![middle(to, false)], none);
        let texts = painted_texts(&mut app, &ctx, Vec::new(), none);
        let moved = app.session.state().unwrap().view().center.dist(before) > 1e-9;
        (app, ctx, pressed, texts, moved)
    };
    let has = |texts: &[(String, egui::Rect)], label: &str| texts.iter().any(|(text, _)| text == label);

    let (mut app, ctx, pressed, texts, moved) = drag("0");
    for l in ["From", "Mid Between 2 Points", "Endpoint", "Osnap Settings..."] {
        assert!(has(&texts, l), "{l} missing from the painted menu:\n{texts:?}");
    }
    assert!(!moved, "MBUTTONPAN 0: the middle button doesn't pan");
    // The menu opens at the press, as #2720 asks, and stays there while the pointer moves on to
    // `to` (100 px right). Only its left edge is checked against `at`: a menu this tall opens
    // above the pointer when it doesn't fit below, as egui places it.
    let from = |texts: &[(String, egui::Rect)]| texts.iter().find(|(text, _)| text == "From").map(|(_, rect)| rect.min);
    let (opened, kept) = (from(&pressed).unwrap(), from(&texts).unwrap());
    assert!((0.0..=24.0).contains(&(opened.x - at.x)), "the menu opens at the press {at:?}, not at {opened:?}");
    assert!(opened.distance(kept) < 0.5, "the menu stays where it opened ({opened:?}), not following the pointer ({kept:?})");
    assert!(app.session.prompt_text().contains("Specify next point"), "the command keeps its prompt: {}", app.session.prompt_text());

    // Clicking Endpoint in the menu sets the override; the click doesn't reach LINE as a point.
    let endpoint = texts.iter().find(|(text, _)| text == "Endpoint").map(|(_, rect)| rect.center()).unwrap();
    painted(&mut app, &ctx, vec![egui::Event::PointerMoved(endpoint)], none);
    painted(&mut app, &ctx, vec![button(egui::PointerButton::Primary, endpoint, true)], none);
    painted(&mut app, &ctx, vec![button(egui::PointerButton::Primary, endpoint, false)], none);
    let after = painted_texts(&mut app, &ctx, Vec::new(), none);
    assert_eq!(app.session.snap_override(), Some(cadcraft_engine::snap::mode::END));
    assert!(app.session.prompt_text().ends_with("Endpoint of:"), "{}", app.session.prompt_text());
    assert!(!has(&after, "Mid Between 2 Points"), "choosing an item closes the menu:\n{after:?}");

    let (_, _, _, texts, moved) = drag("1");
    assert!(!has(&texts, "Mid Between 2 Points"), "MBUTTONPAN 1 opens no menu:\n{texts:?}");
    assert!(moved, "MBUTTONPAN 1: the middle button pans");
}

/// A double middle click zooms to the extents with MBUTTONPAN 1 only; with 0 the middle button
/// belongs to the snap menu and leaves the view alone.
#[test]
fn double_middle_click_zooms_to_the_extents_only_with_mbuttonpan() {
    let none = egui::Modifiers::NONE;
    let at = egui::pos2(800.0, 500.0);
    let middle = |at, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed, modifiers: none };
    // Returns the view's centre and height before and after the double click.
    let double_click = |mbuttonpan: &str| {
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        cadcraft_ui_egui::framework::install_headless(&ctx);
        app.logic(&ctx);
        painted(&mut app, &ctx, Vec::new(), none);
        app.cmdline(&format!("MBUTTONPAN {mbuttonpan}"));
        // An object far from the view, so Zoom Extents has to move it.
        app.session.execute("line", &json!({ "points": [[1000, 1000], [1100, 1000]] })).unwrap();
        painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], none);
        let view = |app: &CadApp| {
            let view = app.session.state().unwrap().view();
            (view.center, view.height)
        };
        let before = view(&app);
        painted(&mut app, &ctx, vec![middle(at, true)], none);
        painted(&mut app, &ctx, vec![middle(at, false)], none);
        // The second click drifts left, within egui's click distance: with MBUTTONPAN 0 the first
        // press opened the snap menu at `at`, and it lands beside that menu, on the canvas.
        let (pressed, released) = (at - egui::vec2(3.0, 0.0), at - egui::vec2(5.0, 0.0));
        painted(&mut app, &ctx, vec![egui::Event::PointerMoved(pressed), middle(pressed, true)], none);
        painted(&mut app, &ctx, vec![egui::Event::PointerMoved(released), middle(released, false)], none);
        // A few more frames, in case the UI runtime holds events back (it passes on one press per frame).
        for _ in 0..3 {
            painted(&mut app, &ctx, Vec::new(), none);
        }
        (before, view(&app))
    };
    let (_, (after, _)) = double_click("1");
    let line = cadcraft_geom::Vec2::new(1050.0, 1000.0);
    assert!(after.dist(line) < 100.0, "MBUTTONPAN 1: a double middle click zooms to the extents, not to {after:?}");
    let (before, after) = double_click("0");
    assert!(after.0.dist(before.0) < 1e-9 && (after.1 - before.1).abs() < 1e-9, "MBUTTONPAN 0: the view stays {before:?}, not {after:?}");
}
