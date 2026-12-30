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
    // Sensing clicks on the whole background takes primary presses from Craft fields.
    // Open here after the rows have had the chance to open their own menus.
    let background = ui.scope(|ui| content(app, ui)).response;
    attach_region(app, ui, &background, groups);
}

#[derive(Clone, Copy)]
struct RegionMenu {
    id: egui::Id,
    frame: u64,
}

/// Whether a dialog or another popup (other than an [`attach_region`] menu opened on an earlier
/// frame) blocks opening a new region shortcut menu.
fn region_blocked(app: &CadApp, ctx: &egui::Context, frame: u64) -> bool {
    if crate::docking::native_input_blocked(app, ctx)
        || craft::ui::runtime::overlay::any_open(ctx, craft::ui::runtime::overlay::OpenFilter::Modal)
        || !craft::ui::runtime::overlay::open_popups(ctx).is_empty()
    {
        return true;
    }
    if !egui::Popup::is_any_open(ctx) {
        return false;
    }
    let open = ctx.data(|d| d.get_temp::<RegionMenu>(egui::Id::unique("cc_shortcut_region_menu")));
    !open.is_some_and(|menu| egui::Popup::is_id_open(ctx, menu.id) && menu.frame < frame)
}

/// A Craft control can handle the press inside its bounds before its outer response sees it.
/// Give menus on its children priority over the menu for the whole region, while letting a
/// right-click on another row or tab replace an open region menu directly.
pub fn attach_region(app: &mut CadApp, ui: &egui::Ui, background: &egui::Response, groups: impl FnOnce(&CadApp) -> Vec<Vec<Entry>>) {
    let ctx = ui.ctx();
    let frame = ctx.cumulative_frame_nr();
    let region_id = egui::Id::unique("cc_shortcut_region_menu");
    let mut menu = egui::Popup::context_menu(background).gap(2.0);
    let popup_id = menu.get_id();
    let blocked = region_blocked(app, ctx, frame);
    let mut opened_here = false;
    if blocked {
        menu = menu.open_memory(None);
    } else if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(background.rect) {
        menu = menu.open_memory(egui::SetOpenCommand::Bool(true));
        opened_here = true;
    } else if background.secondary_clicked() {
        opened_here = true;
    }
    let mut clicked = None;
    let shown = menu.show(|ui| crate::context_menu::groups_ui(ui, &groups(app), &mut clicked)).is_some();
    if shown && egui::Popup::is_id_open(ctx, popup_id) && opened_here {
        ctx.data_mut(|d| d.insert_temp(region_id, RegionMenu { id: popup_id, frame }));
    }
    if let Some(id) = clicked {
        choose(app, ctx, &id);
    }
}
