//! The Hatch dialog's OK stays greyed until there is a boundary, and the dialog says so (#3512).

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, i18n, theme};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

/// Part of the hint's text.
const HINT: &str = "to enable OK";

fn harness(command: &str, language: &'static str) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.cmdline(command);
    // The dialog has inputs with no accessible name; that is not what this test is about.
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut CadApp| {
            theme::apply(ui.ctx(), egui::Theme::Dark, false);
            i18n::with_language(language, || dialogs::show(app, ui.ctx()));
        },
        app,
    );
    h.run_steps(3);
    h
}

fn ok_disabled(h: &Harness<'_, CadApp>) -> bool {
    h.get_by_label("OK").accesskit_node().is_disabled()
}

#[test]
fn a_greyed_ok_says_that_a_boundary_is_missing() {
    for command in ["hatch", "gradient"] {
        let mut h = harness(command, "en");
        assert!(ok_disabled(&h), "{command}");
        assert!(h.query_by_label_contains(HINT).is_some(), "{command}: nothing says why OK is greyed");

        h.state_mut().hatch_dlg.as_mut().expect("the dialog").points.push([1.0, 1.0]);
        h.run_steps(2);
        assert!(!ok_disabled(&h), "{command}");
        assert!(h.query_by_label_contains(HINT).is_none(), "{command}: the hint stays with a boundary");
    }
}

/// The hint names the two buttons as the dialog labels them, not in English.
#[test]
fn a_greyed_ok_says_which_buttons_by_their_shown_names() {
    let pick = i18n::tr("fr", "Add: Pick points");
    let select = i18n::tr("fr", "Add: Select objects");
    assert_ne!(pick, "Add: Pick points");
    let h = harness("hatch", "fr");
    let hint = format!("Add a boundary to enable OK: use {pick} or {select}.");
    assert!(h.query_by_label(&hint).is_some(), "the hint does not name the buttons as shown: {hint}");
}
