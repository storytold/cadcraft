//! Lasso path sampling and painting; press routing stays in the canvas press state machine.
use super::{CadApp, Tokens, Xf, selection_area_fill};
use cadcraft_geom::Vec2;
use egui::{Pos2, Shape, Stroke, pos2};

/// Minimum screen distance between samples (the release always contributes its endpoint).
const STEP_PX: f32 = 4.0;

pub(super) fn sample(app: &mut CadApp, xf: &Xf, pos: Pos2, endpoint: bool) {
    let Some(lasso) = app.canvas.lasso.as_mut().or(app.canvas.pending_lasso.as_mut()) else { return };
    if endpoint || lasso.pts.last().is_none_or(|q| xf.to_screen(*q).distance(pos) >= STEP_PX) {
        let first = (lasso.pts.len() == 1).then(|| xf.to_screen(lasso.pts[0]));
        lasso.push(xf.to_world(pos));
        // Direction follows the screen, as main's rectangular windows do in a twisted view.
        if let Some(start) = first {
            use cadcraft_engine::select::LassoKind;
            let kind = if pos.x < start.x { LassoKind::Crossing } else { LassoKind::Window };
            while lasso.kind() != kind {
                lasso.cycle();
            }
        }
    }
}

/// Space is not command-line Enter during a lasso. Consume both the key and its text, including
/// text delivered in a later frame. Escape abandons the path without submitting a selection.
pub(super) fn keyboard(app: &mut CadApp, ctx: &egui::Context) {
    let Some(lasso) = app.canvas.lasso.as_mut() else { return };
    let spaces =
        ctx.input(|i| i.events.iter().filter(|e| matches!(e, egui::Event::Key { key: egui::Key::Space, pressed: true, repeat: false, .. })).count());
    let escape = crate::framework::escape_pressed(ctx);
    ctx.input_mut(|i| {
        i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Space, .. }) && !matches!(e, egui::Event::Text(t) if t == " "))
    });
    for _ in 0..spaces {
        lasso.cycle();
    }
    if escape {
        app.canvas.esc_used = true;
        app.canvas.lasso = None;
        app.canvas.pending_lasso = None;
        app.canvas.press = None;
    }
}

/// The lasso being dragged, drawn like a selection window: a window lasso with a solid outline, a
/// crossing lasso dashed, both filled as the selection area settings say; a fence is its path.
pub(super) fn draw(p: &egui::Painter, xf: &Xf, l: &cadcraft_engine::select::Lasso, s: &cadcraft_engine::Settings) {
    use cadcraft_engine::select::LassoKind;
    let t = Tokens::get();
    let kind = l.kind();
    let crossing = kind == LassoKind::Crossing;
    let st = Stroke::new(1.0, if crossing { t.crossing_stroke } else { t.window_stroke });
    let mut pts: Vec<Pos2> = l.pts.iter().map(|q| xf.to_screen(*q)).collect();
    if kind == LassoKind::Fence {
        p.add(Shape::line(pts, st));
        return;
    }
    if let Some(fill) = selection_area_fill(s, crossing) {
        let ring: Vec<Vec2> = pts.iter().map(|q| Vec2::new(f64::from(q.x), f64::from(q.y))).collect();
        let mut mesh = egui::Mesh::default();
        for q in cadcraft_render::triangulate_evenodd(&[ring]) {
            let i = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos2(q.x as f32, q.y as f32), fill);
            mesh.indices.push(i);
        }
        p.add(Shape::mesh(mesh));
    }
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    if crossing {
        p.extend(Shape::dashed_line(&pts, st, 5.0, 3.0));
    } else {
        p.add(Shape::line(pts, st));
    }
}
