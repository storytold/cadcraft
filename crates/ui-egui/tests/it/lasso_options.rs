//! The Lasso checkbox controls only PICKAUTO bit 4 through OPTIONS and the saved profile.
use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

pub(super) fn set_lasso(h: &mut Harness<'_, CadApp>, enabled: bool) {
    h.state_mut().ui.dialog = Some("options:selection".into());
    h.run_steps(3);
    if (h.state().session.settings.pickauto & 4 != 0) != enabled {
        h.get_by_label("Allow press and drag for Lasso").click();
        h.run_steps(2);
    }
    assert_eq!(h.state().session.settings.pickauto & 4 != 0, enabled);
    h.state_mut().ui.dialog = None;
    h.run_steps(2);
}

#[test]
fn checkbox_preserves_other_pickauto_bits_and_the_saved_profile() {
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        CadApp::new(Session::new(), Services::default()),
    );
    h.run_steps(3);
    for other_bits in 0..=3u8 {
        h.state_mut().run("options", json!({"PICKAUTO": other_bits | 4})).unwrap();
        for enabled in [false, true] {
            set_lasso(&mut h, enabled);
            let expected = other_bits | if enabled { 4 } else { 0 };
            assert_eq!(h.state().session.settings.pickauto, expected);
            let saved = h.state().profile_json();
            let mut restored = CadApp::new(Session::new(), Services::default());
            restored.load_profile(&saved);
            assert_eq!(restored.session.settings.pickauto, expected);
        }
    }
}
