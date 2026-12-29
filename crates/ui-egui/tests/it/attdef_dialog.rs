//! The Attribute Definition dialog: ATTDEF typed opens it; OK with a typed point makes the
//! definition; "Specify on-screen" starts -ATTDEF asking only for the start point; -ATTDEF keeps
//! the command line; the Properties palette lists a definition's rows.

use cadcraft_engine::doc::{Attrib, EntityKind, HAlign, VAlign};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services, attdefdlg, menus};
use serde_json::json;

fn attdefs(app: &CadApp) -> Vec<Attrib> {
    app.session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::AttDef(a) => Some(a.clone()),
            _ => None,
        })
        .collect()
}

/// The text painted in one frame.
fn painted(app: &mut CadApp, ctx: &egui::Context) -> String {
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
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    let mut text = String::new();
    for s in &output.shapes {
        collect(&s.shape, &mut text);
    }
    text
}

#[test]
fn typed_attdef_opens_the_dialog_and_ok_makes_the_definition() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "attdef");
    assert_eq!(app.ui.dialog.as_deref(), Some("attdef"));
    assert!(app.session.running.is_none(), "the dialog, not the command-line prompts");
    assert!(app.attdef.on_screen && app.attdef.justification == "Left" && app.attdef.style == "Standard");

    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx);
    let text = painted(&mut app, &ctx);
    for s in [
        "Attribute Definition",
        "Mode",
        "Invisible",
        "Lock position",
        "Tag",
        "Prompt",
        "Default",
        "Insertion Point",
        "Text Settings",
        "Justification",
        "Text style",
        "OK",
    ] {
        assert!(text.contains(s), "{s} missing from:\n{text}");
    }

    let st = &mut app.attdef;
    st.tag = "no".into();
    st.prompt = "Number".into();
    st.default = "1".into();
    st.on_screen = false;
    st.x = "10".into();
    st.y = "20".into();
    st.justification = "Middle center".into();
    st.height = "2.5".into();
    st.rotation = "90".into();
    st.invisible = true;
    st.lock_position = true;
    assert!(attdefdlg::confirm(&mut app), "{:?}", app.attdef.error);
    let a = &attdefs(&app)[0];
    assert_eq!((a.tag.as_str(), a.prompt.as_str(), a.text.value.as_str()), ("NO", "Number", "1"));
    assert_eq!((a.text.halign, a.text.valign), (HAlign::Center, VAlign::Middle));
    assert_eq!(a.text.align_pt.map(|p| (p.x, p.y)), Some((10.0, 20.0)));
    assert_eq!(a.text.height, 2.5);
    assert!((a.text.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(a.invisible && a.modes.lock_position && !a.constant && !a.modes.verify);

    // A tag with a space and a bad height are refused; the dialog stays with the reason.
    app.attdef.tag = "two words".into();
    assert!(!attdefdlg::confirm(&mut app));
    assert!(app.attdef.error.as_deref().is_some_and(|e| e.contains("tag")));
    app.attdef.tag = "ok".into();
    app.attdef.height = "big".into();
    assert!(!attdefdlg::confirm(&mut app));
    assert!(app.attdef.error.as_deref().is_some_and(|e| e.contains("height")), "{:?}", app.attdef.error);
    assert_eq!(attdefs(&app).len(), 1);
}

#[test]
fn specify_on_screen_starts_attdef_asking_only_for_the_point() {
    let mut app = CadApp::new(Session::new(), Services::default());
    attdefdlg::open(&mut app);
    let st = &mut app.attdef;
    st.tag = "A".into();
    st.default = "x".into();
    st.justification = "Top right".into();
    st.height = "3".into();
    st.constant = true;
    assert!(attdefdlg::confirm(&mut app), "{:?}", app.attdef.error);
    assert!(app.session.running.as_ref().is_some_and(|r| r.id == "attdef"));
    assert!(app.session.prompt_text().ends_with("Specify top-right point of text:"), "{}", app.session.prompt_text());
    assert!(app.session.attdef_answers.is_none(), "taken by the command");
    app.session.input(Input::Point(Vec2::new(4.0, 5.0))).unwrap();
    assert!(app.session.running.is_none(), "nothing more is asked: {}", app.session.prompt_text());
    let a = &attdefs(&app)[0];
    assert_eq!((a.tag.as_str(), a.text.value.as_str(), a.constant), ("A", "x", true));
    assert_eq!((a.text.halign, a.text.valign), (HAlign::Right, VAlign::Top));
    assert_eq!(a.text.align_pt.map(|p| (p.x, p.y)), Some((4.0, 5.0)));
    assert_eq!(a.text.height, 3.0);

    // Align below the previous definition: no point, the previous one's text settings.
    attdefdlg::open(&mut app);
    app.attdef.tag = "B".into();
    app.attdef.align_below = true;
    assert!(attdefdlg::confirm(&mut app), "{:?}", app.attdef.error);
    assert!(app.session.running.is_none());
    let b = &attdefs(&app)[1];
    assert_eq!((b.text.halign, b.text.valign, b.text.height), (HAlign::Right, VAlign::Top, 3.0));
    let at = b.text.justify_point();
    assert!((at.x - 4.0).abs() < 1e-9 && (at.y - 0.0).abs() < 1e-9, "{at:?}: one line (5/3 of the height) below");
}

#[test]
fn dash_attdef_keeps_the_command_line() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.cmdline("-attdef");
    assert!(app.ui.dialog.is_none());
    assert!(app.session.running.as_ref().is_some_and(|r| r.id == "attdef"));
    assert!(app.session.prompt_text().contains("Enter an option to change"), "{}", app.session.prompt_text());
    app.session.cancel();

    // JSON calls never open the dialog.
    app.run("attdef", json!({ "tag": "J", "at": [0, 0] })).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(attdefs(&app).len(), 1);
}

#[test]
fn the_properties_palette_lists_a_definitions_rows() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let r = app.run("attdef", json!({ "tag": "NO", "prompt": "Number", "default": "1", "at": [0, 0], "justify": "TR" })).unwrap();
    let h = cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![h]);
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx);
    let text = painted(&mut app, &ctx);
    // (Drop-down and field contents are not painted shapes here, so only the row labels are checked.)
    for s in [
        "Tag",
        "Prompt",
        "Default",
        "Style",
        "Justification",
        "Height",
        "Rotation",
        "Width factor",
        "Invisible",
        "Constant",
        "Verify",
        "Preset",
        "Lock position",
    ] {
        assert!(text.lines().any(|l| l == s), "{s} missing from:\n{text}");
    }
}

#[test]
fn the_modes_start_from_aflags_and_ok_keeps_them_there() {
    let mut app = CadApp::new(Session::new(), Services::default());
    // AFLAGS 16 (Lock position) unless the drawing says otherwise, as -ATTDEF starts.
    attdefdlg::open(&mut app);
    let st = &app.attdef;
    assert_eq!([st.invisible, st.constant, st.verify, st.preset, st.lock_position], [false, false, false, false, true]);
    app.run("setvar", json!({ "name": "AFLAGS", "value": 1 + 4 + 32 })).unwrap();
    attdefdlg::open(&mut app);
    let st = &mut app.attdef;
    assert_eq!([st.invisible, st.constant, st.verify, st.preset, st.lock_position], [true, false, true, false, false]);
    // OK keeps what the dialog shows (Multiple lines, which it doesn't, stays as it was), and
    // -ATTDEF starts from it.
    st.tag = "A".into();
    st.on_screen = false;
    st.verify = false;
    st.preset = true;
    assert!(attdefdlg::confirm(&mut app), "{:?}", app.attdef.error);
    assert_eq!(app.session.doc().unwrap().header.i64("AFLAGS", 0), 1 + 8 + 32);
    let a = &attdefs(&app)[0];
    assert!(a.invisible && a.modes.preset && !a.modes.verify && !a.modes.lock_position, "{a:?}");
    app.cmdline("-attdef");
    assert!(app.session.log.iter().any(|l| l.starts_with("Invisible=Y  Constant=N  Verify=N  Preset=Y  Lock position=N")), "{:?}", app.session.log);
    app.session.cancel();
}

/// A definition the dialog can't make leaves AFLAGS as it was; a tab in the tag is refused.
#[test]
fn a_failed_ok_keeps_aflags() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("setvar", json!({ "name": "AFLAGS", "value": 16 })).unwrap();
    attdefdlg::open(&mut app);
    app.attdef.tag = "A\tB".into();
    assert!(!attdefdlg::confirm(&mut app));
    // Align below with no definition to align below: the command fails.
    app.attdef.tag = "A".into();
    app.attdef.align_below = true;
    app.attdef.invisible = true;
    assert!(!attdefdlg::confirm(&mut app));
    assert!(app.attdef.error.is_some());
    assert_eq!(app.session.doc().unwrap().header.i64("AFLAGS", 0), 16, "nothing made, AFLAGS kept");
    assert!(attdefs(&app).is_empty());
}

/// OK without touching Height sends TEXTSIZE as it is, not rounded for the field.
#[test]
fn ok_keeps_the_full_default_height() {
    for size in [0.09375, 0.00004] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("setvar", json!({ "name": "TEXTSIZE", "value": size })).unwrap();
        attdefdlg::open(&mut app);
        app.attdef.tag = "A".into();
        app.attdef.on_screen = false;
        assert!(attdefdlg::confirm(&mut app), "{size}: {:?}", app.attdef.error);
        assert_eq!(attdefs(&app)[0].text.height, size);
    }
}

/// X and Y are typed in the current UCS, as at -ATTDEF's point prompt, like the rotation.
#[test]
fn the_dialogs_point_is_in_the_current_ucs() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("ucs", json!({ "option": "origin", "origin": [100, 50] })).unwrap();
    app.run("ucs", json!({ "option": "z", "angle": 90 })).unwrap();
    attdefdlg::open(&mut app);
    let st = &mut app.attdef;
    (st.tag, st.on_screen, st.x, st.y) = ("A".into(), false, "10".into(), "0".into());
    assert!(attdefdlg::confirm(&mut app), "{:?}", app.attdef.error);
    let a = &attdefs(&app)[0];
    let at = a.text.insert;
    assert!((at.x - 100.0).abs() < 1e-9 && (at.y - 60.0).abs() < 1e-9, "{at:?}: along the UCS X axis from its origin");
    assert!((a.text.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "turned with the UCS");
}

/// The dialog belongs to the drawing it was opened on: another drawing's tab closes it, so OK
/// can't add the definition there.
#[test]
fn the_dialog_closes_in_another_drawing() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "attdef");
    assert_eq!(app.ui.dialog.as_deref(), Some("attdef"));
    app.session.new_drawing(false);
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.logic(&ctx);
    painted(&mut app, &ctx);
    assert!(app.ui.dialog.is_none(), "closed");
}
