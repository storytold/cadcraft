use cadcraft_doc::{Common, EntityKind, Space, Viewport};
use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

#[test]
fn double_click_viewport_does_not_leave_pending_window() {
    let mut session = Session::new();
    session.new_drawing(true);
    session.viewport_px = (1600.0, 1000.0);

    let paper = Space::Paper("Layout1".into());
    let vp = Viewport {
        id: 2,
        center: cadcraft_geom::Vec3::new(70.0, 60.0, 0.0),
        width: 100.0,
        height: 80.0,
        view_center: Vec2::new(500.0, 250.0),
        view_height: 500.0,
        ..Default::default()
    };
    session.doc_mut().unwrap().add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();

    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;

    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);

    // Simulate double click at viewport center
    let screen_pos = h.state().canvas.xf.unwrap().to_screen(Vec2::new(70.0, 60.0));
    // First click sets pending window
    h.event(egui::Event::PointerMoved(screen_pos));
    h.event(egui::Event::PointerButton { pos: screen_pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: screen_pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);

    // Second click (egui triggers double click)
    h.event(egui::Event::PointerButton { pos: screen_pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: screen_pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);

    assert!(h.state().session.pending_window.is_none(), "double clicking a viewport must not leave a pending selection window");
}

/// A viewport just made with View ▸ Viewports ▸ 1 Viewport in a new drawing's layout is entered by
/// a double-click inside it.
#[test]
fn double_clicking_a_new_viewport_enters_it() {
    let mut session = Session::new();
    session.new_drawing(true);
    session.viewport_px = (1600.0, 1000.0);
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let made = session.execute("vports.1", &json!({})).unwrap();
    let vh = made["viewports"][0].as_str().unwrap().to_string();

    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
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
    h.run_steps(3);
    let centre = {
        let st = h.state().session.state().unwrap();
        let d = h.state().session.doc().unwrap();
        let vp = d.space(&st.space).unwrap().iter().find_map(|e| match &e.kind {
            EntityKind::Viewport(v) if e.handle.hex() == vh => Some(v.center.xy()),
            _ => None,
        });
        vp.unwrap()
    };
    let pos = h.state().canvas.xf.unwrap().to_screen(centre);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(2);
    let log: Vec<_> = h.state().session.log.iter().rev().take(6).cloned().collect();
    assert_eq!(h.state().session.state().unwrap().mspace.map(|h| h.hex()), Some(vh), "{log:?}");
}

/// Inside an active locked viewport the mouse wheel zooms nothing: neither the viewport's view
/// nor the sheet around it. An unlocked one still zooms.
#[test]
fn the_wheel_zooms_nothing_inside_a_locked_viewport() {
    let mut session = Session::new();
    session.new_drawing(true);
    session.viewport_px = (1600.0, 1000.0);
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let made = session.execute("vports.1", &json!({})).unwrap();
    let vh = made["viewports"][0].as_str().unwrap().to_string();
    session.execute("mspace", &json!({"handle": vh})).unwrap();

    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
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
    h.run_steps(3);
    let lock = |h: &mut Harness<'_, CadApp>, on: bool| {
        let st = h.state_mut().session.state_mut().unwrap();
        let (handle, _) = st.active_viewport().unwrap();
        let space = st.space.clone();
        std::sync::Arc::make_mut(&mut st.doc).space_mut(&space).unwrap().modify(handle, |e| {
            if let EntityKind::Viewport(v) = &mut e.kind {
                v.locked = on;
            }
        });
    };
    let views = |h: &Harness<'_, CadApp>| {
        let st = h.state().session.state().unwrap();
        (st.paper_view(), st.view())
    };
    let wheel = |h: &mut Harness<'_, CadApp>| {
        let at = h.state().canvas.xf.unwrap().rect.center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(1);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(3);
    };
    lock(&mut h, true);
    h.run_steps(1);
    let before = views(&h);
    wheel(&mut h);
    assert_eq!(views(&h), before, "a locked viewport and its sheet stay as they were");
    lock(&mut h, false);
    h.run_steps(1);
    wheel(&mut h);
    assert_ne!(views(&h).1.height, before.1.height, "an unlocked viewport zooms");
}
