//! Leader Settings: QLEADER's Settings dialog, shown while the running QLEADER waits on it
//! ([`cadcraft_engine::Session::settings_dialog`]). Its three tabs follow Autodesk's page
//! (<https://help.autodesk.com/view/ACD/2024/ENU/?guid=GUID-3351DB2D-FDD5-42AD-981F-782862C524BD>):
//! Annotation, Leader Line & Arrow and Attachment. OK sets the settings with `qleader.settings`
//! (the same checks as automation) and answers Enter, back to the first leader point; Cancel
//! answers Enter alone. The draft belongs to the drawing and command that opened the dialog.

use cadcraft_engine::{Input, QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderSettings};
use egui::{RichText, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

/// The dialog's draft while it is open.
#[derive(Clone, Debug)]
pub struct QLeaderDlgState {
    pub draft: QLeaderSettings,
    pub tab: usize,
    /// The drawing and command instance that opened it.
    pub owner: (u64, u64),
    /// Why the last OK was refused, shown in the dialog.
    pub error: Option<String>,
    /// When this owner's dialog appeared ([`egui::InputState::time`]): it takes no answer before
    /// it has been drawn, as the attribute entry dialog.
    pub shown_at: f64,
}

const TABS: [&str; 3] = ["Annotation", "Leader Line & Arrow", "Attachment"];

fn owner(app: &CadApp) -> (u64, u64) {
    (app.session.state().map_or(0, |s| s.uid), app.session.commands_started)
}

/// The draft for the dialog the session waits on now, made from the settings in force when it
/// opened; `None` when QLEADER doesn't wait on it.
pub fn sync(app: &mut CadApp, now: f64) -> bool {
    if app.session.settings_dialog() != Some("qleader") {
        app.qleader_dlg = None;
        return false;
    }
    let who = owner(app);
    if app.qleader_dlg.as_ref().is_none_or(|d| d.owner != who) {
        // Nothing queued for a dialog this one replaces (a click or key in the app's synthetic
        // input) is this one's.
        app.synthetic.clear();
        app.qleader_dlg = Some(QLeaderDlgState { draft: app.session.last_used.qleader.clone(), tab: 0, owner: who, error: None, shown_at: now });
    }
    true
}

/// Radians as degrees, rounded so 360° doesn't come back a hair over.
fn degrees(a: f64) -> f64 {
    (a.to_degrees() * 1e9).round() / 1e9
}

/// The `qleader.settings` parameters for `q` (its kept annotation is the session's own: Reuse
/// None or Next forgets it, Current keeps it).
pub fn params(q: &QLeaderSettings) -> Value {
    let attach = |a: QLeaderAttach| match a {
        QLeaderAttach::TopOfTopLine => "topOfTopLine",
        QLeaderAttach::MiddleOfTopLine => "middleOfTopLine",
        QLeaderAttach::MiddleOfText => "middleOfText",
        QLeaderAttach::MiddleOfBottomLine => "middleOfBottomLine",
        QLeaderAttach::BottomOfBottomLine => "bottomOfBottomLine",
    };
    json!({
        "annotation": match q.annotation {
            QLeaderAnnotation::MText => "mtext",
            QLeaderAnnotation::Copy => "copy",
            QLeaderAnnotation::Tolerance => "tolerance",
            QLeaderAnnotation::Block => "block",
            QLeaderAnnotation::None => "none",
        },
        "promptWidth": q.prompt_width,
        "leftJustify": q.left_justify,
        "reuse": match q.reuse {
            QLeaderReuse::None => "none",
            QLeaderReuse::Next => "next",
            QLeaderReuse::Current => "current",
        },
        "leader": if q.spline { "spline" } else { "straight" },
        "arrowhead": q.arrowhead,
        "maxPoints": q.max_points.map_or(json!("noLimit"), |n| json!(n)),
        "firstAngle": degrees(q.angles[0]),
        "secondAngle": degrees(q.angles[1]),
        "attachLeft": attach(q.attach_left),
        "attachRight": attach(q.attach_right),
        "underline": q.underline,
    })
}

/// OK: set the draft and go back to the first point. False (the dialog stays, with the reason)
/// when the settings are refused.
pub fn ok(app: &mut CadApp) -> bool {
    let Some(st) = app.qleader_dlg.as_ref() else { return true };
    let mut p = params(&st.draft);
    // An arrowhead left as it was isn't checked again: a block set in another drawing stays
    // (drawing falls back to the style's arrowhead) while other settings change.
    if st.draft.arrowhead == app.session.last_used.qleader.arrowhead
        && let Some(m) = p.as_object_mut()
    {
        m.remove("arrowhead");
    }
    if let Err(e) = app.run("qleader.settings", p) {
        if let Some(st) = app.qleader_dlg.as_mut() {
            st.error = Some(e);
        }
        return false;
    }
    close(app);
    true
}

/// Cancel: back to the first point, nothing set.
pub fn cancel(app: &mut CadApp) {
    close(app);
}

fn close(app: &mut CadApp) {
    app.qleader_dlg = None;
    if let Err(e) = app.session.input(Input::Enter) {
        app.session.echo(e.to_string());
    }
}

enum Done {
    No,
    Ok,
    Cancel,
}

/// Show the dialog while QLEADER waits on it.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    if !sync(app, now) {
        return;
    }
    // A modal over the dialog ("Save changes?" on closing the window, the app's other modal prompts, an
    // egui modal or one of the framework's dialogs) takes Enter and Escape: they answer it, not the dialog.
    let modal = crate::docking::native_input_blocked(app, ctx) || app.framework_dialogs.shows_modal();
    // Enter with no field of ours being edited is OK, the dialog's default button (the command line
    // leaves Enter to the dialog while it is up).
    // Keys pressed while a shortcut is being recorded are the recorder's.
    let recording = crate::keys::recording(ctx);
    let escape_blocked = crate::framework::editor_escape_blocked(app, ctx);
    let enter = !modal && !recording && ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !crate::framework::widget_has_keyboard(ctx);
    let blocks: Vec<String> = app
        .session
        .doc()
        .map(|d| d.blocks.values().filter(|b| !b.anonymous && !b.name.starts_with('*')).map(|b| b.name.clone()).collect())
        .unwrap_or_default();
    let t = Tokens::get();
    let mut done = Done::No;
    let Some(st) = app.qleader_dlg.as_mut() else { return };
    let fresh = st.shown_at == now;
    egui::Window::new(crate::tl!("Leader Settings"))
        .id(egui::Id::unique(("Leader Settings", st.owner.0, st.owner.1)))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (i, label) in TABS.iter().enumerate() {
                    // The Attachment tab is for multiline text only.
                    let enabled = i != 2 || st.draft.annotation == QLeaderAnnotation::MText;
                    ui.add_enabled_ui(enabled, |ui| ui.selectable_value(&mut st.tab, i, crate::i18n::t(label)));
                }
            });
            if st.tab == 2 && st.draft.annotation != QLeaderAnnotation::MText {
                st.tab = 0;
            }
            ui.separator();
            match st.tab {
                0 => annotation_tab(ui, &mut st.draft),
                1 => leader_tab(ui, &mut st.draft, &blocks),
                _ => attachment_tab(ui, &mut st.draft),
            }
            if let Some(e) = &st.error {
                ui.separator();
                ui.label(RichText::new(e).color(t.warn));
            }
            ui.separator();
            ui.horizontal(|ui| {
                // A button focused by Tab is clicked by Enter, which a modal over the dialog takes.
                if ui.button(crate::tl!("OK")).clicked() && !modal {
                    done = Done::Ok;
                }
                if ui.button(crate::tl!("Cancel")).clicked() && !modal {
                    done = Done::Cancel;
                }
            });
        });
    if !fresh && !escape_blocked && crate::framework::take_fresh_escape(ctx) {
        done = Done::Cancel;
    } else if enter && matches!(done, Done::No) {
        done = Done::Ok;
    }
    // No answer before the dialog has been drawn for this command.
    if fresh {
        done = Done::No;
    }
    match done {
        Done::No => {}
        Done::Ok => {
            ok(app);
        }
        Done::Cancel => cancel(app),
    }
}

fn annotation_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(crate::tl!("Annotation Type")).strong());
            for (v, label) in [
                (QLeaderAnnotation::MText, "MText"),
                (QLeaderAnnotation::Copy, "Copy an Object"),
                (QLeaderAnnotation::Tolerance, "Tolerance"),
                (QLeaderAnnotation::Block, "Block Reference"),
                (QLeaderAnnotation::None, "None"),
            ] {
                ui.radio_value(&mut q.annotation, v, crate::i18n::t(label));
            }
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(crate::tl!("MText options")).strong());
            ui.add_enabled_ui(q.annotation == QLeaderAnnotation::MText, |ui| {
                ui.checkbox(&mut q.prompt_width, crate::tl!("Prompt for width"));
                ui.checkbox(&mut q.left_justify, crate::tl!("Always left justify"));
            });
            ui.add_space(8.0);
            ui.label(RichText::new(crate::tl!("Annotation Reuse")).strong());
            ui.radio_value(&mut q.reuse, QLeaderReuse::None, crate::tl!("None"));
            ui.radio_value(&mut q.reuse, QLeaderReuse::Next, crate::tl!("Reuse Next"));
            ui.radio_value(&mut q.reuse, QLeaderReuse::Current, crate::tl!("Reuse Current"));
        });
    });
}

/// The arrowhead's label: the dimension style's, a drawn arrowhead's or a block's name.
fn arrow_label(v: Option<&str>) -> String {
    match v {
        None => crate::tl!("Dimension style's").to_string(),
        Some(name) => cadcraft_engine::properties::ARROWHEADS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map_or_else(|| name.to_string(), |(_, label)| crate::i18n::t(label).to_string()),
    }
}

fn leader_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings, blocks: &[String]) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(crate::tl!("Leader Line")).strong());
            ui.radio_value(&mut q.spline, false, crate::tl!("Straight"));
            ui.radio_value(&mut q.spline, true, crate::tl!("Spline"));
            ui.add_space(8.0);
            ui.label(RichText::new(crate::tl!("Number of Points")).strong());
            let mut no_limit = q.max_points.is_none();
            if ui.checkbox(&mut no_limit, crate::tl!("No limit")).changed() {
                q.max_points = if no_limit { None } else { Some(3) };
            }
            ui.add_enabled_ui(!no_limit, |ui| {
                ui.horizontal(|ui| {
                    let mut n = q.max_points.unwrap_or(3);
                    let label = ui.label(crate::tl!("Maximum"));
                    if ui.add(egui::DragValue::new(&mut n).range(2..=64)).labelled_by(label.id).changed() && !no_limit {
                        q.max_points = Some(n);
                    }
                });
            });
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(crate::tl!("Arrowhead")).strong());
            let mut choice = q.arrowhead.clone();
            egui::ComboBox::from_id_salt("qleader_arrowhead").selected_text(arrow_label(choice.as_deref())).width(200.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, None, arrow_label(None));
                for (name, label) in cadcraft_engine::properties::ARROWHEADS {
                    ui.selectable_value(&mut choice, Some((*name).to_string()), crate::i18n::t(label));
                }
                if !blocks.is_empty() {
                    ui.separator();
                    for b in blocks {
                        ui.selectable_value(&mut choice, Some(b.clone()), b.as_str());
                    }
                }
            });
            q.arrowhead = choice;
            ui.add_space(8.0);
            ui.label(RichText::new(crate::tl!("Angle Constraints")).strong());
            egui::Grid::new("qleader_angles").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                for (i, label) in ["First segment", "Second segment"].into_iter().enumerate() {
                    let l = ui.label(crate::i18n::t(label));
                    let mut deg = (q.angles[i].to_degrees() * 1e6).round() / 1e6;
                    let r = ui.add(egui::DragValue::new(&mut deg).range(0.0..=360.0).suffix("°")).labelled_by(l.id);
                    if r.changed() {
                        q.angles[i] = deg.to_radians();
                    }
                    ui.end_row();
                }
            });
            ui.label(RichText::new(crate::tl!("0 is any angle")).small());
        });
    });
}

fn attachment_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings) {
    let labels = ["Top of top line", "Middle of top line", "Middle of multi-line text", "Middle of bottom line", "Bottom of bottom line"];
    egui::Grid::new("qleader_attach").num_columns(3).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
        ui.label(RichText::new(crate::tl!("Text on left side")).strong());
        ui.label("");
        ui.label(RichText::new(crate::tl!("Text on right side")).strong());
        ui.end_row();
        for (a, label) in QLeaderAttach::ALL.into_iter().zip(labels) {
            ui.radio_value(&mut q.attach_left, a, "").on_hover_text(crate::i18n::t(label));
            ui.label(crate::i18n::t(label));
            ui.radio_value(&mut q.attach_right, a, "").on_hover_text(crate::i18n::t(label));
            ui.end_row();
        }
    });
    ui.checkbox(&mut q.underline, crate::tl!("Underline bottom line"));
}

#[cfg(test)]
mod tests;
