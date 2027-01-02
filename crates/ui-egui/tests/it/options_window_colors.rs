//! Options ▸ Display ▸ Colors... (Drawing Window Colors): the colours of model space's crosshair,
//! grid lines, AutoSnap marker and AutoTrack vector and of a layout's background are set through
//! the OPTIONS JSON form, kept in the profile, painted on the drawing area and edited in the
//! dialog.

use cadcraft_engine::Session;
use cadcraft_ui_egui::theme::{self, Tokens};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::{Color32, Pos2, Rect, Shape, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

const RED: Color32 = Color32::from_rgb(0xff, 0x00, 0x00);
const TEAL: Color32 = Color32::from_rgb(0x00, 0x80, 0x80);
const OLIVE: Color32 = Color32::from_rgb(0x80, 0x80, 0x00);

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

/// The colours of every filled rectangle and line painted in one frame with the pointer at `at`.
fn paint(app: &mut CadApp, ctx: &egui::Context, at: Pos2) -> (Vec<Color32>, Vec<Color32>) {
    fn collect(shape: &Shape, fills: &mut Vec<Color32>, lines: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, fills, lines)),
            Shape::Rect(r) => fills.push(r.fill),
            Shape::LineSegment { stroke, .. } => lines.push(stroke.color),
            _ => {}
        }
    }
    let (mut fills, mut lines) = (Vec::new(), Vec::new());
    shapes(app, ctx, at).iter().for_each(|s| collect(&s.shape, &mut fills, &mut lines));
    (fills, lines)
}

/// What one frame paints with the pointer at `at`, once the layout and the hover state have settled.
fn shapes(app: &mut CadApp, ctx: &egui::Context, at: Pos2) -> Vec<egui::epaint::ClippedShape> {
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            events: vec![egui::Event::PointerMoved(at)],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        shapes = std::mem::take(&mut out.shapes);
        out.textures_delta.clear();
    }
    shapes
}

#[test]
fn window_colors_are_set_checked_and_survive_a_restart() {
    let mut a = app();
    let r = a
        .run(
            "options",
            json!({"crosshairColor": "#FF0000", "gridMajorColor": "#008080", "gridMinorColor": "#808000", "autosnapColor": "#0000ff",
                   "autotrackColor": "#ff00ff", "layoutBackground": "#101010"}),
        )
        .unwrap();
    assert_eq!(r["crosshairColor"], "#ff0000");
    assert_eq!(r["layoutBackground"], "#101010");
    assert_eq!(a.options.crosshair_color, Some(RED));

    // A bad colour changes nothing.
    let before = a.run("options", json!({})).unwrap();
    for bad in [json!({"crosshairColor": "red"}), json!({"gridMinorColor": 7}), json!({"autotrackColor": "#12345", "PICKBOX": 9})] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
        assert_eq!(a.run("options", json!({})).unwrap(), before, "{bad} changed nothing");
    }

    // The drawing-area palette takes them.
    theme::set_canvas(a.options.canvas());
    let t = Tokens::get();
    assert_eq!((t.crosshair, t.grid_major, t.grid_minor), (RED, TEAL, OLIVE));
    assert_eq!((t.snap, t.track, t.layout_bg), (Color32::from_rgb(0, 0, 0xff), Color32::from_rgb(0xff, 0, 0xff), Color32::from_gray(0x10)));
    theme::set_canvas(theme::Canvas::default());

    for key in cadcraft_ui_egui::options::WINDOW_COLORS {
        for malformed in ["123456", "##123456", " #123456", "#123456 ", "#12345g"] {
            assert!(a.run("options", json!({key: malformed, "PICKBOX": 9})).is_err(), "{key} accepted {malformed:?}");
            assert_eq!(a.run("options", json!({})).unwrap(), before, "a bad {key} changed options");
        }
    }

    // Kept in the profile, and a hostile saved colour is skipped.
    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.options, a.options);
    let mut c = app();
    c.load_profile(r##"{"crosshairColor": "#zzzzzz", "gridMajorColor": "123456", "layoutBackground": 3}"##);
    assert_eq!((c.options.crosshair_color, c.options.grid_major_color, c.options.layout_background), (None, None, None));

    // null and reset put them back.
    a.run("options", json!({"crosshairColor": null})).unwrap();
    assert_eq!(a.options.crosshair_color, None);
    a.run("options", json!({"reset": true})).unwrap();
    assert_eq!(a.options.layout_background, None);
    assert_eq!(a.options.autotrack_color, None);
}

#[test]
fn the_drawing_area_paints_the_chosen_colors() {
    let previous = theme::active();
    let mut session = Session::new();
    session.new_drawing(true);
    session.execute("view.set", &json!({"center": [100, 100], "height": 400})).unwrap();
    session.settings.gridmode = true;
    session.settings.dynmode = false;
    let mut a = CadApp::new(session, Services::default());
    a.canvas.zoom_pending = false;
    a.ui.show_command_line = false;
    a.ui.show_viewcube = false;
    a.run("ui.toggle.ucsicon", json!({"on": false})).unwrap();
    a.run("options", json!({"theme": "dark", "systemCursor": false, "crosshairColor": "#ff0000", "gridMajorColor": "#008080"})).unwrap();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let (_, lines) = paint(&mut a, &ctx, pos2(640.0, 400.0));
    assert!(lines.contains(&RED), "the crosshair is drawn red");
    assert!(lines.contains(&TEAL), "the major grid lines are drawn teal");
    assert!(!lines.contains(&Tokens::DARK.crosshair), "no crosshair in the default colour");

    // On a layout, the area around the sheet takes the layout background.
    a.run("layout.set", json!({"name": "Layout1"})).unwrap();
    a.run("options", json!({"layoutBackground": "#808000"})).unwrap();
    let (fills, _) = paint(&mut a, &ctx, pos2(20.0, 400.0));
    assert!(fills.contains(&OLIVE), "the layout background is painted olive");
    assert!(!fills.contains(&Tokens::DARK.layout_bg));
    theme::set_active(previous);
}

#[test]
fn a_line_crossing_the_sheet_edge_uses_the_ink_of_both_surfaces() {
    use cadcraft_engine::geom::Vec2;

    let mut a = app();
    a.session.new_drawing(true);
    a.run("layout.set", json!({"name": "Layout1"})).unwrap();
    a.run("options", json!({"layoutBackground": "#000000"})).unwrap();
    a.session.execute("line", &json!({"points": [[-80, 90], [80, 90]]})).unwrap();
    a.session.execute("view.set", &json!({"center": [0, 100], "height": 320})).unwrap();
    a.canvas.zoom_pending = false;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let painted = shapes(&mut a, &ctx, pos2(0.0, 0.0));
    let xf = a.canvas.xf.unwrap();
    let [left, right] = [Vec2::new(-80.0, 90.0), Vec2::new(80.0, 90.0)].map(|p| xf.to_screen(p));
    let has_ink_at = |x, ink| {
        painted.iter().any(|s| {
            s.clip_rect.contains(pos2(x, left.y))
                && matches!(&s.shape, Shape::LineSegment { points, stroke } if *points == [left, right] && stroke.color == ink)
        })
    };
    assert!(has_ink_at(xf.to_screen(Vec2::new(-40.0, 90.0)).x, Color32::WHITE));
    assert!(has_ink_at(xf.to_screen(Vec2::new(40.0, 90.0)).x, Color32::BLACK));
}

/// Whether the snap marker is painted `snap` with the pointer on a line's end, and the tracking line `track` with the
/// pointer level with the first point of LINE. Both in the space that is current.
fn marks_painted(a: &mut CadApp, ctx: &egui::Context, snap: Color32, track: Color32, shift: f64) -> (bool, bool) {
    fn has(shape: &Shape, color: Color32) -> bool {
        match shape {
            Shape::Vec(shapes) => shapes.iter().any(|s| has(s, color)),
            Shape::Rect(r) => r.stroke.color == color,
            Shape::Circle(c) => c.fill == color,
            _ => false,
        }
    }
    a.session.execute("view.set", &json!({"center": [100.0 + shift, 100], "height": 400})).unwrap();
    a.canvas.zoom_pending = false;
    a.session.execute("line", &json!({"points": [[150.0 + shift, 150], [250.0 + shift, 170]]})).unwrap();
    a.start("line");
    a.cmdline(&format!("{},100", 100.0 + shift));
    paint(a, ctx, pos2(640.0, 400.0));
    let mut seen = |x: f64, y: f64, color: Color32| {
        let at = a.canvas.xf.unwrap().to_screen(cadcraft_engine::geom::Vec2::new(x + shift, y));
        shapes(a, ctx, at).iter().any(|s| has(&s.shape, color))
    };
    let painted = (seen(150.0, 150.0, snap), seen(180.0, 100.0, track));
    a.session.cancel();
    painted
}

/// The snap marker and the tracking line are elements of 2D model space: a colour chosen for its background is not
/// used on the sheet, where it might not show.
#[test]
fn a_layout_keeps_the_default_marker_and_tracking_colors() {
    let previous = theme::active();
    let mut session = Session::new();
    session.new_drawing(true);
    session.settings.dynmode = false;
    session.execute("polar", &json!({"on": true})).unwrap();
    let mut a = CadApp::new(session, Services::default());
    a.ui.show_viewcube = false;
    a.run("options", json!({"theme": "dark", "autosnapColor": "#ff0000", "autotrackColor": "#008080"})).unwrap();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    assert_eq!(marks_painted(&mut a, &ctx, RED, TEAL, 0.0), (true, true), "the chosen colours in model space");
    a.run("layout.set", json!({"name": "Layout1"})).unwrap();
    assert_eq!(marks_painted(&mut a, &ctx, RED, TEAL, 0.0), (false, false), "not on the sheet");
    assert_eq!(marks_painted(&mut a, &ctx, Tokens::DARK.snap, Tokens::DARK.track, 0.0), (true, true), "the default colours there");
    theme::set_canvas(theme::Canvas::default());
    theme::set_active(previous);
}

#[test]
fn layout_marks_remain_visible_over_a_matching_surround() {
    let mut a = app();
    a.session.new_drawing(true);
    a.session.settings.dynmode = false;
    a.session.execute("polar", &json!({"on": true})).unwrap();
    a.run("layout.set", json!({"name": "Layout1"})).unwrap();
    a.run("options", json!({"layoutBackground": cadcraft_ui_egui::options::hex(Tokens::DARK.snap)})).unwrap();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    assert_eq!(marks_painted(&mut a, &ctx, Color32::BLACK, Color32::BLACK, -500.0), (true, true));
}

/// With `CADCRAFT_OPTIONS_SHOTS` set to a folder, the dialog is rendered there for a look.
const SHOTS: &str = "CADCRAFT_OPTIONS_SHOTS";

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0));
    let builder = if std::env::var_os(SHOTS).is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn shot(h: &mut Harness<'static, CadApp>, name: &str) {
    if let Some(dir) = std::env::var_os(SHOTS).map(std::path::PathBuf::from) {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(name)).unwrap();
    }
}

#[test]
fn the_colors_window_restores_elements_and_contexts() {
    let mut a = app();
    a.run("options", json!({"crosshairColor": "#ff0000", "gridMinorColor": "#808000", "paperBackground": "#f0f0e8", "layoutBackground": "#112233"}))
        .unwrap();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:display".into());
    let mut h = harness(a);
    h.get_by_label("Colors...").click();
    h.run_steps(3);
    h.get_by_label("Interface element:");
    h.get_by_label("Tracking line");

    // The selected element back to its default.
    h.get_by_label("Crosshairs").click();
    h.run_steps(3);
    h.get_by_label("#ff0000");
    shot(&mut h, "options-window-colors.png");
    h.get_by_label("Restore Element").click();
    h.run_steps(3);
    assert_eq!(h.state().options.crosshair_color, None);
    assert_eq!(h.state().options.grid_minor_color, Some(OLIVE), "only the selected element");

    // The layout context lists the paper; Restore all contexts resets every element.
    h.get_by_label("Sheet / layout").click();
    h.step();
    assert!(h.query_by_label("Tracking line").is_none());
    h.get_by_label("#112233");
    h.run_steps(3);
    h.get_by_label("Paper").click();
    h.run_steps(3);
    assert_eq!(h.get_all_by_label("#f0f0e8").count(), 2, "on the Display tab and in the window");
    h.get_by_label("Restore all contexts").click();
    h.run_steps(3);
    assert_eq!((h.state().options.grid_minor_color, h.state().options.paper_background), (None, None));

    // Close shuts the window and leaves the Options dialog open.
    // The window's Close comes after the Options dialog's in the tree.
    if let Some(n) = h.get_all_by_label("Close").last() {
        n.click();
    }
    h.run_steps(3);
    assert!(h.query_by_label("Interface element:").is_none());
    assert_eq!(h.state().ui.dialog.as_deref(), Some("options:display"));
    let unnamed = h.unnamed_widgets();
    assert!(unnamed.is_empty(), "unnamed controls: {unnamed:?}");
}

/// By keyboard: opening the window moves the focus into it, and Escape closes it, leaves the Options dialog open and
/// gives the focus back to the button.
#[test]
fn escape_closes_the_colors_window_and_returns_the_focus() {
    let mut a = app();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:display".into());
    let mut h = harness(a);
    h.get_by_label("Colors...").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.get_by_label("2D model space").is_focused(), "the focus is in the window");
    // An open colour picker takes Escape first. The window's picker comes after the tab's own in the tree.
    let picker = h.get_all_by_role(egui::accesskit::Role::ColorWell).last().expect("the window's picker");
    picker.click();
    h.run_steps(3);
    assert!(!craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "the picker is open");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "Escape closed the picker");
    h.get_by_label("Interface element:");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Interface element:").is_none(), "Escape closed it");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("options:display"));
    assert!(h.get_by_label("Colors...").is_focused(), "the focus is back on the button");
}

/// File > Close (⌘W) closes the window in front first, and the keyboard goes back to the button that opened it.
#[test]
fn file_close_closes_the_colors_window_and_returns_the_focus() {
    let mut a = app();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:display".into());
    let mut h = harness(a);
    h.get_by_label("Colors...").click();
    h.run_steps(3);
    h.get_by_label("Interface element:");
    let ctx = h.ctx.clone();
    menus::activate_native(h.state_mut(), &ctx, "close");
    h.run_steps(4);
    assert!(h.query_by_label("Interface element:").is_none(), "the window in front closed");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("options:display"), "the dialog stays");
    assert!(h.get_by_label("Colors...").is_focused(), "the focus is back on the button");
    menus::activate_native(h.state_mut(), &ctx, "close");
    h.run_steps(4);
    assert_eq!(h.state().ui.dialog, None, "then the dialog");
}

/// Closing the Options dialog closes its colours window too: it is not there when the dialog opens again.
#[test]
fn the_options_dialog_opens_again_without_the_colors_window() {
    let mut a = app();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:display".into());
    let mut h = harness(a);
    h.get_by_label("Colors...").click();
    h.run_steps(3);
    h.get_by_label("Interface element:");
    // The dialog's own Close comes before the window's in the tree.
    if let Some(n) = h.get_all_by_label("Close").next() {
        n.click();
    }
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog, None);
    h.state_mut().ui.dialog = Some("options:display".into());
    h.run_steps(3);
    h.get_by_label("Colors...");
    assert!(h.query_by_label("Interface element:").is_none(), "only the dialog opened");

    // Closing and reopening from automation can happen before the next UI pass.
    h.get_by_label("Colors...").click();
    h.run_steps(3);
    h.get_by_label("Interface element:");
    h.state_mut().run("ui.dialog.close", serde_json::Value::Null).unwrap();
    h.state_mut().start("options");
    h.run_steps(3);
    assert!(h.query_by_label("Interface element:").is_none(), "only the dialog opened after the automation close");
}

/// With the keyboard on the drawing, an Escape that cancels the running command leaves the window open; the next one,
/// which the drawing has no use for, closes it.
#[test]
fn escape_cancels_the_drawings_command_before_it_closes_the_colors_window() {
    let mut a = app();
    a.session.new_drawing(true);
    a.start("line");
    a.ui.dialog = Some("options:display".into());
    let mut h = harness(a);
    h.get_by_label("Colors...").click();
    h.run_steps(3);
    h.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    h.run_steps(2);
    assert!(h.state().session.prompting(), "LINE is running");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().session.prompting(), "Escape cancelled LINE");
    assert!(h.query_by_label("Interface element:").is_some(), "and left the window open");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Interface element:").is_none(), "the next one closed it");
}

#[test]
fn escape_left_by_the_command_line_is_taken_by_the_drawing_editor_before_colors() {
    for leader in [false, true] {
        let mut a = app();
        a.session.new_drawing(true);
        a.ui.dialog = Some("options:display".into());
        let mut h = harness(a);
        h.get_by_label("Colors...").click();
        h.run_steps(3);
        let editor_open = |a: &CadApp| {
            if leader { a.session.settings_dialog().is_some() } else { a.session.editing_mtext().is_some() }
        };
        let a = h.state_mut();
        if leader {
            a.cmdline("qleader");
            a.cmdline("s");
        } else {
            a.start("mtext");
            a.session.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
            a.session.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(6.0, 0.0))).unwrap();
        }
        h.run_steps(3);
        assert!(editor_open(h.state()));
        h.get_by_label("Interface element:");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(!editor_open(h.state()), "Escape dismissed the drawing editor (Leader Settings: {leader})");
        assert!(h.query_by_label("Interface element:").is_some(), "Colors stayed open (Leader Settings: {leader})");
        if !leader {
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
            assert!(h.query_by_label("Interface element:").is_none(), "a separate Escape closed Colors");
        }
    }
}
