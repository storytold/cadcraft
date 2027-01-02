//! The Command Aliases dialog (ALIASEDIT typed or from a menu): the user's aliases next to the
//! built-in ones, Add, Edit and Remove, then OK or Apply. A built-in alias can be turned off and on
//! again. Edit on one adds a user alias: of the same name it wins over the built-in one, of another
//! name it takes its place, and the built-in one is turned off. The filter also finds commands no
//! alias starts; Add begins with the one picked. The dialog edits a copy and sends only the
//! differences to ALIASEDIT, so it never forgets the alias file REINIT reads.

use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer as _, TooltipSpec};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use std::collections::{BTreeMap, BTreeSet};

use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::display::Text;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use serde_json::{Map, Value, json};

use crate::CadApp;

/// The Add or Edit form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub alias: String,
    pub command: String,
    /// The user alias Edit was opened on (`None` when adding, or overriding a built-in).
    pub editing: Option<String>,
    /// The built-in alias Edit was opened on: saving under another name turns it off.
    pub built_in: Option<String>,
}

/// The dialog while open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AliasDlgState {
    /// The user aliases as edited: lower-case alias → command id.
    pub user: BTreeMap<String, String>,
    /// The user aliases ALIASEDIT holds now (OK and Apply send the difference).
    pub applied: BTreeMap<String, String>,
    /// The built-in aliases turned off as edited, and those ALIASEDIT holds off now.
    pub off: BTreeSet<String>,
    pub applied_off: BTreeSet<String>,
    /// The alias file loaded last, which REINIT reads again.
    pub file: Option<String>,
    pub selected: Option<String>,
    /// The command without an alias picked in the list: Add… starts with it.
    pub picked: Option<String>,
    pub filter: String,
    pub form: Option<Form>,
    pub error: Option<String>,
    /// The warnings the last imported file reported (skipped lines, external commands, unknown
    /// commands); the first few are shown in the dialog and all of them on the command line.
    pub warnings: Vec<String>,
    /// ALIASEDIT typed again while open: bring the window to the front on the next frame.
    pub raise: bool,
    /// Import… was clicked over aliases of the user's own: the dialog asks before a file replaces them.
    pub confirm_import: bool,
}

/// Whether Import… asks first: the file would replace the user's aliases or the edits not applied yet.
pub fn import_replaces_something(st: &AliasDlgState) -> bool {
    !st.user.is_empty() || !st.applied.is_empty() || st.off != st.applied_off
}

/// The built-in aliases an ALIASEDIT result lists as turned off.
fn turned_off(listing: &Value) -> BTreeSet<String> {
    listing.get("off").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// The user aliases, the built-in ones turned off and the alias file ALIASEDIT holds now.
fn current(app: &mut CadApp) -> (BTreeMap<String, String>, BTreeSet<String>, Option<String>) {
    let listing = app.session.execute("aliasedit", &json!({})).unwrap_or_default();
    let aliases = listing
        .get("aliases")
        .and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(a, c)| Some((a.clone(), c.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    (aliases, turned_off(&listing), listing.get("file").and_then(Value::as_str).map(str::to_string))
}

/// The built-in aliases: lower-case alias → command id, the first command naming it winning as
/// it does when typed. Aliases that are also command names never reach their command and are left out.
fn built_in() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for c in cadcraft_engine::command_specs() {
        for a in c.aliases {
            let a = a.to_ascii_lowercase();
            if cadcraft_engine::find_command(&a).is_none() {
                m.entry(a).or_insert_with(|| c.id.to_string());
            }
        }
    }
    m
}

/// Open the dialog on the aliases ALIASEDIT holds now.
pub fn open(app: &mut CadApp) {
    // Already open: keep the edits not applied yet.
    if app.ui.dialog.as_deref() == Some("aliasedit")
        && let Some(st) = app.alias_dlg.as_mut()
    {
        st.raise = true;
        return;
    }
    let (user, off, file) = current(app);
    app.alias_dlg = Some(AliasDlgState { applied: user.clone(), user, applied_off: off.clone(), off, file, ..Default::default() });
    app.ui.dialog = Some("aliasedit".into());
}

/// The alias and command a form names, with the rules ALIASEDIT applies, or why not.
fn check(form: &Form, user: &BTreeMap<String, String>) -> Result<(String, String), String> {
    if form.alias.trim().is_empty() {
        return Err(crate::tl!("Type an alias name.").into());
    }
    let name = cadcraft_engine::cmd::file::alias_name(&form.alias)?;
    if form.command.trim().trim_start_matches('*').trim().is_empty() {
        return Err(crate::tl!("Choose the command the alias starts.").into());
    }
    let Some(id) = cadcraft_engine::cmd::file::command_id(&form.command) else {
        return Err(crate::tf!("{command} is an unknown command.", command = form.command.trim().to_ascii_uppercase()));
    };
    let renamed_from = form.editing.as_ref().filter(|old| **old != name);
    if user.contains_key(&name) && form.editing.as_deref() != Some(name.as_str()) {
        return Err(crate::tf!("{alias} is already defined; select it and use Edit.", alias = name.to_ascii_uppercase()));
    }
    let after = user.len().saturating_add(usize::from(!user.contains_key(&name))).saturating_sub(usize::from(renamed_from.is_some()));
    if after > cadcraft_engine::cmd::file::MAX_ALIASES {
        return Err(crate::tf!("More than {n} aliases.", n = cadcraft_engine::cmd::file::MAX_ALIASES));
    }
    Ok((name, id))
}

/// Save alias: put the form's alias in the list, or say why not (the form stays open).
pub fn save_form(st: &mut AliasDlgState) {
    let Some(form) = st.form.clone() else { return };
    match check(&form, &st.user) {
        Ok((name, id)) => {
            if let Some(old) = &form.editing {
                st.user.remove(old);
            }
            if let Some(old) = form.built_in.filter(|old| *old != name) {
                st.off.insert(old);
            }
            st.user.insert(name.clone(), id);
            st.selected = Some(name);
            st.picked = None;
            st.form = None;
            st.error = None;
        }
        Err(e) => st.error = Some(e),
    }
}

/// Send the changes to ALIASEDIT; true when it took them all. ALIASEDIT applies aliases one by
/// one, so after a refusal the dialog reads back what it holds instead of assuming nothing changed.
/// The edits then go on top of what was read, so the next Apply does not undo a change a script made
/// while the dialog was open.
pub fn apply(app: &mut CadApp) -> bool {
    let Some(st) = app.alias_dlg.as_ref() else { return true };
    let set: Map<String, Value> = st.user.iter().filter(|(a, c)| st.applied.get(*a) != Some(*c)).map(|(a, c)| (a.clone(), json!(c))).collect();
    let remove: Vec<String> = st.applied.keys().filter(|a| !st.user.contains_key(*a)).cloned().collect();
    let (turn_off, turn_on): (Vec<String>, Vec<String>) = st.off.symmetric_difference(&st.applied_off).cloned().partition(|a| st.off.contains(a));
    let builtin: Map<String, Value> =
        turn_off.iter().map(|a| (a.clone(), json!(false))).chain(turn_on.iter().map(|a| (a.clone(), json!(true)))).collect();
    if set.is_empty() && remove.is_empty() && builtin.is_empty() {
        return true;
    }
    let r = app.run("aliasedit", json!({ "set": set, "remove": remove, "builtin": builtin }));
    let (applied, applied_off, file) = current(app);
    let Some(st) = app.alias_dlg.as_mut() else { return r.is_ok() };
    let edited: Vec<(String, String)> = set.keys().filter_map(|a| st.user.get_key_value(a)).map(|(a, c)| (a.clone(), c.clone())).collect();
    st.user = applied.clone();
    st.user.retain(|a, _| !remove.contains(a));
    st.user.extend(edited);
    st.off = applied_off.clone();
    st.off.retain(|a| !turn_on.contains(a));
    st.off.extend(turn_off);
    st.applied = applied;
    st.applied_off = applied_off;
    st.file = file;
    match r {
        Ok(_) => {
            st.error = None;
            true
        }
        Err(e) => {
            st.error = Some(e);
            false
        }
    }
}

/// Whether `path` names a `.pgp` file, whatever its case.
fn is_pgp(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pgp"))
}

/// Report a failed import in the dialog (when it is open) and on the command line; returns it so
/// the caller can too.
fn refused(app: &mut CadApp, msg: String) -> String {
    app.session.echo(msg.clone());
    if let Some(st) = app.alias_dlg.as_mut() {
        st.error = Some(msg.clone());
        st.warnings.clear();
    }
    msg
}

/// Load the `.pgp` alias file at `path` through ALIASEDIT, replacing the user aliases as typing
/// `ALIASEDIT {file}` does. The dialog refreshes to what ALIASEDIT holds now, so OK and Apply see
/// no pending difference; the file's warnings are kept for display. Non-`.pgp` and unreadable
/// files are ordinary errors, never a panic.
pub fn import(app: &mut CadApp, path: &str) -> Result<(), String> {
    if !is_pgp(path) {
        return Err(refused(app, format!("Import: {path} is not a .pgp alias file")));
    }
    match app.run("aliasedit", json!({ "file": path })) {
        Ok(v) => {
            let aliases: BTreeMap<String, String> = v
                .get("aliases")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(a, c)| Some((a.clone(), c.as_str()?.to_string()))).collect())
                .unwrap_or_default();
            let file = v.get("file").and_then(Value::as_str).unwrap_or(path).to_string();
            let loaded = v.get("loaded").and_then(Value::as_u64).unwrap_or(0);
            let warnings: Vec<String> = v
                .get("warnings")
                .and_then(Value::as_array)
                .map(|w| w.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            if let Some(dir) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
                app.ui.last_pgp_dir = Some(dir.to_string_lossy().to_string());
            }
            app.session.echo(format!("{loaded} command alias(es) imported from {path}."));
            for w in &warnings {
                app.session.echo(format!("Import {path}: {w}"));
            }
            if let Some(st) = app.alias_dlg.as_mut() {
                st.user = aliases.clone();
                st.applied = aliases;
                st.off = turned_off(&v);
                st.applied_off = st.off.clone();
                st.file = Some(file);
                st.form = None;
                st.selected = None;
                st.picked = None;
                st.error = None;
                st.warnings = warnings;
            }
            Ok(())
        }
        Err(e) => Err(refused(app, e)),
    }
}

/// Import…: ask the host for a `.pgp` file (starting in the folder the last import came from),
/// then load it. A cancelled picker is a no-op; without a native picker (the web) the error names
/// the ALIASEDIT `text` form, since the web has no file system to read a path from.
pub fn pick_and_import(app: &mut CadApp) -> Result<(), String> {
    let dir = app.ui.last_pgp_dir.clone().unwrap_or_default();
    // Through `pick_for`, so macOS shows it as a sheet (#1527); aliases belong to no drawing.
    match app.pick_for(crate::Pick::Pgp(dir), false, Box::new(|app, path| import(app, &path).map(|()| serde_json::Value::Null))) {
        None => Err(refused(
            app,
            crate::tl!("Import: there is no file dialog here; run ALIASEDIT with the file's contents using its text parameter.").to_string(),
        )),
        Some(r) => r.map(|_| ()),
    }
}

/// Command Aliases window that edits the in-memory alias set in `app.alias_dlg`; OK/Apply send the differences to ALIASEDIT, read the resulting aliases and source file back, and show any error.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if app.alias_dlg.is_none() {
        crate::aliasdlg::open(app);
    }
    let built = built_in();

    let (mut ok, mut cancel, mut apply_clicked, mut import_clicked) = (false, false, false, false);
    // Without a native file picker (the web) Import… can't open one; ALIASEDIT's `text` form loads a file there.
    let can_pick = app.services.pick_pgp.is_some();
    let Some(st) = app.alias_dlg.as_mut() else { return };
    let id = egui::Id::unique("aliasedit_dialog");
    if std::mem::take(&mut st.raise) {
        craft::ui::runtime::overlay::raise(ctx, id);
    }
    // Filtering can reduce hundreds of rows to none. Let the window follow the
    // grid's measured height as the filter, form and import prompt change.
    let dialog = craft::ui::dialog::Dialog::new(crate::tl!("Command Aliases"))
        .opened(Bind::bound(open))
        .resizable(true)
        .least_width(craft::ui::contract::LeastWidth::Points(468));
    crate::dialogs::tool(ctx, id, dialog, |ui| {
        ui.set_min_width(468.0);
        // A newly inserted form changes the height after the host layout pass.
        // Measure it before handing out pointer targets for its buttons.
        let form_id = id.with("show_form");
        let form = st.form.is_some() || st.confirm_import;
        if ui.data_mut(|d| d.get_temp::<bool>(form_id)).unwrap_or(false) != form {
            ui.data_mut(|d| d.insert_temp(form_id, form));
            ctx.request_discard("Command Aliases form changed");
        }
        match &st.file {
            Some(f) => Text::new(crate::tf!("Alias file: {file}", file = f)).show(ui),
            None => Text::new(crate::tl!("No alias file loaded. REINIT replaces these aliases with a file's.")).show(ui),
        };
        Text::new(crate::tl!("Aliases are saved in your CADCraft profile and survive restarts.")).role(TypeRole::Caption).show(ui);
        Row::new().show(ui, |ui, _| {
            let label = Text::new(crate::tl!("Filter")).show(ui);
            TextField::new(crate::tl!("Filter"), Bind::bound(&mut st.filter))
                .width_chars(34)
                .size(craft::theme::ControlSize::Sm)
                .limit(None)
                .keeps_on_escape()
                .show(ui)
                .response
                .labelled_by(label.id);
        });
        // An alias file writes LINE as *LINE, and the command line also takes _LINE and .LINE.
        let f = st.filter.trim().trim_start_matches(['*', '_', '.']).to_ascii_lowercase();
        let mut names: Vec<&String> = st.user.keys().chain(built.keys().filter(|a| !st.user.contains_key(*a))).collect();
        names.sort();
        // A filter also finds the commands that none of these aliases starts.
        let started: BTreeSet<&str> =
            names.iter().filter_map(|a| st.user.get(*a).or_else(|| built.get(*a).filter(|_| !st.off.contains(*a)))).map(String::as_str).collect();
        let bare = |id: &str| !f.is_empty() && id.contains(&f) && !id.contains('.') && !started.contains(id);
        let mut without: Vec<&str> = cadcraft_engine::command_specs().iter().map(|c| c.id).filter(|id| bare(id)).collect();
        without.sort_unstable();
        // The buttons act only on a selected row the filter shows.
        let mut selected_shown = false;
        st.picked = st.picked.take().filter(|p| without.contains(&p.as_str()));
        let picked = st.picked.clone();
        // Leave room for the form and actions on short screens.
        let reserve = if st.form.is_some() || st.confirm_import { 350.0 } else { 200.0 };
        let list_height = (ctx.content_rect().height() - reserve).clamp(80.0, 240.0);
        egui::ScrollArea::both().max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("alias_rows").striped(true).num_columns(3).show(ui, |ui| {
                Text::new(crate::tl!("Alias")).role(TypeRole::BodyStrong).show(ui);
                Text::new(crate::tl!("Command")).role(TypeRole::BodyStrong).show(ui);
                Text::new("").show(ui);
                ui.end_row();
                for name in names {
                    let (command, mine) = match st.user.get(name) {
                        Some(c) => (c, true),
                        None => (built.get(name).unwrap_or(name), false),
                    };
                    if !f.is_empty() && !name.contains(&f) && !command.contains(&f) {
                        continue;
                    }
                    let selected = st.selected.as_deref() == Some(name.as_str());
                    selected_shown |= selected;
                    let note = match (mine, built.contains_key(name)) {
                        (true, true) => crate::tl!("overrides built-in"),
                        (true, false) => "",
                        (false, _) if st.off.contains(name) => crate::tl!("built-in, off"),
                        (false, _) => crate::tl!("built-in"),
                    };
                    let alias = ToggleButton::new(name.to_ascii_uppercase(), Bind::given(selected)).size(craft::theme::ControlSize::Sm);
                    let alias = if note.is_empty() { alias } else { alias.description(note) };
                    if crate::dialogs::grid_cell(ui, alias).clicks > 0 {
                        st.selected = Some(name.clone());
                        st.picked = None;
                    }
                    let shade = if mine { craft::ui::display::Shade::Normal } else { craft::ui::display::Shade::Muted };
                    Text::new(command.to_ascii_uppercase()).shade(shade).show(ui);
                    crate::dialogs::grid_cell(ui, crate::dialogs::grid_label(note).role(TypeRole::Caption));
                    ui.end_row();
                }
                for id in without {
                    ui.allocate_space(egui::Vec2::ZERO);
                    let row = ToggleButton::new(id.to_ascii_uppercase(), Bind::given(picked.as_deref() == Some(id)))
                        .description(crate::tl!("no alias"))
                        .size(craft::theme::ControlSize::Sm);
                    let row =
                        if crate::theme::active() == egui::Theme::Light { row.active_look(craft::ui::buttons::ActiveLook::Accent) } else { row };
                    if crate::dialogs::grid_cell(ui, row).clicks > 0 {
                        st.picked = Some(id.to_string());
                        st.selected = None;
                    }
                    Text::new(crate::tl!("no alias")).role(TypeRole::Caption).show(ui);
                    ui.end_row();
                }
            });
        });
        let sel = st.selected.clone().filter(|_| selected_shown);
        let sel_mine = sel.as_ref().is_some_and(|s| st.user.contains_key(s));
        let sel_known = sel.as_ref().is_some_and(|s| sel_mine || built.contains_key(s));
        ui.horizontal(|ui| {
            if Button::new(crate::tl!("Add…")).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                st.form = Some(Form { command: picked.unwrap_or_default().to_ascii_uppercase(), ..Form::default() });
                st.error = None;
            }
            if Button::new(crate::tl!("Edit…")).size(craft::theme::ControlSize::Sm).enabled(sel_known).show(ui).clicked()
                && let Some(s) = &sel
            {
                let command = st.user.get(s).or_else(|| built.get(s)).cloned().unwrap_or_default();
                st.form = Some(Form {
                    alias: s.to_ascii_uppercase(),
                    command: command.to_ascii_uppercase(),
                    editing: sel_mine.then(|| s.clone()),
                    built_in: (!sel_mine).then(|| s.clone()),
                });
                st.error = None;
            }
            if Button::new(crate::tl!("Remove")).size(craft::theme::ControlSize::Sm).enabled(sel_mine).show(ui).clicked()
                && let Some(s) = &sel
            {
                st.user.remove(s);
            }
            let off = sel.as_ref().is_some_and(|s| st.off.contains(s));
            let toggle = if off && !sel_mine { crate::tl!("Turn on") } else { crate::tl!("Turn off") };
            if Button::new(toggle).size(craft::theme::ControlSize::Sm).enabled(sel_known && !sel_mine).show(ui).clicked()
                && let Some(s) = sel
                && !st.off.remove(&s)
            {
                st.off.insert(s);
            }
            let import = Button::new(crate::tl!("Import…"))
                .size(craft::theme::ControlSize::Sm)
                .enabled(can_pick)
                .tooltip(TooltipSpec::new("").disabled_text(crate::tl!("Run ALIASEDIT with the file's contents using its text parameter.")))
                .show(ui);
            if import.clicked() {
                if import_replaces_something(st) {
                    st.confirm_import = true;
                } else {
                    import_clicked = true;
                }
            }
        });
        if st.confirm_import {
            ui.group(|ui| {
                Text::new(crate::tf!("Importing a file replaces your {n} aliases, and any changes not applied yet.", n = st.user.len())).show(ui);
                Row::new().show(ui, |ui, _| {
                    if Button::new(crate::tl!("Import and replace")).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                        st.confirm_import = false;
                        import_clicked = true;
                    }
                    if Button::new(crate::tl!("Keep my aliases")).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                        st.confirm_import = false;
                    }
                });
            });
        }
        let mut save = false;
        let mut discard = false;
        if let Some(form) = st.form.as_mut() {
            ui.group(|ui| {
                ui.set_min_height(76.0);
                Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("alias_form").show(ui, |ui, _| {
                    let alias_label = Text::new(crate::tl!("Alias")).show(ui);
                    TextField::new(crate::tl!("Alias"), Bind::bound(&mut form.alias))
                        .width_chars(34)
                        .size(craft::theme::ControlSize::Sm)
                        .limit(None)
                        .keeps_on_escape()
                        .show(ui)
                        .response
                        .labelled_by(alias_label.id);

                    let command_label = Text::new(crate::tl!("Command")).show(ui);
                    TextField::new(crate::tl!("Command"), Bind::bound(&mut form.command))
                        .width_chars(34)
                        .size(craft::theme::ControlSize::Sm)
                        .limit(None)
                        .keeps_on_escape()
                        .show(ui)
                        .response
                        .labelled_by(command_label.id);
                });
                // A few commands starting with what was typed, to pick from.
                let typed = form.command.trim().trim_start_matches('*').to_ascii_lowercase();
                if !typed.is_empty() && cadcraft_engine::find_command(&typed).is_none() {
                    Row::new().wrap(true).show(ui, |ui, _| {
                        for c in cadcraft_engine::command_specs().iter().filter(|c| c.id.starts_with(&typed)).take(8) {
                            if Button::new(c.id.to_ascii_uppercase()).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                                form.command = c.id.to_ascii_uppercase();
                            }
                        }
                    });
                }
                Row::new().show(ui, |ui, _| {
                    save = Button::new(crate::tl!("Save alias")).size(craft::theme::ControlSize::Sm).show(ui).clicked();
                    discard = Button::new(crate::tl!("Discard")).size(craft::theme::ControlSize::Sm).show(ui).clicked();
                });
            });
        }
        if save {
            save_form(st);
        }
        if discard {
            st.form = None;
            st.error = None;
        }
        if let Some(e) = &st.error {
            Text::new(e.as_str().to_string()).tone(Tone::Warn).show(ui);
        }
        if !st.warnings.is_empty() {
            for w in st.warnings.iter().take(3) {
                Text::new(w.as_str().to_string()).tone(Tone::Warn).show(ui);
            }
            let more = st.warnings.len().saturating_sub(3);
            if more > 0 {
                Text::new(crate::tf!("{n} more warnings; see the command line.", n = more)).show(ui);
            }
        }
        crate::dialogs::rule(ui);
        Row::new().show(ui, |ui, _| {
            ok = Button::new(crate::tl!("OK")).size(craft::theme::ControlSize::Sm).show(ui).clicked();
            cancel = Button::new(crate::tl!("Cancel")).size(craft::theme::ControlSize::Sm).show(ui).clicked();
            apply_clicked = Button::new(crate::tl!("Apply")).size(craft::theme::ControlSize::Sm).show(ui).clicked();
        });
    });
    if import_clicked {
        let _ = pick_and_import(app);
    }
    if (ok && apply(app)) || cancel {
        *open = false;
    } else if apply_clicked {
        apply(app);
    }
    if !*open {
        app.alias_dlg = None;
    }
}

/// The alias store is process-wide. A test of this crate that changes it holds this guard while
/// it does, so such tests take turns.
#[cfg(test)]
pub(crate) fn lock_alias_store() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::MutexGuard;
    use std::sync::atomic::{AtomicU32, Ordering};

    use cadcraft_engine::Session;
    use serde_json::json;

    use crate::{CadApp, Services};

    use super::{open, pick_and_import};

    /// The alias store is process-wide, so the tests that load files take turns and clear it.
    fn alone() -> MutexGuard<'static, ()> {
        super::lock_alias_store()
    }

    #[test]
    fn repeating_aliasedit_raises_the_existing_dialog() {
        use craft::ui::runtime::overlay;
        let _guard = alone();
        let mut app = CadApp::new(Session::new(), Services::default());
        open(&mut app);
        let other = egui::Id::unique("other_tool");
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    crate::dialogs::show(app, ui.ctx());
                    crate::dialogs::tool(ui.ctx(), other, craft::ui::dialog::Dialog::new("Other"), |_| {});
                },
                app,
            );
        h.run_steps(4);
        assert_eq!(overlay::top(&h.ctx), Some(other));
        open(h.state_mut());
        h.run_steps(3);
        assert_eq!(overlay::top(&h.ctx), Some(egui::Id::unique("aliasedit_dialog")));
    }

    fn temp_dir(name: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("cadcraft-alias-{}-{}-{name}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// An app whose Import picker answers `answer` and records the folder it was asked to start in.
    fn app_with_pick(answer: Option<String>) -> (CadApp, Rc<RefCell<Vec<Option<String>>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&asked);
        let answer = Rc::new(RefCell::new(answer));
        let services = Services {
            pick_pgp: Some(Box::new(move |dir: Option<&str>| {
                log.borrow_mut().push(dir.map(str::to_string));
                answer.borrow().clone()
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), asked)
    }

    fn clear(app: &mut CadApp) {
        let _ = app.run("aliasedit", json!({ "clear": true }));
    }

    /// Where the host shows dialogs without waiting (macOS sheets, #1527), Import… does not run
    /// the blocking picker; the file loads once the sheet answers.
    #[test]
    fn import_waits_for_a_sheet_instead_of_blocking() {
        type Done = Box<dyn FnOnce(Option<String>) + Send>;
        let _guard = alone();
        let dir = temp_dir("sheet");
        let path = dir.join("aliases.pgp");
        std::fs::write(&path, "XXS, *LINE\n").unwrap_or_default();
        let asked = Rc::new(RefCell::new(Vec::new()));
        let answer: Rc<RefCell<Option<Done>>> = Rc::default();
        let (log, slot) = (Rc::clone(&asked), Rc::clone(&answer));
        let services = Services {
            pick_pgp: Some(Box::new(|_: Option<&str>| panic!("the blocking picker ran"))),
            start_pick: Some(Box::new(move |pick, done| {
                log.borrow_mut().push(pick);
                *slot.borrow_mut() = Some(done);
            })),
            ..Services::default()
        };
        let mut app = CadApp::new(Session::new(), services);
        open(&mut app);

        pick_and_import(&mut app).expect("the sheet starts");
        assert!(matches!(asked.borrow().as_slice(), [crate::Pick::Pgp(_)]));
        answer.borrow_mut().take().expect("a sheet was started")(Some(path.to_string_lossy().to_string()));
        app.finish_pick(&egui::Context::default());

        let st = app.alias_dlg.as_ref().expect("the dialog stays open");
        assert_eq!(st.user.get("xxs").map(String::as_str), Some("line"));
        clear(&mut app);
    }

    #[test]
    fn import_loads_the_aliases_shows_the_path_and_warnings() {
        let _guard = alone();
        let dir = temp_dir("good");
        let path = dir.join("aliases.pgp");
        std::fs::write(&path, "; our own aliases\nXXL, *LINE\nXXC, *CIRCLE\nNOPE, *NOTACOMMAND\nEXT, notepad.exe\n").unwrap_or_default();
        let picked = path.to_string_lossy().to_string();
        let (mut app, asked) = app_with_pick(Some(picked.clone()));
        open(&mut app);

        pick_and_import(&mut app).expect("the file loads");

        let st = app.alias_dlg.as_ref().expect("the dialog stays open");
        assert_eq!(st.user.get("xxl").map(String::as_str), Some("line"));
        assert_eq!(st.user.get("xxc").map(String::as_str), Some("circle"));
        assert_eq!(st.file.as_deref(), Some(picked.as_str()), "the imported path is shown");
        assert_eq!(st.applied, st.user, "an import leaves nothing for Apply to resend");
        assert!(st.error.is_none());
        assert!(st.warnings.iter().any(|w| w.contains("unknown command")), "unknown commands are reported: {:?}", st.warnings);
        assert!(st.warnings.iter().any(|w| w.contains("external command")), "external commands are reported: {:?}", st.warnings);
        assert!(app.session.log.iter().any(|l| l.contains("unknown command")), "the command line shows the full warnings");
        assert_eq!(app.ui.last_pgp_dir.as_deref(), Some(dir.to_string_lossy().as_ref()), "the import folder is remembered");
        assert_eq!(asked.borrow().as_slice(), [None], "the first import has no folder yet");

        // The next import starts where the last file was.
        open(&mut app);
        let _ = pick_and_import(&mut app);
        assert_eq!(asked.borrow().as_slice(), [None, Some(dir.to_string_lossy().to_string())]);

        clear(&mut app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Import… asks first when a file would replace aliases of the user's own or unapplied edits;
    /// with neither it opens the picker at once.
    #[test]
    fn import_asks_before_replacing_the_users_aliases() {
        let mut st = super::AliasDlgState::default();
        assert!(!super::import_replaces_something(&st));
        st.user.insert("xxl".into(), "line".into());
        assert!(super::import_replaces_something(&st), "an edit not applied yet");
        st.applied = st.user.clone();
        assert!(super::import_replaces_something(&st), "an applied user alias");
        st.user.clear();
        assert!(super::import_replaces_something(&st), "a removal not applied yet");
    }

    #[test]
    fn a_cancelled_picker_changes_nothing() {
        let _guard = alone();
        let (mut app, asked) = app_with_pick(None);
        open(&mut app);
        let before = app.alias_dlg.clone();

        pick_and_import(&mut app).expect("cancelling is not an error");

        assert_eq!(asked.borrow().len(), 1, "the picker was offered");
        assert_eq!(app.alias_dlg, before, "a cancelled picker leaves the aliases, file and errors alone");
        clear(&mut app);
    }

    #[test]
    fn non_pgp_and_malformed_files_are_ordinary_errors() {
        let _guard = alone();
        let dir = temp_dir("bad");
        let text = dir.join("aliases.txt");
        std::fs::write(&text, "XXL, *LINE\n").unwrap_or_default();
        let (mut app, _) = app_with_pick(Some(text.to_string_lossy().to_string()));
        open(&mut app);
        let before = app.alias_dlg.clone().unwrap_or_default();

        let e = pick_and_import(&mut app).expect_err("a .txt file is not an alias file");

        assert!(e.contains(".pgp"), "{e}");
        let st = app.alias_dlg.as_ref().expect("the dialog stays open");
        assert_eq!(st.user, before.user, "the refused file changes no alias");
        assert_eq!(st.file, before.file);
        assert!(st.error.as_deref().is_some_and(|e| e.contains(".pgp")), "{:?}", st.error);

        // Malformed lines are warnings with the aliases that did parse, never a panic.
        let broken = dir.join("broken.pgp");
        std::fs::write(&broken, "not an alias line\nNOSUCH, *NOTACOMMAND\n; comment\nXXL, *LINE\n").unwrap_or_default();
        let (mut app, _) = app_with_pick(Some(broken.to_string_lossy().to_string()));
        open(&mut app);
        pick_and_import(&mut app).expect("malformed lines are warnings");
        let st = app.alias_dlg.as_ref().expect("the dialog stays open");
        assert_eq!(st.user.get("xxl").map(String::as_str), Some("line"));
        assert!(st.warnings.len() >= 2, "{:?}", st.warnings);
        assert!(st.error.is_none(), "{:?}", st.error);

        // A file that cannot be read is an error, reported in the dialog.
        let missing = dir.join("missing.pgp");
        let (mut app, _) = app_with_pick(Some(missing.to_string_lossy().to_string()));
        open(&mut app);
        let e = pick_and_import(&mut app).expect_err("a missing file is an ordinary error");
        assert!(e.contains("missing.pgp"), "{e}");
        assert!(app.alias_dlg.as_ref().is_some_and(|st| st.error.is_some()));

        clear(&mut app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_last_import_folder_round_trips_through_prefs() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.ui.last_pgp_dir = Some("/tmp/our-aliases".into());
        let saved = app.prefs_json();
        assert!(saved.contains("lastPgpDir"), "{saved}");

        let mut restored = CadApp::new(Session::new(), Services::default());
        restored.load_prefs(&saved);
        assert_eq!(restored.ui.last_pgp_dir.as_deref(), Some("/tmp/our-aliases"));

        restored.load_prefs(r#"{"lastPgpDir": 3}"#);
        assert_eq!(restored.ui.last_pgp_dir.as_deref(), Some("/tmp/our-aliases"), "malformed values are ignored");
        restored.load_prefs(r#"{"lastPgpDir": ""}"#);
        assert_eq!(restored.ui.last_pgp_dir.as_deref(), Some("/tmp/our-aliases"), "an empty value is ignored");
    }

    #[test]
    fn no_picker_points_at_aliasedit_text_without_changing_aliases() {
        let mut app = CadApp::new(Session::new(), Services::default());
        open(&mut app);
        let before = app.alias_dlg.clone();
        let e = pick_and_import(&mut app).expect_err("the web has no native picker");
        assert!(e.contains("ALIASEDIT"), "{e}");
        assert!(e.contains("contents"), "the web is told to give the file's contents: {e}");
        assert!(e.contains("text"), "the web is told which parameter carries the contents: {e}");
        assert!(!e.contains("path"), "the web has no file system, so a path is not the supported form: {e}");
        let st = app.alias_dlg.as_ref().expect("the dialog stays open");
        assert_eq!(st.user, before.as_ref().map(|b| b.user.clone()).unwrap_or_default());
        assert!(st.error.as_deref().is_some_and(|e| e.contains("ALIASEDIT")));
    }
}
