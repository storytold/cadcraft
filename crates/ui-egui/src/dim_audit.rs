//! Check Dimension Text. The engine owns the measurements and all the checks.
//! Keep a page of results until the criteria or the drawing itself changes.
use std::sync::{Arc, Weak};

use cadcraft_doc::{Drawing, Handle};
use egui::{Key, TextEdit, Ui};
use serde_json::{Value, json};

use crate::{CadApp, tf, theme::Tokens, tl};

const PAGE: u64 = 20;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Group {
    #[default]
    Differences,
    Review,
    Unattached,
    Chains,
}

impl Group {
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Differences => ("flagged", "flaggedCount"),
            Self::Review => ("review", "reviewCount"),
            Self::Unattached => ("nonAssociative", "nonAssociativeCount"),
            Self::Chains => ("chains", "chainCount"),
        }
    }

    fn count(self, result: &Value) -> u64 {
        result[self.keys().1].as_u64().unwrap_or_default()
    }

    fn label(self) -> &'static str {
        match self {
            Self::Differences => tl!("Differences"),
            Self::Review => tl!("Review"),
            Self::Unattached => tl!("Unattached"),
            Self::Chains => tl!("Chains"),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    layers: String,
    layout: String,
    linear: String,
    angle: String,
    unattached: bool,
    chains: bool,
    drawing: Weak<Drawing>,
    result: Option<Value>,
    group: Group,
    notice: String,
    feedback: Option<(String, String)>,
    return_focus: Option<egui::Id>,
}

impl State {
    fn params(&self, offset: u64) -> Result<Value, String> {
        let minimum = |s: &str| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or_else(|| tl!("Enter a non-negative number for each minimum difference.").to_owned())
        };
        let layers: Vec<_> = self.layers.trim().split_terminator(',').map(str::trim).collect();
        if self.layers.trim_end().ends_with(',') || layers.contains(&"") {
            return Err(tl!("Enter a layer pattern between commas, or leave Layers empty for all layers.").to_owned());
        }
        let mut p = json!({
            "layers": layers, "tolerance": minimum(&self.linear)?, "angleTolerance": minimum(&self.angle)?,
            "checkAssociativity": self.unattached, "checkChains": self.chains,
            "limit": PAGE, "offset": offset
        });
        if !self.layout.trim().is_empty() {
            p["layout"] = json!(self.layout.trim());
        }
        Ok(p)
    }

    fn scan(&mut self, app: &mut CadApp, offset: u64, choose_group: bool) {
        self.notice.clear();
        self.feedback = None;
        match self.params(offset).and_then(|p| app.run("dimaudit", p)) {
            Ok(r) => {
                if choose_group {
                    self.group = [Group::Differences, Group::Review, Group::Unattached, Group::Chains]
                        .into_iter()
                        .find(|g| g.count(&r) != 0)
                        .unwrap_or_default();
                }
                self.drawing = app.session.try_state().map(|st| Arc::downgrade(&st.doc)).unwrap_or_default();
                self.result = Some(r);
            }
            Err(e) => {
                self.result = None;
                self.notice = e;
            }
        }
    }

    fn filters(&mut self, ui: &mut Ui, initial: bool) -> bool {
        let mut changed = false;
        let mut submit = false;
        let width = ui.spacing().text_edit_width;
        let mut input = |ui: &mut Ui, name: &str, text: &mut String, hint: &str, size: f32| {
            let label = ui.label(name);
            let hint = egui::RichText::new(hint).color(Tokens::get().text_dim);
            let edit = ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(size)).labelled_by(label.id);
            changed |= edit.changed();
            submit |= edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            edit
        };
        ui.horizontal_wrapped(|ui| {
            let first = input(ui, tl!("Layers"), &mut self.layers, tl!("All layers"), width * 0.55);
            if initial {
                first.request_focus();
            }
            input(ui, tl!("Layout"), &mut self.layout, tl!("All layouts"), width * 0.45);
        });
        ui.label(tl!("Use commas between layer patterns, for example DIM*, A-ANNO."));
        ui.horizontal_wrapped(|ui| {
            input(ui, tl!("Linear minimum"), &mut self.linear, "", width * 0.3);
            input(ui, tl!("Angle minimum (°)"), &mut self.angle, "", width * 0.3);
        });
        ui.label(tl!("Differences at or above the minimum count. Display rounding is allowed."));
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut self.unattached, tl!("List unattached dimensions")).changed();
            changed |= ui.checkbox(&mut self.chains, tl!("Check chain totals")).changed();
        });
        if changed {
            self.result = None;
            self.notice = tl!("Settings changed. Run the check to see results.").to_owned();
        }
        submit
    }
}

/// Leave visibility and layer settings alone. Exit a floating viewport before
/// zooming so that inspecting a result can never edit a viewport's scale.
fn reveal(app: &mut CadApp, row: &Value) -> Result<String, String> {
    let h = row["handle"].as_str().unwrap_or_default();
    let layout = row["layout"].as_str().unwrap_or_default();
    let missing = || tl!("Dimension no longer available. Run the check again.").to_owned();
    let st = app.session.try_state().ok_or_else(missing)?;
    let handle = Handle::parse_hex(h).ok_or_else(missing)?;
    let e = st.doc.entity(handle).ok_or_else(missing)?;
    if !st.doc.is_visible(e) {
        return Err(tf!("Dimension {handle} is hidden. Check its layer and object visibility.", handle = h));
    }
    if st.space.tab_name() != layout || st.mspace.is_some() {
        app.run("layout.set", json!({"name":layout}))?;
    }
    let selection = json!({"handles":[h]});
    let picked = app.run("select", selection.clone())?;
    if picked["selected"] != 1 {
        return Err(missing());
    }
    let zoom = app.run("zoom.object", selection)?;
    if let Some(reason) = zoom["refused"].as_str() {
        return Err(tf!("Selected {handle}. Zoom failed. {reason}", handle = h, reason = reason));
    }
    Ok(tf!("Selected {handle} on {layout}.", handle = h, layout = layout))
}

fn live(ui: &mut Ui, message: &str) -> egui::Response {
    let label = ui.label(message);
    ui.ctx().accesskit_node_builder(label.id, |node| node.set_live(egui::accesskit::Live::Polite));
    label
}

fn number(v: &Value) -> String {
    match v.as_f64() {
        Some(n) if n != 0. && n.abs() < 1e-8 => format!("{n:.4e}"),
        Some(n) => format!("{n:.8}").trim_end_matches('0').trim_end_matches('.').to_owned(),
        None => tl!("Unavailable").to_owned(),
    }
}

fn row_ui(ui: &mut Ui, row: &Value, group: Group) -> bool {
    let text = |key: &str| row[key].as_str().unwrap_or_default();
    let handle = text("handle");
    let mut zoom = false;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let button = ui.button(tf!("Select and zoom to {handle}", handle = handle));
        if button.gained_focus() {
            button.scroll_to_me(Some(egui::Align::Center));
        }
        zoom = button.clicked();
        ui.label(tf!("{layout} · Layer {layer}", layout = text("layout"), layer = text("layer")));
        if let Some(attached) = row["associative"].as_bool() {
            ui.label(if attached { tl!("Attached") } else { tl!("Unattached") });
        }
    });
    if group == Group::Chains {
        ui.strong(tf!(
            "Parts add up to {sum} · Overall {total} · Difference {delta}",
            sum = number(&row["sum"]),
            total = number(&row["overall"]),
            delta = number(&row["delta"])
        ));
        let mut parts = row["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        if row["partsTruncated"] == true {
            parts.push('…');
        }
        ui.label(tf!("Part handles ({count})  {handles}", count = row["partCount"], handles = parts));
    } else {
        let shown = if text("shown").trim().is_empty() { tl!("Hidden") } else { text("shown") };
        ui.horizontal_wrapped(|ui| {
            let suffix = if text("unit") == "degrees" { "°" } else { "" };
            let expected = format!("{}{suffix}", number(&row["expected"]));
            let measured = text("measuredText");
            let measured = if measured == expected { expected } else { format!("{measured} ({expected})") };
            ui.strong(tf!("Measured {measured} · Shown {shown}", measured = measured, shown = shown));
            if row["delta"].is_number() {
                ui.label(tf!("· Difference {delta}{unit}", delta = number(&row["delta"]), unit = suffix));
            }
        });
        if row["measured"] != row["expected"] {
            ui.label(tf!("Unscaled length  {length}", length = number(&row["measured"])));
        }
        if group == Group::Review {
            ui.label(match text("reason") {
                "placeholder" => tf!("Uses the measurement in {text}", text = text("override")),
                "suppressed" => tl!("Text suppressed by the override.").to_owned(),
                "longText" => tl!("Override too long to evaluate.").to_owned(),
                "measurement" => tl!("Measurement unavailable.").to_owned(),
                "units" => tl!("Foot or inch marks, but the unit of this dimension is not known.").to_owned(),
                "plane" => tl!("Its plane is tilted or upside down, so it cannot be checked.").to_owned(),
                _ => tl!("Note or ambiguous value.").to_owned(),
            });
        }
        if row["textTruncated"] == true {
            ui.label(tl!("Showing a text excerpt."));
        }
    }
    zoom
}

impl State {
    fn results(&mut self, ui: &mut Ui, app: &mut CadApp) {
        let Some(r) = &self.result else { return };
        let mut group = self.group;
        let offset = r["offset"].as_u64().unwrap_or_default();
        let mut page = offset;
        let count = group.count(r);
        let end = (offset + PAGE).min(count);
        if r["incomplete"] == true {
            live(ui, tl!("Incomplete check. A scan limit was reached. Narrow the filters."));
        }
        live(
            ui,
            &tf!(
                "Dimensions checked  {count}   ·   Differences  {differences}   ·   For review  {review}",
                count = r["checked"],
                differences = Group::Differences.count(r),
                review = Group::Review.count(r)
            ),
        );
        if r["inBlocks"] != 0 {
            live(ui, &tf!("Not checked inside blocks  {count}", count = r["inBlocks"]));
        }
        ui.horizontal_wrapped(|ui| {
            for g in [Group::Differences, Group::Review, Group::Unattached, Group::Chains] {
                if (g == Group::Unattached && !self.unattached) || (g == Group::Chains && !self.chains) {
                    continue;
                }
                ui.radio_value(&mut group, g, format!("{} ({})", g.label(), g.count(r)));
            }
        });
        if group == Group::Chains {
            ui.label(tf!("Joined chains checked  {count}. Only unambiguous spans on the same layer and line qualify.", count = r["chainsChecked"]));
        }
        if count == 0 {
            ui.label(tl!("No results in this group."));
        } else if count > PAGE {
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(offset > 0, egui::Button::new(tl!("Previous page"))).clicked() {
                    page = offset.saturating_sub(PAGE);
                }
                live(ui, &tf!("{first}–{last} of {total}", first = offset + 1, last = end, total = count));
                if ui.add_enabled(end < count, egui::Button::new(tl!("Next page"))).clicked() {
                    page = end;
                }
            });
        }
        if group != self.group || page != offset {
            if group != self.group {
                page = 0;
            }
            self.group = group;
            self.notice.clear();
            self.feedback = None;
            if page != offset {
                self.scan(app, page, false);
            }
            ui.ctx().request_repaint();
            return;
        }
        for row in r[group.keys().0].as_array().into_iter().flatten() {
            let handle = row["handle"].as_str().unwrap_or_default();
            // Keep the status in its own row so it stays in view and adding or
            // removing it doesn't change the next button's id and lose focus.
            ui.push_id((group.keys().0, handle), |ui| {
                let clicked = row_ui(ui, row, group);
                if clicked {
                    let message = reveal(app, row).unwrap_or_else(|e| e);
                    self.feedback = Some((handle.to_owned(), message));
                    ui.ctx().request_repaint();
                }
                if let Some((id, message)) = &self.feedback
                    && id == handle
                {
                    let status = live(ui, message);
                    if clicked {
                        status.scroll_to_me(None);
                    }
                }
            });
        }
    }
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let initial = app.dim_audit.is_none();
    let mut st = app.dim_audit.take().unwrap_or_default();
    if initial {
        st.return_focus = ctx.memory(|m| m.focused());
        st.linear = "0".to_owned();
        st.angle = "0".to_owned();
        st.scan(app, 0, true);
    } else if st.result.is_some() && !app.session.try_state().is_some_and(|doc| st.drawing.ptr_eq(&Arc::downgrade(&doc.doc))) {
        st.result = None;
        st.notice = tl!("Drawing changed. Run the check again.").to_owned();
    }
    let mut close = false;
    egui::Window::new(tl!("Check Dimension Text"))
        .id(egui::Id::unique("dimaudit"))
        .open(open)
        .collapsible(false)
        .default_size(egui::vec2(510., 500.))
        .vscroll(true)
        .show(ctx, |ui| {
            let t = Tokens::get();
            let v = ui.visuals_mut();
            v.widgets.inactive.bg_stroke = egui::Stroke::new(1., t.icon);
            v.widgets.hovered.bg_stroke = egui::Stroke::new(1., t.cmd_keyword);
            v.widgets.hovered.weak_bg_fill = t.cmd_keyword_hover;
            v.widgets.hovered.bg_fill = t.cmd_keyword_hover;
            v.widgets.active.bg_stroke = egui::Stroke::new(2., t.cmd_keyword);
            v.widgets.active.weak_bg_fill = t.field;
            v.widgets.active.bg_fill = t.field;
            v.selection.bg_fill = t.cmd_keyword_hover;
            v.selection.stroke.color = t.cmd_keyword;
            ui.spacing_mut().item_spacing.y = ui.spacing().item_spacing.x;
            let enter = st.filters(ui, initial);
            ui.horizontal_wrapped(|ui| {
                if ui.button(tl!("Run check")).clicked() || enter {
                    st.scan(app, 0, true);
                }
                close = ui.button(tl!("Close")).clicked();
            });
            if !st.notice.is_empty() {
                live(ui, &st.notice);
            }
            ui.separator();
            st.results(ui, app);
        });
    if close || crate::framework::escape_pressed(ctx) {
        *open = false;
    }
    if *open {
        app.dim_audit = Some(st);
    } else {
        ctx.memory_mut(|m| m.request_focus(st.return_focus.unwrap_or_else(crate::framework::drawing_id)));
    }
}
