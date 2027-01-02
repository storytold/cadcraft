//! The Options dialog. It reads the engine's settings and the interface state, and changes them
//! only through the OPTIONS JSON form (`app.run("options", …)`), so the dialog, scripts and the
//! control channel share one path. Changes apply at once.
//!
//! The open tab is part of the dialog name (`"options:selection"`), so `ui.set` can show any tab.

use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props, Show, ShowContainer, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::form::{SliderField, SliderFieldLayout};
use craft::ui::layout_components::Row;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, vec2};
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

const MIN_WIDTH: f32 = 580.0;
const PREFERRED_WIDTH: f32 = 784.0;
/// Room for the tallest tab, All settings with its JSON editor open. Every tab has this height, so
/// the window and its tabs stay in place from one tab to the next. Only a filter makes it lower.
const PREFERRED_HEIGHT: f32 = 640.0;
/// The least height of the scrolling page, for a very small window.
const MIN_PAGE_HEIGHT: f32 = 80.0;

fn selected_tab(name: &str) -> &'static str {
    name.strip_prefix("options:").and_then(|t| TABS.iter().find(|(id, _)| *id == t)).map_or("display", |(id, _)| *id)
}

pub(crate) fn shows_display(dialog: Option<&str>) -> bool {
    dialog.is_some_and(|name| (name == "options" || name.starts_with("options:")) && selected_tab(name) == "display")
}

/// Show the Options dialog (`name` is `"options"` or `"options:<tab>"`).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let tab = selected_tab(name);
    let mut changes = Map::new();
    // The All settings tab's edits run apart, so a refused value is shown in the tab.
    let mut edits = Map::new();
    let mut ui_edits = Map::new();
    let mut next_tab = None;
    let mut start = None;
    let mut close = false;
    // Asked to close from outside (⌘W): the tab's own window, in front, goes first.
    let closed_colors = !*open && tab == "display" && std::mem::take(&mut app.window_colors_open);
    let front = match tab {
        "selection" => Some(VISUAL_EFFECTS),
        "preferences" => Some(RIGHT_CLICK),
        _ => None,
    };
    if closed_colors || !*open && front.is_some_and(|id| ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(id))) == Some(true)) {
        *open = true;
    }
    // Measure the translated tabs with the actual dialog font. Keep the usual
    // width when they fit and let the strip handle overflow on small screens.
    let tab_width = egui::Id::unique("cc_options_tab_width");
    let preferred = ctx.data(|d| d.get_temp::<f32>(tab_width)).unwrap_or(PREFERRED_WIDTH);
    let width = (ctx.content_rect().width() - 48.0).clamp(MIN_WIDTH, preferred);
    // Read before the tabs draw: a picker on the Display tab closes itself on Escape while it is drawn.
    let overlay_before = crate::framework::overlay_open(app, ctx);
    let colors_were_open = app.window_colors_open;
    // Filtering All settings fits the window to the rows left; the other tabs keep the one height.
    let filtered_height = egui::Id::unique("cc_options_filtered_height");
    let filtered = tab == "advanced" && super::advanced::is_filtered(ctx);
    let window_height = filtered.then(|| ctx.data(|d| d.get_temp::<f32>(filtered_height))).flatten().unwrap_or(PREFERRED_HEIGHT);
    let size = vec2(width + 16.0, window_height);
    let dialog = Dialog::new(crate::tl!("Options")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(size));
    crate::dialogs::placed_tool(ctx, egui::Id::unique("cc_options"), dialog, |ui| {
        ui.set_width(width);
        let shown = TABS.iter().position(|(id, _)| *id == tab).unwrap_or_default();
        let tabs_top = ui.cursor().top();
        let labels = TABS.map(|(_, label)| crate::i18n::t(label));
        // The ideal strip uses unselected labels. Allow room for the active tab
        // and the inset at either end of a scrolling body.
        let measured = (crate::dialogs::page_tabs_width(ui, crate::tl!("Options"), &labels) + 2.0 * ui.spacing().item_spacing.x).max(PREFERRED_WIDTH);
        if preferred != measured {
            ui.data_mut(|d| d.insert_temp(tab_width, measured));
            ctx.request_discard("Options tab width changed");
        }
        let selected = crate::dialogs::page_tabs(ui, crate::tl!("Options"), shown, labels);
        if shown != selected {
            next_tab = Some(TABS[selected].0);
        }
        let bar = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), tabs_top..=ui.cursor().top());
        if let Some(to) = crate::tab_wheel::turned_to(ui, bar, shown, TABS.len()) {
            next_tab = TABS.get(to).map(|(id, _)| *id);
        }
        crate::dialogs::rule(ui);
        ui.add_space(4.0);
        // Only the page scrolls: the tabs stay above it and the action row below. The overlay can
        // scroll its body, so the height on offer is unbounded: fill what the window shows of it.
        let footer_height = egui::Id::unique("cc_options_footer_height");
        let footer = ui.data(|d| d.get_temp::<f32>(footer_height)).unwrap_or(39.0);
        let above = ui.cursor().top() - ui.max_rect().top();
        let height = (ui.clip_rect().height() - above - footer).max(MIN_PAGE_HEIGHT);
        let page = egui::ScrollArea::vertical().id_salt(("options_page", tab)).max_height(height).auto_shrink([false, false]);
        let page = page.show(ui, |ui| match tab {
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
        });
        ui.add_space(4.0);
        crate::dialogs::rule(ui);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Button::new(crate::tl!("Close")).show(ui).clicked() {
                    close = true;
                }
                Text::new(crate::tl!("Changes apply at once and are kept for next time.")).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            });
        });
        let measured = ui.min_rect().bottom() - page.inner_rect.bottom();
        if (footer - measured).abs() > 0.25 {
            ui.data_mut(|d| d.insert_temp(footer_height, measured));
            ctx.request_discard("Options action row changed");
        }
        // The last term is the title and the window's margins.
        let fitted = (above + page.content_size.y + measured + 48.0).ceil().min(PREFERRED_HEIGHT);
        if filtered && (window_height - fitted).abs() > 1.0 {
            ui.data_mut(|d| d.insert_temp(filtered_height, fitted));
            ctx.request_discard("Options filter changed");
        }
    });
    if close {
        *open = false;
    }
    if !*open || next_tab.is_some_and(|tab| tab != "display") {
        app.window_colors_open = false;
    }
    // Drawing Window Colors is a sibling of Options too, drawn after it.
    let mut colors_closed = closed_colors;
    if *open && tab == "display" && app.window_colors_open {
        app.window_colors_open = window_colors(app, ctx, !colors_were_open, overlay_before, &mut changes);
        colors_closed = !app.window_colors_open;
    }
    // The keyboard goes back to the button that opened the window.
    if colors_closed && let Some(button) = ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique(COLORS_BUTTON))) {
        craft::ui::runtime::focus::request(ctx, craft::ui::runtime::focus::FocusTarget::Id(button));
    }
    // The customization dialogs are siblings of Options. Draw them after
    // the parent has finished so their controls receive the top layer's input.
    if *open && tab == "selection" {
        let id = egui::Id::unique(VISUAL_EFFECTS);
        if ctx.data(|d| d.get_temp(id)).unwrap_or(false) {
            let mut shown = true;
            visual_effects(ctx, &app.session.settings, &mut shown, &mut changes);
            ctx.data_mut(|d| d.insert_temp(id, shown));
        }
    }
    if *open && tab == "preferences" {
        let id = egui::Id::unique(RIGHT_CLICK);
        if ctx.data(|d| d.get_temp(id)).unwrap_or(false) {
            let mut shown = true;
            right_click_window(&app.options, ctx, &mut shown, &mut changes);
            ctx.data_mut(|d| d.insert_temp(id, shown));
        }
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

/// AI Agents tab: the shared Agents page (`craft::automation::ui::agents`) over the agent settings.
/// Unlike the other tabs it doesn't go through OPTIONS: no command may change these settings, or an
/// agent in the window could widen its own folders. They are saved at once for `cadcraft-cli mcp`
/// too ([`crate::agents::Agents::set_settings`]).
#[cfg(not(target_arch = "wasm32"))]
fn agents(app: &mut CadApp, ui: &mut egui::Ui) {
    use craft::ui::patterns::preferences::SettingsDraft;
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
    let out = craft::automation::ui::agents::AgentsPage::new(AGENTS_PAGE, &mut draft, &status).mcp_flag(true).show(ui);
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
    egui::Grid::new(id).num_columns(2).min_col_width(148.0).spacing(vec2(14.0, 6.0)).show(ui, add);
}

/// A small dimmed line under a tab's rows explaining them.
pub(super) fn hint(ui: &mut egui::Ui, text: &str) {
    Text::new(text.to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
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
    Row::new().show(ui, |ui, _| {
        let shown = current.unwrap_or(default);
        if let Some(color) = crate::layers::true_color(ui, shown, Some(label)) {
            changes.insert(key.into(), json!(super::hex(color)));
        }
        Text::new(super::hex(shown).to_string()).role(TypeRole::Mono).show(ui);
        if Button::new(crate::tl!("Default")).enabled(current.is_some()).show(ui).clicked() {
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
fn display(app: &mut CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    grid(ui, "options_display", |ui| {
        let theme_caption = Text::new(crate::tl!("Interface theme")).show(ui);
        let current = app.ui.theme;
        let entries = ThemePref::ALL.map(|t| Entry::new(t, theme_label(t)));
        let theme_combo = crate::framework::select(crate::tl!("Interface theme"), Bind::given(current), &entries).show(ui);
        theme_combo.response.labelled_by(theme_caption.id);
        if let Some(&theme) = theme_combo.events.committed().filter(|&&t| t != current) {
            changes.insert("theme".into(), json!(theme.as_str()));
        }
        ui.end_row();

        let animations_caption = Text::new(crate::tl!("Animation effects")).show(ui);
        let current = app.ui.animations;
        let entries = AnimationPref::ALL.map(|a| Entry::new(a, animations_label(a)));
        let animations_combo = crate::framework::select(crate::tl!("Animation effects"), Bind::given(current), &entries).show(ui);
        animations_combo.response.labelled_by(animations_caption.id);
        if let Some(&animations) = animations_combo.events.committed().filter(|&&a| a != current) {
            changes.insert("animations".into(), json!(animations.as_str()));
        }
        ui.end_row();

        let scale_caption = Text::new(crate::tl!("Interface scale")).show(ui);
        let scale = app.options.interface_scale;
        let percent = |s: f32| format!("{} %", (s * 100.0).round());
        let entries = [75u16, 100, 125, 150, 175, 200, 250, 300].map(|n| Entry::new(f32::from(n) / 100.0, format!("{n} %")));
        let scale_combo =
            crate::framework::select(crate::tl!("Interface scale"), Bind::given(scale), &entries).unlisted_label(percent(scale)).show(ui);
        if let Some(&selected) = scale_combo.events.committed().filter(|&&s| (scale - s).abs() >= 1e-4) {
            changes.insert("interfaceScale".into(), json!(selected));
        }
        scale_combo.response.labelled_by(scale_caption.id);
        ui.end_row();

        let background_caption = Text::new(crate::tl!("Model background")).show(ui);
        color_row(ui, app.options.model_background, Tokens::DARK.canvas, "modelBackground", changes, background_caption.id);
        ui.end_row();

        let paper_caption = Text::new(crate::tl!("Layout paper")).show(ui);
        color_row(ui, app.options.paper_background, Tokens::DARK.paper, "paperBackground", changes, paper_caption.id);
        ui.end_row();

        Text::new(crate::tl!("Drawing Window Colors")).show(ui);
        let button = Button::new(crate::tl!("Colors...")).show(ui);
        if button.clicked() {
            app.window_colors_open = true;
        }
        ui.data_mut(|d| d.insert_temp(egui::Id::unique(COLORS_BUTTON), button.response.id));
        ui.end_row();

        let crosshair_caption = Text::new(crate::tl!("Crosshair size")).show(ui);
        ui.horizontal(|ui| {
            let mut size = app.session.settings.cursorsize;
            let edit = SliderField::new(crate::tl!("Crosshair size"), Bind::bound(&mut size), 1.0..=100.0)
                .layout(SliderFieldLayout::Inline)
                .step(1.0)
                .short(true)
                .field_sizing(Sizing::Content)
                .unit("%")
                .show(ui)
                .edit;
            edit.response.labelled_by(crosshair_caption.id);
            if edit.events.landed().is_some() {
                changes.insert("CURSORSIZE".into(), json!(size));
            }
        });
        ui.end_row();

        let history_caption = Text::new(crate::tl!("Command line history")).show(ui);
        let edit = NumberField::named(crate::tl!("Command line history"), Bind::given(app.ui.history_lines as f64))
            .range(0.0..=crate::cmdline::MAX_LINES as f64)
            .whole_only(true)
            .max_decimals(0)
            .sizing(Sizing::Content)
            .show(ui)
            .edit;
        edit.response.labelled_by(history_caption.id);
        if let Some(value) = edit.events.landed() {
            changes.insert("historyLines".into(), json!(*value as usize));
        }
        ui.end_row();

        // Docked, the command line is as wide as the drawing.
        let docked = app.options.dock_command_line;
        let width_caption = Text::new(crate::tl!("Command line width")).enabled(!docked).show(ui);
        ui.horizontal(|ui| {
            let mut follows = app.ui.cmdline_width.is_none();
            let automatic = || app.cmd.area.map_or(*crate::cmdline::BAR_WIDTHS.start(), crate::cmdline::automatic_width).round();
            let width = app.ui.cmdline_width.unwrap_or_else(automatic);
            if Checkbox::new(Bind::bound(&mut follows)).label(crate::tl!("Automatic")).enabled(!docked).show(ui).response.changed() {
                let set = crate::cmdline::valid_width(width.into()).filter(|_| !follows);
                changes.insert("commandLineWidth".into(), json!(set));
            }
            let range = f64::from(*crate::cmdline::BAR_WIDTHS.start())..=f64::from(*crate::cmdline::BAR_WIDTHS.end());
            let edit = NumberField::named(crate::tl!("Command line width"), Bind::given(f64::from(width)))
                .range(range)
                .whole_only(true)
                .max_decimals(0)
                .sizing(Sizing::Content)
                .enabled(!docked && !follows)
                .show(ui)
                .edit;
            edit.response.labelled_by(width_caption.id);
            if let Some(value) = edit.events.landed()
                && !docked
                && !follows
            {
                changes.insert("commandLineWidth".into(), json!(*value as f32));
            }
        });
        ui.end_row();
    });
    ui.add_space(6.0);
    let mut dock = app.options.dock_command_line;
    if Checkbox::new(Bind::bound(&mut dock)).label(crate::tl!("Dock the command line below the drawing")).show(ui).response.changed() {
        changes.insert("dockCommandLine".into(), json!(dock));
    }
    hint(ui, crate::tl!("Turned off, it floats over the drawing. Drag its top edge to show more or fewer lines."));
    ui.add_space(6.0);
    let mut system_cursor = app.ui.system_cursor;
    if Checkbox::new(Bind::bound(&mut system_cursor))
        .label(crate::tl!("Keep the system cursor visible over the drawing area"))
        .show(ui)
        .response
        .changed()
    {
        changes.insert("systemCursor".into(), json!(system_cursor));
    }
    hint(ui, crate::tl!("Screen magnifiers, screen readers and recorders follow the system cursor."));
    // Only where the framework's title bar carries the window buttons (GNOME on Wayland); elsewhere
    // the desktop draws the frame. `CADCRAFT_TITLEBAR` overrides the setting, so it isn't offered then.
    if app.system_title_bar_applies() {
        ui.add_space(6.0);
        let mut system = app.ui.system_title_bar;
        if Checkbox::new(Bind::bound(&mut system)).label(crate::tl!("Use system title bar")).show(ui).response.changed() {
            changes.insert("systemTitleBar".into(), json!(system));
        }
        hint(
            ui,
            crate::tl!(
                "Show a basic title bar for the window buttons above CADCraft's own. GNOME doesn't draw title bars for apps, so this one doesn't follow its theme."
            ),
        );
    }
}

/// The id of the Colors... button (egui temp data), where the keyboard goes back when the window closes.
const COLORS_BUTTON: &str = "cc_options_colors_button";

/// Whether Drawing Window Colors still has to move the keyboard into itself (egui temp data).
const WINDOW_COLORS_FOCUS: &str = "cc_options_window_colors_focus";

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
/// the window when it was just `opened`. The first Escape left by the drawing or an overlay closes
/// the window: `overlay_before` is whether one was up before the Options dialog drew. Returns whether it
/// stays open.
fn window_colors(app: &CadApp, ctx: &egui::Context, opened: bool, overlay_before: bool, changes: &mut Map<String, Value>) -> bool {
    use craft::ui::runtime::focus::FocusRequest;
    let t = Tokens::get();
    let sel_id = egui::Id::unique(WINDOW_COLORS_SELECTED);
    let focus_id = egui::Id::unique(WINDOW_COLORS_FOCUS);
    let (mut ci, mut ei) = ctx.data(|d| d.get_temp::<(usize, usize)>(sel_id).unwrap_or((0, 0)));
    ci = ci.min(CONTEXTS.len() - 1);
    ei = ei.min(CONTEXTS[ci].1.len().saturating_sub(1));
    let shown = |key: &str| app.options.color(key).unwrap_or_else(|| element_default(app, key));
    // A Display picker may already have closed on Escape by the time the window is drawn.
    let mut close = !overlay_before && !crate::framework::overlay_open(app, ctx) && crate::framework::take_fresh_escape(ctx);
    // A sizing pass registers no focus stops: keep asking until a real pass has.
    let mut take_focus = opened || ctx.data(|d| d.get_temp::<bool>(focus_id).unwrap_or(false));
    let mut open = true;
    let dialog = Dialog::new(crate::tl!("Drawing Window Colors"))
        .opened(Bind::bound(&mut open))
        .resizable(true)
        .overlay(|layer| layer.size(vec2(596.0, 460.0)));
    crate::dialogs::placed_tool(ctx, egui::Id::unique("cc_window_colors"), dialog, |ui| {
        ui.set_width(576.0);
        let stop = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                Text::new(crate::tl!("Context:")).show(ui);
                egui::Frame::NONE.fill(t.field).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                    ui.set_width(160.0);
                    for (i, (name, _)) in CONTEXTS.iter().enumerate() {
                        let mut item = ToggleButton::new(crate::i18n::t(name), Bind::given(i == ci)).sizing(Sizing::Content);
                        if take_focus && stop && i == ci {
                            item = item.request_focus(FocusRequest::Take);
                            take_focus = false;
                        }
                        if item.show(ui).clicks > 0 && i != ci {
                            (ci, ei) = (i, 0);
                        }
                    }
                });
            });
            let elements = CONTEXTS[ci].1;
            ui.vertical(|ui| {
                ui.set_width(190.0);
                Text::new(crate::tl!("Interface element:")).show(ui);
                egui::Frame::NONE.fill(t.field).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                    ui.set_width(180.0);
                    for (i, (key, name)) in elements.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            ui.painter().rect_filled(r, 1.0, shown(key));
                            ui.painter().rect_stroke(r, 1.0, Stroke::new(1.0, t.border), egui::StrokeKind::Middle);
                            if ToggleButton::new(crate::i18n::t(name), Bind::given(i == ei)).sizing(Sizing::Content).show(ui).clicks > 0 {
                                ei = i;
                            }
                        });
                    }
                });
            });
            ui.vertical(|ui| {
                let caption = Text::new(crate::tl!("Color:")).show(ui);
                if let Some((key, _)) = elements.get(ei) {
                    color_row(ui, app.options.color(key), element_default(app, key), key, changes, caption.id);
                }
                ui.add_space(8.0);
                if Button::new(crate::tl!("Restore Element")).show(ui).clicked()
                    && let Some((key, _)) = elements.get(ei)
                {
                    changes.insert((*key).into(), Value::Null);
                }
                if Button::new(crate::tl!("Restore all contexts")).show(ui).clicked() {
                    for (key, _) in CONTEXTS.iter().flat_map(|(_, els)| els.iter()) {
                        changes.insert((*key).into(), Value::Null);
                    }
                }
            });
        });
        ui.add_space(6.0);
        let caption = Text::new(crate::tl!("Preview:")).show(ui);
        let (rect, image) = ui.allocate_exact_size(vec2(ui.available_width().max(560.0), 150.0), Sense::hover());
        ui.ctx().accesskit_node_builder(image.id, |node| node.set_role(egui::accesskit::Role::Image));
        image.labelled_by(caption.id);
        preview(ui.painter(), rect, ci, &shown);
        crate::dialogs::rule(ui);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Button::new(crate::tl!("Close")).show(ui).clicked() {
                    close = true;
                }
            });
        });
    });
    ctx.data_mut(|d| {
        d.insert_temp(sel_id, (ci, ei));
        d.insert_temp(focus_id, take_focus);
    });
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
        Text::new(crate::tl!("Model space")).show(ui);
        let mut fit = app.session.settings.zoom_on_open;
        if Checkbox::new(Bind::bound(&mut fit)).label(crate::tl!("Zoom to model extents on open")).show(ui).response.changed() {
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
    let caption = crate::dialogs::grid_cell(ui, crate::dialogs::grid_label(crate::tl!("Proxy objects of opened drawings")));
    let name = |v: u8| match v {
        1 => crate::tl!("Become ordinary objects"),
        2 => crate::tl!("Become blocks"),
        _ => crate::tl!("Stay as they were read"),
    };
    let current = app.session.settings.proxy_objects_import.min(2);
    let entries = (0..=2u8).map(|v| Entry::new(v, name(v))).collect::<Vec<_>>();
    let combo = crate::framework::select(crate::tl!("Proxy objects of opened drawings"), Bind::given(current), &entries)
        .id_salt("options_proxy_objects_import")
        .show(ui);
    combo.response.labelled_by(caption.id);
    if let Some(&value) = combo.events.committed().filter(|&&v| v != current) {
        changes.insert("PROXYOBJECTSIMPORT".into(), json!(value));
    }
}

fn save_format_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    Text::new(crate::tl!("Save new drawings as")).show(ui);
    let mut format = app.ui.save_format;
    RadioGroup::new(crate::tl!("Save new drawings as"), Bind::bound(&mut format)).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            Radio::new(crate::SaveFormat::Dxf).label(crate::tl!("DXF")).show(ui);
            Radio::new(crate::SaveFormat::Dwg).label(crate::tl!("DWG")).show(ui);
        });
    });
    if format != app.ui.save_format {
        changes.insert("saveFormat".into(), json!(format.as_str()));
    }
}

fn save_version_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    let version_caption = Text::new(crate::tl!("Default save version")).show(ui);
    let current = crate::SaveVersion::parse(&app.ui.save_version).unwrap_or_default();
    let entries = crate::SaveVersion::ALL.map(|v| Entry::new(v, v.year()));
    let version_combo = crate::framework::select(crate::tl!("Default save version"), Bind::given(current), &entries).show(ui);
    version_combo.response.labelled_by(version_caption.id);
    if let Some(&version) = version_combo.events.committed().filter(|&&v| v != current) {
        changes.insert("saveVersion".into(), json!(version.year()));
    }
}

fn units_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    Text::new(crate::tl!("Units of new drawings")).show(ui);
    let mut metric = app.session.settings.measureinit;
    RadioGroup::new(crate::tl!("Units of new drawings"), Bind::bound(&mut metric)).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            Radio::new(false).label(crate::tl!("Imperial (inches)")).show(ui);
            Radio::new(true).label(crate::tl!("Metric (millimetres)")).show(ui);
        });
    });
    if metric != app.session.settings.measureinit {
        changes.insert("MEASUREINIT".into(), json!(i32::from(metric)));
    }
}

fn autosave_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let minutes_caption = Text::new(crate::tl!("Automatic save every")).show(ui);
    let edit = NumberField::named(crate::tl!("Automatic save every"), Bind::given(f64::from(cadcraft_engine::autosave::savetime())))
        .range(0.0..=f64::from(cadcraft_engine::autosave::MAX_SAVETIME))
        .whole_only(true)
        .max_decimals(0)
        .sizing(Sizing::Content)
        .unit(crate::tl!("min"))
        .show(ui)
        .edit;
    edit.response.labelled_by(minutes_caption.id);
    if let Some(value) = edit.events.landed() {
        changes.insert("SAVETIME".into(), json!(*value as u32));
    }
}

/// ISAVEBAK: keep the previous file as `<name>.bak` when saving over a drawing.
fn backup_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    Text::new(crate::tl!("Backup copy")).show(ui);
    let mut bak = cadcraft_engine::autosave::isavebak();
    if Checkbox::new(Bind::bound(&mut bak)).label(crate::tl!("Create backup copy with each save")).show(ui).response.changed() {
        changes.insert("ISAVEBAK".into(), json!(i32::from(bak)));
    }
}

/// QNEWTEMPLATE: the drawing template New and the first drawing at startup start from.
fn template_row(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let label = Text::new(crate::tl!("Default template")).show(ui);
    // Edited as text; the setting changes when the field loses focus, like the autosave folder.
    let id = egui::Id::unique("cc_options_qnewtemplate");
    let current = app.session.settings.qnewtemplate.clone();
    let r = TextField::new(crate::tl!("Default template"), Bind::given(current.clone())).id(id).width_chars(38).limit(None).submits().show(ui);
    r.response.labelled_by(label.id);
    if let Some(path) = r.events.committed()
        && path.trim() != current
    {
        changes.insert("QNEWTEMPLATE".into(), json!(path.trim()));
    }
}

fn savefile_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let savefile_label = crate::dialogs::grid_cell(ui, crate::dialogs::grid_label(crate::tl!("Automatic save file location")));
    // Edited as text; the folder changes when the field loses focus.
    let id = egui::Id::unique("cc_options_savefilepath");
    let current = cadcraft_engine::autosave::savefilepath();
    let r = TextField::new(crate::tl!("Automatic save file location"), Bind::given(current.clone()))
        .id(id)
        .width_chars(38)
        .limit(None)
        .submits()
        .show(ui);
    r.response.labelled_by(savefile_label.id);
    if let Some(path) = r.events.committed()
        && path.trim() != current
    {
        changes.insert("SAVEFILEPATH".into(), json!(path.trim()));
    }
}

/// Drafting tab: object-snap marker size and aperture previews plus the Drafting Settings entry; edits accumulate in `changes` and the entry may request a command through `start`.
fn drafting(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>, start: &mut Option<&'static str>) {
    let t = Tokens::get();
    grid(ui, "options_drafting", |ui| {
        let marker_caption = Text::new(crate::tl!("Object snap marker size")).show(ui);
        ui.horizontal(|ui| {
            let (min, max) = super::SNAP_MARKER_SIZES.into_inner();
            let mut size = f64::from(app.options.snap_marker_size);
            let edit = SliderField::new(crate::tl!("Object snap marker size"), Bind::bound(&mut size), f64::from(min)..=f64::from(max))
                .layout(SliderFieldLayout::Inline)
                .step(1.0)
                .short(true)
                .field_sizing(Sizing::Content)
                .show(ui)
                .edit;
            edit.response.labelled_by(marker_caption.id);
            if edit.events.landed().is_some() {
                changes.insert("snapMarkerSize".into(), json!(size));
            }
            preview_square(ui, size as f32, t.snap);
        });
        ui.end_row();

        let aperture_caption = Text::new(crate::tl!("Object snap aperture")).show(ui);
        ui.horizontal(|ui| {
            let mut aperture = app.session.settings.aperture;
            let edit = SliderField::new(crate::tl!("Object snap aperture"), Bind::bound(&mut aperture), 1.0..=50.0)
                .layout(SliderFieldLayout::Inline)
                .step(1.0)
                .short(true)
                .field_sizing(Sizing::Content)
                .unit("px")
                .show(ui)
                .edit;
            edit.response.labelled_by(aperture_caption.id);
            if edit.events.landed().is_some() {
                changes.insert("APERTURE".into(), json!(aperture));
            }
            preview_square(ui, aperture as f32, t.crosshair);
        });
        ui.end_row();
    });
    hint(ui, crate::tl!("The aperture is how near the cursor must come to a point for an object snap to find it."));
    ui.add_space(8.0);
    Row::new().show(ui, |ui, _| {
        Text::new(crate::tl!("Snap, grid, polar tracking and Dynamic Input:")).show(ui);
        if Button::new(crate::tl!("Drafting Settings...")).show(ui).clicked() {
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
            let edit = SliderField::new(crate::tl!("Pickbox size"), Bind::bound(&mut pickbox), 0.0..=50.0)
                .layout(SliderFieldLayout::Inline)
                .step(1.0)
                .short(true)
                .field_sizing(Sizing::Content)
                .unit("px")
                .show(ui)
                .edit;
            edit.response.labelled_by(pickbox_caption.id);
            if edit.events.landed().is_some() {
                changes.insert("PICKBOX".into(), json!(pickbox));
            }
            preview_square(ui, (pickbox * 3.0) as f32, t.crosshair);
        });
        left.add_space(8.0);
        heading(left, crate::tl!("Selection modes"));
        let mut pickfirst = st.pickfirst;
        if Checkbox::new(Bind::bound(&mut pickfirst)).label(crate::tl!("Select objects first, then choose a command")).show(left).response.changed() {
            changes.insert("PICKFIRST".into(), json!(i32::from(pickfirst)));
        }
        let mut shift_adds = !st.pickadd;
        if Checkbox::new(Bind::bound(&mut shift_adds)).label(crate::tl!("Hold Shift to add to the selection")).show(left).response.changed() {
            changes.insert("PICKADD".into(), json!(i32::from(!shift_adds)));
        }
        let mut grouping = st.pickstyle & 1 != 0;
        let mut two_clicks = !st.pickdrag;
        if Checkbox::new(Bind::bound(&mut two_clicks))
            .label(crate::tl!("Select using two clicks only"))
            .show(left)
            .response
            .on_hover_text(crate::tl!("Define each corner of the selection window with a separate click."))
            .changed()
        {
            changes.insert("PICKDRAG".into(), json!(if two_clicks { 0 } else { 2 }));
        }
        let mut deselects = st.pickdeselect;
        if Checkbox::new(Bind::bound(&mut deselects))
            .label(crate::tl!("Click empty space to clear the selection"))
            .show(left)
            .response
            .on_hover_text(crate::tl!("Turned off, the click starts a selection window and keeps what is selected."))
            .changed()
        {
            changes.insert("PICKDESELECT".into(), json!(i32::from(deselects)));
        }
        if Checkbox::new(Bind::bound(&mut grouping)).label(crate::tl!("Object grouping")).show(left).response.changed() {
            changes.insert("PICKSTYLE".into(), json!((st.pickstyle & !1) | u8::from(grouping)));
        }
        let mut qp = st.qpmode;
        if Checkbox::new(Bind::bound(&mut qp)).label(crate::tl!("Show Quick Properties for selected objects")).show(left).response.changed() {
            changes.insert("QPMODE".into(), json!(i32::from(qp)));
        }
        left.add_space(4.0);
        let selection_caption = Text::new(crate::tl!("Selection effect color")).show(left);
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
            let edit = SliderField::new(crate::tl!("Grip size"), Bind::bound(&mut grip), 1.0..=20.0)
                .layout(SliderFieldLayout::Inline)
                .step(1.0)
                .short(true)
                .field_sizing(Sizing::Content)
                .unit("px")
                .show(ui)
                .edit;
            edit.response.labelled_by(grip_caption.id);
            if edit.events.landed().is_some() {
                changes.insert("GRIPSIZE".into(), json!(grip));
            }
            preview_square(ui, (grip * 2.0) as f32, t.grip);
        });
        right.add_space(8.0);
        heading(right, crate::tl!("Grips"));
        let mut grips = st.grips > 0;
        if Checkbox::new(Bind::bound(&mut grips)).label(crate::tl!("Show grips")).show(right).response.changed() {
            changes.insert("GRIPS".into(), json!(u8::from(grips)));
        }
        right.horizontal(|ui| {
            let field = NumberField::named(crate::tl!("Object selection limit for display of grips"), Bind::given(f64::from(st.gripobjlimit)))
                .range(0.0..=32_767.0)
                .whole_only(true)
                .max_decimals(0)
                .sizing(Sizing::Content)
                .enabled(st.grips > 0)
                .show(ui)
                .edit;
            let caption = Text::new(crate::tl!("Object selection limit for display of grips")).show(ui);
            field.response.labelled_by(caption.id);
            if let Some(value) = field.events.landed() {
                changes.insert("GRIPOBJLIMIT".into(), json!(*value as u32));
            }
        });
        right.add_space(8.0);
        heading(right, crate::tl!("Preview"));
        Text::new(crate::tl!("Selection preview")).show(right);
        let (mut asking, mut idle) = (st.selectionpreview & 2 != 0, st.selectionpreview & 1 != 0);
        let a = Checkbox::new(Bind::bound(&mut asking)).label(crate::tl!("When a command is active")).show(right).response.changed();
        let b = Checkbox::new(Bind::bound(&mut idle)).label(crate::tl!("When no command is active")).show(right).response.changed();
        if a || b {
            changes.insert("SELECTIONPREVIEW".into(), json!(u8::from(idle) | (u8::from(asking) << 1)));
        }
        let mut details = app.options.hover_details;
        if Checkbox::new(Bind::bound(&mut details))
            .label(crate::tl!("Show object details when the cursor rests on an object"))
            .show(right)
            .response
            .changed()
        {
            changes.insert("hoverDetails".into(), json!(details));
        }
        if Button::new(crate::tl!("Visual Effect Settings...")).show(right).clicked() {
            effects = true;
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(VISUAL_EFFECTS), effects));
}

/// Whether the Visual Effect Settings window is open (egui temp data).
const VISUAL_EFFECTS: &str = "cc_options_visual_effects";

/// Strong (bold) label for section headings in the Options Selection tab and the Visual Effect Settings window.
fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    Text::new(text.to_string()).role(TypeRole::BodyStrong).show(ui)
}

/// Visual Effect Settings: how the object under the cursor is highlighted (PREVIEWEFFECT: Dash,
/// Thicken or Both, as AutoCAD offers it) and how selected objects are (SELECTIONEFFECT: dashed
/// or redrawn in the selection colour), the selection area (window and crossing fills) and the
/// objects the cursor never highlights (PREVIEWFILTER). Changes apply at once, as on the Options
/// tabs.
fn visual_effects(ctx: &egui::Context, st: &cadcraft_engine::Settings, open: &mut bool, changes: &mut Map<String, Value>) {
    let mut close = false;
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("cc_visual_effects"),
        Dialog::new(crate::tl!("Visual Effect Settings")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(424.0, 370.0))),
        |ui| {
            ui.columns(2, |cols| {
                let [left, right] = cols else { return };
                heading(left, crate::tl!("Selection Preview Effect"));
                let mut effect = st.previeweffect;
                RadioGroup::new(crate::tl!("Selection Preview Effect"), Bind::bound(&mut effect)).show(left, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        for (v, label) in [(0u8, crate::tl!("Dash")), (1, crate::tl!("Thicken")), (2, crate::tl!("Both"))] {
                            Radio::new(v).label(label).show(ui);
                        }
                    });
                });
                if effect != st.previeweffect {
                    changes.insert("PREVIEWEFFECT".into(), json!(effect));
                }
                heading(left, crate::tl!("Selected Objects Effect"));
                let mut effect = st.selectioneffect;
                RadioGroup::new(crate::tl!("Selected Objects Effect"), Bind::bound(&mut effect)).show(left, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        for (v, label) in [(0u8, crate::tl!("Dashed")), (1, crate::tl!("Selection color"))] {
                            Radio::new(v).label(label).show(ui);
                        }
                    });
                });
                if effect != st.selectioneffect {
                    changes.insert("SELECTIONEFFECT".into(), json!(effect));
                }
                left.add_space(6.0);
                heading(left, crate::tl!("Selection Area Effect"));
                let mut area = st.selectionarea;
                if Checkbox::new(Bind::bound(&mut area)).label(crate::tl!("Indicate selection area")).show(left).response.changed() {
                    changes.insert("SELECTIONAREA".into(), json!(i32::from(area)));
                }
                left.add_enabled_ui(st.selectionarea, |ui| {
                    let window_caption = Text::new(crate::tl!("Window selection color:")).show(ui);
                    aci_row(ui, st.windowareacolor, "WINDOWAREACOLOR", changes, window_caption.id);
                    let crossing_caption = Text::new(crate::tl!("Crossing selection color:")).show(ui);
                    aci_row(ui, st.crossingareacolor, "CROSSINGAREACOLOR", changes, crossing_caption.id);
                    let opacity_caption = Text::new(crate::tl!("Selection area opacity:")).show(ui);
                    ui.horizontal(|ui| {
                        let mut opacity = f64::from(st.selectionareaopacity);
                        let edit = SliderField::new(crate::tl!("Selection area opacity:"), Bind::bound(&mut opacity), 0.0..=100.0)
                            .layout(SliderFieldLayout::Inline)
                            .step(1.0)
                            .short(true)
                            .field_sizing(Sizing::Content)
                            .unit("%")
                            .show(ui)
                            .edit;
                        edit.response.labelled_by(opacity_caption.id);
                        if edit.events.landed().is_some() {
                            changes.insert("SELECTIONAREAOPACITY".into(), json!(opacity as u8));
                        }
                    });
                });

                heading(right, crate::tl!("Selection Preview Filter"));
                Text::new(crate::tl!("Exclude:")).show(right);
                for (bit, label) in [
                    (1u8, crate::tl!("Objects on locked layers")),
                    (2, crate::tl!("Xrefs")),
                    (4, crate::tl!("Tables")),
                    (32, crate::tl!("Groups")),
                    (8, crate::tl!("Multiline text")),
                    (16, crate::tl!("Hatches")),
                ] {
                    let mut on = st.previewfilter & bit != 0;
                    if Checkbox::new(Bind::bound(&mut on)).label(label.to_string()).show(right).response.changed() {
                        changes.insert("PREVIEWFILTER".into(), json!(if on { st.previewfilter | bit } else { st.previewfilter & !bit }));
                    }
                }
            });
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Button::new(crate::tl!("Close")).show(ui).clicked() {
                        close = true;
                    }
                });
            });
        },
    );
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
        Text::new(crate::tl!("Color")).show(ui);
        let edit = NumberField::named(crate::tl!("Color"), Bind::given(f64::from(current)))
            .range(1.0..=255.0)
            .whole_only(true)
            .max_decimals(0)
            .sizing(Sizing::Content)
            .show(ui)
            .edit;
        edit.response.labelled_by(label);
        if let Some(v) = edit.events.landed() {
            changes.insert(key.into(), json!(*v as u8));
        }
    });
}

/// Preferences tab: interface language, largest-array limit, wheel zoom speed and direction, time-sensitive right-click and the Right-Click Customization window; edits accumulate in `changes`.
fn preferences(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let mut right_click = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(RIGHT_CLICK)).unwrap_or(false));
    grid(ui, "options_preferences", |ui| {
        let language_caption = Text::new(crate::tl!("Interface language")).show(ui);
        let current = app.ui.interface_language;
        let entries = crate::i18n::Preference::for_picker().into_iter().map(|p| Entry::new(p, p.name())).collect::<Vec<_>>();
        let language_combo = crate::framework::select(crate::tl!("Interface language"), Bind::given(current), &entries).show(ui);
        language_combo.response.labelled_by(language_caption.id);
        if let Some(&lang) = language_combo.events.committed().filter(|&&l| l != current) {
            changes.insert("interfaceLanguage".into(), json!(lang.code()));
        }
        ui.end_row();

        let array_caption = Text::new(crate::tl!("Largest array")).show(ui);
        let edit = NumberField::named(crate::tl!("Largest array"), Bind::given(app.session.settings.maxarray as f64))
            .range(100.0..=10_000_000.0)
            .whole_only(true)
            .max_decimals(0)
            .sizing(Sizing::Content)
            .step(1000.0)
            .scrub_step(1000.0)
            .step_keeps_decimals()
            .unit(crate::tl!("objects"))
            .show(ui)
            .edit;
        edit.response.labelled_by(array_caption.id);
        if let Some(value) = edit.events.landed() {
            changes.insert("MAXARRAY".into(), json!(*value as u64));
        }
        ui.end_row();
    });
    if let Some(warning) = app.japanese_font_warning() {
        hint(ui, warning);
    }
    hint(ui, crate::tl!("An array that would create more objects than this is refused."));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let speed_caption = Text::new(crate::tl!("Mouse wheel zoom speed")).show(ui);
        let mut factor = f64::from(app.session.settings.zoomfactor);
        let edit = SliderField::new(crate::tl!("Mouse wheel zoom speed"), Bind::bound(&mut factor), 3.0..=100.0)
            .layout(SliderFieldLayout::Inline)
            .step(1.0)
            .short(true)
            .field_sizing(Sizing::Content)
            .unit("%")
            .show(ui)
            .edit;
        edit.response.labelled_by(speed_caption.id);
        if edit.events.landed().is_some() {
            changes.insert("ZOOMFACTOR".into(), json!(factor.round() as u32));
        }
    });
    hint(ui, crate::tl!("How much one notch of the mouse wheel zooms."));
    let mut reverse = app.session.settings.zoomwheel;
    if Checkbox::new(Bind::bound(&mut reverse)).label(crate::tl!("Reverse wheel zoom direction")).show(ui).response.changed() {
        changes.insert("ZOOMWHEEL".into(), json!(i32::from(reverse)));
    }
    ui.add_space(6.0);
    let mut timed = app.options.time_sensitive_right_click;
    if Checkbox::new(Bind::bound(&mut timed))
        .label(crate::tl!("Time-sensitive right-click: a quick click is Enter, holding opens the menu"))
        .show(ui)
        .response
        .changed()
    {
        changes.insert("timeSensitiveRightClick".into(), json!(timed));
    }
    hint(ui, crate::tl!("Turned off, a right-click while a command runs does what Right-Click Customization sets for Command mode."));
    if Button::new(crate::tl!("Right-Click Customization...")).show(ui).clicked() {
        right_click = true;
    }
    // Only macOS tells a finger scroll from a wheel.
    if cfg!(target_os = "macos") {
        ui.add_space(6.0);
        let mut zooms = app.options.trackpad_zooms;
        if Checkbox::new(Bind::bound(&mut zooms)).label(crate::tl!("Scrolling on a trackpad or touch mouse zooms")).show(ui).response.changed() {
            changes.insert("trackpadZooms".into(), json!(zooms));
        }
        hint(ui, crate::tl!("Turned off, it pans the drawing. Turned on, hold Shift to pan. It does not change how turning a mouse wheel zooms."));
    }
    // The web build is always the latest: there is nothing to check for there.
    if !cfg!(target_arch = "wasm32") {
        ui.add_space(6.0);
        let mut check = app.options.check_updates_at_start;
        if Checkbox::new(Bind::bound(&mut check)).label(crate::tl!("Check for updates when CADCraft starts")).show(ui).response.changed() {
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
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("cc_right_click"),
        Dialog::new(crate::tl!("Right-Click Customization"))
            .opened(Bind::bound(open))
            .resizable(true)
            .overlay(|layer| layer.size(vec2(480.0, 540.0))),
        |ui| {
            ui.set_width(460.0);
            let mut timed = o.time_sensitive_right_click;
            if Checkbox::new(Bind::bound(&mut timed)).label(crate::tl!("Turn on time-sensitive right-click")).show(ui).response.changed() {
                changes.insert("timeSensitiveRightClick".into(), json!(timed));
            }
            ui.add_enabled_ui(o.time_sensitive_right_click, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    let caption = Text::new(crate::tl!("Longer click duration:")).show(ui);
                    let (min, max) = super::RIGHT_CLICK_DURATIONS.into_inner();
                    let edit = NumberField::named(crate::tl!("Longer click duration:"), Bind::given(f64::from(o.right_click_hold_ms)))
                        .range(f64::from(min)..=f64::from(max))
                        .whole_only(true)
                        .max_decimals(0)
                        .sizing(Sizing::Content)
                        .step(10.0)
                        .scrub_step(10.0)
                        .step_keeps_decimals()
                        .show(ui)
                        .edit;
                    edit.response.labelled_by(caption.id);
                    if let Some(value) = edit.events.landed() {
                        changes.insert("rightClickDuration".into(), json!(*value as u32));
                    }
                    Text::new(crate::tl!("milliseconds")).show(ui);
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
                        let mut mode = current;
                        RadioGroup::new(title, Bind::bound(&mut mode)).id_salt(key).show(ui, |ui, _| {
                            Radio::new(IdleClick::Repeat).label(crate::tl!("Repeat last command")).show(ui);
                            Radio::new(IdleClick::Menu).label(crate::tl!("Shortcut Menu")).show(ui);
                        });
                        if mode != current {
                            changes.insert(key.into(), json!(mode.as_str()));
                        }
                    });
                }
            });
            ui.add_enabled_ui(!o.time_sensitive_right_click, |ui| {
                heading(ui, crate::tl!("Command Mode"));
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    hint(ui, crate::tl!("While a command runs:"));
                    let mut mode = o.right_click_command;
                    RadioGroup::new(crate::tl!("Command Mode"), Bind::bound(&mut mode)).show(ui, |ui, _| {
                        Radio::new(CommandClick::Enter).label(crate::tl!("ENTER")).show(ui);
                        Radio::new(CommandClick::Menu).label(crate::tl!("Shortcut Menu: always enabled")).show(ui);
                        Radio::new(CommandClick::MenuWithOptions)
                            .label(crate::tl!("Shortcut Menu: enabled when command options are present"))
                            .show(ui);
                    });
                    if mode != o.right_click_command {
                        changes.insert("rightClickCommand".into(), json!(mode.as_str()));
                    }
                });
            });
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Button::new(crate::tl!("Close")).show(ui).clicked() {
                        close = true;
                    }
                });
            });
        },
    );
    if close {
        *open = false;
    }
}

/// Profiles tab: where the preferences are kept, Reset to Defaults and Copy as JSON; edits
/// accumulate in `changes`.
fn profiles(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    Text::new(crate::tl!(
        "CADCraft keeps these preferences, object snap modes and drafting toggles for your user account and restores them when it starts."
    ))
    .show(ui);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if Button::new(crate::tl!("Reset to Defaults")).show(ui).clicked() {
            changes.insert("reset".into(), json!(true));
        }
        if Button::new(crate::tl!("Copy as JSON")).show(ui).clicked() {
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
