//! The Properties palette's text, mtext, dimension and viewport rows come from `properties.describe`: a
//! dimension's text height is an override of that dimension, several objects of one type edit
//! together, styles are picked from the drawing's, and a fixed-height text style shows the
//! height it fixes instead of a field that would change nothing.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Dimension, EntityKind, MText};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

/// The palettes with `setup` run on a new drawing, then everything in model space selected
/// unless `setup` left a selection of its own.
fn palettes(setup: impl FnOnce(&mut CadApp)) -> Harness<'static, CadApp> {
    harness(setup, false)
}

/// `palettes`, drawn with the GPU renderer and the dark theme when `render`, for pictures.
fn harness(setup: impl FnOnce(&mut CadApp), render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    setup(&mut app);
    if app.session.selection().is_empty() {
        let all: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        app.run("select", json!({ "handles": all })).unwrap();
    }
    let builder = Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en");
        })
        .with_size(vec2(400.0, 3000.0));
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        move |ui, app: &mut CadApp| {
            if render {
                cadcraft_ui_egui::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            }
            app.logic(&ui.ctx().clone());
            cadcraft_ui_egui::palettes::right_palettes(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown).predicate(|node| !node.is_hidden()))
}

fn type_into(h: &mut Harness<'static, CadApp>, shown: &str, text: &str) {
    field(h, shown).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(h, shown).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn dims(app: &CadApp) -> Vec<Dimension> {
    app.session.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.clone()) } else { None }).collect()
}

fn mtext(app: &CadApp) -> MText {
    app.session.doc().unwrap().model.iter().find_map(|e| if let EntityKind::MText(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

fn heights(app: &CadApp) -> Vec<f64> {
    app.session.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.height) } else { None }).collect()
}

#[test]
fn a_dimension_text_height_is_an_override_of_that_dimension() {
    let mut h = palettes(|app| {
        // A text height no other row has, so its field is easy to find.
        app.run("dimstyle", json!({ "name": "Standard", "DIMTXT": 0.123 })).unwrap();
        app.run("dimlinear", json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    });
    type_into(&mut h, "0.1230", "0.25");
    let d = &dims(h.state())[0];
    assert_eq!(d.overrides.get("textHeight"), Some(&json!(0.25)));
    field(&h, "0.2500");
    // The style keeps its own height.
    let st = h.state_mut().run("dimstyle.list", json!({ "name": "Standard" })).unwrap();
    assert_eq!(st["variables"]["DIMTXT"], 0.123);
}

#[test]
fn several_texts_edit_together() {
    let mut h = palettes(|app| {
        app.run("text", json!({ "at": [0, 0], "text": "Note", "height": 1 })).unwrap();
        app.run("text", json!({ "at": [0, 0], "text": "Note", "height": 2 })).unwrap();
    });
    type_into(&mut h, "*VARIES*", "3");
    assert_eq!(heights(h.state()), [3.0, 3.0]);
}

#[test]
fn a_rotation_is_typed_as_the_drawing_measures_directions() {
    let rotation = |app: &CadApp| {
        app.session
            .doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.rotation.to_degrees()) } else { None })
            .unwrap()
    };
    let mut h = palettes(|app| {
        // Directions measured from north: a text along +X shows 270.
        app.run("setvar", json!({ "name": "ANGBASE", "value": 90 })).unwrap();
        app.run("text", json!({ "at": [0, 0], "text": "Note", "height": 1 })).unwrap();
    });
    // A bearing is an angle like a number, measured from ANGBASE as AutoCAD does (#2590): north
    // 45° east is 45° on from north, 135° from +X.
    type_into(&mut h, "270", "N45dE");
    assert!((rotation(h.state()) - 135.0).abs() < 1e-9, "{}", rotation(h.state()));
    // `<<` measures from +X counterclockwise, whatever ANGBASE says.
    type_into(&mut h, "45", "<<10");
    assert!((rotation(h.state()) - 10.0).abs() < 1e-9, "{}", rotation(h.state()));
}

#[test]
fn an_mtext_style_is_picked_from_the_drawing_styles() {
    let mut h = palettes(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
        app.run("mtext", json!({ "at": [0, 0], "text": "One", "height": 2.5 })).unwrap();
    });
    h.get(by().role(Role::ComboBox).label("Annotative").value("No"));
    h.get(by().role(Role::ComboBox).label("Style").value("Standard")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Notes").click();
    h.run_steps(3);
    assert_eq!(mtext(h.state()).style, "Notes");
    // Justify is a choice too.
    h.get(by().role(Role::ComboBox).label("Justification").value("Top left")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Middle center").click();
    h.run_steps(3);
    assert_eq!(mtext(h.state()).attach, 5);
}

/// #2873: a multileader's text style is a row too, beside its contents and height.
#[test]
fn a_multileader_text_style_is_picked_from_the_drawing_styles() {
    let mut h = palettes(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
        app.run("mleader", json!({ "points": [[0, 0], [20, 20]], "text": "One" })).unwrap();
    });
    h.get(by().role(Role::ComboBox).label("Text style").value("Standard")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Notes").click();
    h.run_steps(3);
    let d = h.state().session.doc().unwrap();
    let style = d.model.iter().find_map(|e| if let EntityKind::MLeader(m) = &e.kind { m.text.as_ref().map(|t| t.style.as_str()) } else { None });
    assert_eq!(style, Some("Notes"));
}

/// #3276: the multileader style of the selected multileaders is a row, for several of them too.
#[test]
fn a_multileader_style_is_picked_for_every_selected_multileader() {
    let mut h = palettes(|app| {
        app.run("mleader", json!({ "points": [[0, 0], [20, 20]], "text": "One" })).unwrap();
        app.run("mleaderstyle", json!({ "name": "Sheet", "textHeight": 5, "current": true })).unwrap();
        app.run("mleader", json!({ "points": [[0, 40], [20, 60]], "text": "Two" })).unwrap();
    });
    h.get(by().role(Role::ComboBox).label("Multileader style").value("*VARIES*")).click();
    h.run_steps(3);
    h.get_by_label("Sheet").click();
    h.run_steps(3);
    h.get(by().role(Role::ComboBox).label("Multileader style").value("Sheet"));
    let d = h.state().session.doc().unwrap();
    let made: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m) } else { None }).collect();
    assert_eq!(made.len(), 2);
    assert!(made.iter().all(|m| m.style == "Sheet" && m.text.as_ref().is_some_and(|t| t.height == 5.0)));
}

#[test]
fn mtext_columns_are_exposed_as_read_only_text() {
    let h = palettes(|app| {
        app.run("mtext", json!({ "at": [0, 0], "text": "One", "width": 40, "columns": { "height": 20, "count": 3 } })).unwrap();
    });
    h.get(by().role(Role::Label).value("Columns: Static (3)"));
}

#[test]
fn a_fixed_height_text_style_shows_the_height_it_fixes() {
    let h = palettes(|app| {
        app.run("style", json!({ "name": "Fixed", "height": 0.5, "current": false })).unwrap();
        app.run("dimstyle", json!({ "name": "FixedDims", "textStyle": "Fixed", "DIMTXT": 0.123 })).unwrap();
        app.run("dimlinear", json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    });
    // No field to type a height into: neither the style's fixed height nor DIMTXT.
    assert!(h.query(by().role(egui::accesskit::Role::TextInput).value("0.5000").predicate(|node| !node.is_hidden())).is_none());
    assert!(h.query(by().role(egui::accesskit::Role::TextInput).value("0.1230").predicate(|node| !node.is_hidden())).is_none());
}

#[test]
fn a_value_the_engine_refuses_is_reported() {
    let mut h = palettes(|app| {
        app.run("mtext", json!({ "at": [0, 0], "text": "One", "height": 2.5, "lineSpacing": 1.25 })).unwrap();
    });
    let before = h.state().session.log.len();
    // MTEXT line spacing factors run from 0.25 to 4.
    type_into(&mut h, "1.2500", "9");
    assert_eq!(mtext(h.state()).line_spacing, 1.25);
    let log: Vec<&String> = h.state().session.log[before..].iter().collect();
    assert!(log.iter().any(|l| l.contains("Line space factor")), "{log:?}");
}

#[test]
fn mixed_layers_change_only_when_a_choice_is_committed() {
    let mut h = palettes(|app| {
        for (i, name) in ["Walls", "Doors"].into_iter().enumerate() {
            app.run("layer.new", json!({"name":name})).unwrap();
            app.run("layer.current", json!({"name":name})).unwrap();
            app.run("line", json!({"points":[[0,i],[5,i]]})).unwrap();
        }
    });
    let layers = |app: &CadApp| app.session.doc().unwrap().model.iter().map(|e| e.common.layer.clone()).collect::<Vec<_>>();
    let original = layers(h.state());
    assert_eq!(original, ["Walls", "Doors"]);
    h.get(by().role(Role::ComboBox).label("Layer").value("*VARIES*")).click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(layers(h.state()), original);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(layers(h.state()), original);
    h.get(by().role(Role::ComboBox).label("Layer").value("*VARIES*")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Doors").click();
    h.run_steps(4);
    assert_eq!(layers(h.state()), ["Doors", "Doors"]);
    h.get(by().role(Role::ComboBox).label("Layer").value("Doors"));
}

#[test]
fn other_objects_keep_their_own_rows() {
    let h = palettes(|app| {
        app.run("line", json!({ "points": [[0, 0], [10, 5]] })).unwrap();
    });
    // End X of the line (its length is 11.1803).
    field(&h, "10.0000");
}

/// A viewport on Layout1 at 1:50, selected.
fn viewport(app: &mut CadApp) {
    app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
    let vp = app.run("mview", json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    app.run("viewport.set", json!({ "handle": vp, "scale": "1:50" })).unwrap();
    app.run("select", json!({ "handles": [vp] })).unwrap();
}

fn viewport_scale(app: &CadApp) -> f64 {
    let d = app.session.doc().unwrap();
    let h = app.session.selection()[0];
    match &d.entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.scale(),
        other => panic!("not a viewport: {}", other.type_name()),
    }
}

#[test]
fn a_viewport_scale_is_typed_as_a_ratio() {
    let mut h = palettes(viewport);
    type_into(&mut h, "1:50", "1:20");
    assert!((viewport_scale(h.state()) - 0.05).abs() < 1e-12, "{}", viewport_scale(h.state()));
    // The row follows, and a plain number is paper units per model unit.
    type_into(&mut h, "1:20", "2");
    assert!((viewport_scale(h.state()) - 2.0).abs() < 1e-12, "{}", viewport_scale(h.state()));
    field(&h, "2:1");
}

#[test]
fn a_viewport_scale_follows_a_zoom_inside_the_viewport() {
    let mut h = palettes(viewport);
    field(&h, "1:50");
    // Into the viewport, a wheel step in, and back out: no command that edits the drawing ran,
    // so its revision is the one the row was read at.
    let vp = h.state().session.selection()[0].hex();
    h.state_mut().run("mspace", json!({ "handle": vp })).unwrap();
    let about = h.state().session.state().unwrap().active_viewport().unwrap().1.view_center;
    h.state_mut().session.zoom_about(2.0, about).unwrap();
    h.state_mut().run("pspace", json!({})).unwrap();
    h.state_mut().run("select", json!({ "handles": [vp] })).unwrap();
    h.run_steps(3);
    field(&h, "1:25");
}

#[test]
fn text_that_is_no_scale_is_reported_and_changes_nothing() {
    let mut h = palettes(viewport);
    // An edit undone waits for Redo, which a command would clear.
    let vp = h.state().session.selection()[0].hex();
    type_into(&mut h, "1:50", "1:20");
    h.state_mut().session.undo().unwrap();
    h.state_mut().run("select", json!({ "handles": [vp] })).unwrap();
    h.run_steps(3);
    let before = h.state().session.log.len();
    type_into(&mut h, "1:50", "1:0");
    let log: Vec<&String> = h.state().session.log[before..].iter().collect();
    assert!(log.iter().any(|l| l.contains("1:0")), "{log:?}");
    field(&h, "1:50");
    assert!(h.state_mut().session.redo().unwrap().is_some());
}

#[test]
fn an_angular_dimension_edits_the_angular_precision() {
    let mut h = palettes(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMAUNIT": 3 })).unwrap();
        app.run("dimangular", json!({ "vertex": [0, 0], "p1": [10, 0], "p2": [0, 10], "at": [5, 5] })).unwrap();
    });
    // Radians: the row shows DIMADEC, and the choice changes the precision the text is drawn with.
    h.get(by().role(Role::ComboBox).label("Angle precision").value("0r")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "0.00r").click();
    h.run_steps(3);
    let d = &dims(h.state())[0];
    assert_eq!(d.overrides.get("angularDecimals"), Some(&json!(2)));
    assert_eq!(d.overrides.get("decimals"), None, "the linear precision is left alone");
}

#[test]
fn a_precision_sample_is_taken_by_position_not_by_its_text() {
    let mut h = palettes(|app| {
        // Deg/Min/Sec draws whole seconds, so precisions 3 to 8 share one sample.
        app.run("dimstyle", json!({ "name": "Standard", "DIMAUNIT": 1 })).unwrap();
        app.run("dimangular", json!({ "vertex": [0, 0], "p1": [10, 0], "p2": [0, 10], "at": [5, 5] })).unwrap();
    });
    h.get(by().role(Role::ComboBox).label("Angle precision").value("0°")).click();
    h.run_steps(3);
    let samples: Vec<_> = h.get_all(by().role(Role::ListBoxOption).label("0°0'0\"")).collect();
    assert_eq!(samples.len(), 6, "precisions 3 to 8 share one sample");
    // The second of them is precision 4; matching the label's text would give 3.
    samples[1].click();
    h.run_steps(3);
    assert_eq!(dims(h.state())[0].overrides.get("angularDecimals"), Some(&json!(4)));
}

/// With `CADCRAFT_PROPERTIES_SHOTS=<directory>`, pictures of the palette for a dimension with a
/// text height override, an MTEXT, two TEXTs of different heights and a layout viewport, unlocked
/// and locked, to look at the rows.
#[test]
fn pictures_of_the_rows() {
    let Some(directory) = std::env::var_os("CADCRAFT_PROPERTIES_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let shots: [(&str, fn(&mut CadApp)); 5] = [
        ("properties-viewport.png", viewport),
        ("properties-viewport-locked.png", |app| {
            viewport(app);
            app.run("properties.set", json!({ "locked": true })).unwrap();
        }),
        ("properties-dimension.png", |app| {
            app.run("dimlinear", json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
            let h = app.session.doc().unwrap().model.last().unwrap().handle.hex();
            app.run("properties.set", json!({ "handles": [h], "textHeight": 0.25 })).unwrap();
        }),
        ("properties-mtext.png", |app| {
            app.run("mtext", json!({ "at": [0, 0], "text": "One\\PTwo", "height": 2.5, "width": 40 })).unwrap();
        }),
        ("properties-texts.png", |app| {
            app.run("text", json!({ "at": [0, 0], "text": "Note", "height": 1 })).unwrap();
            app.run("text", json!({ "at": [0, 0], "text": "Note", "height": 2, "justify": "MC" })).unwrap();
        }),
    ];
    for (name, setup) in shots {
        let mut h = harness(setup, true);
        h.run_steps(2);
        h.render().unwrap().save(directory.join(name)).unwrap();
    }
}

#[test]
fn text_typed_in_one_drawing_never_reaches_another() {
    let texts = |app: &CadApp| -> Vec<(String, String)> {
        app.session
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some((e.handle.hex(), t.value.clone())) } else { None })
            .collect()
    };
    let mut h = palettes(|app| {
        app.run("text", json!({ "at": [0, 0], "text": "First", "height": 1 })).unwrap();
    });
    let first = h.state().session.active;
    let handle = texts(h.state())[0].0.clone();
    // Typed into the Contents field, not confirmed yet.
    field(&h, "First").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "First").type_text("Typed");
    h.run_steps(2);
    // Meanwhile a script or an agent opens another drawing and selects a text there with the
    // same handle (handles repeat across drawings).
    h.state_mut().run("new", json!({})).unwrap();
    h.state_mut().run("text", json!({ "at": [0, 0], "text": "Second", "height": 1 })).unwrap();
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    // Enter, as the field had focus: the second drawing keeps its text.
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle.clone(), "Second".to_string())]);
    h.state_mut().run("document.switch", json!({ "index": first })).unwrap();
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle, "First".to_string())]);
}
