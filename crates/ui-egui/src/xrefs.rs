//! The External References palette: the drawing's xrefs with their status, type and path, and
//! Attach, Reload, Unload, Detach, Bind, Path and Open. A thin view over the engine's XREF
//! commands (`xref`, `-xref`, `xattach`, `xopen`): it reads the drawing and acts through
//! [`CadApp::run`] / [`CadApp::start`].

use cadcraft_doc::XrefStatus;
mod controls;
use egui::RichText;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

use crate::docking::Panel;
use crate::{CadApp, Pick};

/// XREF typed or chosen from a menu opens this palette; XATTACH there asks for the file first
/// (with the host's file picker, where there is one). JSON calls (with parameters) run the
/// engine's commands as they are.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() {
        return None;
    }
    match cadcraft_engine::cmd::resolve_alias(id).as_str() {
        "xref" => Some(open_palette(app)),
        "xattach" => {
            app.services.pick_open.as_ref()?;
            let was_prompting = app.session.prompting();
            app.pick_then(Pick::Open, move |app, picked| {
                let path = relative_to_host(app, &picked);
                app.start_after_pick("xattach", was_prompting)?;
                // Submit the picked filename as literal text, not through the command line: a
                // path is attacker-controlled (the file picker returns whatever the user
                // selected), and `cmdline` interprets command syntax, so a name like `'closeall`
                // would run an engine command instead of naming the file (CWE-74).
                app.session.input(cadcraft_engine::Input::Text(path)).map_err(|e| e.to_string())?;
                Ok(Value::Null)
            })
        }
        _ => None,
    }
}

/// Show the palette. The first time it docks below Properties in the right dock; after that it
/// restores its position unless it would obscure Properties.
fn open_palette(app: &mut CadApp) -> Result<Value, String> {
    let result = crate::docking::command(app, false, &json!({ "operation": "open", "panel": Panel::ExternalRefs.id() }))?;
    if crate::docking::references_share_properties(app.ui.docking.layout()) {
        return crate::docking::command(
            app,
            false,
            &json!({"operation":"move","panel":Panel::ExternalRefs.id(),"target":Panel::Properties.id(),"zone":"below"}),
        );
    }
    Ok(result)
}

/// Close the palette: Window ▸ Reference Manager while it is open, as Window ▸ QuickCalc closes
/// QuickCalc (#2273).
pub(crate) fn close_palette(app: &mut CadApp) -> Result<Value, String> {
    crate::docking::command(app, false, &json!({ "operation": "close", "panel": Panel::ExternalRefs.id() }))
}

/// A picked file inside the host drawing's folder is attached by its relative path, so the
/// project folder can move.
fn relative_to_host(app: &CadApp, picked: &str) -> String {
    let host = app.session.state().ok().and_then(|st| st.path.clone());
    let dir = host.as_deref().and_then(|h| std::path::Path::new(h).parent());
    match dir.and_then(|d| std::path::Path::new(picked).strip_prefix(d).ok()) {
        Some(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().into_owned(),
        _ => picked.to_string(),
    }
}

/// One xref as the palette lists it.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    // Stable selection key. Drawing references use their qualified block name.
    name: String,
    media: Option<String>,
    status: String,
    overlay: bool,
    path: String,
    references: usize,
    detail: String,
    stamp: Option<(u64, std::time::SystemTime)>,
}

/// The xrefs of the active drawing (cached per drawing revision: counting references walks it).
fn rows(app: &CadApp, ui: &egui::Ui) -> Vec<Row> {
    let Ok(st) = app.session.state() else { return Vec::new() };
    let key = (st.uid, st.revision);
    let id = egui::Id::unique("xref-rows");
    if let Some((k, rows)) = ui.data(|d| d.get_temp::<((u64, u64), Vec<Row>)>(id))
        && k == key
    {
        return rows;
    }
    let d = &st.doc;
    let xrefs: Vec<_> = d.blocks.values().filter(|b| b.xref_path.is_some() || (b.name.contains('|') && b.xref_source.is_some())).collect();
    let mut counts = vec![0usize; xrefs.len()];
    let mut files = std::collections::BTreeMap::<String, Row>::new();
    {
        // Xref name (ASCII-upper-cased) → its row, the first of names that differ only in case, so
        // each INSERT is one lookup instead of a scan of the xref list.
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (k, b) in xrefs.iter().enumerate() {
            index.entry(b.name.to_ascii_uppercase()).or_insert(k);
        }
        let mut count = |store: &cadcraft_engine::doc::EntityStore| {
            for e in store.iter() {
                if let cadcraft_doc::EntityKind::Image(i) = &e.kind
                    && !i.path.trim().is_empty()
                {
                    files
                        .entry(i.path.clone())
                        .or_insert_with(|| {
                            let info = d.rasters.source(&i.path);
                            let status = if d.rasters.get(&i.path).is_some() {
                                "Loaded"
                            } else if info.is_some_and(|s| s.unloaded) {
                                "Unloaded"
                            } else if info.is_some_and(|s| s.file.is_none()) {
                                "Not Found"
                            } else {
                                "Not loaded"
                            };
                            let label = i.path.rsplit(['/', '\\']).next().unwrap_or(&i.path);
                            Row {
                                name: media_key(&i.path),
                                media: Some(label.to_owned()),
                                path: i.path.clone(),
                                status: status.into(),
                                references: 0,
                                overlay: false,
                                stamp: info.and_then(|s| s.stamp),
                                detail: info.and_then(|s| s.file.as_ref()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                            }
                        })
                        .references += 1;
                }
                if let cadcraft_engine::doc::EntityKind::Insert(i) = &e.kind
                    && let Some(&k) = index.get(&i.block.to_ascii_uppercase())
                    && let Some(c) = counts.get_mut(k)
                {
                    *c += 1;
                }
            }
        };
        count(&d.model);
        d.layouts.iter().for_each(|l| count(&l.entities));
        d.blocks.values().for_each(|b| count(&b.entities));
    }
    let mut rows: Vec<Row> = xrefs
        .iter()
        .zip(counts)
        .map(|(b, references)| {
            let source = b.xref_source.as_deref();
            let nested = source.filter(|_| b.name.contains('|'));
            let status = nested.map_or(b.xref_status, |s| s.status);
            let loaded = status == XrefStatus::Loaded;
            Row {
                name: b.name.clone(),
                media: None,
                status: if loaded && references == 0 { "Unreferenced".into() } else { status.label().into() },
                overlay: nested.map_or(b.xref_overlay, |s| s.overlay),
                path: nested.map(|s| s.path.clone()).or_else(|| b.xref_path.clone()).unwrap_or_default(),
                detail: source.map(|s| s.detail.clone()).unwrap_or_default(),
                stamp: b.xref_stamp,
                references,
            }
        })
        .collect();
    rows.extend(files.into_values());
    ui.data_mut(|d| d.insert_temp(id, (key, rows.clone())));
    rows
}

/// What a click in the palette asks for, run once the palette is drawn.
enum Act {
    Start(&'static str),
    PickMedia,
    Check,
    ReloadAll(bool),
    HighlightMedia(String),
    Layers(String),
    Browse(String),
    Folder(String),
    Repair(Vec<(String, String)>),
    Highlight(BTreeSet<String>),
    Reveal(String, bool),
    Run(&'static str, Value),
}

#[derive(Clone, Default)]
struct View {
    list: bool,
    search: String,
    collapsed: BTreeSet<String>,
    selected: BTreeSet<String>,
    current: String,
    sort: usize,
    descending: bool,
    changed: BTreeSet<String>,
    checked: Option<u64>,
    height: Option<f32>,
    folder: String,
    repairs: Option<(u64, Vec<(String, String)>)>,
}

fn media_key(path: &str) -> String {
    // No drawing symbol can contain NUL. Escape the tree separator in Unix filenames.
    format!("\0{}", path.replace('%', "%25").replace('|', "%7C"))
}

impl Row {
    fn parent(&self) -> Option<&str> {
        self.name.rsplit_once('|').map(|(parent, _)| parent)
    }

    fn loaded(&self) -> bool {
        matches!(self.status.as_str(), "Loaded" | "Unreferenced")
    }

    fn kind(&self) -> &'static str {
        if self.media.is_some() {
            if self.path.to_ascii_lowercase().ends_with(".pdf") { "PDF" } else { "Image" }
        } else if self.overlay {
            "Overlay"
        } else {
            "Attach"
        }
    }

    fn field(&self, column: usize) -> &str {
        match column {
            1 => &self.status,
            2 => self.kind(),
            3 => &self.path,
            _ => self.media.as_deref().unwrap_or(&self.name),
        }
    }
}

fn visible<'a>(rows: &'a [Row], view: &View) -> Vec<&'a Row> {
    let q = view.search.trim().to_lowercase();
    let mut matches = BTreeSet::new();
    for r in rows {
        if !q.is_empty() && !(0..4).any(|i| r.field(i).to_lowercase().contains(&q)) {
            continue;
        }
        let mut name = r.name.as_str();
        matches.insert(name);
        if !view.list {
            while let Some((parent, _)) = name.rsplit_once('|') {
                if q.is_empty() && view.collapsed.contains(parent) {
                    matches.remove(r.name.as_str());
                    break;
                }
                if !q.is_empty() {
                    matches.insert(parent);
                }
                name = parent;
            }
        }
    }
    let mut result: Vec<_> = rows.iter().filter(|r| matches.contains(r.name.as_str())).collect();
    if view.list {
        result.sort_by_cached_key(|r| (r.field(view.sort).to_lowercase(), r.name.to_lowercase()));
        if view.descending {
            result.reverse();
        }
    } else {
        result.sort_by_cached_key(|r| r.field(0).split('|').map(str::to_lowercase).collect::<Vec<_>>());
    }
    result
}

fn select(view: &mut View, r: &Row, add: bool) {
    if !add || r.media.is_some() || view.current.starts_with('\0') || r.parent().is_some() || view.current.contains('|') {
        view.selected.clear();
    }
    if add && view.selected.len() > 1 && view.selected.remove(&r.name) {
        view.current = view.selected.first().cloned().unwrap_or_default();
    } else {
        view.selected.insert(r.name.clone());
        view.current = r.name.clone();
    }
}

fn table(ui: &mut egui::Ui, rows: &[Row], view: &mut View, act: &mut Option<Act>, height: f32) {
    let items = visible(rows, view);
    view.selected.retain(|name| items.iter().any(|r| &r.name == name));
    if !view.selected.contains(&view.current) {
        view.current = view.selected.first().cloned().unwrap_or_default();
        if view.selected.is_empty()
            && let Some(r) = items.first()
        {
            select(view, r, false);
        }
    }
    if items.is_empty() {
        ui.label(if rows.is_empty() { crate::tl!("No external references are attached.") } else { crate::tl!("No matching references") });
        return;
    }
    let parents: BTreeSet<_> = rows.iter().filter_map(Row::parent).collect();
    let step = ui.spacing().interact_size.y;
    let h = step + 3.0;
    let width = ui.available_width();
    let columns = if view.list && width >= 540.0 { 4 } else { 1 };
    egui::ScrollArea::new([columns > 1, false]).id_salt(("xref-columns", columns)).show(ui, |ui| {
        ui.set_min_width(width);
        let mut grid = egui_extras::TableBuilder::new(ui)
            .id_salt(("references", columns))
            .striped(true)
            .resizable(true)
            .min_scrolled_height(h)
            .max_scroll_height(height)
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        if columns == 1 {
            grid = grid.column(egui_extras::Column::remainder().clip(true));
        } else {
            for w in [200.0, 92.0, 85.0, 240.0] {
                grid = grid.column(egui_extras::Column::initial(w).at_least(56.0).clip(true));
            }
        }
        grid.header(h, |mut header| {
            for (i, title) in ["Reference Name", "Status", "Type", "Saved Path"].iter().take(columns).enumerate() {
                header.col(|ui| {
                    let label = crate::i18n::t(title);
                    if view.list {
                        let arrow = if view.sort != i {
                            ""
                        } else if view.descending {
                            " ↓"
                        } else {
                            " ↑"
                        };
                        if ui.button(format!("{label}{arrow}")).clicked() {
                            view.descending = view.sort == i && !view.descending;
                            view.sort = i;
                        }
                    } else {
                        ui.strong(label);
                    }
                });
            }
        })
        .body(|body| {
            body.rows(h, items.len(), |mut row| {
                let r = items[row.index()];
                let selected = view.selected.contains(&r.name);
                row.set_selected(selected);
                for i in 0..columns {
                    row.col(|ui| {
                        let response = if i == 0 {
                            let mut label = r.field(0);
                            if !view.list {
                                // Reserve the same disclosure slot for leaves and parents. Otherwise
                                // the missing arrow consumes the child's indentation.
                                let depth = r.name.matches('|').count() as f32;
                                let left = ui.cursor().left();
                                let indent = (depth * step).min((ui.available_width() - 98.0).max(0.0));
                                if depth > 0.0 {
                                    let corner = egui::pos2(left + indent - step * 0.5, ui.max_rect().center().y);
                                    let stroke = egui::Stroke::new(1.0, crate::theme::Tokens::get().text_dim);
                                    ui.painter().line_segment([corner - egui::vec2(0.0, step * 0.5), corner], stroke);
                                    ui.painter().line_segment([corner, corner + egui::vec2(step * 0.5, 0.0)], stroke);
                                }
                                ui.add_space(indent);
                                label = r.field(0).rsplit('|').next().unwrap_or(label);
                                if parents.contains(r.name.as_str()) {
                                    let closed = view.collapsed.contains(&r.name);
                                    if ui.small_button(if closed { "▶" } else { "▼" }).on_hover_text(crate::tl!("Expand or collapse")).clicked()
                                        && !view.collapsed.remove(&r.name)
                                    {
                                        view.collapsed.insert(r.name.clone());
                                    }
                                }
                                ui.add_space((left + indent + step + ui.spacing().item_spacing.x - ui.cursor().left()).max(0.0));
                            }
                            let size = (h - 3.0).max(18.0);
                            let (rect, icon) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
                            controls::file_icon(ui, rect, r, view.changed.contains(&r.name));
                            let button = ui.add(egui::Button::selectable(selected, label).truncate());
                            let (_, tail) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
                            button.union(icon).union(tail).on_hover_ui(|ui| {
                                ui.strong(r.field(0));
                                ui.label(&r.path);
                            })
                        } else {
                            let value = if i == 1 && view.changed.contains(&r.name) {
                                crate::tl!("Changed").to_string()
                            } else if i == 3 {
                                r.path.clone()
                            } else {
                                crate::i18n::t(r.field(i)).to_string()
                            };
                            let mut text = RichText::new(&value);
                            if i == 1 && (matches!(r.status.as_str(), "Not Found" | "Unresolved") || view.changed.contains(&r.name)) {
                                text = text.color(crate::theme::Tokens::get().warn);
                            }
                            ui.add_sized([ui.available_width(), h], egui::Label::new(text).truncate().sense(egui::Sense::click()))
                                .on_hover_text(value)
                        };
                        if response.clicked() {
                            select(view, r, ui.input(|i| i.modifiers.command));
                            *act = Some(if r.media.is_some() { Act::HighlightMedia(r.path.clone()) } else { Act::Highlight(view.selected.clone()) });
                        }
                        if response.secondary_clicked() {
                            if selected {
                                view.current = r.name.clone();
                            } else {
                                select(view, r, false);
                            }
                        }
                        response.context_menu(|ui| {
                            actions(ui, r, view, true, act);
                            ui.separator();
                            if ui.button(crate::tl!("Reload All Changed")).clicked() {
                                *act = Some(Act::ReloadAll(true));
                            }
                            if act.is_some() {
                                ui.close();
                            }
                        });
                    });
                }
            });
        });
    });
}

fn file_action(ui: &mut egui::Ui, menu: bool, icon: crate::icons::Icon, label: &str) -> bool {
    if menu {
        ui.button(crate::i18n::t(label)).clicked()
    } else {
        crate::icons::button(ui, icon, ui.spacing().interact_size.y, label, false).clicked()
    }
}

fn actions(ui: &mut egui::Ui, r: &Row, view: &View, menu: bool, act: &mut Option<Act>) {
    if r.media.is_some() {
        for (option, label) in [("reload", crate::tl!("Reload")), ("unload", crate::tl!("Unload"))] {
            if ui.add_enabled(option == "reload" || r.loaded(), egui::Button::new(label)).clicked() {
                *act = Some(Act::Run("image", json!({"option":option,"path":r.path})));
            }
        }
        if menu && !r.detail.is_empty() {
            if ui.button(crate::tl!("Copy Full Path")).clicked() {
                ui.ctx().copy_text(r.detail.clone());
                ui.close();
            }
            if ui.button(crate::tl!("Open Containing Folder")).clicked() {
                *act = Some(Act::Folder(r.detail.clone()));
            }
        }
        return;
    }
    let name = &r.name;
    let many = view.selected.len() > 1;
    let op = |option: &str| json!({"option":option, "names":view.selected,"exact":true});
    if let Some(parent) = r.parent() {
        if ui.add_enabled(r.loaded(), egui::Button::new(crate::tl!("Open"))).clicked() {
            *act = Some(Act::Run("xopen", json!({"name": name})));
        }
        ui.label(crate::tf!("Managed by {parent}", parent = parent));
        if ui.button(crate::tl!("Reload parent")).clicked() {
            *act = Some(Act::Run("-xref", json!({"option":"reload","names":name.split('|').next(),"exact":true})));
        }
    } else {
        if ui.button(crate::tl!("Reload")).clicked() {
            *act = Some(Act::Run("-xref", op("reload")));
        }
        if ui.add_enabled(many || r.status != "Unloaded", egui::Button::new(crate::tl!("Unload"))).clicked() {
            *act = Some(Act::Run("-xref", op("unload")));
        }
        if many {
            ui.label(crate::tf!("{n} selected", n = view.selected.len()));
            return;
        }
        if ui.button(crate::tl!("Detach")).clicked() {
            *act = Some(Act::Run("-xref", op("detach")));
        }
        for (insert, label) in [(false, crate::tl!("Bind")), (true, crate::tl!("Insert"))].into_iter().filter(|_| menu) {
            if ui.add_enabled(r.loaded(), egui::Button::new(label)).clicked() {
                let mut params = op("bind");
                params["insert"] = json!(insert);
                *act = Some(Act::Run("-xref", params));
            }
        }
        if ui.add_enabled_ui(r.status != "Not Found", |ui| file_action(ui, menu, crate::icons::Icon::Open, "Open")).inner {
            *act = Some(Act::Run("xopen", json!({"name": name})));
        }
        if menu {
            ui.separator();
            reference_type(ui, r, act);
            if ui.button(crate::tl!("Browse for file…")).clicked() {
                *act = Some(Act::Browse(name.clone()));
            }
        }
    }
    if file_action(ui, menu, crate::icons::Icon::Layers, "Show Layers") {
        *act = Some(Act::Layers(name.clone()));
    }
    if menu {
        if r.parent().is_none() {
            for (zoom, label) in [(false, crate::tl!("Select in Drawing")), (true, crate::tl!("Zoom To"))] {
                if ui.button(label).clicked() {
                    *act = Some(Act::Reveal(name.clone(), zoom));
                }
            }
        }
        if r.loaded() && !r.detail.is_empty() {
            if ui.button(crate::tl!("Copy Full Path")).clicked() {
                ui.ctx().copy_text(r.detail.clone());
                ui.close();
            }
            if ui.button(crate::tl!("Open Containing Folder")).clicked() {
                *act = Some(Act::Folder(r.detail.clone()));
            }
        }
    }
}

fn reference_type(ui: &mut egui::Ui, r: &Row, act: &mut Option<Act>) {
    let mut overlay = r.overlay;
    ui.radio_value(&mut overlay, false, crate::tl!("Attach"));
    ui.radio_value(&mut overlay, true, crate::tl!("Overlay"));
    if overlay != r.overlay {
        *act = Some(Act::Run("-xref", json!({"option":"type","names":r.name,"exact":true,"overlay":overlay})));
    }
}

fn detail(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([78.0, ui.spacing().interact_size.y], egui::Label::new(egui::RichText::new(label).weak()).halign(egui::Align::Min).truncate());
        ui.add(egui::Label::new(value).truncate()).on_hover_text(value);
    });
}

fn properties(ui: &mut egui::Ui, app: &CadApp, r: &Row, view: &View, act: &mut Option<Act>) {
    ui.horizontal_wrapped(|ui| {
        ui.visuals_mut().button_frame = false;
        ui.spacing_mut().item_spacing.x = 10.;
        actions(ui, r, view, false, act);
    });
    if r.media.is_some() {
        detail(ui, crate::tl!("Type"), if r.kind() == "PDF" { crate::tl!("Linked PDF · Page 1") } else { crate::tl!("Raster image") });
        detail(ui, crate::tl!("References"), &r.references.to_string());
        detail(ui, crate::tl!("Saved Path"), &r.path);
        if !r.detail.is_empty() {
            detail(ui, crate::tl!("Found at"), &r.detail);
        }
        if let Some(pixels) = app.session.doc().ok().and_then(|d| d.rasters.get(&r.path)) {
            ui.weak(format!("{} × {} px", pixels.width(), pixels.height()));
        }
        return;
    }
    if view.selected.len() > 1 {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.weak(crate::tl!("Type"));
        ui.add_space(38.0);
        if r.parent().is_none() {
            reference_type(ui, r, act);
        } else {
            ui.label(crate::i18n::t(r.kind()));
        }
    });
    detail(ui, crate::tl!("References"), &r.references.to_string());
    if r.parent().is_none() {
        let id = ui.scope_id().with((&r.name, &r.path));
        let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| r.path.clone());
        let label = ui.weak(crate::tl!("Saved Path"));
        ui.horizontal(|ui| {
            let edit = ui
                .add(egui::TextEdit::singleline(&mut text).id(id.with("text")).desired_width((ui.available_width() - 56.0).max(45.0)))
                .labelled_by(label.id);
            let valid = !text.trim().is_empty() && text.trim() != r.path;
            let apply = ui.add_enabled(valid, egui::Button::new(crate::tl!("Apply"))).clicked();
            if apply || (valid && edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                *act = Some(Act::Run("-xref", path_params(&r.name, text.trim())));
                text.clone_from(&r.path);
            }
        });
        ui.data_mut(|d| d.insert_temp(id, text));
        ui.horizontal_wrapped(|ui| {
            if app.services.pick_open.is_some() && ui.button(crate::tl!("Browse…")).clicked() {
                *act = Some(Act::Browse(r.name.clone()));
            }
            if r.loaded() && Path::new(&r.detail).is_absolute() {
                let relative = relative_to_host(app, &r.detail);
                if relative != r.detail && relative != r.path && ui.button(crate::tl!("Make Relative")).clicked() {
                    *act = Some(Act::Run("-xref", path_params(&r.name, &relative)));
                }
                if r.path != r.detail && ui.button(crate::tl!("Make Absolute")).clicked() {
                    *act = Some(Act::Run("-xref", path_params(&r.name, &r.detail)));
                }
            }
        });
    } else {
        detail(ui, crate::tl!("Saved Path"), &r.path);
        if r.overlay {
            ui.label(crate::tl!("Nested overlays are not loaded."));
        }
    }
    if !r.detail.is_empty() {
        if r.loaded() {
            detail(ui, crate::tl!("Found at"), &r.detail);
        } else {
            ui.colored_label(crate::theme::Tokens::get().warn, &r.detail);
        }
    }
    if let Some((_, time)) = r.stamp {
        let date: chrono::DateTime<chrono::Utc> = time.into();
        ui.weak(crate::tf!("Modified: {date} UTC", date = date.format("%Y-%m-%d %H:%M")));
    }
}

fn path_params(name: &str, path: &str) -> Value {
    json!({"option":"path","names":name,"exact":true,"path":path})
}

fn changed(app: &mut CadApp) -> Result<BTreeSet<String>, String> {
    let refs = app.run("xref", json!({"checkChanges":true}))?;
    let mut changes: BTreeSet<_> = refs["changed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let images = app.run("image", json!({"checkChanges":true}))?;
    for image in images["images"].as_array().into_iter().flatten() {
        if image["changed"] == true
            && let Some(path) = image["path"].as_str()
        {
            changes.insert(media_key(path));
        }
    }
    Ok(changes)
}

fn reload_all(app: &mut CadApp, only_changed: bool, rows: &[Row]) -> Result<(), String> {
    let targets = if only_changed { changed(app)? } else { rows.iter().map(|r| r.name.clone()).collect() };
    let roots: BTreeSet<_> =
        rows.iter().filter(|r| r.media.is_none() && targets.contains(&r.name)).filter_map(|r| r.name.split('|').next()).collect();
    if targets.is_empty() {
        app.set_status(crate::tl!("No changes detected"));
        return Ok(());
    }
    if !roots.is_empty() {
        app.run("-xref", json!({"option":"reload","names":roots,"exact":true}))?;
    }
    let mut errors = Vec::new();
    for row in rows.iter().filter(|r| r.media.is_some() && targets.contains(&r.name)) {
        if let Err(error) = app.run("image", json!({"option":"reload","path":row.path})) {
            errors.push(error);
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join(", ")) }
}

fn execute(app: &mut CadApp, ctx: &egui::Context, act: Act, rows: &[Row]) -> Result<(), String> {
    match act {
        Act::Start(id) => app.start(id),
        Act::Check => {}
        Act::ReloadAll(only_changed) => reload_all(app, only_changed, rows)?,
        Act::PickMedia => {
            let ctx = ctx.clone();
            if app.services.pick_open.is_none() {
                return Err(crate::tl!("File picker unavailable").into());
            }
            if let Some(result) = app.pick_then(Pick::Open, move |app, picked| {
                controls::begin_placement(app, &ctx, relative_to_host(app, &picked))?;
                Ok(Value::Null)
            }) {
                result?;
            }
        }
        Act::HighlightMedia(path) => {
            if !app.session.prompting() {
                app.canvas.xref_highlight = None;
                let st = app.session.state().map_err(|e| e.to_string())?;
                let handles = st
                    .doc
                    .space(&app.session.space())
                    .into_iter()
                    .flat_map(|s| s.iter())
                    .filter(|e| {
                        matches!(&e.kind,cadcraft_doc::EntityKind::Image(i) if i.path==path) && st.doc.is_visible(e) && !st.hidden_in_viewport(e)
                    })
                    .map(|e| e.handle)
                    .collect();
                app.session.set_selection(handles);
                ctx.request_repaint();
            }
        }
        Act::Run(id, params) => {
            app.run(id, params)?;
        }
        Act::Layers(name) => crate::layers::show_xref(app, ctx, name),
        Act::Repair(matches) => {
            let mut failures = Vec::new();
            for (name, path) in matches {
                match app.run("-xref", path_params(&name, &path)) {
                    Err(error) => failures.push(error),
                    Ok(_) => {
                        if !app.session.doc().ok().and_then(|d| d.block(&name)).is_some_and(|b| b.xref_status == XrefStatus::Loaded) {
                            failures.push(crate::tf!("Could not load {name}", name = name).to_string());
                        }
                    }
                }
            }
            if !failures.is_empty() {
                return Err(failures.join(", "));
            }
        }
        Act::Folder(file) => {
            let folder = Path::new(&file).parent().and_then(Path::to_str).ok_or_else(|| crate::tl!("Folder unavailable").to_string())?;
            let open = app.services.open_folder.as_ref().ok_or_else(|| crate::tl!("Folder unavailable").to_string())?;
            open(folder).map_err(|e| e.to_string())?;
        }
        Act::Browse(name) => {
            if app.services.pick_open.is_none() {
                return Err(crate::tl!("File picker unavailable").into());
            }
            if let Some(result) = app.pick_then(Pick::Open, move |app, picked| app.run("-xref", path_params(&name, &relative_to_host(app, &picked))))
            {
                result?;
            }
        }
        Act::Highlight(names) => {
            if app.session.prompting() {
                return Ok(());
            }
            app.canvas.xref_highlight = None;
            let st = app.session.state().map_err(|e| e.to_string())?;
            if let Some(name) = names.first().filter(|n| n.contains('|')) {
                app.canvas.xref_highlight = Some(crate::canvas::XrefHighlight::new(st, name));
                app.session.set_selection(Vec::new());
            } else {
                let names: BTreeSet<_> = names.iter().map(|s| s.to_ascii_uppercase()).collect();
                let handles = st
                    .doc
                    .space(&app.session.space())
                    .into_iter()
                    .flat_map(|s| s.iter())
                    .filter(|e| {
                        matches!(&e.kind, cadcraft_doc::EntityKind::Insert(i) if names.contains(&i.block.to_ascii_uppercase()))
                            && st.doc.is_visible(e)
                            && !st.hidden_in_viewport(e)
                    })
                    .map(|e| e.handle)
                    .collect();
                app.session.set_selection(handles);
            }
            ctx.request_repaint();
        }
        Act::Reveal(name, zoom) => {
            let doc = app.session.doc().map_err(|e| e.to_string())?;
            let handles: Vec<_> = doc
                .space(&app.session.space())
                .into_iter()
                .flat_map(|s| s.iter())
                .filter(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(&name)) && doc.is_visible(e))
                .map(|e| e.handle.hex())
                .collect();
            if handles.is_empty() {
                return Err(crate::tl!("No visible inserts in the current space").into());
            }
            app.run("select", json!({"handles":handles}))?;
            if zoom {
                app.run("zoom", json!({"mode":"object"}))?;
            }
        }
    }
    Ok(())
}

// Restrict matches to plain drawing filenames in the chosen directory. In particular,
// never interpret a saved path from a drawing as a directory or a drive prefix.
fn repair_matches(rows: &[Row], folder: &Path) -> Vec<(String, String)> {
    if !folder.is_absolute() {
        return Vec::new();
    }
    rows.iter()
        .filter(|r| r.media.is_none() && r.parent().is_none() && r.status == "Not Found")
        .filter_map(|r| {
            let file = r.path.rsplit(['/', '\\']).next()?;
            if file.contains(':') || !matches!(Path::new(file).extension()?.to_str()?.to_ascii_lowercase().as_str(), "dwg" | "dxf") {
                return None;
            }
            let path = folder.join(file);
            if cadcraft_engine::file_access::check_read(&path).is_err() || !path.is_file() {
                return None;
            }
            Some((r.name.clone(), path.to_str()?.to_owned()))
        })
        .collect()
}

fn repair_ui(ui: &mut egui::Ui, rows: &[Row], view: &mut View, revision: u64, act: &mut Option<Act>) {
    ui.collapsing(crate::tl!("Repair missing paths"), |ui| {
        if ui.add(egui::TextEdit::singleline(&mut view.folder).hint_text(crate::tl!("Full folder path"))).changed() {
            view.repairs = None;
        }
        if ui.button(crate::tl!("Find matching drawings")).clicked() {
            view.repairs = Some((revision, repair_matches(rows, Path::new(view.folder.trim()))));
        }
        if let Some((rev, matches)) = &view.repairs
            && *rev == revision
        {
            if matches.is_empty() {
                ui.label(crate::tl!("No matching drawings found"));
            } else {
                egui::ScrollArea::vertical().id_salt("matches").max_height(80.0).show(ui, |ui| {
                    for (name, path) in matches {
                        ui.label(format!("{name} → {path}"));
                    }
                });
                if ui.button(crate::tf!("Apply paths ({n})", n = matches.len())).clicked() {
                    *act = Some(Act::Repair(matches.clone()));
                }
            }
        }
    });
}

/// Keep tools and properties independent of both scroll axes of the reference list.
pub fn section(app: &mut CadApp, ui: &mut egui::Ui) {
    let Ok(dst) = app.session.state() else { return };
    let revision = dst.revision;
    let id = egui::Id::unique("xref-view").with(dst.uid);
    let mut view: View = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let rows = rows(app, ui);
    let mut act = None;
    if view.checked != Some(dst.revision) {
        view.changed.clear();
        view.checked = None;
    }
    controls::toolbar(ui, &mut view, &rows, &mut act);
    if matches!(act, Some(Act::Check)) {
        act = None;
        match changed(app) {
            Ok(files) => {
                view.changed = files;
                view.checked = Some(revision);
            }
            Err(e) => app.set_status(e),
        }
    }
    controls::placement(app, ui.ctx(), &mut act);
    if view.checked.is_some() {
        if view.changed.is_empty() {
            ui.weak(crate::tl!("No changes detected"));
        } else if ui.button(crate::tf!("Reload Changed ({n})", n = view.changed.len())).clicked() {
            act = Some(Act::ReloadAll(true));
        }
    }
    if rows.iter().any(|r| r.media.is_none() && r.parent().is_none() && r.status == "Not Found") {
        repair_ui(ui, &rows, &mut view, revision, &mut act);
    }
    ui.separator();
    let avail = ui.available_height();
    // Leave room for two rows even in the default short dock. The inspector scrolls independently.
    let row_height = ui.spacing().interact_size.y + 3.0;
    let initial = if rows.len() == 1 { row_height } else { (avail * 0.45).max(2.0 * row_height + ui.spacing().item_spacing.y) };
    let height = view.height.unwrap_or(initial).clamp(row_height, (avail - 70.0).max(row_height));
    table(ui, &rows, &mut view, &mut act, height);
    if let Some(r) = rows.iter().find(|r| r.name == view.current) {
        let split = ui
            .horizontal(|ui| {
                ui.strong(crate::tl!("Details"));
                ui.add(egui::Separator::default().vertical());
                if view.selected.len() == 1 {
                    ui.weak(crate::tl!("Status"));
                    ui.label(crate::i18n::t(if view.changed.contains(&r.name) { "Changed" } else { &r.status }));
                }
                ui.add(egui::Separator::default().horizontal());
            })
            .response
            .interact(egui::Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if split.dragged() {
            view.height = Some(height + split.drag_delta().y);
        }
        egui::ScrollArea::vertical().min_scrolled_height(24.0).id_salt(id.with("details")).show(ui, |ui| {
            ui.push_id(id, |ui| properties(ui, app, r, &view, &mut act));
        });
    }
    ui.data_mut(|d| d.insert_temp(id, view));
    if let Some(action) = act
        && let Err(e) = execute(app, ui.ctx(), action, &rows)
    {
        app.set_status(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> Row {
        Row {
            name: name.into(),
            media: None,
            status: "Not Found".into(),
            overlay: false,
            path: format!("{name}.dwg"),
            references: 0,
            detail: String::new(),
            stamp: None,
        }
    }

    #[test]
    fn search_reveals_the_whole_branch_without_changing_expansion() {
        let rows = [row("A"), row("A|Site"), row("A|Site|Survey"), row("A|Site|Other"), row("A0")];
        let mut view = View::default();
        view.collapsed.insert("A".into());
        let names = |v: &View| visible(&rows, v).into_iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&view), ["A", "A0"]);
        view.search = "survey".into();
        assert_eq!(names(&view), ["A", "A|Site", "A|Site|Survey"]);
        view.list = true;
        assert_eq!(names(&view), ["A|Site|Survey"]);
        view.list = false;
        view.search.clear();
        assert_eq!(names(&view), ["A", "A0"]);
    }

    #[test]
    fn nested_selection_cannot_join_a_batch_of_direct_references() {
        let mut view = View::default();
        select(&mut view, &row("One"), false);
        select(&mut view, &row("Two"), true);
        assert_eq!(view.selected.len(), 2);
        select(&mut view, &row("One|Survey"), true);
        assert_eq!(view.selected, BTreeSet::from(["One|Survey".into()]));
        select(&mut view, &row("Two"), true);
        assert_eq!(view.selected, BTreeSet::from(["Two".into()]));
    }
}
