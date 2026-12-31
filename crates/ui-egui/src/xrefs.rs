//! The External References palette: the drawing's xrefs with their status, type and path, and
//! Attach, Reload, Unload, Detach, Bind, Path and Open. A thin view over the engine's XREF
//! commands (`xref`, `-xref`, `xattach`, `xopen`): it reads the drawing and acts through
//! [`CadApp::run`] / [`CadApp::start`].

use craft::ui::buttons::Button;
use craft::ui::choice::{Radio, RadioGroup};
use craft::ui::contract::{Bind, Props, Show, ShowContainer, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row as RadioRow;
use craft::ui::text::TextField;

use serde_json::{Value, json};

use crate::docking::Panel;
use crate::{CadApp, Pick};

/// XREF typed or chosen from a menu opens this palette; XATTACH and IMAGEATTACH there ask for the
/// file first (with the host's file picker, where there is one). JSON calls (with parameters) run
/// the engine's commands as they are.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() {
        return None;
    }
    match cadcraft_engine::cmd::resolve_alias(id).as_str() {
        "xref" => Some(open_palette(app)),
        "xattach" => {
            app.services.pick_open.as_ref()?;
            let (was_prompting, started) = (app.session.prompting(), app.session.commands_started);
            app.pick_then(Pick::Open, move |app, picked| {
                let path = relative_to_host(app, &picked);
                kept_by_a_prompt(&path).map_err(|why| app.refuse_pick(why))?;
                // A command that replaced the one running when the dialog opened is left alone too.
                app.start_after_pick("xattach", was_prompting && app.session.commands_started == started)?;
                // Submit the picked filename as literal text, not through the command line: a
                // path is attacker-controlled (the file picker returns whatever the user
                // selected), and `cmdline` interprets command syntax, so a name like `'closeall`
                // would run an engine command instead of naming the file (CWE-74).
                let before = app.session.log_mark();
                app.session.xattach_free_name = true;
                let given = app.session.input(cadcraft_engine::Input::Text(path));
                app.session.xattach_free_name = false;
                given.map_err(|e| e.to_string())?;
                // A file it can't attach leaves XATTACH asking for a file name to type. The file was
                // picked in a dialog: end there and say why.
                if !app.session.current_prompt().is_some_and(|p| p.accept.point) {
                    let why = app.session.log_since(before).last().cloned();
                    app.session.cancel();
                    return Err(crate::blocks_palette::said(app, why.as_deref().unwrap_or(crate::tl!("The drawing could not be inserted."))));
                }
                let Some(name) = app.session.attached_xref.clone() else { return Ok(Value::Null) };
                crate::placed::watch(app, &name);
                if let Some(base) = crate::blocks_palette::place_by_corner(app, &name) {
                    app.set_status(crate::blocks_palette::far_message(&name, base));
                }
                Ok(Value::Null)
            })
        }
        // IMAGEATTACH asks for the image with the host's file picker and then for its place at
        // the command line; cancelling the picker attaches nothing. Without a picker the command
        // asks for the file name. With no file system to read an image from (the web) it says
        // so instead of asking for a name it could not read.
        "imageattach" => {
            if app.services.no_file_system {
                // Short lines: the command history shows each on one row, however narrow.
                for line in [
                    crate::tl!("IMAGEATTACH: no file system here to read an image from."),
                    crate::tl!("Attach the image in the desktop app,"),
                    crate::tl!("or with IMAGEATTACH's JSON form and the file's `data`."),
                ] {
                    app.session.echo(line.to_string());
                }
                app.set_status(crate::tl!("IMAGEATTACH: no file system here; see the command history"));
                return Some(Ok(Value::Null));
            }
            // As XATTACH: the picker may answer in a later frame (a macOS sheet), and then starts
            // the command.
            app.services.pick_image.as_ref()?;
            let was_prompting = app.session.prompting();
            app.pick_then(Pick::Image, move |app, picked| {
                attach_image(app, &picked, was_prompting)?;
                Ok(Value::Null)
            })
        }
        _ => None,
    }
}

/// Whether `path` names an image file IMAGEATTACH reads.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_image_file(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| cadcraft_engine::cmd::is_image_ext(&e.to_string_lossy().to_ascii_lowercase()))
}

/// Feed a picked or dropped name through the same checks and placement prompts.
pub(crate) fn attach_image(app: &mut CadApp, picked: &str, was_prompting: bool) -> Result<(), String> {
    let path = relative_to_host(app, picked);
    kept_by_a_prompt(&path).map_err(|why| app.refuse_pick(why))?;
    app.start_after_pick("imageattach", was_prompting)?;
    // The picked name as literal text, as for XATTACH above (CWE-74).
    app.session.input(cadcraft_engine::Input::Text(path)).map_err(|e| e.to_string())?;
    Ok(())
}

/// Show the palette. The first time it docks below Properties in the right dock; after that it
/// comes back where it was.
fn open_palette(app: &mut CadApp) -> Result<Value, String> {
    crate::docking::command(app, false, &json!({ "operation": "open", "panel": Panel::ExternalRefs.id() }))
}

/// Close the palette: Window ▸ Reference Manager while it is open, as Window ▸ QuickCalc closes
/// QuickCalc (#2273).
pub(crate) fn close_palette(app: &mut CadApp) -> Result<Value, String> {
    crate::docking::command(app, false, &json!({ "operation": "close", "panel": Panel::ExternalRefs.id() }))
}

/// A picked file inside the host drawing's folder is attached by its relative path, so the
/// project folder can move. A name that starts with a space keeps its full path: alone it would be
/// read without the space, as another file.
fn relative_to_host(app: &CadApp, picked: &str) -> String {
    let host = app.session.state().ok().and_then(|st| st.path.clone());
    let dir = host.as_deref().and_then(|h| std::path::Path::new(h).parent());
    match dir.and_then(|d| std::path::Path::new(picked).strip_prefix(d).ok()) {
        Some(rel) if !rel.as_os_str().is_empty() && !rel.to_string_lossy().starts_with(char::is_whitespace) => rel.to_string_lossy().into_owned(),
        _ => picked.to_string(),
    }
}

/// Refuse a picked file whose name a file prompt and a drawing can't keep: spaces and quotation marks
/// at the ends are dropped and a backslash separates folders, so another file could be attached.
fn kept_by_a_prompt(path: &str) -> Result<(), String> {
    let ends = |c: char| c.is_whitespace() || c == '"';
    if path.starts_with(ends) || path.ends_with(ends) || (!cfg!(windows) && path.contains('\\')) {
        return Err(crate::tf!(
            "{path}: a drawing can't store this file name. Take the backslash, or the space or quotation mark at its end, out of the name first.",
            path = path
        ));
    }
    Ok(())
}

/// One xref as the palette lists it.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    name: String,
    status: String,
    overlay: bool,
    path: String,
    references: usize,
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
    let xrefs: Vec<_> = d.blocks.values().filter(|b| b.xref_path.is_some() && !b.name.contains('|')).collect();
    let mut counts = vec![0usize; xrefs.len()];
    if !xrefs.is_empty() {
        // Xref name (ASCII-upper-cased) → its row, the first of names that differ only in case, so
        // each INSERT is one lookup instead of a scan of the xref list.
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (k, b) in xrefs.iter().enumerate() {
            index.entry(b.name.to_ascii_uppercase()).or_insert(k);
        }
        let mut count = |store: &cadcraft_engine::doc::EntityStore| {
            for e in store.iter() {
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
        d.blocks.values().filter(|b| !b.name.contains('|')).for_each(|b| count(&b.entities));
    }
    let rows: Vec<Row> = xrefs
        .iter()
        .zip(counts)
        .map(|(b, references)| {
            let loaded = b.xref_status == cadcraft_engine::doc::XrefStatus::Loaded;
            Row {
                name: b.name.clone(),
                status: if loaded && references == 0 { "Unreferenced".into() } else { b.xref_status.label().into() },
                overlay: b.xref_overlay,
                path: b.xref_path.clone().unwrap_or_default(),
                references,
            }
        })
        .collect();
    ui.data_mut(|d| d.insert_temp(id, (key, rows.clone())));
    rows
}

/// What a click in the palette asks for, run once the palette is drawn.
enum Act {
    Start(&'static str),
    Run(&'static str, Value),
}

/// The palette body.
pub fn section(app: &mut CadApp, ui: &mut egui::Ui) {
    let rows = rows(app, ui);
    // The choice and the path being typed belong to this drawing, not to a reference of the same name in another.
    let drawing = crate::palettes::drawing_id(app);
    let sel_id = egui::Id::unique(("xref-selected", drawing));
    let path_id = egui::Id::unique(("xref-path-edit", drawing));
    let mut selected: Option<String> = ui.data(|d| d.get_temp(sel_id));
    if !selected.as_ref().is_some_and(|s| rows.iter().any(|r| &r.name == s)) {
        selected = rows.first().map(|r| r.name.clone());
    }
    let mut act = None;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        if Button::new(crate::tl!("Attach DWG...")).show(ui).clicked() {
            act = Some(Act::Start("xattach"));
        }
        if Button::new(crate::tl!("Reload All")).enabled(!rows.is_empty()).show(ui).clicked() {
            act = Some(Act::Run("-xref", json!({ "option": "reload", "names": "*" })));
        }
    });
    ui.add_space(6.0);
    if rows.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            Text::new(crate::tl!("No external references are attached.")).shade(Shade::Muted).show(ui);
        });
    } else {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            egui::Grid::new("xref-grid").num_columns(4).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                for h in [crate::tl!("Reference Name"), crate::tl!("Status"), crate::tl!("Type"), crate::tl!("Saved Path")] {
                    Text::new(h.to_string()).shade(Shade::Muted).show(ui);
                }
                ui.end_row();
                for r in &rows {
                    let on = selected.as_deref() == Some(r.name.as_str());
                    if crate::dialogs::choice(ui, &r.name, on, false).clicks > 0 {
                        selected = Some(r.name.clone());
                        ui.data_mut(|d| d.remove::<PathDraft>(path_id));
                    }
                    let bad = matches!(r.status.as_str(), "Not Found" | "Unresolved");
                    let status = Text::new(crate::i18n::t(&r.status).to_owned());
                    if bad { status.tone(craft::theme::variant::Tone::Warn) } else { status }.show(ui);
                    Text::new(crate::i18n::t(if r.overlay { "Overlay" } else { "Attach" }).to_string()).show(ui);
                    Text::new(r.path.to_string()).tooltip(crate::tf!("References: {n}", n = r.references)).show(ui);
                    ui.end_row();
                }
            });
        });
    }
    ui.data_mut(|d| match &selected {
        Some(s) => {
            d.insert_temp(sel_id, s.clone());
        }
        None => {
            d.remove::<String>(sel_id);
            // The same file attached again under the same name starts from its saved path.
            d.remove::<PathDraft>(path_id);
        }
    });
    if let Some(r) = selected.as_ref().and_then(|s| rows.iter().find(|r| &r.name == s)) {
        ui.add_space(8.0);
        crate::dialogs::rule(ui);
        details(ui, r, path_id, &mut act);
    }
    match act {
        Some(Act::Start(id)) => app.start(id),
        Some(Act::Run(id, p)) => {
            if let Err(e) = app.run(id, p) {
                app.set_status(e);
            }
        }
        None => {}
    }
}

/// A path typed in the palette and not applied yet: for the reference `of`, while its saved path is still `saved`.
#[derive(Clone)]
struct PathDraft {
    of: String,
    saved: String,
    text: String,
}

/// The selected xref: its actions, type and path.
fn details(ui: &mut egui::Ui, r: &Row, path_id: egui::Id, act: &mut Option<Act>) {
    let name = r.name.clone();
    let loaded = r.status == "Loaded" || r.status == "Unreferenced";
    let op = |option: &str| json!({ "option": option, "names": name, "exact": true });
    ui.horizontal_wrapped(|ui| {
        ui.add_space(8.0);
        if Button::new(crate::tl!("Reload")).show(ui).clicked() {
            *act = Some(Act::Run("-xref", op("reload")));
        }
        if Button::new(crate::tl!("Unload")).enabled(r.status != "Unloaded").show(ui).clicked() {
            *act = Some(Act::Run("-xref", op("unload")));
        }
        if Button::new(crate::tl!("Detach")).show(ui).clicked() {
            *act = Some(Act::Run("-xref", op("detach")));
        }
        if Button::new(crate::tl!("Bind"))
            .enabled(loaded)
            .tooltip(crate::tl!("Make it a block of this drawing; its layers become NAME$0$LAYER"))
            .show(ui)
            .clicked()
        {
            *act = Some(Act::Run("-xref", op("bind")));
        }
        if Button::new(crate::tl!("Insert"))
            .enabled(loaded)
            .tooltip(crate::tl!("Make it a block of this drawing, keeping its layer names"))
            .show(ui)
            .clicked()
        {
            *act = Some(Act::Run("-xref", json!({ "option": "bind", "names": name, "exact": true, "insert": true })));
        }
        if Button::new(crate::tl!("Open")).enabled(r.status != "Not Found").show(ui).clicked() {
            *act = Some(Act::Run("xopen", json!({ "name": name })));
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        Text::new(crate::tl!("Type")).show(ui);
        let mut overlay = r.overlay;
        RadioGroup::new(crate::tl!("Type"), Bind::bound(&mut overlay)).show(ui, |ui, _| {
            RadioRow::new().show(ui, |ui, _| {
                Radio::new(false).label(crate::tl!("Attach")).show(ui);
                Radio::new(true).label(crate::tl!("Overlay")).show(ui);
            });
        });
        if overlay != r.overlay {
            *act = Some(Act::Run("-xref", json!({ "option": "type", "names": name, "exact": true, "overlay": overlay })));
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let label = Text::new(crate::tl!("Saved Path")).show(ui);
        // After Detach or Undo another reference is selected without a click, or one of the same name has another path.
        let draft = ui.data(|d| d.get_temp::<PathDraft>(path_id)).filter(|draft| draft.of == r.name && draft.saved == r.path);
        let mut text = draft.map_or_else(|| r.path.clone(), |draft| draft.text);
        let w = (ui.available_width() - 70.0).max(60.0);
        let edit = ui
            .allocate_ui(egui::vec2(w, 0.0), |ui| {
                TextField::new(crate::tl!("Saved Path"), Bind::bound(&mut text))
                    .limit(None)
                    .sizing(Sizing::FillWidth)
                    .id(path_id.with(&r.name))
                    .submits()
                    .show(ui)
            })
            .inner;
        edit.response.labelled_by(label.id);
        let apply = Button::new(crate::tl!("Apply")).enabled(!text.trim().is_empty() && text != r.path).show(ui).clicked()
            || (edit.submitted && text != r.path);
        if apply {
            *act = Some(Act::Run("-xref", json!({ "option": "path", "names": name, "exact": true, "path": text.trim() })));
            ui.data_mut(|d| d.remove::<PathDraft>(path_id));
        } else if text != r.path {
            ui.data_mut(|d| d.insert_temp(path_id, PathDraft { of: r.name.clone(), saved: r.path.clone(), text }));
        } else {
            ui.data_mut(|d| d.remove::<PathDraft>(path_id));
        }
    });
}
