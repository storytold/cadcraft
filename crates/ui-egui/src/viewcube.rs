//! The navigation overlays on the drawing area: the ViewCube (Top face, Home, compass ring and
//! the UCS menu) and the UCS icon.
//!
//! Every overlay registers a widget that senses clicks *and* drags, so egui hands the pointer to
//! the overlay instead of the canvas underneath (a click on the ViewCube must never also pick or
//! start a selection window in the drawing). What the overlays do goes through commands:
//! `zoom.extents` (Top face, Home), `ui.toggle.viewcube`, `ui.toggle.ucsicon`, `ucs`.
//!
//! CADCraft's model view is a 2D plan view: there is no view twist and no 3D view direction yet,
//! so the compass ring explains that instead of rotating. The UCS menu lists World and the
//! drawing's named UCSs.

use craft::ui::contract::overlay::Anchor;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer, Trigger};
use craft::ui::display::Divider;
use craft::ui::menu::{Menu, MenuItem};
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::json;

use crate::CadApp;
use crate::theme::Tokens;

/// Shown when the compass ring is clicked or dragged.
pub const NO_TWIST: &str = "ViewCube: rotating the view needs a view twist, which the 2D plan view doesn't support yet.";

/// Where the ViewCube's parts are on the canvas.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub center: Pos2,
    /// Radius of the compass ring's centre line.
    pub ring: f32,
    pub face: Rect,
    pub home: Rect,
    /// The "WCS" coordinate-system menu under the cube.
    pub pill: Rect,
    /// Everything that belongs to the cube (the area kept away from the canvas).
    pub bounds: Rect,
}

impl Layout {
    pub fn new(canvas: Rect) -> Self {
        let center = pos2(canvas.right() - 92.0, canvas.top() + 82.0);
        let ring = 58.0;
        Layout {
            center,
            ring,
            face: Rect::from_center_size(center, vec2(44.0, 44.0)),
            home: Rect::from_center_size(center + vec2(-ring + 2.0, -ring + 2.0), vec2(20.0, 20.0)),
            pill: Rect::from_center_size(center + vec2(0.0, ring + 26.0), vec2(84.0, 16.0)),
            bounds: Rect::from_center_size(center, vec2(2.0 * (ring + 10.0), 2.0 * (ring + 10.0))),
        }
    }

    /// The part of the cube at `p` (not the pill, which is its own widget).
    pub fn part_at(&self, p: Pos2) -> Option<Part> {
        if self.home.contains(p) {
            return Some(Part::Home);
        }
        if self.face.contains(p) {
            return Some(Part::Face);
        }
        let d = p.distance(self.center);
        ((self.ring - 10.0..=self.ring + 10.0).contains(&d)).then_some(Part::Ring)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Face,
    Home,
    Ring,
}

impl Part {
    fn tip(self) -> &'static str {
        match self {
            Part::Face => "Top: plan view of the drawing (zoom extents)",
            Part::Home => "Home: zoom to the drawing extents",
            Part::Ring => "Compass: view rotation isn't available in the 2D plan view yet",
        }
    }
}

/// Paint the ViewCube's ring, compass letters, Top face and Home button, and handle the pointer.
/// The canvas paints the WCS pill itself; this returns the pointer's part for its highlight.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui, l: &Layout) {
    let resp = crate::canvas::of_this_drawing(app, ui.interact(l.bounds, ui.scope_id().with("viewcube"), Sense::click_and_drag()));
    let part = resp.hover_pos().and_then(|p| l.part_at(p));
    let p = ui.painter_at(l.bounds.union(l.pill));
    let ring_col = if part == Some(Part::Ring) { Color32::from_rgb(0x5c, 0x67, 0x7c) } else { Color32::from_rgb(0x48, 0x50, 0x5c) };
    p.circle_stroke(l.center, l.ring, Stroke::new(9.0, ring_col));
    p.circle_stroke(l.center, l.ring + 4.5, Stroke::new(1.0, Color32::from_rgb(0x5c, 0x65, 0x72)));
    let f = egui::FontId::proportional(17.0);
    let lc = Color32::from_rgb(0xc8, 0xcc, 0xd2);
    let c = l.center;
    let ring = l.ring;
    p.text(c + vec2(0.0, -ring - 1.0), egui::Align2::CENTER_CENTER, crate::tl!("N"), f.clone(), lc);
    p.text(c + vec2(0.0, ring + 1.0), egui::Align2::CENTER_CENTER, crate::tl!("S"), f.clone(), lc);
    p.text(c + vec2(ring + 1.0, 0.0), egui::Align2::CENTER_CENTER, crate::tl!("E"), f.clone(), lc);
    p.text(c + vec2(-ring - 1.0, 0.0), egui::Align2::CENTER_CENTER, crate::tl!("W"), f, lc);
    let face_col = if part == Some(Part::Face) { Color32::from_rgb(0xb8, 0xbc, 0xc2) } else { Color32::from_rgb(0x9a, 0x9e, 0xa4) };
    p.rect_filled(l.face, 2.0, face_col);
    p.rect_stroke(l.face, 2.0, Stroke::new(1.0, Color32::from_rgb(0x6c, 0x70, 0x76)), egui::StrokeKind::Inside);
    p.text(c, egui::Align2::CENTER_CENTER, crate::tl!("TOP"), egui::FontId::proportional(13.0), Color32::from_rgb(0x50, 0x54, 0x5a));
    paint_home(&p, l.home, part == Some(Part::Home));

    let resp = match part {
        Some(part) => resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(part.tip()),
        None => resp,
    };
    let pressed_on = resp.interact_pointer_pos().and_then(|o| l.part_at(o));
    if resp.clicked() {
        match pressed_on {
            Some(Part::Face | Part::Home) => {
                let _ = app.run("zoom.extents", json!({}));
            }
            Some(Part::Ring) => app.session.echo(NO_TWIST),
            None => {}
        }
    }
    if resp.drag_started() && pressed_on == Some(Part::Ring) {
        app.session.echo(NO_TWIST);
    }
    let mut action = None;
    crate::framework::context_menu(ui, "ViewCube", &resp, "viewcube_menu", |ui| {
        if MenuItem::new("Home").show(ui).ran {
            action = Some(("zoom.extents", json!({})));
        }
        if MenuItem::new("Hide ViewCube").show(ui).ran {
            action = Some(("ui.toggle.viewcube", json!({"on": false})));
        }
    });
    if let Some((id, params)) = action {
        let _ = app.run(id, params);
    }
    // The UCS pill (painted by the canvas, wide enough for a cut-short UCS name) opens the
    // coordinate-system menu.
    let pill = crate::canvas::of_this_drawing(app, ui.interact(l.pill, ui.scope_id().with("viewcube_wcs"), Sense::click_and_drag()));
    let pill = pill.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(crate::tl!("Coordinate system"));
    ucs_menu(app, ui, Menu::new(crate::tl!("Coordinate system")).id_salt("ucs_pill").opened_by(&pill, Trigger::Click));
}

/// A small house, drawn in code.
fn paint_home(p: &egui::Painter, r: Rect, hot: bool) {
    let t = Tokens::get();
    if hot {
        p.rect_filled(r, 3.0, t.control_hover);
    }
    let st = Stroke::new(1.3, if hot { t.text } else { t.canvas_ink });
    let c = r.center();
    let roof = [c + vec2(-6.5, 0.5), c + vec2(0.0, -6.0), c + vec2(6.5, 0.5)];
    p.line(roof.to_vec(), st);
    p.line(vec![c + vec2(-4.5, -1.0), c + vec2(-4.5, 6.0), c + vec2(4.5, 6.0), c + vec2(4.5, -1.0)], st);
    p.line_segment([c + vec2(-1.2, 6.0), c + vec2(-1.2, 2.5)], st);
    p.line_segment([c + vec2(1.2, 6.0), c + vec2(1.2, 2.5)], st);
    p.line_segment([c + vec2(-1.2, 2.5), c + vec2(1.2, 2.5)], st);
}

/// How long the UCS icon's arms are, in points.
pub const ARM: f32 = 60.0;
/// How far past an arm's end its X or Y label reaches, in points.
const LABEL: f32 = 16.0;
/// How close to an arm a pointer counts as on the icon, in points.
const HIT: f32 = 8.0;

/// Where the UCS icon is drawn: the point its arms start from, the screen directions of its X
/// and Y arms (unit vectors: the current UCS's axes seen in the plan view) and whether the UCS is
/// the World UCS (the icon then has a square at its corner).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconPlace {
    pub origin: Pos2,
    pub x: egui::Vec2,
    pub y: egui::Vec2,
    pub world: bool,
}

impl IconPlace {
    /// The World UCS's icon at the lower-left corner of the drawing area.
    pub fn corner(canvas: Rect) -> IconPlace {
        IconPlace { origin: pos2(canvas.left() + 36.0, canvas.bottom() - 34.0), x: vec2(1.0, 0.0), y: vec2(0.0, -1.0), world: true }
    }

    /// The icon for the current UCS: at its origin when UCSICON asks for that (ORigin) and the
    /// whole icon fits there, else at the corner. `to_screen` maps a point of the space shown, and
    /// `twist` is the view's twist (radians counterclockwise, `Xf::twist`).
    pub fn of(app: &CadApp, canvas: Rect, twist: f64, to_screen: impl Fn(cadcraft_geom::Vec2) -> Pos2) -> IconPlace {
        let u = app.session.input_ucs();
        // An axis as the screen shows it: a twisted view (DVIEW TWist) turns the arms too.
        let dir = |v: cadcraft_geom::Vec3, or: egui::Vec2| {
            let t = if twist.is_finite() && twist != 0.0 { v.xy().rotate(twist) } else { v.xy() };
            let d = vec2(t.x as f32, -(t.y as f32));
            let l = d.length();
            if l.is_finite() && l > 1e-6 { d / l } else { or }
        };
        let mut place = IconPlace::corner_turned(canvas, dir(u.x, vec2(1.0, 0.0)), dir(u.y, vec2(0.0, -1.0)), u.is_world());
        // At the origin only where the screen shows the space the UCS belongs to (not from paper
        // space into an active viewport).
        let same_space = app.session.space() == app.session.layout_space();
        if app.session.ucsicon_bits() & 2 != 0 && same_space {
            let at = to_screen(u.origin.xy());
            let reach = ARM + LABEL;
            let inner = canvas.shrink(12.0);
            if [at, at + place.x * reach, at + place.y * reach].iter().all(|p| p.x.is_finite() && p.y.is_finite() && inner.contains(*p)) {
                place.origin = at;
            }
        }
        place
    }

    /// The icon with arms along `x` and `y` at the lower-left corner: placed so the arms and their
    /// labels take the corner the World UCS's icon does, whichever way they point.
    pub fn corner_turned(canvas: Rect, x: egui::Vec2, y: egui::Vec2, world: bool) -> IconPlace {
        let home = IconPlace::corner(canvas).origin;
        let reach = ARM + LABEL;
        let (ends_x, ends_y) = ([0.0, x.x * reach, y.x * reach], [0.0, x.y * reach, y.y * reach]);
        // The World icon's arms run right and up from `home`: shift so the turned arms' left and
        // bottom edges sit where those do.
        let left = ends_x.iter().copied().fold(0.0f32, f32::min);
        let bottom = ends_y.iter().copied().fold(0.0f32, f32::max);
        let origin = pos2(home.x - left, home.y - bottom);
        IconPlace { origin: if origin.x.is_finite() && origin.y.is_finite() { origin } else { home }, x, y, world }
    }

    /// The icon's arms out to their labels: the X arm and the Y arm, as screen segments.
    pub fn arms(&self) -> [[Pos2; 2]; 2] {
        let o = self.origin;
        [[o, o + self.x * (ARM + 20.0)], [o, o + self.y * (ARM + 22.0)]]
    }

    /// Rectangles that together lie within [`HIT`] of the arms and cover them from end to end: where a
    /// press finds the icon with no hover before it. An upright arm is one; along a turned arm squares
    /// stand close together, as its box is mostly drawing.
    fn press_zones(&self) -> Vec<Rect> {
        let mut zones = Vec::new();
        for [a, b] in self.arms() {
            let along = (b - a).normalized();
            if along.x.abs() < 1e-3 || along.y.abs() < 1e-3 {
                zones.push(Rect::from_two_pos(a, b).expand2(if along.x.abs() < 1e-3 { vec2(HIT, 0.0) } else { vec2(0.0, HIT) }));
                continue;
            }
            // The largest upright square around a point whose corners are still within reach.
            let side = HIT * std::f32::consts::SQRT_2;
            let steps = ((b - a).length() / (HIT / 2.0)).ceil().max(1.0);
            zones.extend((0..=steps as usize).map(|i| Rect::from_center_size(a + (b - a) * (i as f32 / steps), egui::Vec2::splat(side))));
        }
        zones
    }

    /// Whether `p` is on the icon: within [`HIT`] of an arm (labels included), not merely in the
    /// box around a turned arm.
    pub fn hit(&self, p: Pos2) -> bool {
        self.arms().iter().any(|[a, b]| {
            let ab = *b - *a;
            let t = if ab.length_sq() > 0.0 { ((p - *a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
            (*a + ab * t - p).length() <= HIT
        })
    }
}

/// How the current UCS is named on screen.
fn ucs_label(app: &CadApp) -> String {
    let (u, name) = app.session.ucs_named();
    if u.is_world() && name.is_empty() {
        "World Coordinate System".into()
    } else if name.is_empty() {
        "Unnamed UCS".into()
    } else {
        name
    }
}

/// State for the UCS icon's coordinate-system menu, opened on left-click, secondary click
/// (never a right-button drag ending over an arm), or keyboard request.
#[derive(Clone, Copy, Default)]
struct UcsIconMenuState {
    shown: bool,
    epoch: u64,
    at_pointer: bool,
    last_frame: u64,
}

/// Make the UCS icon clickable: hovering highlights it, a click (either button) or keyboard
/// activation opens the coordinate-system menu.
pub fn ucs_icon(app: &mut CadApp, ui: &mut egui::Ui, canvas: Rect, place: &IconPlace) {
    let t = Tokens::get();
    // The arms' boxes, but only a pointer near an arm takes clicks (a turned arm's box is mostly
    // drawing). The widget stays every frame so its menu, once open, keeps its anchor.
    let rx_id = ui.scope_id().with("ucs_x");
    let ry_id = ui.scope_id().with("ucs_y");
    let ctx = ui.ctx().clone();
    let state_id = ui.scope_id().with("ucs_icon_menu_state");
    let frame = ctx.cumulative_frame_nr();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(&ctx);
    let mut state = ui.data(|d| d.get_temp::<UcsIconMenuState>(state_id)).unwrap_or_default();
    if state.shown && state.last_frame.saturating_add(1) < frame {
        state.shown = false;
    }
    let near = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| place.hit(p));
    let had_focus = ctx.memory(|m| m.has_focus(rx_id) || m.has_focus(ry_id));
    let keep_focusable = had_focus || (state.shown && !state.at_pointer);
    let sense = if near {
        Sense::click_and_drag()
    } else if keep_focusable {
        Sense::focusable_noninteractive()
    } else {
        Sense::hover()
    };
    let [x, y] = place.arms().map(|[a, b]| Rect::from_two_pos(a, b).expand(HIT));
    // A touch presses with no hover before it, and egui gives a press to the widgets of the frame
    // before. A mouse alone has hovered. Not focusable: the arms are the Tab stops.
    let touch = app.touch.used() || ui.input(|i| i.pointer.hover_pos()).is_none();
    let zones = place.press_zones().into_iter().filter(|_| touch).enumerate();
    let touched = zones.map(|(i, zone)| ui.interact(zone, rx_id.with(("press_zone", i)), Sense::CLICK | Sense::DRAG)).reduce(|a, b| a | b);
    let rx = ui.interact(x, rx_id, sense);
    let ry = ui.interact(y, ry_id, sense);
    let arms = rx | ry;
    let arms = touched.map_or(arms.clone(), |touched| arms | touched);
    let mut resp = crate::canvas::of_this_drawing(app, arms);
    if near {
        resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("UCS icon: {}", ucs_label(app)));
    }
    if near && resp.hovered() {
        let o = place.origin;
        let st = Stroke::new(2.0, t.hover);
        let p = ui.painter_at(canvas);
        p.line_segment([o, o + place.x * ARM], st);
        p.line_segment([o, o + place.y * ARM], st);
    }
    if resp.enabled() {
        craft::ui::contract::overlay::offer_context_menu(&ctx, resp.id);
        ctx.accesskit_node_builder(resp.id, |node| node.add_action(egui::accesskit::Action::ShowContextMenu));
    }
    if real {
        // The arms bound a rectangle of drawing as well: pointer clicks count only on an arm, and
        // the right button requires a genuine secondary click rather than a drag ending there.
        // Where the button came up: a finger's pointer is gone in the same frame.
        let on_arm = resp.interact_pointer_pos().is_some_and(|p| place.hit(p));
        let by_left = on_arm && resp.clicked();
        let by_right = on_arm && resp.secondary_clicked();
        let by_key_click = resp.clicked() && resp.interact_pointer_pos().is_none();
        let by_key_activate = resp.has_focus()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) || i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        let by_intent = {
            let mut intents = craft::ui::runtime::keys::intents_of(&ctx, Some(resp.id), false);
            let taken = intents.take(craft::ui::runtime::keys::Intent::ContextMenu);
            if taken {
                craft::ui::runtime::keys::settle(&ctx, Some(resp.id), &intents);
            }
            taken
        };
        let by_egui_context = resp.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
        let by_accesskit_context = ui.input(|i| i.has_accesskit_action_request(resp.id, egui::accesskit::Action::ShowContextMenu));
        let by_key = by_key_click || by_key_activate || by_intent || by_egui_context || by_accesskit_context;
        let was_shown = state.shown;
        let was_at_pointer = state.at_pointer;
        if by_right {
            state.shown = true;
            state.epoch = state.epoch.wrapping_add(1);
            state.at_pointer = true;
        } else if by_left || by_key {
            state.shown = !state.shown;
            if state.shown {
                state.epoch = state.epoch.wrapping_add(1);
                state.at_pointer = by_left;
            } else if was_shown && was_at_pointer {
                crate::framework::return_focus_to_drawing(&ctx);
            }
        }
        state.last_frame = frame;
    }
    if state.shown {
        let mut shown = state.shown;
        let menu_id = egui::Id::unique((state_id, state.epoch));
        let anchor = if state.at_pointer { Anchor::Pointer } else { Anchor::Response };
        let closed = ucs_menu(
            app,
            ui,
            Menu::new(crate::tl!("Coordinate system")).id(menu_id).opened_by(&resp, Trigger::Manual).anchor(anchor).open(Bind::bound(&mut shown)),
        );
        if closed.is_some() {
            shown = false;
        }
        if real {
            state.shown = shown;
            if !shown {
                let icon_hidden = app.session.ucsicon_bits() & 1 == 0;
                if state.at_pointer || icon_hidden {
                    if !matches!(closed, Some(craft::ui::runtime::overlay::CloseReason::FocusLeft(_))) {
                        crate::framework::return_focus_to_drawing(&ctx);
                    }
                } else if !matches!(
                    closed,
                    Some(craft::ui::runtime::overlay::CloseReason::FocusLeft(_) | craft::ui::runtime::overlay::CloseReason::Outside)
                ) {
                    ctx.memory_mut(|m| m.request_focus(resp.id));
                }
            }
            ui.data_mut(|d| d.insert_temp(state_id, state));
        }
    } else if real {
        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
}

/// The coordinate-system menu: World, the drawing's named UCSs (picking one makes it current,
/// through the UCS command) and the icon switch.
fn ucs_menu(app: &mut CadApp, ui: &mut egui::Ui, popup: Menu<'_>) -> Option<craft::ui::runtime::overlay::CloseReason> {
    let (u, current) = app.session.ucs_named();
    let names: Vec<String> = app.session.doc().map(|d| d.ucss.iter().map(|u| u.name.clone()).collect()).unwrap_or_default();
    let mut action: Option<(&str, serde_json::Value)> = None;
    let out = popup.show(ui, |ui, _| {
        if MenuItem::new("World (WCS)").radio_mark(u.is_world() && current.is_empty()).show(ui).ran {
            action = Some(("ucs.world", json!({})));
        }
        for n in &names {
            if MenuItem::new(n.replace('&', "&&")).radio_mark(current.eq_ignore_ascii_case(n)).show(ui).ran {
                action = Some(("ucs", json!({"option": "named", "action": "restore", "name": n})));
            }
        }
        if !u.is_world() && current.is_empty() {
            MenuItem::new("Unnamed").radio_mark(true).enabled(false).show(ui);
        }
        Divider::horizontal().show(ui);
        if MenuItem::new("Hide UCS Icon").show(ui).ran {
            action = Some(("ui.toggle.ucsicon", json!({"on": false})));
        }
    });
    if let Some((id, params)) = action {
        menu_action(app, id, params);
    }
    out.output.closed
}

/// Run a coordinate-system menu pick. A failure is already in the command history:
/// [`CadApp::run`] echoes it (and the icon switch runs UCSICON through it).
fn menu_action(app: &mut CadApp, id: &str, params: serde_json::Value) {
    let _ = app.run(id, params);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;

    /// The app with the sample drawing, laid out once in a 1400×900 window.
    fn app_and_ctx() -> (CadApp, egui::Context) {
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.ui.in_window_menu = true;
        app.start("ui.sample");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut app, &ctx, Vec::new());
        frame(&mut app, &ctx, Vec::new());
        (app, ctx)
    }

    fn frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    /// A real pointer click (move, press, release in separate frames, like the control channel).
    pub(crate) fn click(app: &mut CadApp, ctx: &egui::Context, at: Pos2, button: egui::PointerButton) {
        let m = egui::Modifiers::default();
        frame(app, ctx, vec![egui::Event::PointerMoved(at)]);
        frame(app, ctx, vec![egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: m }]);
        frame(app, ctx, vec![egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: m }]);
        frame(app, ctx, Vec::new());
    }

    /// A menu popup was shown in the last frame.
    fn menu_shown(ctx: &egui::Context) -> bool {
        ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == egui::Order::Foreground))
    }

    fn canvas(app: &CadApp) -> Rect {
        app.canvas.rect.unwrap_or(Rect::NOTHING)
    }

    /// A menu pick that fails (a tilted named UCS) tells the user once, not twice.
    #[test]
    fn a_failed_menu_pick_is_reported_once() {
        let (mut app, _ctx) = app_and_ctx();
        let tilted = cadcraft_engine::doc::Ucs {
            name: "T".into(),
            origin: cadcraft_engine::geom::Vec3::ZERO,
            x_axis: cadcraft_engine::geom::Vec3::new(1.0, 0.0, 0.0),
            y_axis: cadcraft_engine::geom::Vec3::new(0.0, 0.0, 1.0),
        };
        app.session.doc_mut().unwrap().ucss.push(tilted);
        menu_action(&mut app, "ucs", json!({"option": "named", "action": "restore", "name": "T"}));
        let told = app.session.log.iter().filter(|l| l.contains("tilted out of the XY plane")).count();
        assert_eq!(told, 1, "{:?}", app.session.log);
    }

    fn view(app: &CadApp) -> (f64, f64, f64) {
        let v = app.session.state().map(|s| s.view()).unwrap_or_default();
        (v.center.x, v.center.y, v.height)
    }

    #[test]
    fn parts_are_found_where_they_are_drawn() {
        let l = Layout::new(Rect::from_min_size(pos2(200.0, 80.0), vec2(1000.0, 800.0)));
        assert_eq!(l.part_at(l.center), Some(Part::Face));
        assert_eq!(l.part_at(l.home.center()), Some(Part::Home));
        assert_eq!(l.part_at(l.center + vec2(0.0, -l.ring)), Some(Part::Ring), "N");
        assert_eq!(l.part_at(l.center + vec2(l.ring + 3.0, 0.0)), Some(Part::Ring), "E");
        assert_eq!(l.part_at(l.center + vec2(30.0, 30.0)), None, "between the face and the ring");
        assert!(l.bounds.contains_rect(l.home) && l.bounds.contains_rect(l.face));
    }

    #[test]
    fn viewcube_clicks_reach_the_cube_not_the_drawing() {
        let (mut app, ctx) = app_and_ctx();
        let l = Layout::new(canvas(&app));
        let fitted = view(&app);
        // Zoomed in, the Top face fits the drawing again (zoom extents) and nothing is picked.
        let _ = app.run("zoom.in", json!({}));
        assert_ne!(view(&app), fitted);
        click(&mut app, &ctx, l.center, egui::PointerButton::Primary);
        assert_eq!(view(&app), fitted, "Top face zooms to extents");
        assert!(app.session.pending_window.is_none(), "the click didn't start a selection window");
        assert!(app.session.selection().is_empty());
        // Home does the same.
        let _ = app.run("zoom.in", json!({}));
        click(&mut app, &ctx, l.home.center(), egui::PointerButton::Primary);
        assert_eq!(view(&app), fitted, "Home zooms to extents");
        // The ring explains that the 2D view can't rotate, and doesn't touch the drawing.
        click(&mut app, &ctx, l.center + vec2(0.0, -l.ring), egui::PointerButton::Primary);
        assert_eq!(app.session.log.last().map(String::as_str), Some(NO_TWIST));
        assert!(app.session.pending_window.is_none());
        assert_eq!(view(&app), fitted);
        // A click in the drawing still reaches the drawing.
        let empty = canvas(&app).center() + vec2(0.0, -300.0);
        click(&mut app, &ctx, empty, egui::PointerButton::Primary);
        assert!(app.session.pending_window.is_some(), "an empty-space click starts a selection window");
    }

    #[test]
    fn the_ucs_icon_follows_the_ucs() {
        let (mut app, _ctx) = app_and_ctx();
        let c = canvas(&app);
        // A plain mapping: the canvas centre is world (0, 0), one point per unit.
        let to_screen = |p: cadcraft_geom::Vec2| pos2(c.center().x + p.x as f32, c.center().y - p.y as f32);
        let world = IconPlace::of(&app, c, 0.0, to_screen);
        assert!(world.world && (world.x - vec2(1.0, 0.0)).length() < 1e-6 && (world.y - vec2(0.0, -1.0)).length() < 1e-6);
        // At the World origin (on screen, with ORigin on by default).
        assert!((world.origin - c.center()).length() < 1e-3, "{:?} vs {:?}", world.origin, c.center());
        // A view twisted 90° (DVIEW TWist) turns the arms with the drawing: world X points up.
        let twisted = IconPlace::of(&app, c, std::f64::consts::FRAC_PI_2, to_screen);
        assert!((twisted.x - vec2(0.0, -1.0)).length() < 1e-6 && (twisted.y - vec2(-1.0, 0.0)).length() < 1e-6, "{twisted:?}");
        // A UCS turned 90° at (20, 10): the X arm points up the screen, the Y arm left.
        app.run("ucs", json!({"option": "origin", "origin": [20, 10]})).unwrap();
        app.run("ucs", json!({"option": "z", "angle": 90})).unwrap();
        let p = IconPlace::of(&app, c, 0.0, to_screen);
        assert!(!p.world);
        assert!((p.x - vec2(0.0, -1.0)).length() < 1e-6 && (p.y - vec2(-1.0, 0.0)).length() < 1e-6, "{p:?}");
        assert!((p.origin - pos2(c.center().x + 20.0, c.center().y - 10.0)).length() < 1e-3);
        // Its click areas lie along the turned arms.
        assert!(p.hit(p.origin + p.x * 40.0) && p.hit(p.origin + p.y * 40.0));
        // Noorigin, or an origin off screen: the corner, the turned icon in the World icon's place.
        let corner = IconPlace::corner_turned(c, p.x, p.y, false).origin;
        app.run("ucsicon", json!({"origin": false})).unwrap();
        assert_eq!(IconPlace::of(&app, c, 0.0, to_screen).origin, corner);
        app.run("ucsicon", json!({"origin": true})).unwrap();
        app.run("ucs", json!({"option": "origin", "origin": [1e6, 0]})).unwrap();
        assert_eq!(IconPlace::of(&app, c, 0.0, to_screen).origin, corner);
        app.run("ucs", json!({"option": "world"})).unwrap();
        app.run("ucs", json!({"option": "origin", "origin": [1e6, 0]})).unwrap();
        assert_eq!(IconPlace::of(&app, c, 0.0, to_screen).origin, IconPlace::corner(c).origin, "unturned: where it always was");
        // The menu switch turns UCSICON off through its command.
        app.run("ui.toggle.ucsicon", json!({"on": false})).unwrap();
        assert_eq!(app.session.ucsicon_bits() & 1, 0);
        app.run("ui.toggle.ucsicon", json!({})).unwrap();
        assert_eq!(app.session.ucsicon_bits() & 1, 1, "a toggle without `on` flips it");
        app.run("ui.toggle.ucsicon.origin", json!({"on": false})).unwrap();
        assert_eq!(app.session.ucsicon_bits(), 1);
    }

    /// At the corner, a turned icon's arms and labels stay on the canvas at every angle, inside
    /// the World icon's corner box.
    #[test]
    fn a_turned_corner_icon_stays_on_the_canvas() {
        let c = Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0));
        let home = IconPlace::corner(c).origin;
        let reach = ARM + LABEL;
        let (box_left, box_bottom) = (home.x, home.y);
        for deg in (0..360).step_by(15) {
            let a = (deg as f32).to_radians();
            // Screen y runs down: the Y arm is the X arm turned a quarter counterclockwise on screen.
            let (x, y) = (vec2(a.cos(), -a.sin()), vec2(-a.sin(), -a.cos()));
            let p = IconPlace::corner_turned(c, x, y, false);
            for end in [p.origin, p.origin + x * reach, p.origin + y * reach] {
                assert!(c.contains(end), "{deg}°: {end:?} off {c:?}");
                assert!(end.x >= box_left - 1e-3 && end.y <= box_bottom + 1e-3, "{deg}°: {end:?}");
            }
        }
        // Unturned, exactly where the World icon always was.
        assert_eq!(IconPlace::corner_turned(c, vec2(1.0, 0.0), vec2(0.0, -1.0), true).origin, home);
    }

    /// Only a pointer near an arm is on the icon: on a 45° UCS the corner of the arm's box, well
    /// away from the arm, is drawing.
    #[test]
    fn ucs_icon_hits_follow_the_arms_not_their_boxes() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let p = IconPlace { origin: pos2(200.0, 200.0), x: vec2(s, -s), y: vec2(-s, -s), world: false };
        assert!(p.hit(p.origin) && p.hit(p.origin + p.x * 50.0) && p.hit(p.origin + p.y * (ARM + 20.0)));
        assert!(p.hit(p.origin + p.x * 30.0 + p.y * 7.0), "within reach of the X arm");
        // The X arm's box spans 200..257 across; its far corner is 40 points from the arm.
        let box_corner = pos2(200.0 + (ARM + 20.0) * s, 200.0);
        assert!(!p.hit(box_corner), "{box_corner:?}");
        assert!(!p.hit(p.origin + p.x * (ARM + 40.0)), "past the label");
        assert!(!p.hit(pos2(f32::NAN, 0.0)));
    }

    #[test]
    fn ucs_icon_and_wcs_pill_open_the_coordinate_system_menu() {
        let (mut app, ctx) = app_and_ctx();
        // Where the canvas drew it: at the World origin when that is on screen (UCSICON 3).
        let xf = app.canvas.xf.expect("laid out");
        let place = IconPlace::of(&app, canvas(&app), xf.twist, |p| xf.to_screen(p));
        click(&mut app, &ctx, place.origin + place.x * 40.0, egui::PointerButton::Primary);
        assert!(menu_shown(&ctx), "UCS icon menu");
        assert!(app.session.pending_window.is_none(), "the click stayed on the icon");
        let l = Layout::new(canvas(&app));
        click(&mut app, &ctx, l.pill.center(), egui::PointerButton::Primary);
        assert!(menu_shown(&ctx), "WCS menu");
        assert!(app.session.pending_window.is_none());
    }

    #[test]
    fn ucs_icon_ignores_right_drag_and_opens_on_clicks_and_keyboard() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.ui.in_window_menu = true;
        app.start("ui.sample");
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(5);

        let xf = h.state().canvas.xf.expect("laid out");
        let c = canvas(h.state());
        let place = IconPlace::of(h.state(), c, xf.twist, |p| xf.to_screen(p));
        let arm = place.origin + place.x * 40.0;
        let drawing = c.center() + vec2(120.0, -120.0);
        assert!(!place.hit(drawing), "start is in the drawing, away from the icon");
        let m = egui::Modifiers::NONE;
        let ucs_menu_open = |h: &Harness<'_, CadApp>| h.query_by_role_and_label(Role::MenuItem, "Hide UCS Icon").is_some();
        let steps = |h: &mut Harness<'_, CadApp>, n: usize| {
            let ctx = h.ctx.clone();
            for _ in 0..n {
                let mut raw = std::mem::take(h.input_mut());
                h.state_mut().raw_input_hook(&ctx, &mut raw);
                h.state_mut().before_input(&ctx);
                *h.input_mut() = raw;
                h.run_steps(1);
            }
        };
        let tap = |h: &mut Harness<'_, CadApp>, key: egui::Key, modifiers: egui::Modifiers| {
            if modifiers != egui::Modifiers::NONE {
                h.input_mut().events.push(egui::Event::ModifiersChanged(modifiers));
            }
            for pressed in [true, false] {
                h.input_mut().events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
            if modifiers != egui::Modifiers::NONE {
                h.input_mut().events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            }
            steps(h, 3);
        };
        let verify_keyboard_returned_to_drawing = |h: &mut Harness<'_, CadApp>, opener: &str| {
            h.event(egui::Event::PointerMoved(drawing));
            steps(h, 2);
            h.input_mut().events.push(egui::Event::Text("L".into()));
            steps(h, 2);
            assert_eq!(h.state().cmd.buffer, "L", "typing L after {opener} + Escape reaches the command line");
            tap(h, egui::Key::Escape, m);
            assert!(h.state().cmd.buffer.is_empty(), "Escape clears the command line after {opener}");
            tap(h, egui::Key::Enter, m);
            assert!(!ucs_menu_open(h), "Enter after {opener} + Escape does not reopen the UCS menu");
        };

        // Right-button drag starting in the drawing and ending on an arm must not open the menu.
        h.event(egui::Event::PointerMoved(drawing));
        steps(&mut h, 2);
        h.event(egui::Event::PointerButton { pos: drawing, button: egui::PointerButton::Secondary, pressed: true, modifiers: m });
        steps(&mut h, 2);
        h.event(egui::Event::PointerMoved(arm));
        steps(&mut h, 2);
        h.event(egui::Event::PointerButton { pos: arm, button: egui::PointerButton::Secondary, pressed: false, modifiers: m });
        steps(&mut h, 3);
        assert!(!ucs_menu_open(&h), "right-button drag ending on UCS icon must not open its menu");

        // A genuine right-click on an arm still opens the menu, and Escape returns focus to the drawing.
        h.event(egui::Event::PointerMoved(arm));
        steps(&mut h, 2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: arm, button: egui::PointerButton::Secondary, pressed, modifiers: m });
            steps(&mut h, 2);
        }
        assert!(ucs_menu_open(&h), "right-click on UCS icon opens its menu");

        tap(&mut h, egui::Key::Escape, m);
        assert!(!ucs_menu_open(&h), "Escape closes right-clicked UCS icon menu");
        verify_keyboard_returned_to_drawing(&mut h, "right-click");

        // Left-click opens the menu, and Escape also returns focus to the drawing.
        h.event(egui::Event::PointerMoved(arm));
        steps(&mut h, 2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: arm, button: egui::PointerButton::Primary, pressed, modifiers: m });
            steps(&mut h, 2);
        }
        assert!(ucs_menu_open(&h), "left-click on UCS icon opens its menu");

        tap(&mut h, egui::Key::Escape, m);
        assert!(!ucs_menu_open(&h), "Escape closes left-clicked UCS icon menu");
        verify_keyboard_returned_to_drawing(&mut h, "left-click");

        // Focus the UCS icon explicitly for keyboard activation: keyboard-opened menus keep focus on the icon.
        h.event(egui::Event::PointerMoved(arm));
        steps(&mut h, 2);
        let [x_arm, _] = place.arms();
        let x_rect = Rect::from_two_pos(x_arm[0], x_arm[1]).expand(HIT);
        let ucs_icon_id = h
            .ctx
            .viewport(|v| {
                v.prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, ws)| ws.iter())
                    .find(|w| (w.rect.min - x_rect.min).length() < 1.0 && (w.rect.max - x_rect.max).length() < 1.0)
                    .map(|w| w.id)
            })
            .expect("UCS icon X arm widget");
        h.ctx.memory_mut(|mem| mem.request_focus(ucs_icon_id));
        steps(&mut h, 2);
        h.event(egui::Event::PointerMoved(drawing));
        steps(&mut h, 2);
        assert!(h.ctx.memory(|mem| mem.has_focus(ucs_icon_id)), "explicitly focused UCS icon keeps focus");

        tap(&mut h, egui::Key::Enter, m);
        assert!(ucs_menu_open(&h), "keyboard Enter on focused UCS icon opens its menu");

        // Close with Escape (keeping focus on the icon because keyboard opened it), then Shift+F10 opens it too.
        tap(&mut h, egui::Key::Escape, m);
        assert!(!ucs_menu_open(&h), "Escape closes Enter-opened UCS icon menu");
        assert!(h.ctx.memory(|mem| mem.has_focus(ucs_icon_id)), "Escape keeps focus on the icon after a keyboard-opened menu");

        tap(&mut h, egui::Key::F10, egui::Modifiers::SHIFT);
        assert!(ucs_menu_open(&h), "Shift+F10 on focused UCS icon opens its menu");
    }

    #[test]
    fn coordinate_system_menus_expose_translated_menu_name() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        const ENGLISH: &str = "Coordinate system";
        const GERMAN: &str = "Koordinatensystem";
        crate::i18n::with_test_translation("de", ENGLISH, GERMAN, || {
            let mut app = CadApp::new(Session::empty(), crate::Services::default());
            app.ui.in_window_menu = true;
            app.ui.interface_language = crate::i18n::Preference::German;
            app.start("ui.sample");
            let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1400.0, 900.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
            h.run_steps(5);

            let expected = crate::i18n::tr("de", ENGLISH);
            assert_eq!(expected, GERMAN);
            assert_ne!(expected, ENGLISH);
            let c = canvas(h.state());
            let l = Layout::new(c);
            let m = egui::Modifiers::NONE;

            // WCS pill under the ViewCube opens the coordinate system menu.
            let pill = l.pill.center();
            h.event(egui::Event::PointerMoved(pill));
            h.run_steps(2);
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: pill, button: egui::PointerButton::Primary, pressed, modifiers: m });
                h.run_steps(2);
            }
            assert!(h.query_by_role_and_label(Role::Menu, expected).is_some(), "WCS pill menu is named {expected:?}");
            assert!(h.query_by_role_and_label(Role::Menu, ENGLISH).is_none(), "WCS pill menu must not stay untranslated English");
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
            assert!(h.query_by_role_and_label(Role::Menu, expected).is_none());

            // UCS icon also opens the coordinate system menu with the same translated name.
            let xf = h.state().canvas.xf.expect("laid out");
            let place = IconPlace::of(h.state(), c, xf.twist, |p| xf.to_screen(p));
            let arm = place.origin + place.x * 40.0;
            h.event(egui::Event::PointerMoved(arm));
            h.run_steps(2);
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: arm, button: egui::PointerButton::Primary, pressed, modifiers: m });
                h.run_steps(2);
            }
            assert!(h.query_by_role_and_label(Role::Menu, expected).is_some(), "UCS icon menu is named {expected:?}");
            assert!(h.query_by_role_and_label(Role::Menu, ENGLISH).is_none(), "UCS icon menu must not stay untranslated English");
        });
    }
}
