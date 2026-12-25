//! The command line docked in its own strip below the drawing (#3905).

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

fn harness(profile: Option<&str>) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    if let Some(p) = profile {
        app.load_profile(p);
    }
    for i in 0..20 {
        app.session.echo(format!("line {i}"));
    }
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn button(h: &mut Harness<'_, CadApp>, p: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(p));
    h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click_starts_a_window(h: &mut Harness<'_, CadApp>, p: Pos2) -> bool {
    button(h, p, true);
    button(h, p, false);
    h.run_steps(30);
    h.state_mut().session.pending_window.take().is_some()
}

fn drag_up(h: &mut Harness<'_, CadApp>, from: Pos2) {
    button(h, from, true);
    for dy in [10.0, 25.0, 33.0] {
        h.event(Event::PointerMoved(from - vec2(0.0, dy)));
        h.run_steps(1);
    }
    button(h, from - vec2(0.0, 33.0), false);
    h.run_steps(2);
}

fn drawing(h: &Harness<'_, CadApp>) -> Rect {
    h.state().canvas.rect.unwrap()
}

#[test]
fn docked_the_command_line_never_covers_the_drawing() {
    let mut h = harness(None);
    let floating = drawing(&h);
    let over_drawing = |r: Rect| pos2(r.center().x, r.bottom() - 20.0);
    assert!(!click_starts_a_window(&mut h, over_drawing(floating)), "the floating bar is there");

    h.state_mut().ui.dialog = Some("options".into());
    h.run_steps(3);
    h.get_by_label("Dock the command line below the drawing").click();
    h.run_steps(2);
    let profile = h.state().profile_json();
    h = harness(Some(&profile));
    let docked = drawing(&h);
    assert!(docked.bottom() < floating.bottom() && docked.width() == floating.width());
    assert!(click_starts_a_window(&mut h, over_drawing(docked)), "nothing covers the drawing");
    for x in [floating.left() + 20.0, floating.center().x] {
        h.state_mut().cmd.expanded = false;
        assert!(!click_starts_a_window(&mut h, pos2(x, floating.bottom() - 12.0)), "the strip is as wide as the drawing");
    }

    // Its top edge sets how many lines it has, and the drawing gives them the room, also while a
    // prompt too long for one line takes up some of them.
    h.state_mut().cmd.expanded = false;
    h.run_steps(2);
    for command in [None, Some("-PURGE")] {
        if let Some(c) = command {
            h.state_mut().cmdline(c);
        }
        h.run_steps(2);
        let (before, lines) = (drawing(&h), h.state().ui.history_lines);
        drag_up(&mut h, pos2(before.center().x, before.bottom() + 1.0));
        assert!(h.state().ui.history_lines > lines, "{command:?}");
        assert!(drawing(&h).bottom() < before.bottom(), "{command:?}");
    }

    // Hidden, it gives the strip back.
    h.state_mut().ui.show_command_line = false;
    h.run_steps(2);
    assert_eq!(drawing(&h), floating);
}
