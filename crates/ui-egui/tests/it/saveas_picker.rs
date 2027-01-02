//! Save As with a file dialog that answers later.

use std::cell::RefCell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_ui_egui::saveas::FileType;
use cadcraft_ui_egui::{CadApp, SaveVersion, Services};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type Done = Box<dyn FnOnce(Option<String>) + Send>;

/// Cancelling the file dialog brings the window back with its choices, as a file dialog that
/// answers at once keeps it; one that never opened does too. Another drawing shown meanwhile
/// does not get them.
#[test]
fn a_cancelled_file_dialog_brings_save_as_back_with_its_choices() {
    for (what, other_drawing) in [("cancelled", false), ("never shown", false), ("cancelled", true)] {
        let answer: Rc<RefCell<Option<Done>>> = Rc::default();
        let slot = answer.clone();
        let services = Services {
            pick_save: Some(Box::new(|_: &str| None)),
            start_pick: Some(Box::new(move |_, done| *slot.borrow_mut() = Some(done))),
            ..Services::default()
        };
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                CadApp::new(Session::new(), services),
            );
        h.state_mut().start("ui.saveas");
        let st = h.state_mut().saveas.as_mut().unwrap();
        (st.file_type, st.version, st.binary) = (FileType::Dxf, SaveVersion::R2004, true);
        let chosen = st.clone();
        h.run_steps(3);
        h.get_by_label("Save...").click();
        h.run_steps(3);
        assert!(h.state().ui.dialog.is_none(), "the window makes room for the file dialog");
        if other_drawing {
            h.state_mut().run("new", serde_json::json!({})).unwrap();
        }
        let done = answer.borrow_mut().take().unwrap();
        if what == "cancelled" {
            done(None);
        } else {
            drop(done);
        }
        h.run_steps(3);
        assert_eq!(h.state().ui.dialog.as_deref(), (!other_drawing).then_some("saveas"), "{what}");
        assert_eq!(h.state().saveas, (!other_drawing).then_some(chosen), "{what}");
    }
}
