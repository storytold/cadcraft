//! Storeys in the interface: the Storeys palette (the storey navigator, opened on request), the
//! storey and blueprint choosers, and the storey setup in Options.
//!
//! The navigator lists the storeys top to bottom. A click goes to a storey; the blueprint mark in
//! front of a storey shows (and switches) the one drawn beneath the current storey; a right-click
//! offers the rest (blueprint, new storey above or below, move, delete). Everything runs the
//! engine's `storey.*` commands, like the Layers section runs `layer.*`.
//!
//! The storey commands' shortcuts are ordinary command shortcuts: built in
//! (`menus::builtin_shortcuts`) and changed in the Keyboard Shortcuts dialog like any other.

use egui::{Key, Modifiers, RichText, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

// ---------------- names: storeys or blueprints ----------------

/// What the levels are called: storeys (buildings) or blueprints (any other stack: versions,
/// variants). Only the words change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Naming {
    Storeys,
    #[default]
    Blueprints,
}

thread_local! {
    static NAMING: std::cell::Cell<Naming> = const { std::cell::Cell::new(Naming::Blueprints) };
}

/// The words for storeys and their blueprint-stack counterparts. "Blueprint" itself already names
/// the level shown beneath, so a level of a blueprint stack is a "Level".
pub(crate) const TERMS: &[(&str, &str)] = &[
    ("Storeys", "Blueprints"),
    ("Storeys Palette", "Blueprints Palette"),
    ("Storey Settings...", "Blueprint Settings..."),
    ("Storey", "Level"),
    ("New Storey", "New Level"),
    ("New Storey Above", "New Level Above"),
    ("New Storey Below", "New Level Below"),
    ("Go to Storey", "Go to Level"),
    ("Go to Storey...", "Go to Level..."),
    ("Storey Above", "Level Above"),
    ("Storey Below", "Level Below"),
    ("Copy to Storey", "Copy to Level"),
    ("Move to Storey", "Move to Level"),
    ("Copy to Storey...", "Copy to Level..."),
    ("Move to Storey...", "Move to Level..."),
    ("Rename Storey", "Rename Level"),
    ("Reorder Storey", "Reorder Level"),
    ("Start Storey", "Start Level"),
    ("Delete Storey", "Delete Level"),
    ("Set as Start Storey", "Set as Start Level"),
    ("Import Plan as Storey", "Import Drawing as Blueprint"),
    ("Storeys from Setup", "Levels from Setup"),
    ("Blueprint Storey Above", "Blueprint Level Above"),
    ("Blueprint Storey Below", "Blueprint Level Below"),
    ("Storey name", "Level name"),
    ("Storey number", "Level number"),
    ("Start storey (number 0)", "Start level (number 0)"),
    ("Start storey", "Start level"),
    ("Storeys, top first, one per line", "Levels, top first, one per line"),
    ("The storey to work on", "The level to work on"),
    ("The storey shown beneath the current one", "The level shown beneath the current one"),
    ("Each storey remembers its blueprint", "Each level remembers its blueprint"),
    ("Select the objects first, then choose the storey.", "Select the objects first, then choose the level."),
    ("No storeys yet: the first one takes everything drawn so far.", "No levels yet: the first one takes everything drawn so far."),
    ("New drawings, and opened drawings without storeys, get these storeys", "New drawings, and opened drawings without levels, get these levels"),
    ("The drawing has storeys already", "The drawing has levels already"),
    (
        "Show hatches in the blueprint (off: hatches on the current storey only)",
        "Show hatches in the blueprint (off: hatches on the current level only)",
    ),
    ("Everything drawn so far goes on the start storey", "Everything drawn so far goes on the start level"),
    ("Only an empty storey can be deleted", "Only an empty level can be deleted"),
    ("Above the current storey", "Above the current level"),
    ("already on the top storey", "already on the top level"),
    ("already on the bottom storey", "already on the bottom level"),
    (
        "A block has no storeys: they are back once the Block Editor is closed.",
        "A block has no levels: they are back once the Block Editor is closed.",
    ),
];

/// `source` in the words the user chose (English; translate after).
pub fn term(source: &str) -> &str {
    if naming() == Naming::Blueprints
        && let Some((_, b)) = TERMS.iter().find(|(a, _)| *a == source)
    {
        return b;
    }
    source
}

/// What the levels are called now.
pub fn naming() -> Naming {
    NAMING.with(std::cell::Cell::get)
}

/// `source` in the user's words and language.
fn w(source: &'static str) -> &'static str {
    crate::i18n::t(term(source))
}

// ---------------- settings ----------------

/// The user's storey setup: which storeys new drawings, and opened drawings without storeys, get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StoreySetup {
    /// Give new drawings and drawings without storeys the template's storeys.
    pub auto: bool,
    pub template: cadcraft_doc::StoreyTemplate,
    /// The blueprint colour on a dark drawing area.
    pub blueprint_dark: [u8; 3],
    /// The blueprint colour on a light drawing area.
    pub blueprint_light: [u8; 3],
    /// Hatches show in the blueprint; off, hatches show on the current storey only.
    pub blueprint_hatches: bool,
    /// Each storey remembers its blueprint.
    pub blueprint_per_storey: bool,
    /// What the levels are called in the interface.
    pub naming: Naming,
}

impl Default for StoreySetup {
    fn default() -> Self {
        let c = cadcraft_doc::DEFAULT_GHOST_COLOR;
        StoreySetup {
            // Storeys come only when asked for.
            auto: false,
            template: cadcraft_doc::StoreyTemplate::default(),
            blueprint_dark: [c.0, c.1, c.2],
            blueprint_light: [0xa8, 0x90, 0x60],
            blueprint_hatches: true,
            blueprint_per_storey: true,
            naming: Naming::default(),
        }
    }
}

/// The blueprint colour for the drawing area as it is now: light or dark, whichever theme or
/// background colour made it so.
fn blueprint_color(setup: &StoreySetup) -> cadcraft_color::Rgb {
    let light = crate::theme::luminance(Tokens::get().canvas) > 0.5;
    let [r, g, b] = if light { setup.blueprint_light } else { setup.blueprint_dark };
    cadcraft_color::Rgb(r, g, b)
}

/// The blueprint takes the user's colour for the background shown. The colour is a view, not an
/// edit: a drawing without changes stays without changes.
fn sync_blueprint(app: &mut CadApp) {
    let want = blueprint_color(&app.ui.storey_setup);
    let hatches = app.ui.storey_setup.blueprint_hatches;
    let per_storey = app.ui.storey_setup.blueprint_per_storey;
    let Ok(st) = app.session.state() else { return };
    let d = &st.doc;
    // A colour given to `storey.ghost` holds for its drawing.
    let want = if d.ghost_color_chosen { d.ghost_color } else { want };
    // Without storeys there is no blueprint, and the drawing is left alone.
    if !d.storeys.active() || (d.ghost_color == want && d.ghost_hatches == hatches && d.ghost_per_storey == per_storey) || st.block_edit.is_some() {
        return;
    }
    let _ = app.session.view_change(|d| {
        d.ghost_color = want;
        d.ghost_hatches = hatches;
        d.ghost_per_storey = per_storey;
    });
    app.session.touch();
}

/// Hand the setup to the engine, which applies it as drawings are made and opened.
pub fn sync(app: &mut CadApp) {
    NAMING.with(|n| n.set(app.ui.storey_setup.naming));
    sync_blueprint(app);
    hand_over(app);
}

/// The start setup to the engine, for the drawings made and opened from now on.
fn hand_over(app: &mut CadApp) {
    let setup = &app.ui.storey_setup;
    if app.session.storey_template.as_ref() != setup.auto.then_some(&setup.template) {
        app.session.storey_template = setup.auto.then(|| setup.template.clone());
    }
}

/// [`hand_over`] as the settings are loaded, before the first frame. The drawing the app starts
/// with came before them: while it is untouched (new, empty, never edited) it gets the setup now,
/// as a change of nothing. (Ticked later, the setup leaves the open drawing alone.)
pub(crate) fn hand_over_at_start(app: &mut CadApp) {
    hand_over(app);
    if let (Some(t), Ok(st)) = (app.session.storey_template.clone(), app.session.state_mut())
        && st.path.is_none()
        && st.undo.is_empty()
        && st.redo.is_empty()
        && !st.is_dirty()
        && st.doc.model.is_empty()
        && !st.doc.storeys.active()
    {
        let d = std::sync::Arc::make_mut(&mut st.doc);
        if d.apply_storey_template(&t) {
            st.saved = st.doc.clone();
            st.revision += 1;
        }
    }
}

/// The storey names in the setup's text: one per line, without empty lines.
fn setup_names(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// Keep `start` the start storey while the names (`text`, one per line) are typed over: it is the
/// storey on its line, whatever that is called now. `line` is that line and how many lines there
/// were. A line emptied to be typed anew keeps the name it had until then.
fn follow_start(line: &mut Option<(usize, usize)>, text: &str, start: &mut String) {
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    let is_start = |i: usize| lines.get(i).is_some_and(|l| cadcraft_doc::same_storey_name(l, start));
    let at = match *line {
        // Edited in place, or still there.
        Some((i, n)) if n == lines.len() || is_start(i) => Some(i),
        // Lines came or went: the line with its name, else the one now in its place.
        before => (0..lines.len()).find(|i| is_start(*i)).or_else(|| before.map(|(i, _)| i.min(lines.len() - 1))),
    };
    if let Some(name) = at.and_then(|i| lines.get(i)).filter(|l| !l.is_empty()) {
        *start = (*name).to_string();
    }
    *line = at.map(|i| (i, lines.len()));
}

/// The Storeys tab of Options: the start setup and the blueprint; the storey shortcuts are in the
/// Keyboard Shortcuts dialog, a click away.
pub(crate) fn options_tab(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui.heading(crate::tl!("Start Setup"));
    let mut setup = app.ui.storey_setup.clone();
    ui.checkbox(&mut setup.auto, w("New drawings, and opened drawings without storeys, get these storeys"));
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Names"));
        ui.selectable_value(&mut setup.naming, Naming::Storeys, crate::tl!("Storeys (buildings)"));
        ui.selectable_value(&mut setup.naming, Naming::Blueprints, crate::tl!("Blueprints and levels (any other stack)"));
    });
    let mut typing = false;
    ui.horizontal(|ui| {
        // One name per line, the top storey first.
        let text_id = egui::Id::unique("storey_setup_text");
        let line_id = egui::Id::unique("storey_setup_start_line");
        let mut text: String = ui
            .data(|m| m.get_temp(text_id))
            .filter(|text: &String| setup_names(text) == setup.template.names)
            .unwrap_or_else(|| setup.template.names.join("\n"));
        ui.vertical(|ui| {
            let caption = ui.label(RichText::new(w("Storeys, top first, one per line")).color(t.text_dim).small());
            // The start storey's line, from before this frame's typing.
            let mut line: Option<(usize, usize)> = ui.data(|m| m.get_temp(line_id));
            if !line.is_some_and(|(i, _)| text.split('\n').nth(i).is_some_and(|l| cadcraft_doc::same_storey_name(l, &setup.template.start))) {
                let n = text.split('\n').count();
                let named = text.split('\n').position(|l| cadcraft_doc::same_storey_name(l, &setup.template.start));
                line = named.map(|i| (i, n)).or(line);
            }
            let r = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(7).desired_width(200.0)).labelled_by(caption.id);
            typing = r.has_focus();
            if r.changed() {
                setup.template.names = setup_names(&text);
                follow_start(&mut line, &text, &mut setup.template.start);
            }
            if let Some(line) = line {
                ui.data_mut(|m| m.insert_temp(line_id, line));
            }
        });
        ui.data_mut(|m| m.insert_temp(text_id, text));
        ui.vertical(|ui| {
            let caption = ui.label(RichText::new(w("Start storey (number 0)")).color(t.text_dim).small());
            let start = egui::ComboBox::from_id_salt("storey_setup_start").selected_text(setup.template.start.clone()).show_ui(ui, |ui| {
                for n in setup.template.names.clone() {
                    ui.selectable_value(&mut setup.template.start, n.clone(), n);
                }
            });
            start.response.labelled_by(caption.id);
            ui.add_space(6.0);
            let mut preset = None;
            if ui.button(crate::tl!("Building")).clicked() {
                preset = Some(cadcraft_doc::StoreyTemplate::building());
                setup.naming = Naming::Storeys;
            }
            if ui.button(crate::tl!("Neutral")).on_hover_text(crate::tl!("Drawing 0, drawings above, blueprints below")).clicked() {
                preset = Some(cadcraft_doc::StoreyTemplate::blueprints());
                setup.naming = Naming::Blueprints;
            }
            if let Some(p) = preset {
                ui.data_mut(|m| m.insert_temp(egui::Id::unique("storey_setup_text"), p.names.join("\n")));
                setup.template = p;
            }
            ui.add_space(6.0);
            let bare = app.session.doc().is_ok_and(|d| !d.storeys.active());
            if ui
                .add_enabled(bare, egui::Button::new(crate::tl!("Apply to This Drawing")))
                .on_disabled_hover_text(w("The drawing has storeys already"))
                .clicked()
            {
                let p = json!({ "names": setup.template.names, "start": setup.template.start });
                let _ = app.run("storey.template", p);
            }
        });
    });
    // While its line is typed over, the start storey waits for its new name.
    if !typing && !setup.template.names.iter().any(|n| cadcraft_doc::same_storey_name(n, &setup.template.start)) {
        setup.template.start = setup.template.names.first().cloned().unwrap_or_default();
    }
    if setup != app.ui.storey_setup {
        app.ui.storey_setup = setup;
    }
    ui.add_space(10.0);
    ui.heading(crate::tl!("Blueprint"));
    let mut setup = app.ui.storey_setup.clone();
    for (label, c) in
        [(crate::tl!("On a dark drawing area"), &mut setup.blueprint_dark), (crate::tl!("On a light drawing area"), &mut setup.blueprint_light)]
    {
        ui.horizontal(|ui| {
            let button = ui.color_edit_button_srgb(c);
            let caption = ui.label(label);
            button.labelled_by(caption.id);
        });
    }
    ui.checkbox(&mut setup.blueprint_per_storey, w("Each storey remembers its blueprint"));
    ui.checkbox(&mut setup.blueprint_hatches, w("Show hatches in the blueprint (off: hatches on the current storey only)"));
    let old = &app.ui.storey_setup;
    if (setup.blueprint_dark, setup.blueprint_light) != (old.blueprint_dark, old.blueprint_light)
        && app.session.doc().is_ok_and(|d| d.ghost_color_chosen)
    {
        // The colour set here is the one wanted now, also where a command had chosen another.
        let _ = app.session.view_change(|d| d.ghost_color_chosen = false);
    }
    if setup != app.ui.storey_setup {
        app.ui.storey_setup = setup;
    }
    ui.add_space(10.0);
    ui.heading(crate::tl!("Shortcuts"));
    if ui.button(crate::tl!("Keyboard Shortcuts...")).clicked() {
        app.ui.dialog = Some(crate::keys::DIALOG.into());
    }
}

// ---------------- the navigator ----------------

/// One storey row as the navigator shows it.
struct Row {
    name: String,
    /// Its number: 0 the start storey, counting up above and down below.
    number: i64,
    start: bool,
    current: bool,
    ghost: bool,
    objects: u64,
}

const IN_BLOCK: &str = "A block has no storeys: they are back once the Block Editor is closed.";

/// Whether the Block Editor shows a block, which has no storeys; opened on the drawing itself it
/// shows the drawing's.
fn in_block(st: &cadcraft_engine::DocState) -> bool {
    st.block_edit.as_ref().is_some_and(|b| !b.current)
}

pub(crate) fn storeys_section(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    crate::palettes::section_header(ui, term("Storeys"));
    let Ok(st) = app.session.state() else { return };
    if in_block(st) {
        ui.label(RichText::new(w(IN_BLOCK)).color(t.text_dim).small());
        return;
    }
    let d = &st.doc;
    let uid = st.uid;
    // Objects selected on the current storey: a right-click on another storey moves or copies them there.
    let selected = st.selection.len();
    // Objects per storey, counted again only when the drawing changed.
    let key = (uid, std::sync::Arc::as_ptr(d) as usize, st.revision);
    let count_id = ui.scope_id().with("storey_counts");
    let counts: std::sync::Arc<std::collections::HashMap<u32, u64>> =
        match ui.data(|m| m.get_temp::<((u64, usize, u64), std::sync::Arc<_>)>(count_id)) {
            Some((k, c)) if k == key => c,
            _ => {
                let mut c = std::collections::HashMap::new();
                for e in d.model.iter() {
                    if let Some(id) = d.storey_of(e) {
                        *c.entry(id).or_insert(0u64) += 1;
                    }
                }
                let c = std::sync::Arc::new(c);
                ui.data_mut(|m| m.insert_temp(count_id, (key, c.clone())));
                c
            }
        };
    let rows: Vec<Row> = d
        .storeys
        .list
        .iter()
        .rev()
        .map(|s| Row {
            name: s.name.clone(),
            number: d.storeys.number(s.id).unwrap_or(0),
            start: s.id == d.storeys.home,
            current: s.id == d.storeys.current,
            ghost: d.ghost_storey == Some(s.id),
            objects: counts.get(&s.id).copied().unwrap_or(0),
        })
        .collect();
    let count = rows.len();
    let names: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
    let mut act: Option<(&str, Value)> = None;
    let mut open_dialog: Option<&str> = None;
    let mut import = false;
    // The storey whose name is being typed over in place: (its name before, the text so far,
    // whether the field has had its focus and selection yet), with the drawing it is in: the next
    // one can have a storey of the same name.
    let edit_id = ui.scope_id().with("storey_rename");
    let mut editing: Option<(String, String, bool)> = ui.data_mut(|d| d.get_temp(edit_id)).filter(|(of, _): &(u64, _)| *of == uid).map(|(_, e)| e);
    // A storey made here gets its name typed at once.
    let mut name_new: Option<String> = None;
    // A storey renamed in place this frame.
    let mut rename: Option<(Value, bool)> = None;
    // A field whose storey is gone (undo, renamed elsewhere, another drawing) is dropped.
    if editing.as_ref().is_some_and(|e| !rows.iter().any(|r| r.name == e.0)) {
        editing = None;
    }
    if rows.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(w("No storeys yet: the first one takes everything drawn so far.")).color(t.text_dim).small());
        });
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if ui.button(w("Storeys from Setup")).on_hover_text(w("Everything drawn so far goes on the start storey")).clicked() {
                // The user's setup, whether new drawings get it or not.
                let t = &app.ui.storey_setup.template;
                act = Some(("storey.template", json!({ "names": t.names, "start": t.start })));
            }
        });
    }
    for (row, r) in rows.iter().enumerate() {
        // Position from the bottom (the list shows the top first).
        let index = (count - 1 - row) as u64;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            // The blueprint mark: lit on the storey drawn beneath; a click switches it.
            if r.current {
                ui.add_space(22.0);
            } else {
                let tip = if r.ghost { "Shown as blueprint (click to hide)" } else { "Show as Blueprint" };
                let resp = ui.scope(|ui| {
                    if !r.ghost {
                        ui.multiply_opacity(0.3);
                    }
                    icons::button(ui, Icon::Transparency, 20.0, tip, r.ghost)
                });
                if resp.inner.clicked() {
                    act = Some(("storey.ghost", json!({ "name": if r.ghost { Value::Null } else { json!(r.name) } })));
                }
            }
            // The storey's number, fixed by its place (0: the start storey).
            let num = RichText::new(format!("{:>3}", r.number)).monospace().color(if r.start { t.accent } else { t.text_dim });
            ui.add_sized(vec2(26.0, 20.0), egui::Label::new(num)).on_hover_text(if r.start { w("Start storey") } else { w("Storey number") });
            let width = (ui.available_width() - 40.0).max(20.0);
            // Renaming in place: Enter or a click elsewhere keeps the name, Esc keeps the old one.
            if let Some((before, text, ready)) = editing.as_mut().filter(|e| e.0 == r.name) {
                let resp = ui.add_sized(
                    vec2(width, 20.0),
                    egui::TextEdit::singleline(text).id(egui::Id::unique(("storey_rename_field", &r.name))).hint_text(w("Storey name")),
                );
                ui.ctx().accesskit_node_builder(resp.id, |node| node.set_label(w("Storey name")));
                if !*ready {
                    // Focus until the field has it (the command line takes typing from a field without focus).
                    // The offered name is selected along with it, so the first key typed replaces it.
                    if !resp.has_focus() {
                        resp.request_focus();
                        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), resp.id).unwrap_or_default();
                        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), resp.id);
                    } else {
                        *ready = true;
                    }
                } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                    editing = None;
                } else if resp.lost_focus() {
                    let name = text.trim().to_string();
                    if !name.is_empty() && name != *before {
                        // Run before anything else this frame. Entered: the field stays until the
                        // name took; a click elsewhere never pulls the focus back.
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        rename = Some((json!({ "name": before.clone(), "newName": name }), enter));
                    } else {
                        editing = None;
                    }
                }
                ui.label(RichText::new(r.objects.to_string()).color(t.text_dim).small());
                return;
            }
            let label = if r.current { RichText::new(&r.name).strong() } else { RichText::new(&r.name) };
            let resp =
                ui.add_sized(vec2(width, 20.0), egui::Button::selectable(r.current, label)).on_hover_text(crate::tl!("Double-click to rename"));
            if resp.double_clicked() {
                editing = Some((r.name.clone(), r.name.clone(), false));
            } else if resp.clicked() && !r.current {
                act = Some(("storey.current", json!({ "name": r.name })));
            }
            resp.context_menu(|ui| {
                if !r.current && selected > 0 {
                    ui.label(RichText::new(format!("{selected} {}", crate::tl!("selected"))).color(t.text_dim).small());
                    if ui.button(crate::tl!("Move Selection Here")).clicked() {
                        act = Some(("storeymove", json!({ "to": r.name })));
                    }
                    if ui.button(crate::tl!("Copy Selection Here")).clicked() {
                        act = Some(("storeycopy", json!({ "to": r.name })));
                    }
                    ui.separator();
                }
                if !r.current {
                    if ui.button(w("Go to Storey")).clicked() {
                        act = Some(("storey.current", json!({ "name": r.name })));
                    }
                    let b = if r.ghost { crate::tl!("Hide Blueprint") } else { crate::tl!("Show as Blueprint") };
                    if ui.button(b).clicked() {
                        act = Some(("storey.ghost", json!({ "name": if r.ghost { Value::Null } else { json!(r.name) } })));
                    }
                    ui.separator();
                }
                if !r.start && ui.button(w("Set as Start Storey")).clicked() {
                    act = Some(("storey.home", json!({ "name": r.name })));
                }
                if ui.button(crate::tl!("Rename")).clicked() {
                    editing = Some((r.name.clone(), r.name.clone(), false));
                    ui.close();
                }
                ui.separator();
                let fresh = fresh_name(&names);
                if ui.button(w("New Storey Above")).clicked() {
                    act = Some(("storey.new", json!({ "name": fresh, "index": index + 1 })));
                    name_new = Some(fresh.clone());
                }
                if ui.button(w("New Storey Below")).clicked() {
                    act = Some(("storey.new", json!({ "name": fresh, "index": index })));
                    name_new = Some(fresh.clone());
                }
                ui.separator();
                if ui.add_enabled(row > 0, egui::Button::new(crate::tl!("Move Up"))).clicked() {
                    act = Some(("storey.order", json!({ "name": r.name, "index": index + 1 })));
                }
                if ui.add_enabled(index > 0, egui::Button::new(crate::tl!("Move Down"))).clicked() {
                    act = Some(("storey.order", json!({ "name": r.name, "index": index - 1 })));
                }
                let deletable = r.objects == 0 || count == 1;
                if ui
                    .add_enabled(deletable, egui::Button::new(w("Delete Storey")))
                    .on_disabled_hover_text(w("Only an empty storey can be deleted"))
                    .clicked()
                {
                    act = Some(("storey.delete", json!({ "name": r.name })));
                }
                if act.is_some() {
                    ui.close();
                }
            });
            ui.label(RichText::new(r.objects.to_string()).color(t.text_dim).small());
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.add_space(8.0);
        if ui.button(w("New Storey")).on_hover_text(w("Above the current storey")).clicked() {
            let fresh = fresh_name(&names);
            act = Some(("storey.new", json!({ "name": fresh })));
            name_new = Some(fresh);
        }
        if ui.button(w("Import Plan as Storey")).on_hover_text(crate::tl!("A drawing file to trace over, at its own coordinates")).clicked() {
            import = true;
        }
        if ui.button(crate::tl!("Settings...")).clicked() {
            open_dialog = Some("options:storeys");
        }
    });
    if let Some((p, enter)) = rename {
        match app.run("storey.rename", p) {
            // Taken or not allowed: the message is on the command line; after Enter the text stays,
            // selected, to be put right.
            Err(_) if enter => {
                if let Some(e) = editing.as_mut() {
                    e.2 = false;
                }
            }
            _ => editing = None,
        }
    }
    if let Some((id, p)) = act
        && app.run(id, p).is_ok()
        && let Some(n) = name_new
    {
        // The new storey's name, ready to be typed over ("2.OG").
        editing = Some((n.clone(), n, false));
    }
    if import {
        // Null: chosen, not scripted, so it asks for the file (see [`route`]).
        let _ = app.run("storey.import", Value::Null);
    }
    if let Some(d) = open_dialog {
        app.ui.dialog = Some(d.to_string());
    }
    ui.data_mut(|d| match editing {
        Some(e) => {
            d.insert_temp(edit_id, (uid, e));
        }
        None => {
            d.remove::<(u64, (String, String, bool))>(edit_id);
        }
    });
}

/// "Storey 3": a name none of `names` is.
fn fresh_name(names: &[String]) -> String {
    let base = w("Storey");
    (names.len() + 1..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !names.iter().any(|x| cadcraft_doc::same_storey_name(x, n)))
        .unwrap_or_else(|| base.to_string())
}

/// Why there is no storey above (`up`) or below the current one to go to; `None`: there is one.
pub(crate) fn no_step(app: &CadApp, up: bool) -> Option<&'static str> {
    let st = app.session.state().ok()?;
    if in_block(st) {
        return Some(w(IN_BLOCK));
    }
    let st = &st.doc.storeys;
    if !st.active() {
        return Some(w("No storeys yet: the first one takes everything drawn so far."));
    }
    let i = st.index(st.current)?;
    match up {
        true if i + 1 >= st.list.len() => Some(w("already on the top storey")),
        false if i == 0 => Some(w("already on the bottom storey")),
        _ => None,
    }
}

/// The storey commands that need a name or a file, chosen from a menu (no parameters): New Storey
/// makes one with a free name and shows the palette to rename it in, the import asks for the file.
/// `None`: the engine runs the command.
pub(crate) fn route(app: &mut CadApp, id: &str) -> Option<Result<Value, String>> {
    match id {
        "storey.new" => {
            let names: Vec<String> = app.session.doc().ok()?.storeys.list.iter().map(|s| s.name.clone()).collect();
            let made = app.run("storey.new", json!({ "name": fresh_name(&names) }));
            if made.is_ok() {
                let _ = app.run("ui.panel.storeys", json!({}));
            }
            Some(made)
        }
        // On the web a picked file arrives later, as a drawing opened in a tab of its own.
        "storey.import" if app.services.no_file_system => {
            let hint = "There is no file system here to import a plan from; the desktop app has one";
            app.session.echo(hint.to_string());
            app.set_status(hint);
            Some(Ok(Value::Null))
        }
        "storey.import" => {
            let was_prompting = app.session.prompting();
            app.pick_then(crate::Pick::Open, move |app, path| {
                app.refuse_after_pick("storey.import", was_prompting)?;
                app.run("storey.import", json!({ "file": path }))
            })
        }
        _ => None,
    }
}

/// `storey.new Roof` or `storey.import plan.dxf` typed with the name or the file (`rest`) on the line:
/// nothing is left to ask. `None`: another command, or nothing given.
pub(crate) fn typed(app: &mut CadApp, id: &str, rest: &str) -> Option<Result<Value, String>> {
    let rest = rest.trim();
    let rest = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(rest);
    let key = match id.trim_start_matches(['_', '.']) {
        "storey.new" => "name",
        "storey.import" if !app.services.no_file_system => "file",
        _ => return None,
    };
    if rest.is_empty() {
        return None;
    }
    Some(app.run(id.trim_start_matches(['_', '.']), json!({ key: rest })))
}

// ---------------- the choosers ----------------

/// The storey choosers: `blueprint` picks the storey drawn beneath the current one (or none);
/// otherwise the storey to go to. Arrow keys move, Enter applies, Esc closes; a click applies.
/// What a storey chooser picks a storey for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pick {
    /// The storey to work on.
    Go,
    /// The storey shown beneath (or none).
    Blueprint,
    /// Where the selected objects are copied to.
    Copy,
    /// Where the selected objects are moved to.
    Move,
}

/// The row a chooser has marked: the storey (`None`: no blueprint), its drawing, and the frame.
#[derive(Clone, Copy)]
struct Marked {
    storey: Option<u32>,
    uid: u64,
    frame: u64,
}

/// Whether a storey chooser is open: it takes the keyboard (arrows, Enter, Esc) from the command
/// line, which would run them on the command under way.
pub(crate) fn choosing(app: &CadApp) -> bool {
    matches!(app.ui.dialog.as_deref(), Some("storeyghost" | "storeygoto" | "storeycopy" | "storeymove"))
}

pub(crate) fn chooser(app: &mut CadApp, ctx: &egui::Context, open: &mut bool, pick: Pick) {
    let blueprint = pick == Pick::Blueprint;
    // Copy and move go to another storey, like the blueprint.
    let elsewhere = pick != Pick::Go;
    let Ok(st) = app.session.state() else {
        *open = false;
        return;
    };
    if in_block(st) {
        app.session.echo(w(IN_BLOCK));
        *open = false;
        return;
    }
    let (d, uid) = (&st.doc, st.uid);
    if !d.storeys.active() {
        app.session.echo(w("No storeys yet: the first one takes everything drawn so far."));
        *open = false;
        return;
    }
    let selected = st.selection.len();
    if matches!(pick, Pick::Copy | Pick::Move) && selected == 0 {
        app.session.echo(w("Select the objects first, then choose the storey."));
        *open = false;
        return;
    }
    // (storey id or None, name, current) top to bottom; the blueprint chooser adds None.
    let mut items: Vec<(Option<u32>, String, bool)> = d
        .storeys
        .list
        .iter()
        .rev()
        .map(|x| (Some(x.id), format!("{:>3}  {}", d.storeys.number(x.id).unwrap_or(0), x.name), x.id == d.storeys.current))
        .collect();
    if blueprint {
        items.push((None, crate::tl!("None").to_string(), false));
    }
    let marked = if blueprint { d.ghost_storey } else { Some(d.storeys.current) };
    let pick_id = egui::Id::unique(("storey_chooser", pick));
    let start =
        items.iter().position(|i| i.0 == marked && !(elsewhere && i.2)).or_else(|| items.iter().position(|i| !(elsewhere && i.2))).unwrap_or(0);
    // The storey marked in the frame before, by its id (the list can change meanwhile). One left by a
    // chooser closed since (by whatever closed it) is not this one's, nor is another drawing's.
    let frame = ctx.cumulative_frame_nr();
    let before = ctx
        .data(|m| m.get_temp::<Marked>(pick_id))
        .filter(|m| m.uid == uid && m.frame.saturating_add(1) >= frame)
        .and_then(|m| items.iter().position(|i| i.0 == m.storey));
    let first_frame = before.is_none();
    let mut sel = before.unwrap_or(start).min(items.len() - 1);
    // The keys are the chooser's only while no text field (the command line) has them, and the
    // Enter that opened it (typed at the command line) doesn't choose at once.
    let (up, down, enter, esc) = if crate::framework::widget_has_keyboard(ctx) {
        (false, false, false, false)
    } else {
        let esc = crate::framework::escape_pressed(ctx);
        let (up, down, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter) && !first_frame,
            )
        });
        (up, down, enter, esc)
    };
    // Blueprint, copy and move pass the current storey: it can't be its own blueprint or target.
    let usable = |j: usize| items.get(j).is_some_and(|i| !(elsewhere && i.2));
    let step = |from: usize, by: isize| -> usize {
        let mut j = from;
        while let Some(n) = j.checked_add_signed(by).filter(|n| *n < items.len()) {
            j = n;
            if usable(j) {
                return j;
            }
        }
        from
    };
    if up {
        sel = step(sel, -1);
    }
    if down {
        sel = step(sel, 1);
    }
    let mut choose: Option<Option<u32>> = if enter && usable(sel) { items.get(sel).map(|i| i.0) } else { None };
    let t = Tokens::get();
    let (title, hint) = match pick {
        Pick::Blueprint => (crate::tl!("Blueprint"), w("The storey shown beneath the current one").to_string()),
        Pick::Go => (w("Go to Storey"), w("The storey to work on").to_string()),
        Pick::Copy => (w("Copy to Storey"), format!("{selected} {}", crate::tl!("selected objects, copied in place to"))),
        Pick::Move => (w("Move to Storey"), format!("{selected} {}", crate::tl!("selected objects, moved in place to"))),
    };
    egui::Window::new(title)
        .id(egui::Id::unique(("storey chooser", pick)))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .open(open)
        .show(ctx, |ui| {
            ui.label(hint);
            ui.add_space(4.0);
            // A long list scrolls, so the title and the hint below stay on the screen.
            let height = (ctx.content_rect().height() - 160.0).max(100.0);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for (k, (id, name, current)) in items.iter().enumerate() {
                    let text =
                        if *current { RichText::new(format!("{name}  ({})", crate::tl!("current"))).color(t.text_dim) } else { RichText::new(name) };
                    let r = ui.add_enabled(usable(k), egui::Button::selectable(k == sel, text).min_size(vec2(220.0, 22.0)));
                    if k == sel && (up || down || first_frame) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        choose = Some(*id);
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(crate::tl!("Arrow keys choose, Enter applies, Esc closes")).color(t.text_dim).small());
        });
    if esc {
        *open = false;
    }
    if let Some(g) = choose {
        // By name: the label also shows the number.
        let name = g.and_then(|g| app.session.doc().ok()?.storeys.get(g).map(|x| x.name.clone()));
        let _ = match (pick, name) {
            (Pick::Blueprint, name) => app.run("storey.ghost", json!({ "name": name })),
            (Pick::Go, Some(name)) => app.run("storey.current", json!({ "name": name })),
            (Pick::Copy, Some(name)) => app.run("storeycopy", json!({ "to": name })),
            (Pick::Move, Some(name)) => app.run("storeymove", json!({ "to": name })),
            (_, None) => Ok(Value::Null),
        };
        *open = false;
    }
    if *open {
        let storey = items.get(sel).and_then(|i| i.0);
        ctx.data_mut(|m| m.insert_temp(pick_id, Marked { storey, uid, frame }));
    } else {
        ctx.data_mut(|m| m.remove::<Marked>(pick_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> egui::KeyboardShortcut {
        crate::keys::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    /// The command a key press runs with these user shortcuts.
    fn runs(user: &crate::keys::UserKeys, s: &str) -> Option<String> {
        let k = key(s);
        crate::keys::effective(user).into_iter().find(|(o, _)| o.logical_key == k.logical_key && o.modifiers == k.modifiers).map(|(_, id)| id)
    }

    #[test]
    fn the_storey_commands_have_their_shortcuts_and_the_more_specific_one_comes_first() {
        let none = crate::keys::UserKeys::new();
        assert_eq!(runs(&none, "Cmd+PageUp").as_deref(), Some("storey.up"));
        assert_eq!(runs(&none, "Cmd+PageDown").as_deref(), Some("storey.down"));
        assert_eq!(runs(&none, "Cmd+Shift+G").as_deref(), Some("storey.ghost.toggle"));
        assert_eq!(runs(&none, "Cmd+G").as_deref(), Some("ui.dialog.storeyghost"));
        // egui lets Cmd+G match with Shift held: Cmd+Shift+G must be tried first.
        let pairs = crate::keys::effective(&none);
        let pos = |id: &str| pairs.iter().position(|(_, i)| i == id);
        assert!(pos("storey.ghost.toggle") < pos("ui.dialog.storeyghost"));
        // The menus show them.
        assert_eq!(crate::keys::default_key("storey.up"), Some("Cmd+PageUp"));
        assert_eq!(crate::keys::default_key("ui.dialog.storeyghost"), Some("Cmd+G"));
    }

    #[test]
    fn storey_shortcuts_are_set_like_any_other() {
        let mut user = crate::keys::UserKeys::new();
        let _ = crate::keys::assign(&mut user, "storey.up", "Cmd+6");
        let _ = crate::keys::assign(&mut user, "ui.dialog.storeygoto", "Cmd+4");
        assert_eq!(runs(&user, "Cmd+6").as_deref(), Some("storey.up"));
        assert_eq!(runs(&user, "Cmd+4").as_deref(), Some("ui.dialog.storeygoto"));
        assert_eq!(runs(&user, "Cmd+PageUp"), None, "its built-in key is given up");
        // Another command can take a storey key; storey.down loses it, with the dialog saying so.
        let replaced = crate::keys::assign(&mut user, "line", "Cmd+PageDown").unwrap_or_default();
        assert_eq!(replaced, vec!["storey.down".to_string()]);
        assert_eq!(runs(&user, "Cmd+PageDown").as_deref(), Some("line"));
    }

    #[test]
    fn the_start_storey_is_followed_while_its_name_is_typed_over() {
        let mut line = Some((1, 3));
        let mut start = "Ground".to_string();
        // Emptied, then typed anew, passing by the name of another storey.
        for (text, want) in [("Roof\nGroun\nB", "Groun"), ("Roof\n\nB", "Groun"), ("Roof\nB\nB", "B"), ("Roof\nBase\nB", "Base")] {
            follow_start(&mut line, text, &mut start);
            assert_eq!((start.as_str(), line), (want, Some((1, 3))));
        }
        // A storey added above moves it down a line; its own line deleted, the next one starts.
        follow_start(&mut line, "Roof\nAttic\nBase\nB", &mut start);
        assert_eq!((start.as_str(), line), ("Base", Some((2, 4))));
        follow_start(&mut line, "Roof\nAttic\nB", &mut start);
        assert_eq!((start.as_str(), line), ("B", Some((2, 3))));
    }

    #[test]
    fn storey_keys_saved_by_an_earlier_version_are_ignored() {
        let old = json!({ "storeyKeys": { "up": "Cmd+6", "down": "Cmd+5", "goTo": "Cmd+4", "blueprint": "Cmd+0", "chooseBlueprint": "Cmd+7" } });
        let ui = serde_json::from_value::<crate::UiState>(old.clone());
        assert!(ui.is_ok(), "{ui:?}");
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.load_prefs(&old.to_string());
        assert!(app.ui.shortcuts.is_empty());
    }
}
