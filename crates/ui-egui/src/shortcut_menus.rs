//! Right-click menus outside the drawing area, after AutoCAD's shortcut menus: the command line,
//! the drawing (file) tabs, the layout tabs, and the Layers and Properties palettes. (The
//! drawing area's menus are [`crate::context_menu`].)
//!
//! Every item goes through a command: an item id is a command id, started like a menu item, or
//! one of the forms [`choose`] reads: `run:<command>:<JSON params>`, `layout:<op>:<name>`,
//! `drawing:<op>:<index>` and `cmdline:<op>`. Items for commands that aren't registered are
//! left out.

use cadcraft_engine::{Input, find_command};
use serde_json::{Value, json};

use crate::CadApp;
use crate::menus::{Entry, activate};

/// How many recent commands the command line menu lists.
const RECENT: usize = 8;
/// The command line history heights offered (lines).
const LINES: &[usize] = &[0, 1, 3, 5, 8, 12];

fn item(app: &CadApp, id: &str, label: Option<&str>) -> Option<Entry> {
    let spec = find_command(id).map(|s| (s.label, s.shortcut, (s.enabled)(&app.session).is_ok()));
    let ui = crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| (c.1, c.3, true));
    let (default, shortcut, enabled) = spec.or(ui)?;
    Some(Entry::Item { label: label.unwrap_or(default).to_string(), id: id.to_string(), shortcut: shortcut.map(str::to_string), enabled })
}

/// An item that is not a command of its own (it runs one with parameters, or acts on a tab).
fn action(label: &str, id: String, enabled: bool) -> Entry {
    Entry::Item { label: label.into(), id, shortcut: None, enabled }
}

/// An item running `command` with `params`, when the command exists.
fn run(label: &str, command: &str, params: Value) -> Option<Entry> {
    let known = find_command(command).is_some() || crate::menus::is_ui_command(command);
    known.then(|| action(label, format!("run:{command}:{params}"), true))
}

fn push(groups: &mut Vec<Vec<Entry>>, group: Vec<Entry>) {
    if !group.is_empty() {
        groups.push(group);
    }
}

/// The command line's menu: Recent Commands, Dynamic Input, the history window and its height,
/// Copy History and Clear.
pub fn command_line_entries(app: &CadApp) -> Vec<Vec<Entry>> {
    let mut groups = Vec::new();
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
    if !recent.is_empty() {
        groups.push(vec![Entry::Sub { label: "Recent Commands".into(), children: recent }]);
    }
    push(&mut groups, ["dynmode", "ui.toggle.history"].iter().filter_map(|id| item(app, id, None)).collect());
    let lines: Vec<Entry> = LINES.iter().filter_map(|n| run(&n.to_string(), "ui.cmdline.lines", json!({ "lines": n }))).collect();
    if !lines.is_empty() {
        groups.push(vec![Entry::Sub { label: "Lines of Command History".into(), children: lines }]);
    }
    let mut edit = vec![action("Copy History", "cmdline:copy".into(), !app.session.log.is_empty())];
    edit.extend(item(app, "ui.cmdline.clear", None));
    groups.push(edit);
    groups
}

/// A drawing tab's menu (`index` into the open drawings): New, Open, Save, Save As, Save All,
/// Close, Close All Other Drawings and Copy Full File Path. Save and Save As act on that drawing.
pub fn drawing_tab_entries(app: &CadApp, index: usize) -> Vec<Vec<Entry>> {
    let path = app.session.docs.get(index).and_then(|d| d.path.clone());
    let others = app.session.docs.len() > 1;
    let mut groups = Vec::new();
    push(&mut groups, ["new", "ui.open"].iter().filter_map(|id| item(app, id, None)).collect());
    let save: Vec<Entry> = [("qsave", "Save"), ("ui.saveas", "Save As...")]
        .iter()
        .filter_map(|(id, label)| item(app, id, Some(label)).map(|_| action(label, format!("drawing:{id}:{index}"), true)))
        .chain(item(app, "saveall", None))
        .collect();
    push(&mut groups, save);
    let close = vec![
        action("Close", format!("drawing:close:{index}"), true),
        action("Close All Other Drawings", format!("drawing:closeothers:{index}"), others),
    ];
    push(&mut groups, close);
    groups.push(vec![action("Copy Full File Path", format!("drawing:copypath:{index}"), path.is_some())]);
    groups
}

/// A layout tab's menu (`name` is the layout, "Model" the model tab): New Layout, From Template,
/// Delete, Rename and Copy (layouts only), Page Setup Manager and Print. Delete, Rename and Copy
/// go through LAYOUT's prompts, so Rename and Copy ask for the new name on the command line.
pub fn layout_tab_entries(app: &CadApp, name: &str) -> Vec<Vec<Entry>> {
    let model = name == "Model";
    let layout = |op: &str, label: &str| action(label, format!("layout:{op}:{name}"), true);
    let mut groups = Vec::new();
    let mut new: Vec<Entry> = item(app, "layout.new", None).map(|_| layout("new", "New Layout")).into_iter().collect();
    new.extend(item(app, "layout.newarea", None).map(|_| layout("newarea", "New Layout from Area...")));
    if find_command("layout").is_some() {
        new.push(layout("template", "From Template..."));
        if !model {
            new.extend([layout("delete", "Delete Layout"), layout("rename", "Rename Layout"), layout("copy", "Copy Layout")]);
        }
    }
    push(&mut groups, new);
    // A layout opened from this tab gets its viewport by MVIEW (the starting layouts have none).
    if !model && find_command("mview").is_some() {
        push(&mut groups, vec![layout("viewport", "New Viewport")]);
    }
    let out: Vec<Entry> = [("pagesetup", "Page Setup Manager..."), ("plot", "Print...")]
        .iter()
        .filter(|(id, _)| find_command(id).is_some())
        .map(|(id, label)| layout(id, label))
        .collect();
    push(&mut groups, out);
    groups
}

/// A layer's menu in the Layers palette: Set Current, On/Off, Freeze/Thaw, Lock/Unlock, Delete and
/// the Layer Properties Manager.
pub fn layer_entries(app: &CadApp, name: &str) -> Vec<Vec<Entry>> {
    let Ok(d) = app.session.doc() else { return Vec::new() };
    let Some(l) = d.layers.iter().find(|l| l.name.eq_ignore_ascii_case(name)) else { return Vec::new() };
    let set = |label: &str, key: &str, value: bool| run(label, "layer.set", json!({ "name": name, key: value }));
    let mut groups = Vec::new();
    push(&mut groups, run("Set Current", "layer.current", json!({ "name": name })).into_iter().collect());
    push(
        &mut groups,
        [
            if l.on { set("Turn Off Layer", "on", false) } else { set("Turn On Layer", "on", true) },
            if l.frozen { set("Thaw Layer", "frozen", false) } else { set("Freeze Layer", "frozen", true) },
            if l.locked { set("Unlock Layer", "locked", false) } else { set("Lock Layer", "locked", true) },
        ]
        .into_iter()
        .flatten()
        .collect(),
    );
    push(&mut groups, run("Delete Layer", "layer.delete", json!({ "name": name })).into_iter().collect());
    push(&mut groups, item(app, "ui.dialog.layers", None).into_iter().collect());
    groups
}

/// The Properties palette's menu: Quick Select, Select All, Deselect All, and hiding the palette.
pub fn properties_entries(app: &CadApp) -> Vec<Vec<Entry>> {
    let mut groups = Vec::new();
    push(&mut groups, ["qselect", "selectall", "ai_deselect"].iter().filter_map(|id| item(app, id, None)).collect());
    push(&mut groups, run("Hide Palette", "ui.dock", json!({ "operation": "close", "panel": "properties" })).into_iter().collect());
    groups
}

/// Run a chosen item. `ctx` is for the items that copy text to the system clipboard.
pub fn choose(app: &mut CadApp, ctx: &egui::Context, id: &str) {
    if let Some(rest) = id.strip_prefix("run:") {
        let Some((command, params)) = rest.split_once(':') else { return };
        let params = serde_json::from_str(params).unwrap_or(Value::Null);
        if let Err(e) = app.run(command, params) {
            app.session.echo(e);
        }
    } else if id == "cmdline:copy" {
        ctx.copy_text(app.session.log.join("\n"));
    } else if let Some(rest) = id.strip_prefix("drawing:") {
        let Some((op, index)) = rest.split_once(':') else { return };
        let Ok(index) = index.parse::<usize>() else { return };
        drawing_action(app, ctx, op, index);
    } else if let Some(rest) = id.strip_prefix("layout:") {
        let Some((op, name)) = rest.split_once(':') else { return };
        layout_action(app, op, name);
    } else {
        activate(app, id);
    }
}

fn drawing_action(app: &mut CadApp, ctx: &egui::Context, op: &str, index: usize) {
    match op {
        "close" => app.request_close(Some(index)),
        "closeothers" => app.request_close_others(index),
        "copypath" => {
            if let Some(p) = app.session.docs.get(index).and_then(|d| d.path.clone()) {
                ctx.copy_text(p);
            }
        }
        // Save, Save As: on that drawing.
        command => {
            if index != app.session.active {
                let _ = app.run("document.switch", json!({ "index": index }));
            }
            app.ui.start_tab = false;
            activate(app, command);
        }
    }
}

/// Give the running command a keyword, then type `text` (a name; the prompt takes it whole).
fn keyword_then(app: &mut CadApp, keyword: &str, text: &str) {
    if let Err(e) = app.session.input(Input::Keyword(keyword.into())) {
        app.session.echo(e.to_string());
        return;
    }
    app.cmdline(text);
}

/// A new layout from the menu's "New Layout from Area...": the next free name is taken, then the
/// command asks for the part of the model it shows (two corners picked in the Model tab, or Enter
/// for the whole drawing) and ends in the new layout. Esc leaves things as they were.
fn new_layout_from_area(app: &mut CadApp) {
    app.start("layout.newarea");
    if app.session.running.as_ref().is_some_and(|r| r.id == "layout.newarea")
        && let Err(e) = app.session.input(Input::Enter)
    {
        app.session.echo(e.to_string());
    }
}

fn layout_action(app: &mut CadApp, op: &str, name: &str) {
    match op {
        "newarea" => new_layout_from_area(app),
        "new" => {
            if let Ok(v) = app.run("layout.new", json!({}))
                && let Some(n) = v.get("name").and_then(Value::as_str)
            {
                let _ = app.run("layout.set", json!({ "name": n }));
            }
        }
        // The layout opens and MVIEW asks for the viewport's corners there.
        "viewport" => {
            let _ = app.run("layout.set", json!({ "name": name }));
            activate(app, "mview");
        }
        "pagesetup" | "plot" => {
            let _ = app.run("layout.set", json!({ "name": name }));
            activate(app, op);
        }
        // Asks for the file, then which of its layouts when it has several.
        "template" => activate(app, "layout.template"),
        // LAYOUT's options, as typed: Rename and Copy ask for the new name.
        "delete" | "rename" | "copy" => {
            activate(app, "layout");
            if app.session.running.as_ref().is_some_and(|r| r.id == "layout") {
                let keyword = match op {
                    "delete" => "Delete",
                    "rename" => "Rename",
                    _ => "Copy",
                };
                keyword_then(app, keyword, name);
            }
        }
        _ => {}
    }
}

/// Show `groups` as the context menu of `resp` and run the chosen item.
pub fn attach(app: &mut CadApp, ui: &mut egui::Ui, resp: &egui::Response, groups: impl FnOnce(&CadApp) -> Vec<Vec<Entry>>) {
    let mut clicked = None;
    let mut build = Some(groups);
    let mut built = None;
    crate::framework::context_menu(ui, crate::tl!("Shortcut menu"), resp, ("shortcut_menu", resp.id), |ui| {
        let groups = built.get_or_insert_with(|| build.take().map_or_else(Vec::new, |f| f(app)));
        crate::context_menu::menu_rows_ui(ui, groups, &mut clicked);
    });
    if let Some(id) = clicked {
        choose(app, &resp.ctx, &id);
    }
}

/// A palette's content with a right-click menu on its background (rows with menus of their own
/// keep theirs).
pub fn palette(app: &mut CadApp, ui: &mut egui::Ui, content: fn(&mut CadApp, &mut egui::Ui), groups: fn(&CadApp) -> Vec<Vec<Entry>>) {
    // Capture Craft widgets under the pointer and the focused stop before `content` runs: a child
    // TextField or NumberField handling a secondary click queues its shared EditMenu for the next
    // pass (before `overlay::opening` reports it), so give text controls priority over the palette
    // background menu.
    let ctx = ui.ctx().clone();
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let hit_shapes = pointer.map(|pos| craft::ui::runtime::pointer::shapes_at(&ctx, pos)).unwrap_or_default();
    let focused_before = craft::ui::runtime::focus::focused_rec(&ctx);
    // Sensing clicks on the whole background takes primary presses from Craft fields.
    // Open here after the rows have had the chance to open their own menus.
    let background = ui.scope(|ui| content(app, ui)).response;
    let focused_after = craft::ui::runtime::focus::focused_rec(&ctx);
    let text_part = craft::behavior::PartKey::new("text");
    let pointer_on_text_control = pointer.is_some_and(|pos| {
        hit_shapes.iter().any(|(_, part)| part.is_some_and(|p| p.key == text_part))
            || [focused_before.as_ref(), focused_after.as_ref()].into_iter().flatten().any(|rec| {
                rec.stop.text && ctx.read_response(rec.stop.id).or_else(|| ctx.read_response(rec.stop.root)).is_some_and(|r| r.rect.contains(pos))
            })
    });
    let child_opened_edit_menu = pointer_on_text_control
        || hit_shapes.into_iter().map(|(id, _)| id).chain(focused_before.map(|r| r.stop.id)).chain(focused_after.map(|r| r.stop.id)).any(|id| {
            let menu = craft::ui::runtime::memory::sub(id, ("popup", craft::ui::contract::EDIT_MENU));
            craft::ui::runtime::overlay::opening(&ctx, menu) || craft::ui::runtime::overlay::is_open(&ctx, menu)
        });
    if child_opened_edit_menu {
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_context_menu_opened_frame"), frame));
    }
    attach_region(app, ui, &background, groups);
}

#[derive(Clone, Copy)]
struct RegionMenu {
    id: egui::Id,
    frame: u64,
}

#[derive(Clone, Copy, Default)]
struct RegionMenuState {
    shown: bool,
    epoch: u64,
    last_frame: u64,
    pointer: Option<egui::Pos2>,
}

/// Whether a dialog or another popup (other than an [`attach_region`] menu opened on an earlier
/// frame) blocks opening a new region shortcut menu.
fn region_blocked(app: &CadApp, ctx: &egui::Context, frame: u64) -> bool {
    if crate::docking::native_input_blocked(app, ctx)
        || egui::Popup::is_any_open(ctx)
        || craft::ui::runtime::overlay::any_open(ctx, craft::ui::runtime::overlay::OpenFilter::Modal)
        || crate::framework::context_menu_opened_in_frame(ctx, frame)
    {
        return true;
    }
    let open_region = ctx.data(|d| d.get_temp::<RegionMenu>(egui::Id::unique("cc_shortcut_region_menu")));
    if open_region.is_some_and(|menu| menu.frame == frame) {
        return true;
    }
    let child_edit_menu = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|pos| {
        craft::ui::runtime::pointer::shapes_at(ctx, pos).into_iter().any(|(id, _)| {
            let menu = craft::ui::runtime::memory::sub(id, ("popup", craft::ui::contract::EDIT_MENU));
            craft::ui::runtime::overlay::opening(ctx, menu) || craft::ui::runtime::overlay::is_open(ctx, menu)
        })
    });
    if child_edit_menu {
        return true;
    }
    let popups = craft::ui::runtime::overlay::open_popups(ctx);
    if popups.is_empty() {
        return false;
    }
    !open_region.is_some_and(|menu| menu.frame < frame && popups.iter().all(|(id, _, _)| *id == menu.id))
}

/// A Craft control can handle the press inside its bounds before its outer response sees it.
/// Give menus on its children priority over the menu for the whole region, while letting a
/// right-click on another row or tab replace an open region menu directly.
pub fn attach_region(app: &mut CadApp, ui: &mut egui::Ui, background: &egui::Response, groups: impl FnOnce(&CadApp) -> Vec<Vec<Entry>>) {
    use craft::behavior::overlay::Align;
    use craft::ui::contract::overlay::Anchor;
    use craft::ui::contract::{Bind, Props as _, ShowContainer as _, Trigger};
    use craft::ui::menu::Menu;

    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(&ctx);
    let region_id = egui::Id::unique("cc_shortcut_region_menu");
    let state_id = egui::Id::unique(("cc_shortcut_region_menu_state", background.id));
    let mut state = ui.data(|d| d.get_temp::<RegionMenuState>(state_id)).unwrap_or_default();
    if state.shown && state.last_frame.saturating_add(1) < frame {
        state.shown = false;
    }
    let mut opened_here = false;
    if real {
        let secondary = background.secondary_clicked() || (ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(background.rect));
        if secondary && !region_blocked(app, &ctx, frame) {
            if let Some(prev) = ctx.data(|d| d.get_temp::<RegionMenu>(region_id))
                && prev.frame < frame
            {
                craft::ui::runtime::overlay::request_close(&ctx, prev.id, craft::ui::runtime::overlay::CloseReason::Outside);
            }
            state.shown = true;
            state.epoch = state.epoch.wrapping_add(1);
            state.pointer = ui.input(|i| i.pointer.latest_pos());
            opened_here = true;
            let menu_id = egui::Id::unique((state_id, state.epoch));
            ctx.data_mut(|d| d.insert_temp(region_id, RegionMenu { id: menu_id, frame }));
            crate::framework::note_popup_opened_in_frame(&ctx, frame);
        }
        state.last_frame = frame;
    }
    if !state.shown {
        if real {
            ui.data_mut(|d| d.insert_temp(state_id, state));
        }
        return;
    }
    let menu_id = egui::Id::unique((state_id, state.epoch));
    // Another region menu or an unrelated popup (such as a field's EditMenu) took over.
    let superseded = ctx.data(|d| d.get_temp::<RegionMenu>(region_id)).is_some_and(|active| active.id != menu_id)
        || (!opened_here
            && craft::ui::runtime::overlay::open_popups(&ctx)
                .iter()
                .any(|(id, _, _)| *id != menu_id && !craft::ui::runtime::overlay::family(&ctx, *id).contains(&menu_id)));
    if real && superseded {
        state.shown = false;
        ui.data_mut(|d| d.insert_temp(state_id, state));
        return;
    }
    let mut shown = state.shown;
    let mut clicked = None;
    let mut build = Some(groups);
    let mut built = None;
    let mut menu = Menu::new(crate::tl!("Shortcut menu")).id(menu_id).opened_by(background, Trigger::Manual).open(Bind::bound(&mut shown));
    if let Some(pos) = state.pointer {
        // Keep a 2 pt gap around the pointer and flip left near the right edge so the menu does
        // not cover neighbouring tabs or layer rows on a subsequent right-click.
        let flip_left = pos.x + 220.0 > ctx.content_rect().right();
        let x = if flip_left { pos.x - 2.0 } else { pos.x + 2.0 };
        let anchor = egui::Rect::from_min_max(egui::pos2(x, pos.y - 2.0), egui::pos2(x, pos.y + 2.0));
        menu = menu.anchor(Anchor::Rect(anchor)).align(if flip_left { Align::End } else { Align::Start });
    } else {
        menu = menu.anchor(Anchor::Pointer);
    }
    let out = menu.show(ui, |ui, _| {
        let groups = built.get_or_insert_with(|| build.take().map_or_else(Vec::new, |f| f(app)));
        crate::context_menu::menu_rows_ui(ui, groups, &mut clicked);
    });
    if clicked.is_some() || out.output.closed.is_some() {
        shown = false;
    }
    if real {
        state.shown = shown;
        let active_region = ctx.data(|d| d.get_temp::<RegionMenu>(region_id));
        if !shown
            && !matches!(out.output.closed, Some(craft::ui::runtime::overlay::CloseReason::FocusLeft(_)))
            && !craft::ui::runtime::overlay::any_open(&ctx, craft::ui::runtime::overlay::OpenFilter::Modal)
            && !crate::framework::popup_opened_in_frame(&ctx, frame)
            && active_region.is_none_or(|active| active.id == menu_id)
        {
            let own_family = craft::ui::runtime::overlay::family(&ctx, menu_id);
            let other_popup_open = craft::ui::runtime::overlay::open_popups(&ctx).iter().any(|(id, _, _)| *id != menu_id && !own_family.contains(id));
            if !other_popup_open {
                crate::framework::return_focus_to_drawing(&ctx);
            }
        }
        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
    if let Some(id) = clicked {
        choose(app, &ctx, &id);
    }
}
