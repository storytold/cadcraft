//! The Array window (ARRAYRECT, ARRAYPOLAR): a second view of the **running** command. The command
//! line keeps its prompts and the canvas keeps its preview; the window reads and writes the live
//! parameters ([`cadcraft_engine::ArrayLive`]), so an edit on either side shows on the other.
//!
//! Double-clicking an associative array opens the same window on that array (#3648): it shows the
//! array's parameters, and OK changes what was edited through ARRAYEDIT, as one undo step.

use cadcraft_doc::{ArrayKind, Drawing, EntityKind, Handle, Space};
use cadcraft_engine::{ArrayLive, ArrayLiveKind};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

/// An associative array being edited in the window.
#[derive(Clone, Debug)]
pub struct ArrayEdit {
    /// The array's block reference.
    pub handle: Handle,
    /// The parameters the array had when the window opened: OK sends only what differs.
    pub before: ArrayLive,
    /// The parameters as shown and edited.
    pub values: ArrayLive,
}

/// The window while it is open.
#[derive(Clone, Debug, Default)]
pub struct ArrayDlgState {
    /// The array being edited; `None` while the window is a view of a running ARRAYRECT or
    /// ARRAYPOLAR.
    pub edit: Option<ArrayEdit>,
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
    app.array_dlg = Some(ArrayDlgState { edit: None, error: None, hint: None, error_new: false, error_seen: false, uid, space });
    app.ui.dialog = Some("array".into());
}

/// The angle between the items of a polar array, degrees, as the commands derive it.
fn between(items: u64, fill: f64) -> f64 {
    let full = (fill.abs() - 360.0).abs() < 1e-9;
    match items {
        0 | 1 => fill,
        n if full => fill / n as f64,
        n => fill / (n - 1) as f64,
    }
}

/// The fill angle that gives `b` degrees between `items` items, by the commands' rule; `None` when
/// there is none (ARRAYEDIT refuses such a value on OK with its own message).
fn fill_for_between(items: u64, b: f64) -> Option<f64> {
    if !b.is_finite() || b.abs() < 1e-9 {
        return None;
    }
    let n = items.max(1) as f64;
    let fill = if (b.abs() * n - 360.0).abs() < 1e-9 { 360.0 * b.signum() } else { b * (n - 1.0).max(1.0) };
    (fill.abs() <= 360.0 + 1e-9).then(|| fill.clamp(-360.0, 360.0))
}

/// The parameters of associative array `h` as the window shows them (a polar centre in world
/// coordinates), or `None` when `h` is not one.
fn array_values(d: &Drawing, h: Handle) -> Option<ArrayLive> {
    let e = d.entity(h)?;
    let p = d.array_params(e)?;
    let EntityKind::Insert(ins) = &e.kind else { return None };
    let to_world = ins.transform(d.block(&ins.block)?.base.xy());
    let levels = u64::from(p.levels);
    Some(match &p.kind {
        ArrayKind::Rect(r) => ArrayLive {
            kind: ArrayLiveKind::Rectangular,
            cols: u64::from(r.cols),
            rows: u64::from(r.rows),
            col_spacing: r.col_spacing,
            row_spacing: r.row_spacing,
            levels,
            level_spacing: p.level_spacing,
            row_elevation: r.row_elevation,
            associative: true,
            items: 0,
            fill: 0.0,
            rotate: false,
            center: None,
            between: None,
        },
        ArrayKind::Polar(k) => ArrayLive {
            kind: ArrayLiveKind::Polar,
            cols: 0,
            rows: u64::from(k.rows),
            col_spacing: 0.0,
            row_spacing: k.row_spacing,
            levels,
            level_spacing: p.level_spacing,
            row_elevation: k.row_elevation,
            associative: true,
            items: u64::from(k.items),
            fill: k.fill,
            rotate: k.rotate,
            center: Some(to_world.apply(k.center)),
            between: Some(between(u64::from(k.items), k.fill)),
        },
    })
}

/// Open the window on associative array `h` (a double-click on it). False, and nothing opens, when
/// `h` is not an associative array of the current drawing.
pub fn open_edit(app: &mut CadApp, h: Handle) -> bool {
    let Some((uid, space, values)) = app.session.state().ok().and_then(|st| Some((st.uid, st.edit_space(), array_values(&st.doc, h)?))) else {
        return false;
    };
    let edit = ArrayEdit { handle: h, before: values.clone(), values };
    app.array_dlg = Some(ArrayDlgState { edit: Some(edit), uid, space, ..ArrayDlgState::default() });
    app.ui.dialog = Some("array".into());
    true
}

/// The ARRAYEDIT parameters that change array `edit.handle` from `edit.before` to `edit.values`:
/// only what was edited, so an untouched value is not rounded through the window.
fn edit_params(edit: &ArrayEdit) -> Value {
    let (b, v) = (&edit.before, &edit.values);
    let mut p = serde_json::Map::new();
    p.insert("handle".into(), json!(edit.handle.hex()));
    let mut put = |key: &str, changed: bool, value: Value| {
        if changed {
            p.insert(key.into(), value);
        }
    };
    put("rows", v.rows != b.rows, json!(v.rows));
    put("rowSpacing", v.row_spacing != b.row_spacing, json!(v.row_spacing));
    put("rowElevation", v.row_elevation != b.row_elevation, json!(v.row_elevation));
    put("levels", v.levels != b.levels, json!(v.levels));
    put("levelSpacing", v.level_spacing != b.level_spacing, json!(v.level_spacing));
    match v.kind {
        ArrayLiveKind::Rectangular => {
            put("cols", v.cols != b.cols, json!(v.cols));
            put("colSpacing", v.col_spacing != b.col_spacing, json!(v.col_spacing));
        }
        ArrayLiveKind::Polar => {
            put("items", v.items != b.items, json!(v.items));
            put("rotate", v.rotate != b.rotate, json!(v.rotate));
            if let (Some(c), true) = (v.center, v.center != b.center) {
                put("center", true, json!([c.x, c.y]));
            }
            // A valid angle between has already set the fill angle (`sync_polar`). One that gives
            // no fill angle goes to ARRAYEDIT as typed, which refuses it with its own message.
            if v.between != b.between && v.fill == b.fill && v.items == b.items {
                put("angleBetween", true, json!(v.between));
            } else {
                put("angle", v.fill != b.fill, json!(v.fill));
            }
        }
    }
    Value::Object(p)
}

/// Keep the polar fields consistent while editing: an edited angle between sets the fill angle,
/// and a new item count or fill angle sets the angle between. `prev` is the last frame's values.
fn sync_polar(prev: &ArrayLive, v: &mut ArrayLive) {
    if v.kind != ArrayLiveKind::Polar {
        return;
    }
    if v.between != prev.between {
        if let Some(f) = v.between.and_then(|b| fill_for_between(v.items, b)) {
            v.fill = f;
        }
    } else if v.items != prev.items || v.fill != prev.fill {
        v.between = Some(between(v.items, v.fill));
    }
}

/// OK on an edited array: ARRAYEDIT with what changed. True when the window closes; a refused
/// value is shown in the window, which stays open with the array unchanged.
fn ok_edit(app: &mut CadApp) -> bool {
    let Some(edit) = app.array_dlg.as_ref().and_then(|st| st.edit.clone()) else { return true };
    let params = edit_params(&edit);
    // Only the handle: nothing to change.
    if params.as_object().is_some_and(|o| o.len() > 1)
        && let Err(e) = app.run("arrayedit", params)
    {
        if let Some(st) = app.array_dlg.as_mut() {
            st.error = Some(e);
            st.error_new = true;
            st.error_seen = false;
        }
        return false;
    }
    app.array_dlg = None;
    true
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
}

/// A clamped 1..=1_000_000 DragValue; returns the widget response so the caller can label it.
fn count_field(ui: &mut egui::Ui, v: &mut u32) -> egui::Response {
    ui.add(egui::DragValue::new(v).range(1..=1_000_000))
}

/// The fields both kinds have; the counts come back through the caller's locals. `associative`
/// shows the Associative check box (a new array only: an existing one stays associative).
fn common_fields(ui: &mut egui::Ui, rows: &mut u32, levels: &mut u32, live: &mut ArrayLive, associative: bool) -> (bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    egui::Grid::new("array_common").num_columns(2).spacing(egui::vec2(12.0, 6.0)).show(ui, |ui| {
        let label = ui.label(crate::tl!("Rows"));
        let r = count_field(ui, rows).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Levels"));
        let r = count_field(ui, levels).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Row spacing"));
        let r = ui.add(egui::DragValue::new(&mut live.row_spacing).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Level spacing"));
        let r = ui.add(egui::DragValue::new(&mut live.level_spacing).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Row elevation"));
        let r = ui.add(egui::DragValue::new(&mut live.row_elevation).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
    });
    if associative {
        let r = ui.checkbox(&mut live.associative, crate::tl!("Associative"));
        changed |= r.changed();
        lost_focus |= r.lost_focus();
    }
    (changed, lost_focus)
}

/// The rectangular-only fields.
fn rect_fields(ui: &mut egui::Ui, cols: &mut u32, live: &mut ArrayLive) -> (bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    egui::Grid::new("array_rect").num_columns(2).spacing(egui::vec2(12.0, 6.0)).show(ui, |ui| {
        let label = ui.label(crate::tl!("Columns"));
        let r = count_field(ui, cols).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Column spacing"));
        let r = ui.add(egui::DragValue::new(&mut live.col_spacing).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
    });
    (changed, lost_focus)
}

/// The polar-only fields. "Pick center" (shown with `pick`, while a command runs) asks the running
/// command for the point; the window stays.
fn polar_fields(ui: &mut egui::Ui, center: &mut Vec2, items: &mut u32, live: &mut ArrayLive, action: &mut Action, pick: bool) -> (bool, bool) {
    let mut changed = false;
    let mut lost_focus = false;
    egui::Grid::new("array_polar").num_columns(2).spacing(egui::vec2(12.0, 6.0)).show(ui, |ui| {
        let label = ui.label(crate::tl!("Center X"));
        let r = ui.add(egui::DragValue::new(&mut center.x).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Center Y"));
        let r = ui.add(egui::DragValue::new(&mut center.y).speed(0.1)).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        if pick {
            ui.label("");
            let r = ui.button(crate::tl!("Pick center"));
            lost_focus |= r.lost_focus();
            if r.clicked() {
                *action = Action::PickCenter;
            }
            ui.end_row();
        }
        let label = ui.label(crate::tl!("Items"));
        let r = count_field(ui, items).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        let mut between = live.between.unwrap_or(0.0);
        let label = ui.label(crate::tl!("Angle between"));
        let r = ui.add(egui::DragValue::new(&mut between).speed(0.1).suffix("°")).labelled_by(label.id);
        if r.changed() {
            live.between = Some(between);
            changed = true;
        }
        lost_focus |= r.lost_focus();
        ui.end_row();
        let label = ui.label(crate::tl!("Fill angle"));
        let r = ui.add(egui::DragValue::new(&mut live.fill).speed(1.0).suffix("°")).labelled_by(label.id);
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
        ui.label("");
        let r = ui.checkbox(&mut live.rotate, crate::tl!("Rotate items"));
        changed |= r.changed();
        lost_focus |= r.lost_focus();
        ui.end_row();
    });
    (changed, lost_focus)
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
                s.error = Some(e.to_string());
                s.error_new = true;
                s.error_seen = false;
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
    let editing = st.edit.is_some();
    let live = if let Some(ed) = &st.edit {
        // The array erased, undone or no longer associative: nothing left to edit.
        let is_array = app.session.state().ok().is_some_and(|s| {
            s.doc
                .entity(ed.handle)
                .is_some_and(|e| matches!(&e.kind, EntityKind::Insert(i) if s.doc.block(&i.block).is_some_and(|b| b.array.is_some())))
        });
        if !is_array {
            app.array_dlg = None;
            *open = false;
            return;
        }
        ed.values.clone()
    } else if let Some(live) = app.session.array_live() {
        live
    } else {
        // A transparent command suspended the array: keep the window and its state, draw nothing.
        let array_suspended = app.session.suspended.as_ref().is_some_and(|r| r.machine.array_live().is_some());
        if array_suspended {
            return;
        }
        app.array_dlg = None;
        *open = false;
        return;
    };
    let selecting = !editing && app.session.current_prompt().is_some_and(|p| p.accept.select);
    let title = match live.kind {
        ArrayLiveKind::Rectangular => crate::tl!("Rectangular Array"),
        ArrayLiveKind::Polar => crate::tl!("Polar Array"),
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
    egui::Window::new(title)
        .id(egui::Id::unique("array_dialog"))
        .open(open)
        .collapsible(false)
        .resizable(true)
        .max_size(ctx.input(|i| i.viewport_rect()).size() - egui::vec2(16.0, 16.0))
        .show(ctx, |ui| {
            // The parameter fields scroll; the error, hint and buttons stay outside.
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                let fields = ui.add_enabled_ui(!selecting, |ui| {
                    let mut lost_focus = false;
                    let (changed, lf) = match live.kind {
                        ArrayLiveKind::Rectangular => rect_fields(ui, &mut cols, &mut edited),
                        ArrayLiveKind::Polar => polar_fields(ui, &mut center, &mut items, &mut edited, &mut action, !editing),
                    };
                    lost_focus |= lf;
                    let (common_changed, common_lf) = common_fields(ui, &mut rows, &mut levels, &mut edited, !editing);
                    lost_focus |= common_lf;
                    (changed | common_changed, lost_focus)
                });
                changed |= fields.inner.0;
                lost_focus |= fields.inner.1;
            });
            if let Some(e) = &st.error {
                ui.colored_label(Tokens::get().warn, e);
            }
            if let Some(h) = &st.hint {
                ui.label(crate::i18n::t(h));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!selecting, egui::Button::new(crate::tl!("OK"))).clicked() {
                    action = Action::Ok;
                }
                if ui.button(crate::tl!("Cancel")).clicked() {
                    action = Action::Cancel;
                }
                if selecting {
                    ui.label(crate::tl!("Select objects first"));
                }
            });
        });
    edited.cols = u64::from(cols);
    edited.rows = u64::from(rows);
    edited.levels = u64::from(levels);
    edited.items = u64::from(items);
    if live.kind == ArrayLiveKind::Polar && live.center.is_some() {
        edited.center = Some(center);
    }
    if editing {
        // An existing array changes on OK only; until then the window keeps the edited values.
        sync_polar(&live, &mut edited);
        if let Some(s) = app.array_dlg.as_mut() {
            if changed {
                s.error = None;
                s.error_new = false;
                s.error_seen = false;
            }
            if let Some(ed) = s.edit.as_mut() {
                ed.values = edited;
            }
        }
    } else {
        // Only the running command draws; a refused value is reported and the old one stays.
        apply_live(app, &edited, changed);
    }
    match action {
        Action::Ok => {
            if if editing { ok_edit(app) } else { ok(app) } {
                *open = false;
            }
        }
        Action::Cancel => {
            if !editing {
                app.session.cancel();
            }
            app.array_dlg = None;
            *open = false;
        }
        Action::PickCenter => {
            app.session.array_pick_center();
        }
        // The window's X: Cancel.
        Action::None if !*open => {
            if !editing {
                app.session.cancel();
            }
            app.array_dlg = None;
        }
        Action::None => {}
    }
    // End-of-frame error lifecycle: a blur clears an error the user has already seen.
    if let Some(s) = app.array_dlg.as_mut() {
        s.end_frame(lost_focus);
    }
}

#[cfg(test)]
mod tests;
