//! The Dimension Style Manager (#850): DIMSTYLE typed or from the menus opens it (JSON calls
//! don't); Modify, New, Override, Set Current, Compare and Delete do what AutoCAD's do.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, menus};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

#[test]
fn dimstyle_typed_or_from_the_menus_opens_the_manager() {
    let mut app = CadApp::new(Session::new(), Services::default());
    for typed in ["DIMSTYLE", "dimstyle", "D", "DST", "DDIM"] {
        app.ui.dialog = None;
        assert!(app.cmdline(typed).is_none(), "bare {typed} is not an error");
        assert_eq!(app.ui.dialog.as_deref(), Some("dimstyle"), "{typed}");
    }
    for item in ["dimstyle", "dimstyle.dimension"] {
        app.ui.dialog = None;
        menus::activate(&mut app, item);
        assert_eq!(app.ui.dialog.as_deref(), Some("dimstyle"), "{item}");
    }
    // Programmatic calls never open it.
    app.ui.dialog = None;
    app.run("dimstyle", json!({ "name": "Plan", "current": false })).unwrap();
    assert!(app.ui.dialog.is_none());
}

/// The manager open on a new drawing after `setup`.
fn manager(setup: impl FnOnce(&mut CadApp)) -> Harness<'static, CadApp> {
    harness(setup, false)
}

/// `manager`, drawn with the GPU renderer and the dark theme when `render`, for pictures.
fn harness(setup: impl FnOnce(&mut CadApp), render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    setup(&mut app);
    app.ui.dialog = Some("dimstyle".into());
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1000.0, 640.0));
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        move |ui, app: &mut CadApp| {
            if render {
                cadcraft_ui_egui::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            }
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Clicks the button (or list entry or tab) `label`.
fn click(h: &mut Harness<'static, CadApp>, label: &str) {
    let role = match label {
        "Lines" | "Symbols and Arrows" | "Text" | "Fit" | "Primary Units" | "Alternate Units" | "Tolerances" => egui::accesskit::Role::Tab,
        "Architectural" | "0'-0 1/8\"" | "Radians" | "0.00r" | "Fractional" => egui::accesskit::Role::ListBoxOption,
        _ => egui::accesskit::Role::Button,
    };
    h.get(by().label(label).role(role)).click();
    h.run_steps(3);
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown).predicate(|n| !n.is_hidden()))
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

fn enabled(h: &Harness<'static, CadApp>, label: &str) -> bool {
    !h.get(by().label(label).role(egui::accesskit::Role::Button)).accesskit_node().is_disabled()
}

fn text_height(h: &Harness<'static, CadApp>, style: &str) -> f64 {
    h.state().session.doc().unwrap().dim_style(style).unwrap().text_height
}

#[test]
fn keyboard_navigation_switches_dimension_style_pages_without_editing_the_style() {
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    let old_height = text_height(&h, "Standard");
    click(&mut h, "Modify...");
    let lines = h.get_by_role_and_label(Role::Tab, "Lines");
    assert_eq!(lines.accesskit_node().is_selected(), Some(true));
    lines.focus();
    h.run_steps(3);
    h.key_press(Key::ArrowRight);
    h.run_steps(4);
    let symbols = h.get_by_role_and_label(Role::Tab, "Symbols and Arrows");
    // The strip follows manual activation. Arrow keys move the lead,
    // and Enter or Space shows the new page.
    assert!(symbols.is_focused());
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Lines").accesskit_node().is_selected(), Some(true));
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Symbols and Arrows").accesskit_node().is_selected(), Some(true));
    h.get_by_role_and_label(Role::ComboBox, "Arrow 1");
    h.key_press(Key::ArrowLeft);
    h.run_steps(4);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Lines").accesskit_node().is_selected(), Some(true));
    click(&mut h, "Cancel");
    assert_eq!(text_height(&h, "Standard"), old_height);
}

#[test]
fn modify_edits_the_style() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.25");
    // Nothing changes until OK.
    assert_eq!(text_height(&h, "Standard"), 0.18);
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Standard"), 0.25);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("dimstyle"), "back to the list");
}

#[test]
fn modify_keeps_closed_filled_per_end_arrowheads() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMBLK": "_DOT" })).unwrap();
    });
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    for label in ["Arrow 1", "Arrow 2"] {
        h.get(by().label(label).role(egui::accesskit::Role::ComboBox)).click();
        h.run_steps(3);
        h.get(by().label("Closed filled").role(egui::accesskit::Role::ListBoxOption)).click();
        h.run_steps(3);
    }
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!(style.arrow_block, "_DOT");
    assert_eq!(style.arrow_block1, "_CLOSEDFILLED");
    assert_eq!(style.arrow_block2, "_CLOSEDFILLED");

    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    for label in ["Arrow 1", "Arrow 2"] {
        h.get(by().label(label).role(egui::accesskit::Role::ComboBox).value("Closed filled"));
    }
}

#[test]
fn cancel_leaves_the_style_alone() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.5");
    click(&mut h, "Cancel");
    assert_eq!(text_height(&h, "Standard"), 0.18);
}

#[test]
fn new_starts_with_a_style_and_creates_it_on_ok() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Plan", "DIMTXT": 0.3, "current": false })).unwrap();
    });
    click(&mut h, "Plan");
    click(&mut h, "New...");
    click(&mut h, "Continue");
    assert!(h.state().session.doc().unwrap().dim_style("Copy of Plan").is_none(), "made on OK");
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Copy of Plan"), 0.3);
    // The current style is unchanged.
    assert_eq!(h.state().session.doc().unwrap().header.str("DIMSTYLE", ""), "Standard");
}

#[test]
fn override_changes_the_current_settings_only() {
    let mut h = manager(|_| {});
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.3");
    click(&mut h, "OK");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.dim_overrides().get("textHeight"), Some(&json!(0.3)));
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.18, "the style keeps its value");
    // The list shows the overrides under the current style.
    h.get_by_label("<style overrides>");
}

#[test]
fn override_drops_a_value_set_back_to_the_styles() {
    let mut h = manager(|app| {
        app.run("dimstyle.overrides", json!({ "textHeight": 0.3, "textGap": 0.05 })).unwrap();
    });
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.3000", "0.18");
    click(&mut h, "OK");
    let o = h.state().session.doc().unwrap().dim_overrides();
    assert_eq!((o.get("textHeight"), o.get("textGap")), (None, Some(&json!(0.05))), "{o:?}");
}

#[test]
fn a_refused_value_keeps_the_editor_and_its_edits() {
    let mut h = manager(|_| {});
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "-1");
    click(&mut h, "OK");
    // dimstyle.overrides refuses a negative text height: the page stays, with what was typed.
    assert!(h.state().session.doc().unwrap().dim_overrides().is_empty());
    field(&h, "-1.0000");
}

#[test]
fn modify_keeps_the_editor_and_says_so_when_a_value_is_left_out() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0");
    click(&mut h, "OK");
    // `dimstyle` leaves a text height of 0 out (it must be greater than 0): the style keeps its
    // value, and the page stays with what was typed and the reason.
    assert_eq!(text_height(&h, "Standard"), 0.18);
    field(&h, "0.0000");
    h.get(by().label_contains("Ignored invalid value for: textHeight"));
    // Set right, OK takes it and goes back to the list.
    type_into(&mut h, "0.0000", "0.25");
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Standard"), 0.25);
    assert!(h.query_by_label_contains("Ignored invalid value").is_none());
}

/// The editing pages belong to the drawing they were opened on: another drawing becoming active
/// cancels them, so OK can't write the first drawing's style into the second.
#[test]
fn the_editor_is_cancelled_when_another_drawing_becomes_active() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "textHeight": 7.0 })).unwrap();
        app.run("new", json!({})).unwrap();
        app.run("dimstyle", json!({ "name": "Standard", "textHeight": 3.0 })).unwrap();
        // The manager opens on the first of the two drawings.
        app.session.active = app.session.docs.len() - 2;
    });
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    field(&h, "7.0000");
    let other = h.state().session.docs.len() - 1;
    h.state_mut().session.active = other;
    h.run_steps(4);
    assert!(h.query_by_label_contains("Modify Dimension Style:").is_none(), "the editor is cancelled");
    assert!(h.query_by_label("OK").is_none(), "no OK left to press");
    assert_eq!(text_height(&h, "Standard"), 3.0, "the second drawing keeps its own style");
}

#[test]
fn a_new_style_takes_a_name_dimstyle_takes() {
    let mut h = manager(|_| {});
    click(&mut h, "New...");
    // `~` is -DIMSTYLE Restore's "compare with".
    type_into(&mut h, "Copy of Standard", "~Plan");
    assert!(!enabled(&h, "Continue"));
}

#[test]
fn the_style_overrides_compare_with_their_style() {
    let mut h = manager(|app| {
        app.run("dimstyle.overrides", json!({ "textHeight": 0.3 })).unwrap();
    });
    click(&mut h, "<style overrides>");
    click(&mut h, "Compare...");
    // The current settings against the style they override: the one difference.
    h.get_by_label("1 differences");
}

#[test]
fn set_current_compare_and_delete() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Temp", "DIMASZ": 0.5, "current": false })).unwrap();
    });
    click(&mut h, "Temp");
    click(&mut h, "Set Current");
    assert_eq!(h.state().session.doc().unwrap().header.str("DIMSTYLE", ""), "Temp");
    // Neither the current style nor Standard can be deleted.
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Standard");
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Temp");
    click(&mut h, "Compare...");
    h.get_by_label("All properties of Temp");
    click(&mut h, "Close comparison");
    // The current style can't be deleted; another unused one can.
    h.state_mut().run("dimstyle.current", json!({ "name": "Standard" })).unwrap();
    h.run_steps(3);
    click(&mut h, "Temp");
    click(&mut h, "Delete");
    assert!(h.state().session.doc().unwrap().dim_style("Temp").is_none());
}

#[test]
fn compare_lists_do_not_change_table_while_browsing_with_arrows() {
    use egui::accesskit::Role;

    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Plan", "DIMTXT": 0.3, "current": false })).unwrap();
        app.run("dimstyle", json!({ "name": "Detail", "DIMTXT": 0.4, "DIMASZ": 0.5, "current": false })).unwrap();
    });
    click(&mut h, "Plan");
    click(&mut h, "Compare...");
    // Plan vs Standard starts with 1 difference (DIMTXT).
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Compare").value().as_deref(), Some("Plan"));
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "With").value().as_deref(), Some("Standard"));
    h.get_by_label("1 differences");

    // Browsing Compare with arrow keys leaves the table unchanged until committed.
    h.get_by_role_and_label(Role::ComboBox, "Compare").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Detail").is_some(), "Compare list opens");
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_label("1 differences");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Compare").value().as_deref(), Some("Plan"));
    h.get_by_label("1 differences");

    // Committing Detail updates Compare and the difference table (Detail vs Standard has 2 differences).
    h.get_by_role_and_label(Role::ComboBox, "Compare").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_label("1 differences");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Compare").value().as_deref(), Some("Detail"));
    h.get_by_label("2 differences");

    // Browsing With with arrow keys also leaves the table unchanged until committed.
    h.get_by_role_and_label(Role::ComboBox, "With").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_label("2 differences");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "With").value().as_deref(), Some("Standard"));
    h.get_by_label("2 differences");

    // Committing Detail in With shows all properties of Detail.
    h.get_by_role_and_label(Role::ComboBox, "With").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_label("2 differences");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "With").value().as_deref(), Some("Detail"));
    h.get_by_label("All properties of Detail");
}

#[test]
fn escape_in_arrow_list_keeps_empty_inherited_dimblk1() {
    use egui::accesskit::Role;

    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Dotted", "DIMBLK": "_DOT", "DIMBLK1": "", "DIMBLK2": "", "current": false })).unwrap();
    });
    assert!(h.state().session.doc().unwrap().dim_style("Dotted").unwrap().arrow_block1.is_empty());

    click(&mut h, "Dotted");
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    h.get_by_role_and_label(Role::ComboBox, "Arrow 1").click();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    click(&mut h, "OK");

    let style = h.state().session.doc().unwrap().dim_style("Dotted").unwrap();
    assert_eq!(style.arrow_block, "_DOT");
    assert!(style.arrow_block1.is_empty(), "Escape in Arrow 1 must leave DIMBLK1 empty (inheriting DIMBLK), got {:?}", style.arrow_block1);
    assert!(style.arrow_block2.is_empty(), "DIMBLK2 stays empty, got {:?}", style.arrow_block2);
}

/// Opens the shortcut menu of list entry `label`.
fn right_click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(egui::accesskit::Role::Button)).click_secondary();
    h.run_steps(3);
}

/// Activates an enabled item in the open menu, even if the manager also has a button by that name.
fn click_item(h: &mut Harness<'static, CadApp>, label: &str) {
    let item = h.get(by().label(label).role(egui::accesskit::Role::MenuItem));
    assert!(!item.accesskit_node().is_disabled());
    item.click();
    h.run_steps(3);
}

#[test]
fn shortcut_menus_save_or_discard_overrides_and_rename() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Plan", "current": false })).unwrap();
        app.run("setvar", json!({ "name": "DIMTXT", "value": 0.3 })).unwrap();
    });
    right_click(&mut h, "<style overrides>");
    click_item(&mut h, "Save to current style");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_overrides().is_empty());
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.3);
    // Deleting the overrides leaves the style as it was.
    h.state_mut().run("setvar", json!({ "name": "DIMTXT", "value": 0.5 })).unwrap();
    h.run_steps(3);
    right_click(&mut h, "<style overrides>");
    click_item(&mut h, "Delete");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_overrides().is_empty());
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.3);
    right_click(&mut h, "Plan");
    click_item(&mut h, "Rename");
    type_into(&mut h, "Plan", "Site");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_style("Plan").is_none() && d.dim_style("Site").is_some());
    // A name another style has isn't offered: Site keeps its name.
    right_click(&mut h, "Site");
    click_item(&mut h, "Rename");
    type_into(&mut h, "Site", "Standard");
    assert!(!enabled(&h, "OK"));
    assert!(h.state().session.doc().unwrap().dim_style("Site").is_some());
}

#[test]
fn precision_dropdowns_follow_unit_format() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Primary Units");
    // Decimal default starts at 0.0000.
    h.get(by().label("Precision").role(egui::accesskit::Role::ComboBox).value("0.0000"));

    // Switching Dim units to Architectural immediately switches Precision to feet-inch fractions.
    h.get(by().label("Dim units").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Architectural");
    h.get(by().label("Precision").role(egui::accesskit::Role::ComboBox).value("0'-0 1/16\"")).click();
    h.run_steps(3);
    click(&mut h, "0'-0 1/8\"");

    // Switching Angle format updates Angle precision to match.
    h.get(by().label("Angle format").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Radians");
    h.get(by().label("Angle precision").role(egui::accesskit::Role::ComboBox).value("0r")).click();
    h.run_steps(3);
    click(&mut h, "0.00r");

    // Tolerance precision follows the primary Dim units format.
    click(&mut h, "Tolerances");
    h.get(by().label("Tolerance precision").role(egui::accesskit::Role::ComboBox).value("0'-0 1/16\""));

    // Alternate precision follows Alt format.
    click(&mut h, "Alternate Units");
    h.get(by().label("Alt format").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Fractional");
    h.get(by().label("Alt precision").role(egui::accesskit::Role::ComboBox).value("0 1/4"));

    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!(style.linear_unit, 4);
    assert_eq!(style.decimals, 3);
    assert_eq!(style.angular_unit, 3);
    assert_eq!(style.angular_decimals, 2);
    assert_eq!(style.alt_unit, 7);
}

/// With `CADCRAFT_DIMSTYLE_SHOTS=<directory>`, pictures of the manager's pages to look at.
#[test]
fn pictures_of_the_pages() {
    let Some(directory) = std::env::var_os("CADCRAFT_DIMSTYLE_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let setup = |app: &mut CadApp| {
        app.run("dimstyle", json!({ "name": "Plan", "DIMTXT": 0.25, "DIMBLK": "_ARCHTICK", "current": false })).unwrap();
        app.run("setvar", json!({ "name": "DIMDEC", "value": 2 })).unwrap();
    };
    let shots: [(&str, &[&str]); 10] = [
        ("dimstyle-list.png", &[]),
        ("dimstyle-overrides.png", &["<style overrides>"]),
        ("dimstyle-new.png", &["New..."]),
        ("dimstyle-lines.png", &["Modify..."]),
        ("dimstyle-symbols.png", &["Modify...", "Symbols and Arrows"]),
        ("dimstyle-text.png", &["Modify...", "Text"]),
        ("dimstyle-fit.png", &["Modify...", "Fit"]),
        ("dimstyle-units.png", &["Modify...", "Primary Units"]),
        ("dimstyle-tolerances.png", &["Override...", "Tolerances"]),
        ("dimstyle-compare.png", &["Plan", "Compare..."]),
    ];
    for (name, clicks) in shots {
        let mut h = harness(setup, true);
        for c in clicks {
            click(&mut h, c);
        }
        h.run_steps(2);
        h.render().unwrap().save(directory.join(name)).unwrap();
    }
}
