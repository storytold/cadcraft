//! QuickCalc's menu and platform shortcut toggle only its panel, preserving drafting and calculator
//! state. Explicit opens remain idempotent and programmatic calculations do not open the palette.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, docking::Panel, menus};
use egui::{Key, Modifiers, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::{Value, json};

fn harness() -> Harness<'static, CadApp> {
    harness_from_prefs("{}", false)
}

fn harness_from_prefs(prefs: &str, render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.load_prefs(prefs);
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0));
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

#[test]
fn restarting_restores_calculator_data_and_ui_edits_are_saved_when_hidden() {
    let prefs = json!({"quickcalc": {
        "history": [["2+3", "5"]], "vars": [["width", 5]], "ans": 5
    }})
    .to_string();
    let screenshot = std::env::var_os("CADCRAFT_QUICKCALC_SHOT");
    let mut h = harness_from_prefs(&prefs, screenshot.is_some());
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::Button, "2+3").is_some());
    expression(&h).click();
    h.run_steps(3);
    expression(&h).type_text("ans+width");
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "=").click();
    h.run_steps(3);
    let prefs: Value = serde_json::from_str(&h.state().prefs_json()).unwrap();
    assert_eq!(prefs["quickcalc"]["ans"], 10.0);
    assert_eq!(prefs["quickcalc"]["history"][1], json!(["ans+width", "10"]));
    if let Some(path) = screenshot {
        h.render().unwrap().save(std::path::PathBuf::from(path)).unwrap();
    }

    h.get_by_role_and_label(Role::Button, "Clear History").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "×").click();
    h.run_steps(3);
    h.state_mut().run("ui.toggle.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    let mut restarted = CadApp::new(Session::default(), Services::default());
    restarted.load_prefs(&h.state().prefs_json());
    let prefs: Value = serde_json::from_str(&restarted.prefs_json()).unwrap();
    assert_eq!(prefs["quickcalc"]["history"], json!([]));
    assert_eq!(prefs["quickcalc"]["vars"], json!([]));
    assert_eq!(prefs["quickcalc"]["ans"], 10.0);
}

/// In these tests QuickCalc floats alone; scope to its body to avoid the Properties text fields.
/// Its first text input is the expression, before conversion values and variable definitions.
fn expression<'a>(h: &'a Harness<'_, CadApp>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::TabPanel, "QuickCalc").get_all_by_role(Role::TextInput).next().unwrap()
}

#[test]
fn platform_shortcut_toggles_with_expression_focus_and_preserves_drafting() {
    for (os, modifiers) in [
        (egui::os::OperatingSystem::Windows, Modifiers { ctrl: true, command: true, ..Modifiers::NONE }),
        (egui::os::OperatingSystem::Mac, Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE }),
    ] {
        let mut h = harness();
        h.ctx.set_os(os);
        let drawing = h.state().session.doc().unwrap().clone();
        h.state_mut().start("line");
        h.state_mut().cmd.buffer = "12,34".into();
        h.key_press_modifiers(modifiers, Key::Num8);
        h.run_steps(5);
        assert!(h.state().ui.docking.layout().contains(&Panel::QuickCalc));
        let floating = h.state().ui.docking.layout().floating.iter().find(|group| group.contains(&Panel::QuickCalc)).unwrap().rect;
        expression(&h).click();
        h.run_steps(3);
        expression(&h).type_text("2+3");
        h.run_steps(3);
        assert!(h.ctx.egui_wants_keyboard_input());
        h.key_press_modifiers(modifiers, Key::Num8);
        h.run_steps(5);
        assert!(!h.state().ui.docking.layout().contains(&Panel::QuickCalc), "text focus must not swallow the toggle");
        h.key_press_modifiers(modifiers, Key::Num8);
        h.run_steps(5);
        assert_eq!(h.get(by().role(Role::TextInput).value("2+3").predicate(|node| !node.is_hidden())).value().as_deref(), Some("2+3"));
        assert_eq!(h.state().ui.docking.layout().floating.iter().find(|group| group.contains(&Panel::QuickCalc)).unwrap().rect, floating);
        assert_eq!(h.state().session.running.as_ref().unwrap().id, "line");
        assert_eq!(h.state().cmd.buffer, "12,34");
        assert_eq!(h.state().session.doc().unwrap(), &drawing);
    }
}

#[test]
fn window_menu_toggle_preserves_calculator_history_and_command_line_input() {
    let mut h = harness();
    let (id, _, _, shortcut) = menus::UI_COMMANDS.iter().find(|(_, label, path, _)| *label == "QuickCalc" && !path.is_empty()).unwrap();
    assert_eq!(*id, "ui.toggle.quickcalc");
    assert_eq!(*shortcut, Some("Cmd+8"));
    // Both the native menu and egui menu dispatch through activate().
    menus::activate(h.state_mut(), id);
    h.run_steps(5);
    expression(&h).click();
    h.run_steps(3);
    expression(&h).type_text("2+3");
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "=").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, "2+3").is_some());
    h.state_mut().start("line");
    h.state_mut().cmd.buffer = "12,34".into();
    menus::activate(h.state_mut(), id);
    h.run_steps(5);
    assert!(!h.state().ui.docking.layout().contains(&Panel::QuickCalc));
    menus::activate(h.state_mut(), id);
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::Button, "2+3").is_some(), "closing must not discard calculation history");
    assert_eq!(h.get(by().role(Role::TextInput).value("5").predicate(|node| !node.is_hidden())).value().as_deref(), Some("5"));
    assert_eq!(h.state().session.running.as_ref().unwrap().id, "line");
    assert_eq!(h.state().cmd.buffer, "12,34");
}

#[test]
fn toggle_restores_floating_or_docked_location_without_hiding_other_panels() {
    for floating in [false, true] {
        let mut app = CadApp::new(Session::default(), Services::default());
        app.run("ui.panel.quickcalc", Value::Null).unwrap();
        let params = if floating {
            json!({"operation":"float", "panel":"quickCalc", "rect":[80,120,360,480]})
        } else {
            json!({"operation":"move", "panel":"quickCalc", "target":"toolSets", "zone":"center"})
        };
        app.run("ui.dock", params).unwrap();
        let layout = app.ui.docking.layout().clone();
        app.run("ui.toggle.quickcalc", json!({})).unwrap();
        assert!(!app.ui.docking.layout().contains(&Panel::QuickCalc));
        for panel in [Panel::Canvas, Panel::Layers, Panel::Properties, Panel::ToolSets] {
            assert!(app.ui.docking.layout().contains(&panel));
        }
        app.run("ui.toggle.quickcalc", json!({})).unwrap();
        assert_eq!(app.ui.docking.layout(), &layout);
    }
}

#[test]
fn explicit_opens_still_reveal_and_calculations_do_not_open_the_palette() {
    let mut app = CadApp::new(Session::default(), Services::default());
    let value = app.run("cal", json!({"expr":"2+3"})).unwrap();
    assert_eq!(value["value"], 5.0);
    assert!(app.cmdline(r#"quickcalc {"expr":"2+3"}"#).is_none());
    assert!(!app.ui.docking.layout().contains(&Panel::QuickCalc));
    assert!(menus::is_ui_command("ui.panel.quickcalc"));
    assert!(app.cmdline("QUICKCALC").is_none());
    let layout = app.ui.docking.layout().clone();
    for command in ["QC", "QUICKCALC", "ui.panel.quickcalc"] {
        assert!(app.cmdline(command).is_none());
        assert_eq!(app.ui.docking.layout(), &layout, "{command} must not toggle an open palette");
    }
    app.run("ui.dock", json!({"operation":"move", "panel":"quickCalc", "target":"toolSets", "zone":"center"})).unwrap();
    app.run("ui.dock", json!({"operation":"activate", "panel":"toolSets"})).unwrap();
    app.run("ui.panel.quickcalc", Value::Null).unwrap();
    let mut workspace = app.ui.docking.clone();
    cadcraft_ui_egui::docking::reveal_panel(&mut workspace, Panel::QuickCalc).unwrap();
    assert_eq!(app.ui.docking.layout(), workspace.layout(), "explicit open must activate an inactive tab");
}

#[test]
fn quickcalc_shortcut_does_not_bypass_the_unsaved_drawing_prompt() {
    let mut h = harness();
    h.state_mut().run("circle", json!({"center":[0,0], "radius":1})).unwrap();
    assert!(h.state_mut().request_quit());
    assert!(h.state().closing.is_some());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num8);
    h.run_steps(4);
    assert!(!h.state().ui.docking.layout().contains(&Panel::QuickCalc));
    assert!(h.state().closing.is_some());
}

#[test]
fn history_buttons_recall_the_expression_and_result() {
    let prefs = json!({"quickcalc": {"history": [["2+3", "5"]]}}).to_string();
    let mut h = harness_from_prefs(&prefs, false);
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    for value in ["2+3", "5"] {
        h.get_by_role_and_label(Role::Button, value).click();
        h.run_steps(3);
        assert_eq!(expression(&h).value().as_deref(), Some(value));
    }
}

#[test]
fn converting_millimetres_to_inches_can_insert_the_result() {
    let mut h = harness();
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    h.get_by_role_and_label(Role::TextInput, "Value").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Value").type_text("25.4");
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Convert").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "1").click();
    h.run_steps(3);
    assert_eq!(expression(&h).value().as_deref(), Some("1"));
}

#[test]
fn escape_in_unit_type_list_keeps_units_and_conversion_result() {
    let mut h = harness();
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    h.get_by_role_and_label(Role::TextInput, "Value").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Value").type_text("25.4");
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Convert").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, "1").is_some(), "conversion result is shown");
    h.get_by_role_and_label(Role::ComboBox, "Type").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, "1").is_some(), "Escape in Type list keeps the conversion result");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Type").value().as_deref(), Some("Length"));
}

#[test]
fn palette_lists_in_quickcalc_blocks_and_plot_styles_return_focus_and_disarm_wheel() {
    use egui::Event;

    let wheel_over = |h: &mut Harness<'static, CadApp>, pos: egui::Pos2| {
        for dy in [-1.0_f32, 1.0_f32] {
            h.event(Event::PointerMoved(pos));
            h.run_steps(2);
            h.event(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            });
            h.run_steps(3);
        }
    };
    let assert_typing_runs_command = |h: &mut Harness<'static, CadApp>, cmd: &str, label: &str| {
        h.event(Event::Text(cmd.into()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(
            h.state().session.running.as_ref().map(|r| r.id.as_str()),
            Some(cmd.to_ascii_lowercase().as_str()),
            "{label}: typing {cmd} after closing list starts command"
        );
        h.key_press(Key::Escape);
        h.run_steps(3);
    };

    // 1. QuickCalc palette: Type, From and To return focus and disarm wheel on Escape and on pick.
    let mut h = harness();
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(5);
    for combo_label in ["Type", "From", "To"] {
        let before = h.get_by_role_and_label(Role::ComboBox, combo_label).value();
        let center = h.get_by_role_and_label(Role::ComboBox, combo_label).rect().center();
        h.get_by_role_and_label(Role::ComboBox, combo_label).click();
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(1);
        assert!(!h.get_by_role_and_label(Role::ComboBox, combo_label).is_focused(), "QuickCalc {combo_label}: focus released on Escape");
        wheel_over(&mut h, center);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, combo_label).value(), before, "QuickCalc {combo_label}: wheel disarmed after Escape");
        assert_typing_runs_command(&mut h, "LINE", combo_label);

        // Pick a different entry with Down + Enter and verify focus returns & wheel is disarmed.
        h.get_by_role_and_label(Role::ComboBox, combo_label).click();
        h.run_steps(3);
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let picked = h.get_by_role_and_label(Role::ComboBox, combo_label).value();
        assert_ne!(picked, before, "QuickCalc {combo_label}: Enter picks a new entry");
        assert!(!h.get_by_role_and_label(Role::ComboBox, combo_label).is_focused(), "QuickCalc {combo_label}: focus released on pick");
        wheel_over(&mut h, center);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, combo_label).value(), picked, "QuickCalc {combo_label}: wheel disarmed after pick");
        assert_typing_runs_command(&mut h, "CIRCLE", combo_label);
    }

    // 2. Blocks palette: View returns focus, disarms wheel, and does not apply on arrow keys before commit.
    let mut h = harness();
    h.state_mut().run("ui.dock", json!({"operation": "open", "panel": "blocks"})).unwrap();
    h.run_steps(5);
    let view_before = h.get_by_role_and_label(Role::ComboBox, "View").value();
    let view_center = h.get_by_role_and_label(Role::ComboBox, "View").rect().center();
    h.get_by_role_and_label(Role::ComboBox, "View").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    assert_ne!(h.get_by_role_and_label(Role::ComboBox, "View").value(), view_before, "Blocks View: Down moves highlight");
    h.key_press(Key::Escape);
    h.run_steps(1);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "View").value(), view_before, "Blocks View: Escape restores view");
    assert!(!h.get_by_role_and_label(Role::ComboBox, "View").is_focused(), "Blocks View: focus released on Escape");
    wheel_over(&mut h, view_center);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "View").value(), view_before, "Blocks View: wheel disarmed after Escape");
    assert_typing_runs_command(&mut h, "LINE", "Blocks View Escape");

    h.get_by_role_and_label(Role::ComboBox, "View").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let view_picked = h.get_by_role_and_label(Role::ComboBox, "View").value();
    assert_ne!(view_picked, view_before, "Blocks View: Enter commits new view");
    assert!(!h.get_by_role_and_label(Role::ComboBox, "View").is_focused(), "Blocks View: focus released on pick");
    wheel_over(&mut h, view_center);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "View").value(), view_picked, "Blocks View: wheel disarmed after pick");
    assert_typing_runs_command(&mut h, "CIRCLE", "Blocks View pick");

    // 3. Plot Styles palette: Plot style table returns focus and disarms wheel.
    fn pstyle_combo<'a>(h: &'a Harness<'_, CadApp>) -> egui_kittest::Node<'a> {
        h.query_all_by_role_and_label(Role::ComboBox, "Plot style table")
            .find(|node| node.rect().left() < 800.0)
            .expect("Plot Style Manager Plot style table combo")
    }
    let mut h = harness();
    h.state_mut().run("ui.dock", json!({"operation": "open", "panel": "plotStyles"})).unwrap();
    h.state_mut().run("ui.dock", json!({"operation": "float", "panel": "plotStyles", "rect": [80, 120, 640, 480]})).unwrap();
    h.run_steps(5);
    let table_before = pstyle_combo(&h).value();
    let table_center = pstyle_combo(&h).rect().center();
    pstyle_combo(&h).click();
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(1);
    assert!(!pstyle_combo(&h).is_focused(), "Plot Styles palette: focus released on Escape");
    wheel_over(&mut h, table_center);
    assert_eq!(pstyle_combo(&h).value(), table_before, "Plot Styles palette: wheel disarmed after Escape");
    assert_typing_runs_command(&mut h, "LINE", "Plot Styles palette Escape");

    pstyle_combo(&h).click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let table_picked = pstyle_combo(&h).value();
    assert_ne!(table_picked, table_before, "Plot Styles palette: Enter commits new table");
    assert!(!pstyle_combo(&h).is_focused(), "Plot Styles palette: focus released on pick");
    wheel_over(&mut h, table_center);
    assert_eq!(pstyle_combo(&h).value(), table_picked, "Plot Styles palette: wheel disarmed after pick");
    assert_typing_runs_command(&mut h, "CIRCLE", "Plot Styles palette pick");
}
