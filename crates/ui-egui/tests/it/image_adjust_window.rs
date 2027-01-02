//! The Adjust Image window over the running IMAGEADJUST command: how it opens, that it works by
//! keyboard and shows its values on the canvas at once, and what OK, Cancel, Esc and X leave.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, EntityKind, Handle, Image, Raster, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

/// Two images side by side, at (0,0) and (20,0), 10 units square.
fn harness() -> (Harness<'static, CadApp>, [Handle; 2]) {
    let mut app = CadApp::new(Session::new(), Services::default());
    let d = app.session.doc_mut().unwrap();
    d.rasters.insert("a.png", std::sync::Arc::new(Raster::new(1, 1, vec![90, 120, 150, 255]).unwrap()));
    let hs = [(0.0, 30), (20.0, 60)].map(|(x, brightness)| {
        let i = Image {
            insert: Vec3::new(x, 0.0, 0.0),
            u: Vec3::new(10.0, 0.0, 0.0),
            v: Vec3::new(0.0, 10.0, 0.0),
            size: Vec2::new(1.0, 1.0),
            path: "a.png".into(),
            name: "a".into(),
            brightness,
            ..Image::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Image(i)).unwrap()
    });
    app.session.execute("view.set", &json!({ "center": [15, 5], "height": 40 })).unwrap();
    app.canvas.zoom_pending = false;
    // 60 frames a second: the default step (0.25 s) spreads two clicks past the double-click delay.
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
    (h, hs)
}

fn click(h: &mut Harness<'_, CadApp>, at: Vec2, button: PointerButton, times: usize) {
    let pos: Pos2 = h.state().canvas.xf.unwrap().to_screen(at);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..times {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

fn of(h: &Harness<'_, CadApp>, i: Handle) -> (u8, u8, u8) {
    match &h.state().session.doc().unwrap().entity(i).unwrap().kind {
        EntityKind::Image(i) => (i.brightness, i.contrast, i.fade),
        k => panic!("not an image: {}", k.type_name()),
    }
}

fn shown(h: &Harness<'_, CadApp>) -> bool {
    h.state().ui.dialog.as_deref() == Some("imageadjust") && h.query_by_label("Adjust Image").is_some()
}

fn press(h: &mut Harness<'_, CadApp>, key: Key, times: usize) {
    for _ in 0..times {
        h.key_press(key);
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// Colours of the image pictures painted this frame, by texture: what a preview changes.
fn textures(h: &Harness<'_, CadApp>) -> Vec<egui::TextureId> {
    let mut v: Vec<_> = h
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => Some(m.texture_id),
            _ => None,
        })
        .collect();
    v.dedup();
    v
}

/// Double-click opens the window with its first slider focused; the arrow keys change it, the
/// canvas shows it at once, and OK is one undo step.
#[test]
fn double_click_adjusts_an_image_by_keyboard() {
    let (mut h, [a, b]) = harness();
    let before = textures(&h);
    assert!(!before.is_empty(), "the images are drawn");
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    assert!(shown(&h));
    assert_eq!(h.state().session.image_adjust().unwrap().images, [a], "only the clicked image");
    press(&mut h, Key::ArrowRight, 5);
    let set = h.state().session.image_adjust().unwrap().set;
    assert!(set.brightness.is_some_and(|v| v > 30) && set.contrast.is_none(), "{set:?}");
    assert_eq!(of(&h, a), (30, 50, 0), "the drawing waits for OK");
    assert_ne!(textures(&h), before, "the canvas shows the new brightness");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!shown(&h) && h.state().session.running.is_none());
    assert_eq!((of(&h, a).0, of(&h, b)), (set.brightness.unwrap(), (60, 50, 0)));
    h.state_mut().run("undo", json!({})).unwrap();
    assert_eq!(of(&h, a), (30, 50, 0));
}

#[test]
fn cancel_esc_and_x_leave_the_images_as_they_were() {
    for way in ["Cancel", "Esc", "Esc on a button", "Close window"] {
        let (mut h, [a, _]) = harness();
        let before = textures(&h);
        click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
        press(&mut h, Key::ArrowRight, 3);
        let preview = textures(&h);
        assert_ne!(preview, before, "{way}");
        match way {
            "Esc" => h.key_press(Key::Escape),
            "Esc on a button" => {
                h.get_by_label("Cancel").focus();
                h.run_steps(2);
                h.key_press(Key::Escape);
            }
            name => h.get_by_label(name).click(),
        }
        h.run_steps(4);
        assert!(!shown(&h) && h.state().session.running.is_none(), "{way}");
        assert_eq!(of(&h, a), (30, 50, 0), "{way}");
        assert!(!textures(&h).is_empty() && textures(&h) != preview, "{way}: the canvas shows the image as it was");
    }
}

/// From the menu with nothing selected, the command line asks for images first. Values the
/// images differ in stay each one's own until changed.
#[test]
fn the_menu_asks_for_images_and_keeps_values_that_vary() {
    let (mut h, [a, b]) = harness();
    h.state_mut().run("imageadjust", serde_json::Value::Null).unwrap();
    h.run_steps(3);
    assert!(!shown(&h) && h.state().session.running.is_some(), "images first");
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 1);
    click(&mut h, Vec2::new(20.0, 5.0), PointerButton::Primary, 1);
    press(&mut h, Key::Enter, 1);
    assert!(shown(&h));
    assert!(h.query_by_label("2 images").is_some());
    // The focus is on Brightness; Tab reaches its number, then Contrast.
    press(&mut h, Key::Tab, 2);
    press(&mut h, Key::ArrowLeft, 4);
    let set = h.state().session.image_adjust().unwrap().set;
    assert!(set.brightness.is_none() && set.contrast.is_some_and(|v| v < 50), "{set:?}");
    h.get_by_label("OK").click();
    h.run_steps(3);
    let c = set.contrast.unwrap();
    assert_eq!((of(&h, a), of(&h, b)), ((30, c, 0), (60, c, 0)));
}

/// A double-click needs no PICKFIRST; one on a locked layer opens nothing and leaves no command.
#[test]
fn double_click_without_pickfirst_and_on_a_locked_layer() {
    let (mut h, [a, _]) = harness();
    h.state_mut().session.settings.pickfirst = false;
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    assert!(shown(&h));
    assert_eq!(h.state().session.image_adjust().unwrap().images, [a]);
    press(&mut h, Key::Escape, 1);
    h.state_mut().run("layer.set", json!({ "name": "0", "locked": true })).unwrap();
    click(&mut h, Vec2::new(20.0, 5.0), PointerButton::Primary, 2);
    assert!(!shown(&h) && h.state().session.running.is_none());
}

/// The command line and the window are one command: a value typed shows in the window.
#[test]
fn the_window_follows_the_command_line_and_reset_shows_the_file() {
    let (mut h, [a, _]) = harness();
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    for t in ["Fade", "35"] {
        h.state_mut().session.cmdline(t).unwrap();
    }
    h.run_steps(3);
    let fades = h.get_all_by_label("Fade").filter_map(|n| n.accesskit_node().numeric_value()).collect::<Vec<_>>();
    assert!(!fades.is_empty() && fades.iter().all(|v| *v == 35.0), "{fades:?}");
    h.get_by_role_and_label(egui::accesskit::Role::Window, "Adjust Image").get_by_label("Reset").click();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(of(&h, a), (50, 50, 0));
}

/// The command ended somewhere else (the command line, the control channel): its window goes too.
#[test]
fn the_window_closes_with_its_command() {
    for (end, fade) in [("", 35), ("line", 0)] {
        let (mut h, [a, _]) = harness();
        click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
        for t in ["Fade", "35"] {
            h.state_mut().session.cmdline(t).unwrap();
        }
        match end {
            "" => h.state_mut().session.input(cadcraft_engine::Input::Enter).unwrap(),
            other => h.state_mut().session.start(other).unwrap(),
        };
        h.run_steps(4);
        assert!(!shown(&h) && h.state().session.image_adjust().is_none(), "{end:?}");
        assert_eq!(of(&h, a), (30, 50, fade), "{end:?}");
    }
}

/// Enter repeats the command the way it was last started: IMAGEADJUST with its window, -IMAGEADJUST on the command line.
/// Enter sent through the control channel does the same.
#[test]
fn enter_repeats_the_form_that_was_used() {
    use cadcraft_ui_egui::control::{ControlRequest, handle};
    for by_control in [false, true] {
        let (mut h, [a, _]) = harness();
        h.state_mut().session.set_selection(vec![a]);
        for (typed, window) in [("imageadjust", true), ("-imageadjust", false), ("iad", true)] {
            h.state_mut().cmdline(typed);
            h.run_steps(3);
            assert_eq!(shown(&h), window, "{typed}");
            h.state_mut().session.cancel();
            h.run_steps(3);
            h.state_mut().session.set_selection(vec![a]);
            if by_control {
                let ctx = h.ctx.clone();
                handle(h.state_mut(), &ctx, &ControlRequest::new("cmdline.key", json!({ "key": "enter" })).0);
            } else {
                h.state_mut().cmdline("");
            }
            h.run_steps(3);
            assert!(h.state().session.image_adjust().is_some(), "{typed} repeated");
            assert_eq!(shown(&h), window, "{typed} repeated, control: {by_control}");
            h.state_mut().session.cancel();
            h.run_steps(3);
            h.state_mut().session.set_selection(vec![a]);
        }
    }
}

/// A command refused in between is not the one Enter repeats: the window comes back with IMAGEADJUST.
#[test]
fn a_refused_command_does_not_take_the_window_from_the_repeat() {
    let (mut h, [a, _]) = harness();
    h.state_mut().session.set_selection(vec![a]);
    h.state_mut().cmdline("imageadjust");
    h.run_steps(3);
    h.state_mut().session.cancel();
    h.run_steps(3);
    assert!(h.state_mut().session.start("refclose").is_err(), "no edit in place to close");
    h.state_mut().session.set_selection(vec![a]);
    h.state_mut().cmdline("");
    h.run_steps(3);
    assert!(shown(&h) && h.state().session.image_adjust().is_some());
}

/// A LISP routine that waited while the window was used, and ran a command of its own after it, leaves
/// the window to the repeat.
#[test]
fn a_routine_that_ends_later_does_not_take_the_window_from_the_repeat() {
    let (mut h, [a, _]) = harness();
    h.state_mut().cmdline("(defun c:waits () (getpoint \"Point: \") (command \"_.CIRCLE\" '(5 5) 1) (princ))");
    h.state_mut().cmdline("waits");
    h.state_mut().session.set_selection(vec![a]);
    h.state_mut().start("imageadjust");
    h.run_steps(3);
    assert!(shown(&h));
    assert!(h.state_mut().session.commit_image_adjust().unwrap());
    h.run_steps(3);
    h.state_mut().session.input(cadcraft_engine::Input::Point(Vec2::ZERO)).unwrap();
    h.run_steps(3);
    let app = h.state_mut();
    assert_eq!((app.session.prompting(), app.session.doc().unwrap().model.len()), (false, 3), "the routine drew its circle and ended");
    app.session.set_selection(vec![a]);
    app.cmdline("");
    h.run_steps(3);
    assert!(shown(&h));
}

/// Reset wins over an answer that is still being worked out, also when everything was reset before.
#[test]
fn a_second_reset_wins_over_an_answer_still_worked_out() {
    let (mut h, [a, _]) = harness();
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    let reset = |h: &mut Harness<'_, CadApp>| {
        h.get_by_role_and_label(egui::accesskit::Role::Window, "Adjust Image").get_by_label("Reset").click();
        h.run_steps(3);
    };
    reset(&mut h);
    h.state_mut().session.cmdline("Fade").unwrap();
    h.state_mut().session.cmdline("(progn (repeat 3000000 (setq n 1)) 35)").unwrap();
    assert!(h.state().session.lisp_busy(), "still working");
    reset(&mut h);
    assert!(!h.state().session.lisp_busy(), "the answer came first");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(of(&h, a), (50, 50, 0));
}

/// The command ended and `-IMAGEADJUST` was typed before the next frame: the new command has no window.
#[test]
fn a_command_line_form_started_before_the_next_frame_has_no_window() {
    let (mut h, [a, _]) = harness();
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    assert!(shown(&h));
    h.state_mut().session.cancel();
    h.state_mut().session.set_selection(vec![a]);
    h.state_mut().cmdline("-imageadjust");
    h.run_steps(3);
    assert!(h.state().session.image_adjust().is_some(), "the command runs");
    assert!(!shown(&h), "on the command line only");
}

#[test]
fn the_shortcut_menu_offers_it_for_images_only() {
    let (mut h, [a, _]) = harness();
    h.state_mut().session.set_selection(vec![a]);
    h.run_steps(2);
    click(&mut h, Vec2::new(5.0, 5.0), PointerButton::Secondary, 1);
    h.get_by_label("Adjust Image...").click();
    h.run_steps(4);
    assert!(shown(&h));
}

/// A number typed over *VARIES* counts, also the one the slider rests on; left alone, it doesn't.
#[test]
fn any_number_typed_over_varies_counts() {
    let (mut h, [a, b]) = harness();
    h.state_mut().run("properties.set", json!({ "handles": [b.hex()], "fade": 20 })).unwrap();
    h.state_mut().session.set_selection(vec![a, b]);
    h.state_mut().run("imageadjust", serde_json::Value::Null).unwrap();
    h.run_steps(3);
    // Tab through the Brightness slider and number, and Contrast's, to the Fade number.
    press(&mut h, Key::Tab, 5);
    h.event(Event::Text("0".into()));
    h.run_steps(2);
    let set = h.state().session.image_adjust().unwrap().set;
    assert_eq!((set.brightness, set.contrast, set.fade), (None, None, Some(0)));
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!((of(&h, a), of(&h, b)), ((30, 50, 0), (60, 50, 0)));
}

/// On a layout an image on the sheet opens the window as well; elsewhere the double-click still
/// goes to the viewport under it.
#[test]
fn double_click_adjusts_an_image_on_the_sheet() {
    let (mut h, [a, _]) = harness();
    let layout = h.state().session.doc().unwrap().layouts[0].name.clone();
    h.state_mut().run("layout.set", json!({ "name": layout })).unwrap();
    let mut image = h.state().session.doc().unwrap().entity(a).unwrap().kind.clone();
    if let EntityKind::Image(i) = &mut image {
        i.insert = Vec3::new(1.0, 1.0, 0.0);
        (i.u, i.v) = (Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0));
    }
    let on_sheet = h.state_mut().session.doc_mut().unwrap().add(&Space::Paper(layout), Common::default(), image).unwrap();
    h.state_mut().run("zoom", json!({ "mode": "extents" })).unwrap();
    h.run_steps(4);
    click(&mut h, Vec2::new(1.0, 2.0), PointerButton::Primary, 2);
    assert!(shown(&h), "{:?}", h.state().session.log);
    assert_eq!(h.state().session.image_adjust().unwrap().images, [on_sheet]);
}

/// What another command changes meanwhile shows, and an answer the frames are still working out
/// isn't lost to an edit of another setting.
#[test]
fn the_window_keeps_up_with_other_changes() {
    let (mut h, [a, _]) = harness();
    click(&mut h, Vec2::new(0.0, 5.0), PointerButton::Primary, 2);
    h.state_mut().session.execute("properties.set", &json!({ "handles": [a.hex()], "contrast": 80 })).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.image_adjust().unwrap().shared.contrast, Some(80));
    h.state_mut().session.cmdline("Fade").unwrap();
    h.state_mut().session.cmdline("(progn (repeat 3000000 (setq n 1)) 35)").unwrap();
    assert!(h.state().session.lisp_busy(), "still working");
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    let set = h.state().session.image_adjust().unwrap().set;
    assert!(set.brightness.is_some_and(|v| v > 30) && set.fade == Some(35), "{set:?}");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(of(&h, a), (set.brightness.unwrap(), 80, 35));
}
