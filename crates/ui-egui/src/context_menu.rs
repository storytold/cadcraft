//! The canvas's right-click menus, after AutoCAD's shortcut menus:
//!
//! - **No command running** ([`entries`], opened by holding the button: a quick right-click is
//!   Enter, which repeats the last command): Repeat the last command, Recent Commands, the
//!   Clipboard and Isolate; with a selection the editing commands, Draw Order, Group, the edit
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
//! - **Shift/Ctrl+right-click** ([`snap_entries`]): the object snap menu. Its items type the point
//!   modifiers and snap overrides (`_from`, `_endp`, `_non`…) at the current point prompt.
//!
//! An item for a command appears only when that command is registered, so the menus pick up
//! commands as they land. Choosing an item ([`choose`]) starts its command like the menu bar, or
//! gives the running command the same input as typing it on the command line.

use cadcraft_doc::{EntityKind, Handle};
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
/// Gives the running command the keyword that follows.
pub const KEYWORD: &str = "keyword:";
/// An object snap menu item ([`choose_snap`]).
pub const SNAP: &str = "snap:";
/// Dimension Style ▸ item: the selected dimensions take the style that follows.
pub const DIM_STYLE: &str = "dimstyle:";
/// Precision ▸ item: the selected dimensions show this many decimal places (an override).
pub const DIM_PRECISION: &str = "dimprecision:";
/// The image position-lock control: its label states the current state, and choosing it runs
/// IMAGEPOSITIONLOCK for the image edge the cursor reached. It carries no target of its own: the
/// target is [`CadApp`](crate::CadApp)'s canvas (the leaf may live in a block definition, which a
/// handle alone does not name).
pub const IMAGE_LOCK: &str = "ui.imagepositionlock";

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
    if let Some(last) = app.session.last_command.as_deref().and_then(find_command) {
        let label = crate::tf!("Repeat {command}", command = last.id.to_ascii_uppercase());
        first.push(Entry::Item { label, id: last.id.to_string(), shortcut: None, enabled: crate::clipboard::offered(&app.session, last) });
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
    // In the Block Editor: save the block or go back to the drawing.
    if app.session.state().is_ok_and(|st| st.block_edit.is_some()) {
        push(&mut groups, items(app, &["bsave", "bsaveas", "bclose"]));
    }
    let mut clip: Vec<Entry> = sub("Clipboard", items(app, CLIPBOARD)).into_iter().collect();
    clip.extend(sub("Isolate", items(app, ISOLATE)));
    push(&mut groups, clip);
    let selected = !app.session.selection().is_empty();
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
        EntityKind::Image(_) => vec![("imageclip", None)],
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
    out.extend(image_lock_entry(app));
    out.extend(dimension_entries(app));
    out
}

/// The image the lock control acts on as (the selected object, the block that owns the leaf, the
/// leaf image). A single selected image is itself; a single selected reference is the one image
/// its definition holds. The edge the menu was opened on wins, then the live edge under the
/// cursor, so overlapping images in one definition are told apart and the leaf does not change
/// while the pointer moves into the menu. The selection alone resolves it only when it names one
/// image.
fn image_lock_target(app: &CadApp) -> Option<(Handle, Option<String>, Handle)> {
    let sel = app.session.selection();
    let top = *sel.first().filter(|_| sel.len() == 1)?;
    let menu_edge = match &app.canvas.menu_image_target {
        Some((epoch, revision, edge)) if *epoch == app.session.doc_epoch && *revision == app.session.state().ok()?.revision => edge.as_ref(),
        Some(_) => return None,
        None => None,
    };
    // The edge the menu was opened on wins, so a pointer moving into the menu keeps the leaf it
    // was opened with; the live hover is next, then the selection when it is unambiguous.
    for target in [menu_edge, app.canvas.image_target.as_ref()].into_iter().flatten() {
        if target.top == top {
            return Some((top, target.owner.clone(), target.leaf));
        }
    }
    let d = app.session.doc().ok()?;
    let e = d.entity(top)?;
    if matches!(e.kind, EntityKind::Image(_)) {
        return Some((top, None, top));
    }
    // Two leaves are enough to know the reference is ambiguous; stop there. An incomplete scan
    // is not evidence of exactly one leaf either.
    let scan = cadcraft_engine::image_lock::leaf_images_bounded(d, e, 2, app.session.pick_view());
    if !scan.complete || scan.leaves.len() != 1 {
        return None;
    }
    let (owner, leaf) = scan.leaves.into_iter().next()?;
    Some((top, owner, leaf))
}

/// The one image position-lock control, for the image edge the drafter reached: Lock Position when
/// it is movable, Unlock Position when it is locked. Only a single selected object offers it, so
/// there is never an ambiguous lock target.
fn image_lock_entry(app: &CadApp) -> Option<Entry> {
    let (_, owner, leaf) = image_lock_target(app)?;
    let locked = app.session.image_position_locked(owner.as_deref(), leaf)?;
    Some(Entry::Item { label: if locked { "Unlock Position" } else { "Lock Position" }.into(), id: IMAGE_LOCK.into(), shortcut: None, enabled: true })
}

/// Lock or unlock the position of the image the drafter reached: one undoable command, which
/// leaves the drawing and both history stacks untouched when the state does not change.
fn image_lock_action(app: &mut CadApp) {
    let Some((_, owner, leaf)) = image_lock_target(app) else { return };
    let locked = app.session.image_position_locked(owner.as_deref(), leaf).unwrap_or(false);
    let mut params = json!({ "handle": leaf.hex(), "locked": !locked });
    if let Some(owner) = &owner {
        params["block"] = json!(owner);
    }
    let _ = app.run("imagepositionlock", params);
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
    } else if id == IMAGE_LOCK {
        image_lock_action(app);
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

/// The object snap menu (Shift/Ctrl+right-click): Temporary track point, From, Mid Between 2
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

/// Lay out menu groups, separated by lines; the chosen item's id lands in `clicked`.
pub fn groups_ui(ui: &mut egui::Ui, groups: &[Vec<Entry>], clicked: &mut Option<String>) {
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        for e in group {
            entry_ui(ui, e, clicked);
        }
    }
}

/// A right-click menu of the drawing. Only real clicks open and close it: with the drawing focused, egui makes Enter and
/// Space clicks of it, and those go to the command line.
pub(crate) fn popup(drawing: &egui::Response) -> egui::Popup<'static> {
    let open = if drawing.secondary_clicked() { Some(true) } else { drawing.clicked_by(egui::PointerButton::Primary).then_some(false) };
    egui::Popup::context_menu(drawing).open_memory(open.map(egui::SetOpenCommand::Bool))
}

/// Attach the menu to the canvas response: it opens on a right-click, as the object snap menu
/// when that click held Shift or Ctrl (`CanvasState::snap_menu`).
pub fn show(app: &mut CadApp, resp: &egui::Response) {
    let mut clicked = None;
    let snap = app.canvas.snap_menu;
    // Right-Click Customization: with the time-sensitive right-click off and nothing selected
    // (Default mode) or a selection (Edit mode), a right-click may repeat the last command instead
    // of opening the menu. With no last command yet, it opens the menu. With the time-sensitive
    // right-click on, a quick click is already Enter ([`in_command`]) and a longer one is this
    // menu, as in AutoCAD.
    let o = &app.options;
    let mode =
        if o.right_click_default == o.right_click_edit || app.session.selection().is_empty() { o.right_click_default } else { o.right_click_edit };
    if !snap
        && !o.time_sensitive_right_click
        && mode == crate::options::IdleClick::Repeat
        && let Some(last) = app.session.last_command.clone()
    {
        if resp.secondary_clicked() {
            app.start(&last);
        }
        return;
    }
    let open = popup(resp)
        .show(|ui| {
            let groups = if snap { snap_entries(app) } else { entries(app) };
            groups_ui(ui, &groups, &mut clicked);
        })
        .is_some();
    let chosen = clicked.is_some();
    match clicked {
        Some(id) if snap => choose_snap(app, &id),
        Some(id) => choose(app, &id),
        None => {}
    }
    if !open || chosen {
        app.canvas.menu_image_target = None;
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
pub fn in_command(app: &mut CadApp, ui: &egui::Ui, inside: bool, right_clicked: bool) -> bool {
    let ctx = ui.ctx().clone();
    let press_id = egui::Id::unique("cc_command_menu_press");
    let popup_id = egui::Id::unique("cc_command_menu");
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
    let enter = running && inside && right_clicked && !open && (timed || !menu);
    if !running {
        // Between commands a quick click is Enter too (as in AutoCAD): it runs the typed command,
        // or repeats the last one; held, it opens the shortcut menu. A grip with options keeps
        // its menu.
        let something = !app.cmd.buffer.trim().is_empty() || app.session.last_command.is_some();
        return timed && quick && inside && right_clicked && !app.canvas.snap_menu && app.canvas.grip_menu.is_none() && something;
    }
    let mut clicked = None;
    let popup = egui::Popup::new(popup_id, ctx, egui::PopupAnchor::PointerFixed, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)));
    popup.show(|ui| {
        if let Some(groups) = command_entries(app) {
            groups_ui(ui, &groups, &mut clicked);
        }
    });
    if let Some(id) = clicked {
        choose(app, &id);
    }
    enter
}

#[cfg(test)]
mod image_position_lock {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use cadcraft_doc::{Block, Common, Entity, EntityKind, Handle, Image, Insert, Space, Viewport};
    use cadcraft_engine::Session;
    use cadcraft_engine::select::ImageTarget;
    use cadcraft_geom::{Vec2, Vec3};

    fn label(entry: &Entry) -> &str {
        match entry {
            Entry::Item { label, .. } | Entry::Sub { label, .. } => label,
        }
    }

    fn image(at: f64) -> EntityKind {
        EntityKind::Image(Image { insert: Vec3::new(at, 0.0, 0.0), ..Image::default() })
    }

    /// An 8 x 4 image (2 units per pixel) at `at`: a placement with a real edge to reach.
    fn sized_image(at: f64) -> EntityKind {
        EntityKind::Image(Image {
            insert: Vec3::new(at, 0.0, 0.0),
            u: Vec3::new(2.0, 0.0, 0.0),
            v: Vec3::new(0.0, 2.0, 0.0),
            size: Vec2::new(4.0, 2.0),
            ..Image::default()
        })
    }

    fn with_lock(kind: EntityKind, locked: bool) -> (Common, EntityKind) {
        let mut common = Common::default();
        common.set_image_position_locked(locked);
        (common, kind)
    }

    #[test]
    fn the_edge_control_offers_the_one_action_for_the_current_state() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (common, kind) = with_lock(image(0.0), true);
        let h = app.session.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap();
        app.session.set_selection(vec![h]);
        app.canvas.image_target = Some(ImageTarget { top: h, leaf: h, owner: None });

        assert_eq!(label(&image_lock_entry(&app).expect("the edge control")), "Unlock Position");
        image_lock_action(&mut app);
        assert_eq!(app.session.image_position_locked(None, h), Some(false));
        assert_eq!(label(&image_lock_entry(&app).expect("the edge control")), "Lock Position");

        // Locking again is one undoable action; undo brings the unlocked state back.
        image_lock_action(&mut app);
        assert_eq!(app.session.image_position_locked(None, h), Some(true));
        app.session.undo().unwrap();
        assert_eq!(app.session.image_position_locked(None, h), Some(false));
    }

    #[test]
    fn a_multi_object_selection_has_no_ambiguous_lock_target() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (common, kind) = with_lock(image(0.0), false);
        let h = app.session.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap();
        let other = app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), image(10.0)).unwrap();
        app.session.set_selection(vec![h, other]);
        app.canvas.image_target = Some(ImageTarget { top: h, leaf: h, owner: None });
        assert!(image_lock_entry(&app).is_none());
    }

    #[test]
    fn a_cycled_lower_reference_keeps_its_selected_image_edge_control() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let d = app.session.doc_mut().unwrap();
        d.header.set_i64("IMAGEFRAME", 0);
        for (name, leaves) in [("SAMPLE_LOWER", vec![(Handle(0x700), 0.0), (Handle(0x701), 20.0)]), ("SAMPLE_UPPER_A", vec![(Handle(0x702), 0.0)])] {
            let mut block = Block::new(name);
            for (handle, at) in leaves {
                let (common, kind) = with_lock(sized_image(at), true);
                block.entities.push(Entity { handle, common, kind });
            }
            d.blocks.insert(name.into(), std::sync::Arc::new(block));
        }
        let lower =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_LOWER".into(), ..Insert::default() })).unwrap();
        let upper =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_UPPER_A".into(), ..Insert::default() })).unwrap();
        let p = Vec2::new(4.0, 0.0);
        let candidates = app.session.pick_candidates(p);
        assert!(candidates.contains(&lower) && candidates.contains(&upper), "both references are eligible cycling targets: {candidates:?}");
        app.session.pick_cycled(lower, false).unwrap();
        assert_eq!(app.session.selection(), &[lower], "this is the actual selection-cycling path");
        let target = app.session.image_edge_at_with(p, 0.01).expect("the coincident edge");
        assert_eq!(target.top, upper, "the unfiltered hover walk chooses the topmost reference");
        let target = app.session.image_control_at_with(p, 0.01).expect("the selected reference's coincident edge");
        assert_eq!((target.top, target.leaf), (lower, Handle(0x700)));
        app.canvas.image_target = Some(target.clone());
        app.canvas.menu_image_target = Some((app.session.doc_epoch, app.session.state().unwrap().revision, Some(target)));
        assert!(image_lock_entry(&app).is_some(), "the selected lower reference has one image at this edge and must retain its control");
        image_lock_action(&mut app);
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_LOWER"), Handle(0x700)), Some(false));
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_LOWER"), Handle(0x701)), Some(true));
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_UPPER_A"), Handle(0x702)), Some(true));
    }

    #[test]
    fn a_cycled_nested_array_keeps_its_captured_leaf_and_refuses_another_parents_edge() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let d = app.session.doc_mut().unwrap();
        d.header.set_i64("IMAGEFRAME", 0);
        let mut inner = Block::new("SAMPLE_INNER");
        for (leaf, at) in [(Handle(0x700), 0.0), (Handle(0x701), 20.0)] {
            let (common, kind) = with_lock(sized_image(at), true);
            inner.entities.push(Entity { handle: leaf, common, kind });
        }
        d.blocks.insert("SAMPLE_INNER".into(), std::sync::Arc::new(inner));
        let mut lower = Block::new("SAMPLE_ARRAY");
        lower.entities.push(Entity {
            handle: Handle(0x710),
            common: Common::default(),
            kind: EntityKind::Insert(Insert { block: "SAMPLE_INNER".into(), cols: 2, col_spacing: 40.0, ..Default::default() }),
        });
        d.blocks.insert("SAMPLE_ARRAY".into(), std::sync::Arc::new(lower));
        let mut upper = Block::new("SAMPLE_UPPER_B");
        for (leaf, at) in [(Handle(0x702), 40.0), (Handle(0x703), 70.0)] {
            let (common, kind) = with_lock(sized_image(at), true);
            upper.entities.push(Entity { handle: leaf, common, kind });
        }
        d.blocks.insert("SAMPLE_UPPER_B".into(), std::sync::Arc::new(upper));
        let lower = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(Insert { block: "SAMPLE_ARRAY".into(), insert: Vec3::new(100.0, 0.0, 0.0), ..Default::default() }),
            )
            .unwrap();
        let upper = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(Insert { block: "SAMPLE_UPPER_B".into(), insert: Vec3::new(100.0, 0.0, 0.0), ..Default::default() }),
            )
            .unwrap();
        let edge = Vec2::new(144.0, 0.0);
        assert_eq!(app.session.image_edge_at_with(edge, 0.01).unwrap().top, upper);
        let candidates = app.session.pick_candidates(edge);
        assert!(candidates.contains(&lower) && candidates.contains(&upper));
        app.session.pick_cycled(lower, false).unwrap();
        let target = app.session.image_control_at_with(edge, 0.01).unwrap();
        assert_eq!((target.top, target.owner.as_deref(), target.leaf), (lower, Some("SAMPLE_INNER"), Handle(0x700)));
        app.canvas.menu_image_target = Some((app.session.doc_epoch, app.session.state().unwrap().revision, Some(target)));
        // Moving into the menu can lose the live hover; the actual captured leaf still wins.
        app.canvas.image_target = None;
        assert!(image_lock_entry(&app).is_some());
        image_lock_action(&mut app);
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_INNER"), Handle(0x700)), Some(false));
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_INNER"), Handle(0x701)), Some(true));
        assert_eq!(app.session.image_position_locked(Some("SAMPLE_UPPER_B"), Handle(0x702)), Some(true));
        let miss = Vec2::new(174.0, 0.0);
        assert_eq!(app.session.image_edge_at_with(miss, 0.01).unwrap().top, upper, "another parent's visible edge exists here");
        assert_eq!(app.session.image_control_at_with(miss, 0.01), None, "a selected-parent miss must not fall through");
        app.canvas.menu_image_target = None;
        assert!(image_lock_entry(&app).is_none(), "without an edge the two distinct lower leaves remain ambiguous");
    }

    #[test]
    fn the_menu_uses_the_edge_it_was_opened_on() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (first, second) = (Handle(0x700), Handle(0x701));
        let d = app.session.doc_mut().unwrap();
        let mut block = Block::new("TITLE");
        for (h, at) in [(first, 0.0), (second, 20.0)] {
            let (common, kind) = with_lock(image(at), true);
            block.entities.push(Entity { handle: h, common, kind });
        }
        d.blocks.insert("TITLE".into(), std::sync::Arc::new(block));
        let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "TITLE".into(), ..Insert::default() })).unwrap();
        app.session.set_selection(vec![ins]);
        // The pointer is over the first image's edge, but the menu was opened on the second one.
        app.canvas.image_target = Some(ImageTarget { top: ins, leaf: first, owner: Some("TITLE".into()) });
        app.canvas.menu_image_target = Some((
            app.session.doc_epoch,
            app.session.state().unwrap().revision,
            Some(ImageTarget { top: ins, leaf: second, owner: Some("TITLE".into()) }),
        ));
        let (top, owner, leaf) = image_lock_target(&app).expect("the target");
        assert_eq!((top, owner.as_deref(), leaf), (ins, Some("TITLE"), second), "the edge the menu opened on wins");
        app.session.touch();
        assert!(image_lock_target(&app).is_none(), "a changed drawing invalidates the captured edge");
    }

    #[test]
    fn an_open_image_menu_cannot_change_a_second_drawing_with_the_same_handles() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (common, kind) = with_lock(sized_image(0.0), true);
        let h = app.session.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap();
        let first = app.session.active;
        let copy = app.session.doc().unwrap().clone();
        let second = app.session.open_drawing(copy, "Second", None);
        app.run("document.switch", json!({ "index": first })).unwrap();
        app.session.set_selection(vec![h]);
        let at = Vec2::new(4.0, 0.0);
        assert_eq!(crate::canvas::capture_menu_image_target(&mut app, true, Some(at), 10.0).unwrap().leaf, h);
        assert!(image_lock_entry(&app).is_some(), "the open menu offers the first drawing's lock action");

        app.run("document.switch", json!({ "index": second })).unwrap();
        app.session.set_selection(vec![h]);
        assert!(image_lock_entry(&app).is_none());
        choose(&mut app, IMAGE_LOCK);
        assert_eq!(app.session.image_position_locked(None, h), Some(true), "the old menu cannot change the second drawing");

        crate::canvas::capture_menu_image_target(&mut app, true, Some(at), 10.0).unwrap();
        choose(&mut app, IMAGE_LOCK);
        assert_eq!(app.session.image_position_locked(None, h), Some(false), "the new menu can change the second drawing");
    }

    #[test]
    fn a_nested_images_control_names_its_block_while_the_reference_is_selected() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (common, kind) = with_lock(image(0.0), true);
        let leaf = Handle(0x500);
        let d = app.session.doc_mut().unwrap();
        let mut block = Block::new("TITLE");
        block.entities.push(Entity { handle: leaf, common, kind });
        d.blocks.insert("TITLE".into(), std::sync::Arc::new(block));
        let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "TITLE".into(), ..Insert::default() })).unwrap();
        app.session.set_selection(vec![ins]);
        app.canvas.image_target = Some(ImageTarget { top: ins, leaf, owner: Some("TITLE".into()) });

        assert_eq!(app.session.image_position_locked(Some("TITLE"), leaf), Some(true));
        assert_eq!(label(&image_lock_entry(&app).expect("the edge control")), "Unlock Position");
        image_lock_action(&mut app);
        // The lock changed in the shared definition, not in an occurrence override.
        let block = app.session.doc().unwrap().block("TITLE").unwrap().clone();
        let saved = block.entities.get(leaf).unwrap();
        assert!(!saved.common.image_position_locked());
    }

    /// The menu takes the leaf the engine's edge walk chose — the one drawn on top — and
    /// changes only that leaf's state, not a lower coincident one's.
    #[test]
    fn the_menu_acts_on_the_topmost_coincident_leaf_only() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (lower, upper) = (Handle(0x700), Handle(0x701));
        let (common, kind) = with_lock(sized_image(0.0), true);
        let (upper_common, upper_kind) = with_lock(sized_image(0.0), false);
        let d = app.session.doc_mut().unwrap();
        let mut block = Block::new("PIC");
        block.entities.push(Entity { handle: lower, common, kind });
        block.entities.push(Entity { handle: upper, common: upper_common, kind: upper_kind });
        d.blocks.insert("PIC".into(), std::sync::Arc::new(block));
        let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PIC".into(), ..Insert::default() })).unwrap();
        app.session.set_selection(vec![ins]);
        let target = app.session.image_edge_at(Vec2::new(8.0, 0.0)).expect("the edge control");
        assert_eq!(target.leaf, upper, "the leaf drawn last is the target");
        app.canvas.menu_image_target = Some((app.session.doc_epoch, app.session.state().unwrap().revision, Some(target)));
        // The top leaf is unlocked, so the menu offers Lock Position; the lower leaf is locked.
        assert_eq!(label(&image_lock_entry(&app).expect("the edge control")), "Lock Position");
        image_lock_action(&mut app);
        let d = app.session.doc().unwrap();
        let block = d.block("PIC").unwrap();
        assert!(block.entities.get(upper).unwrap().common.image_position_locked(), "the top leaf was locked");
        assert!(block.entities.get(lower).unwrap().common.image_position_locked(), "the lower leaf kept its own state: the menu did not act on it");
    }

    #[test]
    fn a_viewport_frozen_leaf_does_not_get_a_selection_only_lock_control() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let (mut common, kind) = with_lock(sized_image(0.0), true);
        common.layer = "PIC".into();
        let d = app.session.doc_mut().unwrap();
        d.ensure_layer("PIC");
        let mut block = Block::new("PIC");
        block.entities.push(Entity { handle: Handle(0x700), common, kind });
        d.blocks.insert("PIC".into(), std::sync::Arc::new(block));
        let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PIC".into(), ..Insert::default() })).unwrap();
        let paper = Space::Paper(d.layouts[0].name.clone());
        let vp = d
            .add(&paper, Common::default(), EntityKind::Viewport(Viewport { id: 2, frozen_layers: vec!["PIC".into()], ..Viewport::default() }))
            .unwrap();
        let st = app.session.state_mut().unwrap();
        st.space = paper;
        st.mspace = Some(vp);
        app.session.set_selection(vec![ins]);
        assert!(image_lock_entry(&app).is_none(), "the selection fallback must not expose a viewport-frozen image");
        assert!(app.session.execute("imagepositionlock", &json!({})).is_err(), "the command fallback uses the same visibility");
        // The same reference has a control when the image is visible on the Model tab.
        app.session.state_mut().unwrap().mspace = None;
        app.session.state_mut().unwrap().space = Space::Model;
        assert!(image_lock_entry(&app).is_some());
        assert_eq!(app.session.execute("imagepositionlock", &json!({})).unwrap()["locked"], true);
    }

    #[test]
    fn a_selected_dimension_offers_the_lock_of_the_image_its_block_draws() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let leaf = Handle(0x710);
        let (common, kind) = with_lock(sized_image(0.0), true);
        let mut block = Block::new("*D_LOCK");
        // The dimension translates its block by group 12 and ignores this base.
        block.base = Vec3::new(5.0, 5.0, 0.0);
        block.entities.push(Entity { handle: leaf, common, kind });
        let d = app.session.doc_mut().unwrap();
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        d.header.set_i64("IMAGEFRAME", 0);
        let h = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Dimension(cadcraft_doc::Dimension {
                    kind: cadcraft_doc::DimKind::Aligned,
                    defpt: Vec3::new(8.0, 4.0, 0.0),
                    text_mid: Vec3::new(4.0, 4.0, 0.0),
                    p13: Vec3::ZERO,
                    p14: Vec3::new(8.0, 0.0, 0.0),
                    p15: Vec3::ZERO,
                    p16: Vec3::ZERO,
                    text: " ".into(),
                    style: "Standard".into(),
                    measurement: 8.0,
                    text_rotation: 0.0,
                    user_text_pos: false,
                    block: Some("*D_LOCK".into()),
                    insertion_point: Vec3::ZERO,
                    overrides: Default::default(),
                    assoc: Vec::new(),
                    marks: Default::default(),
                }),
            )
            .unwrap();
        app.session.set_selection(vec![h]);
        // The dimension's block content is a rendered container, so the selection fallback resolves
        // the one image leaf it draws: the same control an INSERT's definition offers.
        assert_eq!(label(&image_lock_entry(&app).expect("the dimension's image control")), "Unlock Position");
        image_lock_action(&mut app);
        assert_eq!(app.session.image_position_locked(Some("*D_LOCK"), leaf), Some(false), "the shared definition's leaf is unlocked");
    }
}
