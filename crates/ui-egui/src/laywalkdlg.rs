//! The Browse Layers window (LAYWALK): a second view of the **running** command, as the Array
//! window is. The command line keeps its prompts; the window lists the layers and chooses the
//! ones on show, so a choice made on either side shows on the other.
//!
//! The list is a multi-select list box with one Tab stop: Up, Down, Page Up, Page Down, Home and
//! End move the focus and choose the layer they reach, Shift extends the choice, Ctrl or Cmd
//! moves without choosing and Space chooses (with Ctrl or Cmd, adds or removes).

use std::collections::HashSet;

use cadcraft_engine::{Input, LayerWalk, WalkLayer};
use egui::{Key, Rect, RichText, Sense, pos2, vec2};

use crate::CadApp;
use crate::layers::{matches_filter, natural_lower, swatch};
use crate::theme::Tokens;

/// The name the window goes by in `UiState::dialog`.
pub const DIALOG: &str = "laywalk";

/// Height of a list row: a target of at least 24 points.
const ROW: f32 = 24.0;
/// Width of the Hold column.
const HOLD: f32 = 44.0;

/// The window while it is open.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The drawing it belongs to (`DocState::uid`).
    uid: u64,
    filter: String,
    /// List only layers with objects on them.
    used_only: bool,
    /// The row the keyboard is on, and the one a Shift choice starts from (lower-case names).
    cursor: Option<String>,
    anchor: Option<String>,
    /// The list's scroll offset and height as last drawn.
    offset: f32,
    height: f32,
    /// Height of the status and the buttons under the list, as last drawn.
    footer: f32,
    /// Give the list the focus when it is next drawn.
    focus: bool,
}

/// Start the command and open the window on it.
pub fn open(app: &mut CadApp) {
    let Ok(uid) = app.session.state().map(|st| st.uid) else { return };
    // The session, not `CadApp::start`: that one would come back here through the UI commands.
    if let Err(e) = app.session.start("laywalk") {
        app.session.echo(e.to_string());
        return;
    }
    app.lay_walk = Some(State { uid, focus: true, footer: 80.0, ..Default::default() });
    app.ui.dialog = Some(DIALOG.into());
}

/// The id a layer's row has the focus under.
fn row_id(name: &str) -> egui::Id {
    egui::Id::unique(("laywalk_row", name))
}

/// What the arrow and paging keys do to the row `at` of `len`, `page` rows at a time.
fn moved(key: Key, at: Option<usize>, len: usize, page: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let to = match (key, at) {
        (Key::Home, _) => 0,
        (Key::End, _) => last,
        (Key::ArrowDown | Key::PageDown | Key::ArrowUp | Key::PageUp, None) => 0,
        (Key::ArrowDown, Some(i)) => i + 1,
        (Key::PageDown, Some(i)) => i + page,
        (Key::ArrowUp, Some(i)) => i.saturating_sub(1),
        (Key::PageUp, Some(i)) => i.saturating_sub(page),
        _ => return None,
    };
    Some(to.min(last))
}

/// How a row is chosen: the modifiers held.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Only,
    Toggle,
    Extend,
}

impl How {
    fn of(m: egui::Modifiers) -> Self {
        if m.shift {
            How::Extend
        } else if m.command || m.ctrl {
            How::Toggle
        } else {
            How::Only
        }
    }
}

/// The list's state for a frame, and what the user did with it.
struct List<'a> {
    st: &'a mut State,
    walk: &'a LayerWalk,
    rows: Vec<&'a WalkLayer>,
    keys: Vec<String>,
    /// The new choice, when it changed.
    chosen: Option<HashSet<String>>,
    held: Option<HashSet<String>>,
}

impl List<'_> {
    fn at(&self, name: Option<&String>) -> Option<usize> {
        let name = name?;
        self.keys.iter().position(|k| k == name)
    }

    /// The layers now chosen: those on show, before the first choice.
    fn now(&self) -> HashSet<String> {
        match &self.walk.chosen {
            Some(c) => c.clone(),
            None => self.walk.layers.iter().filter(|l| l.visible).map(WalkLayer::key).collect(),
        }
    }

    fn choose(&mut self, i: usize, how: How) {
        let Some(k) = self.keys.get(i).cloned() else { return };
        let set = match how {
            How::Only => HashSet::from([k.clone()]),
            How::Toggle => {
                let mut set = self.now();
                if !set.remove(&k) {
                    set.insert(k.clone());
                }
                set
            }
            How::Extend => {
                let from = self.at(self.st.anchor.as_ref()).unwrap_or(i);
                self.keys.get(from.min(i)..=from.max(i)).unwrap_or_default().iter().cloned().collect()
            }
        };
        if how != How::Extend || self.at(self.st.anchor.as_ref()).is_none() {
            self.st.anchor = Some(k.clone());
        }
        self.st.cursor = Some(k);
        self.chosen = Some(set);
    }

    /// Move the focus with the keys pressed while a row has it.
    fn keyboard(&mut self, ui: &egui::Ui) {
        let at = self.at(self.st.cursor.as_ref());
        let focused = at.and_then(|i| self.keys.get(i)).is_some_and(|k| ui.memory(|m| m.has_focus(row_id(k))));
        if !focused {
            return;
        }
        let page = ((self.st.height / ROW) as usize).max(2) - 1;
        let presses = ui.input_mut(|i| {
            let mut out = Vec::new();
            i.events.retain(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. }
                    if !modifiers.alt && matches!(key, Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End) =>
                {
                    out.push((*key, *modifiers));
                    false
                }
                egui::Event::Key { key: Key::A, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift && !modifiers.alt => {
                    out.push((Key::A, *modifiers));
                    false
                }
                _ => true,
            });
            out
        });
        if !presses.is_empty() {
            // Instead of egui's own move to the nearest control: a row the focus only just reached
            // has not claimed the arrow keys yet when a held key repeats.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        for (key, m) in presses {
            if key == Key::A {
                self.chosen = Some(self.keys.iter().cloned().collect());
                continue;
            }
            let Some(to) = moved(key, self.at(self.st.cursor.as_ref()), self.keys.len(), page) else { continue };
            match How::of(m) {
                How::Toggle => self.st.cursor = self.keys.get(to).cloned(),
                how => self.choose(to, how),
            }
            self.st.focus = true;
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, height: f32) {
        self.keyboard(ui);
        // The one Tab stop: the row the keyboard was on last, else the first chosen, else the first.
        let stop = self.at(self.st.cursor.as_ref()).or_else(|| {
            let c = self.walk.chosen.as_ref()?;
            self.keys.iter().position(|k| c.contains(k))
        });
        let stop = stop.unwrap_or(0);
        // The keyboard is on that row from here on, also when the search left its last one out.
        if !self.keys.is_empty() {
            self.st.cursor = self.keys.get(stop).cloned();
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical().id_salt("laywalk_list").auto_shrink([false, false]).max_height(height);
        if self.st.focus {
            // Only drawn rows can take the focus, so scroll to it first.
            let (top, height) = (stop as f32 * ROW, self.st.height.max(ROW));
            if top < self.st.offset || top + ROW > self.st.offset + height {
                let to = if top < self.st.offset { top } else { top + ROW - height };
                area = area.vertical_scroll_offset(to);
            }
        }
        let out = area.show_rows(ui, ROW, self.rows.len(), |ui, range| {
            if !range.contains(&stop) {
                self.stop_out_of_view(ui, stop, range.start);
            }
            for i in range {
                self.row(ui, i, i == stop);
            }
        });
        self.st.offset = out.state.clamped_offset().y;
        self.st.height = out.inner_rect.height();
        ui.ctx().accesskit_node_builder(out.id, |node| {
            node.set_role(egui::accesskit::Role::ListBox);
            node.set_label(crate::tl!("Layers"));
            node.set_multiselectable();
        });
    }

    /// The Tab stop `i` where only the rows from `first` on are drawn: Tab still reaches it, and the
    /// list then scrolls to it.
    fn stop_out_of_view(&mut self, ui: &egui::Ui, i: usize, first: usize) {
        let (Some(layer), Some(k)) = (self.rows.get(i), self.keys.get(i)) else { return };
        let top = ui.cursor().top() + (i as f32 - first as f32) * ROW;
        let rect = Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(ui.available_width(), ROW));
        let r = ui.interact(rect, row_id(k), Sense::click());
        let (enabled, on) = (ui.is_enabled(), self.walk.shows(layer));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, enabled, on, &layer.name));
        // Only then: the wheel may scroll away from the row that has the focus.
        if r.gained_focus() {
            self.st.focus = true;
            ui.ctx().request_repaint();
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, i: usize, stop: bool) {
        let (Some(&layer), Some(k)) = (self.rows.get(i), self.keys.get(i).cloned()) else { return };
        let t = Tokens::get();
        let sense = if stop { Sense::click() } else { Sense::CLICK };
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
        let id = row_id(&k);
        let on = self.walk.shows(layer);
        let held = self.walk.held.contains(&k);

        let hold_rect = Rect::from_min_size(rect.min, vec2(HOLD, ROW));
        let r = ui.interact(rect.with_min_x(hold_rect.right()), id, sense);
        // Hold: its own checkbox, which Tab reaches from the row.
        let hold = ui.interact(hold_rect, id.with("hold"), sense);
        let fill = if on {
            Some(ui.visuals().selection.bg_fill)
        } else if r.hovered() {
            Some(ui.visuals().widgets.hovered.weak_bg_fill)
        } else {
            None
        };
        let p = ui.painter();
        if let Some(fill) = fill {
            p.rect_filled(r.rect, 2.0, fill);
        }
        let ink = if on { ui.visuals().selection.stroke.color } else { t.text };
        for (w, shown) in [(&r, r.has_focus()), (&hold, hold.has_focus())] {
            if shown {
                p.rect_stroke(w.rect.shrink(1.0), 2.0, ui.visuals().widgets.active.fg_stroke, egui::StrokeKind::Inside);
            }
        }
        let tick = Rect::from_center_size(hold_rect.center(), vec2(14.0, 14.0));
        p.rect_stroke(tick, 2.0, egui::Stroke::new(1.0, t.icon), egui::StrokeKind::Inside);
        if held {
            let mark = vec![
                pos2(tick.left() + 3.0, tick.center().y),
                pos2(tick.center().x - 1.0, tick.bottom() - 4.0),
                pos2(tick.right() - 3.0, tick.top() + 4.0),
            ];
            p.add(egui::Shape::line(mark, egui::Stroke::new(2.0, t.text)));
        }
        let box_ = Rect::from_center_size(pos2(r.rect.left() + 13.0, r.rect.center().y), vec2(12.0, 12.0));
        swatch(p, box_, layer.color);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let count = p.text(
            pos2(r.rect.right() - 8.0, r.rect.center().y),
            egui::Align2::RIGHT_CENTER,
            layer.objects.to_string(),
            font.clone(),
            if on { ink } else { t.text_dim },
        );
        let name = Rect::from_min_max(pos2(box_.right() + 7.0, r.rect.top()), pos2(count.left() - 8.0, r.rect.bottom()));
        let galley = egui::WidgetText::from(layer.name.as_str()).into_galley(ui, Some(egui::TextWrapMode::Truncate), name.width().max(0.0), font);
        let cut = galley.rows.iter().any(|row| row.ends_with_newline) || galley.elided;
        ui.painter().galley_with_override_text_color(pos2(name.left(), name.center().y - galley.size().y / 2.0), galley, ink);

        let enabled = ui.is_enabled();
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, enabled, on, &layer.name));
        let (n, len) = (layer.objects, self.rows.len());
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_description(crate::tf!("Objects: {n}", n = n));
            node.set_selected(on);
            node.set_position_in_set(i + 1);
            node.set_size_of_set(len);
        });
        hold.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, held, crate::tf!("Hold {layer}", layer = layer.name)));
        crate::control::record_widget(ui, &r, &layer.name, "option", Some(on));
        crate::control::record_widget(ui, &hold, &crate::tf!("Hold {layer}", layer = layer.name), "checkbox", Some(held));
        if stop {
            for w in [&r, &hold] {
                let filter = egui::EventFilter { vertical_arrows: w.id == r.id, ..Default::default() };
                ui.memory_mut(|m| m.set_focus_lock_filter(w.id, filter));
            }
            if std::mem::take(&mut self.st.focus) {
                r.request_focus();
                r.scroll_to_me(None);
            }
        }
        if r.clicked() {
            self.choose(i, How::of(ui.input(|i| i.modifiers)));
            self.st.focus = true;
        }
        if hold.clicked() {
            let mut set = self.walk.held.clone();
            if !set.remove(&k) {
                set.insert(k.clone());
            }
            // Held before a layer is chosen, it joins the ones on show.
            if self.walk.chosen.is_none() {
                self.chosen = Some(self.now());
            }
            self.held = Some(set);
            self.st.cursor = Some(k);
        }
        hold.on_hover_text(crate::tl!("Keep this layer in view while you look at others"));
        if cut {
            r.on_hover_text(&layer.name);
        }
    }
}

/// End the walk when its window was closed or another took its place: without the window nothing
/// would say that layers are out of view, or put them back. Drafting Settings opened by `'OSNAP`
/// is not such a window while the walk goes on: it goes back to this one when it closes.
pub(crate) fn end_without_window(app: &mut CadApp) {
    if app.ui.dialog.as_deref() == Some(DIALOG) {
        return;
    }
    let Some(uid) = app.lay_walk.as_ref().map(|st| st.uid) else { return };
    let here = app.session.state().is_ok_and(|s| s.uid == uid);
    let walks = |app: &CadApp| app.session.layer_walk().is_some() || app.session.suspended.as_ref().is_some_and(|r| r.id == "laywalk");
    if app.ui.dialog.as_deref() == Some("dsettings:osnap") && here && walks(app) {
        return;
    }
    app.lay_walk = None;
    if here && walks(app) {
        app.session.cancel();
        // The first one ended a transparent command inside the walk.
        if walks(app) {
            app.session.cancel();
        }
    }
}

/// Draw the window while `app.ui.dialog` names it.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut st) = app.lay_walk.clone() else {
        *open = false;
        return;
    };
    let here = app.session.state().is_ok_and(|s| s.uid == st.uid);
    let Some(walk) = app.session.layer_walk().filter(|_| here) else {
        // A transparent command ('ZOOM) interrupted it: the window comes back after it, whatever
        // was asked to close meanwhile.
        if here && app.session.suspended.as_ref().is_some_and(|r| r.id == "laywalk") {
            *open = true;
            return;
        }
        // Ended at the command line, or the drawing changed.
        app.lay_walk = None;
        *open = false;
        return;
    };
    let q = st.filter.trim().to_lowercase();
    let rows: Vec<&WalkLayer> = walk
        .layers
        .iter()
        .filter(|l| !st.used_only || l.objects > 0)
        .filter(|l| q.is_empty() || matches_filter(&q, &natural_lower(&l.name)))
        .collect();
    let keys = rows.iter().map(|l| l.key()).collect();
    let (mut chosen, mut held, mut send) = (None, None, None);
    let title = crate::tl!("Browse Layers");
    egui::Window::new(title)
        .id(egui::Id::unique("laywalk_dialog"))
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_size(vec2(340.0, 440.0))
        .min_size(vec2(260.0, 260.0))
        .max_size(ctx.input(|i| i.viewport_rect()).size() - vec2(16.0, 16.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = ROW;
                let label = ui.label(crate::tl!("Search for layer"));
                let field = egui::TextEdit::singleline(&mut st.filter).desired_width(f32::INFINITY);
                ui.add(field).labelled_by(label.id).on_hover_text(crate::tl!("Part of a name, or a pattern such as A-*"));
            });
            ui.checkbox(&mut st.used_only, crate::tl!("Only layers with objects"));
            ui.horizontal(|ui| {
                let head = |s: &str| RichText::new(s).small().color(Tokens::get().text_dim);
                ui.allocate_ui_with_layout(vec2(HOLD, 16.0), egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                    ui.label(head(crate::tl!("Hold")));
                });
                ui.label(head(crate::tl!("Layer")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.label(head(crate::tl!("Objects")));
                });
            });
            // The status and the buttons keep their place under the list, and follow it for Tab.
            let height = (ui.available_height() - st.footer).max(ROW * 3.0);
            if rows.is_empty() {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_height(height);
                    ui.label(crate::tl!("No matching layers"));
                });
            } else {
                ui.add_enabled_ui(!walk.picking, |ui| {
                    let mut list = List { st: &mut st, walk: &walk, rows, keys, chosen: None, held: None };
                    list.show(ui, height);
                    (chosen, held) = (list.chosen, list.held);
                });
            }
            let footer = ui.vertical(|ui| {
                ui.separator();
                let text = if walk.picking {
                    crate::tl!("Select objects on the layers to show, then press Enter").to_string()
                } else {
                    let n = walk.layers.iter().filter(|l| walk.shows(l)).count();
                    crate::tf!("Showing {shown} of {total} layers", shown = n, total = walk.layers.len())
                };
                let status = ui.label(text);
                ui.ctx().accesskit_node_builder(status.id, |node| node.set_live(egui::accesskit::Live::Polite));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().interact_size.y = ROW;
                    let button = |ui: &mut egui::Ui, on: bool, text: &str, tip: &str| {
                        ui.add_enabled(on, egui::Button::new(text).min_size(vec2(0.0, ROW))).on_hover_text(tip).clicked()
                    };
                    let ready = !walk.picking;
                    if button(ui, ready, crate::tl!("Pick Objects"), crate::tl!("Show the layers of the objects you select")) {
                        send = Some("Pick");
                    }
                    if button(ui, ready, crate::tl!("Show All"), crate::tl!("Show every layer, also those off or frozen")) {
                        send = Some("All");
                    }
                    let some = ready && walk.chosen.is_some() && walk.layers.iter().any(|l| walk.shows(l));
                    if button(ui, some, crate::tl!("Keep"), crate::tl!("Leave these layers on, turn the others off, and close")) {
                        send = Some("Keep");
                    }
                    if button(ui, true, crate::tl!("Close"), crate::tl!("Close and show the layers as they were")) {
                        send = Some("");
                    }
                });
            });
            st.footer = footer.response.rect.height() + ui.spacing().item_spacing.y;
        });
    if chosen.is_some() || held.is_some() {
        let chosen = chosen.or_else(|| walk.chosen.clone());
        app.session.set_layer_walk(chosen, held.unwrap_or_else(|| walk.held.clone()));
        // The drawing area was drawn before the window: show the choice now.
        ctx.request_repaint();
    }
    app.lay_walk = Some(st);
    match send {
        // Close, or the window's X: the drawing was never changed.
        Some("") => *open = false,
        Some(k) => {
            if let Err(e) = app.session.input(Input::Keyword(k.into())) {
                app.session.echo(e.to_string());
            }
            ctx.request_repaint();
        }
        None => {}
    }
    if !*open {
        app.session.cancel();
        app.lay_walk = None;
    } else if app.session.layer_walk().is_none() {
        app.lay_walk = None;
        *open = false;
    }
}

#[cfg(test)]
mod tests;
