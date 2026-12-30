//! Double-clicking an MTEXT opens the in-place text editor on it with its contents (TEXTEDIT), as
//! in AutoCAD; Ctrl+Enter keeps what was typed.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

use crate::textstyle_dialog::names::font_with_names;

fn harness() -> (Harness<'static, CadApp>, Handle) {
    let mut app = CadApp::new(Session::new(), Services::default());
    let r = app.run("mtext", json!({ "at": [0, 5], "text": "hello", "height": 1 })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let mut harness = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(5);
    harness.state_mut().session.execute("view.set", &json!({ "center": [2, 4], "height": 20 })).unwrap();
    harness.state_mut().canvas.zoom_pending = false;
    harness.run_steps(3);
    (harness, h)
}

fn contents(h: &Harness<'_, CadApp>, m: Handle) -> String {
    match &h.state().session.doc().unwrap().entity(m).unwrap().kind {
        EntityKind::MText(x) => x.contents.clone(),
        _ => panic!("not an mtext"),
    }
}

/// Double-clicks the text.
fn open_editor(h: &mut Harness<'static, CadApp>) {
    let pos: Pos2 = h.state().canvas.xf.unwrap().to_screen(Vec2::new(0.5, 4.5));
    click_at(h, pos, 2);
}

/// `times` clicks at `pos`, each press and release in a pass of its own, as a mouse sends them.
fn click_at(h: &mut Harness<'static, CadApp>, pos: Pos2, times: usize) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..times {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

#[test]
fn double_clicking_mtext_opens_the_editor() {
    let (mut h, m) = harness();
    open_editor(&mut h);
    let s = &h.state().session;
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("textedit"));
    assert_eq!(s.editing_mtext().map(|t| t.contents), Some("hello".to_string()), "the editor has the text");
    h.event(Event::Text("!".into()));
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), "hello!");
    assert!(h.state().session.editing_mtext().is_none(), "the editor closed");
}

/// The editor's font list offers the installed fonts and finds one by typing part of its name.
/// Esc in the list closes the list; the editor and its text stay (#4140).
#[test]
fn the_font_list_offers_the_installed_fonts() {
    cadcraft_fonts::ttf::register("cadcraft-mtext-list.ttf", font_with_names("CADCraft MTEXT List", "Regular"));
    let (mut h, m) = harness();
    open_editor(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    let search = |h: &mut Harness<'static, CadApp>, text: &str| {
        h.get(by().label("Font").role(Role::ComboBox)).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::TextInput, "Search fonts").focus();
        h.run_steps(2);
        h.get_by_role_and_label(Role::TextInput, "Search fonts").type_text(text);
        h.run_steps(3);
    };
    search(&mut h, "no font is called this");
    assert!(h.query_by_label_contains("CADCraft MTEXT List").is_none());
    h.key_press(Key::Escape);
    h.run_steps(5);
    assert!(craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "the list closed");
    assert!(h.query(by().label("Search fonts")).is_none(), "the search field is gone");
    assert!(h.state().session.editing_mtext().is_some(), "the editor is still open");
    search(&mut h, "mtext LIST");
    let family = h.get(by().label_contains("CADCraft MTEXT List").role(Role::ListBoxOption)).rect().center();
    click_at(&mut h, family, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), r"{\fCADCraft MTEXT List|b0|i0;hello}");
}

/// Opens the font list, which puts the keyboard in its search field.
fn open_fonts(h: &mut Harness<'static, CadApp>) {
    h.get(by().label("Font").role(Role::ComboBox)).click();
    h.run_steps(3);
}

/// Enter in the search field takes the first font found: it is no line break in the text, which
/// stays selected for the next button and gets the keyboard back (#4140).
#[test]
fn a_font_is_chosen_by_keyboard() {
    cadcraft_fonts::ttf::register("cadcraft-mtext-keys.ttf", font_with_names("CADCraft MTEXT Keys", "Regular"));
    let (mut h, m) = harness();
    open_editor(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    open_fonts(&mut h);
    assert!(h.get_by_role_and_label(Role::TextInput, "Search fonts").is_focused());
    h.event(Event::Text("mtext keys".into()));
    h.run_steps(2);
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Search fonts").value().as_deref(), Some("mtext keys"));
    h.key_press(Key::Enter);
    h.run_steps(3);
    let italic = h.get_by_role_and_label(Role::Button, "Italic").rect().center();
    click_at(&mut h, italic, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), r"{\fCADCraft MTEXT Keys|b0|i1;hello}");
}

/// While the editor is open what is typed goes to its text, also after a list is closed, a button
/// is clicked or the drawing is, and never to the command line, where a line replaces the text.
#[test]
fn the_editor_keeps_the_keyboard() {
    let leave: [(&str, fn(&mut Harness<'static, CadApp>)); 5] = [
        ("Esc in the font list", |h| {
            open_fonts(h);
            h.key_press(Key::Escape);
        }),
        ("Esc in the colour menu", |h| {
            h.get_by_role_and_label(Role::Button, "Text color").click();
            h.run_steps(3);
            h.key_press(Key::Escape);
        }),
        ("the Center button", |h| {
            let at = h.get_by_role_and_label(Role::Button, "Center").rect().center();
            click_at(h, at, 1);
        }),
        ("a click in the drawing", |h| {
            let at: Pos2 = h.state().canvas.xf.unwrap().to_screen(Vec2::new(-8.0, 9.0));
            click_at(h, at, 1);
        }),
        ("panning with the middle button", |h| {
            let at: Pos2 = h.state().canvas.xf.unwrap().to_screen(Vec2::new(-8.0, 9.0));
            let to = at + vec2(60.0, 40.0);
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
            for e in [Event::PointerMoved(at), button(at, true), Event::PointerMoved(to), button(to, false)] {
                h.event(e);
                h.run_steps(1);
            }
        }),
    ];
    for (name, leave) in leave {
        let (mut h, m) = harness();
        open_editor(&mut h);
        h.event(Event::Text("X".into()));
        h.run_steps(2);
        leave(&mut h);
        h.run_steps(3);
        assert!(h.state().session.editing_mtext().is_some(), "{name}: the editor is open");
        h.event(Event::Text("Y".into()));
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        h.run_steps(3);
        assert!(contents(&h, m).ends_with("helloXY"), "{name}: {}", contents(&h, m));
    }
}

#[test]
fn the_font_list_offers_a_missing_current_font_for_mixed_selections() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let r = app.run("mtext", json!({ "at": [0, 5], "text": r"{\fMissingTestFont|b0|i0;hi}{\fOtherFont|b0|i0; there}", "height": 1 })).unwrap();
    let m = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.state_mut().session.execute("view.set", &json!({ "center": [2, 4], "height": 20 })).unwrap();
    h.state_mut().canvas.zoom_pending = false;
    h.run_steps(3);
    open_editor(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    open_fonts(&mut h);
    let option = h.get(by().label_contains("MissingTestFont").role(Role::ListBoxOption)).rect().center();
    click_at(&mut h, option, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), r"{\fMissingTestFont|b0|i0;hi there}");
}

#[test]
fn enter_in_font_list_without_typing_or_arrows_preserves_multi_font_text() {
    cadcraft_fonts::ttf::register("cadcraft-two-a.ttf", font_with_names("CADCraft Two A", "Regular"));
    cadcraft_fonts::ttf::register("cadcraft-two-b.ttf", font_with_names("CADCraft Two B", "Regular"));
    let initial = r"{\fCADCraft Two A|b0|i0;hi}{\fCADCraft Two B|b0|i0; there}";
    let mut app = CadApp::new(Session::new(), Services::default());
    let r = app.run("mtext", json!({ "at": [0, 5], "text": initial, "height": 1 })).unwrap();
    let m = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.state_mut().session.execute("view.set", &json!({ "center": [2, 4], "height": 20 })).unwrap();
    h.state_mut().canvas.zoom_pending = false;
    h.run_steps(3);

    open_editor(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    open_fonts(&mut h);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "Enter closes the font list");
    assert!(h.query(by().label("Search fonts")).is_none(), "search field closes with the list");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), initial, "Enter without typing or arrowing keeps both fonts intact");

    // Plain text also stays without an inline font override, while arrowing then pressing Enter applies the chosen font.
    let (mut h2, m2) = harness();
    open_editor(&mut h2);
    h2.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h2.run_steps(2);
    open_fonts(&mut h2);
    h2.key_press(Key::Enter);
    h2.run_steps(4);
    h2.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h2.run_steps(3);
    assert_eq!(contents(&h2, m2), "hello", "Enter without typing or arrowing writes no inline font into plain text");

    open_editor(&mut h2);
    h2.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h2.run_steps(2);
    open_fonts(&mut h2);
    h2.key_press(Key::ArrowDown);
    h2.run_steps(2);
    h2.key_press(Key::Enter);
    h2.run_steps(4);
    h2.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h2.run_steps(3);
    assert!(contents(&h2, m2).starts_with(r"{\f"), "Enter after pressing Down applies the highlighted font: {}", contents(&h2, m2));
}

#[test]
fn font_search_prioritizes_whole_text_match_over_word_matches() {
    cadcraft_fonts::ttf::register("cadcraft-probe-a.ttf", font_with_names("CADCraft Probe A", "Regular"));
    cadcraft_fonts::ttf::register("cadcraft-probe-b.ttf", font_with_names("CADCraft Probe B", "Regular"));
    let (mut h, m) = harness();
    open_editor(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    open_fonts(&mut h);
    h.event(Event::Text("Probe B".into()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(3);
    assert_eq!(contents(&h, m), r"{\fCADCraft Probe B|b0|i0;hello}");
}
