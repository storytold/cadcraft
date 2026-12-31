//! The templates on the start page (#1182): the default one, which New starts from, has a button of
//! its own, and the others are in a menu under it, where the default is changed too. Starting a
//! drawing from another template leaves the default as it is. The user's own templates are the files
//! in the templates folder (TEMPLATEPATH), named under the list. The page also has the switch for
//! starting on it.

use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Layout, TextFormat, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

const ROW: f32 = 42.0;

enum Chosen {
    Start(String),
    Default { template: String, name: String },
    File,
}

/// The list as last read, and what it was read for.
#[derive(Clone)]
struct Listed {
    settings: (String, String, bool),
    focused: bool,
    pass: u64,
    list: Value,
}

/// The templates there are. The folder is read when the page appears, when the window gets the
/// focus back (a file may have been added meanwhile) and when a setting changes, not every frame.
fn listed(app: &CadApp, ui: &egui::Ui) -> Value {
    let s = &app.session.settings;
    let settings = (s.qnewtemplate.clone(), s.templatepath.clone(), s.measureinit);
    let (focused, pass) = (ui.input(|i| i.focused), ui.ctx().cumulative_pass_nr());
    let id = egui::Id::unique("cc_start_templates");
    let last = ui.data(|d| d.get_temp::<Listed>(id));
    let kept = last.filter(|l| l.settings == settings && (l.focused || !focused) && pass.saturating_sub(l.pass) <= 2);
    let list = kept.map_or_else(|| cadcraft_engine::cmd::file::templates(s), |l| l.list);
    ui.data_mut(|d| d.insert_temp(id, Listed { settings, focused, pass, list: list.clone() }));
    list
}

/// Whether the app starts on this page or in a drawing from the default template.
pub(crate) fn open_to_start(app: &mut CadApp, ui: &mut egui::Ui) {
    let mut on = app.options.open_to_start;
    let check = ui.checkbox(&mut on, crate::tl!("Always open to Start"));
    let changed = check.on_hover_text(crate::tl!("Off, CADCraft opens in a new drawing from the default template")).changed();
    if changed && let Err(e) = app.run("options", json!({ "openToStart": on })) {
        app.set_status(e);
    }
}

/// What NEW calls the template of `row`: a built-in one goes by its name, a file by its path.
fn template_of(row: &Value) -> &str {
    row["path"].as_str().or_else(|| row["name"].as_str()).unwrap_or_default()
}

/// The button that starts a drawing from the template of `row`: its name, and under it what it has
/// or where it is.
fn template_button(ui: &mut egui::Ui, row: &Value, width: f32) -> bool {
    let t = Tokens::get();
    let text = |key: &str| row[key].as_str().map(crate::i18n::t);
    let about = row["path"].as_str().or_else(|| text("about")).unwrap_or_default();
    let mut job = LayoutJob::default();
    job.append(&format!("{}\n", text("name").unwrap_or_default()), 0.0, TextFormat::simple(crate::theme::body(), t.text));
    job.append(about, 0.0, TextFormat::simple(crate::theme::small(), t.text_dim));
    // Two rows: a long path ends in an ellipsis on the second.
    job.wrap =
        TextWrapping { max_width: width - 2.0 * ui.spacing().button_padding.x, max_rows: 2, break_anywhere: true, overflow_character: Some('…') };
    let text = ui.fonts_mut(|f| f.layout_job(job));
    let button = egui::Button::new(text).min_size(vec2(width, ROW));
    let start = ui.allocate_ui_with_layout(vec2(width, ROW), Layout::top_down_justified(Align::Min), |ui| ui.add(button)).inner;
    start.on_hover_text(crate::tl!("Start a drawing from this template")).clicked()
}

/// The heading, the default template, the menu of the others and the button for a file elsewhere.
pub(crate) fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let list = listed(app, ui);
    let mut chosen = None;
    ui.label(egui::RichText::new(crate::tl!("Templates")).size(22.0).color(t.text));
    ui.add_space(8.0);
    let (default, others): (Vec<&Value>, Vec<&Value>) = list["templates"].as_array().into_iter().flatten().partition(|r| r["default"] == json!(true));
    let width = (ui.available_width() - 130.0).clamp(120.0, 420.0);
    for row in default {
        ui.horizontal(|ui| {
            if template_button(ui, row, width) {
                chosen = Some(Chosen::Start(template_of(row).to_string()));
            }
            ui.label(crate::tl!("Default"));
        });
    }
    // As wide as the default's button, with the arrow at its right end.
    let button = egui::Button::new(crate::tl!("Other Templates")).right_text("").min_size(vec2(width, ROW * 0.7));
    let (menu, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
        // A full folder scrolls.
        egui::ScrollArea::vertical().max_height(8.0 * ROW).show(ui, |ui| {
            for row in &others {
                ui.horizontal(|ui| {
                    if template_button(ui, row, width) {
                        chosen = Some(Chosen::Start(template_of(row).to_string()));
                    }
                    let name = crate::i18n::t(row["name"].as_str().unwrap_or_default());
                    let make = ui.button(crate::tl!("Make Default"));
                    let of = format!("{}: {name}", crate::tl!("Make Default"));
                    make.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &of));
                    if make.on_hover_text(crate::tl!("New starts from this template")).clicked() {
                        chosen = Some(Chosen::Default { template: template_of(row).to_string(), name: name.to_string() });
                    }
                });
            }
        });
        // A choice made by keyboard closes the menu too.
        if chosen.is_some() {
            ui.close();
        }
    });
    let arrow = egui::Rect::from_center_size(menu.rect.right_center() - vec2(14.0, 0.0), vec2(16.0, 16.0));
    crate::icons::paint(ui.painter(), arrow, crate::icons::Icon::ChevronDown, false);
    if app.services.pick_open.is_some() && ui.button(crate::tl!("Browse for Template...")).clicked() {
        chosen = Some(Chosen::File);
    }
    if let Some(folder) = list["folder"].as_str() {
        ui.label(egui::RichText::new(format!("{}: {folder}", crate::tl!("Templates folder"))).font(crate::theme::small()).color(t.text_dim));
    }
    if let Some(warning) = list["warning"].as_str() {
        ui.label(egui::RichText::new(warning).font(crate::theme::small()).color(t.warn));
    }
    let done = match chosen {
        None => return,
        Some(Chosen::File) => {
            app.start("ui.newtemplate");
            return;
        }
        Some(Chosen::Start(template)) => app.run("new", json!({ "template": template })).map(|_| app.ui.start_tab = false),
        Some(Chosen::Default { template, name }) => {
            app.run("template.default", json!({ "template": template })).map(|_| app.set_status(crate::tf!("Default template: {name}", name = name)))
        }
    };
    if let Err(e) = done {
        app.set_status(e);
    }
}
