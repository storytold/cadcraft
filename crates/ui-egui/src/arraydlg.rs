//! The Array window (ARRAYRECT, ARRAYPOLAR): a second view of the **running** command. The command
//! line keeps its prompts and the canvas keeps its preview; the window reads and writes the live
//! parameters ([`cadcraft_engine::ArrayLive`]), so an edit on either side shows on the other.

use cadcraft_doc::Space;
use cadcraft_engine::{ArrayLive, ArrayLiveKind};
use cadcraft_geom::Vec2;
use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::text::NumberField;

use crate::CadApp;

/// The window while it is open.
#[derive(Clone, Debug, Default)]
pub struct ArrayDlgState {
    /// The last refused value, shown in the window.
    pub error: Option<String>,
    /// The error was set in the current frame and has not been painted yet.
    pub error_new: bool,
    /// The error has been painted at least once (so the user has seen it).
    pub error_seen: bool,
    /// Raw (untranslated) prompt message of a refused OK, shown under the fields.
    pub hint: Option<String>,
    /// The drawing the window belongs to (`DocState::uid`).
    pub uid: u64,
    /// The space it belongs to (`DocState::edit_space`).
    pub space: Space,
}

impl ArrayDlgState {
    /// End-of-frame error lifecycle: a blur clears an error the user has already seen.
    fn end_frame(&mut self, lost_focus: bool) {
        if lost_focus && self.error_seen {
            self.error = None;
            self.error_new = false;
            self.error_seen = false;
        }
        if self.error_new {
            self.error_new = false;
            self.error_seen = true;
        }
    }
}

/// The command each array kind runs.
fn command(kind: ArrayLiveKind) -> &'static str {
    match kind {
        ArrayLiveKind::Rectangular => "arrayrect",
        ArrayLiveKind::Polar => "arraypolar",
    }
}

/// Start the real command and open the window on it.
pub fn open(app: &mut CadApp, kind: ArrayLiveKind) {
    let (uid, space) = {
        let Ok(st) = app.session.state() else { return };
        (st.uid, st.edit_space())
    };
    // The session, not `CadApp::start`: that one would come back here through the UI commands.
    if let Err(e) = app.session.start(command(kind)) {
        app.session.echo(e.to_string());
        return;
    }
    app.array_dlg = Some(ArrayDlgState { error: None, hint: None, error_new: false, error_seen: false, uid, space });
    app.ui.dialog = Some("array".into());
}

/// Whether repeating `id` from an empty command line opens this window again. True for the
/// commands whose window `open`/`open_edit` starts an engine command directly, so they become
/// the session's `last_command`; a future window+start command is added here.
pub fn owns_repeat(id: &str) -> bool {
    matches!(id, "arrayrect" | "arraypolar" | "arrayedit")
}

/// Start ARRAYEDIT and open the window on it. X ends the command like Esc and keeps the changes;
/// UNDO takes them back.
pub fn open_edit(app: &mut CadApp) {
    let (uid, space) = {
        let Ok(st) = app.session.state() else { return };
        (st.uid, st.edit_space())
    };
    // The session, not `CadApp::start`: that one would come back here through the UI commands.
    if let Err(e) = app.session.start("arrayedit") {
        app.session.echo(e.to_string());
        return;
    }
    app.array_dlg = Some(ArrayDlgState { error: None, hint: None, error_new: false, error_seen: false, uid, space });
    app.ui.dialog = Some("array".into());
}

/// OK: finish the running array. True when the window closes.
pub fn ok(app: &mut CadApp) -> bool {
    if let Some(st) = app.array_dlg.as_mut() {
        st.hint = None;
    }
    if app.session.array_live().is_none() {
        return true;
    }
    // An error is set: do not commit yet; the window stays open and the error is shown.
    if app.array_dlg.as_ref().is_some_and(|st| st.error.is_some()) {
        return false;
    }
    match app.session.commit_array() {
        Ok(true) => {
            app.array_dlg = None;
            true
        }
        Ok(false) => {
            // Say what the command is waiting for (the polar centre), not the keyword list.
            if let Some(p) = app.session.current_prompt()
                && !p.accept.select
                && let Some(st) = app.array_dlg.as_mut()
            {
                st.hint = Some(p.message.clone());
            }
            false
        }
        Err(e) => {
            if let Some(st) = app.array_dlg.as_mut() {
                st.error = Some(e.to_string());
            }
            false
        }
    }
}

enum Action {
    None,
    Ok,
    Cancel,
    PickCenter,
    Keyword(&'static str),
}

/// The live array stores whole counts. Opening a drawing must leave them unchanged.
fn count_field(ui: &mut egui::Ui, name: &'static str, v: &mut u32, label: egui::Id) -> (bool, bool) {
    let edit = NumberField::named(name, Bind::given(f64::from(*v)))
        .range(1.0..=1_000_000.0)
        .whole_only(true)
        .max_decimals(0)
        .sizing(Sizing::Content)
        .show(ui)
        .edit;
    let mut value = f64::from(*v);
    let response = live_number(edit, &mut value, label);
    *v = value as u32;
    response
}

/// Array geometry updates while the user types. Craft's changed flag covers a
/// commit, while a valid partial edit can already carry the next preview value.
/// Also reports when focus left the text part or Escape abandoned the edit so
/// a refused-value error clears without requiring another edit.
fn live_number(edit: craft::ui::contract::EditResponse<f64>, value: &mut f64, label: egui::Id) -> (bool, bool) {
    let next = edit.events.landed().copied();
    let mut response = edit.response;
    if let Some(next) = next
        && *value != next
    {
        *value = next;
        response.mark_changed();
    }
    (response.labelled_by(label).changed(), edit.text_lost_focus || edit.escaped)
}

/// The fields both kinds have; the counts come back through the caller's locals.
fn common_fields(ui: &mut egui::Ui, rows: &mut u32, levels: &mut u32, live: &mut ArrayLive, associative: bool) -> (bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("array_common").show(ui, |ui, _| {
        let label = Text::new(crate::tl!("Rows")).show(ui);
        let (edited, blurred) = count_field(ui, crate::tl!("Rows"), rows, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Levels")).show(ui);
        let (edited, blurred) = count_field(ui, crate::tl!("Levels"), levels, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Row spacing")).show(ui);
        let edit = NumberField::named(crate::tl!("Row spacing"), Bind::given(live.row_spacing))
            .step_keeps_decimals()
            .max_decimals(9)
            .step(0.1)
            .show(ui)
            .edit;
        let (edited, blurred) = live_number(edit, &mut live.row_spacing, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Level spacing")).show(ui);
        let edit = NumberField::named(crate::tl!("Level spacing"), Bind::given(live.level_spacing))
            .step_keeps_decimals()
            .max_decimals(9)
            .step(0.1)
            .show(ui)
            .edit;
        let (edited, blurred) = live_number(edit, &mut live.level_spacing, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Row elevation")).show(ui);
        let edit = NumberField::named(crate::tl!("Row elevation"), Bind::given(live.row_elevation))
            .step_keeps_decimals()
            .max_decimals(9)
            .step(0.1)
            .show(ui)
            .edit;
        let (edited, blurred) = live_number(edit, &mut live.row_elevation, label.id);
        changed |= edited;
        lost_focus |= blurred;
    });
    if associative {
        let r = Checkbox::new(Bind::bound(&mut live.associative)).label(crate::tl!("Associative")).show(ui).response;
        changed |= r.changed();
        lost_focus |= r.lost_focus();
    }
    (changed, lost_focus)
}

/// The rectangular-only fields.
fn rect_fields(ui: &mut egui::Ui, cols: &mut u32, live: &mut ArrayLive) -> (bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("array_rect").show(ui, |ui, _| {
        let label = Text::new(crate::tl!("Columns")).show(ui);
        let (edited, blurred) = count_field(ui, crate::tl!("Columns"), cols, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Column spacing")).show(ui);
        let edit = NumberField::named(crate::tl!("Column spacing"), Bind::given(live.col_spacing))
            .step_keeps_decimals()
            .max_decimals(9)
            .step(0.1)
            .show(ui)
            .edit;
        let (edited, blurred) = live_number(edit, &mut live.col_spacing, label.id);
        changed |= edited;
        lost_focus |= blurred;
    });
    (changed, lost_focus)
}

/// The polar-only fields. "Pick center" asks the running command for the point; the window stays.
fn polar_fields(ui: &mut egui::Ui, center: &mut Vec2, items: &mut u32, live: &mut ArrayLive, action: &mut Action, pick: bool) -> (bool, bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    let mut center_changed = false;
    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("array_polar").show(ui, |ui, _| {
        let label = Text::new(crate::tl!("Center X")).show(ui);
        let edit = NumberField::named(crate::tl!("Center X"), Bind::given(center.x)).step_keeps_decimals().max_decimals(9).step(0.1).show(ui).edit;
        let (edited, blurred) = live_number(edit, &mut center.x, label.id);
        changed |= edited;
        center_changed |= edited;
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Center Y")).show(ui);
        let edit = NumberField::named(crate::tl!("Center Y"), Bind::given(center.y)).step_keeps_decimals().max_decimals(9).step(0.1).show(ui).edit;
        let (edited, blurred) = live_number(edit, &mut center.y, label.id);
        changed |= edited;
        center_changed |= edited;
        lost_focus |= blurred;

        if pick {
            Text::new("").show(ui);
            let r = Button::new(crate::tl!("Pick center")).show(ui).response;
            lost_focus |= r.lost_focus();
            if r.clicked() {
                *action = Action::PickCenter;
            }
        }
        let label = Text::new(crate::tl!("Items")).show(ui);
        let (edited, blurred) = count_field(ui, crate::tl!("Items"), items, label.id);
        changed |= edited;
        lost_focus |= blurred;

        let mut between = live.between.unwrap_or(0.0);
        let label = Text::new(crate::tl!("Angle between")).show(ui);
        let edit = NumberField::named(crate::tl!("Angle between"), Bind::given(between))
            .step_keeps_decimals()
            .max_decimals(9)
            .step(0.1)
            .unit("°")
            .show(ui)
            .edit;
        let (edited, blurred) = live_number(edit, &mut between, label.id);
        if edited {
            live.between = Some(between);
            changed = true;
        }
        lost_focus |= blurred;

        let label = Text::new(crate::tl!("Fill angle")).show(ui);
        let edit = NumberField::named(crate::tl!("Fill angle"), Bind::given(live.fill)).step_keeps_decimals().max_decimals(9).unit("°").show(ui).edit;
        let (edited, blurred) = live_number(edit, &mut live.fill, label.id);
        changed |= edited;
        lost_focus |= blurred;

        Text::new("").show(ui);
        let r = Checkbox::new(Bind::bound(&mut live.rotate)).label(crate::tl!("Rotate items")).show(ui).response;
        changed |= r.changed();
        lost_focus |= r.lost_focus();
    });
    (changed, lost_focus, center_changed)
}
/// The window's buttons: `OK` always, and `Cancel` only in create mode. In edit mode X ends the
/// command like Esc and keeps the changes; UNDO takes them back.
fn buttons(edit: bool) -> (&'static str, bool) {
    (crate::tl!("OK"), !edit)
}

/// Apply the window's edits, only when a widget reported a change this frame. A refused value is
/// reported in the window and the old one stays.
fn apply_live(app: &mut CadApp, edited: &ArrayLive, changed: bool) {
    if !changed {
        return;
    }
    match app.session.set_array_live(edited) {
        Ok(()) => {
            if let Some(s) = app.array_dlg.as_mut() {
                s.error = None;
                s.error_new = false;
                s.error_seen = false;
                s.hint = None;
            }
        }
        Err(e) => {
            if let Some(s) = app.array_dlg.as_mut() {
                let error = e.to_string();
                // Leaving the field can submit the same refused value again.
                s.error_seen &= s.error.as_ref() == Some(&error);
                s.error = Some(error);
                s.error_new = true;
            }
        }
    }
}

/// Draw the window while `app.ui.dialog == Some("array")`.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(st) = app.array_dlg.clone() else { return };
    let here = app.session.state().ok().map(|s| (s.uid, s.edit_space()));
    // A drawing change always closes the window, even while a command is suspended.
    if here != Some((st.uid, st.space)) {
        app.array_dlg = None;
        *open = false;
        return;
    }
    let Some(live) = app.session.array_live() else {
        // A transparent command suspended the array: keep the window and its state, draw nothing.
        let array_suspended = app.session.suspended.as_ref().is_some_and(|r| r.machine.array_live().is_some());
        if array_suspended {
            return;
        }
        app.array_dlg = None;
        *open = false;
        return;
    };
    let selecting = app.session.current_prompt().is_some_and(|p| p.accept.select);
    let title = if live.edit {
        crate::tl!("Edit Array")
    } else {
        match live.kind {
            ArrayLiveKind::Rectangular => crate::tl!("Rectangular Array"),
            ArrayLiveKind::Polar => crate::tl!("Polar Array"),
        }
    };
    let mut edited = live.clone();
    let mut cols = live.cols.min(u64::from(u32::MAX)) as u32;
    let mut rows = live.rows.min(u64::from(u32::MAX)) as u32;
    let mut levels = live.levels.min(u64::from(u32::MAX)) as u32;
    let mut items = live.items.min(u64::from(u32::MAX)) as u32;
    let mut center = live.center.unwrap_or(Vec2::ZERO);
    let mut action = Action::None;
    let mut changed = false;
    let mut lost_focus = false;
    let mut center_changed = false;
    crate::dialogs::tool(ctx, egui::Id::unique("array_dialog"), Dialog::new(title.to_string()).opened(Bind::bound(open)).resizable(true), |ui| {
        // The parameter fields scroll; the error, hint and buttons stay outside.
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            let fields = ui.add_enabled_ui(!selecting, |ui| {
                let mut lost_focus = false;
                let (changed, lf, cc) = match live.kind {
                    ArrayLiveKind::Rectangular => {
                        let (changed, lf) = rect_fields(ui, &mut cols, &mut edited);
                        (changed, lf, true)
                    }
                    ArrayLiveKind::Polar => polar_fields(ui, &mut center, &mut items, &mut edited, &mut action, !live.edit),
                };
                lost_focus |= lf;
                let (common_changed, common_lf) = common_fields(ui, &mut rows, &mut levels, &mut edited, !live.edit);
                lost_focus |= common_lf;
                center_changed = cc;
                (changed | common_changed, lost_focus)
            });
            changed |= fields.inner.0;
            lost_focus |= fields.inner.1;
        });
        if let Some(e) = &st.error {
            Text::new(e.to_string()).tone(Tone::Warn).show(ui);
        }
        if let Some(h) = &st.hint {
            Text::new(crate::i18n::t(h).to_string()).show(ui);
        }
        crate::dialogs::rule(ui);
        Row::new().show(ui, |ui, _| {
            let (ok_label, cancel) = buttons(live.edit);
            if Button::new(ok_label).enabled(!selecting).show(ui).clicked() {
                action = Action::Ok;
            }
            if cancel && Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                action = Action::Cancel;
            }
            // Edit-only actions: sent to the running command only at the Main prompt.
            let at_main = app.session.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "REPlace"));
            if live.edit && at_main && !selecting {
                for (label, kw) in [
                    (crate::tl!("Source"), "Source"),
                    (crate::tl!("Replace"), "REPlace"),
                    (crate::tl!("Base point"), "Base point"),
                    (crate::tl!("Reset"), "RESet"),
                ] {
                    if Button::new(label).show(ui).clicked() {
                        action = Action::Keyword(kw);
                    }
                }
            }
            if selecting {
                Text::new(crate::tl!("Select objects first")).show(ui);
            }
        });
    });
    edited.cols = u64::from(cols);
    edited.rows = u64::from(rows);
    edited.levels = u64::from(levels);
    edited.items = u64::from(items);
    if live.kind == ArrayLiveKind::Polar && live.center.is_some() {
        edited.center = Some(center);
        if !center_changed {
            edited.center = None;
        }
    }
    // Only the running command draws; a refused value is reported and the old one stays.
    apply_live(app, &edited, changed);
    let had_error = app.array_dlg.as_ref().is_some_and(|s| s.error.is_some());
    if let Some(s) = app.array_dlg.as_mut() {
        s.end_frame(lost_focus);
    }
    // A field change (or clearing a displayed error) must repaint now so the canvas and dialog update.
    if changed || (had_error && app.array_dlg.as_ref().is_none_or(|s| s.error.is_none())) {
        ctx.request_repaint();
    }
    match action {
        Action::Ok => {
            if ok(app) {
                *open = false;
            }
        }
        Action::Cancel => {
            // Create only (the edit window has no Cancel): dismiss the command as before.
            app.session.cancel();
            app.array_dlg = None;
            *open = false;
        }
        Action::PickCenter => {
            app.session.array_pick_center();
        }
        Action::Keyword(k) => {
            // The command owns the flow: send the keyword and let it start its own sub-flow.
            if let Err(e) = app.session.input(cadcraft_engine::Input::Keyword(k.into())) {
                app.session.echo(e.to_string());
            }
        }
        // The window's X: in edit mode X ends the command like Esc and keeps the changes;
        // UNDO takes them back. Create cancels as before.
        Action::None if !*open => {
            app.session.cancel();
            app.array_dlg = None;
        }
        Action::None => {}
    }
}

#[cfg(test)]
mod tests;
