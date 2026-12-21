use super::draw::draw_list;
use super::grid::draw_grid;
use super::{CadApp, Color32, Pos2, Rect, Rgb, Shape, Stroke, Tokens, Xf, pos2, vec2};

pub(super) fn tile_rects(app: &CadApp, full: Rect) -> Vec<(Rect, cadcraft_engine::ModelTile)> {
    let x = |f: f64| full.left() + full.width() * f.clamp(0.0, 1.0) as f32;
    let y = |f: f64| full.bottom() - full.height() * f.clamp(0.0, 1.0) as f32;
    app.session
        .model_tiles()
        .into_iter()
        .map(|t| (Rect::from_min_max(pos2(x(t.min.x), y(t.max.y)), pos2(x(t.max.x), y(t.min.y))).shrink(1.0), t))
        .collect()
}

/// The world ↔ screen transform of a model tile drawn in `r`.
pub(super) fn tile_xf(r: Rect, tile: &cadcraft_engine::ModelTile) -> Xf {
    Xf::of_view(r, &tile.view)
}

/// The tiles other than the current one (each with its own view, clipped to it), then the
/// tile borders: thin, and heavy around the current tile.
pub(super) fn draw_tiles(app: &CadApp, ui: &egui::Ui, tiles: &[(Rect, cadcraft_engine::ModelTile)]) {
    let t = Tokens::get();
    let bg = Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b());
    for (r, tile) in tiles.iter().filter(|(r, tile)| !tile.active && r.width() >= 1.0 && r.height() >= 1.0) {
        let p = ui.painter_at(*r);
        let xf = tile_xf(*r, tile);
        p.rect_filled(*r, 0.0, t.canvas);
        draw_grid(app, &p, &xf);
        if let Some(list) = &app.canvas.list {
            draw_list(&p, &xf, list, bg, app.session.settings.lwdisplay);
        }
        viewport_label(&p, *r, super::view_name(&xf));
    }
    let p = ui.painter();
    for (r, tile) in tiles {
        let (w, c) = if tile.active { (2.0, t.accent) } else { (1.0, t.border) };
        p.rect_stroke(*r, 0.0, Stroke::new(w, c), egui::StrokeKind::Outside);
    }
}

/// A small padlock, drawn in code: body plus shackle.
pub(super) fn draw_lock(p: &egui::Painter, c: Pos2, color: Color32) {
    p.rect_filled(Rect::from_center_size(c + vec2(0.0, 1.5), vec2(7.0, 5.0)), 1.0, color);
    p.add(Shape::line(
        vec![pos2(c.x - 2.0, c.y - 1.0), pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y - 1.0)],
        Stroke::new(1.2, color),
    ));
}

/// The UCS icon: its X and Y arms along the current UCS's axes, with a square at the corner for
/// the World UCS.
/// The UCS icon's axis colours: X red, Y green, Z blue, dark enough to read on white paper and
/// light enough on a dark model background. The letters say which arm is which as well.
const AXIS_X: Color32 = Color32::from_rgb(0xd9, 0x44, 0x3c);
const AXIS_Y: Color32 = Color32::from_rgb(0x2e, 0xa0, 0x4c);
const AXIS_Z: Color32 = Color32::from_rgb(0x3a, 0x7b, 0xd5);

/// The UCS icon at `at`, its arms in the axis colours; `bg`, the colour under it, gives the origin
/// box dark ink on a light background.
pub(super) fn draw_ucs_icon(p: &egui::Painter, at: &crate::viewcube::IconPlace, bg: Color32) {
    let t = Tokens::get();
    let ink = if crate::viewcube::is_light(bg) { Color32::from_rgb(0x1e, 0x22, 0x28) } else { t.canvas_ink };
    let (o, x, y) = (at.origin, at.x, at.y);
    let arm = crate::viewcube::ARM;
    let width = 1.5;
    p.line_segment([o, o + x * arm], Stroke::new(width, AXIS_X));
    p.line_segment([o, o + y * arm], Stroke::new(width, AXIS_Y));
    if at.world {
        let h = 4.5;
        let square = vec![o + (x + y) * h, o + (x - y) * h, o - (x + y) * h, o - (x - y) * h];
        p.add(Shape::closed_line(square, Stroke::new(1.0, ink)));
    }
    let f = egui::FontId::proportional(13.0);
    p.text(o + x * (arm + 10.0), egui::Align2::CENTER_CENTER, crate::tl!("X"), f.clone(), AXIS_X);
    p.text(o + y * (arm + 10.0), egui::Align2::CENTER_CENTER, crate::tl!("Y"), f.clone(), AXIS_Y);
    // In a 3D view, the Z arm too.
    if let Some(z) = at.z {
        p.line_segment([o, o + z * arm], Stroke::new(width, AXIS_Z));
        p.text(o + z * (arm + 10.0), egui::Align2::CENTER_CENTER, crate::tl!("Z"), f, AXIS_Z);
    }
}

/// The label in the view area's upper left corner: the view's name (`Top`, `Front`, `SE
/// Isometric`…, `3D`).
pub(super) fn viewport_label(p: &egui::Painter, rect: Rect, view_name: &str) {
    let t = Tokens::get();
    let at = pos2(rect.left() + 10.0, rect.top() + 8.0);
    let label = format!("+  |  {}  |  {}", crate::i18n::t(view_name), crate::tl!("2D Wireframe"));
    p.text(at, egui::Align2::LEFT_TOP, label, crate::theme::small(), t.canvas_ink);
}

/// The views the view menu of the viewport label offers, as (label, `view.set` preset).
const LABEL_VIEWS: &[(&str, &str)] = &[
    ("Top", "top"),
    ("Bottom", "bottom"),
    ("Left", "left"),
    ("Right", "right"),
    ("Front", "front"),
    ("Back", "back"),
    ("SW Isometric", "sw_isometric"),
    ("SE Isometric", "se_isometric"),
    ("NE Isometric", "ne_isometric"),
    ("NW Isometric", "nw_isometric"),
];

/// The label in the current view area's upper left corner, its view name a menu of the standard
/// views (`view.set`) where the view can turn: the Model tab, or a layout viewport double-clicked
/// into. Elsewhere (a layout sheet) it is the plain label.
/// `bg`: the colour under the label, which picks dark text on a light one.
pub(super) fn viewport_label_menu(app: &mut CadApp, ui: &mut egui::Ui, rect: Rect, view_name: &str, bg: Color32) {
    let can_turn = app.session.state().is_ok_and(|st| st.space == cadcraft_doc::Space::Model || st.mspace.is_some());
    let t = Tokens::get();
    let ink = if crate::viewcube::is_light(bg) { Color32::from_rgb(0x1e, 0x22, 0x28) } else { t.canvas_ink };
    if !can_turn {
        let at = pos2(rect.left() + 10.0, rect.top() + 8.0);
        let label = format!("+  |  {}  |  {}", crate::i18n::t(view_name), crate::tl!("2D Wireframe"));
        let drawn = ui.painter().text(at, egui::Align2::LEFT_TOP, label, crate::theme::small(), ink);
        label_pointer_area(ui, drawn.expand2(vec2(3.0, 2.0)).intersect(rect));
        return;
    }
    let font = crate::theme::small();
    let p = ui.painter_at(rect);
    let at = pos2(rect.left() + 10.0, rect.top() + 8.0);
    let lead = p.layout_no_wrap("+  |  ".to_owned(), font.clone(), ink);
    let name = p.layout_no_wrap(crate::i18n::t(view_name).to_owned(), font.clone(), ink);
    let tail = p.layout_no_wrap(format!("  |  {}", crate::tl!("2D Wireframe")), font, ink);
    let name_at = at + vec2(lead.size().x, 0.0);
    let name_rect = Rect::from_min_size(name_at, name.size()).expand2(vec2(3.0, 2.0));
    let whole = Rect::from_min_size(at, vec2(lead.size().x + name.size().x + tail.size().x, name.size().y)).expand2(vec2(3.0, 2.0));
    label_pointer_area(ui, whole.intersect(rect));
    // Click and drag, as the canvas under it senses both: a press here must not reach the drawing
    // (a selection window), and the pointer shows as a hand, not the crosshair.
    let resp = ui
        .interact(name_rect, ui.scope_id().with("viewport_label_views"), egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::tl!("Standard views"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, crate::i18n::t(view_name)));
    if resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
        p.rect_filled(name_rect, 3.0, t.control_hover);
    }
    let tail_at = name_at + vec2(name.size().x, 0.0);
    p.galley(at, lead, ink);
    p.galley(name_at, name, ink);
    p.galley(tail_at, tail, ink);
    let mut pick = None;
    egui::Popup::menu(&resp).show(|ui| {
        for (label, preset) in LABEL_VIEWS {
            if ui.radio(*label == view_name, crate::i18n::t(label)).clicked() {
                pick = Some(*preset);
                ui.close();
            }
        }
    });
    if let Some(preset) = pick {
        // A failure (a locked viewport) is in the command history: `CadApp::run` echoes it.
        let _ = app.run("view.set", serde_json::json!({ "preset": preset }));
    }
}

/// The whole viewport label takes the pointer (an arrow, not the crosshair; a press does not reach
/// the drawing); only its view name, added on top, acts on a click.
fn label_pointer_area(ui: &mut egui::Ui, r: Rect) {
    let _ = ui.interact(r, ui.scope_id().with("viewport_label"), egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Default);
}

/// The navigation cube for the view area `rect` (sized by it), showing `cam`, and the UCS pill
/// under it.
/// `bg`: the colour under it, which picks its light or dark colours.
pub(super) fn draw_viewcube(app: &mut CadApp, ui: &mut egui::Ui, rect: Rect, cam: cadcraft_geom::Camera3D, bg: Color32) {
    let l = crate::viewcube::Layout::for_area(rect);
    let p = ui.painter_at(rect);
    let pal = crate::viewcube::Palette::for_background(bg);
    crate::viewcube::show(app, ui, &l, cam, pal);
    // UCS pill: the current UCS's name and a down chevron, drawn as lines rather than a "⌄"
    // glyph that a UI font may lack (it showed as a box, #1541).
    let pill = l.pill;
    p.rect_filled(pill, 8.0, pal.pill);
    let ink = pal.pill_ink;
    let label = p.layout_no_wrap(ucs_pill_text(app), crate::theme::small(), ink);
    let (gap, chevron) = (4.0, 6.0);
    let left = pill.center().x - (label.size().x + gap + chevron) / 2.0;
    let mid = pill.center().y;
    p.galley(pos2(left, mid - label.size().y / 2.0), label.clone(), ink);
    let x = left + label.size().x + gap;
    p.line(vec![pos2(x, mid - 1.5), pos2(x + chevron / 2.0, mid + 1.5), pos2(x + chevron, mid - 1.5)], Stroke::new(1.2, ink));
}

/// The ViewCube pill's label: WCS, or the current UCS's name (cut short); the menu arrow is drawn
/// beside it as lines (#1541).
fn ucs_pill_text(app: &CadApp) -> String {
    let (u, name) = app.session.ucs_named();
    if u.is_world() && name.is_empty() {
        return crate::tl!("WCS").to_string();
    }
    let n = if name.is_empty() { crate::tl!("Unnamed").to_string() } else { name };
    if n.chars().count() > 8 { n.chars().take(7).chain(std::iter::once('…')).collect() } else { n }
}
