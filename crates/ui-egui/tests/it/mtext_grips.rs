//! Clicking an MTEXT's width or column-height grip and then a point resizes its frame without
//! changing the character height.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, MTextColumnType, MTextColumns};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

fn click(h: &mut Harness<'static, CadApp>, at: egui::Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

/// A canvas with one selected two-column MTEXT.
fn frame_harness() -> (Harness<'static, CadApp>, Handle) {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_imperial(), "MTEXT grips", None);
    session.execute("view.set", &json!({"center": [2, 4], "height": 20})).unwrap();
    session.settings.osmode = 0;
    session.settings.orthomode = false;
    session.settings.polarmode = false;
    session.settings.otrack = false;
    session.settings.snapmode = false;
    session.settings.dynmode = false;
    let result = session.execute("mtext", &json!({"at": [0, 5], "text": "AAAA AAAA AAAA", "height": 1, "width": 5})).unwrap();
    let handle = Handle::parse_hex(result["handle"].as_str().unwrap()).unwrap();
    session
        .doc_mut()
        .unwrap()
        .modify_entity(handle, |e| {
            if let EntityKind::MText(t) = &mut e.kind {
                t.columns = Some(MTextColumns { kind: MTextColumnType::Static, count: 2, gutter: 0.5, height: 3.0, ..Default::default() });
            }
        })
        .unwrap();
    session.set_selection(vec![handle]);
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
    h.run_steps(5);
    (h, handle)
}

#[test]
fn clicking_a_frame_grip_and_a_point_resizes_the_frame() {
    for index in [1, 2] {
        let (mut h, m) = frame_harness();
        let grips = h.state().session.grips_of(m).unwrap();
        assert_eq!(grips.len(), 3);
        let xf = h.state().canvas.xf.unwrap();
        let to = if index == 1 { grips[1] + Vec2::new(3.0, 0.0) } else { grips[2] - Vec2::new(0.0, 1.0) };
        click(&mut h, xf.to_screen(grips[index]));
        assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("grip"));
        click(&mut h, xf.to_screen(to));
        let EntityKind::MText(t) = &h.state().session.doc().unwrap().entity(m).unwrap().kind else { panic!("not MTEXT") };
        assert_eq!(t.height, 1.0);
        if index == 1 {
            assert!(t.width > 5.0);
        } else {
            assert!(t.columns.as_ref().unwrap().height > 3.0);
        }
        assert!(h.state().session.running.is_none());
    }
}
