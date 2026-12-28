//! The Options dialog. It reads the engine's settings and the interface state, and changes them
//! only through the OPTIONS JSON form (`app.run("options", …)`), so the dialog, scripts and the
//! control channel share one path. Changes apply at once.
//!
//! The open tab is part of the dialog name (`"options:selection"`), so `ui.set` can show any tab.

use egui::{Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, vec2};
use serde_json::{Map, Value, json};

use crate::CadApp;
use crate::animation::AnimationPref;
use crate::theme::{ThemePref, Tokens};

/// The tabs: (id in the dialog name, label).
pub(super) const TABS: [(&str, &str); 10] = [
    ("locations", "Files"),
    ("display", "Display"),
    ("files", "Open and Save"),
    ("drafting", "Drafting"),
    ("dimensions", "Dimensions"),
    ("selection", "Selection"),
    ("preferences", "User Preferences"),
    ("profiles", "Profiles"),
    ("advanced", "All settings"),
    ("agents", "AI Agents"),
];

const WIDTH: f32 = 580.0;
const MIN_TAB_HEIGHT: f32 = 200.0;

/// Show the Options dialog (`name` is `"options"` or `"options:<tab>"`).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let tab = name.strip_prefix("options:").and_then(|t| TABS.iter().find(|(id, _)| *id == t)).map_or("display", |(id, _)| *id);
    let mut changes = Map::new();
    // The All settings tab's edits run apart, so a refused value is shown in the tab.
    let mut edits = Map::new();
    let mut ui_edits = Map::new();
    let mut next_tab = None;
    let mut start = None;
    let mut close = false;
    // Asked to close from outside (⌘W): the tab's own window, in front, goes first.
    let front = match tab {
        "display" => Some(WINDOW_COLORS),
        "selection" => Some(VISUAL_EFFECTS),
        "preferences" => Some(RIGHT_CLICK),
        _ => None,
    };
    if !*open
        && let Some(id) = front
        && ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(id))) == Some(true)
    {
        *open = true;
        if id == WINDOW_COLORS {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(WINDOW_COLORS_CLOSED), true));
        }
    }
    let center = ctx.content_rect().center();
    egui::Window::new(crate::tl!("Options"))
        .id(egui::Id::unique("cc_options"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(center)
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            let bar = ui.horizontal_wrapped(|ui| {
                for (id, label) in TABS {
                    if ui.selectable_label(tab == id, crate::i18n::t(label)).clicked() {
                        next_tab = Some(id);
                    }
                }
            });
            let current = TABS.iter().position(|(id, _)| *id == tab).unwrap_or(0);
            if let Some(to) = crate::tab_wheel::turned_to(ui, bar.response.rect, current, TABS.len()) {
                next_tab = TABS.get(to).map(|(id, _)| *id);
            }
            ui.separator();
            ui.add_space(4.0);
            let top = ui.cursor().top();
            match tab {
                "files" => files(app, ui, &mut changes),
                "drafting" => drafting(app, ui, &mut changes, &mut start),
                "dimensions" => super::dimensions::dimensions(app, ui, &mut changes),
                "locations" => super::locations::locations(ui, &mut changes),
                "advanced" => super::advanced::advanced(app, ui, &mut edits, &mut ui_edits),
                "selection" => selection(app, ui, &mut changes),
                "preferences" => preferences(app, ui, &mut changes),
                "profiles" => profiles(app, ui, &mut changes),
                "agents" => agents(app, ui),
                _ => display(app, ui, &mut changes),
            }
            // The same height on every tab, so switching tabs doesn't move the buttons.
            ui.add_space((MIN_TAB_HEIGHT - (ui.cursor().top() - top)).max(8.0));
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                    ui.label(RichText::new(crate::tl!("Changes apply at once and are kept for next time.")).small().color(Tokens::get().text_faint));
                });
            });
        });
    if close {
        *open = false;
    }
    if !*open {
        // The next time the dialog opens, it opens alone.
        ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(WINDOW_COLORS)));
    }
    if let Some(t) = next_tab {
        app.ui.dialog = Some(format!("options:{t}"));
    }
    if !changes.is_empty() {
        let _ = app.run("options", Value::Object(changes));
    }
    let (mut settings_ok, mut interface_ok) = (true, true);
    if !ui_edits.is_empty() || !edits.is_empty() {
        let error = egui::Id::unique(super::advanced::ERROR);
        let mut failure = None;
        if !ui_edits.is_empty() {
            failure = app.set_ui_state(&ui_edits).err();
            interface_ok = failure.is_none();
        }
        if !edits.is_empty() {
            // A successful settings edit must not hide a refused interface edit.
            let result = app.run("options", Value::Object(edits));
            settings_ok = result.is_ok();
            failure = result.err().or(failure);
        }
        ctx.data_mut(|d| match failure {
            None => d.remove::<String>(error),
            Some(e) => {
                d.insert_temp(error, e);
            }
        });
    }
    super::advanced::finish_apply(ctx, settings_ok, interface_ok);
    if let Some(id) = start {
        app.start(id);
    }
}

/// AI Agents tab: the shared Agents page (`craft_automation::ui::agents`) over the agent settings.
/// Unlike the other tabs it doesn't go through OPTIONS: no command may change these settings, or an
/// agent in the window could widen its own folders. They are saved at once for `cadcraft-cli mcp`
/// too ([`crate::agents::Agents::set_settings`]).
#[cfg(not(target_arch = "wasm32"))]
fn agents(app: &mut CadApp, ui: &mut egui::Ui) {
    use craft_ui::patterns::preferences::SettingsDraft;
    if !app.agents.mcp_flag() {
        // CADCraft had no agent consent of its own before the launcher's switch, so without the
        // flag there is nothing to set here.
        hint(
            ui,
            crate::tl!(
                "AI apps reach the open CADCraft window once ArtCraft Launcher › Settings › AI agents is available on this computer. Until then they work with CADCraft without a window."
            ),
        );
        return;
    }
    app.agents.page_shown(ui.ctx().cumulative_frame_nr());
    let mut draft = SettingsDraft::default();
    if let Err(e) = draft.replace(&json!({ AGENTS_PAGE: app.agents.settings() })) {
        hint(ui, &e.to_string());
        return;
    }
    let status = app.agents.status();
    let out = craft_automation::ui::agents::AgentsPage::new(AGENTS_PAGE, &mut draft, &status).mcp_flag(true).show(ui);
    if !out.changed {
        return;
    }
    let settings = draft.to::<Value>().and_then(|v| serde_json::from_value(v[AGENTS_PAGE].clone()).ok());
    if let Some(settings) = settings
        && let Err(e) = app.agents.set_settings(settings)
    {
        log::warn!("{e}");
        app.session.echo(e);
    }
}

/// The browser build has no connection for agents.
#[cfg(target_arch = "wasm32")]
fn agents(_: &mut CadApp, ui: &mut egui::Ui) {
    hint(ui, crate::tl!("AI apps work with the desktop app; the web version has no connection for them."));
}

/// The section of the Agents page's draft that holds the agent settings.
#[cfg(not(target_arch = "wasm32"))]
const AGENTS_PAGE: &str = "agents";

/// A two-column grid of caption and control, spaced as every Options tab lays out its rows.
pub(super) fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing(vec2(14.0, 8.0)).show(ui, add);
}

/// A small dimmed line under a tab's rows explaining them.
pub(super) fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(Tokens::get().text_dim));
}

fn theme_label(t: ThemePref) -> &'static str {
    match t {
        ThemePref::System => crate::tl!("Use System Setting"),
        ThemePref::Light => crate::tl!("Light"),
        ThemePref::Dark => crate::tl!("Dark"),
    }
}

fn animations_label(a: AnimationPref) -> &'static str {
    match a {
        AnimationPref::System => crate::tl!("Use System Setting"),
        AnimationPref::On => crate::tl!("On"),
        AnimationPref::Off => crate::tl!("Off"),
    }
}

/// A colour button, its hex value and a Default button; a change goes into `changes` under `key`.
/// `label` is the visible row label, so a screen reader names the colour well by it.
fn color_row(ui: &mut egui::Ui, current: Option<Color32>, default: Color32, key: &str, changes: &mut Map<String, Value>, label: egui::Id) {
    ui.horizontal(|ui| {
        let shown = current.unwrap_or(default);
        let mut rgb = [shown.r(), shown.g(), shown.b()];
        if ui.color_edit_button_srgb(&mut rgb).labelled_by(label).changed() {
            changes.insert(key.into(), json!(super::hex(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))));
        }
        ui.monospace(super::hex(shown));
        if ui.add_enabled(current.is_some(), egui::Button::new(crate::tl!("Default"))).clicked() {
            changes.insert(key.into(), Value::Null);
        }
    });
}

/// A square of `side` points in `color` on the drawing-area background (marker and pickbox
/// previews).
fn preview_square(ui: &mut egui::Ui, side: f32, color: Color32) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, t.canvas);
    let side = side.clamp(1.0, 32.0);
    p.rect_stroke(egui::Rect::from_center_size(rect.center(), vec2(side, side)), 0.0, Stroke::new(2.0, color), egui::StrokeKind::Middle);
}

/// Display tab: interface theme, animation preference and scale, drawing-area colours (and the Drawing Window Colors window), crosshair size, history length and the system-cursor option; edits accumulate in `changes`.
fn display(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let mut colors = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(WINDOW_COLORS)).unwrap_or(false));
    let mut opened = false;
    let mut opener = None;
    grid(ui, "options_display", |ui| {
        let theme_caption = ui.label(crate::tl!("Interface theme"));
        let mut theme = app.ui.theme;
        let theme_combo = egui::ComboBox::from_id_salt("options_theme").selected_text(theme_label(theme)).show_ui(ui, |ui| {
            for t in ThemePref::ALL {
                ui.selectable_value(&mut theme, t, theme_label(t));
            }
        });
        theme_combo.response.labelled_by(theme_caption.id);
        if theme != app.ui.theme {
            changes.insert("theme".into(), json!(theme.as_str()));
        }
        ui.end_row();

        let animations_caption = ui.label(crate::tl!("Animation effects"));
        let mut animations = app.ui.animations;
        let animations_combo = egui::ComboBox::from_id_salt("options_animations").selected_text(animations_label(animations)).show_ui(ui, |ui| {
            for a in AnimationPref::ALL {
                ui.selectable_value(&mut animations, a, animations_label(a));
            }
        });
        animations_combo.response.labelled_by(animations_caption.id);
        if animations != app.ui.animations {
            changes.insert("animations".into(), json!(animations.as_str()));
        }
        ui.end_row();

        let scale_caption = ui.label(crate::tl!("Interface scale"));
        let scale = app.options.interface_scale;
        let percent = |s: f32| format!("{} %", (s * 100.0).round());
        let scale_combo = egui::ComboBox::from_id_salt("options_interface_scale").selected_text(percent(scale)).show_ui(ui, |ui| {
            for n in [75u16, 100, 125, 150, 175, 200, 250, 300] {
                let s = f32::from(n) / 100.0;
                if ui.selectable_label((scale - s).abs() < 1e-4, format!("{n} %")).clicked() && (scale - s).abs() >= 1e-4 {
                    changes.insert("interfaceScale".into(), json!(s));
                }
            }
        });
        scale_combo.response.labelled_by(scale_caption.id);
        ui.end_row();

        let background_caption = ui.label(crate::tl!("Model background"));
        color_row(ui, app.options.model_background, Tokens::DARK.canvas, "modelBackground", changes, background_caption.id);
        ui.end_row();

        let paper_caption = ui.label(crate::tl!("Layout paper"));
        color_row(ui, app.options.paper_background, Tokens::DARK.paper, "paperBackground", changes, paper_caption.id);
        ui.end_row();

        ui.label(crate::tl!("Drawing Window Colors"));
        let button = ui.button(crate::tl!("Colors..."));
        opened = button.clicked();
        opener = Some(button);
        ui.end_row();

        let crosshair_caption = ui.label(crate::tl!("Crosshair size"));
        ui.horizontal(|ui| {
            let mut size = app.session.settings.cursorsize;
            // The slider's own value box is a separate spin button: name both halves with the row label.
            let slider = ui.add(egui::Slider::new(&mut size, 1.0..=100.0).integer().show_value(false)).labelled_by(crosshair_caption.id);
            let field = ui.add(egui::DragValue::new(&mut size).range(1.0..=100.0).max_decimals(0).suffix(" %")).labelled_by(crosshair_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("CURSORSIZE".into(), json!(size));
            }
        });
        ui.end_row();

        let history_caption = ui.label(crate::tl!("Command line history"));
        let mut lines = app.ui.history_lines;
        if ui.add(egui::DragValue::new(&mut lines).range(0..=crate::cmdline::MAX_LINES)).labelled_by(history_caption.id).changed() {
            changes.insert("historyLines".into(), json!(lines));
        }
        ui.end_row();

        // Docked, the command line is as wide as the drawing.
        let docked = app.options.dock_command_line;
        let width_caption = ui.add_enabled(!docked, egui::Label::new(crate::tl!("Command line width")));
        ui.add_enabled_ui(!docked, |ui| {
            ui.horizontal(|ui| {
                let mut follows = app.ui.cmdline_width.is_none();
                let automatic = || app.cmd.area.map_or(*crate::cmdline::BAR_WIDTHS.start(), crate::cmdline::automatic_width).round();
                let mut width = app.ui.cmdline_width.unwrap_or_else(automatic);
                if ui.checkbox(&mut follows, crate::tl!("Automatic")).changed() {
                    let set = crate::cmdline::valid_width(width.into()).filter(|_| !follows);
                    changes.insert("commandLineWidth".into(), json!(set));
                }
                let field = egui::DragValue::new(&mut width).range(crate::cmdline::BAR_WIDTHS).max_decimals(0);
                // A field also reports a change when it brings its value into range, even disabled.
                if ui.add_enabled(!follows, field).labelled_by(width_caption.id).changed() && !docked && !follows {
                    changes.insert("commandLineWidth".into(), json!(width));
                }
            });
        });
        ui.end_row();
    });
    ui.add_space(6.0);
    let mut dock = app.options.dock_command_line;
    if ui.checkbox(&mut dock, crate::tl!("Dock the command line below the drawing")).changed() {
        changes.insert("dockCommandLine".into(), json!(dock));
    }
    hint(ui, crate::tl!("Turned off, it floats over the drawing. Drag its top edge to show more or fewer lines."));
    ui.add_space(6.0);
    let mut system_cursor = app.ui.system_cursor;
    if ui.checkbox(&mut system_cursor, crate::tl!("Keep the system cursor visible over the drawing area")).changed() {
        changes.insert("systemCursor".into(), json!(system_cursor));
    }
    hint(ui, crate::tl!("Screen magnifiers, screen readers and recorders follow the system cursor."));
    // Only where the framework's title bar carries the window buttons (GNOME on Wayland); elsewhere
    // the desktop draws the frame. `CADCRAFT_TITLEBAR` overrides the setting, so it isn't offered then.
    if app.system_title_bar_applies() {
        ui.add_space(6.0);
        let mut system = app.ui.system_title_bar;
        if ui.checkbox(&mut system, crate::tl!("Use system title bar")).changed() {
            changes.insert("systemTitleBar".into(), json!(system));
        }
        hint(
            ui,
            crate::tl!(
                "Show a basic title bar for the window buttons above CADCraft's own. GNOME doesn't draw title bars for apps, so this one doesn't follow its theme."
            ),
        );
    }
    let mut closed = ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(WINDOW_COLORS_CLOSED))).is_some();
    if colors || opened {
        colors = window_colors(app, ui.ctx(), opened, changes);
        closed = !colors;
    }
    // The keyboard goes back to the button that opened the window.
    if closed && let Some(button) = opener {
        button.request_focus();
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(WINDOW_COLORS), colors));
}

/// Whether the Drawing Window Colors window is open (egui temp data).
const WINDOW_COLORS: &str = "cc_options_window_colors";

/// Whether the Drawing Window Colors window was just closed from outside the dialog (egui temp data).
const WINDOW_COLORS_CLOSED: &str = "cc_options_window_colors_closed";

/// The selected (context, interface element) in Drawing Window Colors (egui temp data).
const WINDOW_COLORS_SELECTED: &str = "cc_options_window_colors_selected";

/// The Drawing Window Colors contexts and their interface elements: (context, [(JSON name,
/// element)]).
const CONTEXTS: [(&str, &[(&str, &str)]); 2] = [
    (
        "2D model space",
        &[
            ("modelBackground", "Uniform background"),
            ("crosshairColor", "Crosshairs"),
            ("gridMajorColor", "Grid major lines"),
            ("gridMinorColor", "Grid minor lines"),
            ("autosnapColor", "Object snap marker"),
            ("autotrackColor", "Tracking line"),
        ],
    ),
    ("Sheet / layout", &[("layoutBackground", "Uniform background"), ("paperBackground", "Paper")]),
];

/// What an element shows while it has no colour of its own: the theme's, with the grid and
/// crosshair following the user's model background.
fn element_default(app: &CadApp, key: &str) -> Color32 {
    let base = Tokens::of(crate::theme::active());
    let model = app.options.model_background.map_or(base, |bg| base.with_model_background(bg));
    match key {
        "crosshairColor" => model.crosshair,
        "gridMajorColor" => model.grid_major,
        "gridMinorColor" => model.grid_minor,
        "autosnapColor" => model.snap,
        "autotrackColor" => model.track,
        "layoutBackground" => base.layout_bg,
        "paperBackground" => base.paper,
        _ => base.canvas,
    }
}

/// Drawing Window Colors (Options ▸ Display ▸ Colors...): a context, its interface elements and
/// the selected element's colour, with a preview. Changes apply at once, as on the Options tabs. The keyboard goes to
/// the window when it was just `opened`, and Escape closes it. Returns whether it stays open.
fn window_colors(app: &CadApp, ctx: &egui::Context, opened: bool, changes: &mut Map<String, Value>) -> bool {
    let t = Tokens::get();
    let sel_id = egui::Id::unique(WINDOW_COLORS_SELECTED);
    let (mut ci, mut ei) = ctx.data(|d| d.get_temp::<(usize, usize)>(sel_id).unwrap_or((0, 0)));
    ci = ci.min(CONTEXTS.len() - 1);
    let elements = CONTEXTS.get(ci).map_or(&[][..], |(_, e)| *e);
    ei = ei.min(elements.len().saturating_sub(1));
    let shown = |key: &str| app.options.color(key).unwrap_or_else(|| element_default(app, key));
    // An open colour picker takes Escape first, and so does the drawing when it had something to cancel with it.
    let used = app.canvas.esc_used || app.canvas.esc_cancelled || egui::Popup::is_any_open(ctx);
    let mut close = !used && crate::framework::take_escape(ctx);
    let mut open = true;
    egui::Window::new(crate::tl!("Drawing Window Colors"))
        .id(egui::Id::unique("cc_window_colors"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    ui.label(crate::tl!("Context:"));
                    egui::Frame::NONE.fill(t.field).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                        ui.set_width(160.0);
                        for (i, (name, _)) in CONTEXTS.iter().enumerate() {
                            let item = ui.selectable_label(i == ci, crate::i18n::t(name));
                            if opened && i == ci {
                                item.request_focus();
                            }
                            if item.clicked() && i != ci {
                                (ci, ei) = (i, 0);
                            }
                        }
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    ui.label(crate::tl!("Interface element:"));
                    egui::Frame::NONE.fill(t.field).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                        ui.set_width(180.0);
                        for (i, (key, name)) in elements.iter().enumerate() {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                                ui.painter().rect_filled(r, 1.0, shown(key));
                                ui.painter().rect_stroke(r, 1.0, Stroke::new(1.0, t.border), egui::StrokeKind::Middle);
                                if ui.selectable_label(i == ei, crate::i18n::t(name)).clicked() {
                                    ei = i;
                                }
                            });
                        }
                    });
                });
                ui.vertical(|ui| {
                    let caption = ui.label(crate::tl!("Color:"));
                    if let Some((key, _)) = elements.get(ei) {
                        color_row(ui, app.options.color(key), element_default(app, key), key, changes, caption.id);
                    }
                    ui.add_space(8.0);
                    if ui.button(crate::tl!("Restore Element")).clicked()
                        && let Some((key, _)) = elements.get(ei)
                    {
                        changes.insert((*key).into(), Value::Null);
                    }
                    if ui.button(crate::tl!("Restore all contexts")).clicked() {
                        for (key, _) in CONTEXTS.iter().flat_map(|(_, els)| els.iter()) {
                            changes.insert((*key).into(), Value::Null);
                        }
                    }
                });
            });
            ui.add_space(6.0);
            let caption = ui.label(crate::tl!("Preview:"));
            let (rect, image) = ui.allocate_exact_size(vec2(ui.available_width().max(560.0), 150.0), Sense::hover());
            ui.ctx().accesskit_node_builder(image.id, |node| node.set_role(egui::accesskit::Role::Image));
            image.labelled_by(caption.id);
            preview(ui.painter(), rect, ci, &shown);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    ctx.data_mut(|d| d.insert_temp(sel_id, (ci, ei)));
    open && !close
}

/// The Drawing Window Colors preview: model space's grid, AutoSnap marker, AutoTrack vector and
/// crosshair, or a layout's sheet on its background.
fn preview(p: &egui::Painter, rect: Rect, context: usize, shown: &dyn Fn(&str) -> Color32) {
    if context != 0 {
        p.rect_filled(rect, 2.0, shown("layoutBackground"));
        let sheet = Rect::from_center_size(rect.center(), vec2(180.0, 120.0));
        p.rect_filled(sheet.translate(vec2(4.0, 4.0)), 0.0, Color32::from_black_alpha(110));
        p.rect_filled(sheet, 0.0, shown("paperBackground"));
        return;
    }
    p.rect_filled(rect, 2.0, shown("modelBackground"));
    let (minor, major) = (shown("gridMinorColor"), shown("gridMajorColor"));
    let line = |i: i32| Stroke::new(1.0, if i % 5 == 0 { major } else { minor });
    let (mut x, mut i) = (rect.left() + 10.0, 0);
    while x < rect.right() {
        p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], line(i));
        (x, i) = (x + 12.0, i + 1);
    }
    let (mut y, mut i) = (rect.bottom() - 10.0, 0);
    while y > rect.top() {
        p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], line(i));
        (y, i) = (y - 12.0, i + 1);
    }
    let at = rect.center() + vec2(60.0, 0.0);
    p.extend(Shape::dotted_line(&[Pos2::new(rect.left() + 20.0, at.y), Pos2::new(rect.right() - 20.0, at.y)], shown("autotrackColor"), 6.0, 1.0));
    let marker = Rect::from_center_size(rect.center() - vec2(90.0, 0.0), vec2(12.0, 12.0));
    p.rect_stroke(marker, 0.0, Stroke::new(2.0, shown("autosnapColor")), egui::StrokeKind::Middle);
    let cross = Stroke::new(1.0, shown("crosshairColor"));
    p.line_segment([Pos2::new(at.x - 50.0, at.y), Pos2::new(at.x + 50.0, at.y)], cross);
    p.line_segment([Pos2::new(at.x, at.y - 50.0), Pos2::new(at.x, at.y + 50.0)], cross);
    p.rect_stroke(Rect::from_center_size(at, vec2(8.0, 8.0)), 0.0, cross, egui::StrokeKind::Middle);
}

/// Open and Save preferences. Changes are applied by the OPTIONS command.
fn files(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    grid(ui, "options_files", |ui| {
        save_format_row(ui, app, changes);
        ui.end_row();
        save_version_row(ui, app, changes);
        ui.end_row();
        units_row(ui, app, changes);
        ui.end_row();
        autosave_row(ui, changes);
        ui.end_row();
        backup_row(ui, changes);
        ui.end_row();
        savefile_row(ui, changes);
        ui.end_row();
        ui.label(crate::tl!("Model space"));
        let mut fit = app.session.settings.zoom_on_open;
        if ui.checkbox(&mut fit, crate::tl!("Zoom to model extents on open")).changed() {
            changes.insert("ZOOMONOPEN".into(), json!(i32::from(fit)));
        }
        ui.end_row();
        proxy_row(ui, app, changes);
        ui.end_row();
        // The web build cannot read a template path, so a bare NEW ignores the setting there: the
        // row is only offered where it has an effect. A value in an imported profile is left as is.
        if !cfg!(target_arch = "wasm32") {
            template_row(app, ui, changes);
            ui.end_row();
        }
    });
    if cfg!(target_arch = "wasm32") {
        // No template on the web: say only what is true there.
        hint(ui, crate::tl!("New and the first drawing at startup use these units."));
    } else {
        hint(ui, crate::tl!("New and the first drawing at startup use these units unless a default template is set (QNEWTEMPLATE)."));
        hint(ui, crate::tl!("Leave the default template empty to start from a blank drawing."));
    }
    hint(ui, crate::tl!("A drawing opened from a file keeps that file's format."));
    hint(ui, crate::tl!("Drawings with no file yet are saved in the default version. 0 minutes turns automatic save off."));
    hint(ui, crate::tl!("Proxy objects made into blocks or ordinary objects are saved as those, not as the custom objects they were."));
}

/// PROXYOBJECTSIMPORT: what the custom objects (proxies) of a drawing become as it opens.
fn proxy_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    let caption = ui.label(crate::tl!("Proxy objects of opened drawings"));
    let name = |v: u8| match v {
        1 => crate::tl!("Become ordinary objects"),
        2 => crate::tl!("Become blocks"),
        _ => crate::tl!("Stay as they were read"),
    };
    let current = app.session.settings.proxy_objects_import.min(2);
    let mut value = current;
    let combo = egui::ComboBox::from_id_salt("options_proxy_objects_import").selected_text(name(value)).show_ui(ui, |ui| {
        for v in 0..=2u8 {
            ui.selectable_value(&mut value, v, name(v));
        }
    });
    combo.response.labelled_by(caption.id);
    if value != current {
        changes.insert("PROXYOBJECTSIMPORT".into(), json!(value));
    }
}

fn save_format_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!("Save new drawings as"));
    ui.horizontal(|ui| {
        for f in crate::SaveFormat::ALL {
            let label = match f {
                crate::SaveFormat::Dxf => crate::tl!("DXF"),
                crate::SaveFormat::Dwg => crate::tl!("DWG"),
            };
            if ui.radio(app.ui.save_format == f, label).clicked() && app.ui.save_format != f {
                changes.insert("saveFormat".into(), json!(f.as_str()));
            }
        }
    });
}

fn save_version_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    let version_caption = ui.label(crate::tl!("Default save version"));
    let current = crate::SaveVersion::parse(&app.ui.save_version).unwrap_or_default();
    let mut version = current;
    let version_combo = egui::ComboBox::from_id_salt("options_save_version").selected_text(version.year()).show_ui(ui, |ui| {
        for v in crate::SaveVersion::ALL {
            ui.selectable_value(&mut version, v, v.year());
        }
    });
    version_combo.response.labelled_by(version_caption.id);
    if version != current {
        changes.insert("saveVersion".into(), json!(version.year()));
    }
}

fn units_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!("Units of new drawings"));
    ui.horizontal(|ui| {
        let metric = app.session.settings.measureinit;
        if ui.radio(!metric, crate::tl!("Imperial (inches)")).clicked() && metric {
            changes.insert("MEASUREINIT".into(), json!(0));
        }
        if ui.radio(metric, crate::tl!("Metric (millimetres)")).clicked() && !metric {
            changes.insert("MEASUREINIT".into(), json!(1));
        }
    });
}

fn autosave_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let minutes_caption = ui.label(crate::tl!("Automatic save every"));
    let mut minutes = cadcraft_engine::autosave::savetime();
    let max = cadcraft_engine::autosave::MAX_SAVETIME;
    if ui.add(egui::DragValue::new(&mut minutes).range(0..=max).suffix(format!(" {}", crate::tl!("min")))).labelled_by(minutes_caption.id).changed() {
        changes.insert("SAVETIME".into(), json!(minutes));
    }
}

/// ISAVEBAK: keep the previous file as `<name>.bak` when saving over a drawing.
fn backup_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!("Backup copy"));
    let mut bak = cadcraft_engine::autosave::isavebak();
    if ui.checkbox(&mut bak, crate::tl!("Create backup copy with each save")).changed() {
        changes.insert("ISAVEBAK".into(), json!(i32::from(bak)));
    }
}

/// QNEWTEMPLATE: the drawing template New and the first drawing at startup start from.
fn template_row(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let label = ui.label(crate::tl!("Default template"));
    // Edited as text; the setting changes when the field loses focus, like the autosave folder.
    let id = egui::Id::unique("cc_options_qnewtemplate");
    let current = app.session.settings.qnewtemplate.clone();
    let mut path = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut path).desired_width(330.0)).labelled_by(label.id);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, path.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if path.trim() != current {
            changes.insert("QNEWTEMPLATE".into(), json!(path.trim()));
        }
    }
}

fn savefile_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let savefile_label = ui.label(crate::tl!("Automatic save file location"));
    // Edited as text; the folder changes when the field loses focus.
    let id = egui::Id::unique("cc_options_savefilepath");
    let current = cadcraft_engine::autosave::savefilepath();
    let mut path = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut path).desired_width(330.0)).labelled_by(savefile_label.id);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, path.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if path.trim() != current {
            changes.insert("SAVEFILEPATH".into(), json!(path.trim()));
        }
    }
}

/// Drafting tab: object-snap marker size and aperture previews plus the Drafting Settings entry; edits accumulate in `changes` and the entry may request a command through `start`.
fn drafting(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>, start: &mut Option<&'static str>) {
    let t = Tokens::get();
    grid(ui, "options_drafting", |ui| {
        let marker_caption = ui.label(crate::tl!("Object snap marker size"));
        ui.horizontal(|ui| {
            let mut size = app.options.snap_marker_size;
            let slider = ui.add(egui::Slider::new(&mut size, super::SNAP_MARKER_SIZES).integer().show_value(false)).labelled_by(marker_caption.id);
            let field = ui.add(egui::DragValue::new(&mut size).range(super::SNAP_MARKER_SIZES).max_decimals(0)).labelled_by(marker_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("snapMarkerSize".into(), json!(size));
            }
            preview_square(ui, size, t.snap);
        });
        ui.end_row();

        let aperture_caption = ui.label(crate::tl!("Object snap aperture"));
        ui.horizontal(|ui| {
            let mut aperture = app.session.settings.aperture;
            let slider = ui.add(egui::Slider::new(&mut aperture, 1.0..=50.0).integer().show_value(false)).labelled_by(aperture_caption.id);
            let field = ui.add(egui::DragValue::new(&mut aperture).range(1.0..=50.0).max_decimals(0).suffix(" px")).labelled_by(aperture_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("APERTURE".into(), json!(aperture));
            }
            preview_square(ui, aperture as f32, t.crosshair);
        });
        ui.end_row();
    });
    hint(ui, crate::tl!("The aperture is how near the cursor must come to a point for an object snap to find it."));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Snap, grid, polar tracking and Dynamic Input:"));
        if ui.button(crate::tl!("Drafting Settings...")).clicked() {
            *start = Some("dsettings");
        }
    });
}

/// Selection tab: pickbox and selection-mode controls, selection preview/area effects and the Visual Effect Settings window; edits accumulate in `changes`.
fn selection(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let t = Tokens::get();
    let st = &app.session.settings;
    let mut effects = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(VISUAL_EFFECTS)).unwrap_or(false));
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        // Left: how objects are picked.
        let pickbox_caption = heading(left, crate::tl!("Pickbox size"));
        left.horizontal(|ui| {
            let mut pickbox = st.pickbox;
            let slider = ui.add(egui::Slider::new(&mut pickbox, 0.0..=50.0).integer().show_value(false)).labelled_by(pickbox_caption.id);
            let field = ui.add(egui::DragValue::new(&mut pickbox).range(0.0..=50.0).max_decimals(0).suffix(" px")).labelled_by(pickbox_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("PICKBOX".into(), json!(pickbox));
            }
            preview_square(ui, (pickbox * 3.0) as f32, t.crosshair);
        });
        left.add_space(8.0);
        heading(left, crate::tl!("Selection modes"));
        let mut pickfirst = st.pickfirst;
        if left.checkbox(&mut pickfirst, crate::tl!("Select objects first, then choose a command")).changed() {
            changes.insert("PICKFIRST".into(), json!(i32::from(pickfirst)));
        }
        let mut shift_adds = !st.pickadd;
        if left.checkbox(&mut shift_adds, crate::tl!("Hold Shift to add to the selection")).changed() {
            changes.insert("PICKADD".into(), json!(i32::from(!shift_adds)));
        }
        let mut grouping = st.pickstyle & 1 != 0;
        let mut two_clicks = !st.pickdrag;
        if left
            .checkbox(&mut two_clicks, crate::tl!("Select using two clicks only"))
            .on_hover_text(crate::tl!("Define each corner of the selection window with a separate click."))
            .changed()
        {
            changes.insert("PICKDRAG".into(), json!(if two_clicks { 0 } else { 2 }));
        }
        let mut deselects = st.pickdeselect;
        if left
            .checkbox(&mut deselects, crate::tl!("Click empty space to clear the selection"))
            .on_hover_text(crate::tl!("Turned off, the click starts a selection window and keeps what is selected."))
            .changed()
        {
            changes.insert("PICKDESELECT".into(), json!(i32::from(deselects)));
        }
        if left.checkbox(&mut grouping, crate::tl!("Object grouping")).changed() {
            changes.insert("PICKSTYLE".into(), json!((st.pickstyle & !1) | u8::from(grouping)));
        }
        let mut qp = st.qpmode;
        if left.checkbox(&mut qp, crate::tl!("Show Quick Properties for selected objects")).changed() {
            changes.insert("QPMODE".into(), json!(i32::from(qp)));
        }
        left.add_space(4.0);
        let selection_caption = left.label(crate::tl!("Selection effect color"));
        color_row(
            left,
            app.options.selection_color,
            crate::theme::Tokens::of(crate::theme::active()).selection,
            "selectionColor",
            changes,
            selection_caption.id,
        );

        // Right: grips and the preview under the cursor.
        let grip_caption = heading(right, crate::tl!("Grip size"));
        right.horizontal(|ui| {
            let mut grip = st.gripsize;
            let slider = ui.add(egui::Slider::new(&mut grip, 1.0..=20.0).integer().show_value(false)).labelled_by(grip_caption.id);
            let field = ui.add(egui::DragValue::new(&mut grip).range(1.0..=20.0).max_decimals(0).suffix(" px")).labelled_by(grip_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("GRIPSIZE".into(), json!(grip));
            }
            preview_square(ui, (grip * 2.0) as f32, t.grip);
        });
        right.add_space(8.0);
        heading(right, crate::tl!("Grips"));
        let mut grips = st.grips > 0;
        if right.checkbox(&mut grips, crate::tl!("Show grips")).changed() {
            changes.insert("GRIPS".into(), json!(u8::from(grips)));
        }
        right.horizontal(|ui| {
            let mut limit = st.gripobjlimit;
            let field = ui.add_enabled(st.grips > 0, egui::DragValue::new(&mut limit).range(0..=32_767));
            let caption = ui.label(crate::tl!("Object selection limit for display of grips"));
            if field.labelled_by(caption.id).changed() {
                changes.insert("GRIPOBJLIMIT".into(), json!(limit));
            }
        });
        right.add_space(8.0);
        heading(right, crate::tl!("Preview"));
        right.label(crate::tl!("Selection preview"));
        let (mut asking, mut idle) = (st.selectionpreview & 2 != 0, st.selectionpreview & 1 != 0);
        let a = right.checkbox(&mut asking, crate::tl!("When a command is active")).changed();
        let b = right.checkbox(&mut idle, crate::tl!("When no command is active")).changed();
        if a || b {
            changes.insert("SELECTIONPREVIEW".into(), json!(u8::from(idle) | (u8::from(asking) << 1)));
        }
        let mut details = app.options.hover_details;
        if right.checkbox(&mut details, crate::tl!("Show object details when the cursor rests on an object")).changed() {
            changes.insert("hoverDetails".into(), json!(details));
        }
        if right.button(crate::tl!("Visual Effect Settings...")).clicked() {
            effects = true;
        }
    });
    if effects {
        visual_effects(ui.ctx(), st, &mut effects, changes);
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(VISUAL_EFFECTS), effects));
}

/// Whether the Visual Effect Settings window is open (egui temp data).
const VISUAL_EFFECTS: &str = "cc_options_visual_effects";

/// Strong (bold) label for section headings in the Options Selection tab and the Visual Effect Settings window.
fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).strong())
}

/// Visual Effect Settings: how the object under the cursor is highlighted (PREVIEWEFFECT: Dash,
/// Thicken or Both, as AutoCAD offers it) and how selected objects are (SELECTIONEFFECT: dashed
/// or redrawn in the selection colour), the selection area (window and crossing fills) and the
/// objects the cursor never highlights (PREVIEWFILTER). Changes apply at once, as on the Options
/// tabs.
fn visual_effects(ctx: &egui::Context, st: &cadcraft_engine::Settings, open: &mut bool, changes: &mut Map<String, Value>) {
    let mut close = false;
    egui::Window::new(crate::tl!("Visual Effect Settings"))
        .id(egui::Id::unique("cc_visual_effects"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.columns(2, |cols| {
                let [left, right] = cols else { return };
                heading(left, crate::tl!("Selection Preview Effect"));
                left.horizontal(|ui| {
                    for (v, label) in [(0u8, crate::tl!("Dash")), (1, crate::tl!("Thicken")), (2, crate::tl!("Both"))] {
                        if ui.radio(st.previeweffect == v, label).clicked() {
                            changes.insert("PREVIEWEFFECT".into(), json!(v));
                        }
                    }
                });
                heading(left, crate::tl!("Selected Objects Effect"));
                left.horizontal(|ui| {
                    for (v, label) in [(0u8, crate::tl!("Dashed")), (1, crate::tl!("Selection color"))] {
                        if ui.radio(st.selectioneffect == v, label).clicked() {
                            changes.insert("SELECTIONEFFECT".into(), json!(v));
                        }
                    }
                });
                left.add_space(6.0);
                heading(left, crate::tl!("Selection Area Effect"));
                let mut area = st.selectionarea;
                if left.checkbox(&mut area, crate::tl!("Indicate selection area")).changed() {
                    changes.insert("SELECTIONAREA".into(), json!(i32::from(area)));
                }
                left.add_enabled_ui(st.selectionarea, |ui| {
                    let window_caption = ui.label(crate::tl!("Window selection color:"));
                    aci_row(ui, st.windowareacolor, "WINDOWAREACOLOR", changes, window_caption.id);
                    let crossing_caption = ui.label(crate::tl!("Crossing selection color:"));
                    aci_row(ui, st.crossingareacolor, "CROSSINGAREACOLOR", changes, crossing_caption.id);
                    let opacity_caption = ui.label(crate::tl!("Selection area opacity:"));
                    ui.horizontal(|ui| {
                        let mut opacity = st.selectionareaopacity;
                        let slider = ui.add(egui::Slider::new(&mut opacity, 0..=100).show_value(false)).labelled_by(opacity_caption.id);
                        let field = ui.add(egui::DragValue::new(&mut opacity).range(0..=100)).labelled_by(opacity_caption.id);
                        if slider.changed() || field.changed() {
                            changes.insert("SELECTIONAREAOPACITY".into(), json!(opacity));
                        }
                    });
                });

                heading(right, crate::tl!("Selection Preview Filter"));
                right.label(crate::tl!("Exclude:"));
                for (bit, label) in [
                    (1u8, crate::tl!("Objects on locked layers")),
                    (2, crate::tl!("Xrefs")),
                    (4, crate::tl!("Tables")),
                    (32, crate::tl!("Groups")),
                    (8, crate::tl!("Multiline text")),
                    (16, crate::tl!("Hatches")),
                ] {
                    let mut on = st.previewfilter & bit != 0;
                    if right.checkbox(&mut on, label).changed() {
                        changes.insert("PREVIEWFILTER".into(), json!(if on { st.previewfilter | bit } else { st.previewfilter & !bit }));
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    if close {
        *open = false;
    }
}

/// A colour by its index (ACI 1-255): a swatch and the number; a change goes into `changes`.
fn aci_row(ui: &mut egui::Ui, current: u8, key: &str, changes: &mut Map<String, Value>, label: egui::Id) {
    ui.horizontal(|ui| {
        let c = cadcraft_color::aci_rgb(current);
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(c.0, c.1, c.2));
        let mut v = current;
        if ui.add(egui::DragValue::new(&mut v).range(1..=255).prefix(format!("{} ", crate::tl!("Color")))).labelled_by(label).changed() {
            changes.insert(key.into(), json!(v));
        }
    });
}

/// Preferences tab: interface language, largest-array limit, wheel zoom speed and direction, time-sensitive right-click and the Right-Click Customization window; edits accumulate in `changes`.
fn preferences(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let mut right_click = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(RIGHT_CLICK)).unwrap_or(false));
    grid(ui, "options_preferences", |ui| {
        let language_caption = ui.label(crate::tl!("Interface language"));
        let mut lang = app.ui.interface_language;
        let language_combo = egui::ComboBox::from_id_salt("options_language").selected_text(lang.name()).show_ui(ui, |ui| {
            for p in crate::i18n::Preference::for_picker() {
                ui.selectable_value(&mut lang, p, p.name());
            }
        });
        language_combo.response.labelled_by(language_caption.id);
        if lang != app.ui.interface_language {
            changes.insert("interfaceLanguage".into(), json!(lang.code()));
        }
        ui.end_row();

        let array_caption = ui.label(crate::tl!("Largest array"));
        let mut max = app.session.settings.maxarray;
        if ui
            .add(egui::DragValue::new(&mut max).range(100..=10_000_000).speed(1000.0).suffix(format!(" {}", crate::tl!("objects"))))
            .labelled_by(array_caption.id)
            .changed()
        {
            changes.insert("MAXARRAY".into(), json!(max));
        }
        ui.end_row();
    });
    hint(ui, crate::tl!("An array that would create more objects than this is refused."));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let speed_caption = ui.label(crate::tl!("Mouse wheel zoom speed"));
        let mut factor = app.session.settings.zoomfactor;
        // As on the crosshair row, the slider and its value box are both named by the caption.
        let slider = ui.add(egui::Slider::new(&mut factor, 3..=100).show_value(false)).labelled_by(speed_caption.id);
        let field = ui.add(egui::DragValue::new(&mut factor).range(3..=100).suffix(" %")).labelled_by(speed_caption.id);
        if slider.changed() || field.changed() {
            changes.insert("ZOOMFACTOR".into(), json!(factor));
        }
    });
    hint(ui, crate::tl!("How much one notch of the mouse wheel zooms."));
    let mut reverse = app.session.settings.zoomwheel;
    if ui.checkbox(&mut reverse, crate::tl!("Reverse wheel zoom direction")).changed() {
        changes.insert("ZOOMWHEEL".into(), json!(i32::from(reverse)));
    }
    ui.add_space(6.0);
    let mut timed = app.options.time_sensitive_right_click;
    if ui.checkbox(&mut timed, crate::tl!("Time-sensitive right-click: a quick click is Enter, holding opens the menu")).changed() {
        changes.insert("timeSensitiveRightClick".into(), json!(timed));
    }
    hint(ui, crate::tl!("Turned off, a right-click while a command runs does what Right-Click Customization sets for Command mode."));
    if ui.button(crate::tl!("Right-Click Customization...")).clicked() {
        right_click = true;
    }
    if right_click {
        right_click_window(&app.options, ui.ctx(), &mut right_click, changes);
    }
    // The web build is always the latest: there is nothing to check for there.
    if !cfg!(target_arch = "wasm32") {
        ui.add_space(6.0);
        let mut check = app.options.check_updates_at_start;
        if ui.checkbox(&mut check, crate::tl!("Check for updates when CADCraft starts")).changed() {
            changes.insert("checkUpdatesAtStart".into(), json!(check));
        }
        hint(ui, crate::tl!("Turned off, CADCraft never offers an update on its own; Help ▸ Check for Updates… still looks."));
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(RIGHT_CLICK), right_click));
}

/// Whether the Right-Click Customization window is open (egui temp data).
const RIGHT_CLICK: &str = "cc_options_right_click";

/// Right-Click Customization (Options ▸ User Preferences): the time-sensitive right-click and its
/// duration, and what a right-click does in Default, Edit and Command modes. Changes apply at
/// once, as on the Options tabs.
fn right_click_window(o: &super::UiOptions, ctx: &egui::Context, open: &mut bool, changes: &mut Map<String, Value>) {
    use super::{CommandClick, IdleClick};
    let mut close = false;
    egui::Window::new(crate::tl!("Right-Click Customization"))
        .id(egui::Id::unique("cc_right_click"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let mut timed = o.time_sensitive_right_click;
            if ui.checkbox(&mut timed, crate::tl!("Turn on time-sensitive right-click")).changed() {
                changes.insert("timeSensitiveRightClick".into(), json!(timed));
            }
            ui.add_enabled_ui(o.time_sensitive_right_click, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    let caption = ui.label(crate::tl!("Longer click duration:"));
                    let mut ms = o.right_click_hold_ms;
                    let range = super::RIGHT_CLICK_DURATIONS;
                    if ui.add(egui::DragValue::new(&mut ms).range(range).speed(10.0)).labelled_by(caption.id).changed() {
                        changes.insert("rightClickDuration".into(), json!(ms));
                    }
                    ui.label(crate::tl!("milliseconds"));
                });
                hint(ui, crate::tl!("While a command runs, a quick click is Enter and a longer click opens the shortcut menu."));
                hint(ui, crate::tl!("With no command running, a quick click repeats the last command or runs what was typed."));
            });
            ui.add_space(6.0);
            // Like Command mode, Default and Edit modes decide only with the time-sensitive
            // right-click off: with it on, a quick click is Enter and a longer one the menu.
            ui.add_enabled_ui(!o.time_sensitive_right_click, |ui| {
                for (title, note, key, current) in [
                    (
                        crate::tl!("Default Mode"),
                        crate::tl!("No objects selected and no command running:"),
                        "rightClickDefault",
                        o.right_click_default,
                    ),
                    (crate::tl!("Edit Mode"), crate::tl!("Objects selected and no command running:"), "rightClickEdit", o.right_click_edit),
                ] {
                    heading(ui, title);
                    ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        hint(ui, note);
                        for (choice, label) in
                            [(IdleClick::Repeat, crate::tl!("Repeat last command")), (IdleClick::Menu, crate::tl!("Shortcut Menu"))]
                        {
                            if ui.radio(current == choice, label).clicked() && current != choice {
                                changes.insert(key.into(), json!(choice.as_str()));
                            }
                        }
                    });
                }
            });
            ui.add_enabled_ui(!o.time_sensitive_right_click, |ui| {
                heading(ui, crate::tl!("Command Mode"));
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    hint(ui, crate::tl!("While a command runs:"));
                    for (choice, label) in [
                        (CommandClick::Enter, crate::tl!("ENTER")),
                        (CommandClick::Menu, crate::tl!("Shortcut Menu: always enabled")),
                        (CommandClick::MenuWithOptions, crate::tl!("Shortcut Menu: enabled when command options are present")),
                    ] {
                        if ui.radio(o.right_click_command == choice, label).clicked() && o.right_click_command != choice {
                            changes.insert("rightClickCommand".into(), json!(choice.as_str()));
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    if close {
        *open = false;
    }
}

/// Profiles tab: where the preferences are kept, Reset to Defaults and Copy as JSON; edits
/// accumulate in `changes`.
fn profiles(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!(
        "CADCraft keeps these preferences, object snap modes and drafting toggles for your user account and restores them when it starts."
    ));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(crate::tl!("Reset to Defaults")).clicked() {
            changes.insert("reset".into(), json!(true));
        }
        if ui.button(crate::tl!("Copy as JSON")).clicked() {
            ui.ctx().copy_text(serde_json::to_string_pretty(&super::report(app)).unwrap_or_default());
        }
    });
    hint(ui, crate::tl!("Reset keeps the interface language."));
}

#[cfg(test)]
mod tests {
    /// The tab names come from a constant list the catalog scanner can't see: each one needs its
    /// own row in the reference (Ukrainian) and Italian catalogs.
    #[test]
    fn every_tab_name_is_translated() {
        for (_, label) in super::TABS {
            for language in ["uk", "it"] {
                assert_ne!(crate::i18n::tr(language, label), label, "{language}: {label}");
            }
        }
    }
}
