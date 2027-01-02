//! Window chrome: title and tool bar, file tabs, status bar and the Start page.

use craft::behavior::fit::{FitItem, FitKeep};
use craft::behavior::{IconId, Proposal};
use craft::theme::{ControlSize, Variant, variant::Tone};
use craft::ui::buttons::{Button, IconButton, PressFocus};
use craft::ui::contract::{PopupKind, Props as _, SetPosition, Show as _, ShowContainer as _, Trigger, clicked};
use craft::ui::display::{Divider, Elide, Icon as DisplayIcon, Shade, Text};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::pickers::{Select, SelectLook};
use craft::ui::primitives::{HAlign, IconSpec};
use craft::ui::style::TypeRole;
use craft::ui::tabs::{Tab, TabKind};
use egui::{Rect, Sense, Stroke, pos2, vec2};
use serde_json::json;

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

pub mod annoscale;

const TOOLBAR: &[&[(Icon, &str, &str, Option<&str>)]] = &[
    &[
        (Icon::New, "new", "New Drawing", Some("Cmd+N")),
        (Icon::Open, "open", "Open", Some("Cmd+O")),
        (Icon::Save, "qsave", "Save", Some("Cmd+S")),
        (Icon::SaveAs, "saveas", "Save As", None),
    ],
    &[(Icon::Undo, "u", "Undo", Some("Cmd+Z")), (Icon::Redo, "redo", "Redo", Some("Cmd+Shift+Z"))],
    &[
        (Icon::Plot, "plot", "Print", None),
        (Icon::Publish, "publish", "Batch Publish", None),
        (Icon::PageSetup, "pagesetup", "Page Setup Manager", None),
        (Icon::Preview, "preview", "Plot Preview", None),
    ],
    &[
        (Icon::Import, "import", "Import", None),
        (Icon::Export, "export", "Export", None),
        (Icon::Attach, "attach", "Attach", None),
        (Icon::Share, "share", "Share", None),
    ],
    &[(Icon::ZoomWindow, "zoom.window", "Zoom Window", None), (Icon::Pan, "pan", "Pan", None), (Icon::Orbit, "3dorbit", "Orbit", None)],
    &[
        (Icon::ZoomExtents, "zoom.extents", "Zoom Extents", None),
        (Icon::Properties, "ui.toggle.palettes", "Properties", None),
        (Icon::Layers, "ui.dialog.layers", "Layer Properties Manager", None),
        (Icon::Blocks, "ui.dialog.blocks", "Blocks", None),
    ],
    &[
        (Icon::Measure, "dist", "Measure Distance", None),
        (Icon::List, "list", "List", None),
        (Icon::Area, "area", "Area", None),
        (Icon::ParallelCheck, "parallel.check", "Check Parallel", None),
    ],
    &[(Icon::Help, "ui.dialog.about", "Help", None)],
];

/// Height of the macOS integrated title row (#161): the standard 28 pt title-bar band AppKit centres the traffic
/// lights in.
const MAC_TITLE_BAR: f32 = 28.0;
/// Height of the framework's title bar where it carries the window buttons (GNOME on Wayland, [`crate::title_bar`]):
/// the framework theme's `size.bar.title`.
const INTEGRATED_TITLE_BAR: f32 = 38.0;
/// The width of the toolbar's More button.
const MORE_WIDTH: f32 = 30.0;

/// Width the Tool Bar leaves free at the right for the Options button.
const OPTIONS_BUTTON_RESERVE: f32 = 40.0;
/// The Options button's side.
const OPTIONS_BUTTON_SIZE: f32 = 26.0;

/// The Options button: a gear in the top right corner of the window that opens the Options
/// dialog. It is drawn every frame, whatever the Tool Bar, menu bar, status bar, palettes or
/// start page show, and nothing turns it off, so the preferences are always one click away. It
/// sits above the panels (its own foreground area) and under dialogs' windows only by order.
pub fn options_button(app: &mut CadApp, ctx: &egui::Context) {
    // On macOS the window buttons are at the left of the title row, so the gear sits in it. Where
    // the framework draws the title row with Close at its right end (GNOME on Wayland), it goes below.
    let top = options_button_top(app, ctx);
    let mut clicked = false;
    egui::Area::new(egui::Id::unique("cc_options_button")).order(egui::Order::Foreground).anchor(egui::Align2::RIGHT_TOP, vec2(-8.0, top)).show(
        ctx,
        |ui| {
            let resp = icons::button(ui, Icon::Gear, OPTIONS_BUTTON_SIZE, "Options", false);
            icons::describe_control(ui, &resp, "Options", None, false);
            let mac = ctx.os().is_mac();
            let tip = format!("{} ({})", crate::i18n::t("Options"), if mac { "⌘," } else { "OPTIONS" });
            clicked = resp.on_hover_text(tip).clicked();
        },
    );
    if clicked {
        app.start("options");
    }
}

/// Distance from the window's top edge to the Options button.
fn options_button_top(app: &CadApp, ctx: &egui::Context) -> f32 {
    let title_h = title_height(app, ctx);
    if ctx.os().is_mac() && title_h > 0.0 { (MAC_TITLE_BAR - OPTIONS_BUTTON_SIZE) / 2.0 } else { title_h + 4.0 }
}

/// Width a row spanning `bar` leaves free at its right end for the Options button: [`OPTIONS_BUTTON_RESERVE`] where the
/// button lies over the row (the Tool Bar row, or the next one down when the Tool Bar is hidden), else 0. The button is a
/// foreground area that takes clicks before the row under it.
fn options_button_reserve(app: &CadApp, ctx: &egui::Context, bar: Rect) -> f32 {
    let content = ctx.content_rect();
    let top = options_button_top(app, ctx);
    let button =
        Rect::from_min_size(pos2(content.right() - 8.0 - OPTIONS_BUTTON_SIZE, content.top() + top), vec2(OPTIONS_BUTTON_SIZE, OPTIONS_BUTTON_SIZE));
    if button.intersects(bar) { OPTIONS_BUTTON_RESERVE } else { 0.0 }
}

/// The height of the title row the app draws itself: 0 where the desktop draws the window's frame.
fn title_height(app: &CadApp, ctx: &egui::Context) -> f32 {
    // In full screen the framework's bar shows no window buttons, so the row goes too; the macOS row is unchanged.
    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    match (app.integrated_titlebar, ctx.os().is_mac()) {
        (false, _) => 0.0,
        (true, true) => MAC_TITLE_BAR,
        (true, false) if fullscreen => 0.0,
        (true, false) => INTEGRATED_TITLE_BAR,
    }
}

/// Title row (with the integrated macOS title bar, or the framework's title bar with the window buttons where the
/// desktop leaves the frame to the app) and the Tool Bar.
pub fn title_and_toolbar(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let mac = ui.ctx().os().is_mac();
    let title_h = title_height(app, ui.ctx());
    let tb_h = if app.ui.show_toolbar { 34.0 } else { 0.0 };
    egui::Panel::top("cc_title_toolbar").exact_size(title_h + tb_h).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let r = ui.max_rect();
        // With the in-window menu bar hidden, a right-click on this strip offers to bring it back
        // (Alt on its own does too). The title bar and the tool buttons take their own clicks. Not
        // focusable, so Tab still starts at the first tool button.
        if !app.native_menus && !app.ui.in_window_menu {
            let restore = ui.interact(r, ui.scope_id().with("restore_menu_bar"), Sense::CLICK);
            crate::framework::context_menu(ui, crate::tl!("Menu bar"), &restore, "restore_menu_bar", |ui| {
                if MenuItem::new(crate::tl!("Show Menu Bar")).show(ui).ran {
                    app.ui.in_window_menu = true;
                }
            });
        }
        if title_h > 0.0 {
            // The window's title bar: its free area moves the window and follows the system's double-click setting.
            let title = match app.session.state() {
                Ok(st) if !app.ui.start_tab => format!("CADCraft      {}{}", st.title, if st.title.contains('.') { "" } else { ".dwg" }),
                _ => format!("CADCraft      {}", crate::tl!("Start")),
            };
            let row = Rect::from_min_size(r.min, vec2(r.width(), title_h));
            ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
                let bar = craft::ui::shell::TitleBar::new().show_titled(ui, craft::ui::shell::Title::new(title), |_, _| {}, |_, _| {});
                if bar.close_requested {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        }
        if tb_h > 0.0 {
            let row = Rect::from_min_size(pos2(r.left(), r.top() + title_h), vec2(r.width(), tb_h));
            let mut x = r.left() + if app.integrated_titlebar && mac { 120.0 } else { 12.0 };
            let size = 26.0;
            let mut clicked = None;
            let widths: Vec<_> = TOOLBAR.iter().map(|group| group.len() as f32 * (size + 6.0) - 6.0).collect();
            let available = (row.right() - 12.0 - OPTIONS_BUTTON_RESERVE - x).max(0.0);
            let items: Vec<_> = widths.iter().enumerate().map(|(i, w)| FitItem::new(*w, i as u16, FitKeep::Free)).collect();
            let fit = craft::behavior::fit::fit_items(&items, available, 24.0, 24.0, MORE_WIDTH);
            if !fit.overflow.is_empty() && available < MORE_WIDTH {
                // Very small windows still expose the complete command row by scrolling.
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(Rect::from_min_max(row.min + vec2(4.0, 0.0), row.max - vec2(4.0 + OPTIONS_BUTTON_RESERVE, 0.0))),
                    |ui| {
                        egui::ScrollArea::horizontal().id_salt("toolbar_small").show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for group in TOOLBAR {
                                    for (icon, cmd, tip, _) in *group {
                                        if icons::button(ui, *icon, size, tip, false).clicked() {
                                            clicked = Some(*cmd);
                                        }
                                    }
                                    ui.add_space(18.0);
                                }
                            });
                        });
                    },
                );
                if let Some(command) = clicked {
                    app.start(command);
                }
                return;
            }
            for index in &fit.shown {
                let Some(group) = TOOLBAR.get(*index) else { continue };
                for (icon, cmd, label, shortcut) in group.iter() {
                    let br = Rect::from_min_size(pos2(x, row.center().y - size / 2.0), vec2(size, size));
                    let tip = match shortcut {
                        Some(sc) => format!("{} ({})", crate::i18n::t(label), crate::menus::shortcut_label(sc, mac)),
                        None => crate::i18n::t(label).to_string(),
                    };
                    if icons::button_at(ui, ui.scope_id().with(("tb", *cmd)), br, *icon, &tip, None).clicked() {
                        clicked = Some(*cmd);
                    }
                    x += size + 6.0;
                }
                x += 18.0;
            }
            if !fit.overflow.is_empty() {
                let br = Rect::from_min_size(pos2(x, row.center().y - size / 2.0), vec2(MORE_WIDTH, size));
                let label = crate::tl!("More toolbar commands");
                let more = IconButton::new(IconId::new("more"))
                    .id_salt("toolbar_more")
                    .label(label)
                    .press_focus(PressFocus::Keep)
                    .popup(PopupKind::Menu)
                    .show_at(ui, br);
                crate::control::record_widget(ui, &more.response, label, "button", None);
                Menu::new(label).id_salt("toolbar_overflow").opened_by(&more, Trigger::Click).show(ui, |ui, _| {
                    for (position, index) in fit.overflow.iter().enumerate() {
                        let Some(group) = TOOLBAR.get(*index) else { continue };
                        if position > 0 {
                            Divider::horizontal().show(ui);
                        }
                        for (_, command, label, _) in *group {
                            let translated = crate::i18n::t(label);
                            let item = MenuItem::new(translated).id_salt(*command).show(ui);
                            crate::control::record_widget(ui, &item.response, translated, "button", None);
                            if item.ran {
                                clicked = Some(*command);
                            }
                        }
                    }
                });
            }
            if let Some(c) = clicked {
                app.start(c);
            }
        }
    });
}

/// File tabs: switcher, "+", Start, open drawings.
pub fn file_tabs(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    egui::Panel::top("cc_file_tabs").exact_size(26.0).frame(egui::Frame::NONE.fill(t.chrome_dark)).show(ui, |ui| {
        let r = ui.max_rect();
        let mut x = r.left() + 4.0;
        let ib = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(18.0, 18.0));
        DisplayIcon::new(IconSpec::glyph(&Icon::Switcher)).id_salt("switcher").show_at(ui, ib.shrink(1.0));
        x += 24.0;
        let plus = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(18.0, 18.0));
        if icons::button_at(ui, ui.scope_id().with("tab+"), plus, Icon::Plus, crate::tl!("New Drawing"), None).clicked() {
            app.start("new");
            app.ui.start_tab = false;
        }
        x += 24.0;
        // `label` is the drawing's name; `dirty` adds the unsaved-changes mark, kept visible when a
        // long name is cut short.
        let tab = |ui: &mut egui::Ui,
                   x: f32,
                   label: &str,
                   dirty: bool,
                   active: bool,
                   closable: bool,
                   w: f32,
                   id: egui::Id|
         -> (bool, bool, egui::Response) {
            let tr = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height()));
            let resp = ui.interact(tr, id, Sense::click());
            // The close button takes the tab's hover, so `resp.hovered()` would make the tab and
            // its X flicker while the pointer is on the X.
            let hovered = ui.rect_contains_pointer(tr);
            ui.painter().rect_filled(
                tr,
                0.0,
                if active {
                    t.tab_active
                } else if hovered {
                    t.chrome
                } else {
                    t.chrome_dark
                },
            );
            // The name ends in "…" when it doesn't fit before the close button (#513).
            let color = if active { t.text } else { t.text_dim };
            let mark = if dirty { "*" } else { "" };
            let text_w = (w - 8.0 - if closable { 24.0 } else { 8.0 }).max(0.0);
            let mark_w = ui.painter().layout_no_wrap(mark.to_string(), crate::theme::body(), color).size().x;
            let (galley, cut) = elided(ui.painter(), label, crate::theme::body(), color, text_w - mark_w);
            let pos = pos2(tr.left() + 8.0, tr.center().y - galley.size().y / 2.0);
            let name_w = galley.size().x;
            ui.painter().galley(pos, galley, color);
            if dirty {
                ui.painter().text(pos2(pos.x + name_w, tr.center().y), egui::Align2::LEFT_CENTER, mark, crate::theme::body(), color);
            }
            let resp = if cut { resp.on_hover_text(format!("{label}{mark}")) } else { resp };
            let mut close = false;
            if closable && (active || hovered) {
                let cr = Rect::from_center_size(pos2(tr.right() - 11.0, tr.center().y), vec2(12.0, 12.0));
                let cresp = ui.interact(cr, id.with("x"), Sense::click());
                icons::paint(ui.painter(), cr, Icon::Close, false);
                icons::describe_control(ui, &cresp, &format!("Close {label}"), None, false);
                close = cresp.clicked();
            }
            icons::describe_control(ui, &resp, label, Some(active), true);
            ui.painter().vline(tr.right(), tr.y_range(), Stroke::new(1.0, t.border));
            (resp.clicked(), close, resp)
        };
        let (c, _, _) = tab(
            ui,
            x,
            crate::tl!("Start"),
            false,
            app.ui.start_tab || app.session.docs.is_empty(),
            false,
            START_TAB_W,
            ui.scope_id().with("tab_start"),
        );
        if c {
            app.ui.start_tab = true;
        }
        x += START_TAB_W;
        let mut switch_to = None;
        let mut close = None;
        let titles: Vec<(usize, String, bool, bool)> =
            app.session.docs.iter().enumerate().map(|(i, d)| (i, d.title.clone(), d.is_dirty(), i == app.session.active)).collect();
        // The drawings share what is left of the bar: they narrow down to `FILE_TAB_MIN`, and the ones
        // that still don't fit are reached through the drawing list at the right end (#4427). The
        // current drawing is brought into view whenever it changes (a click, Ctrl+Tab, Window > Next
        // Drawing, `document.switch`); only the scroll arrows move the run away from it.
        // Where the Options button lies over this bar (the Tool Bar is hidden), the bar stops short of it.
        let bar_right = r.right() - 4.0 - options_button_reserve(app, ui.ctx(), r);
        // Where the run of tabs starts, which drawing (by its `uid`, not its index) was current when it
        // was laid out, and whether the scroll arrows moved the run since. The run stays where it is
        // (so clicking a tab doesn't move the tabs under the pointer); the current drawing is kept in
        // view, except after the arrows scrolled the run away from it and until another drawing
        // becomes current or a tab or list entry is picked.
        let run_id = ui.scope_id().with("tab_run_start");
        let (prev_start, prev_uid, scrolled): (usize, Option<u64>, bool) = ui.ctx().data(|d| d.get_temp(run_id)).unwrap_or((0, None, false));
        let current = app.session.docs.get(app.session.active).map(|_| app.session.active);
        let uid = current.map(|i| app.session.docs[i].uid);
        let follow = !scrolled || prev_uid != uid;
        let plan = file_tab_plan(titles.len(), current, bar_right - x, prev_start, follow);
        ui.ctx().data_mut(|d| {
            d.insert_temp(run_id, (plan.shown.start, uid, !follow && plan.arrow_room > 0.0 && current.is_some_and(|c| !plan.shown.contains(&c))))
        });
        let tabs_right = bar_right - plan.list_room - plan.arrow_room;
        let outer_clip = ui.clip_rect();
        // The scroll arrows, one on each side of the run, dimmed and inert at its ends.
        let mut scroll = 0isize;
        if plan.arrow_room > 0.0 {
            let arrow = |ui: &mut egui::Ui, left: f32, icon: Icon, label: &str, tip: &str, enabled: bool, id: egui::Id| -> bool {
                let rect = Rect::from_min_size(pos2(left + 1.0, r.top() + 4.0), vec2(plan.arrow_room - 2.0, 18.0));
                ui.add_enabled_ui(enabled, |ui| {
                    let resp = ui.interact(rect, id, Sense::click());
                    if enabled && resp.hovered() {
                        ui.painter().rect_filled(rect, 3.0, t.control_hover.gamma_multiply(0.5));
                    }
                    icons::paint(ui.painter(), rect.shrink(2.0), icon, false);
                    icons::describe_control(ui, &resp, label, None, false);
                    let resp = resp.on_hover_text(tip).on_disabled_hover_text(tip);
                    resp.clicked()
                })
                .inner
            };
            let (left_id, right_id) = (ui.scope_id().with("tab_scroll_left"), ui.scope_id().with("tab_scroll_right"));
            if arrow(ui, x, Icon::ChevronLeft, "Scroll tabs left", crate::tl!("Scroll tabs left"), plan.shown.start > 0, left_id) {
                scroll = -1;
            }
            if arrow(
                ui,
                tabs_right,
                Icon::ChevronRight,
                "Scroll tabs right",
                crate::tl!("Scroll tabs right"),
                plan.shown.end < titles.len(),
                right_id,
            ) {
                scroll = 1;
            }
        }
        if scroll != 0 {
            let start = plan.shown.start.saturating_add_signed(scroll).min(titles.len().saturating_sub(plan.shown.len()));
            ui.ctx().data_mut(|d| d.insert_temp(run_id, (start, uid, true)));
            ui.ctx().request_repaint();
        }
        ui.set_clip_rect(outer_clip.intersect(Rect::from_min_max(pos2(x + plan.arrow_room, r.top()), pos2(tabs_right, r.bottom()))));
        x += plan.arrow_room;
        for (i, title, dirty, active) in titles.iter().cloned() {
            if !plan.shown.contains(&i) {
                continue;
            }
            let (c, closed, resp) = tab(ui, x, &title, dirty, active && !app.ui.start_tab, true, plan.width, ui.scope_id().with(("tab", i)));
            x += plan.width;
            crate::shortcut_menus::attach(app, ui, &resp, |app| crate::shortcut_menus::drawing_tab_entries(app, i));
            if c {
                switch_to = Some(i);
            }
            if closed {
                close = Some(i);
            }
        }
        ui.set_clip_rect(outer_clip);
        if plan.list_room > 0.0 {
            let lr = Rect::from_min_size(pos2(bar_right - plan.list_room + 4.0, r.top() + 4.0), vec2(18.0, 18.0));
            let resp = ui.interact(lr, ui.scope_id().with("tab_list"), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(lr, 3.0, t.control_hover.gamma_multiply(0.5));
            }
            icons::paint(ui.painter(), lr.shrink(2.0), Icon::ChevronDown, false);
            icons::describe_control(ui, &resp, "Drawing list", None, false);
            let resp = resp.on_hover_text(crate::tl!("Drawing list"));
            egui::Popup::from_toggle_button_response(&resp).width(240.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (i, title, dirty, active) in &titles {
                        let selected = *active && !app.ui.start_tab;
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ui.spacing().interact_size.y), Sense::click());
                        // Egui does not scroll to a widget that gains keyboard focus: ask for it, or Tab and the arrows
                        // would move focus to an entry below the view.
                        if resp.gained_focus() {
                            resp.scroll_to_me(None);
                        }
                        let visuals = ui.style().interact_selectable(&resp, selected);
                        if selected || resp.hovered() {
                            let fill = if selected { ui.visuals().selection.bg_fill } else { visuals.weak_bg_fill };
                            ui.painter().rect_filled(rect, visuals.corner_radius, fill);
                        }
                        // As in the tabs: the name is cut with "…" and the unsaved mark follows it.
                        let color = visuals.text_color();
                        let mark = if *dirty { "*" } else { "" };
                        let mark_w = ui.painter().layout_no_wrap(mark.to_string(), crate::theme::body(), color).size().x;
                        let (galley, cut) = elided(ui.painter(), title, crate::theme::body(), color, rect.width() - 16.0 - mark_w);
                        let pos = pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0);
                        let name_w = galley.size().x;
                        ui.painter().galley(pos, galley, color);
                        if *dirty {
                            ui.painter().text(pos2(pos.x + name_w, rect.center().y), egui::Align2::LEFT_CENTER, mark, crate::theme::body(), color);
                        }
                        let resp = if cut { resp.on_hover_text(format!("{title}{mark}")) } else { resp };
                        icons::describe_control(ui, &resp, &format!("{title}{mark}"), Some(selected), false);
                        if resp.clicked() {
                            switch_to = Some(*i);
                            ui.close();
                        }
                    }
                });
            });
        }
        if wheel_turns_drawings(app, ui, r) || switch_to.is_some() {
            // Picking a drawing, even the current one, brings its tab into view.
            ui.ctx().data_mut(|d| d.insert_temp(run_id, (plan.shown.start, uid, false)));
        }
        if let Some(i) = switch_to {
            let _ = app.run("document.switch", json!({ "index": i }));
            app.ui.start_tab = false;
        }
        if let Some(i) = close {
            app.request_close(Some(i));
        }
    });
}

/// The wheel over the file tab bar: each notch does what Ctrl+Tab (down) or Ctrl+Shift+Tab (up) does,
/// so it goes round the drawings and never to the Start tab (#5602). True when it turned.
fn wheel_turns_drawings(app: &mut CadApp, ui: &egui::Ui, bar: Rect) -> bool {
    let range = if crate::menus::can_cycle_drawings(app) { isize::MIN..=isize::MAX } else { 0..=0 };
    // A step at a time, in the order of the notches: the first one from the Start tab only leaves it.
    let steps = crate::tab_wheel::turned_by(ui, bar, range);
    for step in &steps {
        for _ in 0..step.unsigned_abs() {
            crate::menus::activate(app, if *step > 0 { "document.next" } else { "document.prev" });
        }
    }
    !steps.is_empty()
}

/// Width of the Start tab.
const START_TAB_W: f32 = 110.0;
/// Widest a drawing's file tab gets.
const FILE_TAB_MAX: f32 = 170.0;
/// Narrowest a drawing's file tab gets: 8 of padding and the close button (24) leave 48 for the
/// name, enough for the unsaved mark and a few letters of the name (cut with "…"; the full name is
/// in the tooltip and the drawing list).
const FILE_TAB_MIN: f32 = 80.0;
/// Room the drawing list button takes at the right end of the bar.
const FILE_TAB_LIST: f32 = 26.0;
/// Room each of the two scroll arrows takes beside the run of tabs.
const FILE_TAB_ARROW: f32 = 20.0;

/// How the file tabs are laid out: the drawings (by index) with a tab, each tab's width, the room
/// each scroll arrow and the drawing list button take (both 0 when every drawing has its tab).
struct FileTabPlan {
    shown: std::ops::Range<usize>,
    width: f32,
    arrow_room: f32,
    list_room: f32,
}

/// Lay out `count` drawing tabs in `room` points. Tabs share the room up to `FILE_TAB_MAX`, and
/// shrink to `FILE_TAB_MIN`; past that only a run of tabs is shown, between two scroll arrows and
/// before the drawing list button, widened to fill what is left; the rest is left to the arrows and
/// the list. The run starts at `prev_start` (where it started last time, clamped to the drawings).
/// With `follow` (the current drawing changed) it moves just far enough to hold the `active` one;
/// without it the run stays, even when scrolled so far that the current drawing is out of it.
fn file_tab_plan(count: usize, active: Option<usize>, room: f32, prev_start: usize, follow: bool) -> FileTabPlan {
    let room = room.max(0.0);
    if count as f32 * FILE_TAB_MIN <= room {
        let width = if count == 0 { FILE_TAB_MAX } else { (room / count as f32).min(FILE_TAB_MAX) };
        return FileTabPlan { shown: 0..count, width, arrow_room: 0.0, list_room: 0.0 };
    }
    let room = (room - FILE_TAB_LIST - 2.0 * FILE_TAB_ARROW).max(0.0);
    // Here `count` * the minimum is more than the room, so `count` is at least 1.
    let fit = ((room / FILE_TAB_MIN).floor() as usize).clamp(1, count.max(1));
    let mut start = prev_start.min(count.saturating_sub(fit));
    if let Some(a) = active.filter(|a| follow && *a < count) {
        if a < start {
            start = a;
        } else if a >= start + fit {
            start = a + 1 - fit;
        }
    }
    let shown = start..(start + fit).min(count);
    let width = (room / shown.len().max(1) as f32).clamp(FILE_TAB_MIN, FILE_TAB_MAX);
    FileTabPlan { shown, width, arrow_room: FILE_TAB_ARROW, list_room: FILE_TAB_LIST }
}

/// `text` laid out on one line no wider than `max_width`, ending in "…" when it had to be cut;
/// and whether it was.
fn elided(p: &egui::Painter, text: &str, font: egui::FontId, color: egui::Color32, max_width: f32) -> (std::sync::Arc<egui::Galley>, bool) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = p.layout_job(job);
    let cut = galley.elided;
    (galley, cut)
}

/// Widest layout tab name before it is cut with "…".
const LAYOUT_TAB_TEXT: f32 = 150.0;
/// Room the layout tabs leave for the coordinates and messages.
const STATUS_READOUT_MIN: f32 = 150.0;

/// Which of the tabs with these `widths` to show in `room`: all of them when they fit, else a run
/// that holds the `active` one (shown even when it alone is too wide), starting as early as it can.
fn visible_tabs(widths: &[f32], active: Option<usize>, room: f32) -> std::ops::Range<usize> {
    let fits = |range: std::ops::Range<usize>| widths.get(range).is_some_and(|w| w.iter().sum::<f32>() <= room);
    let mut end = 0;
    while end < widths.len() && fits(0..end + 1) {
        end += 1;
    }
    let Some(active) = active.filter(|a| *a >= end && *a < widths.len()) else { return 0..end };
    let mut start = active;
    while start > 0 && fits(start - 1..active + 1) {
        start -= 1;
    }
    start..active + 1
}

fn draw_status_toggles(app: &mut CadApp, ui: &mut egui::Ui, toggles: &[(Icon, bool, &str, &str)], rect: Rect, mut rx: f32, size: f32) {
    let mut toggle_cmd = None;
    for &(icon, on, cmd, tip) in toggles {
        let br = Rect::from_min_size(pos2(rx, rect.center().y - size / 2.0), vec2(size, size));
        // LWDISPLAY is saved in the drawing: with none open there is nothing to toggle.
        let enabled = cmd != "lwdisplay" || app.session.state().is_ok();
        let id = ui.scope_id().with(("tg", tip));
        let out = if enabled {
            icons::button_at(ui, id, br, icon, crate::i18n::t(tip), Some(on))
        } else {
            // A child of just this button, so nothing else in the bar is disabled or covered.
            let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(br));
            cell.disable();
            icons::button_at(&mut cell, id, br, icon, crate::i18n::t(tip), Some(on))
        };
        if out.clicked() {
            toggle_cmd = Some(cmd);
        }
        rx += size + 4.0;
    }
    // The toggles don't cancel the active command (#1108); the dialog buttons start theirs.
    match toggle_cmd {
        Some(c) if c.starts_with("ui.") => app.start(c),
        Some(c) => crate::menus::run_transparent(app, c),
        None => {}
    }
}

/// The status bar's Layout Mode toggle, its right edge at `right`: it shows the model area of every
/// layout in the Model tab and edits them. Returns the right edge left for the controls before it.
fn layout_mode_button(app: &mut CadApp, ui: &mut egui::Ui, p: &egui::Painter, t: &Tokens, right: f32, cy: f32) -> f32 {
    let label = crate::i18n::t("Layout Mode");
    let width = label.chars().count() as f32 * 6.6 + 16.0;
    let br = Rect::from_min_size(pos2(right - width, cy - 9.0), vec2(width, 18.0));
    let resp = ui.interact(br, ui.scope_id().with("layout_mode_button"), Sense::click());
    let on = app.canvas.layout.on;
    p.rect_filled(
        br,
        3.0,
        if on {
            t.toggle_on
        } else if resp.hovered() {
            t.control_hover
        } else {
            t.toggle_on.gamma_multiply(0.25)
        },
    );
    p.text(br.center(), egui::Align2::CENTER_CENTER, label, crate::theme::small(), t.text);
    icons::describe_control(ui, &resp, "Layout Mode", Some(on), false);
    if resp.on_hover_text(crate::tl!("Show, move, resize and add the model area of every layout")).clicked() {
        let _ = app.run("ui.toggle.layoutmode", json!({}));
    }
    br.left() - 10.0
}

/// Fit either scale field to the right edge of its slot. Only committed choices change the drawing.
pub(crate) fn scale_at(ui: &mut egui::Ui, select: Select<'_, usize>, label: &str, right: f32, cy: f32) -> (f32, Option<usize>) {
    let mut select = select.size(ControlSize::Sm).look(SelectLook::Fitted).no_wheel_when_focused();
    let width = select.measure_in(ui, Proposal::Ideal).x.min(182.0);
    let rect = Rect::from_min_size(pos2(right - width, cy - 9.0), vec2(width, 18.0));
    let out = crate::framework::show_palette_select(ui, label, |ui, epoch| select.id_salt((label, epoch)).show_at(ui, rect));
    let picked = out.events.committed().copied();
    crate::control::record_widget(ui, &out.response, label, "button", None);
    (rect.left(), picked)
}

/// Status bar: layout tabs follow the left-hand layout actions, independent of palette docking.
/// Coordinates and drafting toggles remain on the right.
pub fn status_bar(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    egui::Panel::bottom("cc_status").exact_size(26.0).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let r = ui.max_rect();
        let mut x = r.left() + 8.0;
        // Clear the status message on time even when no input arrives (the app only repaints on input).
        if let Some((_, at)) = &app.status
            && crate::now_ms() - at < 5000.0
        {
            let left = std::time::Duration::try_from_secs_f64((5000.0 - (crate::now_ms() - at)) / 1000.0).unwrap_or_default();
            ui.ctx().request_repaint_after(left);
        }
        let plus = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(18.0, 18.0));
        if icons::button_at(ui, ui.scope_id().with("add_layout"), plus, Icon::Plus, crate::tl!("New layout"), None).clicked() {
            let _ = app.run("layout.new", json!({}));
        }
        x += 22.0;
        let list = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(18.0, 18.0));
        let list_label = crate::tl!("Layout list");
        let list_button = icons::button_at(ui, ui.scope_id().with("layout_list"), list, Icon::Menu, list_label, None);
        let mut layout_menu = Menu::new(list_label).id_salt("layouts").values().opened_by(&list_button, Trigger::Click);
        x += 30.0;
        // Right side: toggles, right-aligned.
        let s = app.session.settings.clone();
        let anno_all = app.session.doc().is_ok_and(|d| d.anno_all_visible());
        use cadcraft_engine::snap::mode;
        let toggles: Vec<(Icon, bool, &str, &str)> = vec![
            (Icon::Grid, s.gridmode, "grid", "Grid (F7)"),
            (Icon::Snap, s.snapmode, "snap", "Snap Mode (F9)"),
            (Icon::Ortho, s.orthomode, "ortho", "Ortho Mode (F8)"),
            (Icon::Polar, s.polarmode, "polar", "Polar Tracking (F10)"),
            (Icon::Isodraft, s.isodraft, "isodraft", "Isometric Drafting"),
            (Icon::OTrack, s.otrack, "otrack", "Object Snap Tracking (F11)"),
            (Icon::Osnap, s.osmode & mode::OFF == 0 && s.osmode != 0, "osnap", "Object Snap (F3)"),
            (Icon::Lineweight, app.session.lwdisplay(), "lwdisplay", "Show/Hide Lineweight"),
            (Icon::Transparency, s.transparency_display, "transparencydisplay", "Show/Hide Transparency"),
            (Icon::DynInput, s.dynmode, "dynmode", "Dynamic Input (F12)"),
            (Icon::QuickProps, s.qpmode, "qpmode", "Quick Properties"),
            (Icon::Annotation, anno_all, "annovisible.toggle", "Annotation Visibility"),
            (Icon::Workspace, false, "ui.noop", "Workspace Switching"),
            (Icon::Gear, false, "ui.dialog.dsettings", "Drafting Settings"),
        ];
        let size = 20.0;
        let rx = r.right() - 8.0 - toggles.len() as f32 * (size + 4.0);
        // Coordinates, in the current UCS.
        let coord = app.canvas.cursor.map(|c| {
            let c = app.session.ucs_point(c);
            let (lu, lp) = app.session.doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4));
            format!(
                "{}, {}, {}",
                cadcraft_engine::units::format_distance(c.x, lu, lp),
                cadcraft_engine::units::format_distance(c.y, lu, lp),
                cadcraft_engine::units::format_distance(0.0, lu, lp)
            )
        });
        // MODEL / PAPER (layouts only): toggles MSPACE and PSPACE like AutoCAD's status button.
        let mut coord_right = rx - 8.0;
        // The annotation scale list (model space).
        coord_right = annoscale::status(app, ui, coord_right, r.center().y);
        if matches!(app.session.layout_space(), cadcraft_doc::Space::Paper(_)) {
            let model = app.session.state().is_ok_and(|st| st.active_viewport().is_some());
            let label = if model { "MODEL" } else { "PAPER" };
            let br = Rect::from_min_max(pos2(rx - 60.0, r.center().y - 9.0), pos2(rx - 6.0, r.center().y + 9.0));
            let translated = crate::i18n::t(label);
            let out = Button::new(translated)
                .id_salt("mspace_toggle")
                .size(ControlSize::Sm)
                .tight()
                .tooltip(crate::tl!("Switch between model space in a viewport and paper space"))
                .show_at(ui, br);
            crate::control::record_widget(ui, &out.response, translated, "button", None);
            if out.clicked() {
                let _ = app.run(if model { "pspace" } else { "mspace" }, json!({}));
                app.canvas.list = None;
            }
            coord_right = br.left() - 10.0;
            // Scale and lock of the active or selected viewport.
            coord_right = crate::vpscale::status(app, ui, coord_right + 4.0, r.center().y) - 10.0;
        }
        // The Layout Mode toggle, right-aligned before the annotation scale, and left of the sheet toggle in a layout.
        coord_right = layout_mode_button(app, ui, &ui.painter().clone(), &t, coord_right, r.center().y);
        // Layout tabs: Model, "+", then the layouts that fit before the right-hand controls (the
        // current one always); the layout list reaches the rest.
        let mut tabs: Vec<String> = vec!["Model".into()];
        let cur = app.session.state().map(|s| match &s.space {
            cadcraft_doc::Space::Model => "Model".to_string(),
            cadcraft_doc::Space::Paper(n) => n.clone(),
        });
        if let Ok(st) = app.session.state() {
            let mut ls: Vec<_> = st.doc.layouts.iter().collect();
            ls.sort_by_key(|l| l.tab_order);
            tabs.extend(ls.iter().map(|l| l.name.clone()));
        }
        let shown_name = |i: usize, name: &str| if i == 0 { crate::tl!("Model").to_string() } else { name.to_string() };
        let limit = (coord_right - STATUS_READOUT_MIN).max(x);
        let mut faces: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(i, name)| Tab::new(shown_name(i, name)).id_salt(("lt", i)).kind(TabKind::Panel).position(SetPosition::new(i).of(tabs.len())))
            .collect();
        let tab_pad = Tab::new("").kind(TabKind::Panel).measure_in(ui, Proposal::Ideal).x;
        let tab_max = LAYOUT_TAB_TEXT + tab_pad;
        let widths: Vec<f32> = faces.iter_mut().map(|tab| tab.measure_in(ui, Proposal::Ideal).x.min(tab_max) + 2.0).collect();
        let active_tab = tabs.iter().position(|n| cur.as_deref().is_ok_and(|c| c == n));
        // Model and "+" stay; the layouts share what is left.
        let layouts = widths.get(1..).unwrap_or_default();
        let room = limit - x - widths.first().copied().unwrap_or(0.0) - 22.0;
        let active_layout = active_tab.and_then(|a| a.checked_sub(1));
        let mut shown = visible_tabs(layouts, active_layout, room);
        let hidden = shown.len() < layouts.len();
        if hidden {
            shown = visible_tabs(layouts, active_layout, room - 22.0);
        }
        let clip = Rect::from_min_max(r.min, pos2(limit.max(r.left()), r.bottom()));
        let mut switch = None;
        let tabs_left = x;
        for (i, (name, face)) in tabs.iter().zip(faces).enumerate() {
            if i > 0 && !shown.contains(&(i - 1)) {
                continue;
            }
            let w = widths[i] - 2.0;
            let tr = Rect::from_min_size(pos2(x, r.top() + 1.0), vec2(w, r.height() - 2.0)).intersect(clip);
            if !tr.is_positive() {
                break;
            }
            let active = active_tab == Some(i);
            let resp = face.selected(active).show_at(ui, tr).response;
            crate::control::record_widget(ui, &resp, &shown_name(i, name), "tab", Some(active));
            if clicked(&resp) {
                switch = Some(name.clone());
            }
            crate::shortcut_menus::attach_region(app, ui, &resp, |app| crate::shortcut_menus::layout_tab_entries(app, name));
            x += w + 2.0;
            if i == 0 {
                let pr = Rect::from_min_size(pos2(x, r.top() + 5.0), vec2(16.0, 16.0));
                if icons::button_at(ui, ui.scope_id().with("layout_plus"), pr, Icon::Plus, crate::tl!("New layout"), None).clicked()
                    && let Ok(v) = app.run("layout.new", json!({}))
                    && let Some(n) = v.get("name").and_then(serde_json::Value::as_str)
                {
                    switch = Some(n.to_string());
                }
                x += 22.0;
            }
        }
        // The layouts that didn't fit, behind a button after the last tab shown.
        if hidden {
            let mr = Rect::from_min_size(pos2(x + 2.0, r.top() + 5.0), vec2(16.0, 16.0));
            let more = icons::button_at(ui, ui.scope_id().with("layout_more"), mr, Icon::ChevronDown, list_label, None);
            layout_menu = layout_menu.opened_by(&more, Trigger::Click);
            x += 22.0;
        }
        layout_menu.show(ui, |ui, _| {
            for (i, name) in tabs.iter().enumerate() {
                if MenuItem::new(shown_name(i, name).replace('&', "&&")).radio_mark(active_tab == Some(i)).show(ui).ran {
                    switch = Some(name.clone());
                }
            }
        });
        let bar = Rect::from_min_max(pos2(tabs_left, r.top()), pos2(x, r.bottom())).intersect(clip);
        if let Some(to) = active_tab.and_then(|a| crate::tab_wheel::turned_to(ui, bar, a, tabs.len())) {
            switch = tabs.get(to).cloned();
        }
        if let Some(n) = switch {
            let _ = app.run("layout.set", json!({ "name": n }));
        }
        // A transient message occupies the same bounded readout slot as coordinates.
        // Ellipsis and a tooltip keep either value readable without covering layout tabs.
        let message = app.status.as_ref().filter(|(_, at)| crate::now_ms() - at < 5000.0).map(|(message, _)| message);
        let readout = message.cloned().or(coord);
        if let Some(text) = readout {
            let left = x + 8.0;
            let width = (coord_right - left).max(0.0);
            if width > 4.0 {
                let mut readout = Text::new(text.clone()).id_salt("status_readout").elide(Elide::End).tooltip(text);
                let mut rect = Rect::from_min_max(pos2(left, r.top()), pos2(coord_right, r.bottom()));
                if message.is_some() {
                    readout = readout.tone(Tone::Warn);
                } else {
                    rect.min.x = coord_right - readout.measure_in(ui, Proposal::Ideal).x.min(width);
                }
                readout.show_at(ui, rect);
            }
        }
        draw_status_toggles(app, ui, &toggles, r, rx, size);
    });
}

/// The Start page (no drawing open, or the Start tab).
pub fn start_page(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let r = ui.max_rect();
    let p = ui.painter().clone();
    let left = Rect::from_min_size(r.min, vec2(300.0, r.height()));
    p.rect_filled(left, 0.0, t.chrome_dark);
    p.rect_filled(Rect::from_min_max(pos2(left.right(), r.top()), r.max), 0.0, t.chrome);
    let heading = Rect::from_min_size(left.min + vec2(34.0, 50.0), vec2(left.width() - 50.0, 40.0));
    Text::new(crate::os_window::drawn_name()).role(TypeRole::Display).elide(Elide::End).show_at(ui, heading);
    let version = crate::tf!("Version {version}", version = crate::dialogs::build_version());
    let version_rect = Rect::from_min_size(heading.left_bottom(), vec2(heading.width(), 18.0));
    Text::new(version.clone())
        .id_salt("start_version")
        .role(TypeRole::Caption)
        .shade(Shade::Faint)
        .elide(Elide::End)
        .tooltip(version)
        .show_at(ui, version_rect);
    let mut y = left.top() + 140.0;
    let mut action = None;
    for (label, cmd) in [("Open...", "open"), ("New", "new"), ("New (metric)", "new.metric"), ("Open sample drawing", "sample")] {
        let br = Rect::from_min_size(pos2(left.left() + 34.0, y), vec2(220.0, 34.0));
        let translated = crate::i18n::t(label);
        let out = Button::new(translated).id_salt(("start", cmd)).align(HAlign::Start).show_at(ui, br);
        crate::control::record_widget(ui, &out.response, translated, "button", None);
        if out.clicked() {
            action = Some(cmd);
        }
        y += 44.0;
    }
    let main = Rect::from_min_max(pos2(left.right() + 36.0, r.top() + 40.0), r.max);
    let mut local_top = main.top();
    if app.file_providers.enabled() {
        let mut provider_ui = ui.new_child(egui::UiBuilder::new().max_rect(main).layout(egui::Layout::top_down(egui::Align::Min)));
        let resource = egui::ScrollArea::vertical()
            .id_salt("provider-recents")
            .max_height((r.height() * 0.4).clamp(80.0, 240.0))
            .show(&mut provider_ui, |ui| app.file_providers.provider_recent_ui(ui))
            .inner;
        app.file_providers.device_recent_ui(&mut provider_ui);
        local_top += provider_ui.min_rect().height() + 20.0;
        if let Some(resource) = resource {
            let _ = app.run(crate::menus::PROVIDER_RECENT_OPEN, serde_json::json!({"resource":resource}));
        }
    }
    let heading = Rect::from_min_size(pos2(main.left(), local_top), vec2(main.width().max(0.0), 30.0));
    Text::new(crate::tl!("Recent")).role(TypeRole::PageTitle).elide(Elide::End).show_at(ui, heading);
    let mut recent = None;
    let mut y = local_top + 44.0;
    for (i, path) in app.ui.recent_files.iter().enumerate() {
        let row = Rect::from_min_size(pos2(main.left(), y), vec2((r.right() - main.left() - 36.0).clamp(0.0, 640.0), 42.0));
        let dir = std::path::Path::new(path).parent().map(|d| d.display().to_string()).unwrap_or_default();
        let out = Button::new(crate::menus::file_name(path))
            .id_salt(("recent", i))
            .align(HAlign::Start)
            .variant(Variant::GHOST)
            .detail(dir)
            .tooltip(path.clone())
            .show_at(ui, row);
        crate::control::record_widget(ui, &out.response, path, "button", None);
        if out.clicked() {
            recent = Some(path.clone());
        }
        y += 46.0;
    }
    if let Some(path) = recent {
        app.open_path(std::path::Path::new(&path));
    } else if app.ui.recent_files.is_empty() {
        for (text, offset) in [
            (Text::new(crate::tl!("There is nothing here yet.")).role(TypeRole::Heading), 0.0),
            (Text::new(crate::tl!("To get started, create or open a drawing.")).shade(Shade::Muted), 26.0),
        ] {
            let mut text = text.elide(Elide::End);
            let size = text.measure_in(ui, Proposal::Ideal).min(main.size().max(egui::Vec2::ZERO));
            text.show_at(ui, Rect::from_center_size(main.center() + vec2(0.0, offset), size));
        }
    }
    match action {
        Some("open") => app.start("ui.open"),
        Some("new") => {
            app.start("new");
            app.ui.start_tab = false;
        }
        Some("new.metric") => {
            let _ = app.run("new", json!({ "metric": true }));
            app.ui.start_tab = false;
        }
        Some("sample") => {
            app.start("ui.sample");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_tabs_that_do_not_fit_keep_the_current_one() {
        let w = [50.0; 6];
        // All fit, with or without a current tab.
        assert_eq!(visible_tabs(&w, None, 300.0), 0..6);
        assert_eq!(visible_tabs(&w, Some(5), 300.0), 0..6);
        // Too many: the first ones, unless the current one is further on.
        assert_eq!(visible_tabs(&w, None, 170.0), 0..3);
        assert_eq!(visible_tabs(&w, Some(1), 170.0), 0..3);
        assert_eq!(visible_tabs(&w, Some(4), 170.0), 2..5);
        // No room at all: nothing but the current tab; hostile numbers don't panic.
        assert_eq!(visible_tabs(&w, None, -10.0), 0..0);
        assert_eq!(visible_tabs(&w, Some(3), 0.0), 3..4);
        assert_eq!(visible_tabs(&w, Some(9), f32::NAN), 0..0);
        assert_eq!(visible_tabs(&[], Some(0), 100.0), 0..0);
    }

    #[test]
    fn file_tabs_narrow_to_the_minimum_then_overflow_into_the_list() {
        let room = 1000.0;
        // What the arrows and the list button take once the tabs overflow.
        let reserved = FILE_TAB_LIST + 2.0 * FILE_TAB_ARROW;
        // Few drawings: full width, no arrows, no list.
        let p = file_tab_plan(3, Some(0), room, 0, true);
        assert_eq!((p.shown, p.width, p.arrow_room, p.list_room), (0..3, FILE_TAB_MAX, 0.0, 0.0));
        // Many that still fit at the minimum: they share the room, none narrower than the minimum.
        let mut last = FILE_TAB_MAX;
        for n in 1..=12 {
            let p = file_tab_plan(n, Some(n - 1), room, 0, true);
            assert_eq!((p.shown.len(), p.arrow_room, p.list_room), (n, 0.0, 0.0), "{n} drawings");
            assert!((FILE_TAB_MIN..=last).contains(&p.width), "{n} drawings: {} wide", p.width);
            assert!(p.width * n as f32 <= room + 0.01, "{n} drawings overflow the bar");
            last = p.width;
        }
        // Too many at the minimum: a run with the active drawing, the arrows and the list take their
        // room, and the run fills what is left without going under the minimum.
        for active in [0, 7, 29] {
            let p = file_tab_plan(30, Some(active), room, 0, true);
            assert!(p.shown.contains(&active), "drawing {active} is out of sight");
            assert_eq!((p.arrow_room, p.list_room), (FILE_TAB_ARROW, FILE_TAB_LIST));
            assert!(p.width >= FILE_TAB_MIN && p.width <= FILE_TAB_MAX, "{} wide", p.width);
            assert!(p.shown.len() < 30);
            assert!((p.width * p.shown.len() as f32 - (room - reserved)).abs() < 0.01, "the run does not fill the room: {} wide", p.width);
        }
        // Exactly enough room for every tab at the minimum: no arrows, no list; one point less: both.
        let exact = 5.0 * FILE_TAB_MIN;
        let p = file_tab_plan(5, Some(0), exact, 0, true);
        assert_eq!((p.shown, p.width, p.arrow_room, p.list_room), (0..5, FILE_TAB_MIN, 0.0, 0.0));
        let p = file_tab_plan(5, Some(0), exact - 1.0, 0, true);
        assert!(p.shown.len() < 5 && p.arrow_room == FILE_TAB_ARROW && p.list_room == FILE_TAB_LIST);
        // The run stays put while the active drawing is in it, and moves only as far as it must.
        let first = file_tab_plan(30, Some(20), room, 17, true);
        assert_eq!(first.shown.start, 17, "clicking a tab in the run moves the tabs");
        let k = first.shown.len();
        assert_eq!(file_tab_plan(30, Some(17 + k), room, 17, true).shown, 18..18 + k, "one step right");
        assert_eq!(file_tab_plan(30, Some(16), room, 17, true).shown, 16..16 + k, "one step left");
        assert_eq!(file_tab_plan(30, Some(2), room, 99, true).shown.end, 30.min(2 + k), "a stale start is clamped");
        assert_eq!(file_tab_plan(30, Some(29), room, 99, true).shown, 30 - k..30);
        // No drawings, no room, hostile numbers: nothing panics and no tab is under the minimum.
        assert_eq!(file_tab_plan(0, None, room, 0, true).shown, 0..0);
        for room in [0.0, -5.0, 30.0, f32::NAN, f32::INFINITY] {
            let p = file_tab_plan(5, Some(4), room, 0, true);
            assert!(p.width >= FILE_TAB_MIN, "room {room}: {} wide", p.width);
        }
        assert!(file_tab_plan(5, Some(4), 0.0, 0, true).shown.contains(&4), "the active drawing stays even with no room");
    }

    #[test]
    fn file_tab_arrows_take_room_and_never_squeeze_a_tab_under_the_minimum() {
        for count in 1..45 {
            for room in (0..1600).step_by(9) {
                let room = room as f32;
                let p = file_tab_plan(count, Some(count - 1), room, 0, true);
                assert!(p.width >= FILE_TAB_MIN && p.width <= FILE_TAB_MAX, "{count} drawings in {room}: {} wide", p.width);
                assert_eq!(p.arrow_room > 0.0, p.list_room > 0.0, "arrows and list come together");
                assert_eq!(p.arrow_room > 0.0, count as f32 * FILE_TAB_MIN > room, "{count} drawings in {room}");
                if p.arrow_room > 0.0 && room >= FILE_TAB_MIN + FILE_TAB_LIST + 2.0 * FILE_TAB_ARROW {
                    let used = p.width * p.shown.len() as f32 + 2.0 * p.arrow_room + p.list_room;
                    assert!(used <= room + 0.01, "{count} drawings in {room}: {used} used");
                }
            }
        }
    }

    #[test]
    fn file_tab_scrolling_keeps_its_offset_until_the_current_drawing_changes() {
        let room = 1000.0;
        let k = file_tab_plan(30, Some(29), room, 0, true).shown.len();
        // Scrolled so far that the current drawing is out of the run: it stays out while the current
        // drawing is the same (no `follow`)...
        let scrolled = file_tab_plan(30, Some(29), room, 3, false);
        assert_eq!(scrolled.shown, 3..3 + k);
        assert!(!scrolled.shown.contains(&29));
        // ... and an offset past the end is clamped.
        assert_eq!(file_tab_plan(30, Some(29), room, 500, false).shown, 30 - k..30);
        // A new current drawing outside the run brings the run to it, on either side.
        assert!(file_tab_plan(30, Some(29), room, 3, true).shown.contains(&29));
        assert!(file_tab_plan(30, Some(0), room, 20, true).shown.contains(&0));
        // One drawing fewer than before: the offset is clamped to what is left.
        assert_eq!(file_tab_plan(k + 2, None, room, 5, false).shown, 2..k + 2);
    }

    #[test]
    fn layout_tab_width_limits_only_the_text_not_the_padding() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        // Name whose text fits inside LAYOUT_TAB_TEXT (150 pt) while text + tab padding exceeds 150 pt.
        let fits_text = "Layout_Name_Under_Limit_20";
        let overflows_text = "Layout_Name_Much_Wider_Than_One_Hundred_Fifty_Points_Total";
        app.run("layout.new", json!({ "name": fits_text })).unwrap();
        app.run("layout.new", json!({ "name": overflows_text })).unwrap();
        app.run("layout.set", json!({ "name": "Model" })).unwrap();

        let mut h = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(1600.0, 200.0))
            .build_ui_state(|ui, app: &mut CadApp| status_bar(app, ui), app);
        h.run_steps(4);

        let fits_rect = h.get_by_role_and_label(Role::Tab, fits_text).rect();
        let overflows_rect = h.get_by_role_and_label(Role::Tab, overflows_text).rect();
        assert!(
            fits_rect.width() > LAYOUT_TAB_TEXT,
            "a tab whose text fits under LAYOUT_TAB_TEXT keeps room for its padding: width={}",
            fits_rect.width()
        );
        assert!(
            overflows_rect.width() > LAYOUT_TAB_TEXT,
            "a capped long tab adds padding on top of LAYOUT_TAB_TEXT: width={}",
            overflows_rect.width()
        );
        assert!(
            overflows_rect.width() >= fits_rect.width(),
            "capped tab ({}) is at least as wide as a shorter tab ({})",
            overflows_rect.width(),
            fits_rect.width()
        );
    }

    #[test]
    fn status_bar_records_translated_paper_model_and_model_tab_labels() {
        use egui_kittest::Harness;

        let lang = "uk";
        let expected_paper = crate::i18n::tr(lang, "PAPER");
        let expected_model = crate::i18n::tr(lang, "Model");
        assert_ne!(expected_paper, "PAPER", "Ukrainian translates PAPER");
        assert_ne!(expected_model, "Model", "Ukrainian translates Model");

        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, lang);
            })
            .with_size(vec2(1600.0, 200.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    crate::control::begin_frame(ui.ctx());
                    crate::i18n::with_language(lang, || status_bar(app, ui));
                },
                app,
            );
        h.run_steps(3);

        let ctx = h.ctx.clone();
        let (req, _reply) = crate::control::ControlRequest::new("ui.elements", json!({}));
        let outcome = crate::control::handle(h.state_mut(), &ctx, &req);
        let crate::control::Outcome::Done(reply) = outcome else {
            panic!("expected synchronous ui.elements response");
        };
        let elements = reply["result"].as_array().expect("elements array");
        let has_widget = |label: &str, role: &str| elements.iter().any(|e| e["label"] == label && e["role"] == role);
        assert!(has_widget(expected_paper, "button"), "PAPER button recorded translated as {expected_paper:?}: {elements:?}");
        assert!(!has_widget("PAPER", "button"), "PAPER button must not record untranslated English label");
        assert!(has_widget(expected_model, "tab"), "Model tab recorded translated as {expected_model:?}: {elements:?}");
    }
}
