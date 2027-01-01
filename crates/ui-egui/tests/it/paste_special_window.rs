//! The Paste Special window: what it offers for what is on the clipboard, by keyboard, and that the
//! choice reaches the drawing.

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn picture() -> egui::ColorImage {
    egui::ColorImage::filled([4, 2], egui::Color32::RED)
}

fn harness() -> Harness<'static, CadApp> {
    harness_with(Services::default())
}

fn harness_with(services: Services) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), services);
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1300.0, 850.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

/// The command from the menu, and the window system's answer to the request for the clipboard.
fn open(h: &mut Harness<'_, CadApp>, answer: Event) {
    menus::activate(h.state_mut(), "pastespec");
    h.run_steps(2);
    assert!(h.query_by_label("Paste Special").is_none(), "the clipboard is read first");
    h.event(answer);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_some());
}

fn chosen(h: &Harness<'_, CadApp>, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

fn focused(h: &Harness<'_, CadApp>, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().is_focused()
}

fn made(h: &Harness<'_, CadApp>) -> Vec<EntityKind> {
    h.state().session.doc().unwrap().model.iter().skip(1).map(|e| e.kind.clone()).collect()
}

#[test]
fn cells_can_be_pasted_as_text_with_the_keyboard() {
    let mut h = harness();
    open(&mut h, Event::Paste("Item\tQty\nBolt\t10".into()));
    assert!(chosen(&h, "Table") && focused(&h, "Table"), "what Ctrl+V does comes first");
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert!(chosen(&h, "Multiline Text") && focused(&h, "Multiline Text"));
    assert!(!chosen(&h, "Table"));
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert!(chosen(&h, "Single Line Text") && focused(&h, "Single Line Text"));
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_none());
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pastespec"));
    h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(matches!(made(&h).as_slice(), [EntityKind::MText(_)]));
}

/// An arrow key held down goes one row at a time, also from a row it reached only a frame ago.
#[test]
fn a_held_arrow_key_goes_through_every_row() {
    let mut h = harness();
    open(&mut h, Event::Paste("a\tb".into()));
    let down = |repeat| Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE };
    let mut seen = Vec::new();
    for i in 0..6 {
        h.event(down(i > 0));
        h.step();
        assert!(!h.get_by_label("OK").accesskit_node().is_focused(), "the keyboard stays in the list");
        let now = ["Table", "Multiline Text", "Single Line Text"].into_iter().find(|l| chosen(&h, l)).unwrap();
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    h.run_steps(2);
    seen.retain(|l| *l != "Table");
    assert_eq!(seen, ["Multiline Text", "Single Line Text"]);
    assert!(focused(&h, "Single Line Text"), "it stops at the last row");
}

fn press(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn enter_right_after_an_arrow_key_takes_the_row_the_arrow_went_to() {
    // From the middle row, up and down.
    for (arrow, up) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
        let mut h = harness();
        open(&mut h, Event::Paste("a\tb".into()));
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        for key in [arrow, Key::Enter] {
            h.input_mut().events.push(press(key));
            h.step();
        }
        h.run_steps(2);
        h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
        let ok = if up { matches!(made(&h).as_slice(), [EntityKind::Table(_)]) } else { matches!(made(&h).as_slice(), [EntityKind::Text(_)]) };
        assert!(ok, "{arrow:?}: {:?}", made(&h));
    }
}

/// Enter in the very frame the window opens in is the window's, not the command line's too.
#[test]
fn enter_as_the_window_opens_does_not_run_what_is_typed_on_the_command_line() {
    let mut h = harness();
    menus::activate(h.state_mut(), "pastespec");
    h.run_steps(2);
    h.state_mut().cmd.buffer = "CIRCLE".into();
    h.input_mut().events.extend([Event::Paste("a note".into()), press(Key::Enter)]);
    h.step();
    h.run_steps(3);
    assert_ne!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    assert!(!h.state().session.log.iter().any(|l| l.contains("CIRCLE")), "{:?}", h.state().session.log);
    // The window took the Enter: it is closed and the first choice asks for its point.
    assert!(h.query_by_label("Paste Special").is_none());
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pastespec"));
    h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(matches!(made(&h).as_slice(), [EntityKind::MText(_)]), "{:?}", made(&h));
}

/// Where the clipboard is not read first (the web; here a paste that is run as it was read), the window opens in the
/// frame of the command, and the Enter that submitted the command does not accept it.
#[test]
fn the_enter_that_opened_the_window_on_the_spot_does_not_accept_it() {
    let mut h = harness();
    let line = h.state().session.doc().unwrap().model.handles();
    h.state_mut().run("copyclip", json!({ "handles": [line[0].hex()] })).unwrap();
    h.run_steps(2);
    cadcraft_ui_egui::clipboard::run_read(h.state_mut(), "pastespec", None);
    h.input_mut().events.push(press(Key::Enter));
    h.step();
    assert!(h.query_by_label("Paste Special").is_some(), "the window is shown");
    assert!(h.state().session.running.is_none(), "the Enter did not accept it");
    // The next Enter is the window's.
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_none());
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("pastespec"));
}

/// Enter that comes with the Tab key that moves the keyboard from OK to Cancel is Cancel's.
#[test]
fn enter_in_the_batch_of_a_tab_key_belongs_to_where_the_keyboard_goes() {
    let mut h = harness();
    open(&mut h, Event::Paste("a\tb".into()));
    // Three choices, then OK.
    for _ in 0..3 {
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert!(h.get_by_label("OK").accesskit_node().is_focused());
    h.input_mut().events.extend([press(Key::Tab), press(Key::Enter)]);
    h.step();
    h.run_steps(2);
    assert!(h.query_by_label("Paste Special").is_none());
    let running = h.state().session.running.as_ref().map(|r| r.id.clone());
    assert!(running.is_none(), "{running:?}");
    assert!(made(&h).is_empty());
}

/// Another window's objects can come with a picture of them.
#[test]
fn objects_with_a_picture_beside_them_offer_both() {
    let mut h = harness_with(Services { clipboard_picture: Some(Box::new(|| Some(Ok(picture())))), ..Services::default() });
    let line = h.state().session.doc().unwrap().model.handles();
    h.state_mut().run("copyclip", json!({ "handles": [line[0].hex()] })).unwrap();
    let mut copied = None;
    for _ in 0..5 {
        h.step();
        copied = copied.or_else(|| {
            h.output().platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None })
        });
    }
    open(&mut h, Event::Paste(copied.expect("the copy is on the system clipboard as text")));
    assert!(chosen(&h, "Drawing Objects") && focused(&h, "Drawing Objects"), "what an ordinary paste gives");
    assert!(h.query_by_role_and_label(Role::RadioButton, "Picture").is_some());
    assert!(h.query_by_role_and_label(Role::RadioButton, "Multiline Text").is_none(), "the text is only how the objects travel");
}

#[test]
fn enter_takes_the_row_the_tab_key_went_to() {
    let mut h = harness();
    open(&mut h, Event::Paste("a\tb".into()));
    h.key_press(Key::Tab);
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(focused(&h, "Single Line Text"));
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(matches!(made(&h).as_slice(), [EntityKind::Text(_)]), "{:?}", made(&h));
}

#[test]
fn escape_closes_the_window_and_starts_nothing() {
    let mut h = harness();
    open(&mut h, Event::Paste("a note".into()));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_none());
    assert!(h.state().session.running.is_none() && made(&h).is_empty());
}

#[test]
fn the_shortcut_opens_it_and_a_picture_can_be_chosen_with_the_mouse() {
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut h = harness();
    let line = h.state().session.doc().unwrap().model.handles();
    h.state_mut().run("copyclip", json!({ "handles": [line[0].hex()] })).unwrap();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::V);
    h.run_steps(2);
    h.event(Event::PasteImage(std::sync::Arc::new(picture())));
    h.run_steps(3);
    assert!(chosen(&h, "Picture"));
    assert!(h.query_by_label("Drawing Objects").is_some(), "the objects copied here are offered too");
    h.get_by_role_and_label(Role::RadioButton, "Block").click();
    h.run_steps(2);
    assert!(chosen(&h, "Block"));
    h.get_by_label("Picture").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(2);
    h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(matches!(made(&h).as_slice(), [EntityKind::Unknown(_)]));
}

/// Cells copied in a spreadsheet come as text and as a picture, and the window says what each makes.
#[test]
fn text_with_a_picture_beside_it_offers_both() {
    let mut h = harness_with(Services { clipboard_picture: Some(Box::new(|| Some(Ok(picture())))), ..Services::default() });
    open(&mut h, Event::Paste("a\tb".into()));
    for l in ["Table", "Multiline Text", "Single Line Text", "Picture"] {
        let about = h.get_by_role_and_label(Role::RadioButton, l).accesskit_node().description();
        assert!(about.is_some_and(|d| !d.is_empty()), "{l}");
    }
    assert!(h.query_by_role_and_label(Role::RadioButton, "Drawing Objects").is_none(), "nothing was copied in a drawing");
}

/// Ctrl+V takes the picture beside lines of text, so the window has it chosen.
#[test]
fn a_picture_beside_lines_of_text_is_chosen() {
    let mut h = harness_with(Services { clipboard_picture: Some(Box::new(|| Some(Ok(picture())))), ..Services::default() });
    open(&mut h, Event::Paste("one\ntwo".into()));
    assert!(chosen(&h, "Picture") && focused(&h, "Picture"));
}

#[test]
fn a_picture_too_large_beside_text_is_not_offered_and_the_window_says_why() {
    let too_large = || Some(Err(cadcraft_ui_egui::clipboard::TooLarge));
    let mut h = harness_with(Services { clipboard_picture: Some(Box::new(too_large)), ..Services::default() });
    open(&mut h, Event::Paste("one\ntwo".into()));
    assert!(chosen(&h, "Multiline Text"));
    assert!(h.query_by_role_and_label(Role::RadioButton, "Picture").is_none());
    assert!(h.query_by_label_contains("too large to paste").is_some());
}

#[test]
fn every_choice_that_is_too_large_is_told() {
    let too_large = || Some(Err(cadcraft_ui_egui::clipboard::TooLarge));
    let mut h = harness_with(Services { clipboard_picture: Some(Box::new(too_large)), ..Services::default() });
    // More cells than a table takes, and no more text than a text does.
    open(&mut h, Event::Paste(format!("{}\n", "1\t".repeat(99)).repeat(201)));
    assert!(h.query_by_role_and_label(Role::RadioButton, "Table").is_none());
    assert!(h.query_by_role_and_label(Role::RadioButton, "Multiline Text").is_some());
    assert!(h.query_by_label_contains("can't be pasted as a table").is_some());
    assert!(h.query_by_label_contains("too large to paste").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);

    open(&mut h, Event::Paste("one\n".repeat(6_000)));
    assert!(h.query_by_label_contains("can't be pasted as text").is_some());
    assert!(h.query_by_label_contains("too large to paste").is_some());
    assert!(h.query_by_label_contains("as a table").is_none(), "it has no cells");
}

#[test]
fn an_empty_clipboard_is_said_and_enter_closes_the_window() {
    let mut h = harness();
    open(&mut h, Event::Paste(String::new()));
    assert!(h.query_by_label_contains("nothing on the clipboard").is_some());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_label("Paste Special").is_none());
    assert!(h.state().session.running.is_none());
}

#[test]
fn text_that_is_too_long_is_not_offered_and_the_window_says_why() {
    let mut h = harness();
    open(&mut h, Event::Paste("x".repeat(300 << 10)));
    assert!(h.query_by_role_and_label(Role::RadioButton, "Multiline Text").is_none());
    assert!(h.query_by_label_contains("can't be pasted as text").is_some());
}

/// Enter on an empty command line repeats the command with its window, for what is on the
/// clipboard by then.
#[test]
fn enter_opens_the_window_again() {
    let mut h = harness();
    open(&mut h, Event::Paste("first".into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.state_mut().session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    h.state_mut().cmdline("");
    h.run_steps(2);
    h.event(Event::Paste("second\tb".into()));
    h.run_steps(3);
    assert!(chosen(&h, "Table"));
}
