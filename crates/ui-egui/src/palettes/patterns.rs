//! The hatch pattern picker: a swatch of every pattern offered for new hatches, beside HATCH's
//! and HATCHEDIT's prompts and in the Properties palette, so a pattern is chosen by its look
//! instead of by typing its name.

use std::cell::RefCell;
use std::sync::Arc;

use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, PatternChoice, Picker, pattern_choices_in};
use egui::{Align2, Rect, Sense, Stroke, pos2, vec2};

use crate::CadApp;
use crate::theme::Tokens;

/// A swatch's side, in points.
const CELL: f32 = 56.0;
/// Room under a swatch for the pattern's name.
const LABEL_H: f32 = 16.0;
/// Space between swatches.
const GAP: f32 = 6.0;
/// Swatches per row in the Properties palette's menu.
const MENU_COLUMNS: f32 = 6.0;

/// A pattern as the picker draws it: its runs in the unit square (y up), or a solid fill.
struct Swatch {
    name: String,
    description: String,
    runs: Vec<Vec<Vec2>>,
    solid: bool,
}

/// The complete definitions used to build the cached swatches.
type Swatches = (Vec<PatternChoice>, Arc<Vec<Swatch>>);

thread_local! {
    static SWATCHES: RefCell<Swatches> = RefCell::new((Vec::new(), Arc::new(Vec::new())));
}

/// The swatches of the patterns offered now, made again only when the list changes (a `.pat`
/// file loaded more patterns).
fn swatches(choices: &[PatternChoice]) -> Arc<Vec<Swatch>> {
    SWATCHES.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 != choices {
            let previews = choices.iter().map(swatch).collect();
            *cache = (choices.to_vec(), Arc::new(previews));
        }
        cache.1.clone()
    })
}

fn swatch(c: &PatternChoice) -> Swatch {
    let solid = c.lines.is_empty();
    Swatch { runs: cadcraft_engine::render::pattern_swatch(&c.lines, 1.0), name: c.name.clone(), description: c.description.clone(), solid }
}

/// Draw one swatch in `r` (the square and the name under it).
fn paint(p: &egui::Painter, r: Rect, s: &Swatch, selected: bool, hovered: bool) {
    let t = Tokens::get();
    let square = Rect::from_min_size(r.min, vec2(r.width(), r.width()));
    p.rect_filled(square, 3.0, t.field);
    let inner = square.shrink(3.0);
    if s.solid {
        p.rect_filled(inner, 1.0, t.text);
    } else {
        let at = |v: &Vec2| pos2(inner.min.x + v.x as f32 * inner.width(), inner.max.y - v.y as f32 * inner.height());
        let stroke = Stroke::new(1.0, t.text);
        for run in &s.runs {
            match run.as_slice() {
                [] => {}
                [dot] => {
                    p.circle_filled(at(dot), 0.7, t.text);
                }
                pts => {
                    p.add(egui::Shape::line(pts.iter().map(at).collect(), stroke));
                }
            }
        }
    }
    let border = match (selected, hovered) {
        (true, _) => Stroke::new(2.0, t.accent),
        (false, true) => Stroke::new(1.0, t.accent),
        _ => Stroke::new(1.0, t.border),
    };
    p.rect_stroke(square, 3.0, border, egui::StrokeKind::Inside);
    let label = Rect::from_min_max(pos2(r.min.x, square.max.y), r.max);
    let color = if selected { t.accent } else { t.text_dim };
    p.with_clip_rect(label).text(label.center_top() + vec2(0.0, 2.0), Align2::CENTER_TOP, &s.name, crate::theme::small(), color);
}

/// The swatches whose name or description holds `filter`, `current` marked; returns the
/// pattern clicked.
pub fn grid(ui: &mut egui::Ui, current: &str, filter: &str, choices: &[PatternChoice]) -> Option<String> {
    gallery(ui, current, filter, Some(CELL), false, choices)
}

pub(crate) fn manager(ui: &mut egui::Ui, current: &str, choices: &[PatternChoice]) -> Option<String> {
    use crate::blocks_palette::View;
    let id = ui.make_persistent_id("hatch-gallery-settings");
    let (mut view, mut filtering, mut filter): (View, bool, String) = ui.data_mut(|data| data.get_temp(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        let label = ui.label(crate::tl!("View"));
        egui::ComboBox::from_id_salt("hatch-view")
            .selected_text(view.label())
            .show_ui(ui, |ui| {
                for v in View::ALL {
                    ui.selectable_value(&mut view, v, v.label());
                }
            })
            .response
            .labelled_by(label.id);
        ui.toggle_value(&mut filtering, crate::tl!("Filter"));
    });
    if filtering {
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text(crate::tl!("Search for pattern")));
    }
    let chosen = egui::ScrollArea::vertical()
        .id_salt("hatch_swatches")
        .max_height(220.0)
        .show(ui, |ui| gallery(ui, current, if filtering { &filter } else { "" }, view.tile(), view == View::Details, choices))
        .inner;
    ui.data_mut(|data| data.insert_temp(id, (view, filtering, filter)));
    chosen
}

fn gallery(ui: &mut egui::Ui, current: &str, filter: &str, side: Option<f32>, details: bool, choices: &[PatternChoice]) -> Option<String> {
    let filter = filter.trim().to_lowercase();
    let mut chosen = None;
    let row_width = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        let shown = swatches(choices);
        for s in
            shown.iter().filter(|s| filter.is_empty() || s.name.to_lowercase().contains(&filter) || s.description.to_lowercase().contains(&filter))
        {
            let Some(side) = side else {
                let label = if details { format!("{}    {}", s.name, s.description) } else { s.name.clone() };
                if ui.add_sized([row_width, LABEL_H + GAP], egui::Button::selectable(s.name.eq_ignore_ascii_case(current), label)).clicked() {
                    chosen = Some(s.name.clone());
                }
                continue;
            };
            let (r, resp) = ui.allocate_exact_size(vec2(side, side + LABEL_H), Sense::click());
            let selected = s.name.eq_ignore_ascii_case(current);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), selected, &s.name));
            if ui.is_rect_visible(r) {
                paint(ui.painter(), r, s, selected, resp.hovered() || resp.has_focus());
            }
            let tip = if s.description.is_empty() { s.name.clone() } else { format!("{}\n{}", s.name, s.description) };
            if resp.on_hover_text(tip).clicked() {
                chosen = Some(s.name.clone());
            }
        }
    });
    chosen
}

/// The Properties palette's pattern menu: the swatch grid, scrolling; returns the pattern
/// clicked.
pub fn menu(ui: &mut egui::Ui, current: &str, d: &cadcraft_doc::Drawing) -> Option<String> {
    ui.set_width(MENU_COLUMNS * (CELL + GAP));
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| grid(ui, current, "", &pattern_choices_in(d))).inner
}

/// The picker window while the prompt offers one (HATCH's boundary and pattern prompts,
/// HATCHEDIT's pattern prompt): a click enters the pattern's name at the prompt.
pub fn prompt_picker(app: &mut CadApp, ctx: &egui::Context) {
    let Some(Picker::HatchPattern(current)) = app.session.current_prompt().and_then(|p| p.picker) else { return };
    // A routine can leave HATCH at its prompt and open a DCL form: the form owns the input, and
    // the picker waits behind it.
    if app.session.dialog_active() {
        return;
    }
    let filter_id = egui::Id::unique("hatch_pattern_filter");
    let mut filter: String = ctx.data_mut(|d| d.get_temp(filter_id)).unwrap_or_default();
    let mut chosen = None;
    let area = ctx.content_rect();
    egui::Window::new(crate::tl!("Hatch Pattern"))
        .id(egui::Id::unique("Hatch Pattern"))
        .collapsible(true)
        .resizable(true)
        .default_size(vec2(5.0 * (CELL + GAP) + 12.0, 5.0 * (CELL + LABEL_H + GAP) + 40.0))
        .default_pos(pos2(area.max.x - 5.0 * (CELL + GAP) - 330.0, area.min.y + 120.0))
        .show(ctx, |ui| {
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text(crate::tl!("Search for pattern")).desired_width(f32::INFINITY))
                .on_hover_text(crate::tl!("Search for pattern"));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if let Ok(d) = app.session.doc() {
                    chosen = grid(ui, &current, &filter, &pattern_choices_in(d));
                }
            });
        });
    ctx.data_mut(|d| d.insert_temp(filter_id, filter));
    if let Some(name) = chosen {
        app.cmd.buffer.clear();
        if let Err(e) = app.session.input(Input::Text(name)) {
            app.session.echo(e.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{CadApp, Services};
    use cadcraft_engine::Session;
    use serde_json::json;

    /// HATCH's pattern picker is a window of its own. A routine can leave HATCH waiting at its
    /// prompt and open a DCL form. While the form is open, the picker is not drawn, so neither its
    /// search box nor a swatch reaches HATCH or the form.
    #[test]
    fn the_pattern_picker_waits_behind_a_form() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
        let shown = |app: &mut CadApp| {
            for _ in 0..2 {
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| super::prompt_picker(app, ui.ctx()));
                out.textures_delta.clear();
            }
            ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.id == egui::Id::unique("Hatch Pattern")))
        };
        let _form = crate::test_form::open_after(&mut app, "(command \"_.HATCH\")");
        assert!(app.session.current_prompt().and_then(|p| p.picker).is_some(), "HATCH waits at its prompt");
        assert!(!shown(&mut app), "not drawn while the form is open");
    }
}
