//! Leader Settings: QLEADER's Settings dialog, shown while the running QLEADER waits on it
//! ([`cadcraft_engine::Session::settings_dialog`]). Its three tabs follow Autodesk's page
//! (<https://help.autodesk.com/view/ACD/2024/ENU/?guid=GUID-3351DB2D-FDD5-42AD-981F-782862C524BD>):
//! Annotation, Leader Line & Arrow and Attachment. OK sets the settings with `qleader.settings`
//! (the same checks as automation) and answers Enter, back to the first leader point; Cancel
//! answers Enter alone. The draft belongs to the drawing and command that opened the dialog.

use cadcraft_engine::{Input, QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderSettings};
use craft::behavior::ColumnWidth;
use craft::theme::ControlSize;
use craft::theme::variant::Tone;
use craft::ui::buttons::{ActiveLook, Button, ToggleButton};
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, Outbox, Props, Show, ShowContainer, Sizing};
use craft::ui::contract::{LabelKind, SideLabel};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::style::TypeRole;
use craft::ui::text::NumberField;
use serde_json::{Value, json};

use crate::CadApp;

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
    /// The size HostStyle will report when the dialog next measures its body.
    last_body: Option<egui::Vec2>,
    /// Incremented after an arrowhead pick so Craft's click-armed wheel state on the old id is disarmed.
    arrowhead_epoch: u64,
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
        app.qleader_dlg = Some(QLeaderDlgState {
            draft: app.session.last_used.qleader.clone(),
            tab: 0,
            owner: who,
            error: None,
            shown_at: now,
            last_body: None,
            arrowhead_epoch: 0,
        });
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
    // Opening the arrowhead list gives it the next Enter or Escape, even on the frame it closes.
    let takes_keys = !modal && !recording && !crate::framework::overlay_open(app, ctx);
    let enter = takes_keys && ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !crate::framework::widget_has_keyboard(ctx);
    let escaping = takes_keys && (crate::framework::escape_pressed(ctx) || !craft::ui::runtime::keys::escape_places(ctx).is_empty());
    let blocks: Vec<String> = app
        .session
        .doc()
        .map(|d| d.blocks.values().filter(|b| !b.anonymous && !b.name.starts_with('*')).map(|b| b.name.clone()).collect())
        .unwrap_or_default();
    let language = app.language();
    let mut answers = Vec::new();
    let Some(st) = app.qleader_dlg.as_mut() else { return };
    let fresh = st.shown_at == now;
    let id = egui::Id::unique(("Leader Settings", st.owner.0, st.owner.1));
    let (mut host, placement) = crate::dialogs::ToolPlacement::mount(ctx, id);
    let form = SettingsForm {
        placement,
        shown: (st.tab, params(&st.draft).to_string(), st.error.clone(), st.last_body, st.arrowhead_epoch),
        st,
        language,
        modal,
        takes_keys,
        escaping,
        fresh,
        blocks: &blocks,
        answers: Outbox::new(&mut answers),
    };
    let _ = MemoView::new(id, form, |form, host| {
        let dialog = Dialog::new(crate::tl!("Leader Settings")).opened(Bind::given(true)).closable(false);
        let window = form.placement.show(host, dialog, |ui| show_form(form, ui));
        // An Escape before the dialog has been drawn for this command is not a cancel; the one that
        // cancels is used up, so the command line does not also act on it.
        if form.takes_keys && !form.fresh && window.escaped {
            crate::framework::take_fresh_escape(host.ctx());
            form.answers.send(Done::Cancel);
        }
    })
    .show(&mut host);
    let mut done = answers.pop().unwrap_or(Done::No);
    if enter && matches!(done, Done::No) {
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

/// Let the framework replay the settled form during drawing repaints. The command input,
/// page and error are the complete display state. Only real interactions send an answer.
#[derive(MemoProps)]
struct SettingsForm<'a> {
    placement: crate::dialogs::ToolPlacement,
    shown: (usize, String, Option<String>, Option<egui::Vec2>, u64),
    #[memo_props(covered_by = "shown", reason = "the page, draft, error, last measured size and arrowhead id epoch cover all form inputs")]
    st: &'a mut QLeaderDlgState,
    language: &'static str,
    modal: bool,
    takes_keys: bool,
    escaping: bool,
    fresh: bool,
    blocks: &'a [String],
    answers: Outbox<'a, Done>,
}

fn show_form(form: &mut SettingsForm<'_>, ui: &mut egui::Ui) {
    let st = &mut *form.st;
    let mtext = st.draft.annotation == QLeaderAnnotation::MText;
    if st.tab == 2 && !mtext {
        st.tab = 0;
    }
    Row::new().theme(crate::framework::dialog_controls()).show(ui, |ui, _| {
        for (i, label) in TABS.into_iter().enumerate() {
            let tab = ToggleButton::new(crate::i18n::t(label), Bind::given(st.tab == i)).enabled(i != 2 || mtext).sizing(Sizing::Content);
            // Keep the ordinary tab padding in both modes. Only the light theme has
            // dark ink on a pale selection in place of the default solid active face.
            let tab = if crate::theme::active() == egui::Theme::Light { tab.active_look(ActiveLook::Pressed) } else { tab };
            let tab = tab.show(ui);
            if tab.clicks > 0 {
                st.tab = i;
            }
        }
    });
    crate::dialogs::rule(ui);
    match st.tab {
        0 => annotation_tab(ui, &mut st.draft),
        1 => leader_tab(ui, &mut st.draft, &mut st.arrowhead_epoch, form.blocks),
        _ => attachment_tab(ui, &mut st.draft),
    }
    if let Some(e) = &st.error {
        crate::dialogs::rule(ui);
        Text::new(e.clone()).tone(Tone::Warn).show(ui);
    }
    crate::dialogs::rule(ui);
    Row::new().show(ui, |ui, _| {
        // A button focused by Tab is clicked by Enter, which a modal over the dialog takes.
        if Button::new(crate::tl!("OK")).show(ui).clicked() && !form.modal {
            form.answers.send(Done::Ok);
        }
        if Button::new(crate::tl!("Cancel")).show(ui).clicked() && !form.modal {
            form.answers.send(Done::Cancel);
        }
    });
    // HostStyle measures from the previous pass. After a change of page, language
    // or error, replay only once the dialog has measured the new body.
    let size = ui.min_rect().size();
    if st.last_body.replace(size) != Some(size) {
        craft::ui::runtime::frame::request_repaint(ui.ctx());
    }
}

fn annotation_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings) {
    Row::new().theme(crate::framework::dialog_controls()).gap(Gap::CardColumn).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            let title = crate::tl!("Annotation Type");
            Text::new(title).role(TypeRole::BodyStrong).show(ui);
            RadioGroup::new(title, Bind::bound(&mut q.annotation)).show(ui, |ui, _| {
                for (v, label) in [
                    (QLeaderAnnotation::MText, "MText"),
                    (QLeaderAnnotation::Copy, "Copy an Object"),
                    (QLeaderAnnotation::Tolerance, "Tolerance"),
                    (QLeaderAnnotation::Block, "Block Reference"),
                    (QLeaderAnnotation::None, "None"),
                ] {
                    Radio::new(v).size(ControlSize::Sm).label(crate::i18n::t(label)).show(ui);
                }
            });
        });
        Stack::new().show(ui, |ui, _| {
            Text::new(crate::tl!("MText options")).role(TypeRole::BodyStrong).show(ui);
            let mtext = q.annotation == QLeaderAnnotation::MText;
            Checkbox::new(Bind::bound(&mut q.prompt_width)).size(ControlSize::Sm).label(crate::tl!("Prompt for width")).enabled(mtext).show(ui);
            Checkbox::new(Bind::bound(&mut q.left_justify)).size(ControlSize::Sm).label(crate::tl!("Always left justify")).enabled(mtext).show(ui);
            let title = crate::tl!("Annotation Reuse");
            Text::new(title).role(TypeRole::BodyStrong).show(ui);
            RadioGroup::new(title, Bind::bound(&mut q.reuse)).show(ui, |ui, _| {
                Radio::new(QLeaderReuse::None).size(ControlSize::Sm).label(crate::tl!("None")).show(ui);
                Radio::new(QLeaderReuse::Next).size(ControlSize::Sm).label(crate::tl!("Reuse Next")).show(ui);
                Radio::new(QLeaderReuse::Current).size(ControlSize::Sm).label(crate::tl!("Reuse Current")).show(ui);
            });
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

fn leader_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings, arrowhead_epoch: &mut u64, blocks: &[String]) {
    Row::new().theme(crate::framework::dialog_controls()).gap(Gap::CardColumn).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            let title = crate::tl!("Leader Line");
            Text::new(title).role(TypeRole::BodyStrong).show(ui);
            RadioGroup::new(title, Bind::bound(&mut q.spline)).show(ui, |ui, _| {
                Radio::new(false).size(ControlSize::Sm).label(crate::tl!("Straight")).show(ui);
                Radio::new(true).size(ControlSize::Sm).label(crate::tl!("Spline")).show(ui);
            });
            Text::new(crate::tl!("Number of Points")).role(TypeRole::BodyStrong).show(ui);
            let mut no_limit = q.max_points.is_none();
            if Checkbox::new(Bind::bound(&mut no_limit)).size(ControlSize::Sm).label(crate::tl!("No limit")).show(ui).response.changed() {
                q.max_points = if no_limit { None } else { Some(3) };
            }
            Row::new().show(ui, |ui, _| {
                let label = crate::tl!("Maximum");
                Text::new(label).enabled(!no_limit).show(ui);
                let field = NumberField::named(label, Bind::given(q.max_points.unwrap_or(3) as f64))
                    .enabled(!no_limit)
                    .range(2.0..=64.0)
                    .whole_only(true)
                    .max_decimals(0)
                    .sizing(Sizing::Content)
                    .show(ui)
                    .edit;
                if let Some(value) = field.events.landed()
                    && !no_limit
                {
                    q.max_points = Some(*value as usize);
                }
                if field.submitted {
                    crate::framework::release_focus_if_focused(ui.ctx(), field.response.id);
                }
            });
        });
        Stack::new().show(ui, |ui, _| {
            let title = crate::tl!("Arrowhead");
            Text::new(title).role(TypeRole::BodyStrong).show(ui);
            let mut entries = vec![Entry::new(None, arrow_label(None))];
            entries.extend(
                cadcraft_engine::properties::ARROWHEADS.iter().map(|(name, label)| Entry::new(Some((*name).to_owned()), crate::i18n::t(label))),
            );
            if !blocks.is_empty() {
                entries.push(Entry::separator());
                entries.extend(blocks.iter().map(|b| Entry::new(Some(b.clone()), b.clone())));
            }
            let shown = arrow_label(q.arrowhead.as_deref());
            let arrow = crate::framework::select(title, Bind::given(q.arrowhead.clone()), &entries)
                .id_salt(("qleader_arrowhead", *arrowhead_epoch))
                .unlisted_label(shown)
                .show(ui);
            if let Some(picked) = arrow.events.committed() {
                q.arrowhead.clone_from(picked);
                crate::framework::release_focus_if_focused(ui.ctx(), arrow.response.id);
                *arrowhead_epoch = arrowhead_epoch.wrapping_add(1);
                craft::ui::runtime::frame::request_repaint(ui.ctx());
            }
            Text::new(crate::tl!("Angle Constraints")).role(TypeRole::BodyStrong).show(ui);
            Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("qleader_angles").show(ui, |ui, _| {
                for (angle, label) in q.angles.iter_mut().zip(["First segment", "Second segment"]) {
                    let label = crate::i18n::t(label);
                    Text::new(label).show(ui);
                    let deg = (angle.to_degrees() * 1e6).round() / 1e6;
                    let field = NumberField::named(label, Bind::given(deg))
                        .unit("°")
                        .range(0.0..=360.0)
                        .max_decimals(6)
                        .step(1.0)
                        .step_keeps_decimals()
                        .sizing(Sizing::Content)
                        .show(ui)
                        .edit;
                    if let Some(value) = field.events.landed() {
                        *angle = value.to_radians();
                    }
                    if field.submitted {
                        crate::framework::release_focus_if_focused(ui.ctx(), field.response.id);
                    }
                }
            });
            Text::new(crate::tl!("0 is any angle")).role(TypeRole::Caption).show(ui);
        });
    });
}

fn attachment_tab(ui: &mut egui::Ui, q: &mut QLeaderSettings) {
    let labels =
        ["Top of top line", "Middle of top line", "Middle of multi-line text", "Middle of bottom line", "Bottom of bottom line"].map(crate::i18n::t);
    let left = crate::tl!("Text on left side");
    let right = crate::tl!("Text on right side");
    // Each side has its own keyboard group. Keep each description in its radio's grid row
    // so the shared text stays aligned when the font or the control height changes.
    Row::new().theme(crate::framework::dialog_controls()).gap(Gap::CardColumn).show(ui, |ui, _| {
        for (title, value, captions) in [(left, &mut q.attach_left, true), (right, &mut q.attach_right, false)] {
            RadioGroup::new(title, Bind::bound(value)).show(ui, |ui, _| {
                let columns: &'static [_] = if captions { &[ColumnWidth::Content; 2] } else { &[ColumnWidth::Content] };
                Grid::new(columns).fit(GridFit::Fixed).show(ui, |ui, grid| {
                    Text::new(title).role(TypeRole::BodyStrong).show(ui);
                    if captions {
                        Text::new("").show(ui);
                    }
                    for (i, (a, label)) in QLeaderAttach::ALL.into_iter().zip(labels).enumerate() {
                        let radio = Radio::new(a).size(ControlSize::Sm).tooltip(label);
                        grid.labelled(ui, i, label.into(), SideLabel::new().kind(LabelKind::Hidden), radio);
                        if captions {
                            Text::new(label).show(ui);
                        }
                    }
                });
            });
        }
    });
    Row::new().theme(crate::framework::dialog_controls()).show(ui, |ui, _| {
        Checkbox::new(Bind::bound(&mut q.underline)).size(ControlSize::Sm).label(crate::tl!("Underline bottom line")).show(ui);
    });
}

#[cfg(test)]
mod tests;
