//! The Text Style Manager: STYLE typed or from the Format menu opens the panel (JSON calls and -STYLE
//! don't); edits wait for Apply, and leaving them asks first; the font is picked by family and
//! style; Set Current, New, Rename and Delete.

use cadcraft_engine::Session;
use cadcraft_engine::doc::TextStyle;
use cadcraft_ui_egui::{CadApp, Services, dialogs, menus};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

#[path = "../../../fonts/tests/support/names.rs"]
pub(crate) mod names;
use names::font_with_names;

#[test]
fn style_typed_or_from_the_menu_opens_the_same_panel() {
    use cadcraft_ui_egui::docking::Panel;
    let mut app = CadApp::new(Session::new(), Services::default());
    for typed in ["STYLE", "style", "ST"] {
        assert!(app.cmdline(typed).is_none(), "bare {typed} is not an error");
        assert!(app.ui.docking.layout().contains(&Panel::TextStyles), "{typed}");
        assert!(app.ui.dialog.is_none());
        app.run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    }
    for command in ["style", "ui.panel.textstyles"] {
        menus::activate(&mut app, command);
        assert!(app.ui.docking.layout().contains(&Panel::TextStyles), "{command}");
        assert!(app.ui.dialog.is_none());
        app.run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    }
    // Automation sends an empty object for an explicit panel command.
    app.run("ui.panel.textstyles", json!({})).unwrap();
    assert!(app.ui.docking.layout().contains(&Panel::TextStyles));
    assert!(app.ui.dialog.is_none());
    app.run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    // Parameterized STYLE calls and the command-line version never open it.
    app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    assert!(!app.ui.docking.layout().contains(&Panel::TextStyles));
    assert!(app.ui.dialog.is_none());
    assert!(app.cmdline("-STYLE").is_none());
    assert!(!app.ui.docking.layout().contains(&Panel::TextStyles));
    assert!(app.ui.dialog.is_none());
    assert!(app.session.prompt_text().contains("Enter name of text style"), "{}", app.session.prompt_text());
}

#[test]
fn textstyle_automation_does_not_open_the_fallback_dialog() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = true;
    assert!(app.run("ui.panel.textstyles", json!({})).is_err());
    assert!(app.ui.dialog.is_none());
    menus::activate(&mut app, "ui.panel.textstyles");
    assert_eq!(app.ui.dialog.as_deref(), Some("textstyle"));
    app.ui.dialog = None;
    app.ui.start_tab = false;
    app.session.docs.clear();
    assert!(app.run("ui.panel.textstyles", json!({})).is_err());
    assert!(app.ui.dialog.is_none());
}

/// The test window. The dialog lists the fonts of the machine the test runs on, and a family can be
/// named in a script egui's own fonts lack (Arabic, on macOS): those names draw as boxes here.
fn window() -> egui_kittest::HarnessBuilder<CadApp> {
    Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1000.0, 560.0)).allow_missing_glyphs()
}

/// The dialog open on a new drawing after `setup`.
fn dialog(setup: impl FnOnce(&mut CadApp)) -> Harness<'static, CadApp> {
    harness(setup, false)
}

/// `dialog`, drawn with the GPU renderer and the dark theme when `render`, for pictures.
fn harness(setup: impl FnOnce(&mut CadApp), render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    setup(&mut app);
    app.ui.dialog = Some("textstyle".into());
    let builder = window();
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

/// Clicks the picker option `label`.
fn pick(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(Role::ListBoxOption)).click();
    h.run_steps(3);
}

fn search_font(h: &mut Harness<'static, CadApp>, name: &str) {
    h.input_mut().events.push(egui::Event::Text(name.into()));
    h.run_steps(3);
}

fn click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(Role::Button)).click();
    h.run_steps(3);
}

/// Select the menu entry, independently of the main button with the same label.
fn click_menu_item(h: &mut Harness<'static, CadApp>, row: &str, label: &str) {
    let entry = open_menu(h, row, label);
    menu_entry(h, label, entry).click();
    h.run_steps(3);
}

/// Verify that a secondary click opened the row menu and added the expected item.
fn open_menu(h: &mut Harness<'static, CadApp>, row: &str, label: &str) -> egui::Rect {
    let before: Vec<egui::Rect> = h.query_all(by().label(label).role(Role::MenuItem)).map(|n| n.rect()).collect();
    h.get(by().label(row).role(Role::Button)).click_secondary();
    h.run_steps(3);
    let after: Vec<egui::Rect> = h.get_all(by().label(label).role(Role::MenuItem)).map(|n| n.rect()).collect();
    assert_eq!(after.len(), before.len() + 1, "the context menu is open and has {label}");
    after.into_iter().find(|r| !before.contains(r)).expect("the menu's entry")
}

/// The context menu's entry `label` at `rect` (see [`open_menu`]).
fn menu_entry<'h>(h: &'h Harness<'static, CadApp>, label: &'h str, rect: egui::Rect) -> egui_kittest::Node<'h> {
    h.get_all(by().label(label).role(Role::MenuItem)).find(|n| n.rect() == rect).expect("the menu's entry is still there")
}

/// Ticks or clears the checkbox `label`.
fn check(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(Role::CheckBox)).click();
    h.run_steps(3);
}

fn enabled(h: &Harness<'static, CadApp>, label: &str) -> bool {
    !h.get(by().label(label).role(Role::Button)).accesskit_node().is_disabled()
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(Role::TextInput).value(shown).predicate(|n| !n.is_hidden()))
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

fn style(h: &Harness<'static, CadApp>, name: &str) -> TextStyle {
    h.state().session.doc().unwrap().text_style(name).cloned().unwrap()
}

#[test]
fn edits_wait_for_apply() {
    let mut h = dialog(|_| {});
    assert!(!enabled(&h, "Apply"));
    type_into(&mut h, "1", "0.8");
    check(&mut h, "Upside down");
    assert_eq!(style(&h, "Standard").width_factor, 1.0, "nothing changes before Apply");
    assert!(enabled(&h, "Apply"));
    click(&mut h, "Apply");
    let st = style(&h, "Standard");
    assert_eq!(st.width_factor, 0.8);
    assert!(st.upside_down);
    assert!(!enabled(&h, "Apply"));
    // Apply is one undo step.
    h.state_mut().session.undo().unwrap();
    assert_eq!(style(&h, "Standard").width_factor, 1.0);
}

/// Another route (a script, `-STYLE`) changes a style while the dialog holds an edit of it.
fn change_elsewhere(h: &mut Harness<'static, CadApp>, params: serde_json::Value) {
    h.state_mut().run("style", params).unwrap();
    h.run_steps(3);
}

#[test]
fn apply_writes_only_the_fields_the_dialog_changed() {
    let mut h = dialog(|_| {});
    type_into(&mut h, "1", "0.8");
    // A change to a field the dialog did not touch, and to the one it did.
    change_elsewhere(&mut h, json!({ "name": "Standard", "backwards": true, "oblique": 10.0, "widthFactor": 3.0, "current": false }));
    click(&mut h, "Apply");
    let st = style(&h, "Standard");
    assert!(st.backwards, "Apply left the change made meanwhile to another field");
    assert!((st.oblique.to_degrees() - 10.0).abs() < 1e-9, "and the other change to the oblique angle");
    assert_eq!(st.width_factor, 0.8, "what the dialog changed is written");
    assert!(!enabled(&h, "Apply"));
}

#[test]
fn answering_yes_writes_only_the_fields_the_dialog_changed() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    type_into(&mut h, "1", "0.8");
    change_elsewhere(&mut h, json!({ "name": "Standard", "upsideDown": true, "current": false }));
    click(&mut h, "Notes");
    click(&mut h, "Yes");
    let st = style(&h, "Standard");
    assert!(st.upside_down, "Yes left the change made meanwhile to another field");
    assert_eq!(st.width_factor, 0.8);
}

#[test]
fn an_edit_put_back_is_no_edit_even_when_the_style_changed_elsewhere() {
    let mut h = dialog(|_| {});
    type_into(&mut h, "1", "0.8");
    assert!(enabled(&h, "Apply"));
    change_elsewhere(&mut h, json!({ "name": "Standard", "backwards": true, "current": false }));
    type_into(&mut h, "0.8", "1");
    assert!(!enabled(&h, "Apply"), "the dialog's only edit is undone, so nothing waits for Apply");
}

#[test]
fn a_refused_width_factor_says_why_and_an_accepted_one_clears_it() {
    const WHY: &str = "The width factor must be above 0 and at most 100.";
    let mut h = dialog(|_| {});
    for refused in ["101", "0", "wide"] {
        type_into(&mut h, "1", refused);
        let note = h.get_by_label(WHY);
        assert_eq!(note.accesskit_node().live(), egui::accesskit::Live::Polite, "{refused}: the note is announced");
        assert!(!enabled(&h, "Apply"), "{refused}: nothing was staged");
        assert_eq!(style(&h, "Standard").width_factor, 1.0);
    }
    type_into(&mut h, "1", "0.8");
    assert!(h.query_by_label(WHY).is_none(), "an accepted entry clears the note");
    assert!(enabled(&h, "Apply"));
}

#[test]
fn an_emptied_field_says_why_and_closing_forgets_the_note() {
    const WHY: &str = "The width factor must be above 0 and at most 100.";
    let mut h = dialog(|_| {});
    field(&h, "1").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label(WHY).is_some(), "an emptied field is refused with the reason, not put back silently");
    assert_eq!(style(&h, "Standard").width_factor, 1.0);
    // Closed and opened again, the dialog shows the saved values and no old refusal.
    click(&mut h, "Close Text Style");
    assert!(h.state().ui.dialog.is_none());
    h.state_mut().ui.dialog = Some("textstyle".into());
    h.run_steps(4);
    assert!(h.query_by_label(WHY).is_none(), "the note went with the dialog");
}

#[test]
fn fields_the_draft_did_not_touch_show_changes_made_elsewhere() {
    let mut h = dialog(|_| {});
    type_into(&mut h, "1", "0.8");
    change_elsewhere(&mut h, json!({ "name": "Standard", "upsideDown": true, "current": false }));
    let upside = h.get(by().label("Upside down").role(Role::CheckBox)).accesskit_node().toggled();
    assert_eq!(upside, Some(egui::accesskit::Toggled::True), "the untouched field shows its current value");
    assert!(enabled(&h, "Apply"), "the draft's own edit still waits");
    click(&mut h, "Apply");
    let st = style(&h, "Standard");
    assert!(st.upside_down && st.width_factor == 0.8);
}

#[test]
fn a_field_changed_elsewhere_and_then_put_back_in_the_dialog_is_sent() {
    let mut h = dialog(|_| {});
    type_into(&mut h, "1", "0.8");
    // Backwards goes on by another route after the draft began; clearing it here is an edit
    change_elsewhere(&mut h, json!({ "name": "Standard", "backwards": true, "current": false }));
    check(&mut h, "Backwards");
    click(&mut h, "Apply");
    let st = style(&h, "Standard");
    assert!(!st.backwards, "the cleared Backwards was sent");
    assert_eq!(st.width_factor, 0.8);
}

#[test]
fn set_current_from_the_context_menu_asks_about_edits_first() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    type_into(&mut h, "1", "0.8");
    // The menu of another row than the chosen one.
    click_menu_item(&mut h, "Notes", "Set Current");
    assert!(h.query_by_label_contains("has been modified").is_some(), "asked before the style changes");
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Standard");
    click(&mut h, "Yes");
    assert_eq!(style(&h, "Standard").width_factor, 0.8, "the edits were applied");
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Notes", "the row's style, not the chosen one");
}

#[test]
fn rename_from_the_context_menu_takes_the_focus() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    click_menu_item(&mut h, "Spare", "Rename");
    assert!(field(&h, "Spare").is_focused(), "the rename field has the focus");
}

#[test]
fn an_shx_style_font_is_not_shown_as_missing() {
    let h = dialog(|app| {
        app.run("style", json!({ "name": "Standard", "font": "txt.shx", "current": false })).unwrap();
    });
    assert!(h.query_by_label_contains("not installed").is_none());
    assert!(h.query(by().role(Role::ComboBox).value("txt.shx")).is_some(), "the SHX font is shown by its name");
}

#[test]
fn an_installed_shx_font_can_be_selected_and_applied() {
    let name = "cadcraft-textstyle-picker.shx";
    let bytes = cadcraft_fonts::shx::compile("*0,4,picker test\n6,2,0,0\n*65,4,A\n1,060,020,0\n").unwrap();
    cadcraft_fonts::shx::register(name, &bytes).unwrap();
    let mut h = dialog(|_| {});
    h.get(by().role(Role::ComboBox).value(cadcraft_fonts::BUILTIN_FONT)).click();
    h.run_steps(3);
    h.get(by().label("Search fonts").role(Role::TextInput)).type_text("cadcraft-textstyle-picker");
    h.run_steps(2);
    h.get(by().label(name).role(Role::ListBoxOption)).click();
    h.run_steps(3);
    assert_ne!(style(&h, "Standard").font, name, "selection waits for Apply");
    click(&mut h, "Apply");
    assert_eq!(style(&h, "Standard").font, name);
}

#[test]
fn a_refused_oblique_angle_says_why() {
    let mut h = dialog(|_| {});
    let oblique = |h: &Harness<'static, CadApp>| h.get(by().role(Role::TextInput).label("Oblique Angle")).accesskit_node().value();
    assert_eq!(oblique(&h).as_deref(), Some("0"));
    h.get(by().role(Role::TextInput).label("Oblique Angle")).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.get(by().role(Role::TextInput).label("Oblique Angle")).type_text("90");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get_by_label("The oblique angle must be between -85 and 85 degrees.");
    assert!(!enabled(&h, "Apply"));
}

#[test]
fn leaving_edits_asks_first() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    type_into(&mut h, "0", "12");
    click(&mut h, "Notes");
    h.get_by_label("The style Standard has been modified. Do you want to save your changes?");
    click(&mut h, "Cancel");
    assert!(enabled(&h, "Apply"), "still editing Standard");
    click(&mut h, "Notes");
    click(&mut h, "No");
    assert_eq!(style(&h, "Standard").oblique, 0.0, "the edits were dropped");
    // Now Notes is chosen: an edit, then Close, then Yes saves it.
    check(&mut h, "Backwards");
    // Cmd+W asks too, and about a value still being typed.
    field(&h, "0.0000").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "0.0000").type_text("5");
    h.run_steps(2);
    let ctx = h.ctx.clone();
    menus::activate_native(h.state_mut(), &ctx, "close");
    h.run_steps(3);
    click(&mut h, "Cancel");
    assert!(enabled(&h, "Apply"), "still editing Notes");
    click(&mut h, "Close Text Style");
    click(&mut h, "Yes");
    assert!(style(&h, "Notes").backwards);
    assert_eq!(style(&h, "Notes").height, 5.0);
    assert!(h.state().ui.dialog.is_none(), "closed");
}

#[test]
fn switching_drawings_discards_pending_edits() {
    let mut h = dialog(|_| {});
    type_into(&mut h, "0.0000", "5");
    assert!(enabled(&h, "Apply"));
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(4);
    assert!(enabled(&h, "Apply"), "a no-op switch must keep the edits");
    h.state_mut().run("new", json!({})).unwrap();
    h.run_steps(4);
    assert!(!enabled(&h, "Apply"));
    assert_eq!(style(&h, "Standard").height, 0.0);

    // A focused field has its own text buffer, which must not cross a drawing switch either.
    field(&h, "0.0000").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "0.0000").type_text("7");
    h.run_steps(2);
    let uid = h.state().session.state().unwrap().uid;
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(4);
    assert_ne!(h.state().session.state().unwrap().uid, uid, "another drawing is active");
    assert!(!enabled(&h, "Apply"));
    assert_eq!(style(&h, "Standard").height, 0.0);
    // The new drawing's field shows its own height, not the 7 typed in the other drawing
    field(&h, "0.0000");
    assert!(h.query(by().value("7").role(Role::TextInput)).is_none(), "the typed 7 did not cross the switch");
    click(&mut h, "Close Text Style");
    assert!(h.state().ui.dialog.is_none());
}

#[test]
fn clicking_new_stages_the_height_field_before_navigation() {
    let mut h = dialog(|_| {});
    field(&h, "0.0000").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "0.0000").type_text("5");
    h.run_steps(2);
    click(&mut h, "New...");
    h.get_by_label("The style Standard has been modified. Do you want to save your changes?");
    click(&mut h, "Cancel");
    assert!(enabled(&h, "Apply"));
    click(&mut h, "Apply");
    assert_eq!(style(&h, "Standard").height, 5.0);
}

#[test]
fn selecting_another_style_stages_the_height_field_before_navigation() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    field(&h, "0.0000").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "0.0000").type_text("5");
    h.run_steps(2);
    click(&mut h, "Notes");
    h.get_by_label("The style Standard has been modified. Do you want to save your changes?");
    click(&mut h, "Yes");
    assert_eq!(style(&h, "Standard").height, 5.0);
    assert_eq!(style(&h, "Notes").height, 0.0);
}

#[test]
fn annotative_styles_have_a_paper_height() {
    let mut h = dialog(|_| {});
    h.get_by_label("Height");
    check(&mut h, "Annotative");
    h.get_by_label("Paper Text Height");
    type_into(&mut h, "0.0000", "0.125");
    click(&mut h, "Apply");
    let st = style(&h, "Standard");
    assert!(st.annotative);
    assert_eq!(st.height, 0.125);
}

#[test]
fn new_copies_the_chosen_style() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "widthFactor": 0.75, "current": false })).unwrap();
    });
    click(&mut h, "Notes");
    click(&mut h, "New...");
    field(&h, "style1");
    click(&mut h, "OK");
    let st = style(&h, "style1");
    assert_eq!(st.width_factor, 0.75);
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Standard", "not made current");
    // A name in use can't be taken.
    click(&mut h, "New...");
    type_into(&mut h, "style2", "Notes");
    h.get_by_label("A text style with this name already exists.");
    assert!(!enabled(&h, "OK"));
    click(&mut h, "Cancel");
}

#[test]
fn a_rename_keeps_the_edits_waiting_for_apply() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    click(&mut h, "Spare");
    check(&mut h, "Backwards");
    click_menu_item(&mut h, "Spare", "Rename");
    type_into(&mut h, "Spare", "Extra");
    // The edit stays with the style under its new name; undone, nothing waits for Apply.
    assert!(enabled(&h, "Apply"));
    check(&mut h, "Backwards");
    assert!(!enabled(&h, "Apply"));
}

#[test]
fn set_current_rename_and_delete() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
        app.run("style", json!({ "name": "Unused", "current": false })).unwrap();
        // New text takes the current style.
        app.run("style", json!({ "name": "Used" })).unwrap();
        app.run("text", json!({ "at": [0, 0], "text": "x", "height": 1 })).unwrap();
        app.run("style.current", json!({ "name": "Standard" })).unwrap();
    });
    // Standard, the current style and styles in use can't be deleted.
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Used");
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Spare");
    click(&mut h, "Set Current");
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Spare");
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Standard");
    assert!(!enabled(&h, "Delete"));
    h.state_mut().run("style.current", json!({ "name": "Standard" })).unwrap();
    h.run_steps(3);
    click(&mut h, "Spare");
    click_menu_item(&mut h, "Spare", "Rename");
    type_into(&mut h, "Spare", "Extra");
    assert!(h.state().session.doc().unwrap().text_style("Extra").is_some());
    // A name in use isn't offered: Extra keeps its name and stays chosen.
    click_menu_item(&mut h, "Extra", "Rename");
    type_into(&mut h, "Extra", "Used");
    assert!(!enabled(&h, "OK"));
    assert!(h.state().session.doc().unwrap().text_style("Extra").is_some());
    click(&mut h, "Delete");
    assert!(h.state().session.doc().unwrap().text_style("Extra").is_none());
    // In use only lists the current style and the styles in use.
    h.get(by().role(Role::ComboBox).value("All styles")).click();
    h.run_steps(3);
    pick(&mut h, "Styles in use");
    assert!(h.query(by().label("Unused").role(Role::Button)).is_none());
    h.get(by().label("Used").role(Role::Button));
}

#[test]
fn fonts_are_picked_by_family_and_style() {
    cadcraft_fonts::ttf::register("cadcraft-dialog-test.ttf", font_with_names("CADCraft Dialog Test", "Regular"));
    cadcraft_fonts::ttf::register("cadcraft-dialog-test-bd.ttf", font_with_names("CADCraft Dialog Test", "Bold"));
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Missing", "font": "nowhere-to-be-found.ttf", "current": false })).unwrap();
    });
    h.get(by().role(Role::ComboBox).value(cadcraft_fonts::BUILTIN_FONT)).click();
    h.run_steps(3);
    search_font(&mut h, "dialog test");
    pick(&mut h, "CADCraft Dialog Test");
    h.get(by().role(Role::ComboBox).value("Regular")).click();
    h.run_steps(3);
    pick(&mut h, "Bold");
    click(&mut h, "Apply");
    assert_eq!(style(&h, "Standard").font, "cadcraft-dialog-test-bd.ttf");
    // A font that isn't installed is shown as such.
    click(&mut h, "Missing");
    h.get(by().role(Role::ComboBox).value("nowhere-to-be-found.ttf (not installed)"));
}

/// With `CADCRAFT_TEXTSTYLE_SHOTS=<directory>`, pictures of the dialog to look at.
#[test]
fn pictures_of_the_dialog() {
    let Some(directory) = std::env::var_os("CADCRAFT_TEXTSTYLE_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let setup = |app: &mut CadApp| {
        app.run("style", json!({ "name": "Annotations", "annotative": true, "height": 0.125, "current": false })).unwrap();
        app.run("style", json!({ "name": "Title", "font": "arial.ttf", "widthFactor": 0.8, "oblique": 15, "current": false })).unwrap();
    };
    let shots: [(&str, &[&str]); 3] = [("textstyle.png", &[]), ("textstyle-title.png", &["Title"]), ("textstyle-new.png", &["New..."])];
    for (name, clicks) in shots {
        let mut h = harness(setup, true);
        for c in clicks {
            click(&mut h, c);
        }
        h.run_steps(2);
        h.render().unwrap().save(directory.join(name)).unwrap();
    }
}

// ---------------------------------------------------------------------------
// Keyboard and focus: the steps below send key events only, with no pointer clicks and no
// accessibility focus actions, except where a test says so: Rename has no entry but the style
// list's context menu, so its Escape check and the filter set-up start with the pointer.
// ---------------------------------------------------------------------------

/// The focused control: the deepest focused node's role and label, skipping the window frames
/// egui itself reports as focused.
fn focus_role_and_name(h: &Harness<'static, CadApp>) -> Option<(Role, String)> {
    use egui_kittest::kittest::NodeT;
    fn walk(node: &egui_kittest::Node<'_>, found: &mut Option<(Role, String)>) {
        let n = node.accesskit_node();
        let role = n.role();
        if n.is_focused() && !matches!(role, Role::Window | Role::RootWebArea) {
            *found = Some((role, n.label().unwrap_or_default()));
        }
        for c in node.children() {
            walk(&c, found);
        }
    }
    let root = h.root();
    let mut found = None;
    walk(&root, &mut found);
    found
}

fn focus_name(h: &Harness<'static, CadApp>) -> Option<String> {
    focus_role_and_name(h).map(|(_, label)| label)
}

/// A key press as the window delivers it, in the app's desktop configuration.
fn tap(h: &mut Harness<'static, CadApp>, key: Key, modifiers: egui::Modifiers) {
    let events = &mut h.input_mut().events;
    events.push(egui::Event::ModifiersChanged(modifiers));
    for pressed in [true, false] {
        events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(2);
}

/// Tab moves the focus on, and reports where it landed.
fn tab(h: &mut Harness<'static, CadApp>) -> Option<String> {
    tap(h, Key::Tab, egui::Modifiers::NONE);
    focus_name(h)
}

fn shift_tab(h: &mut Harness<'static, CadApp>) -> Option<String> {
    tap(h, Key::Tab, egui::Modifiers::SHIFT);
    focus_name(h)
}

/// Tabs until the focused control is `label`, as a keyboard user would, with a bound so a control
/// that kept the focus for itself fails the test instead of hanging it.
fn tab_to(h: &mut Harness<'static, CadApp>, label: &str) {
    for _ in 0..120 {
        if focus_name(h).as_deref() == Some(label) {
            return;
        }
        assert!(tab(h).is_some(), "Tab found no control on its way to {label}");
    }
    panic!("Tab did not reach {label}: focus is {:?}", focus_name(h));
}

fn press(h: &mut Harness<'static, CadApp>, key: Key) {
    tap(h, key, egui::Modifiers::NONE);
    h.run_steps(2);
}

/// Types `text` into the focused field, replacing what it held.
fn retype(h: &mut Harness<'static, CadApp>, text: &str) {
    tap(h, Key::A, egui::Modifiers::COMMAND);
    h.input_mut().events.push(egui::Event::Text(text.into()));
    h.run_steps(2);
    press(h, Key::Enter);
}

/// The whole app, as the desktop runs it: menu bar, toolbars, command line and dialogs.
fn app_harness() -> Harness<'static, CadApp> {
    let app = CadApp::new(Session::new(), Services::default());
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

#[test]
fn the_keyboard_opens_the_panel_and_the_panel_takes_the_focus() {
    let mut h = app_harness();
    // Typed at the command line, as a person with no pointer would: nothing else has the keys.
    for ch in ["S", "T", "Y", "L", "E"] {
        h.input_mut().events.push(egui::Event::Text(ch.into()));
        h.run_steps(1);
    }
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert!(h.state().ui.docking.layout().contains(&cadcraft_ui_egui::docking::Panel::TextStyles));
    assert!(h.state().ui.dialog.is_none());
    // The keyboard reaches the chosen style in the native panel.
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the panel takes the focus, on the chosen style");
    // And the tree says what it is, so a screen reader can follow.
    assert_eq!(focus_role_and_name(&h), Some((Role::Button, "Standard".to_string())), "role, name and state");
    h.get(by().label("Text Style Manager").role(Role::Tab));
}

fn open_full_height_textstyle_panel(h: &mut Harness<'static, CadApp>) {
    for panel in ["layers", "properties"] {
        h.state_mut().run("ui.dock", json!({"operation":"close","panel":panel})).unwrap();
    }
    h.state_mut().run("ui.panel.textstyles", json!({})).unwrap();
    h.run_steps(4);
}

#[test]
fn textstyle_panel_keeps_focus_after_popup_and_drawing_switch() {
    let mut h = app_harness();
    open_full_height_textstyle_panel(&mut h);
    h.get(by().label("Font Name").role(Role::ComboBox)).focus();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert!(h.query_all(by().label("CADCraft Stroke").role(Role::ListBoxOption)).next().is_none());
    assert_eq!(focus_name(&h).as_deref(), Some("Font Name"));
    h.get(by().label("Height").role(Role::TextInput)).focus();
    h.run_steps(2);
    h.state_mut().session.new_drawing(true);
    h.run_steps(4);
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"));
}

#[test]
fn textstyle_panel_escape_cancels_rename_without_losing_the_draft() {
    let mut h = app_harness();
    h.state_mut().run("style", json!({"name":"Spare","current":false})).unwrap();
    open_full_height_textstyle_panel(&mut h);
    click(&mut h, "Spare");
    check(&mut h, "Upside down");
    // Focus the Rename button through the tree, as a keyboard user can.
    h.get(by().label("Rename").role(Role::Button)).focus();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert_eq!(focus_name(&h).as_deref(), Some("Name"));
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert!(h.query(by().label("Name").role(Role::TextInput)).is_none());
    assert!(enabled(&h, "Apply"));
    assert!(!style(&h, "Spare").upside_down);
    click(&mut h, "Apply");
    assert!(style(&h, "Spare").upside_down);
}

fn type_uncommitted(h: &mut Harness<'static, CadApp>, label: &str, value: &str) {
    h.get(by().label(label).role(Role::TextInput)).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.get(by().label(label).role(Role::TextInput)).type_text(value);
    h.run_steps(2);
    assert!(h.get(by().label(label).role(Role::TextInput)).is_focused());
}

fn hide_and_reopen_textstyle_panel(h: &mut Harness<'static, CadApp>) {
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    h.run_steps(3);
    assert!(h.query(by().label("Height").role(Role::TextInput)).is_none());
    h.state_mut().run("ui.panel.textstyles", json!({})).unwrap();
    h.run_steps(4);
}

#[test]
fn textstyle_panel_preserves_each_uncommitted_number_across_hiding() {
    let mut h = app_harness();
    open_full_height_textstyle_panel(&mut h);
    for (label, value) in [("Height", "2"), ("Width Factor", "0.8"), ("Oblique Angle", "15")] {
        let before = style(&h, "Standard");
        type_uncommitted(&mut h, label, value);
        assert!(!enabled(&h, "Apply"), "the text is still being edited");
        hide_and_reopen_textstyle_panel(&mut h);
        assert_eq!(style(&h, "Standard"), before, "hiding does not apply changes");
        assert!(enabled(&h, "Apply"), "the entry in {label} survives as a draft");
        click(&mut h, "Apply");
    }
    let saved = style(&h, "Standard");
    assert_eq!(saved.height, 2.0);
    assert_eq!(saved.width_factor, 0.8);
    assert!((saved.oblique.to_degrees() - 15.0).abs() < 1e-9);
}

#[test]
fn textstyle_panel_accepts_a_mixed_fraction_typed_key_by_key() {
    let mut h = app_harness();
    h.state_mut().run("setvar", json!({"name":"LUNITS","value":5})).unwrap();
    h.state_mut().run("style", json!({"name":"Standard","height":1.0})).unwrap();
    open_full_height_textstyle_panel(&mut h);
    // The first digit is already the displayed value. Keep the following space across frames.
    h.get(by().label("Height").role(Role::TextInput).value("1"));
    type_uncommitted(&mut h, "Height", "1");
    for ch in [" ", "1", "/", "2"] {
        h.input_mut().events.push(egui::Event::Text(ch.into()));
        h.run_steps(2);
    }
    h.get(by().label("Height").role(Role::TextInput).value("1 1/2"));
    press(&mut h, Key::Enter);
    assert_eq!(style(&h, "Standard").height, 1.0, "the edit still waits for Apply");
    assert!(enabled(&h, "Apply"));
    click(&mut h, "Apply");
    assert_eq!(style(&h, "Standard").height, 1.5);
}

#[test]
fn a_hidden_panel_forgets_its_draft_after_a_visit_to_another_drawing() {
    let mut h = app_harness();
    open_full_height_textstyle_panel(&mut h);
    type_uncommitted(&mut h, "Height", "2");
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    h.run_steps(3);
    h.state_mut().run("new", json!({})).unwrap();
    h.run_steps(3);
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(3);
    h.state_mut().run("ui.panel.textstyles", json!({})).unwrap();
    h.run_steps(4);
    assert!(!enabled(&h, "Apply"), "the draft belonged to the visit before the switch");
    assert_eq!(style(&h, "Standard").height, 0.0);
}

#[test]
fn textstyle_panel_validates_uncommitted_text_on_reopening() {
    let mut h = app_harness();
    open_full_height_textstyle_panel(&mut h);
    type_uncommitted(&mut h, "Width Factor", "0");
    hide_and_reopen_textstyle_panel(&mut h);
    h.get_by_label("The width factor must be above 0 and at most 100.");
    assert!(!enabled(&h, "Apply"));
    assert_eq!(style(&h, "Standard").width_factor, 1.0);
}

/// Every enabled control of the dialog, as (role, label).
fn dialog_controls(h: &Harness<'static, CadApp>) -> Vec<(Role, String)> {
    use egui_kittest::kittest::NodeT;
    fn walk(node: &egui_kittest::Node<'_>, out: &mut Vec<(Role, String)>) {
        let n = node.accesskit_node();
        let role = n.role();
        let control = matches!(role, Role::Button | Role::CheckBox | Role::ComboBox | Role::TextInput);
        if control && !n.is_disabled() && !n.is_hidden() {
            out.push((role, n.label().unwrap_or_default()));
        }
        for c in node.children() {
            walk(&c, out);
        }
    }
    let root = h.root();
    let mut out = Vec::new();
    walk(&root, &mut out);
    out
}

#[test]
fn tab_and_shift_tab_reach_every_control_without_a_trap() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    let first = focus_name(&h).expect("the chosen style holds the focus");
    assert_eq!(first, "Standard", "the dialog opens on the chosen style");
    // Tab walks the dialog in the order it appears, no control keeps the focus, and the walk comes
    // back to where it began.
    let mut order = vec![first.clone()];
    for _ in 0..80 {
        let before = focus_name(&h);
        let next = tab(&mut h).expect("Tab found a control");
        assert_ne!(Some(&next), before.as_ref(), "Tab moved the focus off {before:?}");
        if next == first {
            break;
        }
        order.push(next);
    }
    assert_eq!(focus_name(&h).as_deref(), Some(first.as_str()), "Tab comes back to the start; it walked {order:?}");
    // Every enabled control of the dialog is in the walk.
    let controls = dialog_controls(&h);
    assert!(controls.len() > 10, "the dialog has controls to reach: {controls:?}");
    for (role, label) in &controls {
        assert!(order.contains(label), "{role:?} {label:?} is reachable by Tab; the walk reached {order:?}");
    }
    // Shift+Tab goes back through the same controls in the opposite order.
    let mut back = Vec::new();
    for _ in 1..order.len() {
        back.push(shift_tab(&mut h).expect("Shift+Tab found a control"));
    }
    let mut expected = order[1..].to_vec();
    expected.reverse();
    assert_eq!(back, expected, "Shift+Tab walks the controls in the opposite order");
    // The style filter is named by the heading over it, so its name starts with its visible label,
    // and it carries the answer it shows.
    let filter = h.get(by().role(Role::ComboBox).label("Styles"));
    assert_eq!(filter.accesskit_node().value().as_deref(), Some("All styles"), "the filter shows its answer");
}

#[test]
fn the_keyboard_chooses_a_style_and_a_font_then_applies() {
    cadcraft_fonts::ttf::register("cadcraft-keyboard-test.ttf", font_with_names("CADCraft Keyboard Test", "Regular"));
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"));
    // Pick Notes: Tab moves to it, Enter chooses it.
    assert_eq!(tab(&mut h).as_deref(), Some("Notes"));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "still open");
    // The chosen style is the selected one in the tree.
    let notes = h.get(by().label("Notes").role(Role::Button));
    assert_eq!(notes.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True), "Notes is chosen");
    // The font by keyboard: the family list opens from the keys, and Enter takes the family.
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    search_font(&mut h, "Keyboard Test");
    h.get(by().label("CADCraft Keyboard Test").role(Role::ListBoxOption));
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert_eq!(focus_name(&h).as_deref(), Some("Font Name"), "choosing a family gives the focus back to the font box");
    // Apply from the keys.
    tab_to(&mut h, "Apply");
    press(&mut h, Key::Enter);
    assert_eq!(style(&h, "Notes").font, "cadcraft-keyboard-test.ttf", "the font was applied to the chosen style");
    assert!(!enabled(&h, "Apply"), "nothing waits for Apply any more");
    assert_eq!(focus_name(&h).as_deref(), Some("Notes"), "Apply disabled itself, and the focus went to the chosen style");
}

#[test]
fn set_current_and_delete_by_the_keyboard_keep_the_focus_in_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    let current = |h: &Harness<'static, CadApp>| h.state().session.doc().unwrap().header.str("TEXTSTYLE", "");
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    tab_to(&mut h, "Set Current");
    press(&mut h, Key::Enter);
    assert_eq!(current(&h), "Spare");
    assert_eq!(focus_name(&h).as_deref(), Some("Spare"), "Set Current disabled itself, and the focus went to the chosen style");
    // Back to Standard, so that Spare can be deleted.
    tab_to(&mut h, "Standard");
    press(&mut h, Key::Enter);
    tab_to(&mut h, "Set Current");
    press(&mut h, Key::Enter);
    assert_eq!(current(&h), "Standard");
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    tab_to(&mut h, "Delete");
    press(&mut h, Key::Enter);
    assert!(h.state().session.doc().unwrap().text_style("Spare").is_none(), "Spare is deleted");
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the focus is on the style the dialog falls back to");
}

#[test]
fn delete_from_the_context_menu_by_the_keyboard_keeps_the_focus_in_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    // The menu opens with the pointer; its Delete entry takes the focus and Enter chooses it.
    // The menu's own entry, beside the dialog's Delete button: never the button standing in for it
    let entry = open_menu(&mut h, "Spare", "Delete");
    menu_entry(&h, "Delete", entry).focus();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert!(h.state().session.doc().unwrap().text_style("Spare").is_none(), "Spare is deleted");
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the focus is on the style the dialog falls back to");
}

#[test]
fn a_menu_choice_that_turns_off_the_control_last_focused_leaves_the_focus_in_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    // The main Set Current button has the focus; the menu's Set Current turns that button off.
    tab_to(&mut h, "Set Current");
    open_menu(&mut h, "Spare", "Set Current");
    // The pointer opened the menu. Home selects its first command for the keyboard.
    press(&mut h, Key::Home);
    assert_eq!(focus_role_and_name(&h), Some((Role::MenuItem, "Set Current".to_owned())));
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Spare", "the menu made Spare current");
    assert!(focus_name(&h).is_some(), "the focus is on a control of the dialog, not nowhere");
}

#[test]
fn a_filter_choice_that_hides_the_last_focused_row_leaves_the_focus_in_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    tab_to(&mut h, "Spare");
    h.get(by().role(Role::ComboBox).label("Styles")).click();
    h.run_steps(3);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert!(h.query_all(by().label("Spare").role(Role::Button)).next().is_none(), "the filter hides Spare");
    assert!(focus_name(&h).is_some(), "the focus is on a control of the dialog, not nowhere");
}

#[test]
fn the_keyboard_answers_the_unsaved_changes_prompt() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
    });
    // An edit that waits for Apply, made from the keys.
    tab_to(&mut h, "Height");
    retype(&mut h, "12");
    assert!(enabled(&h, "Apply"), "the height waits for Apply");
    // Choosing another style asks first.
    tab_to(&mut h, "Notes");
    press(&mut h, Key::Enter);
    h.get(by().label("The style Standard has been modified. Do you want to save your changes?"));
    assert_eq!(focus_name(&h).as_deref(), Some("Yes"), "the prompt takes the focus");
    // Every answer is reachable, and the answer chosen is the one used.
    assert_eq!(tab(&mut h).as_deref(), Some("No"));
    assert_eq!(tab(&mut h).as_deref(), Some("Cancel"));
    assert_eq!(shift_tab(&mut h).as_deref(), Some("No"));
    press(&mut h, Key::Enter);
    assert!(h.state().ui.dialog.is_some(), "No drops the edits and stays in the dialog");
    assert_eq!(style(&h, "Standard").height, 0.0, "the edits were dropped");
    assert_eq!(h.state().session.doc().unwrap().header.str("TEXTSTYLE", ""), "Standard", "the style didn't change");
    // Escape on the prompt cancels it rather than dropping the edits.
    tab_to(&mut h, "Height");
    retype(&mut h, "9");
    tab_to(&mut h, "Standard");
    press(&mut h, Key::Enter);
    h.get_by_label("The style Notes has been modified. Do you want to save your changes?");
    press(&mut h, Key::Escape);
    assert!(h.query_by_label("The style Notes has been modified. Do you want to save your changes?").is_none(), "Escape answers Cancel");
    assert!(enabled(&h, "Apply"), "the edits are kept");
    assert!(h.query_by_label("The style Notes has been modified. Do you want to save your changes?").is_none());
    // And asking again, then answering No, leaves the edits behind.
    tab_to(&mut h, "Standard");
    press(&mut h, Key::Enter);
    assert_eq!(focus_name(&h).as_deref(), Some("Yes"), "the prompt takes the focus again");
    assert_eq!(tab(&mut h).as_deref(), Some("No"));
    assert_eq!(tab(&mut h).as_deref(), Some("Cancel"));
    assert_eq!(shift_tab(&mut h).as_deref(), Some("No"), "Shift+Tab goes back through the prompt");
    press(&mut h, Key::Enter);
    assert_eq!(style(&h, "Notes").height, 0.0, "No dropped the edits");
}

#[test]
fn escape_cancels_the_innermost_thing_before_it_closes_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    // The font list: Escape closes the list, not the dialog.
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    press(&mut h, Key::Escape);
    assert!(h.query_all(by().label("CADCraft Stroke").role(Role::ListBoxOption)).next().is_none(), "Escape closes the font list");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "and the dialog stays open");
    assert_eq!(focus_name(&h).as_deref(), Some("Font Name"), "the focus returns to the font box");
    // The New page: Escape goes back to the styles, as its Cancel button does.
    tab_to(&mut h, "New...");
    press(&mut h, Key::Enter);
    h.get(by().label("Style Name").role(Role::TextInput));
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "Escape leaves only the New page");
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the styles page takes the focus again");
    // A rename, by the keyboard: Escape drops it and keeps the name.
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    tab_to(&mut h, "Rename");
    press(&mut h, Key::Enter);
    assert_eq!(focus_name(&h).as_deref(), Some("Name"), "the rename field takes the focus");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "Escape leaves only the rename");
    assert!(h.query_all(by().label("Name").role(Role::TextInput)).next().is_none(), "the rename field is gone");
    assert!(h.state().session.doc().unwrap().text_style("Spare").is_some(), "the name is kept");
    assert_eq!(focus_name(&h).as_deref(), Some("Spare"), "the focus returns to the styles");
    // With nothing left to cancel, Escape closes the dialog.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None);
}

#[test]
fn escape_closes_the_fallback_dialog_and_gives_the_focus_back() {
    let mut h = app_harness();
    let before = h.ctx.memory(|memory| memory.focused());
    assert!(before.is_some(), "the drawing holds the focus before the dialog opens");
    // STYLE now opens the native panel. Exercise the fallback dialog itself.
    h.state_mut().ui.dialog = Some("textstyle".into());
    h.run_steps(4);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"));
    assert_ne!(h.ctx.memory(|memory| memory.focused()), before, "the dialog took the focus");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None, "Escape closes the dialog");
    assert_eq!(h.ctx.memory(|memory| memory.focused()), before, "the focus is back where it was");
    // The keys go where they did before the dialog: the drawing passes them to the command line.
    for ch in ["C", "I", "R", "C", "L", "E"] {
        h.input_mut().events.push(egui::Event::Text(ch.into()));
        h.run_steps(1);
    }
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert_eq!(h.state().session.running.as_ref().map(|c| c.id.as_str()), Some("circle"), "keys reach the command line again");
}

#[test]
fn a_second_escape_after_a_closed_font_list_closes_the_dialog() {
    let mut h = dialog(|_| {});
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "the first Escape closes only the list");
    // No Tab and no pointer in between: the focus is where the dialog's Escape finds it.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None, "the second Escape closes the dialog");
}

#[test]
fn rename_is_reachable_by_the_keyboard_and_returns_the_focus() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    tab_to(&mut h, "Spare");
    press(&mut h, Key::Enter);
    tab_to(&mut h, "Rename");
    press(&mut h, Key::Enter);
    assert_eq!(focus_name(&h).as_deref(), Some("Name"), "the rename field takes the focus");
    retype(&mut h, "Renamed");
    assert!(h.state().session.doc().unwrap().text_style("Renamed").is_some(), "the style has its new name");
    assert!(h.state().session.doc().unwrap().text_style("Spare").is_none(), "and not the old one");
    assert_eq!(focus_name(&h).as_deref(), Some("Renamed"), "the focus is back on the styles, on the renamed one");
}

#[test]
fn a_choice_by_the_keyboard_closes_the_style_filter_list_and_keeps_the_focus() {
    let mut h = dialog(|_| {});
    tab_to(&mut h, "Styles");
    press(&mut h, Key::Enter);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert!(h.query_all(by().label("Styles in use").role(Role::ListBoxOption)).next().is_none(), "the list closed");
    assert_eq!(focus_name(&h).as_deref(), Some("Styles"), "the focus is on the filter box");
    assert_eq!(h.get(by().role(Role::ComboBox).label("Styles")).accesskit_node().value().as_deref(), Some("Styles in use"));
    // And the dialog still has the keys: the next Escape closes it.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None);
}

#[test]
fn escape_in_an_editor_over_the_drawing_is_not_the_dialogs() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
            // An editor drawn over the drawing, as the in-place text editor is.
            egui::Area::new(egui::Id::unique("editor over the drawing")).order(egui::Order::Foreground).fixed_pos(egui::pos2(500.0, 450.0)).show(
                ui.ctx(),
                |ui| {
                    let caption = ui.label("Editor field");
                    let mut text = String::new();
                    ui.add(egui::TextEdit::singleline(&mut text)).labelled_by(caption.id);
                },
            );
        },
        app,
    );
    h.run_steps(4);
    // The focus moves to the editor with no list or menu open (set up through the accessibility
    // tree, as a screen reader would).
    h.get(by().label("Editor field").role(Role::TextInput)).focus();
    h.run_steps(3);
    assert_eq!(focus_name(&h).as_deref(), Some("Editor field"));
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "the Escape was the editor's, not the dialog's");
}

#[test]
fn a_click_on_another_window_while_a_list_is_open_takes_the_keys_from_the_dialog() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
            egui::Window::new("Other window").fixed_pos(egui::pos2(760.0, 450.0)).show(ui.ctx(), |ui| {
                ui.label("Nothing to focus here");
            });
        },
        app,
    );
    h.run_steps(4);
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    // A click on the other window's title bar closes the list.
    let other = h.get(by().label("Other window").role(Role::Window)).rect();
    let click = other.left_top() + vec2(30.0, 8.0);
    h.input_mut().events.push(egui::Event::PointerMoved(click));
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
    assert!(h.query_all(by().label("CADCraft Stroke").role(Role::ListBoxOption)).next().is_none(), "the click closed the list");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "the person went to the other window: its Escape is not the dialog's");
}

#[test]
fn a_click_on_an_editor_over_the_drawing_while_a_list_is_open_takes_the_keys_from_the_dialog() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
            egui::Area::new(egui::Id::unique("editor over the drawing")).order(egui::Order::Foreground).fixed_pos(egui::pos2(500.0, 450.0)).show(
                ui.ctx(),
                |ui| {
                    let caption = ui.label("Editor field");
                    let mut text = String::new();
                    ui.add(egui::TextEdit::singleline(&mut text)).labelled_by(caption.id);
                },
            );
        },
        app,
    );
    h.run_steps(4);
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    // A click on the editor closes the list and gives the editor the focus.
    let click = h.get(by().label("Editor field").role(Role::TextInput)).rect().center();
    h.input_mut().events.push(egui::Event::PointerMoved(click));
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(4);
    assert!(h.query_all(by().label("CADCraft Stroke").role(Role::ListBoxOption)).next().is_none(), "the click closed the list");
    assert_eq!(focus_name(&h).as_deref(), Some("Editor field"), "the editor has the focus");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "the Escape was the editor's, not the dialog's");
}

#[test]
fn a_click_on_a_window_over_the_dialog_takes_the_keys_from_it() {
    let at = std::rc::Rc::new(std::cell::Cell::new(None::<egui::Pos2>));
    let seen = at.clone();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        move |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
            if let Some(pos) = seen.get() {
                egui::Window::new("Other window").fixed_pos(pos).show(ui.ctx(), |ui| {
                    ui.label("Nothing to focus here");
                });
            }
        },
        app,
    );
    h.run_steps(4);
    // The other window opens over the middle of the dialog, so a click on it is inside the dialog's area.
    let area = h.get(by().label("Text Style").role(Role::Dialog)).rect();
    at.set(Some(area.center() - vec2(60.0, 40.0)));
    h.run_steps(4);
    let other = h.get(by().label("Other window").role(Role::Window)).rect();
    let click = other.left_top() + vec2(40.0, 8.0);
    assert!(area.contains(click), "the click lands inside the dialog's area: {click:?} in {area:?}");
    h.input_mut().events.push(egui::Event::PointerMoved(click));
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "the click was on the other window: its Escape is not the dialog's");
}

#[test]
fn an_annotative_style_row_says_so_in_its_name() {
    let h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "annotative": true, "current": false })).unwrap();
    });
    // The painted mark is in the name, which starts with the visible style name; the others keep theirs.
    h.get(by().label("Spare (annotative)").role(Role::Button));
    h.get(by().label("Standard").role(Role::Button));
}

#[test]
fn escape_after_a_closed_context_menu_closes_the_dialog() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    // The context menu is the pointer's way to Set Current, Rename and Delete.
    h.get(by().label("Spare").role(Role::Button)).click_secondary();
    h.run_steps(3);
    h.get(by().label("Rename").role(Role::MenuItem));
    h.get(by().label("Rename").role(Role::Button));
    press(&mut h, Key::Escape);
    assert!(h.query(by().label("Rename").role(Role::MenuItem)).is_none(), "Escape closes the menu");
    h.get(by().label("Rename").role(Role::Button));
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "and leaves the dialog open");
    // The focus is nowhere now, and the next Escape still reaches the dialog.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None, "the second Escape closes the dialog");
}

#[test]
fn a_font_list_closed_while_another_window_has_the_focus_does_not_take_it_back() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
            egui::Window::new("Other window").show(ui.ctx(), |ui| {
                let caption = ui.label("Other field");
                let mut text = String::new();
                ui.add(egui::TextEdit::singleline(&mut text)).labelled_by(caption.id);
            });
        },
        app,
    );
    h.run_steps(4);
    tab_to(&mut h, "Font Name");
    press(&mut h, Key::Enter);
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    h.run_steps(3);
    assert_eq!(focus_name(&h).as_deref(), Some("Search fonts"));
    // The focus moves to the other window while the list stays open (set up through the
    // accessibility tree, as a screen reader would).
    h.get(by().label("Other field").role(Role::TextInput)).focus();
    h.run_steps(3);
    assert_eq!(focus_name(&h).as_deref(), Some("Other field"));
    h.get(by().label("CADCraft Stroke").role(Role::ListBoxOption));
    press(&mut h, Key::Escape);
    assert!(h.query_all(by().label("CADCraft Stroke").role(Role::ListBoxOption)).next().is_none(), "Escape closes the list");
    // Escape clears the focus or leaves it with the other window; no control of the dialog may take it.
    assert!(
        matches!(focus_name(&h).as_deref(), None | Some("Other field")),
        "the dialog did not take the focus from the other window: {:?}",
        focus_name(&h)
    );
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"), "and the Escape was not the dialog's");
}

#[test]
fn escape_meant_for_a_command_in_the_drawing_leaves_an_open_panel_alone() {
    use cadcraft_ui_egui::docking::Panel;
    let mut h = app_harness();
    h.state_mut().run("ui.panel.textstyles", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.docking.layout().contains(&Panel::TextStyles));
    // The person goes on with the drawing while the panel stays open.
    let at = h.state().canvas.rect.unwrap().center();
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
    assert!(h.state_mut().cmdline("LINE").is_none(), "LINE starts");
    h.run_steps(2);
    assert!(h.state().session.running.is_some(), "LINE waits for its first point");
    press(&mut h, Key::Escape);
    assert!(h.state().ui.docking.layout().contains(&Panel::TextStyles), "Escape was for the command, not for the panel");
    assert!(h.state().session.running.is_none(), "the command took the Escape");
}

#[test]
fn a_dialog_that_opens_again_takes_the_focus_again() {
    let mut h = dialog(|_| {});
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"));
    // Closed by a route other than its own buttons, as when another dialog replaces it.
    h.state_mut().ui.dialog = None;
    h.run_steps(3);
    assert_eq!(focus_name(&h), None, "nothing of the dialog is left to hold the focus");
    h.state_mut().ui.dialog = Some("textstyle".into());
    h.run_steps(4);
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the reopened dialog takes the focus");
}

#[test]
fn switching_the_drawing_keeps_the_focus_in_the_dialog() {
    let mut h = dialog(|_| {});
    tab_to(&mut h, "Height");
    // The Height field belongs to the drawing it was made for: it is gone after the switch.
    h.state_mut().session.new_drawing(true);
    h.run_steps(4);
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the dialog puts the focus on the styles");
}

#[test]
fn a_chosen_style_hidden_by_the_filter_still_leaves_the_dialog_a_focus() {
    let mut h = dialog(|app| {
        app.run("style", json!({ "name": "Spare", "current": false })).unwrap();
    });
    // Spare is chosen, then the filter to the styles in use hides it. This part uses the pointer.
    click(&mut h, "Spare");
    h.get(by().role(Role::ComboBox).label("Styles")).click();
    h.run_steps(3);
    pick(&mut h, "Styles in use");
    assert!(h.query_all(by().label("Spare").role(Role::Button)).next().is_none(), "the filter hides Spare");
    // Closed and opened again, the dialog still takes the focus: on the first style it shows.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ui.dialog, None);
    h.state_mut().ui.dialog = Some("textstyle".into());
    h.run_steps(4);
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the focus falls on the first style shown");
}

/// With `CADCRAFT_TEXTSTYLE_SHOTS=<directory>`, the dialog's picture and the accessibility tree of
/// the same state, to read together as the accessibility standard asks. The state is the app's own
/// synthetic sample drawing with the fallback dialog open, so neither file needs a
/// user's drawing. Pictures and trees are evidence, not committed.
#[test]
fn the_dialog_picture_and_its_accessibility_tree() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("ui.sample", json!({})).unwrap();
    app.ui.dialog = Some("textstyle".into());
    let mut h = window().build_ui_state(
        move |ui, app: &mut CadApp| {
            cadcraft_ui_egui::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    assert_eq!(focus_name(&h).as_deref(), Some("Standard"), "the dialog opened on the sample and took the focus");
    h.get(by().role(Role::Image).label("Preview"));
    let Some(directory) = std::env::var_os("CADCRAFT_TEXTSTYLE_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let mut h = harness(
        |app| {
            app.run("ui.sample", json!({})).unwrap();
        },
        true,
    );
    h.run_steps(2);
    h.render().unwrap().save(directory.join("textstyle-sample.png")).unwrap();
    let mut tree = String::new();
    {
        use egui_kittest::kittest::NodeT;
        fn walk(node: &egui_kittest::Node<'_>, depth: usize, out: &mut String) {
            let n = node.accesskit_node();
            let label = n.label().unwrap_or_default();
            let value = n.value().unwrap_or_default();
            let states: Vec<&str> = [
                n.is_focused().then_some("focused"),
                n.is_disabled().then_some("disabled"),
                n.is_selected().and_then(|s| s.then_some("selected")),
                (n.toggled() == Some(egui::accesskit::Toggled::True)).then_some("checked"),
            ]
            .into_iter()
            .flatten()
            .collect();
            let role = format!("{:?}", n.role());
            out.push_str(&format!("{}{role} name={label:?} value={value:?} {}\n", "  ".repeat(depth), states.join(",")));
            for c in node.children() {
                walk(&c, depth + 1, out);
            }
        }
        let root = h.root();
        walk(&root, 0, &mut tree);
    }
    std::fs::write(directory.join("textstyle-sample-tree.txt"), tree).unwrap();
}
