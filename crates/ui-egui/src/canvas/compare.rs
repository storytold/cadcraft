//! The COMPARE overlay: what both drawings share is dimmed, the differences are drawn over it in
//! the comparison colours (only in this drawing / only in the other one), their areas are
//! outlined, and a bar shows the counts with previous / next area and close.

use craft::ui::display::{Divider, Shade, Text};
use std::sync::Arc;

use cadcraft_engine::cmd::file::compare::Comparison;
use cadcraft_engine::doc::{Drawing, Handle};
use cadcraft_render::DisplayList;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};
use egui::{Color32, Rect, Stroke, vec2};
use serde_json::json;

use super::{Xf, draw_highlight};
use crate::CadApp;
use crate::theme::Tokens;

/// Objects drawn per side; a larger difference shows its areas only.
const MAX_DRAWN: usize = 20_000;

/// The display lists of the differences, rebuilt when the drawing, the comparison or the zoom
/// band changes.
#[derive(Clone, Default)]
struct Cache {
    key: (u64, u64, usize, usize, i64),
    ours: Option<Arc<DisplayList>>,
    theirs: Option<Arc<DisplayList>>,
}

fn id() -> egui::Id {
    egui::Id::unique("cadcraft-compare-overlay")
}

/// The display lists of the differences for this frame: the stored ones when they still match
/// `key`, otherwise rebuilt at zoom `scale` and stored.
fn cache_for(ctx: &egui::Context, key: (u64, u64, usize, usize, i64), doc: &Drawing, c: &Comparison, scale: f64) -> Cache {
    let mut cache: Cache = ctx.data_mut(|d| d.get_temp(id())).unwrap_or_default();
    if cache.key != key || cache.ours.is_none() {
        let opts = cadcraft_render::Options { tolerance: 0.5 / scale.max(1e-12), ..Default::default() };
        let ours: Vec<Handle> = c.added.iter().copied().chain(c.changed.iter().map(|(a, _)| *a)).take(MAX_DRAWN).collect();
        let theirs: Vec<Handle> = c.removed.iter().copied().chain(c.changed.iter().map(|(_, b)| *b)).take(MAX_DRAWN).collect();
        let list = |d: &Drawing, hs: &[Handle]| {
            Arc::new(cadcraft_render::build_entities(d, hs.iter().filter_map(|h| d.entity(*h)).map(|e| e.as_ref()), &opts))
        };
        cache = Cache { key, ours: Some(list(doc, &ours)), theirs: Some(list(&c.other, &theirs)) };
        ctx.data_mut(|d| d.insert_temp(id(), cache.clone()));
    }
    cache
}

/// The comparison, when it was made for the drawing and tab shown (and no model space is open in
/// a viewport): the one [`paint`] draws. While it is drawn the whole view is dimmed, the sheet
/// and the grey around it included.
pub(super) fn shown(app: &CadApp) -> Option<&Comparison> {
    let st = app.session.state().ok()?;
    app.session.compare.as_ref().filter(|c| c.uid == st.uid && c.space == st.space && st.active_viewport().is_none())
}

/// What dims the view under a comparison.
fn veil(t: &Tokens) -> Color32 {
    t.canvas.gamma_multiply(0.75)
}

/// The colour `surface` has on screen: dimmed while a comparison is shown.
pub(super) fn seen(app: &CadApp, surface: Color32, t: &Tokens) -> Color32 {
    if shown(app).is_some() { surface.blend(veil(t)) } else { surface }
}

/// Draw the comparison over the canvas when it was made for the drawing and tab shown.
pub(super) fn paint(app: &mut CadApp, ctx: &egui::Context, p: &egui::Painter, xf: &Xf, rect: Rect) {
    let t = Tokens::get();
    let Ok(st) = app.session.state() else { return };
    let Some(c) = shown(app) else { return };
    // Dim everything; the differences are drawn on top.
    p.rect_filled(rect, 0.0, veil(&t));
    let band = xf.scale.max(1e-300).log2().round() as i64;
    let key = (st.uid, st.revision, Arc::as_ptr(&c.other) as usize, c.differences(), band);
    let cache = cache_for(ctx, key, &st.doc, c, xf.scale);
    for (list, color) in [(&cache.theirs, t.compare_other), (&cache.ours, t.compare_this)] {
        if let Some(l) = list {
            let all: Vec<usize> = (0..l.prims.len()).collect();
            draw_highlight(p, xf, l, &all, color, super::Look { width: 2.0, dashed: false });
        }
    }
    // The areas holding differences; the one shown last by next/previous stands out.
    for (i, b) in c.regions.iter().enumerate() {
        let r = Rect::from_two_pos(xf.to_screen(b.min), xf.to_screen(b.max)).expand(6.0);
        if r.intersects(rect) {
            let w = if c.at == Some(i) { 2.5 } else { 1.0 };
            p.rect_stroke(r, 4.0, Stroke::new(w, t.compare_area), egui::StrokeKind::Middle);
        }
    }
    // The comparison bar.
    let (added, removed, changed, name, areas, at) = (c.added.len(), c.removed.len(), c.changed.len(), c.other_name.clone(), c.regions.len(), c.at);
    let mut action = None;
    egui::Area::new(id().with("bar")).order(egui::Order::Foreground).fixed_pos(rect.center_top() + vec2(-200.0, 8.0)).show(ctx, |ui| {
        egui::Frame::new().fill(t.cmd_bg).stroke(Stroke::new(1.0, t.cmd_border)).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                let marker = |ui: &mut egui::Ui, color| {
                    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, color);
                };
                marker(ui, t.compare_this);
                Text::new(crate::tf!("Only in this drawing: {n}", n = added)).show(ui);
                marker(ui, t.compare_other);
                Text::new(crate::tf!("Only in {name}: {n}", name = name, n = removed)).show(ui);
                Text::new(crate::tf!("Changed: {n}", n = changed)).show(ui);
                Divider::vertical().show(ui);
                if areas > 0 {
                    let shown = at.map_or_else(|| "–".to_string(), |i| (i + 1).to_string());
                    Text::new(format!("{shown}/{areas}")).shade(Shade::Muted).show(ui);
                }
                if Button::new("◀").tooltip(crate::tl!("Previous Change")).show(ui).clicked() {
                    action = Some("compare.previous");
                }
                if Button::new("▶").tooltip(crate::tl!("Next Change")).show(ui).clicked() {
                    action = Some("compare.next");
                }
                if Button::new(crate::tl!("Export")).tooltip(crate::tl!("Export Comparison")).show(ui).clicked() {
                    action = Some("compareexport");
                }
                if Button::new("×").tooltip(crate::tl!("Close Comparison")).show(ui).clicked() {
                    action = Some("compareclose");
                }
            });
        });
    });
    if let Some(a) = action {
        let _ = app.run(a, json!({}));
    }
}
