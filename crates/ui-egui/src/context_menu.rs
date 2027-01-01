//! The canvas's right-click menus, after AutoCAD's shortcut menus:
//!
//! - **No command running** ([`entries`], opened by holding the button: a quick right-click is
//!   Enter, which repeats the last command): Repeat the last command, Recent Commands, the
//!   Clipboard and Isolate; in the Block Editor with a selection, Object Visibility (hide or show
//!   the objects in the current or every visibility state; greyed out without a visibility
//!   parameter); with a selection the editing commands, Draw Order, Group, the edit
//!   commands of the selected object type, Select Similar and Deselect All; then Undo/Redo,
//!   Pan/Zoom, Quick Select, Find, Properties and Options.
//! - **While a command runs** ([`command_entries`]): a quick right-click is Enter; holding the
//!   button for [`HOLD_SECS`] opens Enter, Cancel, Recent Input, the prompt's options, Snap
//!   Overrides and Pan/Zoom instead (AutoCAD's time-sensitive right-click; Options ▸ User
//!   Preferences ▸ Right-Click Customization sets how long, `rightClickDuration`). With that turned
//!   off (`timeSensitiveRightClick`), Command mode says what a right-click does
//!   (`rightClickCommand`: the menu, Enter, or the menu only when the prompt has options).
//!   With it off, `rightClickDefault` and `rightClickEdit` can make a right-click with no command
//!   running repeat the last command instead of opening the menu.
//! - **Shift/Ctrl+right-click** ([`snap_entries`]), or a middle click with MBUTTONPAN 0
//!   ([`middle_snap_menu`]): the object snap menu. Its items type the point modifiers and snap
//!   overrides (`_from`, `_endp`, `_non`…) at the current point prompt.
//!
//! An item for a command appears only when that command is registered, so the menus pick up
//! commands as they land. Choosing an item ([`choose`]) starts its command like the menu bar, or
//! gives the running command the same input as typing it on the command line.

use cadcraft_doc::EntityKind;
use cadcraft_engine::snap::mode;
use cadcraft_engine::{Input, find_command};
use serde_json::json;

use crate::CadApp;
use crate::menus::{Entry, activate, entry_ui};

/// Clipboard ▸ (AutoCAD's order).
const CLIPBOARD: &[&str] = &["cutclip", "copyclip", "copybase", "pasteclip", "pasteblock", "pasteorig"];
/// Isolate ▸ (object isolation commands).
const ISOLATE: &[&str] = &["isolateobjects", "hideobjects", "unisolateobjects"];
/// With a selection: commands that act on it, and its label when it differs from the command's.
const EDIT: &[(&str, Option<&str>)] = &[("erase", None), ("move", None), ("copy", Some("Copy Selection")), ("scale", None), ("rotate", None)];
/// Draw Order ▸.
const DRAW_ORDER: &[&str] = &["draworder.front", "draworder.back", "draworder.above", "draworder.under"];
const GROUP: &[&str] = &["group", "ungroup"];
/// With a selection: selection tools.
const SELECT: &[&str] = &["addselected", "selectsimilar", "ai_deselect"];
const VIEW: &[&str] = &["u", "redo", "pan", "zoom"];
const TOOLS: &[&str] = &["qselect", "find"];
/// Last in the menu: Properties with a selection, Options always.
const SETTINGS: &[&str] = &["options"];

/// How many recent commands and inputs the menus list.
pub const RECENT: usize = 8;
/// How long the right button must be held while a command runs to open the command menu instead
/// of acting as Enter, by default (AutoCAD's time-sensitive right-click; 250 ms there by
/// default). OPTIONS `rightClickDuration` changes it.
pub const HOLD_SECS: f64 = 0.25;

/// Item ids that are not commands: keys, typed text and snap menu items.
pub const ENTER: &str = "key:enter";
pub const CANCEL: &str = "key:cancel";
/// Types the rest at the prompt (Recent Input, Pan/Zoom).
pub const TYPE: &str = "type:";
/// Prefix of the item that repeats a command the drawing's LISP defines: the name after it goes to
/// [`CadApp::repeat`] as it is, so a routine named like another prefix (`type:line`) is still itself.
pub const REPEAT_LISP: &str = "repeatlisp:";
/// Gives the running command the keyword that follows.
pub const KEYWORD: &str = "keyword:";
/// An object snap menu item ([`choose_snap`]).
pub const SNAP: &str = "snap:";
/// An Object Visibility item: BVHIDE or BVSHOW on the selection ([`choose_visibility`]).
pub const VISIBILITY: &str = "visibility:";
/// Dimension Style ▸ item: the selected dimensions take the style that follows.
pub const DIM_STYLE: &str = "dimstyle:";
/// Precision ▸ item: the selected dimensions show this many decimal places (an override).
pub const DIM_PRECISION: &str = "dimprecision:";

fn item(app: &CadApp, id: &str, label: Option<&str>) -> Option<Entry> {
    let spec = find_command(id)?;
    Some(Entry::Item {
        label: label.unwrap_or(spec.label).to_string(),
        id: id.to_string(),
        shortcut: spec.shortcut.map(str::to_string),
        enabled: crate::clipboard::offered(&app.session, spec),
    })
}

fn items(app: &CadApp, ids: &[&str]) -> Vec<Entry> {
    ids.iter().filter_map(|id| item(app, id, None)).collect()
}

/// A submenu, left out when none of its commands exist.
fn sub(label: &str, children: Vec<Entry>) -> Option<Entry> {
    (!children.is_empty()).then(|| Entry::Sub { label: label.into(), children })
}

/// Push a group unless it is empty.
fn push(groups: &mut Vec<Vec<Entry>>, group: Vec<Entry>) {
    if !group.is_empty() {
        groups.push(group);
    }
}

/// The idle menu's groups of entries (separated by lines).
pub fn entries(app: &CadApp) -> Vec<Vec<Entry>> {
    let mut groups = Vec::new();
    let mut first = Vec::new();
    if let Some(last) = app.session.repeat_routine() {
        // A command the drawing's LISP defines, also one named like an alias or a built-in command.
        first.push(Entry::Item {
            label: crate::tf!("Repeat {command}", command = last.to_uppercase()),
            id: format!("{REPEAT_LISP}{last}"),
            shortcut: None,
            enabled: true,
        });
    } else if let Some(last) = app.session.repeat_command().and_then(find_command) {
        let label = crate::tf!("Repeat {command}", command = last.id.to_ascii_uppercase());
        first.push(Entry::Item {
            label,
            id: app.repeat_with_window().unwrap_or(last.id).to_string(),
            shortcut: None,
            enabled: crate::clipboard::offered(&app.session, last),
        });
    }
    let recent: Vec<Entry> = app
        .session
        .recent_commands(RECENT)
        .iter()
        .filter_map(|id| find_command(id))
        .map(|c| Entry::Item {
            label: c.id.to_ascii_uppercase(),
            id: c.id.to_string(),
            shortcut: None,
            enabled: crate::clipboard::offered(&app.session, c),
        })
        .collect();
    first.extend(sub("Recent Commands", recent));
    push(&mut groups, first);
    let selected = !app.session.selection().is_empty();
    if selected {
        push(&mut groups, visibility_entries(app).into_iter().collect());
    }
    // In the Block Editor: save the block or go back to the drawing.
    if app.session.state().is_ok_and(|st| st.block_edit.is_some()) {
        push(&mut groups, items(app, &["bsave", "bsaveas", "bclose"]));
    }
    let mut clip: Vec<Entry> = sub("Clipboard", items(app, CLIPBOARD)).into_iter().collect();
    clip.extend(sub("Isolate", items(app, ISOLATE)));
    push(&mut groups, clip);
    // Only parameters or actions picked in the Block Editor: what acts on them.
    if !selected && !app.session.picked_elements().is_empty() {
        push(&mut groups, items(app, &["erase", "move"]));
    }
    if selected {
        let mut edit: Vec<Entry> = EDIT.iter().filter_map(|(id, label)| item(app, id, *label)).collect();
        edit.extend(sub("Draw Order", items(app, DRAW_ORDER)));
        edit.extend(items(app, GROUP));
        push(&mut groups, edit);
        push(&mut groups, object_entries(app));
        push(&mut groups, items(app, SELECT));
    }
    push(&mut groups, items(app, VIEW));
    push(&mut groups, items(app, TOOLS));
    let mut last = if selected { items(app, &["properties"]) } else { Vec::new() };
    last.extend(items(app, SETTINGS));
    push(&mut groups, last);
    groups
}

/// Object Visibility ▸ in the Block Editor (AutoCAD's shortcut menu there): hide or show the
/// selected objects in the current visibility state or all of them. Its items are greyed out when
/// the block has no visibility parameter.
fn visibility_entries(app: &CadApp) -> Option<Entry> {
    use cadcraft_engine::doc::dynblock::{ParameterKind, dynamic_block};
    let st = app.session.state().ok()?;
    let be = st.block_edit.as_ref()?;
    let has = !be.current
        && dynamic_block(&st.doc, &be.name).is_some_and(|m| m.parameters.iter().any(|p| matches!(p.kind, ParameterKind::Visibility { .. })));
    let item = |label: &str, id: &str| Entry::Item { label: label.into(), id: format!("{VISIBILITY}{id}"), shortcut: None, enabled: has };
    Some(Entry::Sub {
        label: "Object Visibility".into(),
        children: vec![
            item("Hide for Current State", "hide"),
            item("Show for Current State", "show"),
            item("Hide for All States", "hide-all"),
            item("Show for All States", "show-all"),
        ],
    })
}

/// Run an Object Visibility item on the selection.
fn choose_visibility(app: &mut CadApp, what: &str) {
    let (cmd, all) = match what {
        "hide" => ("bvhide", false),
        "show" => ("bvshow", false),
        "hide-all" => ("bvhide", true),
        "show-all" => ("bvshow", true),
        _ => return,
    };
    let handles: Vec<String> = app.session.selection().iter().map(|h| h.hex()).collect();
    let _ = app.run(cmd, serde_json::json!({ "handles": handles, "all": all }));
}

/// The edit commands of the selected objects' type (when they are all of one type), with their
/// labels: Edit Text for text, Block Editor and Edit Attributes for block references, Hatch Edit
/// and Generate Boundary for hatches, Polyline Edit, Spline Edit…
fn object_commands(app: &CadApp) -> Vec<(&'static str, Option<&'static str>)> {
    let Ok(d) = app.session.doc() else { return Vec::new() };
    let sel = app.session.selection();
    let ents: Vec<_> = sel.iter().filter_map(|h| d.entity(*h)).collect();
    let Some(first) = ents.first() else { return Vec::new() };
    let ty = first.kind.type_name();
    if ents.iter().any(|e| e.kind.type_name() != ty) {
        return Vec::new();
    }
    match &first.kind {
        EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) => vec![("textedit", None)],
        EntityKind::Insert(_) => {
            let mut v = vec![("bedit", None), ("refedit", None)];
            if ents.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.attribs.iter().any(|a| !a.constant))) {
                v.push(("attedit", Some("Edit Attributes...")));
            }
            // A single selected associative array: ARRAYEDIT opens the live window on it.
            if ents.len() == 1 && d.array_params(first).is_some() {
                v.push(("arrayedit", None));
            }
            v
        }
        EntityKind::Hatch(_) => vec![("hatchedit", None), ("hatchgenerateboundary", None)],
        EntityKind::LwPolyline(_) | EntityKind::Polyline3d(_) => vec![("pedit", Some("Polyline Edit"))],
        EntityKind::Spline(_) => vec![("splinedit", Some("Spline Edit"))],
        EntityKind::Dimension(_) => vec![("dimtedit", None)],
        EntityKind::MLeader(_) => vec![("mleaderedit", None)],
        EntityKind::Viewport(_) => vec![("vpclip", None)],
        EntityKind::Image(_) => vec![("imageadjust", Some("Adjust Image...")), ("imageclip", None)],
        _ => Vec::new(),
    }
}

/// [`object_commands`] that are registered, as menu items, then the dimension shortcut menu's
/// items when the selection is dimensions. The Edit Text entry of a single selected text, mtext or
/// attribute definition opens the Edit Text window instead of the TEXTEDIT command line; the
/// double-click keeps its in-place editing (#842), and several selected texts still take the
/// command line.
pub fn object_entries(app: &CadApp) -> Vec<Entry> {
    let mut out: Vec<Entry> = object_commands(app)
        .into_iter()
        .filter_map(|(id, label)| if id == "textedit" { edit_text_window_entry(app).or_else(|| item(app, id, label)) } else { item(app, id, label) })
        .collect();
    out.extend(dimension_entries(app));
    out
}

/// The Edit Text entry as the `textedit:<handle>` dialog id, for a single selected text, mtext
/// or attribute definition; `None` otherwise, so the command line entry stands in.
fn edit_text_window_entry(app: &CadApp) -> Option<Entry> {
    use cadcraft_engine::doc::EntityKind;
    let sel = app.session.selection();
    if sel.len() != 1 {
        return None;
    }
    let h = *sel.first()?;
    let d = app.session.doc().ok()?;
    d.entity(h).filter(|e| matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_)))?;
    Some(Entry::Item { label: "Edit Text".into(), id: format!("textedit:{}", h.hex()), shortcut: None, enabled: true })
}

/// For selected dimensions (and only dimensions): Align Text ▸, Dimension Style ▸ (the
/// drawing's styles, then Save as New Style), Precision ▸ and Remove Style Overrides.
fn dimension_entries(app: &CadApp) -> Vec<Entry> {
    let Ok(d) = app.session.doc() else { return Vec::new() };
    let sel = app.session.selection();
    let dims: Vec<&cadcraft_doc::Dimension> =
        sel.iter().filter_map(|h| d.entity(*h)).filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).collect();
    if dims.is_empty() || dims.len() != sel.len() {
        return Vec::new();
    }
    let mut out: Vec<Entry> =
        sub("Align Text", items(app, &["dimtedit.home", "dimtedit.angle", "dimtedit.left", "dimtedit.center", "dimtedit.right"]))
            .into_iter()
            .collect();
    // Style names are the drawing's own.
    let mut styles: Vec<Entry> = d
        .dim_styles
        .iter()
        .map(|st| Entry::Item { label: st.name.clone(), id: format!("{DIM_STYLE}{}", st.name), shortcut: None, enabled: true })
        .collect();
    styles.extend(item(app, "dimstyle.saveas", None));
    out.extend(sub("Dimension Style", styles));
    // The precisions as samples in the selected dimensions' unit format when they share one:
    // linear ones in DIMLUNIT, an angular dimension's in DIMAUNIT (#3691); else plain decimals.
    let labels = crate::palettes::selected_precision_labels(d, &dims)
        .unwrap_or_else(|| (0..=8usize).map(|n| if n == 0 { "0".to_string() } else { format!("0.{}", "0".repeat(n)) }).collect());
    let precision = labels
        .into_iter()
        .enumerate()
        .map(|(n, label)| Entry::Item { label, id: format!("{DIM_PRECISION}{n}"), shortcut: None, enabled: true })
        .collect();
    out.extend(sub("Precision", precision));
    // Available while some selected dimension overrides its style.
    if let Some(Entry::Item { label, id, shortcut, .. }) = item(app, "dimoverride.clear", None) {
        out.push(Entry::Item { label, id, shortcut, enabled: dims.iter().any(|dm| !dm.overrides.is_empty()) });
    }
    out
}

/// Precision ▸: the selected dimensions show `places` decimal places (DIMDEC, or DIMADEC for
/// angular dimensions), as overrides.
fn set_precision(app: &mut CadApp, places: u8) {
    let (mut linear, mut angular) = (Vec::new(), Vec::new());
    if let Ok(d) = app.session.doc() {
        for h in app.session.selection() {
            if let Some(EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) {
                let list =
                    if matches!(dm.kind, cadcraft_doc::DimKind::Angular | cadcraft_doc::DimKind::Angular3P) { &mut angular } else { &mut linear };
                list.push(h.hex());
            }
        }
    }
    for (hs, key) in [(linear, "decimals"), (angular, "angularDecimals")] {
        if !hs.is_empty() {
            let _ = app.run("properties.set", json!({ "handles": hs, key: places }));
        }
    }
}

/// The command menu while a command runs (`None` when none does): Enter and Cancel, Recent Input,
/// the prompt's options, Snap Overrides at point prompts, Pan and Zoom.
pub fn command_entries(app: &CadApp) -> Option<Vec<Vec<Entry>>> {
    let prompt = app.session.current_prompt()?;
    let typed = |label: &str, id: String| Entry::Item { label: label.into(), id, shortcut: None, enabled: true };
    let mut groups = vec![vec![typed("Enter", ENTER.into()), typed("Cancel", CANCEL.into())]];
    let recent: Vec<Entry> = app.cmd.recent_input.iter().rev().take(RECENT).map(|t| typed(t, format!("{TYPE}{t}"))).collect();
    push(&mut groups, sub("Recent Input", recent).into_iter().collect());
    push(&mut groups, prompt.keywords.iter().map(|k| typed(k, format!("{KEYWORD}{k}"))).collect());
    if cadcraft_engine::pointmod::accepts(&prompt) {
        let mut snaps = Vec::new();
        for g in snap_entries(app) {
            for e in g {
                snaps.push(prefix_ids(e, SNAP));
            }
        }
        push(&mut groups, sub("Snap Overrides", snaps).into_iter().collect());
    }
    // Typed transparently ('zoom.extents), so the command keeps running.
    let view = |label: &str, ids: &[&str]| {
        let children = ids.iter().filter_map(|id| item(app, id, None)).map(|e| prefix_ids(e, &format!("{TYPE}'"))).collect();
        sub(label, children)
    };
    let pan = view("Pan", &["pan.left", "pan.right", "pan.up", "pan.down"]);
    let zoom = view("Zoom", &["zoom.extents", "zoom.all", "zoom.previous", "zoom.in", "zoom.out"]);
    push(&mut groups, pan.into_iter().chain(zoom).collect());
    Some(groups)
}

fn prefix_ids(e: Entry, prefix: &str) -> Entry {
    match e {
        Entry::Item { label, id, shortcut, enabled } => Entry::Item { label, id: format!("{prefix}{id}"), shortcut, enabled },
        Entry::Sub { label, children } => Entry::Sub { label, children: children.into_iter().map(|c| prefix_ids(c, prefix)).collect() },
    }
}

/// Run a chosen item of any of the canvas menus.
pub fn choose(app: &mut CadApp, id: &str) {
    if id == ENTER {
        app.cmd.buffer.clear();
        app.cmdline("");
    } else if id == CANCEL {
        crate::cmdline::escape(app);
    } else if let Some(name) = id.strip_prefix(REPEAT_LISP) {
        app.cmd.buffer.clear();
        app.repeat(name);
    } else if let Some(text) = id.strip_prefix(TYPE) {
        app.cmd.buffer.clear();
        app.cmdline(text);
    } else if let Some(k) = id.strip_prefix(KEYWORD) {
        app.cmd.buffer.clear();
        if let Err(e) = app.session.input(Input::Keyword(k.to_string())) {
            app.session.echo(e.to_string());
        }
    } else if let Some(s) = id.strip_prefix(SNAP) {
        choose_snap(app, s);
    } else if let Some(v) = id.strip_prefix(VISIBILITY) {
        choose_visibility(app, v);
    } else if id.starts_with("textedit:") {
        // The Edit Text window of the single selected text object; the id carries the handle.
        app.ui.dialog = Some(id.to_string());
    } else if let Some(name) = id.strip_prefix(DIM_STYLE) {
        let hs: Vec<String> = app.session.selection().iter().map(|h| h.hex()).collect();
        let _ = app.run("properties.set", json!({ "handles": hs, "dimStyle": name }));
    } else if let Some(n) = id.strip_prefix(DIM_PRECISION).and_then(|n| n.parse::<u8>().ok()) {
        set_precision(app, n.min(8));
    } else if id == "arrayedit" {
        // A single selected array: ARRAYEDIT (null params) and the live window on it.
        app.cmd.buffer.clear();
        crate::arraydlg::open_edit(app);
    } else {
        activate(app, id);
    }
}

/// Remember a line typed at the command line for Recent Input (only lines typed at a command's
/// prompts; command names are the history's).
pub fn note_input(app: &mut CadApp, text: &str) {
    let t = text.trim();
    if !app.session.prompting() || t.is_empty() {
        return;
    }
    let recent = &mut app.cmd.recent_input;
    recent.retain(|r| r != t);
    recent.push(t.to_string());
    if recent.len() > RECENT {
        recent.remove(0);
    }
}

/// The object snap menu's groups: (label, what it types) per item; the label of a snap mode is
/// its name in [`mode::ALL`].
const SNAP_GROUPS: &[&[(u32, &str)]] = &[
    &[(mode::END, "_endp"), (mode::MID, "_mid"), (mode::INT, "_int"), (mode::APP, "_app"), (mode::EXT, "_ext")],
    &[(mode::CEN, "_cen"), (mode::GCEN, "_gcen"), (mode::QUA, "_qua"), (mode::TAN, "_tan")],
    &[(mode::PER, "_per"), (mode::PAR, "_par"), (mode::NOD, "_nod"), (mode::INS, "_ins"), (mode::NEA, "_nea")],
];
/// The point filters submenu.
const FILTERS: &[&str] = &[".X", ".Y", ".Z", ".XY", ".XZ", ".YZ"];
/// The id of the Osnap Settings item (the Drafting Settings dialog).
const OSNAP_SETTINGS: &str = "dsettings";

/// The object snap menu (Shift/Ctrl+right-click, or a middle click with MBUTTONPAN 0): Temporary track point, From, Mid Between 2
/// Points, Point Filters, the snap modes, None and Osnap Settings. An item's id is the text it
/// types; the modifiers are only available at a point prompt.
pub fn snap_entries(app: &CadApp) -> Vec<Vec<Entry>> {
    let on = app.session.current_prompt().is_some_and(|p| cadcraft_engine::pointmod::accepts(&p));
    let typed = |label: &str, id: &str| Entry::Item { label: label.into(), id: id.into(), shortcut: None, enabled: on };
    let name = |m: u32| mode::ALL.iter().find(|(b, _)| *b == m).map_or("", |(_, n)| *n);
    let mut groups = vec![vec![
        typed("Temporary track point", "_tt"),
        typed("From", "_from"),
        typed("Mid Between 2 Points", "_m2p"),
        Entry::Sub { label: "Point Filters".into(), children: FILTERS.iter().map(|f| typed(f, &f.to_ascii_lowercase())).collect() },
    ]];
    groups.extend(SNAP_GROUPS.iter().map(|g| g.iter().map(|(m, id)| typed(name(*m), id)).collect()));
    groups.push(vec![typed("None", "_non")]);
    groups.push(vec![Entry::Item { label: "Osnap Settings...".into(), id: OSNAP_SETTINGS.into(), shortcut: None, enabled: true }]);
    groups
}

/// Run an item of the object snap menu: type its modifier at the prompt, or open the settings.
pub fn choose_snap(app: &mut CadApp, id: &str) {
    if id == OSNAP_SETTINGS {
        activate(app, id);
    } else {
        app.cmdline(id);
    }
}

/// Lay out menu groups inside a Craft [`craft::ui::menu::Menu`]; the chosen item's id lands in `clicked`.
pub(crate) fn menu_rows_ui(ui: &mut egui::Ui, groups: &[Vec<Entry>], clicked: &mut Option<String>) {
    use craft::ui::contract::Show as _;
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            craft::ui::display::Divider::horizontal().show(ui);
        }
        for entry in group {
            entry_ui(ui, entry, clicked);
        }
    }
}

/// Lay out menu groups, separated by lines, inside an egui popup; the chosen item's id lands in `clicked`.
pub fn groups_ui(ui: &mut egui::Ui, groups: &[Vec<Entry>], clicked: &mut Option<String>) {
    use craft::ui::contract::ShowContainer as _;
    craft::ui::menu::Menu::inline(crate::tl!("Shortcut menu")).show(ui, |ui, _| {
        menu_rows_ui(ui, groups, clicked);
    });
    if clicked.is_some() {
        ui.close();
    }
}

/// Attach the menu to the canvas response: it opens on a right-click, as the object snap menu
/// when that click held Shift or Ctrl (`CanvasState::snap_menu`).
pub fn show(app: &mut CadApp, ui: &mut egui::Ui, resp: &egui::Response) {
    let mut clicked = None;
    let snap = app.canvas.snap_menu;
    // Right-Click Customization: with the time-sensitive right-click off and nothing selected
    // (Default mode) or a selection (Edit mode), a right-click may repeat the last command instead
    // of opening the menu, and enters the text on the command line when there is some. With
    // nothing typed and no last command yet, it opens the menu. With the time-sensitive
    // right-click on, a quick click is already Enter ([`in_command`]) and a longer one is this
    // menu, as in AutoCAD.
    let o = &app.options;
    let mode =
        if o.right_click_default == o.right_click_edit || app.session.selection().is_empty() { o.right_click_default } else { o.right_click_edit };
    if !snap && !o.time_sensitive_right_click && mode == crate::options::IdleClick::Repeat && resp.secondary_clicked() {
        // Text on the command line comes first: the click enters it, as the Enter key does.
        if !app.cmd.buffer.trim().is_empty() {
            crate::cmdline::submit(app);
            return;
        }
        if let Some(last) = app.session.repeat_command().map(str::to_string) {
            app.repeat(&last);
            return;
        }
    }
    let mut built = None;
    let open = crate::framework::context_menu(ui, crate::tl!("Shortcut menu"), resp, "canvas_context_menu", |ui| {
        let groups = built.get_or_insert_with(|| if snap { snap_entries(app) } else { entries(app) });
        menu_rows_ui(ui, groups, &mut clicked);
    });
    // Opening by pointer leaves Enter, Space and typing with the command
    // line. A keyboard-opened menu keeps its normal keyboard navigation.
    if open && resp.secondary_clicked() {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    if !open && snap {
        app.canvas.snap_menu = false;
    }
    match clicked {
        Some(id) if snap => choose_snap(app, &id),
        Some(id) => choose(app, &id),
        None => {}
    }
}

/// The object snap menu on the middle button (MBUTTONPAN 0), at the pointer. Call it every frame
/// with whether a middle click on the canvas opens it; it also shows the menu while it is open.
pub fn middle_snap_menu(app: &mut CadApp, ui: &mut egui::Ui, resp: &egui::Response, open: bool) {
    use craft::ui::contract::overlay::Anchor;
    use craft::ui::contract::{Bind, Props as _, ShowContainer as _, Trigger};
    use craft::ui::menu::Menu;
    use craft::ui::runtime::overlay;

    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(&ctx);
    let state_id = egui::Id::unique("cc_middle_snap_menu_state");
    let (mut shown, mut epoch) = ui.data(|d| d.get_temp::<(bool, u64)>(state_id)).unwrap_or((false, 0));
    if real && open {
        shown = true;
        epoch = epoch.wrapping_add(1);
        crate::framework::note_popup_opened_in_frame(&ctx, frame);
    }
    if !shown {
        if real {
            ui.data_mut(|d| d.insert_temp(state_id, (false, epoch)));
        }
        return;
    }
    let menu_id = egui::Id::unique(("cc_middle_snap_menu", epoch));
    let opener_held_focus = resp.has_focus() || ctx.memory(|m| m.focused().is_none() && m.had_focus_last_frame(resp.id));
    if real
        && opener_held_focus
        && overlay::top(&ctx) == Some(menu_id)
        && (crate::framework::escape_pressed(&ctx) || !craft::ui::runtime::keys::escape_places(&ctx).is_empty())
    {
        overlay::request_close(&ctx, menu_id, overlay::CloseReason::Escape);
    }
    let mut clicked = None;
    let out =
        Menu::new(crate::tl!("Object Snap")).id(menu_id).opened_by(resp, Trigger::Manual).anchor(Anchor::Pointer).open(Bind::bound(&mut shown)).show(
            ui,
            |ui, _| {
                menu_rows_ui(ui, &snap_entries(app), &mut clicked);
            },
        );
    if clicked.is_some() || out.output.closed.is_some() {
        shown = false;
    }
    if real {
        // Opening by pointer leaves Enter, Space and typing with the command line, matching `show`.
        if open && shown {
            crate::framework::return_focus_to_drawing(&ctx);
        } else if !shown
            && !matches!(out.output.closed, Some(overlay::CloseReason::FocusLeft(_)))
            && !overlay::any_open(&ctx, overlay::OpenFilter::Modal)
            && !crate::framework::popup_opened_in_frame(&ctx, frame)
        {
            let own_family = overlay::family(&ctx, menu_id);
            let other_popup_open = overlay::open_popups(&ctx).iter().any(|(id, _, _)| *id != menu_id && !own_family.contains(id));
            if !other_popup_open {
                crate::framework::return_focus_to_drawing(&ctx);
            }
        }
        ui.data_mut(|d| d.insert_temp(state_id, (shown, epoch)));
    }
    if let Some(id) = clicked {
        choose_snap(app, &id);
    }
}

/// When the right button went down on the canvas: (time, position).
#[derive(Clone, Copy, Default)]
struct Press(f64, egui::Pos2);

/// The canvas's right button (Shift/Ctrl+right-click is the snap menu's). With the time-sensitive
/// right-click on, a quick click is Enter — returns `true` when the caller should send it; between
/// commands that runs what was typed or repeats the last command — and while a command runs a
/// click held for OPTIONS `rightClickDuration` opens the command menu ([`command_entries`]) at the
/// pointer (between commands a held click is left to the caller's shortcut menu). With it turned
/// off, `rightClickCommand` says whether a click while a command runs opens the menu or is Enter,
/// and between commands the caller follows `rightClickDefault` and `rightClickEdit`. Call it every
/// frame with whether the pointer is on the canvas and whether a right-click ended there; it also
/// shows the menu while it is open.
pub fn in_command(app: &mut CadApp, ui: &mut egui::Ui, resp: &egui::Response, inside: bool, right_clicked: bool) -> bool {
    use craft::ui::contract::overlay::Anchor;
    use craft::ui::contract::{Bind, Props as _, ShowContainer as _, Trigger};
    use craft::ui::menu::Menu;

    let ctx = ui.ctx().clone();
    let press_id = egui::Id::unique("cc_command_menu_press");
    let secondary = egui::PointerButton::Secondary;
    let (pressed, released, now, pos) =
        ctx.input(|i| (i.pointer.button_pressed(secondary), i.pointer.button_released(secondary), i.time, i.pointer.interact_pos()));
    if pressed
        && inside
        && let Some(p) = pos
    {
        ctx.data_mut(|d| d.insert_temp(press_id, Press(now, p)));
    }
    let running = app.session.prompting() && !app.canvas.snap_menu;
    let o = &app.options;
    let timed = o.time_sensitive_right_click;
    // Without the time-sensitive right-click, Command mode says whether a click opens the menu.
    let menu = match o.right_click_command {
        crate::options::CommandClick::Menu => true,
        crate::options::CommandClick::Enter => false,
        crate::options::CommandClick::MenuWithOptions => app.session.current_prompt().is_some_and(|p| !p.keywords.is_empty()),
    };
    let hold = f64::from(o.right_click_hold_ms) / 1000.0;
    let mut open = false;
    let mut quick = false;
    if released && let Some(Press(t0, p0)) = ctx.data_mut(|d| d.remove_temp::<Press>(press_id)) {
        // A drag isn't a click; a click held long enough asks for the menu.
        let still = pos.is_some_and(|p| p.distance(p0) <= 6.0);
        let held = if timed { now - t0 >= hold } else { menu };
        open = running && still && held;
        quick = !held;
    }
    let state_id = egui::Id::unique("cc_command_menu_state");
    let enter = running && inside && right_clicked && !open && (timed || !menu);
    if !running {
        let epoch = ctx.data(|d| d.get_temp::<(bool, u64)>(state_id)).map_or(0, |(_, g)| g);
        ctx.data_mut(|d| d.insert_temp(state_id, (false, epoch)));
        // Between commands a quick click is Enter too (as in AutoCAD): it runs the typed command,
        // or repeats the last one; held, it opens the shortcut menu. A grip with options keeps
        // its menu.
        let something = !app.cmd.buffer.trim().is_empty() || app.session.repeat_command().is_some();
        return timed && quick && inside && right_clicked && !app.canvas.snap_menu && app.canvas.grip_menu.is_none() && something;
    }
    let (mut shown, mut epoch) = ui.data(|d| d.get_temp::<(bool, u64)>(state_id)).unwrap_or((false, 0));
    let frame = ctx.cumulative_frame_nr();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(&ctx);
    if real && open {
        shown = true;
        epoch = epoch.wrapping_add(1);
        crate::framework::note_popup_opened_in_frame(&ctx, frame);
    }
    if !shown {
        if real {
            ui.data_mut(|d| d.insert_temp(state_id, (false, epoch)));
        }
        return enter;
    }
    use craft::ui::runtime::overlay;
    let menu_id = egui::Id::unique(("cc_command_menu", epoch));
    let opener_held_focus = resp.has_focus() || ctx.memory(|m| m.focused().is_none() && m.had_focus_last_frame(resp.id));
    if real
        && opener_held_focus
        && overlay::top(&ctx) == Some(menu_id)
        && (crate::framework::escape_pressed(&ctx) || !craft::ui::runtime::keys::escape_places(&ctx).is_empty())
    {
        overlay::request_close(&ctx, menu_id, overlay::CloseReason::Escape);
    }
    let mut clicked = None;
    let out = Menu::new(crate::tl!("Shortcut menu"))
        .id(menu_id)
        .opened_by(resp, Trigger::Manual)
        .anchor(Anchor::Pointer)
        .open(Bind::bound(&mut shown))
        .show(ui, |ui, _| {
            if let Some(groups) = command_entries(app) {
                menu_rows_ui(ui, &groups, &mut clicked);
            }
        });
    if clicked.is_some() || out.output.closed.is_some() {
        shown = false;
    }
    if real {
        // Opening by pointer leaves Enter, Space and typing with the command line, matching `show`.
        if open && shown {
            crate::framework::return_focus_to_drawing(&ctx);
        } else if !shown
            && !matches!(out.output.closed, Some(overlay::CloseReason::FocusLeft(_)))
            && !overlay::any_open(&ctx, overlay::OpenFilter::Modal)
            && !crate::framework::popup_opened_in_frame(&ctx, frame)
        {
            let own_family = overlay::family(&ctx, menu_id);
            let other_popup_open = overlay::open_popups(&ctx).iter().any(|(id, _, _)| *id != menu_id && !own_family.contains(id));
            if !other_popup_open {
                crate::framework::return_focus_to_drawing(&ctx);
            }
        }
        ui.data_mut(|d| d.insert_temp(state_id, (shown, epoch)));
    }
    if let Some(id) = clicked {
        choose(app, &id);
    }
    enter
}
