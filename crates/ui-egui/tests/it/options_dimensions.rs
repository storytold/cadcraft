//! The Options dialog's Dimensions tab and its JSON keys: `dimStyle` sets the open drawing's
//! current dimension style and is kept for new drawings, `dimDefaults` only for new drawings; a
//! refused value changes nothing; the profile keeps them across a restart.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::{Value, json};

/// An app with the startup drawing and no file dialogs.
fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

/// Every text shape painted in a frame, one per line, to check what a tab shows.
fn painted_text(shapes: &[egui::epaint::ClippedShape]) -> String {
    /// Append the text of `shape` and of the shapes it groups.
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
    let mut text = String::new();
    shapes.iter().for_each(|s| collect(&s.shape, &mut text));
    text
}

/// Run two frames of the app and return the text they painted.
fn render(app: &mut CadApp, ctx: &egui::Context) -> String {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    let mut text = String::new();
    for _ in 0..2 {
        app.logic(ctx);
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        text = painted_text(&output.shapes);
        output.textures_delta.clear();
    }
    text
}

/// The current dimension style's variable `var` in the open drawing.
fn current(a: &mut CadApp, var: &str) -> Value {
    let name = cadcraft_ui_egui::options::current_dim_style_name(a).unwrap_or_default();
    let r = a.session.execute("dimstyle.list", &json!({ "name": name })).unwrap();
    r["variables"][var].clone()
}

/// `dimStyle` changes the open drawing's current style, and the JSON form reports it back.
#[test]
fn dim_style_sets_the_current_style_and_is_reported() {
    let mut a = app();
    let before = current(&mut a, "DIMDEC");
    let r = a.run("options", json!({ "dimStyle": { "DIMDEC": 2, "dimdsep": ",", "DIMZIN": 12 } })).unwrap();
    assert_eq!(current(&mut a, "DIMDEC"), json!(2));
    assert_eq!(current(&mut a, "DIMDSEP"), json!(","));
    assert_eq!(current(&mut a, "DIMZIN"), json!(12));
    assert_ne!(before, json!(2), "the test changes something");
    // Reported as the current style's values, and kept as the defaults for new drawings.
    assert_eq!(r["dimStyle"]["DIMDEC"], json!(2));
    assert_eq!(r["dimStyle"]["DIMDSEP"], json!(","));
    assert_eq!(r["dimDefaults"], json!({ "DIMDEC": 2, "DIMDSEP": ",", "DIMZIN": 12 }));
}

/// Defaults reach drawings made later, never drawings already open.
#[test]
fn new_drawings_take_the_defaults_and_other_drawings_keep_their_style() {
    let mut a = app();
    a.run("options", json!({ "dimStyle": { "DIMDEC": 1, "DIMDSEP": "," } })).unwrap();
    let first = a.session.active;
    a.run("new", json!({})).unwrap();
    assert_ne!(a.session.active, first);
    assert_eq!(current(&mut a, "DIMDEC"), json!(1));
    assert_eq!(current(&mut a, "DIMDSEP"), json!(","));
    // Changing the current drawing's style later leaves the first one as it was.
    a.run("options", json!({ "dimStyle": { "DIMDEC": 5 } })).unwrap();
    a.run("document.switch", json!({ "index": first })).unwrap();
    assert_eq!(current(&mut a, "DIMDEC"), json!(1));
    // `dimDefaults` is for new drawings only.
    a.run("options", json!({ "dimDefaults": { "DIMDEC": 3 } })).unwrap();
    assert_eq!(current(&mut a, "DIMDEC"), json!(1), "the open drawing keeps its style");
    a.run("new", json!({})).unwrap();
    assert_eq!(current(&mut a, "DIMDEC"), json!(3));
    // Forgotten, new drawings are as built in again.
    a.run("options", json!({ "dimDefaults": {} })).unwrap();
    a.run("new", json!({})).unwrap();
    assert_ne!(current(&mut a, "DIMDEC"), json!(3));
}

/// `dimDefaults` leaves even a fresh, untouched drawing as it is: only the profile read at
/// start-up gives it the defaults.
#[test]
fn dim_defaults_leave_the_untouched_first_drawing_alone() {
    let mut a = app();
    let before = current(&mut a, "DIMDEC");
    a.run("options", json!({ "dimDefaults": { "DIMDEC": 7 } })).unwrap();
    assert_eq!(current(&mut a, "DIMDEC"), before);
    let mut fresh = app();
    fresh.session.restore_dim_defaults(serde_json::from_value(json!({ "DIMDEC": 7 })).unwrap());
    assert_eq!(current(&mut fresh, "DIMDEC"), json!(7), "start-up: the profile's defaults reach the first drawing");
}

/// A value the dimension style refuses, or a name it doesn't have, is an error and leaves both the
/// style and the defaults as they were.
#[test]
fn refused_values_and_unknown_names_change_nothing() {
    let mut a = app();
    let before = a.run("options", json!({})).unwrap();
    for bad in [
        json!({ "dimStyle": { "DIMDEC": -1 } }),
        json!({ "dimStyle": { "DIMFOO": 1 } }),
        json!({ "dimStyle": { "DIMTXT": 0 } }),
        json!({ "dimStyle": 5 }),
        json!({ "dimDefaults": { "DIMBLK": "x" } }),
        json!({ "dimStyle": { "DIMDEC": 2 }, "PICKBOX": "nonsense" }),
    ] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
    }
    let after = a.run("options", json!({})).unwrap();
    assert_eq!(before["dimStyle"], after["dimStyle"]);
    assert_eq!(after["dimDefaults"], json!({}));
}

/// A `dimStyle` the open drawing refuses leaves the `dimDefaults` sent with it unapplied too: the
/// call is an error and new drawings keep the defaults they had.
#[test]
fn a_refused_dim_style_keeps_the_defaults_sent_with_it_out() {
    let mut a = app();
    a.run("options", json!({ "dimDefaults": { "DIMDEC": 1 } })).unwrap();
    // A drawing read from a file whose current style is missing and has a name a new style
    // can't take: the dimension style command refuses it.
    a.session.doc_mut().unwrap().header.set_str("DIMSTYLE", "a*b");
    let r = a.run("options", json!({ "dimDefaults": { "DIMDEC": 3 }, "dimStyle": { "DIMDEC": 2 } }));
    assert!(r.is_err(), "{r:?}");
    let after = a.run("options", json!({})).unwrap();
    assert_eq!(after["dimDefaults"], json!({ "DIMDEC": 1 }), "the defaults stay as they were");
}

/// The defaults survive a restart through the profile, the startup drawing included, and Reset to
/// Defaults drops them.
#[test]
fn the_profile_keeps_the_defaults_and_reset_forgets_them() {
    let mut a = app();
    a.run("options", json!({ "dimStyle": { "DIMDEC": 2, "DIMDSEP": "," } })).unwrap();
    let saved = a.profile_json();
    let mut b = app();
    b.load_profile(&saved);
    assert_eq!(b.session.dim_defaults.get("DIMDEC"), Some(&json!(2)));
    // The startup drawing is made before the profile is read: it takes the defaults too.
    assert_eq!(current(&mut b, "DIMDEC"), json!(2));
    b.run("new", json!({})).unwrap();
    assert_eq!(current(&mut b, "DIMDSEP"), json!(","));
    // A hand-edited profile with a bad entry still restores the rest.
    let mut c = app();
    c.load_profile(r#"{"version":1,"dimDefaults":{"DIMDEC":"junk"},"systemCursor":true}"#);
    assert!(c.session.dim_defaults.is_empty());
    b.run("options", json!({ "reset": true })).unwrap();
    assert!(b.session.dim_defaults.is_empty());
}

/// Both new tabs draw their rows without a drawing error.
#[test]
fn the_dimensions_and_all_settings_tabs_render() {
    let mut a = app();
    a.ui.dialog = Some("options:dimensions".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let text = render(&mut a, &ctx);
    for want in
        ["Dimensions", "Current dimension style", "Linear units", "Decimal separator", "Precision (decimal places)", "Suppress trailing zeros"]
    {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(a.ui.dialog.as_deref(), Some("options:dimensions"));
    a.ui.dialog = Some("options:advanced".into());
    let text = render(&mut a, &ctx);
    for want in ["All settings", "AI Agents", "APERTURE", "AUTOSNAP", "Filter", "Edit as JSON", "Close"] {
        assert!(text.contains(want), "{want}: {text}");
    }
}

/// The interface state is listed with the settings, and `set_ui_state` refuses a value of the wrong
/// kind without changing anything.
#[test]
fn the_all_settings_tab_lists_the_interface_state_and_set_ui_state_checks_it() {
    let mut a = app();
    // Filtered to the toolbar, the tab shows the interface state's row.
    a.ui.dialog = Some("options:advanced".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "toolbar".to_string()));
    let text = render(&mut a, &ctx);
    for want in ["Interface state", "showToolbar"] {
        assert!(text.contains(want), "{want}: {text}");
    }
    // The same call changes it, and a bad value or an invalid layout changes nothing.
    assert!(a.ui.show_toolbar);
    let patch = json!({ "showToolbar": false });
    a.set_ui_state(patch.as_object().unwrap()).unwrap();
    assert!(!a.ui.show_toolbar);
    let bad = json!({ "showToolbar": "maybe" });
    assert!(a.set_ui_state(bad.as_object().unwrap()).is_err());
    assert!(!a.ui.show_toolbar, "a refused value leaves the state as it was");
}

/// Where the text `label` is painted (its galley's top left), if anywhere.
fn text_pos(shapes: &[egui::epaint::ClippedShape], want: &dyn Fn(&str) -> bool) -> Vec<egui::Pos2> {
    /// Append where `shape`, or a shape it groups, paints text that `want` accepts.
    fn collect(shape: &egui::Shape, want: &dyn Fn(&str) -> bool, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Text(s) if want(s.galley.text()) => out.push(s.pos),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, want, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| collect(&s.shape, want, &mut out));
    out
}

/// Dragging a number over several frames sends nothing until release, then one `dimstyle` run: one
/// undo step.
#[test]
fn dragging_a_dimension_value_is_one_undo_step() {
    let mut a = app();
    a.ui.dialog = Some("options:dimensions".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |a: &mut CadApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        a.logic(&ctx);
        let mut output = ctx.run_ui(input, |ui| a.ui(ui));
        output.textures_delta.clear();
        output.shapes
    };
    frame(&mut a, Vec::new());
    let shapes = frame(&mut a, Vec::new());
    // The precision field: the number painted on the label's row, right of it.
    let label = text_pos(&shapes, &|t| t == "Precision (decimal places)");
    let label = *label.first().expect("the precision row");
    let before = current(&mut a, "DIMDEC");
    let digits = before.to_string();
    let field = text_pos(&shapes, &|t| t == digits).into_iter().find(|p| (p.y - label.y).abs() < 6.0 && p.x > label.x).expect("the precision field");
    let start = field + egui::vec2(3.0, 6.0);
    let undo_before = a.session.state().unwrap().undo.len();
    let press = |pressed, pos| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut a, vec![egui::Event::PointerMoved(start)]);
    frame(&mut a, vec![press(true, start)]);
    // A drag over several frames, each of which changes the shown value.
    for step in 1..=6 {
        frame(&mut a, vec![egui::Event::PointerMoved(start - egui::vec2(step as f32 * 2.0, 0.0))]);
    }
    assert_eq!(a.session.state().unwrap().undo.len(), undo_before, "nothing is sent while the field is dragged");
    let end = start - egui::vec2(12.0, 0.0);
    frame(&mut a, vec![press(false, end)]);
    frame(&mut a, Vec::new());
    let after = current(&mut a, "DIMDEC");
    assert_ne!(after, before, "the drag changed the precision");
    assert_eq!(a.session.state().unwrap().undo.len(), undo_before + 1, "one drag, one undo step");
}

/// Opening Dimensions preserves valid imported values outside the editor's drag ranges.
#[test]
fn opening_dimensions_does_not_change_existing_style_values() {
    for factor in [-2.0, 0.0, 1.0e-9] {
        let mut a = app();
        a.run("options", json!({ "dimStyle": { "DIMLFAC": factor, "DIMTXT": 1.0e-9 } })).unwrap();
        let before = a.run("options", json!({})).unwrap();
        let undo = a.session.state().unwrap().undo.len();
        a.ui.dialog = Some("options:dimensions".into());
        let ctx = egui::Context::default();
        cadcraft_ui_egui::framework::install_headless(&ctx);
        render(&mut a, &ctx);
        let after = a.run("options", json!({})).unwrap();
        assert_eq!(after["dimStyle"], before["dimStyle"], "factor {factor}");
        assert_eq!(after["dimDefaults"], before["dimDefaults"]);
        assert_eq!(a.session.state().unwrap().undo.len(), undo);
    }
}

/// Apply preserves either failure in a mixed edit, and clears an old failure on success.
#[test]
fn all_settings_apply_keeps_errors_from_either_kind_of_edit() {
    for (patch, expected_error) in [
        (json!({ "showToolbar": "maybe", "PICKBOX": 8 }), Some("maybe")),
        (json!({ "showToolbar": false, "PICKBOX": "bad" }), Some("PICKBOX")),
        (json!({ "showToolbar": false, "PICKBOX": 9 }), None),
    ] {
        let mut a = app();
        let report = a.run("options", json!({})).unwrap();
        let before = report["PICKBOX"].clone();
        let submitted = if expected_error == Some("maybe") {
            let mut full = report.as_object().unwrap().clone();
            full.extend(patch.as_object().unwrap().clone());
            Value::Object(full)
        } else {
            patch
        };
        a.ui.animations = cadcraft_ui_egui::animation::AnimationPref::Off;
        a.ui.dialog = Some("options:advanced".into());
        let ctx = egui::Context::default();
        cadcraft_ui_egui::framework::install_headless(&ctx);
        let error_id = egui::Id::unique("cc_options_advanced_error");
        // Hide the long row list to expose the JSON editor and its Apply button.
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "no_matching_setting".to_string());
            d.insert_temp(egui::Id::unique("cc_options_advanced_json_open"), true);
            d.insert_temp(egui::Id::unique("cc_options_advanced_json"), submitted.to_string());
            if expected_error.is_none() {
                d.insert_temp(error_id, "Previous refused edit".to_string());
            }
        });
        // Optional visual inspection of the actual refused Apply state, as with docking tests.
        let directory = std::env::var("CRAFT_UI_OPTIONS_DIR").ok();
        let mut renderer = directory.as_ref().map(|_| egui_kittest::LazyRenderer::default());
        let mut frame = |a: &mut CadApp, events| {
            use egui_kittest::TestRenderer;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                events,
                ..Default::default()
            };
            a.logic(&ctx);
            let mut output = ctx.run_ui(input, |ui| a.ui(ui));
            if let (Some(renderer), Some(directory)) = (&mut renderer, &directory) {
                renderer.handle_delta(&mut output.textures_delta);
                if ctx.data(|d| d.get_temp::<String>(error_id)).is_some() {
                    std::fs::create_dir_all(directory).unwrap();
                    let name = expected_error.unwrap_or("success");
                    renderer.render(&ctx, &output).unwrap().save(format!("{directory}/options-{name}.png")).unwrap();
                }
            }
            output.textures_delta.clear();
            output.shapes
        };
        frame(&mut a, Vec::new());
        let shapes = frame(&mut a, Vec::new());
        let pos = *text_pos(&shapes, &|s| s == "Apply").first().expect("JSON Apply button") + egui::vec2(3.0, 6.0);
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut a, vec![egui::Event::PointerMoved(pos)]);
        frame(&mut a, vec![click(true)]);
        frame(&mut a, vec![click(false)]);
        let error = ctx.data(|d| d.get_temp::<String>(error_id));
        let text = ctx.data(|d| d.get_temp::<String>(egui::Id::unique("cc_options_advanced_json"))).expect("the submitted JSON stays editable");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), submitted);
        match expected_error {
            Some(want) => assert!(error.as_deref().is_some_and(|e| e.contains(want)), "refused edit stays visible: {error:?}"),
            None => assert!(error.is_none(), "a successful edit clears the previous error"),
        }
        assert_eq!(a.ui.show_toolbar, expected_error == Some("maybe"));
        let pickbox = a.run("options", json!({})).unwrap()["PICKBOX"].clone();
        let expected = match expected_error {
            Some("maybe") => Some(8.0),
            Some(_) => before.as_f64(),
            None => Some(9.0),
        };
        assert_eq!(pickbox.as_f64(), expected);
        frame(&mut a, Vec::new());
        frame(&mut a, Vec::new());
        let shapes = frame(&mut a, Vec::new());
        assert!(painted_text(&shapes).contains("AI Agents"), "the last tab still fits after filtering");
        if let Some(error) = error {
            assert!(painted_text(&shapes).contains(&error), "the error is painted in the tab");
        }
    }
}

/// A retained full JSON draft compares against the snapshot the user edited, even if a
/// command changes the current style; switching drawing discards that draft entirely.
#[test]
fn a_json_draft_does_not_copy_stale_dimension_values() {
    for switch_drawing in [false, true] {
        let mut a = app();
        a.ui.animations = cadcraft_ui_egui::animation::AnimationPref::Off;
        a.ui.dialog = Some("options:advanced".into());
        let ctx = egui::Context::default();
        cadcraft_ui_egui::framework::install_headless(&ctx);
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "no_matching_setting".to_string());
            d.insert_temp(egui::Id::unique("cc_options_advanced_json_open"), true);
        });
        render(&mut a, &ctx);
        let mut draft = a.run("options", json!({})).unwrap();
        draft["PICKBOX"] = json!(11);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_advanced_json"), draft.to_string()));
        if switch_drawing {
            a.session.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other.dxf", None);
        }
        // Change only the drawing's style, not the defaults or the retained JSON draft.
        let name = cadcraft_ui_egui::options::current_dim_style_name(&a).unwrap();
        a.session.execute("dimstyle", &json!({ "name": name, "DIMTXT": 17.0 })).unwrap();
        let defaults = a.session.dim_defaults.clone();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let mut frame = |events| {
            let mut output = ctx.run_ui(input(events), |ui| a.ui(ui));
            output.textures_delta.clear();
            output.shapes
        };
        frame(Vec::new());
        let shapes = frame(Vec::new());
        let pos = *text_pos(&shapes, &|s| s == "Apply").first().unwrap() + egui::vec2(3.0, 6.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        assert_eq!(current(&mut a, "DIMTXT"), json!(17.0), "drawing switch: {switch_drawing}");
        assert_eq!(a.session.dim_defaults, defaults);
        if !switch_drawing {
            assert_eq!(a.run("options", json!({})).unwrap()["PICKBOX"], json!(11.0));
        }
    }
}

#[test]
fn a_pending_dimension_drag_does_not_edit_another_drawing() {
    let mut a = app();
    a.ui.dialog = Some("options:dimensions".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |a: &mut CadApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        a.logic(&ctx);
        let mut output = ctx.run_ui(input, |ui| a.ui(ui));
        output.textures_delta.clear();
        output.shapes
    };
    frame(&mut a, Vec::new());
    let shapes = frame(&mut a, Vec::new());
    // The precision field: the number painted on the label's row, right of it.
    let label = text_pos(&shapes, &|t| t == "Precision (decimal places)");
    let label = *label.first().expect("the precision row");
    let before = current(&mut a, "DIMDEC");
    let digits = before.to_string();
    let field = text_pos(&shapes, &|t| t == digits).into_iter().find(|p| (p.y - label.y).abs() < 6.0 && p.x > label.x).expect("the precision field");
    let start = field + egui::vec2(3.0, 6.0);
    let undo_before = a.session.state().unwrap().undo.len();
    let press = |pressed, pos| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut a, vec![egui::Event::PointerMoved(start)]);
    frame(&mut a, vec![press(true, start)]);
    // A drag over several frames, each of which changes the shown value.
    for step in 1..=6 {
        frame(&mut a, vec![egui::Event::PointerMoved(start - egui::vec2(step as f32 * 2.0, 0.0))]);
    }
    assert_eq!(a.session.state().unwrap().undo.len(), undo_before, "nothing is sent while the field is dragged");
    a.session.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other.dxf", None);
    a.session.execute("dimstyle", &json!({ "name": "Standard", "current": true, "DIMDEC": 7 })).unwrap();
    let before = current(&mut a, "DIMDEC");
    let defaults = a.session.dim_defaults.clone();
    let undo = a.session.state().unwrap().undo.len();
    let end = start - egui::vec2(12.0, 0.0);
    frame(&mut a, vec![press(false, end)]);
    frame(&mut a, Vec::new());
    assert_eq!(current(&mut a, "DIMDEC"), before);
    assert_eq!(a.session.dim_defaults, defaults);
    assert_eq!(a.session.state().unwrap().undo.len(), undo);
}

fn advanced_frame(a: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), events, ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| a.ui(ui));
    output.textures_delta.clear();
    output.shapes
}

fn advanced_click(a: &mut CadApp, ctx: &egui::Context, label: &str) {
    advanced_frame(a, ctx, Vec::new());
    let shapes = advanced_frame(a, ctx, Vec::new());
    let pos = *text_pos(&shapes, &|s| s == label).first().expect(label) + egui::vec2(3.0, 6.0);
    advanced_frame(a, ctx, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        advanced_frame(
            a,
            ctx,
            vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }],
        );
    }
}

#[test]
fn opening_json_after_a_style_command_does_not_save_defaults() {
    let mut a = app();
    a.ui.animations = cadcraft_ui_egui::animation::AnimationPref::Off;
    a.ui.dialog = Some("options:advanced".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "no_matching_setting".to_string()));
    render(&mut a, &ctx);
    let name = cadcraft_ui_egui::options::current_dim_style_name(&a).unwrap();
    a.session.execute("dimstyle", &json!({ "name": name, "DIMTXT": 17.0 })).unwrap();
    let defaults = a.session.dim_defaults.clone();
    advanced_click(&mut a, &ctx, "Edit as JSON");
    advanced_click(&mut a, &ctx, "Apply");
    assert_eq!(current(&mut a, "DIMTXT"), json!(17.0));
    assert_eq!(a.session.dim_defaults, defaults);
}

#[test]
fn successive_json_applies_can_revert_an_accepted_edit_and_correct_a_refused_one() {
    let mut a = app();
    a.ui.animations = cadcraft_ui_egui::animation::AnimationPref::Off;
    a.ui.dialog = Some("options:advanced".into());
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "no_matching_setting".to_string());
        d.insert_temp(egui::Id::unique("cc_options_advanced_json_open"), true);
    });
    render(&mut a, &ctx);
    let original = a.run("options", json!({})).unwrap()["PICKBOX"].clone();
    for value in [json!(11), original.clone(), json!("bad"), json!(9)] {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_advanced_json"), json!({ "PICKBOX": value }).to_string()));
        advanced_click(&mut a, &ctx, "Apply");
        let report = a.run("options", json!({})).unwrap();
        if value == json!("bad") {
            assert_eq!(report["PICKBOX"], original);
            assert!(ctx.data(|d| d.get_temp::<String>(egui::Id::unique("cc_options_advanced_error"))).is_some());
        } else {
            assert_eq!(report["PICKBOX"].as_f64(), value.as_f64());
        }
    }
}

#[test]
fn a_dimension_style_row_draft_keeps_its_original_values_and_drawing() {
    use egui_kittest::kittest::{Queryable, by};
    for switch_drawing in [false, true] {
        let mut a = app();
        a.ui.animations = cadcraft_ui_egui::animation::AnimationPref::Off;
        a.ui.dialog = Some("options:advanced".into());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(cadcraft_ui_egui::framework::install_headless)
            .with_size(egui::vec2(1600.0, 1000.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_advanced_filter"), "dimStyle".to_string()));
                    app.ui(ui);
                },
                a,
            );
        h.run_steps(3);
        let mut style = h.state_mut().run("options", json!({})).unwrap()["dimStyle"].clone();
        style["DIMTXT"] = json!(19.0);
        h.get(by().role(egui::accesskit::Role::TextInput).label("dimStyle")).focus();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.get(by().role(egui::accesskit::Role::TextInput).label("dimStyle")).type_text(&style.to_string());
        h.run_steps(2);
        let a = h.state_mut();
        if switch_drawing {
            a.session.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other.dxf", None);
        }
        let name = cadcraft_ui_egui::options::current_dim_style_name(a).unwrap();
        a.session.execute("dimstyle", &json!({ "name": name, "DIMDEC": 7 })).unwrap();
        let defaults = a.session.dim_defaults.clone();
        let before = current(a, "DIMTXT");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        let a = h.state_mut();
        assert_eq!(current(a, "DIMDEC"), json!(7));
        if switch_drawing {
            assert_eq!(current(a, "DIMTXT"), before);
            assert_eq!(a.session.dim_defaults, defaults);
        } else {
            assert_eq!(current(a, "DIMTXT"), json!(19.0));
            assert_eq!(a.session.dim_defaults.get("DIMDEC"), defaults.get("DIMDEC"));
        }
    }
}

/// Review of #2166: a `dimStyle` the drawing refuses (during REFEDIT, a dimension outside the
/// working set would change) is an error that leaves the settings sent with it unapplied.
#[test]
fn a_dim_style_refused_during_refedit_applies_nothing_else() {
    let mut a = app();
    let s = &mut a.session;
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    let line: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": line, "keep": "convert" })).unwrap();
    let insert = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("dimlinear", &json!({ "p1": [0, 20], "p2": [30, 20], "at": [15, 30] })).unwrap();
    // As one read from a file, with the block it was drawn with: a change of its style redraws it.
    let d = s.doc_mut().unwrap();
    let dim = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    d.modify_entity(dim, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    })
    .unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let before = a.run("options", json!({})).unwrap();
    assert!(a.run("options", json!({ "dimStyle": { "DIMTXT": 9 }, "historyLines": 7, "PICKBOX": 11 })).is_err());
    let after = a.run("options", json!({})).unwrap();
    for key in ["dimStyle", "historyLines", "PICKBOX"] {
        assert_eq!(before[key], after[key], "{key}");
    }
}

/// Review of #2166: when the engine refuses its part of the call, the `dimStyle` applied before it
/// is put back even where no undo step records it (UNDO Control None).
#[test]
fn a_refused_call_puts_the_dim_style_back_with_undo_control_none() {
    let mut a = app();
    a.session.execute("undo", &json!({ "mode": "control", "control": "none" })).unwrap();
    let before = current(&mut a, "DIMTXT");
    let r = a.run("options", json!({ "dimStyle": { "DIMTXT": 9 }, "PICKBOX": "bad" }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(current(&mut a, "DIMTXT"), before, "the refused call left the style changed");
}

/// Review of #2166: the put-back is not an undo: the refused style change is not on the redo
/// stack, and the redo steps the user had stay.
#[test]
fn a_refused_call_leaves_the_undo_and_redo_steps_as_they_were() {
    let mut a = app();
    a.session.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    a.session.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    a.session.undo().unwrap();
    let steps = |a: &CadApp| a.session.state().map(|st| (st.undo.len(), st.redo.len())).unwrap();
    let before = steps(&a);
    assert_eq!(before.1, 1, "the test needs a step to redo");
    let r = a.run("options", json!({ "dimStyle": { "DIMTXT": 9 }, "PICKBOX": "bad" }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(steps(&a), before);
    a.session.redo().unwrap();
    assert_eq!(a.session.doc().unwrap().model.len(), 2, "the user's redo step still brings the circle back");
}

/// Points the running command (or the waiting routine) is given.
fn point(a: &mut CadApp, x: f64, y: f64) {
    a.session.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(x, y))).unwrap();
}

/// How many objects model space has.
fn objects(a: &CadApp) -> usize {
    a.session.doc().unwrap().model.len()
}

/// A call the engine refuses after its `dimStyle` was applied.
fn refused(a: &mut CadApp) {
    let r = a.run("options", json!({ "dimStyle": { "DIMTXT": 9 }, "PICKBOX": "bad" }));
    assert!(r.is_err(), "{r:?}");
}

/// Review of #2166: a command waiting for input during a refused call does not record the refused
/// style as its undo step when it ends, and the redo steps stay.
#[test]
fn a_refused_call_does_not_become_the_step_of_a_waiting_command() {
    let mut a = app();
    let before = current(&mut a, "DIMTXT");
    a.session.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    a.session.undo().unwrap();
    a.session.start("line").unwrap();
    refused(&mut a);
    a.session.cancel();
    assert_eq!(a.session.undo().unwrap(), None, "the cancelled LINE recorded a step");
    a.session.redo().unwrap();
    assert_eq!(objects(&a), 1, "the user's redo step is gone");
    assert_eq!(current(&mut a, "DIMTXT"), before);
}

/// Review of #2166: a command that has drawn already keeps its whole undo step over a refused call.
#[test]
fn a_refused_call_keeps_the_undo_step_of_a_command_that_has_drawn() {
    let mut a = app();
    let before = current(&mut a, "DIMTXT");
    a.session.start("line").unwrap();
    point(&mut a, 0.0, 0.0);
    point(&mut a, 5.0, 0.0);
    refused(&mut a);
    point(&mut a, 5.0, 5.0);
    a.session.cancel();
    assert_eq!(objects(&a), 2);
    a.session.undo().unwrap();
    assert_eq!(objects(&a), 0, "one Undo takes the whole LINE back");
    assert_eq!(current(&mut a, "DIMTXT"), before);
}

/// Review of #2166: U inside a waiting LISP routine still takes back the routine's last command,
/// not the refused style change.
#[test]
fn a_refused_call_leaves_the_steps_of_a_waiting_routine() {
    let mut a = app();
    let code = r#"(progn (command "_.LINE" "0,0" "5,0" "") (getpoint) (command "_.U") (getpoint))"#;
    a.session.lisp_eval(code, false, false, Vec::new()).unwrap();
    assert_eq!(objects(&a), 1);
    refused(&mut a);
    point(&mut a, 1.0, 1.0);
    assert_eq!(objects(&a), 0, "U took the refused change back instead of LINE");
    a.session.cancel();
}
