//! The navigation cube: a bevelled 3D cube whose 26 parts (6 faces, 12 edges, 8 corners) turn
//! the view, a compass ring to drag about world Z, roll arrows, the four neighbour triangles of a
//! face view, and Home. It shows the view of the area it sits in (the drawing area, the current
//! tile or the active layout viewport) and is sized by that area ([`cube_scale`]). Clicks act
//! through commands (`view.set`, `view.roll`, `plan`, `zoom.extents`); drags turn the view as
//! they go, the way a realtime pan moves it.

use cadcraft_geom::camera::{build_beveled_cube, face_text_axes};
use cadcraft_geom::{Camera3D, Vec2, Vec3, point_in_polygon};
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use serde_json::json;

use crate::CadApp;

/// Degrees of orbit per point of a drag on the cube.
const CUBE_DRAG_DEG_PER_POINT: f64 = 0.5;

/// The smaller side of a view area at and above which the cube has its full size.
const FULL_SIZE_SIDE: f32 = 700.0;
/// The smallest the cube gets, relative to full size.
const MIN_SCALE: f32 = 0.4;

/// The cube's size for a view area: in proportion to the area's smaller side, full size from
/// [`FULL_SIZE_SIDE`] up and never below [`MIN_SCALE`].
pub fn cube_scale(area: Rect) -> f32 {
    let side = area.width().min(area.height());
    if side.is_finite() { (side / FULL_SIZE_SIDE).clamp(MIN_SCALE, 1.0) } else { 1.0 }
}

/// The cube's dimensions at full size, in points.
pub const RING_RADIUS: f32 = 58.0;
pub const RING_THICKNESS: f32 = 9.0;
/// Half-extent of the 3D navigation cube in screen/world units.
pub const CUBE_HALF: f64 = 26.0;
/// Bevel inset fraction (`0 < ew < 0.45`) of the 3D navigation cube edges/corners.
pub const CUBE_BEVEL: f64 = 0.22;
/// Radial distance (gap) between compass ring outer edge and roll arrows.
pub const ROLL_ARROW_GAP: f32 = 20.0;
/// Radial thickness of the curved roll arrows (slender shaft).
pub const ROLL_ARROW_WIDTH: f32 = 4.8;
/// Angular span of roll arrows in degrees.
pub const ROLL_ARROW_START_DEG: f32 = 62.0;
pub const ROLL_ARROW_END_DEG: f32 = 39.0;

/// Where the navigation cube's parts are on the canvas.
#[derive(Clone, Debug)]
pub struct Layout {
    pub center: Pos2,
    /// Size relative to the full-size cube ([`cube_scale`]).
    pub scale: f32,
    /// The view area the cube belongs to: it is drawn and takes the pointer only inside it.
    pub area: Rect,
    /// Radius of the compass ring's centre line.
    pub ring: f32,
    /// Radius of the outer edge of the roll arrows: the disc within it is the cube's.
    pub outer: f32,
    pub face: Rect,
    pub home: Rect,
    pub roll_ccw: Rect,
    pub roll_cw: Rect,
    /// 4 Orthogonal directional navigation triangles around the cube edges.
    pub dir_top: [Pos2; 3],
    pub dir_bottom: [Pos2; 3],
    pub dir_left: [Pos2; 3],
    pub dir_right: [Pos2; 3],
    /// Curved CW / CCW roll arrow polygons & arcs.
    pub cw_poly: Vec<Pos2>,
    pub cw_outer: Vec<Pos2>,
    pub cw_inner: Vec<Pos2>,
    pub cw_head: [Pos2; 3],
    pub ccw_poly: Vec<Pos2>,
    pub ccw_outer: Vec<Pos2>,
    pub ccw_inner: Vec<Pos2>,
    pub ccw_head: [Pos2; 3],
    /// The "WCS" coordinate-system menu under the cube.
    pub pill: Rect,
    /// Everything that belongs to the cube (the area kept away from the canvas).
    pub bounds: Rect,
}

impl Layout {
    /// The cube at full size in the upper right corner of `canvas`.
    pub fn new(canvas: Rect) -> Self {
        Self::in_area(canvas, 1.0)
    }

    /// The cube for the view area `area` (the drawing area, a tile or a layout viewport on
    /// screen), sized by its smaller side ([`cube_scale`]).
    pub fn for_area(area: Rect) -> Self {
        Self::in_area(area, cube_scale(area))
    }

    /// The cube at `s` times full size in the upper right corner of `area`.
    pub fn in_area(area: Rect, s: f32) -> Self {
        let center = pos2(area.right() - 116.0 * s, area.top() + 106.0 * s);
        let ring = RING_RADIUS * s;
        let ring_outer = ring + RING_THICKNESS * s * 0.5;
        let r_inner = ring_outer + ROLL_ARROW_GAP * s;
        let r_outer = r_inner + ROLL_ARROW_WIDTH * s;
        let (dir_top, dir_bottom, dir_left, dir_right) = directional_triangles_for_cam(center, &Camera3D::TOP, s);
        let (cw_poly, cw_outer, cw_inner, cw_head) =
            build_curved_arrow_data(center, r_inner, r_outer, ROLL_ARROW_START_DEG, ROLL_ARROW_END_DEG, true);
        let (ccw_poly, ccw_outer, ccw_inner, ccw_head) = mirror_arrow_data(center, &cw_poly, &cw_outer, &cw_inner, &cw_head);
        let roll_cw = poly_bounding_rect(&cw_poly);
        let roll_ccw = poly_bounding_rect(&ccw_poly);
        let bounds_radius = 108.0 * s;
        Layout {
            center,
            scale: s,
            area,
            ring,
            outer: r_outer,
            face: Rect::from_center_size(center, vec2(44.0, 44.0) * s),
            home: Rect::from_center_size(center + vec2(-86.0, -82.0) * s, vec2(20.0, 20.0) * s),
            roll_ccw,
            roll_cw,
            dir_top,
            dir_bottom,
            dir_left,
            dir_right,
            cw_poly,
            cw_outer,
            cw_inner,
            cw_head,
            ccw_poly,
            ccw_outer,
            ccw_inner,
            ccw_head,
            pill: Rect::from_center_size(center + vec2(0.0, ring + 26.0 * s), vec2(56.0, 16.0) * s.max(0.6)),
            bounds: Rect::from_center_size(center, vec2(2.0 * bounds_radius, 2.0 * bounds_radius)),
        }
    }

    /// Hit-test using default Top camera.
    pub fn part_at(&self, p: Pos2) -> Option<Part> {
        self.part_at_cam(p, &Camera3D::TOP)
    }

    /// The 4 navigation triangles, turned with the face the view looks at.
    pub fn dir_triangles(&self, cam: &Camera3D) -> ([Pos2; 3], [Pos2; 3], [Pos2; 3], [Pos2; 3]) {
        directional_triangles_for_cam(self.center, cam, self.scale)
    }

    /// The screen direction (`up`, `down`, `left` or `right`) a navigation triangle points to as
    /// drawn: the triangles turn with a twisted view, the neighbour views go by the screen.
    pub fn neighbor_toward(&self, cam: &Camera3D, part: Part) -> &'static str {
        let (t, b, l, r) = self.dir_triangles(cam);
        let tri = match part {
            Part::DirBottom => b,
            Part::DirLeft => l,
            Part::DirRight => r,
            _ => t,
        };
        let c = tri.iter().fold(vec2(0.0, 0.0), |a, p| a + p.to_vec2()) / 3.0;
        let d = c - self.center.to_vec2();
        if d.x.abs() > d.y.abs() {
            if d.x > 0.0 { "right" } else { "left" }
        } else if d.y > 0.0 {
            "down"
        } else {
            "up"
        }
    }

    /// Hit-test `p` against the 3D projected beveled cube, compass ring, roll buttons,
    /// directional triangles and home icon.
    pub fn part_at_cam(&self, p: Pos2, cam: &Camera3D) -> Option<Part> {
        if !self.area.contains(p) {
            return None;
        }
        if self.home.contains(p) {
            return Some(Part::Home);
        }
        if point_in_poly(&self.ccw_poly, p) {
            return Some(Part::RollCcw);
        }
        if point_in_poly(&self.cw_poly, p) {
            return Some(Part::RollCw);
        }
        if cam.is_orthogonal() {
            let (dir_top, dir_bottom, dir_left, dir_right) = self.dir_triangles(cam);
            if point_in_tri(p, &dir_top) {
                return Some(Part::DirTop);
            }
            if point_in_tri(p, &dir_bottom) {
                return Some(Part::DirBottom);
            }
            if point_in_tri(p, &dir_left) {
                return Some(Part::DirLeft);
            }
            if point_in_tri(p, &dir_right) {
                return Some(Part::DirRight);
            }
        }
        if let Some(part_name) = hit_beveled_cube(self.center, cam, self.scale, p) {
            if part_name == "top" && cam.is_plan() {
                return Some(Part::Face);
            }
            return Some(Part::Cube(part_name));
        }
        let d = p.distance(self.center);
        let tol = 10.0 * self.scale;
        ((self.ring - tol..=self.ring + tol).contains(&d)).then_some(Part::Ring)
    }
}

/// Interactive part of the navigation cube widget under the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Face,
    Cube(&'static str),
    Home,
    Ring,
    RollCcw,
    RollCw,
    DirTop,
    DirBottom,
    DirLeft,
    DirRight,
}

impl Part {
    /// Hover tooltip text for this navigation cube part.
    fn tip(self) -> &'static str {
        match self {
            Part::Face => "Top: plan view of the drawing (zoom extents)",
            Part::Cube(name) => name,
            Part::Home => "Home: top view of the whole drawing (zoom extents)",
            Part::Ring => "Compass: drag to orbit around World Z, or click N/E/S/W",
            Part::RollCcw => "Roll view 90° counter-clockwise",
            Part::RollCw => "Roll view 90° clockwise",
            Part::DirTop => "Tilt view 90° up",
            Part::DirBottom => "Tilt view 90° down",
            Part::DirLeft => "Tilt view 90° left",
            Part::DirRight => "Tilt view 90° right",
        }
    }
}

/// A projected 3D beveled-cube quad sorted back-to-front for painting and hit-testing.
struct ProjectedQuad {
    pts: [Pos2; 4],
    poly_world: [Vec2; 4],
    centroid: Vec3,
    part: &'static str,
    is_main_face: bool,
    depth: f64,
    facing: f64,
    shade: f32,
}

/// Project visible beveled-cube quads onto screen coordinates around `center` for `cam`,
/// culling backfaces and shallow edge-on slivers (`facing <= 0.075`) and sorting back-to-front.
fn project_cube_quads(center: Pos2, cam: &Camera3D, s: f32) -> Vec<ProjectedQuad> {
    let quads = build_beveled_cube(CUBE_HALF * f64::from(s), CUBE_BEVEL);
    let mut out = Vec::with_capacity(quads.len());
    for q in quads {
        // Backface culling: normal must face toward the viewer (-cam.z).
        // Use a ~4.3° threshold (0.075) so nearly edge-on faces at tiny tilt angles
        // do not appear as 1-pixel sliver planes at the top/bottom of the cube.
        let facing = -q.normal.dot(cam.z);
        if facing <= 0.075 {
            continue;
        }
        let mut pts = [Pos2::ZERO; 4];
        let mut poly_world = [Vec2::ZERO; 4];
        let mut centroid = Vec3::ZERO;
        for (idx, v) in q.verts.iter().enumerate() {
            centroid = centroid + *v * 0.25;
            let uv = cam.project_point(*v, Vec2::ZERO);
            if let Some(slot) = pts.get_mut(idx) {
                *slot = pos2(center.x + uv.x as f32, center.y - uv.y as f32);
            }
            if let Some(wslot) = poly_world.get_mut(idx) {
                *wslot = Vec2::new(uv.x, -uv.y);
            }
        }
        let depth = centroid.dot(cam.z);
        let shade = facing.clamp(0.25, 1.0) as f32;
        out.push(ProjectedQuad { pts, poly_world, centroid, part: q.part, is_main_face: q.is_main_face, depth, facing, shade });
    }
    // Painter's algorithm: furthest (largest dot with cam.z) drawn first.
    out.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Return the topmost visible beveled-cube zone (`"top"`, `"front_right"`, `"top_front_right"`, etc.) containing `p`.
fn hit_beveled_cube(center: Pos2, cam: &Camera3D, s: f32, p: Pos2) -> Option<&'static str> {
    let local = Vec2::new(f64::from(p.x - center.x), f64::from(p.y - center.y));
    let quads = project_cube_quads(center, cam, s);
    // Check front-to-back (reverse of draw order).
    for q in quads.iter().rev() {
        if point_in_polygon(&q.poly_world, local) {
            return Some(q.part);
        }
    }
    None
}

/// The cube's colours for the background it sits on: light parts and dark text on a light one
/// (a layout's paper, a light model background), dark parts and light text on a dark one.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    ring: Color32,
    ring_hot: Color32,
    ring_outer: Color32,
    ring_inner: Color32,
    /// The compass letters, the Home house and the pill's text.
    ink: Color32,
    arrow: Color32,
    arrow_hot: Color32,
    arrow_edge: Color32,
    cube_edge: Color32,
    /// Grey level of a cube face fully lit, and how much darker the shading makes it.
    face_lit: f32,
    face_shade: f32,
    /// The UCS pill under the cube.
    pub pill: Color32,
    pub pill_ink: Color32,
}

/// The colour of a hovered part, on either background.
const HOT: Color32 = Color32::from_rgb(0x6e, 0xa8, 0xe5);

impl Palette {
    const DARK: Palette = Palette {
        ring: Color32::from_rgb(0x48, 0x50, 0x5c),
        ring_hot: Color32::from_rgb(0x5c, 0x67, 0x7c),
        ring_outer: Color32::from_rgb(0x5c, 0x65, 0x72),
        ring_inner: Color32::from_rgb(0x38, 0x3d, 0x46),
        ink: Color32::from_rgb(0xd2, 0xd6, 0xdc),
        arrow: Color32::from_rgb(0x4a, 0x52, 0x60),
        arrow_hot: HOT,
        arrow_edge: Color32::from_rgb(0x6e, 0x76, 0x86),
        cube_edge: Color32::from_rgb(0x52, 0x56, 0x5e),
        face_lit: 175.0,
        face_shade: 45.0,
        pill: Color32::from_rgb(0x48, 0x50, 0x5c),
        pill_ink: Color32::from_rgb(0xd2, 0xd6, 0xdc),
    };
    const LIGHT: Palette = Palette {
        ring: Color32::from_rgb(0xcb, 0xd0, 0xd8),
        ring_hot: Color32::from_rgb(0xb4, 0xc6, 0xdc),
        ring_outer: Color32::from_rgb(0xe4, 0xe7, 0xec),
        ring_inner: Color32::from_rgb(0xa6, 0xad, 0xb8),
        ink: Color32::from_rgb(0x1e, 0x22, 0x28),
        arrow: Color32::from_rgb(0xbc, 0xc2, 0xcb),
        arrow_hot: HOT,
        arrow_edge: Color32::from_rgb(0x93, 0x9a, 0xa5),
        cube_edge: Color32::from_rgb(0x7d, 0x83, 0x8d),
        face_lit: 222.0,
        face_shade: 40.0,
        pill: Color32::from_rgb(0xcb, 0xd0, 0xd8),
        pill_ink: Color32::from_rgb(0x1e, 0x22, 0x28),
    };

    /// The palette for a cube drawn over `bg`.
    pub fn for_background(bg: Color32) -> Palette {
        if is_light(bg) { Palette::LIGHT } else { Palette::DARK }
    }
}

/// Whether `c` is a light colour (relative luminance over a half), so dark ink reads on it.
pub fn is_light(c: Color32) -> bool {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b()) > 0.5
}

/// Paint the 3D Beveled navigation cube, rotating compass ring, roll buttons, directional triangles
/// and Home button in the colours `pal`, and handle clicks and orbit drags.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui, l: &Layout, cam: Camera3D, pal: Palette) {
    let s = l.scale;
    // The disc out to the roll arrows (the cube, its triangles, the ring, the arrows and the gaps
    // between them) and the strip from the Home button to the left arrow take the pointer, and so
    // does a drag that started there: a click a little off a small part must not reach the drawing
    // under it, and the pointer stays a pointer over the widget instead of turning into the
    // crosshair in its gaps. The corners of its square outside that are drawing, as anywhere else.
    let area = l.bounds.intersect(l.area);
    let home_strip = l.home.union(l.roll_ccw).expand(4.0 * s);
    let on_cube = |p: Pos2| p.distance(l.center) <= l.outer || home_strip.contains(p) || l.part_at_cam(p, &cam).is_some();
    let over_part = ui.ctx().pointer_hover_pos().filter(|p| area.contains(*p)).is_some_and(on_cube);
    let sense = if over_part || app.canvas.viewcube_drag.is_some() { Sense::click_and_drag() } else { Sense::hover() };
    let resp = ui.interact(area, ui.scope_id().with("viewcube"), sense);
    let part = resp.hover_pos().and_then(|p| l.part_at_cam(p, &cam));
    let p = ui.painter_at(l.bounds.union(l.pill).intersect(l.area));

    // 1. Rotating Compass Ring (always robust at all camera angles,
    let ring_col = if part == Some(Part::Ring) { pal.ring_hot } else { pal.ring };
    let half = RING_THICKNESS * s * 0.5;
    p.circle_stroke(l.center, l.ring, Stroke::new(RING_THICKNESS * s, ring_col));
    p.circle_stroke(l.center, l.ring + half, Stroke::new(1.0, pal.ring_outer));
    p.circle_stroke(l.center, l.ring - half, Stroke::new(1.0, pal.ring_inner));

    let dir_xy = cam.compass_dir_xy();
    let f = egui::FontId::proportional((13.5 * s).max(7.0));
    let lc = pal.ink;
    for (label, wx, wy) in [("N", 0.0_f64, 1.0_f64), ("E", 1.0, 0.0), ("S", 0.0, -1.0), ("W", -1.0, 0.0)] {
        let u = wx * dir_xy.y - wy * dir_xy.x;
        let v = wx * dir_xy.x + wy * dir_xy.y;
        let pos = l.center + vec2(u as f32, -v as f32) * l.ring;
        p.text(pos, egui::Align2::CENTER_CENTER, crate::i18n::t(label), f.clone(), lc);
    }

    // 2. 4 Directional Navigation Triangles (visible only in orthogonal main views, rotating with the cube,
    if cam.is_orthogonal() {
        let (dir_top, dir_bottom, dir_left, dir_right) = l.dir_triangles(&cam);
        let (arr_col, arr_hover, arr_edge) = (pal.arrow, pal.arrow_hot, pal.arrow_edge);
        for (tri, is_hot) in [
            (&dir_top, part == Some(Part::DirTop)),
            (&dir_bottom, part == Some(Part::DirBottom)),
            (&dir_left, part == Some(Part::DirLeft)),
            (&dir_right, part == Some(Part::DirRight)),
        ] {
            let fill = if is_hot { arr_hover } else { arr_col };
            p.add(Shape::convex_polygon(tri.to_vec(), fill, Stroke::new(1.0, arr_edge)));
        }
    }

    // 3. Curved 90° Roll Arrows (CCW top-left and CW top-right outside the ring,
    let (arr_col, arr_hover, arr_edge) = (pal.arrow, pal.arrow_hot, pal.arrow_edge);

    let ccw_fill = if part == Some(Part::RollCcw) { arr_hover } else { arr_col };
    paint_curved_arrow(&p, &l.ccw_poly, &l.ccw_outer, &l.ccw_inner, &l.ccw_head, ccw_fill, Stroke::new(1.0, arr_edge));

    let cw_fill = if part == Some(Part::RollCw) { arr_hover } else { arr_col };
    paint_curved_arrow(&p, &l.cw_poly, &l.cw_outer, &l.cw_inner, &l.cw_head, cw_fill, Stroke::new(1.0, arr_edge));

    // 4. 3D Beveled Cube Quads (26 interactive zones).
    let hot_part = match part {
        Some(Part::Face) => Some("top"),
        Some(Part::Cube(name)) => Some(name),
        _ => None,
    };
    let quads = project_cube_quads(l.center, &cam, s);
    let edge_stroke = Stroke::new(0.9, pal.cube_edge);
    for q in &quads {
        let is_hot = hot_part == Some(q.part);
        // The face looking at the viewer is the lightest; bevels and turned faces are darker.
        let dim = if q.is_main_face { 0.0 } else { 25.0 };
        let base = (pal.face_lit - dim - pal.face_shade * (1.0 - q.shade)).clamp(0.0, 245.0) as u8;
        let fill = if is_hot { HOT } else { Color32::from_rgb(base, base.saturating_add(4), base.saturating_add(10)) };
        // Draw quad fill as a 2-triangle Mesh + 4 individual edge segments so epaint's
        // convex_polygon miter-join feathering never shoots horizontal spikes at shallow angles.
        let mut qmesh = egui::Mesh::default();
        for &pt in &q.pts {
            qmesh.vertices.push(egui::epaint::Vertex { pos: pt, uv: egui::epaint::WHITE_UV, color: fill });
        }
        qmesh.indices.extend([0, 1, 2, 0, 2, 3]);
        p.add(Shape::mesh(qmesh));
        for i in 0..4 {
            p.line_segment([q.pts[i], q.pts[(i + 1) % 4]], edge_stroke);
        }
        if q.is_main_face {
            paint_face_text(&p, l.center, &cam, q, s);
        }
    }

    // 5. Home button at the top-left.
    paint_home(&p, l.home, part == Some(Part::Home), s, pal.ink);

    let resp = match part {
        Some(part) => resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(part.tip()),
        None => resp,
    };

    // 6. Dragging the cube or the ring: the turn is worked out from the camera at the start of
    // the drag (not added up frame by frame), so the horizon doesn't drift.
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(press_pos) = resp.interact_pointer_pos()
    {
        let is_ring = l.part_at_cam(press_pos, &cam) == Some(Part::Ring);
        app.canvas.viewcube_drag = Some((press_pos, cam, is_ring));
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let Some((start_pos, cam0, is_ring)) = app.canvas.viewcube_drag
        && let Some(curr_pos) = resp.interact_pointer_pos()
    {
        if is_ring {
            // The angle swept about the ring's centre turns the view about world Z.
            let a0 = -(start_pos.y - l.center.y).atan2(start_pos.x - l.center.x);
            let a1 = -(curr_pos.y - l.center.y).atan2(curr_pos.x - l.center.x);
            let daz_deg = f64::from((a1 - a0).to_degrees());
            crate::canvas::orbit_view(app, &cam0.orbit(daz_deg, 0.0, true));
        } else {
            // A drag on the cube: the whole offset from where it started.
            let delta = curr_pos - start_pos;
            let daz_deg = f64::from(delta.x) * CUBE_DRAG_DEG_PER_POINT;
            let del_deg = -f64::from(delta.y) * CUBE_DRAG_DEG_PER_POINT; // screen y runs down
            crate::canvas::orbit_view(app, &cam0.orbit(daz_deg, del_deg, true));
        }
    }
    if resp.drag_stopped() {
        app.canvas.viewcube_drag = None;
    }

    if resp.clicked() {
        let pressed_on = resp.interact_pointer_pos().and_then(|o| l.part_at_cam(o, &cam));
        match pressed_on {
            Some(Part::Face) => {
                if !viewport_locked(app) {
                    let _ = app.run("plan", json!({}));
                    let _ = app.run("zoom.extents", json!({}));
                }
            }
            Some(Part::Cube(preset)) => {
                let _ = app.run("view.set", json!({"preset": preset}));
            }
            Some(Part::Home) => {
                // Home: the whole drawing from above, untwisted, as the Top face.
                if viewport_locked(app) {
                    app.session.echo("The viewport is locked.");
                } else if app.run("plan", json!({})).is_ok() {
                    let _ = app.run("zoom.extents", json!({}));
                }
            }
            Some(Part::RollCcw) => {
                let _ = app.run("view.roll", json!({"angle": 90.0}));
            }
            Some(Part::RollCw) => {
                let _ = app.run("view.roll", json!({"angle": -90.0}));
            }
            Some(Part::DirTop) => {
                let _ = app.run("view.set", json!({"neighbor": l.neighbor_toward(&cam, Part::DirTop)}));
            }
            Some(Part::DirBottom) => {
                let _ = app.run("view.set", json!({"neighbor": l.neighbor_toward(&cam, Part::DirBottom)}));
            }
            Some(Part::DirLeft) => {
                let _ = app.run("view.set", json!({"neighbor": l.neighbor_toward(&cam, Part::DirLeft)}));
            }
            Some(Part::DirRight) => {
                let _ = app.run("view.set", json!({"neighbor": l.neighbor_toward(&cam, Part::DirRight)}));
            }
            Some(Part::Ring) => {
                // A click on the ring looks from the compass point nearest to it.
                if let Some(o) = resp.interact_pointer_pos() {
                    let preset = compass_preset(&cam, o - l.center);
                    let _ = app.run("view.set", json!({"preset": preset}));
                }
            }
            None => {}
        }
    }

    let mut action = None;
    resp.context_menu(|ui| {
        if ui.button("SE Isometric").clicked() {
            action = Some(("view.set", json!({"preset": "se_isometric"})));
            ui.close();
        }
        if ui.button("Top (Plan View)").clicked() {
            action = Some(("plan", json!({})));
            ui.close();
        }
        if ui.button("Zoom Extents").clicked() {
            action = Some(("zoom.extents", json!({})));
            ui.close();
        }
        ui.separator();
        if ui.button("Hide Navigation Cube").clicked() {
            action = Some(("ui.toggle.viewcube", json!({"on": false})));
            ui.close();
        }
    });
    if let Some((id, params)) = action {
        let _ = app.run(id, params);
    }
    // The WCS pill (painted by the canvas) opens the coordinate-system menu.
    let pill = ui.interact(l.pill, ui.scope_id().with("viewcube_wcs"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
    let pill = pill.on_hover_text("Coordinate system");
    crate::viewcube::ucs_menu(app, egui::Popup::menu(&pill), true);
}

/// Whether the view is a locked layout viewport's (its view can't change).
fn viewport_locked(app: &CadApp) -> bool {
    app.session.state().is_ok_and(|st| st.active_viewport().is_some_and(|(_, v)| v.locked))
}

/// A small house, drawn in code.
fn paint_home(p: &egui::Painter, r: Rect, hot: bool, s: f32, ink: Color32) {
    if hot {
        p.rect_filled(r, 3.0 * s, Color32::from_rgba_unmultiplied(HOT.r(), HOT.g(), HOT.b(), 70));
    }
    let st = Stroke::new((1.3 * s).max(0.8), ink);
    let c = r.center();
    let at = |x: f32, y: f32| c + vec2(x, y) * s;
    p.line(vec![at(-6.5, 0.5), at(0.0, -6.0), at(6.5, 0.5)], st);
    p.line(vec![at(-4.5, -1.0), at(-4.5, 6.0), at(4.5, 6.0), at(4.5, -1.0)], st);
    p.line_segment([at(-1.2, 6.0), at(-1.2, 2.5)], st);
    p.line_segment([at(1.2, 6.0), at(1.2, 2.5)], st);
    p.line_segment([at(-1.2, 2.5), at(1.2, 2.5)], st);
}

/// Paint a main face's translated label onto the face itself, at a size fixed on the cube.
fn paint_face_text(p: &egui::Painter, center: Pos2, cam: &Camera3D, q: &ProjectedQuad, s: f32) {
    // Skip drawing face text when the face is nearly edge-on (< ~12° to the line of sight).
    let facing = q.facing;
    if facing < 0.20 {
        return;
    }
    let key = match q.part {
        "top" => "TOP",
        "bottom" => "BOTTOM",
        "front" => "FRONT",
        "back" => "BACK",
        "left" => "LEFT",
        "right" => "RIGHT",
        other => other,
    };
    let label = crate::i18n::t(key);
    let (u_3d, v_3d) = face_text_axes(q.part);

    let alpha = ((facing - 0.20) / 0.15).clamp(0.0, 1.0);
    let text_col = Color32::from_rgba_unmultiplied(0x22, 0x26, 0x2c, (240.0 * alpha) as u8);
    // Base font size of 13.0 pt matches the on-screen size closely, avoiding heavy downsampling blur.
    let base_font_size = 13.0_f32;
    let galley = p.layout_no_wrap(label.to_owned(), egui::FontId::proportional(base_font_size), text_col);
    let [tex_w, tex_h] = p.ctx().fonts_mut(|f| f.font_image_size());
    if tex_w == 0 || tex_h == 0 {
        return;
    }
    let inv_w = 1.0 / (tex_w as f32);
    let inv_h = 1.0 / (tex_h as f32);

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for row in &galley.rows {
        for v in &row.visuals.mesh.vertices {
            let gx = row.pos.x + v.pos.x;
            let gy = row.pos.y + v.pos.y;
            min_x = min_x.min(gx);
            max_x = max_x.max(gx);
            min_y = min_y.min(gy);
            max_y = max_y.max(gy);
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return;
    }

    let span_x = (max_x - min_x).max(1.0);
    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;

    // Constant 3D scale on the cube face (independent of camera angle):
    // 9.8 3D units nominal font size, clamped so long labels (e.g. BOTTOM, HINTEN, RECHTS)
    // never exceed 86% of the 3D inner face width (`inner_span`).
    let inner_span = (2.0 * (1.0 - CUBE_BEVEL) * CUBE_HALF) as f32 * s;
    let base_scale = 9.8 * s / base_font_size;
    let max_w = inner_span * 0.86;
    let scale = base_scale.min(max_w / span_x);

    let mut mesh = egui::Mesh::default();
    for row in &galley.rows {
        let row_mesh = &row.visuals.mesh;
        let base_idx = mesh.vertices.len() as u32;
        mesh.indices.extend(row_mesh.indices.iter().map(|i| base_idx + *i));
        for v in &row_mesh.vertices {
            let gx = row.pos.x + v.pos.x;
            let gy = row.pos.y + v.pos.y;
            let lx = (gx - cx) * scale;
            let ly = -(gy - cy) * scale;
            let p3 = q.centroid + u_3d * f64::from(lx) + v_3d * f64::from(ly);
            let uv_screen = cam.project_point(p3, Vec2::ZERO);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: pos2(center.x + uv_screen.x as f32, center.y - uv_screen.y as f32),
                uv: pos2(v.uv.x * inv_w, v.uv.y * inv_h),
                color: text_col,
            });
        }
    }
    if !mesh.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

/// The 4 navigation triangles around the face the view looks at, turned with it (and with the
/// view twist).
fn directional_triangles_for_cam(center: Pos2, cam: &Camera3D, s: f32) -> ([Pos2; 3], [Pos2; 3], [Pos2; 3], [Pos2; 3]) {
    let face = match cam.view_name() {
        "Bottom" => "bottom",
        "Front" => "front",
        "Back" => "back",
        "Left" => "left",
        "Right" => "right",
        _ => "top",
    };
    let (u_3d, v_3d) = face_text_axes(face);
    let project = |wx: f32, wy: f32| -> Pos2 {
        let p3 = u_3d * f64::from(wx) + v_3d * f64::from(wy);
        let uv = cam.project_point(p3, Vec2::ZERO);
        pos2(center.x + uv.x as f32, center.y - uv.y as f32)
    };
    let tip = (CUBE_HALF as f32 + 3.5) * s;
    let base = tip + 11.0 * s;
    let hw = 7.5 * s;
    let top = [project(-hw, base), project(hw, base), project(0.0, tip)];
    let bottom = [project(-hw, -base), project(hw, -base), project(0.0, -tip)];
    let left = [project(-base, -hw), project(-base, hw), project(-tip, 0.0)];
    let right = [project(base, -hw), project(base, hw), project(tip, 0.0)];
    (top, bottom, left, right)
}

/// Build vertices for curved roll arrows
fn build_curved_arrow_data(
    center: Pos2,
    r_inner: f32,
    r_outer: f32,
    theta_start_deg: f32,
    theta_end_deg: f32,
    is_cw: bool,
) -> (Vec<Pos2>, Vec<Pos2>, Vec<Pos2>, [Pos2; 3]) {
    let theta_start = theta_start_deg.to_radians();
    let theta_end = theta_end_deg.to_radians();
    let n_pts = 10;
    let r_mid = (r_inner + r_outer) * 0.5;
    let head_len = 7.5_f32.to_radians();
    let head_w = (r_outer - r_inner) * 2.0;

    let mut outer_arc = Vec::with_capacity(n_pts);
    let mut inner_arc = Vec::with_capacity(n_pts);

    for i in 0..n_pts {
        let t = theta_start + (theta_end - theta_start) * (i as f32 / (n_pts - 1) as f32);
        outer_arc.push(pos2(center.x + r_outer * t.cos(), center.y - r_outer * t.sin()));
        inner_arc.push(pos2(center.x + r_inner * t.cos(), center.y - r_inner * t.sin()));
    }

    let (tip, base_outer, base_inner) = if is_cw {
        let tip_theta = theta_end - head_len;
        let tip = pos2(center.x + r_mid * tip_theta.cos(), center.y - r_mid * tip_theta.sin());
        let bo = pos2(center.x + (r_mid + head_w * 0.5) * theta_end.cos(), center.y - (r_mid + head_w * 0.5) * theta_end.sin());
        let bi = pos2(center.x + (r_mid - head_w * 0.5) * theta_end.cos(), center.y - (r_mid - head_w * 0.5) * theta_end.sin());
        (tip, bo, bi)
    } else {
        let tip_theta = theta_end + head_len;
        let tip = pos2(center.x + r_mid * tip_theta.cos(), center.y - r_mid * tip_theta.sin());
        let bo = pos2(center.x + (r_mid + head_w * 0.5) * theta_end.cos(), center.y - (r_mid + head_w * 0.5) * theta_end.sin());
        let bi = pos2(center.x + (r_mid - head_w * 0.5) * theta_end.cos(), center.y - (r_mid - head_w * 0.5) * theta_end.sin());
        (tip, bo, bi)
    };

    let mut poly = Vec::with_capacity(n_pts * 2 + 3);
    poly.extend(outer_arc.iter().copied());
    poly.push(base_outer);
    poly.push(tip);
    poly.push(base_inner);
    let mut inner_rev = inner_arc.clone();
    inner_rev.reverse();
    poly.extend(inner_rev);

    (poly, outer_arc, inner_arc, [base_outer, tip, base_inner])
}

/// Mirror a curved roll arrow horizontally across `center.x` (CW -> CCW).
fn mirror_arrow_data(center: Pos2, poly: &[Pos2], outer: &[Pos2], inner: &[Pos2], head: &[Pos2; 3]) -> (Vec<Pos2>, Vec<Pos2>, Vec<Pos2>, [Pos2; 3]) {
    let mirror = |p: Pos2| pos2(2.0 * center.x - p.x, p.y);
    let m_poly = poly.iter().copied().map(mirror).collect();
    let m_outer = outer.iter().copied().map(mirror).collect();
    let m_inner = inner.iter().copied().map(mirror).collect();
    let m_head = [mirror(head[0]), mirror(head[1]), mirror(head[2])];
    (m_poly, m_outer, m_inner, m_head)
}

/// Build a non-convex triangle strip mesh for a curved roll arrow shaft and head.
fn curved_arrow_mesh(outer: &[Pos2], inner: &[Pos2], head: &[Pos2; 3], color: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let n = outer.len().min(inner.len());
    for &pt in outer.iter().take(n) {
        mesh.vertices.push(egui::epaint::Vertex { pos: pt, uv: egui::epaint::WHITE_UV, color });
    }
    for &pt in inner.iter().take(n) {
        mesh.vertices.push(egui::epaint::Vertex { pos: pt, uv: egui::epaint::WHITE_UV, color });
    }
    for i in 0..(n.saturating_sub(1)) as u32 {
        let o0 = i;
        let o1 = i + 1;
        let i0 = n as u32 + i;
        let i1 = n as u32 + i + 1;
        mesh.indices.extend([o0, o1, i0, i0, o1, i1]);
    }
    let base_idx = mesh.vertices.len() as u32;
    mesh.vertices.push(egui::epaint::Vertex { pos: head[0], uv: egui::epaint::WHITE_UV, color });
    mesh.vertices.push(egui::epaint::Vertex { pos: head[1], uv: egui::epaint::WHITE_UV, color });
    mesh.vertices.push(egui::epaint::Vertex { pos: head[2], uv: egui::epaint::WHITE_UV, color });
    mesh.indices.extend([base_idx, base_idx + 1, base_idx + 2]);
    mesh
}

/// Paint a curved 90° roll arrow fill and outline.
fn paint_curved_arrow(p: &egui::Painter, poly: &[Pos2], outer: &[Pos2], inner: &[Pos2], head: &[Pos2; 3], fill: Color32, stroke: Stroke) {
    p.add(Shape::mesh(curved_arrow_mesh(outer, inner, head, fill)));
    p.add(Shape::closed_line(poly.to_vec(), stroke));
}

/// Tight bounding rectangle enclosing `pts`.
fn poly_bounding_rect(pts: &[Pos2]) -> Rect {
    let mut r = Rect::NOTHING;
    for pt in pts {
        r.extend_with(*pt);
    }
    r
}

/// Ray-casting point-in-polygon test in screen coordinates.
fn point_in_poly(pts: &[Pos2], p: Pos2) -> bool {
    let mut inside = false;
    let mut j = pts.len().saturating_sub(1);
    for i in 0..pts.len() {
        let (pi, pj) = (pts[i], pts[j]);
        if ((pi.y > p.y) != (pj.y > p.y)) && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y + 1e-12) + pi.x) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Point-in-triangle test in screen coordinates.
fn point_in_tri(p: Pos2, t: &[Pos2; 3]) -> bool {
    let (p1, p2, p3) = (t[0], t[1], t[2]);
    let sign = |a: Pos2, b: Pos2, c: Pos2| (a.x - c.x) * (b.y - c.y) - (b.x - c.x) * (a.y - c.y);
    let d1 = sign(p, p1, p2);
    let d2 = sign(p, p2, p3);
    let d3 = sign(p, p3, p1);
    let has_neg = (d1 < -1e-4) || (d2 < -1e-4) || (d3 < -1e-4);
    let has_pos = (d1 > 1e-4) || (d2 > 1e-4) || (d3 > 1e-4);
    !(has_neg && has_pos)
}

/// The side view to look from for a click on the compass ring at `offset` from its centre: the
/// one of N, E, S, W whose label (placed as the ring paints it) is nearest.
fn compass_preset(cam: &Camera3D, offset: egui::Vec2) -> &'static str {
    let dir_xy = cam.compass_dir_xy();
    let at = Vec2::new(f64::from(offset.x), -f64::from(offset.y));
    let mut best = ("back", f64::NEG_INFINITY);
    for (preset, wx, wy) in [("back", 0.0_f64, 1.0_f64), ("right", 1.0, 0.0), ("front", 0.0, -1.0), ("left", -1.0, 0.0)] {
        let label = Vec2::new(wx * dir_xy.y - wy * dir_xy.x, wx * dir_xy.x + wy * dir_xy.y);
        let score = label.dot(at);
        if score > best.1 {
            best = (preset, score);
        }
    }
    best.0
}
