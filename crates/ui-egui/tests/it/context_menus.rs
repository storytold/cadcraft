//! The canvas's shortcut menus (#512): the command menu while a command runs (Enter, Cancel,
//! Recent Input, the prompt's options, Snap Overrides, Pan/Zoom), the selection menu with the
//! selected object type's edit commands, Recent Commands, and time-sensitive right-click.

use cadcraft_engine::Session;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, cmdline, context_menu};
use serde_json::json;

/// (label, id, enabled) of the items, with submenu items prefixed by "Sub/".
fn flatten(groups: &[Vec<Entry>]) -> Vec<(String, String, bool)> {
    fn walk(prefix: &str, es: &[Entry], out: &mut Vec<(String, String, bool)>) {
        for e in es {
            match e {
                Entry::Item { label, id, enabled, .. } => out.push((format!("{prefix}{label}"), id.clone(), *enabled)),
                Entry::Sub { label, children } => walk(&format!("{prefix}{label}/"), children, out),
            }
        }
    }
    let mut out = Vec::new();
    for g in groups {
        walk("", g, &mut out);
    }
    out
}

fn labels(groups: &[Vec<Entry>]) -> Vec<String> {
    flatten(groups).into_iter().map(|(l, _, _)| l).collect()
}

fn ids(groups: &[Vec<Entry>]) -> Vec<String> {
    flatten(groups).into_iter().map(|(_, id, _)| id).collect()
}

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

/// Select everything in model space.
fn select_all(app: &mut CadApp) {
    let all = app.session.doc().unwrap().model.handles();
    app.session.set_selection(all);
}

fn type_line(app: &mut CadApp, text: &str) {
    app.cmd.buffer = text.into();
    cmdline::submit(app);
}

#[test]
fn command_menu_offers_enter_cancel_options_snaps_and_views() {
    let mut app = app();
    // Typed as is (Dynamic Input would make the second point relative).
    app.session.settings.dynmode = false;
    assert!(context_menu::command_entries(&app).is_none(), "no command, no command menu");
    type_line(&mut app, "LINE");
    type_line(&mut app, "0,0");
    type_line(&mut app, "10,0");
    let groups = context_menu::command_entries(&app).unwrap();
    let l = labels(&groups);
    for want in
        ["Enter", "Cancel", "Recent Input/10,0", "Recent Input/0,0", "Undo", "Snap Overrides/Endpoint", "Snap Overrides/From", "Zoom/Zoom Extents"]
    {
        assert!(l.iter().any(|x| x == want), "{want} missing from {l:?}");
    }
    let recent: Vec<_> = l.iter().filter(|x| x.starts_with("Recent Input/")).collect();
    assert_eq!(recent, ["Recent Input/10,0", "Recent Input/0,0"], "newest first");
    assert!(!l.iter().any(|x| x == "Recent Input/LINE"), "command names aren't input");

    // The prompt's option is the same input as typing it: LINE's Undo removes the segment.
    context_menu::choose(&mut app, "keyword:Undo");
    assert!(app.session.prompt_text().contains("next point"), "{}", app.session.prompt_text());
    // Recent Input types the value again: the segment comes back.
    context_menu::choose(&mut app, "type:10,0");
    // Zoom is transparent: the command keeps running.
    context_menu::choose(&mut app, "type:'zoom.extents");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    // Enter ends LINE with its one segment.
    context_menu::choose(&mut app, context_menu::ENTER);
    assert!(app.session.running.is_none());
    assert_eq!(app.session.doc().unwrap().model.handles().len(), 1);

    // A snap override is typed at the point prompt; Cancel is Escape.
    type_line(&mut app, "CIRCLE");
    context_menu::choose(&mut app, "snap:_endp");
    assert_eq!(app.session.snap_override(), Some(cadcraft_engine::snap::mode::END));
    context_menu::choose(&mut app, context_menu::CANCEL);
    assert!(app.session.running.is_none());
}

#[test]
fn snap_overrides_only_at_point_prompts() {
    let mut app = app();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    type_line(&mut app, "ERASE");
    let l = labels(&context_menu::command_entries(&app).unwrap());
    assert!(l.iter().any(|x| x == "Enter"));
    assert!(!l.iter().any(|x| x.starts_with("Snap Overrides/")), "Select objects isn't a point prompt: {l:?}");
}

#[test]
fn idle_menu_lists_recent_commands_and_selection_commands() {
    let mut app = app();
    let l = labels(&context_menu::entries(&app));
    assert!(!l.iter().any(|x| x.starts_with("Recent Commands/")), "nothing ran yet");
    assert!(!ids(&context_menu::entries(&app)).iter().any(|i| i == "erase"), "no selection");
    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    app.cmdline("CIRCLE 5,5 2");
    let g = context_menu::entries(&app);
    let l = labels(&g);
    let recent: Vec<_> = l.iter().filter(|x| x.starts_with("Recent Commands/")).collect();
    assert_eq!(recent, ["Recent Commands/CIRCLE", "Recent Commands/LINE"]);
    assert_eq!(l.first().map(String::as_str), Some("Repeat CIRCLE"));

    select_all(&mut app);
    let g = context_menu::entries(&app);
    let ids = ids(&g);
    for id in ["erase", "move", "copy", "scale", "rotate", "draworder.front", "draworder.back", "group", "ai_deselect", "properties", "qselect"] {
        assert!(ids.iter().any(|x| x == id), "{id} missing from {ids:?}");
    }
    // Items for commands that don't exist are left out, not stubbed.
    for id in ids.iter().filter(|i| !i.contains(':')) {
        let id = id.strip_prefix(context_menu::COMMAND).unwrap_or(id);
        assert!(cadcraft_engine::find_command(id).is_some() || cadcraft_ui_egui::menus::is_ui_command(id), "{id} isn't a command");
    }
    // A line and a circle: no object-specific commands for a mixed selection.
    assert!(context_menu::object_entries(&app).is_empty());
    // Choosing an item starts the command, acting on the selection.
    context_menu::choose(&mut app, "erase");
    assert!(app.session.doc().unwrap().model.handles().is_empty());
}

#[test]
fn selection_menu_has_the_object_types_edit_commands() {
    let cases = [
        // A single text's Edit Text opens the Edit Text window: the id carries the handle.
        ("text", json!({ "at": [0, 0], "text": "hi" }), "textedit:"),
        ("pline", json!({ "vertices": [[0, 0], [10, 0], [10, 5]] }), "pedit"),
        ("spline", json!({ "fit": [[0, 0], [5, 5], [10, 0]] }), "splinedit"),
    ];
    for (cmd, params, edit) in cases {
        let mut app = app();
        app.run(cmd, params).unwrap();
        select_all(&mut app);
        let g = vec![context_menu::object_entries(&app)];
        let hit = ids(&g).iter().find(|i| i.starts_with(edit)).cloned();
        assert!(hit.is_some(), "{cmd}: {edit} missing from {:?}", labels(&g));
        assert!(ids(&context_menu::entries(&app)).iter().any(|i| i.starts_with(edit)));
        // Choosing the window's entry opens the dialog on the object; the double-click keeps its
        // in-place editing (#842).
        if let Some(id) = hit.filter(|i| i.starts_with("textedit:")) {
            context_menu::choose(&mut app, &id);
            assert_eq!(app.ui.dialog.as_deref(), Some(id.as_str()));
        }
    }
    // Several selected texts keep the TEXTEDIT command line: the window edits one object at a time.
    let mut several = app();
    several.run("text", json!({ "at": [0, 0], "text": "hi" })).unwrap();
    several.run("text", json!({ "at": [0, 4], "text": "ho" })).unwrap();
    select_all(&mut several);
    assert!(ids(&[context_menu::object_entries(&several)]).iter().any(|i| i == "textedit"));
    // Polyline Edit, not the command's bare "Polyline" label.
    let mut pline = app();
    pline.run("pline", json!({ "vertices": [[0, 0], [10, 0]] })).unwrap();
    select_all(&mut pline);
    assert_eq!(labels(&[context_menu::object_entries(&pline)]), ["Polyline Edit"]);
}

#[test]
fn a_selected_block_reference_offers_the_block_editor() {
    let mut app = app();
    let l = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    app.run("block", json!({ "name": "Door", "base": [0, 0], "handles": [l] })).unwrap();
    select_all(&mut app);
    let g = vec![context_menu::object_entries(&app)];
    assert_eq!(labels(&g), ["Block Editor", "Edit Reference In-Place"]);
    // Choosing it opens the Block Editor on that block; its own menu then saves and closes it.
    cadcraft_ui_egui::menus::activate(&mut app, "bedit");
    assert_eq!(app.session.state().unwrap().block_editor(), Some("Door"));
    let menu = ids(&context_menu::entries(&app));
    assert!(["bsave", "bsaveas", "bclose"].iter().all(|id| menu.iter().any(|i| i == id)), "{menu:?}");
    cadcraft_ui_egui::menus::activate(&mut app, "bclose");
    assert_eq!(app.session.state().unwrap().block_editor(), None);
}

/// The text painted in one frame at `time` (seconds).
fn painted(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>, time: f64) -> String {
    fn collect(shape: &egui::Shape, text: &mut String) {
        match shape {
            egui::Shape::Text(s) => {
                text.push_str(s.galley.text());
                text.push('\n');
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    let mut text = String::new();
    for s in &output.shapes {
        collect(&s.shape, &mut text);
    }
    text
}

/// A quick right-click during a command is Enter; holding the button opens the command menu.
#[test]
fn time_sensitive_right_click() {
    let mut app = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx, Vec::new(), 0.0);
    let at = egui::pos2(800.0, 500.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], 0.1);

    // Held: the menu opens and the command keeps running.
    app.cmdline("LINE 0,0 10,0");
    painted(&mut app, &ctx, vec![button(true)], 1.0);
    painted(&mut app, &ctx, Vec::new(), 1.2);
    painted(&mut app, &ctx, vec![button(false)], 1.0 + context_menu::HOLD_SECS + 0.1);
    let text = painted(&mut app, &ctx, Vec::new(), 1.5);
    for l in ["Enter", "Cancel", "Undo", "Snap Overrides", "Zoom"] {
        assert!(text.contains(l), "{l} missing from the painted menu:\n{text}");
    }
    assert!(app.session.prompt_text().contains("next point"), "no Enter: {}", app.session.prompt_text());
    // A quick click elsewhere closes the menu and is Enter.
    let away = egui::pos2(400.0, 300.0);
    let quick = |pressed| egui::Event::PointerButton { pos: away, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    painted(&mut app, &ctx, vec![egui::Event::PointerMoved(away)], 2.0);
    painted(&mut app, &ctx, vec![quick(true)], 3.0);
    painted(&mut app, &ctx, vec![quick(false)], 3.05);
    painted(&mut app, &ctx, Vec::new(), 3.1);
    assert!(app.session.running.is_none(), "a quick right-click is Enter: {}", app.session.prompt_text());
    assert_eq!(app.session.doc().unwrap().model.handles().len(), 1);

    // Between commands a quick right-click is Enter too: it repeats LINE (it opened the shortcut
    // menu instead).
    painted(&mut app, &ctx, vec![quick(true)], 4.0);
    painted(&mut app, &ctx, vec![quick(false)], 4.05);
    let text = painted(&mut app, &ctx, Vec::new(), 4.1);
    assert!(app.session.running.is_some(), "a quick right-click repeats LINE: {}", app.session.prompt_text());
    assert!(!text.contains("Repeat LINE"), "no shortcut menu on a quick click:\n{text}");
    app.session.input(cadcraft_engine::Input::Cancel).unwrap();
    // Held, it opens the shortcut menu and repeats nothing.
    painted(&mut app, &ctx, vec![quick(true)], 5.0);
    painted(&mut app, &ctx, Vec::new(), 5.2);
    painted(&mut app, &ctx, vec![quick(false)], 5.0 + context_menu::HOLD_SECS + 0.1);
    let text = painted(&mut app, &ctx, Vec::new(), 5.5);
    assert!(text.contains("Repeat LINE"), "Repeat LINE missing from the painted menu:\n{text}");
    assert!(app.session.running.is_none(), "held, no repeat: {}", app.session.prompt_text());

    // A quick click enters what was typed, as the Enter key does (#1387): a command name between
    // commands (not a repeat of LINE)…
    painted(
        &mut app,
        &ctx,
        vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        5.6,
    );
    // The menu closes on the frame after Escape.
    painted(&mut app, &ctx, Vec::new(), 5.7);
    app.cmd.buffer = "circle".into();
    painted(&mut app, &ctx, vec![quick(true)], 6.0);
    painted(&mut app, &ctx, vec![quick(false)], 6.05);
    painted(&mut app, &ctx, Vec::new(), 6.1);
    assert!(app.session.prompt_text().contains("center point"), "the typed CIRCLE starts: {}", app.session.prompt_text());
    // …and a point while a command runs.
    app.cmd.buffer = "5,5".into();
    painted(&mut app, &ctx, vec![quick(true)], 7.0);
    painted(&mut app, &ctx, vec![quick(false)], 7.05);
    painted(&mut app, &ctx, Vec::new(), 7.1);
    assert!(app.session.prompt_text().contains("radius"), "the typed center is entered: {}", app.session.prompt_text());
}

#[test]
fn idle_menu_lists_and_repeats_lisp_commands() {
    let mut app = app();
    assert!(!labels(&context_menu::entries(&app)).iter().any(|x| x.starts_with("LISP Commands/")), "no LISP loaded");
    app.cmdline("(defun c:pidinst () (setq *ran* (1+ (if *ran* *ran* 0))) (princ))");
    app.cmdline("(defun c:pidlinea () (princ))");
    app.cmdline("PIDINST");
    let g = context_menu::entries(&app);
    let l = labels(&g);
    assert_eq!(l.first().map(String::as_str), Some("Repeat PIDINST"));
    assert!(l.iter().any(|x| x == "Recent Commands/PIDINST"), "{l:?}");
    let lisp: Vec<_> = l.iter().filter(|x| x.starts_with("LISP Commands/")).collect();
    assert_eq!(lisp, ["LISP Commands/PIDINST", "LISP Commands/PIDLINEA"]);
    // The command line's menu lists it under Recent Commands too.
    assert!(labels(&cadcraft_ui_egui::shortcut_menus::command_line_entries(&app)).iter().any(|x| x == "Recent Commands/PIDINST"));
    // Choosing an item runs the LISP command.
    context_menu::choose(&mut app, "pidinst");
    assert_eq!(app.cmdline("(princ *ran*)"), None);
    assert!(app.session.log.iter().any(|x| x.trim() == "2"), "{:?}", app.session.log.iter().rev().take(4).collect::<Vec<_>>());
}

/// Choosing `C` starts CIRCLE, and a UI command's name opens that, so a `c:` function with such a
/// name is not offered: the menu would run something else.
#[test]
fn a_lisp_command_another_command_takes_over_is_not_listed() {
    let mut app = app();
    app.cmdline("(defun c:c () (princ))");
    app.cmdline(&format!("(defun c:{} () (princ))", cadcraft_ui_egui::menus::UI_COMMANDS[0].0));
    // The interface takes every `ui.` name, listed in UI_COMMANDS or not.
    app.cmdline("(defun c:ui.dialog.close () (princ))");
    app.cmdline("(defun c:pidinst () (princ))");
    let lisp: Vec<_> = labels(&context_menu::entries(&app)).into_iter().filter(|x| x.starts_with("LISP Commands/")).collect();
    assert_eq!(lisp, ["LISP Commands/PIDINST"]);
    assert_eq!(context_menu::lisp_commands(&app), ["PIDINST"]);
}

/// More commands than the old limit of 40 are all listed.
#[test]
fn every_lisp_command_of_a_large_library_is_listed() {
    let mut app = app();
    for k in 0..60 {
        app.cmdline(&format!("(defun c:pidz{k:02} () (princ))"));
    }
    let n = labels(&context_menu::entries(&app)).iter().filter(|x| x.starts_with("LISP Commands/")).count();
    assert_eq!(n, 60);
}

/// An item of the LISP Commands submenu: (id, enabled).
fn lisp_item(app: &CadApp, name: &str) -> Option<(String, bool)> {
    let label = format!("LISP Commands/{name}");
    flatten(&context_menu::entries(app)).into_iter().find(|(l, _, _)| *l == label).map(|(_, id, enabled)| (id, enabled))
}

/// A command named like one of the menus' own actions (`type:line` is the menus' "type LINE";
/// `cmdline:copy` the command line menu's Copy History) still runs as the command it is.
#[test]
fn a_lisp_command_named_like_a_menu_action_runs_as_itself() {
    let mut app = app();
    app.cmdline("(defun c:type:line () (setq *ran* \"type\") (princ))");
    app.cmdline("(defun c:cmdline:copy () (setq *ran* \"copy\") (princ))");
    let ran = |app: &mut CadApp| {
        app.cmdline("(princ *ran*)");
        app.session.log.last().cloned().unwrap_or_default()
    };
    let (id, _) = lisp_item(&app, "TYPE:LINE").expect("listed");
    context_menu::choose(&mut app, &id);
    assert!(app.session.running.is_none(), "LINE did not start");
    assert!(ran(&mut app).contains("type"));
    let (id, _) = lisp_item(&app, "CMDLINE:COPY").expect("listed");
    let ctx = egui::Context::default();
    cadcraft_ui_egui::shortcut_menus::choose(&mut app, &ctx, &id);
    assert!(ran(&mut app).contains("copy"));
    // The command line menu's Recent Commands too.
    let recent: Vec<_> = flatten(&[cadcraft_ui_egui::context_menu::recent_entries(&app)]).into_iter().map(|(_, id, _)| id).collect();
    assert!(recent.iter().all(|id| id.starts_with(context_menu::COMMAND)), "{recent:?}");
}

/// While a LISP routine waits for input, START does not run another LISP command: its items are
/// listed but disabled (AutoComplete leaves them out: `cmdline`'s tests).
#[test]
fn lisp_commands_wait_while_a_routine_runs() {
    let mut app = app();
    app.cmdline("(defun c:pidinst () (princ))");
    app.cmdline("(defun c:ask () (getstring \"Name: \") (princ))");
    app.cmdline("pidinst");
    assert_eq!(lisp_item(&app, "PIDINST").map(|(_, e)| e), Some(true));
    app.cmdline("ask");
    assert!(app.session.lisp_running(), "ASK waits in getstring");
    assert_eq!(lisp_item(&app, "PIDINST").map(|(_, e)| e), Some(false));
    let recent = flatten(&[context_menu::recent_entries(&app)]);
    assert!(recent.iter().any(|(l, _, enabled)| l == "PIDINST" && !enabled), "{recent:?}");
}
