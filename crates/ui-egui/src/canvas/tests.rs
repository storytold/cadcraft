use super::cursor::{crosshair_at, tooltip_angle};
use super::*;
use cadcraft_render::DPrim;

/// Tracking tooltips give angles in the current UCS: a path along a UCS turned 30° reads 0°,
/// one along World X reads 330°, and the World UCS reads world angles.
#[test]
fn tooltip_angles_are_measured_from_the_ucs_x_axis() {
    let o = Vec2::new(2.0, 1.0);
    let at = |deg: f64| o + Vec2::from_angle(deg.to_radians()) * 5.0;
    assert_eq!(tooltip_angle(o, at(90.0), 0.0), 90);
    assert_eq!(tooltip_angle(o, at(-45.0), 0.0), 315);
    let ucs = 30f64.to_radians();
    assert_eq!(tooltip_angle(o, at(30.0), ucs), 0);
    assert_eq!(tooltip_angle(o, at(0.0), ucs), 330);
    assert_eq!(tooltip_angle(o, at(120.0), ucs), 90);
    // A non-finite angle shows a number, not a panic.
    assert!((0..360).contains(&tooltip_angle(o, o, f64::NAN)));
}

/// The circle marking a factor of 1 at SCALE's factor prompt (after reLative) lies at the unit
/// radius about the base point on screen, and is left out when it would be too small to see or
/// would miss the view.
#[test]
fn the_unit_circle_is_drawn_at_the_unit_radius() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let xf = Xf { rect, center: Vec2::new(5.0, 0.0), scale: 10.0, twist: 0.3 };
    let base = Vec2::new(2.0, 1.0);
    let arc = unit_circle(&xf, base, 7.0).expect("a circle of radius 70 points");
    let c = xf.to_screen(base);
    assert!(arc.pts.iter().all(|p| (p.distance(c) - 70.0).abs() < 0.01), "{:?}", arc.pts);
    assert_eq!(arc.pts.first(), arc.pts.last(), "a ring closes on itself");
    assert!(unit_circle(&xf, base, 0.1).is_none(), "a radius of 1 point is too small to see");
    // Centred in the 400 x 300 view, a circle of radius 10 million points lies wholly outside it.
    assert!(unit_circle(&xf, base, 1.0e6).is_none(), "a radius of 10 million points misses the view");
}

/// A circle drawn as many short chords is dashed all round, not solid: the dash pattern runs on
/// from one chord to the next (#3788). A radius of 20 points has chords of 2 points, shorter
/// than a dash; a pattern of 5 drawn and 3 not leaves 5/8 of the circle drawn.
#[test]
fn a_small_unit_circle_is_dashed_not_solid() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let xf = Xf { rect, center: Vec2::ZERO, scale: 10.0, twist: 0.0 };
    let shapes = unit_circle_shapes(&xf, rect, Vec2::ZERO, 2.0, Stroke::new(1.0, Color32::WHITE));
    let drawn: f64 =
        shapes.iter().map(|s| if let Shape::LineSegment { points, .. } = s { f64::from(points[0].distance(points[1])) } else { 0.0 }).sum();
    let share = drawn / (std::f64::consts::TAU * 20.0);
    assert!((share - 5.0 / 8.0).abs() < 0.05, "{share} of the circle is drawn");
}

/// Zoomed in on the circle's far corner the circle is still drawn, as the arc the view shows,
/// where it used to disappear once its radius passed a million points (#3788).
#[test]
fn a_unit_circle_zoomed_in_on_its_far_corner_is_still_drawn() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    // A unit radius of 1 at 5 million points to the unit, the far corner (1,0) in the view's middle.
    let xf = Xf { rect, center: Vec2::new(1.0, 0.0), scale: 5.0e6, twist: 0.0 };
    let arc = unit_circle(&xf, Vec2::ZERO, 1.0).expect("the arc through the view's middle");
    let (cx, cy) = (f64::from(rect.center().x) - 5.0e6, f64::from(rect.center().y));
    assert!(arc.pts.iter().all(|p| ((f64::from(p.x) - cx).hypot(f64::from(p.y) - cy) - 5.0e6).abs() < 0.01), "{:?}", arc.pts);
    assert!(arc.pts.iter().any(|p| rect.contains(*p)), "the arc crosses the view: {:?}", arc.pts);
    // Each chord stays within half a point of the circle: its midpoint is at most that far inside.
    for (a, b) in arc.pts.iter().zip(arc.pts.iter().skip(1)) {
        let mid = a.lerp(*b, 0.5);
        let d = (f64::from(mid.x) - cx).hypot(f64::from(mid.y) - cy);
        assert!((5.0e6 - 0.5..=5.0e6 + 0.01).contains(&d), "{d}");
    }
    let shapes = unit_circle_shapes(&xf, rect, Vec2::ZERO, 1.0, Stroke::new(1.0, Color32::WHITE));
    assert!(!shapes.is_empty() && shapes.len() < 200, "{} dashes for the arc in view", shapes.len());
    // The view moved off the circle altogether: nothing to draw.
    let away = Xf { center: Vec2::new(1.5, 0.0), ..xf };
    assert!(unit_circle(&away, Vec2::ZERO, 1.0).is_none());
}

/// The dash pattern of the unit circle is anchored to the circle itself: an arc starts as far into
/// the pattern as it is along the circle from its angle 0, so the dashes don't crawl as the view
/// pans (at one zoom and twist: the pattern is a fixed number of screen points, so zooming moves
/// the dashes along the circle) (#3788).
#[test]
fn the_unit_circle_dashes_are_anchored_to_the_circle() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    // A circle of 300 points, the view cutting an arc of it, the centre 400 points to the left of the
    // view's middle (outside it).
    let xf = Xf { rect, center: Vec2::new(4.0, 0.5), scale: 100.0, twist: 0.0 };
    let arc = unit_circle(&xf, Vec2::ZERO, 3.0).expect("an arc in view");
    // The first point's angle round the centre, which is at screen (200 - 400, 150 + 50).
    let (cx, cy) = (f64::from(rect.center().x) - 400.0, f64::from(rect.center().y) + 50.0);
    assert!(!rect.contains(pos2(cx as f32, cy as f32)), "the centre is outside the view");
    let p = arc.pts[0];
    let angle = (-(f64::from(p.y) - cy)).atan2(f64::from(p.x) - cx);
    let round = std::f64::consts::TAU * 300.0;
    let gap = (300.0 * angle - arc.along).rem_euclid(round);
    assert!(gap.min(round - gap) < 0.1, "the arc starts {} points along the circle but {} is anchored", 300.0 * angle, arc.along);
}

/// The anchor is within one turn of the circle whichever way the view lies from its centre: it
/// would jump by a whole circumference (and shift the dashes) where the angle wraps otherwise.
#[test]
fn the_unit_circle_anchor_stays_within_one_turn_all_round_the_circle() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let (radius, mut seen) = (300.0, 0);
    for i in 0..16 {
        let a = std::f64::consts::TAU * f64::from(i) / 16.0;
        // The circle's centre 400 points from the view's middle, in direction `a`.
        let xf = Xf { rect, center: Vec2::new(-4.0 * a.cos(), -4.0 * a.sin()), scale: 100.0, twist: 0.0 };
        let Some(arc) = unit_circle(&xf, Vec2::ZERO, 3.0) else { continue };
        seen += 1;
        assert!((0.0..std::f64::consts::TAU * radius).contains(&arc.along), "direction {i}: along {}", arc.along);
    }
    assert!(seen >= 8, "{seen} of 16 directions show an arc");
}

fn list(handles: &[u64]) -> DisplayList {
    let prim =
        |h| DPrim { handle: Handle(h), color: Rgb(255, 255, 255), aci7: true, lw: 0.0, transparency: 0, kind: Kind::Polyline, start: 0, len: 0 };
    DisplayList { prims: handles.iter().map(|&h| prim(h)).collect(), ..Default::default() }
}

fn hs(v: &[u64]) -> Vec<Handle> {
    v.iter().map(|&h| Handle(h)).collect()
}

/// Zooming an unlocked viewport (no new revision) changes its scale: the faded other scales
/// of the selection are built again.
#[test]
fn anno_others_follow_a_viewport_zoom() {
    use serde_json::json;
    let mut s = cadcraft_engine::Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let r = s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().unwrap().to_string();
    s.execute("viewport.set", &json!({ "handle": vh, "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh })).unwrap();
    s.execute("select", &json!({ "handles": [h] })).unwrap();
    let sel = s.selection();
    let mut others = AnnoOthers::default();
    others.update(&s, &sel, 1.0);
    let before = others.key;
    let v = s.state().unwrap().view();
    s.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { height: v.height / 50.0, ..v });
    assert!((s.anno_view().unwrap() - 1.0).abs() < 1e-9, "{:?}", s.anno_view());
    others.update(&s, &sel, 1.0);
    assert_ne!(others.key, before);
}

/// A dragged object keeps its transparency in the GPU preview when TRANSPARENCYDISPLAY is
/// on, and is opaque when it is off.
#[test]
fn dragged_objects_keep_their_transparency() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    let common = cadcraft_doc::Common { transparency: cadcraft_doc::Transparency::Percent(50), ..Default::default() };
    let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(10.0, 0.0, 0.0) };
    let h = d.add(&cadcraft_doc::Space::Model, common, cadcraft_doc::EntityKind::Line(line)).unwrap();
    let drag = cadcraft_engine::Drag { handles: vec![h], matrix: cadcraft_geom::Mat3::IDENTITY, extra: Vec::new(), clipboard: false };
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
    let xf = Xf { rect, center: Vec2::new(5.0, 0.0), scale: 10.0, twist: 0.0 };
    let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), rect);
    // One canvas across the toggle: the cached drag mesh must be rebuilt.
    let mut c = CanvasState::default();
    let mut alpha = |transparency: bool| {
        draw_drag_gpu(&mut c, &painter, &xf, &d, &drag, (&[], 0), Background { base: Rgb(0, 0, 0), surround: None }, transparency);
        let mesh = c.drag_slot.lock().unwrap().take().unwrap();
        // The first line vertex's colour alpha (after its 2 × f32 position).
        mesh.lines[11]
    };
    assert_eq!(alpha(true), 128);
    assert_eq!(alpha(false), 255);
    assert_eq!(alpha(true), 128);
}

/// Previews the session rebuilds with the current properties (the rubber band, copies of
/// objects) stay opaque even when CLAYER is transparent: they were opaque before transparency
/// was drawn, and CLAYER's transparency isn't the objects'.
#[test]
fn rebuilt_previews_stay_opaque_on_a_transparent_current_layer() {
    let mut s = cadcraft_engine::Session::new();
    let d = s.doc_mut().unwrap();
    d.layers.push(cadcraft_doc::Layer { name: "Glass".into(), transparency: 40, ..Default::default() });
    d.header.set_str("CLAYER", "Glass");
    assert!(s.settings.transparency_display);
    // LINE: the segment from the first point to the cursor.
    s.cmdline("line").unwrap();
    s.cmdline("0,0").unwrap();
    let ents = s.preview(Vec2::new(10.0, 5.0));
    assert!(!ents.is_empty());
    assert_eq!(ents[0].common.layer, "Glass");
    let doc = s.doc().unwrap();
    // Built with transparency, the preview would take CLAYER's 40 %.
    let with = cadcraft_render::build_entities(doc, ents.iter(), &cadcraft_render::Options { transparency: true, ..preview_options(1.0) });
    assert!(with.prims.iter().all(|p| p.transparency == 40));
    let list = rebuilt_preview(doc, ents.iter(), 1.0);
    assert!(!list.prims.is_empty() && list.prims.iter().all(|p| p.transparency == 0));
    s.cancel();
    // MOVE's base-to-cursor rubber band (a drag extra).
    s.execute("line", &serde_json::json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.cmdline("move").unwrap();
    s.cmdline("all").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("0,0").unwrap();
    let (_, extra) = s.drag(Vec2::new(4.0, 4.0)).unwrap();
    assert!(!extra.is_empty());
    let list = rebuilt_preview(s.doc().unwrap(), extra.iter(), 1.0);
    assert!(!list.prims.is_empty() && list.prims.iter().all(|p| p.transparency == 0));
}

#[test]
fn viewport_highlight_tolerance_is_constant_within_a_zoom_band() {
    assert_eq!(viewport_highlight_tolerance(4.0), viewport_highlight_tolerance(3.0));
    assert_ne!(viewport_highlight_tolerance(4.0), viewport_highlight_tolerance(1.5));
    for s in [0.3, 1.0, 3.0, 4.0, 250.0] {
        assert!(viewport_highlight_tolerance(s) <= 0.5 / s);
    }
}

#[test]
fn selection_area_fill_follows_the_area_effect_settings() {
    let mut s = cadcraft_engine::Settings::default();
    // Window: ACI 150 at 25 %; crossing: ACI 100.
    let rgb = |c: Rgb| Color32::from_rgb(c.0, c.1, c.2);
    assert_eq!(selection_area_fill(&s, false), Some(rgb(cadcraft_color::aci_rgb(150)).gamma_multiply(0.25)));
    assert_eq!(selection_area_fill(&s, true), Some(rgb(cadcraft_color::aci_rgb(100)).gamma_multiply(0.25)));
    s.selectionareaopacity = 100;
    assert_eq!(selection_area_fill(&s, false), Some(rgb(cadcraft_color::aci_rgb(150))));
    s.selectionarea = false;
    assert_eq!(selection_area_fill(&s, false), None, "Indicate selection area off: no fill");
}

#[test]
fn viewport_highlight_is_tessellated_once_per_selection_and_zoom_band() {
    use cadcraft_doc::{Circle, Common, Drawing, EntityKind, Space};
    let mut d = Drawing::new_imperial();
    let circle = |r| EntityKind::Circle(Circle { center: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), radius: r });
    let a = d.add(&Space::Model, Common::default(), circle(10.0)).unwrap();
    let b = d.add(&Space::Model, Common::default(), circle(5.0)).unwrap();
    let st = cadcraft_engine::DocState::new(d, "highlight", None);
    let points = |l: &DisplayList| l.prims.iter().map(|p| l.points(p).len()).sum::<usize>();
    let (mut sel, mut hover) = (VpHighlight::default(), VpHighlight::default());
    sel.update(&st, &st.doc, &[a], 10.0);
    let (first, segments) = (sel.list_gen, points(&sel.list));
    assert!(!sel.list.prims.is_empty());
    // Every frame of a pan, zooming within the 2x band, and the hover moving: the same list.
    sel.update(&st, &st.doc, &[a], 10.0);
    sel.update(&st, &st.doc, &[a], 12.0);
    hover.update(&st, &st.doc, &[b], 12.0);
    hover.update(&st, &st.doc, &[a], 12.0);
    assert_eq!(sel.list_gen, first);
    // Zooming in past the band tessellates finer.
    sel.update(&st, &st.doc, &[a], 40.0);
    assert_ne!(sel.list_gen, first);
    assert!(points(&sel.list) > segments);
    // A different selection is rebuilt.
    let zoomed = sel.list_gen;
    sel.update(&st, &st.doc, &[a, b], 40.0);
    assert_ne!(sel.list_gen, zoomed);
    assert_eq!(sel.list.prims.iter().map(|p| p.handle).collect::<std::collections::BTreeSet<_>>().len(), 2);
}

#[test]
fn prim_index_matches_a_scan_and_follows_list_rebuilds() {
    let a = list(&[3, 1, 3, 2, 7, 3]);
    let mut ix = PrimIndex::default();
    assert_eq!(ix.prims(1, &a, &hs(&[3])), vec![0, 2, 5]);
    assert_eq!(ix.prims(1, &a, &hs(&[3])), prims_of(&a, &hs(&[3])));
    assert_eq!(ix.prims(1, &a, &hs(&[2, 1, 2])), vec![1, 3]);
    assert!(ix.prims(1, &a, &hs(&[9])).is_empty());
    assert!(ix.prims(1, &a, &[]).is_empty());
    // A rebuilt list (new generation) is re-indexed.
    let b = list(&[3, 9]);
    assert_eq!(ix.prims(2, &b, &hs(&[9, 3])), vec![0, 1]);
}

fn wheel(unit: egui::MouseWheelUnit, dy: f32, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel { unit, delta: vec2(0.0, dy), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers }
}

/// Wheel events convert to points as egui does; ⌘/Ctrl (egui's pinch zoom) and ⇧ (a sideways
/// scroll) don't zoom here, and every notch of the frame counts (#660).
#[test]
fn wheel_zoom_reads_every_notch_of_the_frame() {
    use egui::{Modifiers, MouseWheelUnit as U};
    let o = egui::InputOptions::default();
    let none = Modifiers::NONE;
    assert_eq!(wheel_zoom_points(&[wheel(U::Line, 1.0, none)], &o, 500.0), o.line_scroll_speed);
    assert_eq!(wheel_zoom_points(&[wheel(U::Line, -2.0, none)], &o, 500.0), -2.0 * o.line_scroll_speed);
    assert_eq!(wheel_zoom_points(&[wheel(U::Point, 7.5, none)], &o, 500.0), 7.5);
    assert_eq!(wheel_zoom_points(&[wheel(U::Page, 1.0, none)], &o, 500.0), 500.0);
    // Three quick notches in one frame zoom three steps at once.
    let three = [wheel(U::Line, 1.0, none), wheel(U::Line, 1.0, none), wheel(U::Line, 1.0, none)];
    assert_eq!(wheel_zoom_points(&three, &o, 500.0), 3.0 * o.line_scroll_speed);
    assert_eq!(wheel_zoom_points(&[wheel(U::Line, 1.0, Modifiers::COMMAND)], &o, 500.0), 0.0);
    assert_eq!(wheel_zoom_points(&[wheel(U::Line, 1.0, Modifiers::SHIFT)], &o, 500.0), 0.0);
    assert_eq!(wheel_zoom_points(&[wheel(U::Line, f32::NAN, none)], &o, 500.0), 0.0);
    assert_eq!(wheel_zoom_points(&[egui::Event::PointerGone], &o, 500.0), 0.0);
}

/// macOS puts more lines in each event the faster the wheel turns, and names the wheel as their
/// source: such an event zooms by one notch at most (#4930).
#[test]
fn a_fast_mac_wheel_zooms_a_notch_an_event_at_most() {
    use egui::{MouseWheelSource as S, MouseWheelUnit as U};
    let o = egui::InputOptions::default();
    let event = |unit, dy, from| {
        let mut event = wheel(unit, dy, egui::Modifiers::NONE);
        if let egui::Event::MouseWheel { source, .. } = &mut event {
            *source = from;
        }
        event
    };
    let zoom = |events: &[egui::Event]| wheel_zoom_points(events, &o, 500.0);
    for sign in [1.0, -1.0] {
        let notch = zoom(&[event(U::Line, sign, S::Unknown)]);
        for lines in [1.0, 5.0, 300.0] {
            assert_eq!(zoom(&[event(U::Line, sign * lines, S::Wheel)]), notch, "{lines} lines");
        }
        assert_eq!(zoom(&[event(U::Line, sign * 0.1, S::Wheel)]), 0.1 * notch, "a slow turn is part of a notch");
        assert_eq!(zoom(&[event(U::Line, sign * 5.0, S::Wheel), event(U::Line, sign * 5.0, S::Wheel)]), 2.0 * notch);
        // Windows and Linux name no source and put one line in a notch; points are not lines.
        assert_eq!(zoom(&[event(U::Line, sign * 5.0, S::Unknown)]), 5.0 * notch);
        for from in [S::Wheel, S::Trackpad, S::Unknown] {
            assert_eq!(zoom(&[event(U::Point, sign * 300.0, from)]), sign * 300.0);
        }
    }
}

/// The frame a notch arrives, egui's smoothed scroll holds only part of it (the rest trickles
/// in over later frames, which made quick notches lag), while the raw reading zooms the
/// whole notch at once (#660).
#[test]
fn a_wheel_notch_zooms_whole_in_its_own_frame() {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let o = ctx.options(|o| o.input_options);
    let input = egui::RawInput { events: vec![wheel(egui::MouseWheelUnit::Line, 1.0, egui::Modifiers::NONE)], ..Default::default() };
    let mut seen = (0.0, 0.0);
    ctx.run_ui(input, |ui| {
        seen = ui.input(|i| (i.smooth_scroll_delta.y, wheel_zoom_points(&i.raw.events, &o, 500.0)));
    })
    .textures_delta
    .clear();
    let (smoothed, raw) = seen;
    assert_eq!(raw, o.line_scroll_speed, "the whole notch");
    assert!(smoothed < raw, "egui's smoothed delta lags behind: {smoothed} of {raw}");
}

/// A click with `button` on the drawing area, `60` points in from its left edge and halfway down
/// (beside a dialog centred on the window), on a new context, after a frame that moves the pointer there.
pub(crate) fn click_drawing(app: &mut CadApp, button: egui::PointerButton) {
    let canvas = app.canvas.rect.unwrap();
    let at = egui::pos2(canvas.left() + 60.0, canvas.center().y);
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0)));
    let m = egui::Modifiers::NONE;
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: m }],
        vec![egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: m }],
        vec![],
    ] {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: screen, events, ..Default::default() }, |ui| app.ui(ui));
        output.textures_delta.clear();
    }
}

/// While the wheel turns, the highlight stays as it was: the object under the pointer is picked
/// again once the wheel has rested, or at once when the pointer moves.
#[test]
fn zooming_picks_under_the_pointer_again_once_the_wheel_rests() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("line", &serde_json::json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let _ = app.session.zoom_extents();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0)));
    let frame = |app: &mut CadApp, events: Vec<egui::Event>, time: f64| {
        app.logic(&ctx);
        let input = egui::RawInput { screen_rect: screen, events, time: Some(time), ..Default::default() };
        ctx.run_ui(input, |ui| app.ui(ui)).textures_delta.clear();
    };
    frame(&mut app, Vec::new(), 0.0);
    // Near enough to the line to pick it, and too far once the view is zoomed in on the pointer.
    let reach = app.session.settings.pickbox.max(1.0) as f32 * 1.5;
    let at = app.canvas.xf.unwrap().to_screen(Vec2::new(50.0, 0.0)) + vec2(0.0, -0.8 * reach);
    frame(&mut app, vec![egui::Event::PointerMoved(at)], 0.1);
    let line = app.session.doc().unwrap().model.handles().first().copied();
    assert_eq!(app.canvas.hover, line);
    let scale = app.canvas.xf.unwrap().scale;
    let notch = || wheel(egui::MouseWheelUnit::Line, 1.0, egui::Modifiers::NONE);
    // Notches closer together than the rest: no pick, however long the wheel turns.
    let mut time = 0.2;
    for _ in 0..8 {
        frame(&mut app, vec![notch()], time);
        assert_eq!(app.canvas.hover, line, "at {time}");
        time += ZOOM_REST * 0.75;
    }
    assert!(app.canvas.xf.unwrap().scale > scale * 1.5, "the view zoomed in at every notch");
    frame(&mut app, Vec::new(), time + ZOOM_REST);
    assert_eq!(app.canvas.hover, None, "the line is out of reach at this zoom");
    // A pointer that moves is picked under at once, also just after a notch.
    time += 1.0;
    frame(&mut app, vec![notch()], time);
    assert_eq!(app.canvas.hover, None);
    let on_line = app.canvas.xf.unwrap().to_screen(Vec2::new(50.0, 0.0));
    frame(&mut app, vec![egui::Event::PointerMoved(on_line)], time + 0.01);
    assert_eq!(app.canvas.hover, line);
    // So is a view that pans under the resting pointer just after a notch.
    let state = app.session.state_mut().unwrap();
    let view = state.view();
    state.set_view_quiet(cadcraft_engine::View { center: view.center + Vec2::new(0.0, view.height / 4.0), ..view });
    frame(&mut app, Vec::new(), time + 0.02);
    assert_eq!(app.canvas.hover, None);
}

/// The text painted by one frame of the app at `pointer`.
pub(crate) fn painted_text(app: &mut CadApp, ctx: &egui::Context, pointer: Pos2) -> String {
    painted_text_with(app, ctx, pointer, egui::Modifiers::NONE)
}

/// The text painted by one frame at `pointer`, with `modifiers` held (as egui reports them).
fn painted_text_with(app: &mut CadApp, ctx: &egui::Context, pointer: Pos2, modifiers: egui::Modifiers) -> String {
    fn collect(shape: &Shape, text: &mut String) {
        match shape {
            Shape::Text(s) => {
                text.push_str(s.galley.text());
                text.push('\n');
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
            _ => {}
        }
    }
    let out = painted_frame(app, ctx, pointer, modifiers);
    let mut text = String::new();
    out.shapes.iter().for_each(|s| collect(&s.shape, &mut text));
    text
}

fn painted_frame(app: &mut CadApp, ctx: &egui::Context, pointer: Pos2, modifiers: egui::Modifiers) -> egui::FullOutput {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
        events: vec![egui::Event::ModifiersChanged(modifiers), egui::Event::PointerMoved(pointer)],
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out
}

/// The Dynamic Input distance box shows the cursor's live distance in the drawing's length
/// units (LUNITS/LUPREC), as DIST and the status bar do (#841).
#[test]
fn dynamic_input_distance_follows_the_drawing_units() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.session.execute("units", &serde_json::json!({"lunits": 4, "luprec": 4})).unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    app.session.cmdline("line").unwrap();
    app.session.input(Input::Point(Vec2::ZERO)).unwrap();
    let at = app.canvas.xf.unwrap().to_screen(Vec2::ZERO) + vec2(130.0, -70.0);
    painted_text(&mut app, &ctx, at);
    let text = painted_text(&mut app, &ctx, at);
    let c = app.canvas.cursor.unwrap();
    let arch = |v: f64| cadcraft_engine::units::format_distance(v, 4, 4);
    // The status bar shows X and Y in the same units: the distance must be neither.
    assert!(arch(c.len()) != arch(c.x) && arch(c.len()) != arch(c.y), "{c:?}");
    assert!(text.contains(&arch(c.len())), "no {} in:\n{text}", arch(c.len()));
    // Without the value boxes (a window corner pending) the tooltip shows the distance too.
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::ZERO, during_command: true });
    let text = painted_text(&mut app, &ctx, at);
    assert!(text.contains(&format!("   {}  <", arch(c.len()))), "no {} in:\n{text}", arch(c.len()));
}

/// A hot grip whose object was hidden since (HIDEOBJECTS, a layer turned off) is no longer
/// painted, so clicking another hot grip must not stretch the hidden object along with it.
#[test]
fn clicking_a_hot_grip_leaves_hidden_objects_out_of_the_stretch() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for y in [0, 30] {
        app.run("line", serde_json::json!({ "points": [[0, y], [100, y]] })).unwrap();
    }
    let handles = app.session.doc().unwrap().model.handles();
    let (shown, hidden) = (handles[0], handles[1]);
    app.session.set_selection(vec![shown, hidden]);
    app.canvas.hot_grips = vec![(shown, 0), (hidden, 0)];
    app.run("hideobjects", serde_json::json!({ "handles": [hidden.hex()] })).unwrap();
    app.session.set_selection(vec![shown, hidden]);
    click_grip(&mut app, (shown, 0), false);
    assert_eq!(app.canvas.hot_grips, vec![(shown, 0)], "the hidden object's grip must leave the hot set");
}

/// Verifies that command object-selection prompts draw only the pickbox square while idle and
/// point prompts draw the crosshair lines.
#[test]
fn cursor_shows_pickbox_only_at_command_object_selection_prompts() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let at = pos2(400.0, 300.0);
    let paint = |app: &CadApp| {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(rect);
            let picking = app.session.picking_objects() && app.session.pending_window.is_none();
            draw_crosshair(app, &painter, rect, at, picking, Color32::WHITE);
        });
        out.textures_delta.clear();
        let mut lines = 0usize;
        let mut rects = 0usize;
        for clipped in &out.shapes {
            match &clipped.shape {
                Shape::LineSegment { .. } => lines += 1,
                Shape::Rect(r) if r.rect.center() == at => rects += 1,
                _ => {}
            }
        }
        (lines, rects)
    };

    // 1. Idle with PICKFIRST on: crosshair lines (4 segments) + pickbox square (1 rect).
    assert_eq!(paint(&app), (4, 1), "idle with PICKFIRST on");

    // 2. Idle with SELECTIONPREVIEW = 0: pickbox still drawn while PICKFIRST is on.
    app.session.settings.selectionpreview = 0;
    assert_eq!(paint(&app), (4, 1), "idle with SELECTIONPREVIEW = 0");
    app.session.settings.selectionpreview = 3;

    // 3. Command asking for points (LINE): crosshair lines only (4 segments, 0 rects).
    app.session.cmdline("line").unwrap();
    assert_eq!(paint(&app), (4, 0), "point prompt (LINE)");
    app.session.cancel();

    // 4. Command asking to select objects (ERASE): pickbox square only (0 segments, 1 rect).
    app.session.cmdline("erase").unwrap();
    assert_eq!(paint(&app), (0, 1), "object selection prompt (ERASE)");

    // 5. Even when PICKBOX = 0, a command object-selection prompt keeps a minimal visible pickbox.
    app.session.settings.pickbox = 0.0;
    assert_eq!(paint(&app), (0, 1), "object selection prompt with PICKBOX = 0");
    app.session.settings.pickbox = 3.0;

    // 6. While picking the second corner of a selection window, the crosshair lines return.
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::ZERO, during_command: true });
    assert_eq!(paint(&app), (4, 0), "selection window second corner");
    app.session.pending_window = None;
    app.session.cancel();

    // 7. STRETCH's "Remove objects" prompt also draws the pickbox-only cursor.
    app.session.cmdline("stretch r").unwrap();
    assert_eq!(paint(&app), (0, 1), "STRETCH Remove objects prompt");
}

/// Makes the layer "Hidden" and, on Layout1, two viewports over the model: the first freezes
/// "Hidden", the second freezes nothing. The app is left in paper space.
fn viewports_freezing_hidden(app: &mut CadApp) -> (String, String) {
    app.session.execute("layer.new", &serde_json::json!({ "name": "Hidden" })).unwrap();
    app.session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    let made = app.session.execute("mview", &serde_json::json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let viewport = |i: usize| made["viewports"][i].as_str().unwrap().to_string();
    let (a, b) = (viewport(0), viewport(1));
    app.session.execute("vplayer", &serde_json::json!({ "handles": [a], "freeze": ["Hidden"] })).unwrap();
    (a, b)
}

/// An app with two model-space lines, the second on the layer "Hidden", and the two viewports of
/// [`viewports_freezing_hidden`]: (app, the first line, the second line, the viewport that
/// freezes "Hidden", the viewport that freezes nothing).
fn lines_in_two_viewports() -> (CadApp, Handle, Handle, String, String) {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for y in [0, 30] {
        app.run("line", serde_json::json!({ "points": [[0, y], [100, y]] })).unwrap();
    }
    let handles = app.session.doc().unwrap().model.handles();
    let (shown, hidden) = (handles[0], handles[1]);
    let (a, b) = viewports_freezing_hidden(&mut app);
    app.session.execute("properties.set", &serde_json::json!({ "handles": [hidden.hex()], "layer": "Hidden" })).unwrap();
    assert_eq!(app.session.doc().unwrap().entity(hidden).unwrap().common.layer, "Hidden");
    (app, shown, hidden, a, b)
}

/// A hot grip whose object is on a layer frozen in the active viewport is not painted there, so
/// clicking another hot grip must not stretch that object along with it. Through a viewport that
/// draws the layer both grips stay hot.
#[test]
fn clicking_a_hot_grip_leaves_out_objects_the_viewport_does_not_draw() {
    let (mut app, shown, hidden, a, b) = lines_in_two_viewports();
    for (viewport, hot) in [(&a, vec![(shown, 0)]), (&b, vec![(shown, 0), (hidden, 0)])] {
        app.session.execute("mspace", &serde_json::json!({ "handle": viewport })).unwrap();
        app.session.set_selection(vec![shown, hidden]);
        app.canvas.hot_grips = vec![(shown, 0), (hidden, 0)];
        click_grip(&mut app, (shown, 0), false);
        assert_eq!(app.canvas.hot_grips, hot);
        app.session.cancel();
    }
    // Frozen in the active viewport while both grips are hot.
    app.session.set_selection(vec![shown, hidden]);
    app.canvas.hot_grips = vec![(shown, 0), (hidden, 0)];
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "freeze": ["Hidden"] })).unwrap();
    click_grip(&mut app, (shown, 0), false);
    assert_eq!(app.canvas.hot_grips, vec![(shown, 0)], "the grip of the line the viewport no longer draws must leave the hot set");
}

/// The cursor finds no grip of a selected object the viewport does not draw; it finds the grips
/// of the other selected object there, and both through a viewport that draws both.
#[test]
fn the_cursor_finds_no_grip_of_an_object_the_viewport_does_not_draw() {
    let (mut app, shown, hidden, a, b) = lines_in_two_viewports();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let xf = Xf { rect, center: Vec2::new(50.0, 15.0), scale: 2.0, twist: 0.0 };
    // The start of each line, where its first grip is.
    let (on_shown, on_hidden) = (Some(xf.to_screen(Vec2::new(0.0, 0.0))), Some(xf.to_screen(Vec2::new(0.0, 30.0))));
    app.session.execute("mspace", &serde_json::json!({ "handle": a })).unwrap();
    app.session.set_selection(vec![shown, hidden]);
    assert_eq!(grip_at(&app, &xf, on_shown), Some((shown, 0)));
    assert_eq!(grip_at(&app, &xf, on_hidden), None, "a grip of a line the viewport does not draw was hit");
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    app.session.set_selection(vec![shown, hidden]);
    assert_eq!(grip_at(&app, &xf, on_hidden), Some((hidden, 0)));
    // Frozen in the active viewport while the line is selected, then thawed again.
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "freeze": ["Hidden"] })).unwrap();
    assert_eq!(app.session.state().unwrap().selection, [shown, hidden], "both lines must still be selected");
    assert_eq!(grip_at(&app, &xf, on_hidden), None);
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "thaw": ["Hidden"] })).unwrap();
    assert_eq!(grip_at(&app, &xf, on_hidden), Some((hidden, 0)));
}

/// The hatch under the cursor, which a double-click edits, is one the viewport draws.
#[test]
fn the_cursor_finds_no_hatch_the_viewport_does_not_draw() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let handle = |v: &serde_json::Value| Handle::parse_hex(v.get("handle").unwrap_or(&v["handles"][0]).as_str().unwrap()).unwrap();
    let square = app.session.execute("pline", &serde_json::json!({ "vertices": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true })).unwrap();
    let hatch = handle(&app.session.execute("hatch", &serde_json::json!({ "handles": [handle(&square).hex()], "pattern": "SOLID" })).unwrap());
    let (a, b) = viewports_freezing_hidden(&mut app);
    app.session.execute("properties.set", &serde_json::json!({ "handles": [hatch.hex()], "layer": "Hidden" })).unwrap();
    let inside = Vec2::new(10.0, 10.0);
    app.session.execute("mspace", &serde_json::json!({ "handle": a })).unwrap();
    assert_eq!(hatch_at(&app, inside, 1.0), None, "a hatch the viewport does not draw was found");
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    assert_eq!(hatch_at(&app, inside, 1.0), Some(hatch));
}

/// The highlight of the selection inside the active viewport leaves out a selected object on a
/// layer frozen in that viewport, also when the layer is frozen while the object is selected,
/// and is built again for another viewport although the selection and the drawing are the same.
#[test]
fn the_viewport_highlight_leaves_out_objects_the_viewport_does_not_draw() {
    let (mut app, shown, hidden, a, b) = lines_in_two_viewports();
    /// The objects `highlight` outlines for the selection of both lines.
    fn outlined(app: &CadApp, highlight: &mut VpHighlight, both: [Handle; 2]) -> Vec<Handle> {
        highlight.update(app.session.state().unwrap(), &app.session.shown_doc().unwrap(), &both, 10.0);
        highlight.list.prims.iter().map(|p| p.handle).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    }
    let both = [shown, hidden];
    let mut highlight = VpHighlight::default();
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    assert_eq!(outlined(&app, &mut highlight, both), both, "this viewport draws both lines");
    let revision = app.session.state().unwrap().revision;
    app.session.execute("mspace", &serde_json::json!({ "handle": a })).unwrap();
    assert_eq!(app.session.state().unwrap().revision, revision, "entering a viewport must not look like a change of the drawing");
    assert_eq!(outlined(&app, &mut highlight, both), [shown], "a line the viewport does not draw was outlined");
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    assert_eq!(outlined(&app, &mut highlight, both), both, "the list built for the other viewport was reused");
    // Frozen in the active viewport while the line is selected, then thawed again.
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "freeze": ["Hidden"] })).unwrap();
    assert_eq!(outlined(&app, &mut highlight, both), [shown]);
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "thaw": ["Hidden"] })).unwrap();
    assert_eq!(outlined(&app, &mut highlight, both), both);
    // LAYWALK shows only some layers in the drawing area: nothing else is outlined meanwhile.
    app.session.cmdline("-LAYWALK").unwrap();
    app.session.cmdline("Hidden").unwrap();
    assert_eq!(outlined(&app, &mut highlight, both), [hidden]);
    app.session.cancel();
    assert_eq!(outlined(&app, &mut highlight, both), both);
}

/// The highlight of a block reference inside the active viewport shows the parts that viewport
/// draws: not its part on a layer frozen there, which the other viewport's highlight shows.
#[test]
fn the_viewport_highlight_of_a_reference_leaves_out_the_parts_the_viewport_does_not_draw() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for y in [0, 30] {
        app.run("line", serde_json::json!({ "points": [[0, y], [100, y]] })).unwrap();
    }
    let lines = app.session.doc().unwrap().model.handles();
    let (a, b) = viewports_freezing_hidden(&mut app);
    // Inside a viewport the block's reference is made in model space, where the lines are.
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    app.session.execute("properties.set", &serde_json::json!({ "handles": [lines[1].hex()], "layer": "Hidden" })).unwrap();
    let parts: Vec<String> = lines.iter().map(|h| h.hex()).collect();
    let made = app.session.execute("block", &serde_json::json!({ "name": "B", "base": [0, 0], "handles": parts })).unwrap();
    let reference = Handle::parse_hex(made["insert"].as_str().unwrap()).unwrap();
    assert_eq!(app.session.doc().unwrap().model.handles(), [reference], "the reference must be the one object in model space");
    /// The heights at which `highlight` draws something for the reference.
    fn heights(app: &CadApp, highlight: &mut VpHighlight, reference: Handle) -> Vec<f64> {
        highlight.update(app.session.state().unwrap(), &app.session.shown_doc().unwrap(), &[reference], 10.0);
        let mut ys: Vec<f64> = highlight.list.prims.iter().map(|p| highlight.list.points(p)[0].y).collect();
        ys.sort_by(f64::total_cmp);
        ys
    }
    let mut highlight = VpHighlight::default();
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    assert_eq!(heights(&app, &mut highlight, reference), [0.0, 30.0], "this viewport draws both parts");
    app.session.execute("mspace", &serde_json::json!({ "handle": a })).unwrap();
    assert_eq!(heights(&app, &mut highlight, reference), [0.0], "a part the viewport does not draw was highlighted");
}

/// Selection cycling's badge beside a resting pointer follows the layers frozen in the active
/// viewport: over two overlapping lines it shows while the viewport draws both, goes when the
/// layer of one of them is frozen there, and comes back when the layer is thawed.
#[test]
fn the_cycling_badge_follows_the_frozen_layers_under_a_resting_pointer() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for _ in 0..2 {
        app.run("line", serde_json::json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    }
    let on_top = app.session.doc().unwrap().model.handles()[1];
    let (_, b) = viewports_freezing_hidden(&mut app);
    app.session.execute("properties.set", &serde_json::json!({ "handles": [on_top.hex()], "layer": "Hidden" })).unwrap();
    app.session.execute("setvar", &serde_json::json!({ "name": "SELECTIONCYCLING", "value": 1 })).unwrap();
    app.session.execute("mspace", &serde_json::json!({ "handle": b })).unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    /// Whether the badge shows after a frame with the pointer resting on the two lines.
    fn badge(app: &mut CadApp, ctx: &egui::Context) -> bool {
        let (at, on_lines) = (Some(Pos2::new(200.0, 150.0)), Some(Vec2::new(50.0, 0.0)));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(app, ui, true, at, on_lines, 2.0));
        output.textures_delta.clear();
        app.canvas.cycle_badge
    }
    assert!(badge(&mut app, &ctx), "this viewport draws both lines: a click would choose between them");
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "freeze": ["Hidden"] })).unwrap();
    assert!(!badge(&mut app, &ctx), "the badge stayed for a line the viewport no longer draws");
    app.session.execute("vplayer", &serde_json::json!({ "handles": [b], "thaw": ["Hidden"] })).unwrap();
    assert!(badge(&mut app, &ctx), "thawed in the viewport: two lines are under the cursor again");
}

/// #1118: with the cursor on an object at TRIM's "Select object to trim" prompt, the rollover
/// highlight shows only the piece a click there removes, worked out once while the cursor rests.
#[test]
fn trim_highlights_the_piece_a_click_removes_once_per_cursor_position() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for points in [[[0, -5], [0, 5]], [[10, -5], [10, 5]], [[-5, 0], [15, 0]]] {
        app.run("line", serde_json::json!({ "points": points })).unwrap();
    }
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    app.session.cmdline("trim").unwrap();
    let at = app.canvas.xf.unwrap().to_screen(Vec2::new(5.0, 0.0));
    painted_text(&mut app, &ctx, at);
    let part = app.canvas.hover_part.list.as_ref().expect("a part of the line is highlighted");
    let (lo, hi) = (part.bounds.min.x, part.bounds.max.x);
    assert!((lo - 0.0).abs() < 1e-6 && (hi - 10.0).abs() < 1e-6, "the piece between the edges: {lo}..{hi}");
    let computed = app.canvas.hover_part.list_gen;
    for _ in 0..3 {
        painted_text(&mut app, &ctx, at);
    }
    assert_eq!(app.canvas.hover_part.list_gen, computed, "frames with the cursor at rest compute nothing");
    // Without a command the whole object is highlighted, as before.
    app.session.cancel();
    painted_text(&mut app, &ctx, at);
    assert!(app.canvas.hover_part.list.is_none());
}

#[test]
fn a_fence_point_taken_back_with_undo_updates_the_highlight_at_once() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for points in [[[0, -5], [0, 5]], [[10, -5], [10, 5]], [[-5, 0], [15, 0]], [[-5, 3], [15, 3]]] {
        app.run("line", serde_json::json!({ "points": points })).unwrap();
    }
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    for answer in ["trim", "f", "5,-4", "5,1.5"] {
        app.session.cmdline(answer).unwrap();
    }
    // The fence so far crosses the line at y = 0; the cursor carries it on across y = 3 too.
    let at = app.canvas.xf.unwrap().to_screen(Vec2::new(5.0, 4.0));
    painted_text(&mut app, &ctx, at);
    let both = app.canvas.hover_part.list.as_ref().expect("the fence's pieces are highlighted").bounds;
    assert!(both.min.y.abs() < 1e-6 && (both.max.y - 3.0).abs() < 1e-6, "both lines' pieces: {both:?}");
    // Undo takes back the second point: the fence now runs from (5,-4) straight to the cursor,
    // which still crosses both lines, but the cursor has not moved and the prompt is the same.
    let (hover, cursor, scale) = (app.canvas.hover, app.canvas.cursor, app.canvas.xf.unwrap().scale);
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    let computed = app.canvas.hover_part.list_gen;
    app.session.cmdline("u").unwrap();
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    assert_ne!(app.canvas.hover_part.list_gen, computed, "the highlight is computed again without the cursor moving");
    // With only the first point left, a cursor below y = 0 crosses nothing.
    let below = app.canvas.xf.unwrap().to_screen(Vec2::new(6.0, -4.5));
    painted_text(&mut app, &ctx, below);
    assert!(app.canvas.hover_part.list.as_ref().is_none_or(|l| l.prims.is_empty()), "nothing is crossed");
}
/// A layout with one clipped active viewport (stays in the layout list without a stencil buffer)
/// looking at the model line (0,0)-(20,0). The layout is fitted at paper (5,4), height 10, and the
/// viewport sees model (10,0), 40 units high. Returns the app, its context and the line.
fn clipped_viewport_layout() -> (CadApp, egui::Context, Handle) {
    use cadcraft_engine::doc::{Circle, Common, Drawing, EntityKind, Line, Space, Viewport};
    use cadcraft_engine::geom::Vec3;
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut d = Drawing::new_imperial();
    let line = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip = d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap();
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: Some(clip),
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = cadcraft_engine::Session::empty();
    session.open_drawing(d, "clipped view", None);
    session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 10 })).unwrap();
    session.execute("mspace", &serde_json::json!({})).unwrap();
    let mut app = CadApp::new(session, crate::Services::default());
    app.canvas.zoom_pending = false;
    (app, ctx, line)
}

/// A layout with a clipped active viewport drawn in the layout list (no stencil buffer) at
/// `view_height`, showing an annotative blank MTEXT at model (10, 0) supporting scale `supported`.
/// With ANNOALLVISIBLE 0 it is hidden at any other scale. Returns the app, context and MTEXT.
fn annotative_clipped_viewport(supported: &str, view_height: f64) -> (CadApp, egui::Context, Handle) {
    use cadcraft_engine::doc::{Circle, Common, Drawing, EntityKind, MText, Space, Viewport};
    use cadcraft_engine::geom::Vec3;
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut d = Drawing::new_imperial();
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let scale = d.anno_scale(supported).cloned().expect("a default annotation scale");
    let note = d
        .add(
            &Space::Model,
            Common { anno_scales: vec![scale], ..Default::default() },
            EntityKind::MText(MText {
                insert: Vec3::new(10.0, 0.0, 0.0),
                height: 0.5,
                width: 1.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "   ".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            }),
        )
        .unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip = d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap();
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: Some(clip),
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = cadcraft_engine::Session::empty();
    session.open_drawing(d, "annotative clipped view", None);
    session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 10 })).unwrap();
    session.execute("mspace", &serde_json::json!({})).unwrap();
    let mut app = CadApp::new(session, crate::Services::default());
    app.canvas.zoom_pending = false;
    (app, ctx, note)
}

/// Run one layout frame with the given pointer events.
fn layout_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    let mut raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        focused: true,
        max_texture_side: Some(8192),
        events,
        ..Default::default()
    };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

/// A layout with one unclipped active viewport drawn apart from the layout list, holding the model
/// line (0,0)-(20,0) and two overlapping lines far to its left. The viewport's stored view is
/// quietly panned so the far lines are only in the blank region the installed viewport content
/// list has not drawn. Returns the app, its context, the live interaction transform and screen
/// points in the drawn and undrawn regions.
fn panned_split_viewport() -> (CadApp, egui::Context, Xf, Pos2, Pos2) {
    panned_split_viewport_with(|_| {})
}

/// [`panned_split_viewport`] with extra entities added before the initial viewport content build.
fn panned_split_viewport_with(setup: impl FnOnce(&mut cadcraft_engine::Session)) -> (CadApp, egui::Context, Xf, Pos2, Pos2) {
    use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Space, Viewport};
    use cadcraft_engine::geom::Vec3;
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-60.0, -5.0, 0.0), b: Vec3::new(-55.0, 5.0, 0.0) })).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-57.5, -5.0, 0.0), b: Vec3::new(-57.5, 5.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = cadcraft_engine::Session::empty();
    session.open_drawing(d, "split coverage", None);
    session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 10 })).unwrap();
    session.execute("mspace", &serde_json::json!({})).unwrap();
    setup(&mut session);
    let mut app = CadApp::new(session, crate::Services::default());
    app.canvas.zoom_pending = false;
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(app.canvas.viewport_content().is_some(), "the active viewport's content list built");
    let st = app.session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(55.0, 0.0), height: v.height, twist: v.twist });
    let rect = app.canvas.rect.expect("the canvas has a rect");
    let live = app.session.state().unwrap().view();
    let xf = Xf { rect, center: live.center, scale: f64::from(rect.height()) / live.height, twist: live.twist };
    let drawn = xf.to_screen(Vec2::new(-42.0, 10.0));
    let undrawn = xf.to_screen(Vec2::new(-62.0, -10.0));
    (app, ctx, xf, drawn, undrawn)
}

/// Feed one frame's pointer events to the canvas press handler only, without painting (and thus
/// without letting the background viewport content rebuild install between a press and release).
fn press_frame(app: &mut CadApp, ctx: &egui::Context, xf: Xf, time: f64, events: Vec<egui::Event>) {
    let mut raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        focused: true,
        max_texture_side: Some(8192),
        time: Some(time),
        events,
        ..Default::default()
    };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        let _ = handle_presses(
            app,
            ui,
            &PressContext { rect: xf.rect, xf, inside: true, middle_down: false, mods: egui::Modifiers::NONE, grip_clicks: true, layout_mode: false },
        );
    });
    out.textures_delta.clear();
}

/// A PICKDRAG window started in the drawn part of the viewport and released in a region the
/// installed list has not drawn must not select live objects the user cannot see.
#[test]
fn a_selection_window_dragged_into_an_undrawn_area_cancels_instead_of_selecting_live_objects() {
    for prompting in [false, true] {
        let (mut app, ctx, xf, drawn, undrawn) = panned_split_viewport();
        if prompting {
            app.session.start("select").unwrap();
        }
        let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
        assert!(app.session.pending_window.is_some(), "prompting {prompting}: the drawn press opened a window");
        press_frame(&mut app, &ctx, xf, 0.1, vec![egui::Event::PointerMoved(undrawn)]);
        press_frame(&mut app, &ctx, xf, 1.0, vec![button(undrawn, false)]);
        assert!(app.session.selection().is_empty(), "prompting {prompting}: unseen geometry was selected: {:?}", app.session.selection());
        assert!(app.session.pending_window.is_none(), "prompting {prompting}: the coverage miss left the window open");
    }
}

/// A selection window closed by a click in a region the installed list has not drawn must cancel
/// instead of selecting live objects in the blank area.
#[test]
fn a_selection_window_closed_in_an_undrawn_area_cancels_instead_of_selecting_live_objects() {
    for prompting in [false, true] {
        let (mut app, ctx, xf, drawn, undrawn) = panned_split_viewport();
        if prompting {
            app.session.start("select").unwrap();
        }
        let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
        press_frame(&mut app, &ctx, xf, 0.1, vec![button(drawn, false)]);
        assert!(app.session.pending_window.is_some(), "prompting {prompting}: the blank click opened a window");
        press_frame(&mut app, &ctx, xf, 0.2, vec![egui::Event::PointerMoved(undrawn), button(undrawn, true)]);
        press_frame(&mut app, &ctx, xf, 0.3, vec![button(undrawn, false)]);
        assert!(app.session.selection().is_empty(), "prompting {prompting}: unseen geometry was selected: {:?}", app.session.selection());
        assert!(app.session.pending_window.is_none(), "prompting {prompting}: the coverage miss left the window open");
    }
}

/// Shift+Space over a point outside the active viewport's installed coverage must not build a
/// selection-cycling highlight from live objects in the blank area.
#[test]
fn shift_space_over_an_undrawn_area_does_not_build_a_hover_cycle() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    let at = xf.to_screen(Vec2::new(-57.5, 0.0));
    let raw = xf.to_world(at);
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        focused: true,
        max_texture_side: Some(8192),
        events: vec![
            egui::Event::PointerMoved(at),
            egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT },
            egui::Event::Text(" ".into()),
        ],
        ..Default::default()
    };
    app.raw_input_hook(&ctx, &mut input);
    app.before_input(&ctx);
    let mut stripped = false;
    let mut out = ctx.run_ui(input, |ui| {
        update_hover(&mut app, ui, true, Some(at), Some(raw), xf.scale);
        stripped = ui.input(|i| {
            !i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Space, .. }) || matches!(e, egui::Event::Text(t) if t == " "))
        });
    });
    out.textures_delta.clear();
    assert!(app.canvas.hover_cycle.is_none(), "Shift+Space built a highlight cycle over unseen geometry");
    assert!(app.canvas.hover.is_none(), "unseen geometry became hovered: {:?}", app.canvas.hover);
    assert!(stripped, "Shift+Space over the canvas still submitted as Enter");
}

/// An uncovered press over overlapping live objects must not open the selection-cycling list or
/// pick through a stale Shift+Space highlight; it continues as an empty click.
#[test]
fn an_uncovered_press_does_not_open_or_pick_through_selection_cycling() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.settings.selection_cycling = true;
    app.session.settings.selection_cycling_display = 2;
    let at = xf.to_screen(Vec2::new(-57.5, 0.0));
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(at), button(true)]);
    assert!(app.canvas.cycle.is_none(), "an uncovered press opened the cycling list over unseen geometry");
    assert!(app.session.selection().is_empty(), "an uncovered press selected unseen geometry: {:?}", app.session.selection());
    assert!(app.session.pending_window.is_none(), "an uncovered click did not continue to the empty-click path");

    let far = app.session.doc().unwrap().model.handles()[1];
    app.canvas.hover_cycle = Some((at, vec![far], 0));
    press_frame(&mut app, &ctx, xf, 1.0, vec![egui::Event::PointerMoved(at), button(true)]);
    assert!(app.session.selection().is_empty(), "an uncovered press picked through a stale output cycle: {:?}", app.session.selection());
    assert!(app.canvas.hover_cycle.is_none(), "the stale highlight cycle was not cleared");
}

/// A pending selection window whose saved corner lies in an undrawn area must not complete
/// against live objects when a covered press closes it instead.
#[test]
fn a_covered_press_does_not_complete_a_window_whose_corner_is_undrawn() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::new(-61.0, -10.0), during_command: false });
    let at = xf.to_screen(Vec2::new(-40.0, 10.0));
    press_at(&mut app, &xf, &ctx, at, egui::Modifiers::NONE);
    assert!(app.session.selection().is_empty(), "the window completed against unseen geometry: {:?}", app.session.selection());
    let raw = xf.to_world(at);
    assert!(
        app.session.pending_window.is_some_and(|w| w.corner.near(raw, 1e-3)),
        "the old window was replaced by a fresh one at the press: {:?}",
        app.session.pending_window
    );
}

/// A typed fence or polygon whose saved footprint lies in an undrawn part of the active viewport
/// must be dropped before Enter completes it against live drawing geometry.
#[test]
fn an_uncovered_typed_selection_footprint_is_dropped_before_enter() {
    use cadcraft_engine::select::{SelectKind, SelectMode};
    for (kind, pts) in [
        (SelectKind::Fence, vec![Vec2::new(-57.5, -10.0), Vec2::new(-57.5, 10.0)]),
        (SelectKind::WPolygon, vec![Vec2::new(-60.0, -5.0), Vec2::new(-50.0, -5.0), Vec2::new(-50.0, 5.0), Vec2::new(-60.0, 5.0)]),
    ] {
        let (mut app, ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
        app.session.start("select").unwrap();
        app.session.select_mode = Some(SelectMode { kind, pts, screen: false });
        layout_frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(app.session.selection().is_empty(), "{kind:?}: unseen live objects were selected: {:?}", app.session.selection());
        assert!(app.session.select_mode.is_none(), "{kind:?}: the undrawn footprint mode stayed open");
    }
}

/// An implied window whose saved corner has left the installed coverage is dropped too; a
/// covered corner leaves it open.
#[test]
fn an_implied_window_whose_corner_became_undrawn_is_dropped() {
    let (mut app, _ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::new(-40.0, 0.0), during_command: false });
    discard_uncovered_selection(&mut app);
    assert!(app.session.pending_window.is_some(), "a covered corner keeps the window");
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::new(-57.5, 0.0), during_command: false });
    discard_uncovered_selection(&mut app);
    assert!(app.session.pending_window.is_none(), "an undrawn corner drops the window");
    let covered = cadcraft_engine::select::SelectMode {
        kind: cadcraft_engine::select::SelectKind::Fence,
        pts: vec![Vec2::new(-40.0, -5.0), Vec2::new(-40.0, 5.0)],
        screen: false,
    };
    app.session.select_mode = Some(covered.clone());
    discard_uncovered_selection(&mut app);
    assert_eq!(app.session.select_mode.as_ref(), Some(&covered), "a covered footprint stays open");
    let uncovered = cadcraft_engine::select::SelectMode {
        kind: cadcraft_engine::select::SelectKind::Fence,
        pts: vec![Vec2::new(-57.5, -5.0), Vec2::new(-57.5, 5.0)],
        screen: false,
    };
    app.session.select_mode = Some(uncovered);
    discard_uncovered_selection(&mut app);
    assert!(app.session.select_mode.is_none(), "an undrawn footprint is dropped");
}

/// A held PICKDRAG window that coverage cancels is retired: a Control click can open a
/// replacement window before the physical release, and that release must not complete the
/// replacement from the old drag.
#[test]
fn a_cancelled_drag_does_not_complete_a_replacement_window_on_release() {
    let (mut app, ctx, xf, drawn, _undrawn) = panned_split_viewport();
    let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // A covered press opens a window and keeps its press held.
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
    assert!(app.session.pending_window.is_some(), "the covered press opens a window");
    assert!(app.canvas.press.is_some_and(|p| p.opened_window), "the press owns the window");
    // Changing the view twist invalidates the installed coverage while the press is still down.
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { twist: 0.2, ..v });
    }
    discard_uncovered_selection(&mut app);
    assert!(app.session.pending_window.is_none(), "coverage cancelled the held window");
    // Restore the covered view; a Control click at a covered empty point opens a replacement.
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { twist: 0.0, ..v });
    }
    let replacement = Vec2::new(-38.0, 0.0);
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": replacement.x, "y": replacement.y}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    let after_click = app.session.pending_window.expect("the control click opened a replacement window");
    assert!(after_click.corner.near(replacement, 1e-9), "replacement corner: {:?}", after_click.corner);
    // The physical button comes up after a drag; it must retire with its cancelled window and
    // leave the replacement untouched.
    let drag = xf.to_screen(Vec2::new(-36.0, 0.0));
    press_frame(&mut app, &ctx, xf, 0.1, vec![egui::Event::PointerMoved(drag)]);
    press_frame(&mut app, &ctx, xf, 0.4, vec![egui::Event::PointerMoved(drag), button(drag, false)]);
    let remaining = app.session.pending_window.expect("the old release completed the replacement window");
    assert!(remaining.corner.near(replacement, 1e-9), "the old release moved the replacement corner: {:?}", remaining.corner);
    assert!(app.session.selection().is_empty(), "the old release selected from the replacement: {:?}", app.session.selection());
}

/// A held PICKDRAG window cancelled by a coverage-miss Control click must not let the old
/// physical release complete a replacement window opened afterwards.
#[test]
fn a_coverage_miss_control_click_retires_a_held_drag_window() {
    let (mut app, ctx, xf, drawn, undrawn) = panned_split_viewport();
    let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
    assert!(app.session.pending_window.is_some(), "the covered press opens a window");
    assert!(app.canvas.press.is_some_and(|p| p.opened_window), "the press owns the window");
    app.canvas.xf = Some(xf);
    // A screen Control click in the undrawn part cancels the open window while held.
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": undrawn.x, "y": undrawn.y, "space": "screen"}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    assert!(app.session.pending_window.is_none(), "the coverage-miss click cancelled the held window");
    // A covered empty Control click opens a replacement window.
    let replacement = Vec2::new(-38.0, 0.0);
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": replacement.x, "y": replacement.y}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    let after_click = app.session.pending_window.expect("the control click opened a replacement window");
    assert!(after_click.corner.near(replacement, 1e-9), "replacement corner: {:?}", after_click.corner);
    // The old physical drag release must not complete the replacement.
    let drag = xf.to_screen(Vec2::new(-36.0, 0.0));
    press_frame(&mut app, &ctx, xf, 0.1, vec![egui::Event::PointerMoved(drag)]);
    press_frame(&mut app, &ctx, xf, 0.4, vec![egui::Event::PointerMoved(drag), button(drag, false)]);
    let remaining = app.session.pending_window.expect("the old release completed the replacement window");
    assert!(remaining.corner.near(replacement, 1e-9), "the old release moved the replacement corner: {:?}", remaining.corner);
    assert!(app.session.selection().is_empty(), "the old release selected from the replacement: {:?}", app.session.selection());
}

/// A held PICKDRAG window cancelled by a coverage-miss Control click must not let the old
/// release complete a replacement window reopened at the exact same corner and command state.
#[test]
fn a_cancelled_drag_does_not_complete_a_same_corner_replacement_window() {
    let (mut app, ctx, xf, drawn, undrawn) = panned_split_viewport();
    let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
    let original = app.session.pending_window.expect("the covered press opens a window");
    assert!(app.canvas.press.is_some_and(|p| p.opened_window), "the press owns the window");
    app.canvas.xf = Some(xf);
    // A coverage-miss Control click cancels the held window; the press must be retired.
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": undrawn.x, "y": undrawn.y, "space": "screen"}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    assert!(app.session.pending_window.is_none(), "the coverage-miss click cancelled the held window");
    assert!(app.canvas.press.is_some_and(|p| !p.opened_window), "the coverage-miss click did not retire the held press");
    // Reopen a replacement at the cancelled window's exact corner and command state.
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": original.corner.x, "y": original.corner.y}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    let replacement = app.session.pending_window.expect("the covered control click opened a replacement window");
    assert!(
        replacement.corner == original.corner && replacement.during_command == original.during_command,
        "the replacement reuses the exact corner and command state: {replacement:?} vs {original:?}"
    );
    // The old physical drag release must leave the same-corner replacement pending.
    let drag = xf.to_screen(Vec2::new(-36.0, 0.0));
    press_frame(&mut app, &ctx, xf, 0.1, vec![egui::Event::PointerMoved(drag)]);
    press_frame(&mut app, &ctx, xf, 0.4, vec![egui::Event::PointerMoved(drag), button(drag, false)]);
    let remaining = app.session.pending_window.expect("the old release completed the replacement window");
    assert_eq!(remaining, replacement, "the old release changed the replacement window");
    assert!(app.session.selection().is_empty(), "the old release selected from the replacement: {:?}", app.session.selection());
}

/// A held PICKDRAG window survives a same-space transparent command that takes it into suspended
/// input and restores it: its press keeps ownership, so releasing after the transparent command
/// completes the window instead of leaving it open.
#[test]
fn a_held_window_survives_a_transparent_command_and_completes_on_release() {
    let (mut app, ctx, xf, drawn, _undrawn) = panned_split_viewport_with(|s| {
        s.execute("line", &serde_json::json!({ "points": [[-41.0, 2.0], [-39.0, 4.0]] })).unwrap();
    });
    let target = app
        .session
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Line(l) if l.a.x == -41.0 && l.a.y == 2.0 => Some(e.handle),
            _ => None,
        })
        .expect("the target line is in the model");
    let drag = xf.to_screen(Vec2::new(-38.0, 0.0));
    assert!(super::content_covers_model(&app, xf.to_world(drawn)), "the press is covered");
    assert!(super::content_covers_model(&app, xf.to_world(drag)), "the drag release is covered");
    let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    app.session.start("erase").unwrap();
    // A covered press opens a window and keeps its press held.
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(drawn), button(drawn, true)]);
    let original = app.session.pending_window.expect("the covered press opens a window");
    assert!(app.canvas.press.is_some_and(|p| p.opened_window && p.owns_window(Some(original))), "the press owns the window");
    // A transparent command holds the window aside while keeping the outer command suspended.
    app.session.cmdline("'ID").unwrap();
    assert!(app.session.suspended.is_some(), "ID is running transparently");
    assert!(app.session.pending_window.is_none(), "the transparent command holds the window aside");
    assert_eq!(app.session.suspended_window(), Some(original), "the exact held window is restorable");
    // A frame while ID runs must not retire ownership of the exact held window.
    press_frame(&mut app, &ctx, xf, 0.05, vec![egui::Event::PointerMoved(drawn)]);
    assert!(app.session.suspended_window() == Some(original), "the window is still held aside");
    assert!(app.canvas.press.is_some_and(|p| p.opened_window), "a frame retired the press while its window was suspended");
    // Finishing ID in the same space resumes ERASE and restores the exact window.
    app.session.cmdline("0,0").unwrap();
    assert!(app.session.suspended.is_none(), "ID finished: {}", app.session.prompt_text());
    assert_eq!(app.session.pending_window, Some(original), "the suspended window was not restored");
    // Dragging and releasing now completes the restored window and selects the target line.
    press_frame(&mut app, &ctx, xf, 0.1, vec![egui::Event::PointerMoved(drag)]);
    press_frame(&mut app, &ctx, xf, 0.4, vec![egui::Event::PointerMoved(drag), button(drag, false)]);
    assert!(app.session.pending_window.is_none(), "the release did not complete the restored window");
    assert_eq!(app.session.selection(), vec![target], "the restored window did not select its target: {:?}", app.session.selection());
}

/// A screen-coordinate control click completing a typed W/C/BOX uses the same prospective
/// footprint check as a canvas click: both points covered is not enough when another corner of
/// the world-aligned box lies in the visible undrawn region.
#[test]
fn control_screen_window_checks_prospective_footprint_coverage() {
    let (mut app, ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
    // Rebuild the viewport contents at a turned original view, then pan quietly far enough that a
    // strip of the rotated viewport is visibly blank.
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: v.center + Vec2::new(55.0, 0.0), twist: 0.4, ..v });
    }
    layout_frame(&mut app, &ctx, Vec::new());
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(55.0, 0.0), twist: 0.4, ..v });
    }
    let rect = app.canvas.rect.expect("the canvas has a rect");
    let view = app.session.state().unwrap().view();
    let xf = Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
    app.canvas.xf = Some(xf);
    // Find two covered screen points whose world-aligned box corner is visibly uncovered.
    let mut pts = Vec::new();
    let mut y = rect.top() + 10.0;
    while y < rect.bottom() {
        let mut x = rect.left() + 10.0;
        while x < rect.right() {
            let p = Pos2::new(x, y);
            let w = xf.to_world(p);
            if super::content_covers_model(&app, w) && super::content_covers_visible_model(&app, w) {
                pts.push((p, w));
            }
            x += 25.0;
        }
        y += 25.0;
    }
    let mut pair = None;
    'search: for &(pa, a) in &pts {
        for &(pb, b) in &pts {
            if Bounds2::new(a, b).corners().iter().any(|c| !super::content_covers_visible_model(&app, *c)) {
                pair = Some((pa, pb));
                break 'search;
            }
        }
    }
    let (pa, pb) = pair.expect("a rotated split viewport has two covered points with an uncovered box corner");
    app.session.start("erase").unwrap();
    app.cmdline("w");
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": pa.x, "y": pa.y, "space": "screen"}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    assert_eq!(app.session.select_mode.as_ref().map(|m| m.pts.len()), Some(1), "the first covered corner starts W");
    let (req, _reply) = crate::control::ControlRequest::new("ui.pointer", serde_json::json!({"x": pb.x, "y": pb.y, "space": "screen"}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    assert_eq!(app.session.select_mode.as_ref().map(|m| m.pts.len()), Some(1), "the control click completed a box with an uncovered corner");
}

/// A covered click whose pick aperture reaches an object wholly outside the installed viewport
/// geometry must not pick it: screen-derived hits are constrained to what the viewport drew.
#[test]
fn a_covered_click_does_not_pick_an_object_beyond_installed_coverage() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.execute("line", &serde_json::json!({ "points": [[-43.5, -5.0], [-43.5, 5.0]] })).unwrap();
    let raw = Vec2::new(-42.9, 0.0);
    assert!(super::content_covers_model(&app, raw), "the click point is inside the installed coverage");
    let ap = app.session.pixel_size() * app.session.settings.pickbox.max(1.0) * 1.5;
    assert!(raw.dist(Vec2::new(-43.5, 0.0)) <= ap, "the undrawn line lies within the pick aperture: {} <= {}", raw.dist(Vec2::new(-43.5, 0.0)), ap);
    let at = xf.to_screen(raw);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(&mut app, ui, true, Some(at), Some(raw), xf.scale));
    out.textures_delta.clear();
    assert_eq!(app.canvas.hover, None, "hover picked an object beyond installed coverage through the aperture");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(at), button(true)]);
    press_frame(&mut app, &ctx, xf, 0.1, vec![button(false)]);
    assert!(app.session.selection().is_empty(), "the covered click picked an object outside installed coverage: {:?}", app.session.selection());
    assert!(app.session.pending_window.is_some(), "the empty covered press opens an idle selection window");
}

/// The previously active split viewport must not mask the viewport a script enters between paints.
#[test]
fn switching_viewports_before_paint_drops_the_old_pick_coverage() {
    use cadcraft_engine::doc::{Common, EntityKind, Space};

    let target = Vec2::new(-57.5, 0.0);
    let mut other = None;
    let (mut app, _ctx, _, _, _) = panned_split_viewport_with(|s| {
        let (_, mut vp) = s.state().unwrap().active_viewport().unwrap();
        vp.id = 3;
        vp.center.x += 10.0;
        vp.view_center = target;
        let space = s.state().unwrap().space.clone();
        other = Some(s.doc_mut().unwrap().add(&space, Common::default(), EntityKind::Viewport(vp)).unwrap());
    });
    assert!(!super::content_covers_model(&app, target), "the old split viewport did not draw the target");
    app.session.execute("mspace", &serde_json::json!({"handle": other.unwrap().hex()})).unwrap();

    assert!(super::content_covers_model(&app, target), "the viewport switch inherited the old coverage window");
    sync_view_pick_filter(&mut app);
    assert!(app.session.pick_shown(&Space::Model, target, 0.1).unwrap().is_some(), "the old split viewport hid the newly active one's line");
}

/// Right-click as Enter submits typed coordinates without the screen pointer's pick filter.
#[test]
fn right_click_enter_does_not_filter_the_typed_pick_point() {
    let (mut app, ctx, _, _, _) = panned_split_viewport();
    // Return to the installed view so no background job can make the target pickable while
    // egui sees the pointer move, press and release on distinct frames.
    let st = app.session.state_mut().unwrap();
    let view = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: view.center + Vec2::new(55.0, 0.0), ..view });
    let at = app.canvas.rect.unwrap().center();
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert!(!super::content_covers_model(&app, Vec2::new(-57.5, 0.0)));
    app.options.time_sensitive_right_click = false;
    app.options.right_click_command = crate::options::CommandClick::Enter;
    app.session.start("break").unwrap();
    let object_prompt = app.session.prompt_text();
    app.cmd.buffer = "-57.5,0".into();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    layout_frame(&mut app, &ctx, vec![button(true)]);
    layout_frame(&mut app, &ctx, vec![button(false)]);
    assert!(app.cmd.buffer.is_empty(), "right-click submitted the typed point");
    assert_ne!(app.session.prompt_text(), object_prompt, "the typed coordinate picked a line outside installed coverage");
}

/// A corner of an implied window that pans outside a stencil-clipped MSPACE viewport (by more
/// than the viewport's larger side) while still on the canvas is off the viewport, not an
/// undrawn part of it: the window must survive the viewport content rebuild.
#[test]
fn an_offscreen_corner_of_a_clipped_split_viewport_is_not_dropped() {
    let (mut app, ctx, _line) = clipped_viewport_layout();
    // Zoom the paper view out so the panned corner remains on the canvas.
    app.session.execute("pspace", &serde_json::json!({})).unwrap();
    app.session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 50 })).unwrap();
    app.session.execute("mspace", &serde_json::json!({})).unwrap();
    app.canvas.gpu =
        Some(crate::gpu::GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, stencil: Some(egui_wgpu::wgpu::TextureFormat::Stencil8) });
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(app.canvas.viewport_content().is_some(), "a stencil-clipped active viewport draws its contents apart");
    let xf = app.canvas.xf.expect("the interaction transform");
    let corner = Vec2::new(10.0, 5.0);
    app.session.start("erase").unwrap();
    let opened = press_at(&mut app, &xf, &ctx, xf.to_screen(corner), egui::Modifiers::NONE);
    assert!(opened, "the empty click opens a selection window");
    let pending = app.session.pending_window.expect("the window corner is stored");
    assert!(pending.corner.near(corner, 1e-3), "corner: {:?}", pending.corner);
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(90.0, 0.0), height: v.height, twist: v.twist });
    }
    // Rebuild the installed content for the panned view, then redraw once more so the discard
    // pass sees the rebuilt coverage.
    app.canvas.vp.invalidate();
    layout_frame(&mut app, &ctx, Vec::new());
    let rect = app.canvas.rect.expect("the canvas has a rect");
    let view = app.session.state().unwrap().view();
    let live = Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
    let screen = live.to_screen(corner);
    assert!(rect.contains(screen), "the panned corner is still on the canvas: {screen:?}");
    let st = app.session.state().unwrap();
    let (_, vp) = st.active_viewport().expect("the clipped viewport is still active");
    let p = vp.model_to_paper(corner);
    assert!(
        (p.x - vp.center.x).abs() > vp.width / 2.0 + vp.width.max(vp.height),
        "the corner is outside the viewport by more than its larger side: {p:?}"
    );
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(app.session.pending_window.is_some(), "a clipped viewport dropped a corner outside its rectangle");
}

/// A screen pick must be supported by geometry inside the installed coverage. A polyline with
/// one segment drawn inside the coverage and another only in the unbuilt strip must not be
/// picked through its unbuilt segment just because the handle appears in the installed list.
#[test]
fn a_covered_click_does_not_pick_an_undrawn_part_of_a_drawn_polyline() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport_with(|s| {
        s.execute("pline", &serde_json::json!({ "points": [[-40.0, -5.0], [-40.0, 5.0], [-43.45, 5.0], [-43.45, -5.0]] })).unwrap();
    });
    let raw = Vec2::new(-42.9, 0.0);
    assert!(super::content_covers_model(&app, raw), "the click point is inside the installed coverage");
    let ap = app.session.pixel_size() * app.session.settings.pickbox.max(1.0) * 1.5;
    assert!(raw.dist(Vec2::new(-43.45, 0.0)) <= ap, "the undrawn segment lies within the pick aperture");
    let at = xf.to_screen(raw);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(&mut app, ui, true, Some(at), Some(raw), xf.scale));
    out.textures_delta.clear();
    assert_eq!(app.canvas.hover, None, "hover picked a drawn handle through an unbuilt segment");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    press_frame(&mut app, &ctx, xf, 0.0, vec![egui::Event::PointerMoved(at), button(true)]);
    press_frame(&mut app, &ctx, xf, 0.1, vec![button(false)]);
    assert!(app.session.selection().is_empty(), "the click picked an unbuilt polyline segment: {:?}", app.session.selection());
    assert!(app.session.pending_window.is_some(), "the empty covered press opens an idle selection window");
}

/// An image double-click follows the installed viewport geometry like the other edit handoffs:
/// an image the installed list drew can be picked, one added afterwards at a covered point cannot
/// be reached until the list is rebuilt.
#[test]
fn an_image_is_picked_only_where_the_installed_viewport_content_drew_it() {
    use cadcraft_engine::doc::{Common, EntityKind, Image, Raster, Space};
    use cadcraft_engine::geom::Vec3;
    let image = |x: f64, name: &str| Image {
        insert: Vec3::new(x, -1.0, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(1.0, 1.0),
        path: "a.png".into(),
        name: name.into(),
        ..Image::default()
    };
    let (mut app, _ctx, xf, _drawn, _undrawn) = panned_split_viewport_with(|s| {
        let d = s.doc_mut().unwrap();
        d.rasters.insert("a.png", std::sync::Arc::new(Raster::new(1, 1, vec![255; 4]).unwrap()));
        d.add(&Space::Model, Common::default(), EntityKind::Image(image(-42.0, "a"))).unwrap();
    });
    let old = super::pick::image_at(&app, Vec2::new(-42.0, 0.0), xf.scale).expect("the image the list drew is picked");
    let new = {
        let d = app.session.doc_mut().unwrap();
        d.add(&Space::Model, Common::default(), EntityKind::Image(image(-38.0, "b"))).unwrap()
    };
    assert_ne!(old, new);
    assert!(super::content_covers_model(&app, Vec2::new(-38.0, 0.0)), "the point is inside installed coverage");
    assert_eq!(super::pick::image_at(&app, Vec2::new(-38.0, 0.0), xf.scale), None, "an image absent from the installed list was picked");
}

/// A blank MTEXT without a background draws no primitives, but its width-by-height frame is still
/// a pick target inside the installed coverage (#2810), for hover, clicks and double-click edit.
#[test]
fn a_blank_mtext_is_picked_inside_its_frame_in_a_split_viewport() {
    let (mut app, ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
    let made = app.session.execute("mtext", &serde_json::json!({ "at": [-20.0, 0.0], "text": " ", "height": 2.0, "width": 4.0 })).unwrap();
    let h = Handle::parse_hex(made["handle"].as_str().expect("mtext handle")).expect("handle hex");
    layout_frame(&mut app, &ctx, Vec::new());
    let rect = app.canvas.rect.expect("the canvas has a rect");
    let view = app.session.state().unwrap().view();
    let xf = Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
    let raw = Vec2::new(-19.0, -1.0);
    let at = xf.to_screen(raw);
    assert!(super::content_covers_model(&app, raw), "the frame point is inside the installed coverage");
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(&mut app, ui, true, Some(at), Some(raw), xf.scale));
    out.textures_delta.clear();
    assert_eq!(app.canvas.hover, Some(h), "hover missed the blank MTEXT frame");
    press_at(&mut app, &xf, &ctx, at, egui::Modifiers::NONE);
    assert_eq!(app.session.selection(), vec![h], "the click missed the blank MTEXT frame");
    app.session.set_selection(Vec::new());
    {
        let previous = app.session.set_screen_pointer(true);
        let edited = edit_text_at(&mut app, raw);
        app.session.set_screen_pointer(previous);
        assert!(edited, "double-click edit missed the blank MTEXT frame");
        assert_eq!(app.session.active_command_id(), Some("textedit"), "TEXTEDIT did not start");
        app.session.cancel();
    }
}

/// A selection window corner or typed selection vertex that is off screen is not a blank area
/// the installed viewport has failed to draw: it must stay open across canvas passes.
#[test]
fn an_offscreen_selection_corner_is_not_dropped_by_coverage() {
    let (mut app, _ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::new(1000.0, 1000.0), during_command: false });
    discard_uncovered_selection(&mut app);
    assert!(app.session.pending_window.is_some(), "an off-screen window corner was dropped");
    let offscreen = cadcraft_engine::select::SelectMode {
        kind: cadcraft_engine::select::SelectKind::Fence,
        pts: vec![Vec2::new(1000.0, 1000.0), Vec2::new(-1000.0, -1000.0)],
        screen: false,
    };
    app.session.select_mode = Some(offscreen.clone());
    discard_uncovered_selection(&mut app);
    assert_eq!(app.session.select_mode.as_ref(), Some(&offscreen), "an off-screen typed footprint was dropped");
}

/// A typed window whose corners are off screen completes normally: the canvas must not discard
/// the mode between the two command-line points.
#[test]
fn a_typed_window_with_off_screen_corners_completes() {
    let (mut app, _ctx, _xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.start("erase").unwrap();
    app.cmdline("w");
    app.cmdline("-100,-100");
    assert_eq!(app.session.select_mode.as_ref().map(|m| m.pts.len()), Some(1), "W waits for its second corner");
    discard_uncovered_selection(&mut app);
    assert_eq!(app.session.select_mode.as_ref().map(|m| m.pts.len()), Some(1), "an off-screen typed corner was dropped");
    app.cmdline("100,100");
    assert!(app.session.select_mode.is_none(), "the second off-screen corner did not complete the window");
    app.cmdline("");
    assert!(app.session.running.is_none(), "ERASE did not finish: {}", app.session.prompt_text());
    assert!(app.session.doc().unwrap().model.is_empty(), "the typed window selected nothing to erase");
}

/// The cycling badge cache follows installed coverage and geometry generations at a resting
/// pointer whose interaction projection did not change.
#[test]
fn the_cycling_badge_recomputes_when_installed_coverage_changes() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.settings.selection_cycling = true;
    app.session.settings.selection_cycling_display = 1;
    let at = xf.to_screen(Vec2::new(-57.5, 0.0));
    let raw = xf.to_world(at);
    let badge = |app: &mut CadApp| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(app, ui, true, Some(at), Some(raw), xf.scale));
        out.textures_delta.clear();
        app.canvas.cycle_badge
    };
    assert!(!badge(&mut app), "an uncovered blank point showed the cycling badge");
    app.canvas.vp.invalidate();
    assert!(badge(&mut app), "installing coverage did not refresh the cycling badge at the same pointer and projection");
}

/// The frame that installs a finished background viewport rebuild refreshes pointer feedback at
/// a resting pointer even though the interaction projection did not change: hover and the
/// cycling badge follow the newly drawable geometry in that same frame.
#[test]
fn installing_viewport_content_refreshes_pointer_feedback_at_a_resting_pointer() {
    let (mut app, ctx, xf, _drawn, _undrawn) = panned_split_viewport();
    app.session.settings.selection_cycling = true;
    app.session.settings.selection_cycling_display = 1;
    // Keep the interaction transform bit-for-bit on the installed projection, so the adoption
    // frame's pointer refresh is due to the coverage generation alone and not projection rounding.
    let (active, vp) = app.session.state().unwrap().active_viewport().expect("an active viewport");
    app.canvas.embedded_vps = vec![(active, vp)];
    let at = xf.to_screen(Vec2::new(-57.5, 0.0));
    let pointer = || vec![egui::Event::PointerMoved(at)];
    let builds_before = app.canvas.viewport_content().expect("the viewport content is built").1;
    layout_frame(&mut app, &ctx, pointer());
    if app.canvas.viewport_content().expect("the viewport content is built").1 == builds_before {
        assert!(app.canvas.building(), "the far pan queued a background viewport rebuild");
        assert_eq!(app.canvas.hover, None, "an uncovered pointer must not hover live geometry");
        assert!(!app.canvas.cycle_badge, "an uncovered pointer must not show the cycling badge");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            layout_frame(&mut app, &ctx, pointer());
            let now_builds = app.canvas.viewport_content().expect("the viewport content is built").1;
            if now_builds > builds_before {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for the viewport rebuild to install");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    assert!(app.canvas.hover.is_some(), "the adoption frame did not refresh hover for the installed geometry");
    assert!(app.canvas.cycle_badge, "the adoption frame did not refresh the cycling badge for the installed geometry");
}

/// A quiet pan starts a background rebuild of a clipped viewport while the old list is still
/// drawn and picked. The frame that adopts the finished list then uses its new projection for the
/// pointer-derived state too: cursor, hover and the next frame's pick must not stay on the view
/// the pointer was last sampled in.
#[test]
fn an_adopted_layout_rebuild_refreshes_pointer_state_for_the_installed_projection() {
    let (mut app, ctx, line) = clipped_viewport_layout();
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    let at = app.canvas.xf.expect("the initial transform").to_screen(Vec2::new(10.0, 0.0));
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(app.canvas.hover, Some(line), "the pointer starts over the line");
    assert!(app.canvas.cursor.is_some_and(|c| c.near(Vec2::new(10.0, 0.0), 1e-9)));
    // Pan the viewport quietly by 30 model units: the next frame starts a background rebuild
    // while still drawing the old list at the old projection.
    let st = app.session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(30.0, 0.0), height: v.height, twist: v.twist });
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    let mut job = app.canvas.job.take().expect("the pan queued a background layout rebuild");
    let key = job.key;
    let embedded = std::mem::take(&mut job.embedded_vps);
    let (mut job, tx, _cancel) = super::rebuild::Job::pending(key, Default::default());
    job.embedded_vps = embedded;
    app.canvas.job = Some(job);
    tx.send(super::rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 1.0, mesh: None }).unwrap();
    // The finished build for the panned view installs during this frame's paint; the pointer
    // stays where it is on screen, so its model point moves with the adopted projection.
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    let xf = app.canvas.xf.expect("the adopted frame's interaction transform");
    let raw = xf.to_world(at);
    assert!(raw.near(Vec2::new(-20.0, 0.0), 1e-6), "the pointer maps through the adopted projection: {raw:?}");
    assert!(app.canvas.cursor.is_some_and(|c| c.near(raw, 1e-9)), "cursor stayed on the previous projection: {:?}", app.canvas.cursor);
    assert!(app.session.cursor.near(raw, 1e-9), "session cursor stayed on the previous projection: {:?}", app.session.cursor);
    assert_eq!(app.canvas.hover, None, "hover stayed on the object picked under the previous projection");
    assert!(
        app.canvas.hover_world.is_some_and(|(w, _)| w.near(raw, 1e-9)),
        "hover was recorded for the previous projection: {:?}",
        app.canvas.hover_world
    );
}

/// On the adoption frame of a clipped viewport's background rebuild, a snap marker resolved under
/// the previous projection must be recomputed against the adopted projection instead of being
/// drawn at the model point it snapped to before.
#[test]
fn an_adopted_layout_rebuild_refreshes_a_snap_resolved_on_the_previous_projection() {
    let (mut app, ctx, _line) = clipped_viewport_layout();
    layout_frame(&mut app, &ctx, Vec::new());
    let at = app.canvas.xf.expect("the initial transform").to_screen(Vec2::new(20.0, 0.0));
    app.session.cmdline("line").unwrap();
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert!(app.canvas.snap.is_some(), "the pointer snaps to the line's endpoint under the installed view");
    assert!(app.canvas.cursor.is_some_and(|c| c.near(Vec2::new(20.0, 0.0), 1e-6)), "snapped cursor: {:?}", app.canvas.cursor);
    let st = app.session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(30.0, 0.0), height: v.height, twist: v.twist });
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    let mut job = app.canvas.job.take().expect("the pan queued a background layout rebuild");
    let key = job.key;
    let embedded = std::mem::take(&mut job.embedded_vps);
    let (mut job, tx, _cancel) = super::rebuild::Job::pending(key, Default::default());
    job.embedded_vps = embedded;
    app.canvas.job = Some(job);
    tx.send(super::rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 1.0, mesh: None }).unwrap();
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    let xf = app.canvas.xf.expect("the adopted frame's interaction transform");
    let raw = xf.to_world(at);
    assert!(raw.near(Vec2::new(-10.0, 0.0), 1e-3), "the pointer maps to the adopted point: {raw:?}");
    assert!(app.canvas.snap.is_none(), "a snap from the previous projection survived adoption: {:?}", app.canvas.snap);
    assert!(
        app.canvas.cursor.is_some_and(|c| c.near(raw, 1e-9)),
        "the command preview cursor stayed on the previous projection: {:?}",
        app.canvas.cursor
    );
}

/// A quiet zoom changes the viewport's stored view scale while the installed list still draws the
/// old projection. Hover picks against the geometry shown, so its pick aperture and recorded
/// scale must be the installed projection's, not the newer stored view's.
#[test]
fn a_stale_clipped_viewport_hover_uses_the_installed_projection_scale() {
    let (mut app, ctx, line) = clipped_viewport_layout();
    layout_frame(&mut app, &ctx, Vec::new());
    let rect = app.canvas.rect.expect("the canvas has a rect");
    let at = app.canvas.xf.expect("the initial transform").to_screen(Vec2::new(10.0, 0.0));
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(app.canvas.hover, Some(line), "the pointer starts over the line");
    let st = app.session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center, height: v.height * 2.0, twist: v.twist });
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    let xf = app.canvas.xf.expect("the displayed transform");
    let live_scale = f64::from(rect.height()) / app.session.state().unwrap().view().height;
    assert!((xf.scale - live_scale).abs() > 1e-6, "the installed projection lags the stored view's scale");
    let (_, scale) = app.canvas.hover_world.expect("hover was picked");
    assert_eq!(scale.to_bits(), xf.scale.to_bits(), "hover picked with the stored view's scale instead of the installed projection's");
    assert!((app.session.pixel_size() - 1.0 / xf.scale).abs() < 1e-12, "engine picking uses the stored view's scale: {}", app.session.pixel_size());
    // The displayed aperture is PICKBOX * 1.5 pixels; 6 points from the line is outside it,
    // but inside the stored view's larger world aperture after the quiet zoom.
    let pointer = xf.to_screen(Vec2::new(10.0, -6.0 / xf.scale));
    press_at(&mut app, &xf, &ctx, pointer, egui::Modifiers::NONE);
    assert!(app.session.selection().is_empty(), "a covered press picked with the stored view's larger aperture: {:?}", app.session.selection());
}

/// A clipped viewport held in the layout list while its background rebuild is pending picks an
/// annotative object at the annotation scale of the installed projection, not the newer stored
/// viewport scale: an object visible only at the installed scale remains pickable.
#[test]
fn a_stale_clipped_viewport_picks_annotative_objects_at_its_installed_scale() {
    let (mut app, ctx, note) = annotative_clipped_viewport("1:50", 300.0);
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    let at = app.canvas.xf.expect("the initial installed projection").to_screen(Vec2::new(30.0, -10.0));
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { height: v.height * 5.0, ..v });
    }
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(app.canvas.hover, Some(note), "hover missed an annotation visible at the installed 1:50 scale");
    let xf = app.canvas.xf.expect("the installed projection");
    press_at(&mut app, &xf, &ctx, at, egui::Modifiers::NONE);
    assert_eq!(app.session.selection(), vec![note], "the click missed an annotation visible at the installed 1:50 scale");
}

/// An annotative object visible only at the newer stored scale is not in the installed layout
/// list yet, so a click that maps through the installed projection must not pick it.
#[test]
fn a_stale_clipped_viewport_does_not_pick_annotative_objects_only_at_the_live_scale() {
    let (mut app, ctx, _note) = annotative_clipped_viewport("1:10", 300.0);
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    let at = app.canvas.xf.expect("the initial installed projection").to_screen(Vec2::new(15.0, -2.5));
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { height: v.height / 5.0, ..v });
    }
    layout_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(app.canvas.hover, None, "hover picked an annotation absent from the installed 1:50 list");
    let xf = app.canvas.xf.expect("the installed projection");
    press_at(&mut app, &xf, &ctx, at, egui::Modifiers::NONE);
    assert!(app.session.selection().is_empty(), "the click picked an annotation absent from the installed 1:50 list: {:?}", app.session.selection());
    assert!(app.session.pending_window.is_some(), "the empty click opened an idle selection window");
}

/// Fence points clicked on screen are completed by Enter outside the screen-pointer scope, but
/// the fence still hits an annotation at the installed 1:50 annotation scale, not the live scale.
#[test]
fn a_stale_clipped_viewport_fence_enter_uses_the_installed_annotation_scale() {
    let (mut app, ctx, note) = annotative_clipped_viewport("1:50", 300.0);
    layout_frame(&mut app, &ctx, Vec::new());
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    let old_xf = app.canvas.xf.expect("the initial installed projection");
    let a = old_xf.to_screen(Vec2::new(0.0, 10.0));
    let b = old_xf.to_screen(Vec2::new(70.0, -30.0));
    {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { height: v.height * 5.0, ..v });
    }
    layout_frame(&mut app, &ctx, Vec::new());
    let xf = app.canvas.xf.expect("the installed projection");
    app.session.start("erase").unwrap();
    app.session.cmdline("f").unwrap();
    assert!(app.session.select_mode.is_some(), "F starts a fence");
    press_at(&mut app, &xf, &ctx, a, egui::Modifiers::NONE);
    press_at(&mut app, &xf, &ctx, b, egui::Modifiers::NONE);
    assert_eq!(app.session.select_mode.as_ref().map(|m| m.pts.len()), Some(2), "two screen-clicked fence points");
    app.session.input(Input::Enter).unwrap();
    assert!(app.session.select_mode.is_none(), "Enter completes the fence");
    app.session.input(Input::Enter).unwrap();
    assert!(app.session.running.is_none(), "ERASE finished: {}", app.session.prompt_text());
    assert!(app.session.doc().unwrap().entity(note).is_none(), "the fence missed an annotation visible only at the installed 1:50 scale");
}

/// A quiet pan back to the installed view of a clipped viewport (no stencil buffer) cancels the
/// obsolete background layout rebuild instead of leaving capture waiting on the old view.
#[test]
fn returning_to_the_installed_clipped_viewport_view_cancels_the_obsolete_layout_job() {
    use cadcraft_engine::doc::{Circle, Common, Drawing, EntityKind, Line, Space, Viewport};
    use cadcraft_engine::geom::Vec3;
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip = d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap();
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: Some(clip),
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = cadcraft_engine::Session::empty();
    session.open_drawing(d, "clip view", None);
    session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 10 })).unwrap();
    session.execute("mspace", &serde_json::json!({})).unwrap();
    let mut app = CadApp::new(session, crate::Services::default());
    app.canvas.zoom_pending = false;
    let frame = |app: &mut CadApp, ctx: &egui::Context| {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
            focused: true,
            max_texture_side: Some(8192),
            ..Default::default()
        };
        app.raw_input_hook(ctx, &mut raw);
        app.before_input(ctx);
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    let pan = |app: &mut CadApp, dx: f64| {
        let st = app.session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(dx, 0.0), height: v.height, twist: v.twist });
    };
    frame(&mut app, &ctx);
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    pan(&mut app, 30.0);
    frame(&mut app, &ctx);
    let key = app.canvas.job.as_ref().expect("the pan queued a background layout rebuild").key;
    let (job, _tx, cancel) = super::rebuild::Job::pending(key, Default::default());
    app.canvas.job = Some(job);
    assert!(app.canvas.geometry_pending(), "the queued build is for the panned view");
    // Returning to the installed view hits the cached list; its obsolete job is cancelled.
    pan(&mut app, -30.0);
    frame(&mut app, &ctx);
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed), "the obsolete build was cancelled");
    assert!(!app.canvas.building(), "no build remains for the installed view");
    assert!(!app.canvas.geometry_pending());
    // A finished build for the view just left is discarded too: the installed list already
    // matches the returned view and still covers what is visible.
    pan(&mut app, 30.0);
    frame(&mut app, &ctx);
    let key = app.canvas.job.as_ref().expect("the pan queued another background layout rebuild").key;
    let before = app.canvas.list_gen;
    let (job, tx, cancel) = super::rebuild::Job::pending(key, Default::default());
    app.canvas.job = Some(job);
    tx.send(super::rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 1.0, mesh: None }).unwrap();
    pan(&mut app, -30.0);
    frame(&mut app, &ctx);
    assert_eq!(app.canvas.list_gen, before, "the finished build for the abandoned view did not replace the installed list");
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed), "the completed job was dropped");
    assert!(app.canvas.list.is_some(), "the installed list still serves the returned view");
    assert!(!app.canvas.building(), "no build remains for the installed view");
    assert!(!app.canvas.geometry_pending());
}

/// Adopting a finished background rebuild of an embedded viewport view must move the frame's
/// interaction projection to the view the installed list now draws, so its geometry, grips and
/// vertex markers share one projection and capture may admit that frame.
#[test]
fn an_adopted_layout_rebuild_updates_the_frame_projection_with_its_list() {
    use cadcraft_engine::doc::{Circle, Common, Drawing, EntityKind, Line, Space, Viewport};
    use cadcraft_engine::geom::Vec3;
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip = d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap();
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: Some(clip),
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = cadcraft_engine::Session::empty();
    session.open_drawing(d, "adoption view", None);
    session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    session.execute("view.set", &serde_json::json!({ "center": [5, 4], "height": 10 })).unwrap();
    session.execute("mspace", &serde_json::json!({})).unwrap();
    let mut app = CadApp::new(session, crate::Services::default());
    app.canvas.zoom_pending = false;
    let frame = |app: &mut CadApp, ctx: &egui::Context| {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
            focused: true,
            max_texture_side: Some(8192),
            ..Default::default()
        };
        app.raw_input_hook(ctx, &mut raw);
        app.before_input(ctx);
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    frame(&mut app, &ctx);
    assert!(!app.canvas.building(), "the initial clipped layout list builds synchronously");
    let installed_center = app.canvas.xf.expect("the initial interaction transform").center;
    // A quiet pan changes the viewport's stored view; the next frame starts a background rebuild
    // while still drawing and interacting with the installed list's view.
    let st = app.session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(30.0, 0.0), height: v.height, twist: v.twist });
    frame(&mut app, &ctx);
    let mut job = app.canvas.job.take().expect("the pan queued a background layout rebuild");
    let key = job.key;
    let embedded = std::mem::take(&mut job.embedded_vps);
    let (mut job, tx, _cancel) = super::rebuild::Job::pending(key, Default::default());
    job.embedded_vps = embedded;
    app.canvas.job = Some(job);
    tx.send(super::rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 1.0, mesh: None }).unwrap();
    // The finished build for the panned view installs during this frame's paint.
    frame(&mut app, &ctx);
    let live = app.session.state().unwrap().view();
    let xf = app.canvas.xf.expect("the adopted frame's interaction transform");
    assert!(
        xf.center.dist(live.center) < 1e-9,
        "the adopted list draws with the panned view's projection: {:?} vs {:?} (installed {:?})",
        xf.center,
        live.center,
        installed_center
    );
    assert!(!app.canvas.geometry_pending(), "the adopted list is current, so capture can admit the frame");
}

/// A retained layout job must not hide that the installed list embeds an older viewport view:
/// capture would issue a screenshot of the previous view while the job is still running.
#[test]
fn geometry_pending_follows_the_current_viewport_view_not_a_retained_job() {
    let installed: ListKey = (1, 2, 0, 0, false, false, 7, true, false);
    let (job, _tx, _cancel) = super::rebuild::Job::pending(installed, Default::default());
    let mut c = CanvasState { key: installed, wanted_vp_view: (8, true), job: Some(job), ..Default::default() };
    assert!(c.geometry_pending(), "the layout's embedded viewport view moved");
    c.wanted_vp_view = (7, true);
    assert!(!c.geometry_pending(), "the installed list is current again");
}

/// #1118: at TRIM's Crossing stage the prompt does not change with Shift, so holding Shift flips
/// the cached highlight to the opposite edit and back only through the `session.shift_down` cache bit.
/// The cursor stays fixed; only `shift_down` changes across the frames below.
#[test]
fn trim_shift_flips_the_cached_crossing_highlight_with_a_steady_prompt() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for points in [[[4, -5], [4, 5]], [[10, -5], [10, 5]], [[0, 0], [8, 0]]] {
        app.run("line", serde_json::json!({ "points": points })).unwrap();
    }
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    app.session.cmdline("trim").unwrap();
    app.session.input(Input::Keyword("Crossing".into())).unwrap();
    app.session.input(Input::Point(Vec2::new(4.5, -1.0))).unwrap();
    let cursor = app.canvas.xf.unwrap().to_screen(Vec2::new(6.0, 1.0));
    painted_text(&mut app, &ctx, cursor);
    let prompt = app.session.prompt_text();
    assert_eq!(prompt, "TRIM Specify opposite corner:", "the Crossing prompt is steady under Shift");
    let part = app.canvas.hover_part.list.as_ref().expect("a part of the line is highlighted");
    assert!((part.bounds.min.x - 4.0).abs() < 1e-6 && (part.bounds.max.x - 8.0).abs() < 1e-6, "the piece a click removes: {:?}", part.bounds);
    let (hover, cursor, scale) = (app.canvas.hover, app.canvas.cursor, app.canvas.xf.unwrap().scale);
    let computed = app.canvas.hover_part.list_gen;
    app.session.shift_down = true;
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    assert_eq!(app.session.prompt_text(), prompt, "the prompt is unchanged by Shift at Crossing");
    assert_ne!(app.canvas.hover_part.list_gen, computed, "shift recomputes the highlight at a resting cursor");
    let part = app.canvas.hover_part.list.as_ref().expect("the opposite part is highlighted");
    assert!((part.bounds.min.x - 8.0).abs() < 1e-6 && (part.bounds.max.x - 10.0).abs() < 1e-6, "the stretch a shift-click adds: {:?}", part.bounds);
    let flipped = app.canvas.hover_part.list_gen;
    app.session.shift_down = false;
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    assert_eq!(app.session.prompt_text(), prompt, "releasing Shift keeps the Crossing prompt");
    assert_ne!(app.canvas.hover_part.list_gen, flipped, "releasing shift recomputes it again");
    let part = app.canvas.hover_part.list.as_ref().expect("the original part is highlighted");
    assert!((part.bounds.min.x - 4.0).abs() < 1e-6 && (part.bounds.max.x - 8.0).abs() < 1e-6, "back to the trim piece: {:?}", part.bounds);
}

/// #4211: with just the stem of a T picked, moving across the bar draws the
/// corner on the hovered side. Look at the geometry the canvas actually paints.
#[test]
fn corner_preview_changes_sides_on_the_canvas_before_the_second_click() {
    fn connects(s: &Shape, a: Pos2, b: Pos2, arc: bool) -> bool {
        let points: &[Pos2] = match s {
            Shape::Vec(items) => return items.iter().any(|s| connects(s, a, b, arc)),
            Shape::LineSegment { points, .. } if !arc => points,
            Shape::Path(p) if arc && p.points.len() > 2 => &p.points,
            _ => return false,
        };
        let (Some(x), Some(y)) = (points.first(), points.last()) else { return false };
        (x.distance(a) < 0.5 && y.distance(b) < 0.5) || (x.distance(b) < 0.5 && y.distance(a) < 0.5)
    }

    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for points in [[[0, 0], [0, 10]], [[-10, 0], [10, 0]]] {
        app.run("line", serde_json::json!({ "points": points })).unwrap();
    }
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    app.session.zoom_extents().unwrap();
    for (command, arc) in [("FILLET R 2 0,5", true), ("CHAMFER D 2 2 0,5", false)] {
        app.session.script(&format!("{command}\n")).unwrap();
        painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        for side in [-1.0, 1.0] {
            let xf = app.canvas.xf.unwrap();
            let pointer = xf.to_screen(Vec2::new(5.0 * side, 0.0));
            let out = painted_frame(&mut app, &ctx, pointer, egui::Modifiers::NONE);
            let corner = |x| {
                let a = xf.to_screen(Vec2::new(0.0, 2.0));
                let b = xf.to_screen(Vec2::new(x, 0.0));
                out.shapes.iter().any(|s| connects(&s.shape, a, b, arc))
            };
            assert!(corner(2.0 * side) && !corner(-2.0 * side), "{command}, side {side}");
        }
        app.session.cancel();
    }
}

/// #1118: pressing and releasing Shift through the UI (an `egui::Event::ModifiersChanged`
/// in the frame's events) flips the TRIM rollover preview to the opposite edit and back, at a resting
/// cursor: `canvas.rs` reads `p.mods.shift` into `session.shift_down`.
#[test]
fn shift_modifier_at_rest_flips_the_rollover_preview_through_the_canvas() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for points in [[[4, -5], [4, 5]], [[10, -5], [10, 5]], [[0, 0], [8, 0]]] {
        app.run("line", serde_json::json!({ "points": points })).unwrap();
    }
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    app.session.cmdline("trim").unwrap();
    let cursor = app.canvas.xf.unwrap().to_screen(Vec2::new(6.0, 0.0));

    painted_text_with(&mut app, &ctx, cursor, egui::Modifiers::NONE);
    assert!(!app.session.shift_down, "no modifier held: shift is up");
    let part = app.canvas.hover_part.list.as_ref().expect("a part of the line is highlighted");
    assert!((part.bounds.min.x - 4.0).abs() < 1e-6 && (part.bounds.max.x - 8.0).abs() < 1e-6, "the piece a click removes: {:?}", part.bounds);

    painted_text_with(&mut app, &ctx, cursor, egui::Modifiers::SHIFT);
    assert!(app.session.shift_down, "shift held through the canvas reaches the session");
    let part = app.canvas.hover_part.list.as_ref().expect("the opposite part is highlighted");
    assert!((part.bounds.min.x - 8.0).abs() < 1e-6 && (part.bounds.max.x - 10.0).abs() < 1e-6, "the stretch a shift-click adds: {:?}", part.bounds);

    painted_text_with(&mut app, &ctx, cursor, egui::Modifiers::NONE);
    assert!(!app.session.shift_down, "shift released: shift is up again");
    let part = app.canvas.hover_part.list.as_ref().expect("the original part is highlighted");
    assert!((part.bounds.min.x - 4.0).abs() < 1e-6 && (part.bounds.max.x - 8.0).abs() < 1e-6, "back to the trim piece: {:?}", part.bounds);
}

/// Edit Attributes (INSERT with ATTDIA 1) is modal like Leader Settings: a quick right-click on the
/// drawing beside it is no Enter, which would take the first value's default and close the dialog.
/// (A left click there is no answer anyway: INSERT ignores a point at a value prompt.)
#[test]
fn the_drawing_takes_no_right_click_while_edit_attributes_is_up() {
    use serde_json::json;
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.run("setvar", json!({ "name": "ATTDIA", "value": 1 })).unwrap();
    let a = app.run("attdef", json!({ "tag": "A", "prompt": "Room", "default": "101", "at": [0, 2] })).unwrap();
    app.run("block", json!({ "name": "T", "base": [0, 0], "handles": [a["handle"]], "keep": "delete" })).unwrap();
    app.start("insert");
    app.cmdline("T");
    for i in [Input::Point(Vec2::new(50.0, 0.0)), Input::Enter, Input::Enter, Input::Enter] {
        app.session.input(i).unwrap();
    }
    assert!(app.session.attribute_entry().is_some());
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() };
    for _ in 0..4 {
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        output.textures_delta.clear();
    }
    click_drawing(&mut app, egui::PointerButton::Secondary);
    assert!(app.session.attribute_entry().is_some());
}

/// A press on a line's grip with no command running, held while QLEADER and its Settings are typed:
/// releasing it beside Leader Settings is no grip click, which would cancel QLEADER for a grip edit
/// and lose the dialog's draft.
#[test]
fn a_press_held_from_before_a_command_dialog_is_no_click_on_release() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.run("line", serde_json::json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.handles()[0];
    // The grip at (0, 0) well left of the dialog, which is centred on the window.
    app.session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: Vec2::new(100.0, 0.0), height: 200.0, twist: 0.0 });
    app.session.set_selection(vec![line]);
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let screen = Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0)));
    let frame = |app: &mut CadApp, events: Vec<egui::Event>| {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: screen, events, ..Default::default() }, |ui| app.ui(ui));
        output.textures_delta.clear();
    };
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let grip = app.canvas.xf.unwrap().to_screen(Vec2::new(0.0, 0.0));
    let m = egui::Modifiers::NONE;
    // The pointer comes from beside the grip and goes down on it in one frame.
    frame(&mut app, vec![egui::Event::PointerMoved(grip + vec2(40.0, 40.0))]);
    frame(
        &mut app,
        vec![
            egui::Event::PointerMoved(grip),
            egui::Event::PointerButton { pos: grip, button: egui::PointerButton::Primary, pressed: true, modifiers: m },
        ],
    );
    assert!(app.canvas.press.as_ref().is_some_and(press::Press::is_on_grip), "the press is on the grip");
    app.cmdline("qleader");
    app.cmdline("s");
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    app.qleader_dlg.as_mut().unwrap().draft.underline = true;
    frame(&mut app, vec![egui::Event::PointerButton { pos: grip, button: egui::PointerButton::Primary, pressed: false, modifiers: m }]);
    frame(&mut app, vec![]);
    assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline));
    assert_eq!(app.session.settings_dialog(), Some("qleader"));
}

/// The hovered object follows what is under a resting pointer: another drawing made active, or
/// the object moved away from under it, repicks without the pointer moving.
#[test]
fn a_resting_pointer_repicks_after_a_drawing_switch_or_an_edit() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.run("line", serde_json::json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.handles()[0];
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    /// What is hovered after a frame with the pointer resting on the line's middle.
    fn hover(app: &mut CadApp, ctx: &egui::Context) -> Option<Handle> {
        let (at, on_line) = (Some(Pos2::new(200.0, 150.0)), Some(Vec2::new(50.0, 0.0)));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| update_hover(app, ui, true, at, on_line, 2.0));
        output.textures_delta.clear();
        app.canvas.hover
    }
    assert_eq!(hover(&mut app, &ctx), Some(line), "the line is under the pointer");
    app.run("new", serde_json::json!({})).unwrap();
    assert_eq!(hover(&mut app, &ctx), None, "the new drawing is empty, yet the other drawing's line stayed hovered");
    crate::menus::activate(&mut app, "document.prev");
    assert_eq!(hover(&mut app, &ctx), Some(line), "back on the first drawing, its line is under the pointer again");
    app.session.execute("move", &serde_json::json!({ "handles": [line.hex()], "delta": [0, 500] })).unwrap();
    assert_eq!(hover(&mut app, &ctx), None, "the line moved away from under the pointer, yet stayed hovered");
}

/// With grid snap on, the crosshair steps onto the snap grid at a point prompt before the first
/// point is picked, where it followed the pointer freely until a click (#3940). With snap off it
/// follows the pointer.
#[test]
fn grid_snap_holds_the_crosshair_on_the_grid_at_a_point_prompt() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let xf = Xf { rect, center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    let ctx = egui::Context::default();
    let unit = app.session.doc().unwrap().header.snap_unit();
    // A pointer a little off a grid point, nearer it than half a snap step.
    let grid_pt = Vec2::new(3.0 * unit.x, -2.0 * unit.y);
    let hover = xf.to_screen(grid_pt + unit * 0.3);
    app.start("rectang");
    assert!(app.session.current_prompt().is_some_and(|p| cadcraft_engine::pointmod::accepts(&p)), "RECTANG asks for its first corner");

    app.session.settings.snapmode = true;
    track_cursor(&mut app, Some(xf.to_world(hover)), &xf, &ctx, None, false);
    let at = crosshair_at(&app, &xf, hover);
    assert!(at.distance(hover) > 1.0, "the crosshair left the pointer for the grid: {at:?} {hover:?}");
    assert!(xf.to_world(at).near(grid_pt, 1e-6 * unit.x), "the crosshair sits on the grid point the pick lands on");

    app.session.settings.snapmode = false;
    track_cursor(&mut app, Some(xf.to_world(hover)), &xf, &ctx, None, false);
    assert_eq!(crosshair_at(&app, &xf, hover), hover, "with snap off the crosshair follows the pointer");
}

/// On a layout tab the aids are drawn over the white sheet and the grey surround around it, and no
/// one ink holds 3:1 on both. A line that runs off the sheet is split at its edge: the part over
/// the sheet gets the sheet's ink, the rest the surround's, and together the regions cover the
/// whole clip, none twice.
#[test]
fn aids_crossing_the_sheet_edge_take_the_ink_of_the_surface_under_each_part() {
    let ctx = egui::Context::default();
    let clip = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let painter = egui::Painter::new(ctx, egui::LayerId::background(), clip);
    let t = Tokens::get();
    let paper = Rect::from_min_max(pos2(100.0, 50.0), pos2(500.0, 400.0));
    let mut seen = Vec::new();
    AidSurface::new(&t, Some(paper), false).paint(&painter, &t, |p, ink| seen.push((p.clip_rect(), ink)));
    let area: f32 = seen.iter().map(|(r, _)| r.width() * r.height()).sum();
    assert_eq!(area, clip.width() * clip.height(), "the regions cover the clip exactly: {seen:?}");
    for (i, (a, _)) in seen.iter().enumerate() {
        for (b, _) in &seen[i + 1..] {
            let o = a.intersect(*b);
            assert!(o.width() <= 0.0 || o.height() <= 0.0, "regions overlap: {a:?} {b:?}");
        }
    }
    let sheet = t.aids_over(t.paper);
    let around = Tokens::aids_over_sheet_surround();
    for (r, ink) in &seen {
        let over_sheet = paper.contains_rect(*r);
        assert_eq!(*ink, if over_sheet { sheet } else { around }, "{r:?}");
    }
    assert!(seen.iter().any(|(r, _)| paper.contains_rect(*r)) && seen.len() == 5, "the sheet and four strips of surround: {}", seen.len());

    // Off the sheet entirely, or with no sheet, nothing is split.
    let mut seen = Vec::new();
    AidSurface::new(&t, Some(Rect::from_min_size(pos2(900.0, 0.0), vec2(10.0, 10.0))), false)
        .paint(&painter, &t, |p, ink| seen.push((p.clip_rect(), ink)));
    assert_eq!(seen, vec![(clip, around)]);
    let mut seen = Vec::new();
    AidSurface::new(&t, None, false).paint(&painter, &t, |p, ink| seen.push((p.clip_rect(), ink)));
    assert_eq!(seen, vec![(clip, t.aids_over(t.canvas))]);
}

/// A comparison shown on a layout with the default surround uses the model palette for the aids.
/// With no comparison, or one for another drawing or tab, the aids follow the sheet and surround.
#[test]
fn aids_ignore_the_sheet_only_while_the_comparison_dims_the_view() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let clip = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
    let paper = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
    let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), clip);
    let t = Tokens::DARK;
    let painted = |app: &CadApp| {
        let mut seen = Vec::new();
        AidSurface::new(&t, Some(paper), compare::shown(app).is_some()).paint(&painter, &t, |p, ink| seen.push((p.clip_rect(), ink)));
        seen
    };
    let surround = Rect::from_min_max(pos2(paper.right(), clip.top()), clip.max);
    let layout = vec![(paper, t.aids_over(t.paper)), (surround, Tokens::aids_over_sheet_surround())];
    assert_eq!(painted(&app), layout, "no comparison");
    let (uid, space) = {
        let st = app.session.state().unwrap();
        (st.uid, st.space.clone())
    };
    let cmp = |uid, space| cadcraft_engine::cmd::file::compare::Comparison {
        uid,
        other_uid: None,
        space,
        other_name: String::new(),
        other: std::sync::Arc::new(cadcraft_doc::Drawing::default()),
        other_path: None,
        xdata: false,
        added: Vec::new(),
        removed: Vec::new(),
        changed: Vec::new(),
        common: 0,
        truncated: false,
        regions: Vec::new(),
        at: None,
    };
    app.session.compare = Some(cmp(uid, space.clone()));
    assert_eq!(painted(&app), vec![(clip, t.aids_over(t.canvas))], "the comparison for this drawing and tab dims the sheet");
    assert!(compare::shown(&app).is_some());
    app.session.compare = Some(cmp(uid + 1, space));
    assert_eq!(painted(&app), layout, "a comparison made for another drawing is not drawn");
    app.session.compare = Some(cmp(uid, cadcraft_doc::Space::Paper("Layout1".into())));
    assert_eq!(painted(&app), layout, "a comparison made for another tab is not drawn");
}

#[test]
fn aids_keep_contrast_on_the_custom_surround_under_compare() {
    let clip = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), clip);
    let paper = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0));
    let luminance = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
    };
    for (base, layout_bg) in [(Tokens::DARK, Color32::WHITE), (Tokens::LIGHT, Color32::BLACK)] {
        let model = base.aids_over(base.canvas);
        let mut seen = Vec::new();
        AidSurface::new(&base, Some(paper), true).paint(&painter, &base, |p, ink| seen.push((p.clip_rect(), ink)));
        assert_eq!(seen, vec![(clip, model)], "COMPARE uses the model palette on the default surround");

        let t = Tokens { layout_bg, ..base };
        let washed = luminance(layout_bg.blend(compare::dimmer(&t)));
        seen.clear();
        AidSurface::new(&t, Some(paper), true).paint(&painter, &t, |p, ink| seen.push((p.clip_rect(), ink)));
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], (paper, model));
        let (region, (ink, faint)) = seen[1];
        assert_eq!(region, Rect::from_min_max(pos2(paper.right(), clip.top()), clip.max));
        for color in [ink, faint] {
            let ink = luminance(color);
            let ratio = ink.max(washed) / ink.min(washed);
            assert!(ratio >= 3.0, "{color:?} on the washed surround: {ratio:.2}:1");
        }
    }
}

/// The crosshair takes its ink from the surface under where it is drawn: held on a grid point on
/// the sheet while the pointer is just off it, it is dark on the white paper, not the light ink
/// of the dark surround.
#[test]
fn a_grid_held_crosshair_takes_its_ink_from_the_paper_it_sits_on() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let xf = Xf { rect, center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    let ctx = egui::Context::default();
    let unit = app.session.doc().unwrap().header.snap_unit();
    let grid_pt = Vec2::new(3.0 * unit.x, -2.0 * unit.y);
    let hover = xf.to_screen(grid_pt + unit * 0.3);
    app.start("rectang");
    app.session.settings.snapmode = true;
    track_cursor(&mut app, Some(xf.to_world(hover)), &xf, &ctx, None, false);
    let at = crosshair_at(&app, &xf, hover);
    // The sheet's edge runs between the grid point and the pointer.
    let edge = (at.x + hover.x) / 2.0;
    let paper =
        if at.x < hover.x { Rect::from_min_max(pos2(0.0, 0.0), pos2(edge, 600.0)) } else { Rect::from_min_max(pos2(edge, 0.0), pos2(800.0, 600.0)) };
    assert!(paper.contains(at) && !paper.contains(hover), "{paper:?} {at:?} {hover:?}");
    let t = Tokens::get();
    let surround = Color32::from_gray(0x30);
    let (drawn, ink) = crosshair_spot(&app, &xf, hover, Some(paper), &t, surround);
    assert_eq!(drawn, at);
    assert_eq!(ink, crate::theme::crosshair_color(t.paper), "the ink of the paper under the crosshair");
    assert_ne!(ink, crate::theme::crosshair_color(surround));
}

#[test]
fn a_layout_crosshair_contrasts_with_a_custom_surround() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let xf = Xf { rect, center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    let paper = Rect::from_min_max(pos2(200.0, 100.0), pos2(600.0, 500.0));
    let hover = pos2(100.0, 300.0);
    let surround = Color32::from_rgb(0, 0xd4, 0);
    let t = Tokens { crosshair: Color32::RED, ..Tokens::DARK };
    let (_, off_sheet) = crosshair_spot(&app, &xf, hover, Some(paper), &t, surround);
    assert_eq!(off_sheet, Color32::BLACK, "black has higher contrast on green");
    let default = crate::theme::SHEET_SURROUND;
    assert_eq!(crosshair_spot(&app, &xf, hover, Some(paper), &t, default).1, crate::theme::crosshair_color(default));
    assert_eq!(crosshair_spot(&app, &xf, hover, None, &t, surround).1, t.crosshair, "the model-space override still applies");
    app.canvas.grid = Some(Vec2::ZERO);
    assert_eq!(crosshair_spot(&app, &xf, hover, Some(paper), &t, surround).1, crate::theme::crosshair_color(t.paper));
}

/// #4272 review: a locked Dynamic Input value clicked on a displacement prompt goes through the
/// click path, not just the helper. The UCS is moved to (100, 50) and turned 90°, a line runs from
/// (0, 0) to (10, 0), and STRETCH's displacement prompt is reached with the crossing window around
/// the line's start. `3,` is typed in the X box, so the displacement is X 3 and the pointer's UCS Y.
/// Returns the app, the line, and the canvas transform.
fn stretch_displacement_prompt_in_a_turned_ucs() -> (CadApp, Handle, Xf) {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.session.settings.dynmode = true;
    app.run("line", serde_json::json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.handles()[0];
    app.run("ucs", serde_json::json!({ "option": "origin", "origin": [100, 50] })).unwrap();
    app.run("ucs", serde_json::json!({ "option": "z", "angle": 90 })).unwrap();
    let xf = Xf { rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    app.canvas.xf = Some(xf);
    app.start("stretch");
    // The crossing window (right to left) takes the line's start (0, 0) alone; Enter ends
    // selection, then Displacement at the base point prompt.
    app.session.input(Input::Point(Vec2::new(1.0, 1.0))).unwrap();
    app.session.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
    app.session.input(Input::Enter).unwrap();
    app.session.input(Input::Keyword("Displacement".into())).unwrap();
    assert!(app.session.current_prompt().is_some_and(|p| p.displacement), "STRETCH asks for the displacement");
    app.cmd.buffer = "3,".into();
    (app, line, xf)
}

/// The displacement the UCS reads for `3,` with the pointer at (80, 99): X 3, and Y from the
/// pointer (20 along the UCS Y axis, which is world -X), a world vector of (-20, 3).
fn locked_x_displacement() -> Vec2 {
    Vec2::new(-20.0, 3.0)
}

/// The line's ends after the stretch: the start has moved by the displacement, the end has not.
fn line_ends(app: &CadApp, line: Handle) -> (Vec2, Vec2) {
    let e = app.session.doc().unwrap().entity(line).unwrap();
    match &e.kind {
        cadcraft_doc::EntityKind::Line(l) => (Vec2::new(l.a.x, l.a.y), Vec2::new(l.b.x, l.b.y)),
        other => panic!("not a line any more: {other:?}"),
    }
}

/// A click on a locked displacement prompt moves the drawing by the vector Enter would send, read
/// in the UCS, through `press_at` (track_cursor, then pick_command_point, as a press does).
#[test]
fn a_locked_click_on_a_displacement_prompt_moves_the_drawing_by_the_ucs_vector() {
    let (mut app, line, xf) = stretch_displacement_prompt_in_a_turned_ucs();
    let ctx = egui::Context::default();
    let pointer = xf.to_screen(Vec2::new(80.0, 99.0));
    press_at(&mut app, &xf, &ctx, pointer, egui::Modifiers::NONE);
    assert!(app.session.running.is_none(), "the click completed STRETCH: {:?}", app.session.prompt_text());
    let (start, end) = line_ends(&app, line);
    assert!(start.near(locked_x_displacement(), 1e-6), "start moved by the UCS vector, not the world point: {start:?}");
    assert!(end.near(Vec2::new(10.0, 0.0), 1e-6), "the end outside the window stays: {end:?}");
}

/// The press that ends a transparent command brings back the selection window that was open: it
/// opened none itself, so releasing it as a drag must not close that window.
#[test]
fn a_press_that_ends_a_transparent_command_opens_no_window() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let xf = Xf { rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    app.canvas.xf = Some(xf);
    let ctx = egui::Context::default();
    let press = |app: &mut CadApp, x: f64, y: f64| {
        let at = xf.to_screen(Vec2::new(x, y));
        press_at(app, &xf, &ctx, at, egui::Modifiers::NONE)
    };
    app.session.script("LINE 0,0 1,1\n\n").unwrap();
    app.start("erase");
    assert!(press(&mut app, 10.0, 10.0), "a press on empty space opens a window");
    app.session.cmdline("'ZOOM").unwrap();
    app.session.cmdline("W").unwrap();
    press(&mut app, -5.0, -5.0);
    assert!(!press(&mut app, 5.0, 5.0), "this press only ended ZOOM");
    assert!(app.session.pending_window.is_some_and(|w| w.corner.near(Vec2::new(10.0, 10.0), 0.5)), "ERASE's window is still open");
}

/// A click in the drawing is no corner of a plot window on a sheet that is not on screen: the
/// prompt stays, and the corner is typed. With the sheet on screen the click gives it.
#[test]
fn a_click_gives_no_plot_window_corner_while_the_sheet_is_not_on_screen() {
    for on_sheet in [false, true] {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let xf = Xf { rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
        app.canvas.xf = Some(xf);
        let ctx = egui::Context::default();
        if on_sheet {
            app.session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        }
        app.session.script("-PAGESETUP\nLayout1\n\n\nM P N\nW\n").unwrap();
        let first = app.session.prompt_text();
        press_at(&mut app, &xf, &ctx, xf.to_screen(Vec2::new(3.0, 4.0)), egui::Modifiers::NONE);
        assert_eq!(app.session.prompt_text() != first, on_sheet, "{first:?}");
        if !on_sheet {
            app.session.cmdline("5,5").unwrap();
            assert_ne!(app.session.prompt_text(), first, "the typed corner is taken");
        }
    }
}

/// Enter on the same typed `3,` with the same pointer moves the drawing by the same vector as the
/// click above, so the two entries agree on the drawing (not only in the helper's text).
#[test]
fn enter_on_a_locked_displacement_prompt_moves_the_drawing_by_the_same_vector() {
    let (mut app, line, xf) = stretch_displacement_prompt_in_a_turned_ucs();
    let ctx = egui::Context::default();
    let world = Vec2::new(80.0, 99.0);
    let frame = crate::cmdline::entry_frame(&app);
    track_cursor(&mut app, Some(world), &xf, &ctx, frame, false);
    crate::cmdline::submit(&mut app);
    assert!(app.session.running.is_none(), "Enter completed STRETCH: {:?}", app.session.prompt_text());
    let (start, end) = line_ends(&app, line);
    assert!(start.near(locked_x_displacement(), 1e-6), "start moved by the UCS vector: {start:?}");
    assert!(end.near(Vec2::new(10.0, 0.0), 1e-6), "the end outside the window stays: {end:?}");
}

/// #1072: after an edit, and after its undo and redo, only the changed objects are built. They are
/// put in the display list the canvas has, which stays where it is in memory, and the next frame
/// shows them.
#[test]
fn an_edit_is_drawn_without_building_the_whole_drawing_again() {
    use cadcraft_render::raster::{RasterOptions, View, render};
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    for i in 0..40 {
        app.run("line", serde_json::json!({ "points": [[0, i], [30, i]] })).unwrap();
    }
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    let line = app.session.doc().unwrap().model.handles()[20].hex();
    let listed = |app: &CadApp| app.canvas.list.as_ref().unwrap().verts.as_ptr();
    // Whether anything is drawn within a quarter unit of (15, y), as the list draws it.
    let drawn = |app: &CadApp, y: f64| {
        let list = app.canvas.list.as_ref().unwrap();
        let view = View { center: Vec2::new(15.0, y), scale: 40.0, width: 20, height: 20 };
        let picture = render(list, &view, &RasterOptions::default()).unwrap();
        picture.pixels().iter().any(|p| *p != picture.pixels()[0])
    };
    let whole = |app: &CadApp| {
        let (list, st) = (app.canvas.list.as_ref().unwrap(), app.session.state().unwrap());
        let full = cadcraft_render::build(&st.doc, &st.space, &app.canvas.built_of.as_ref().unwrap().opts);
        assert_eq!((&list.prims, &list.verts), (&full.prims, &full.verts));
    };
    let at = listed(&app);
    assert!(drawn(&app, 20.0) && !drawn(&app, 20.5));
    for step in ["move", "undo", "redo"] {
        match step {
            "move" => drop(app.run("move", serde_json::json!({ "handles": [line], "delta": [0, 0.5] })).unwrap()),
            "undo" => assert!(app.session.undo().is_ok()),
            _ => assert!(app.session.redo().is_ok()),
        }
        painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        let moved = step != "undo";
        assert_eq!((drawn(&app, 20.0), drawn(&app, 20.5)), (!moved, moved), "{step}");
        assert_eq!(listed(&app), at, "{step} built the whole drawing");
        whole(&app);
    }
    // A layer's colour reaches every object on it.
    app.run("layer.set", serde_json::json!({ "name": "0", "color": 3 })).unwrap();
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    whole(&app);
    // Another current layer changes nothing on the canvas, so the vertex data stays too.
    let built = app.canvas.list_gen;
    app.run("layer.new", serde_json::json!({ "name": "Walls" })).unwrap();
    app.run("layer.current", serde_json::json!({ "name": "Walls" })).unwrap();
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    assert_eq!(app.canvas.list_gen, built);
    whole(&app);
}

/// A layout's list is built whole, so a font setting that stays as it is must not make the
/// drawing revision (part of the list's key) move: OPTIONS and SETVAR (JSON or typed) with the
/// value FONTALT and FONTFALLBACK have, and a reset when they are empty and every option is at
/// its default, draw nothing again.
#[test]
fn a_font_setting_that_stays_the_same_leaves_a_layouts_list_alone() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.run("line", serde_json::json!({ "points": [[0, 0], [30, 0]] })).unwrap();
    app.session.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    let (alt, fallback) = (cadcraft_fonts::ttf::font_alt(), cadcraft_fonts::ttf::fallback_fonts());
    let (built, revision) = (app.canvas.list_gen, app.session.state().unwrap().revision);
    app.run("options", serde_json::json!({ "FONTALT": alt, "FONTFALLBACK": fallback })).unwrap();
    app.run("options", serde_json::json!({ "FONTALT": alt })).unwrap();
    app.run("options", serde_json::json!({})).unwrap();
    app.run("setvar", serde_json::json!({ "name": "FONTALT", "value": alt })).unwrap();
    app.run("setvar", serde_json::json!({ "name": "fontfallback", "value": fallback })).unwrap();
    app.run("options", serde_json::json!({ "reset": true })).unwrap();
    // Typed, through SETVAR and through the bare name; "." is how an empty value is typed.
    for lines in [&["SETVAR", "FONTALT", "."][..], &["FONTFALLBACK", "."]] {
        for line in lines {
            app.session.cmdline(line).unwrap();
        }
        assert_eq!(app.session.active_command_id(), None, "{lines:?} ran to its end");
    }
    assert_eq!(app.session.state().unwrap().revision, revision, "no new revision");
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    assert_eq!(app.canvas.list_gen, built, "the layout's list is not built again");
}

/// REGEN and REGENALL build everything again, also when no object changed: a list cut at the block
/// limit then takes in what has room since an erase.
#[test]
fn regen_draws_what_an_erase_made_room_for() {
    use cadcraft_doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Line, Space};
    let mut d = Drawing::new_imperial();
    let line = |i: usize| EntityKind::Line(Line { a: Vec2::new(0.0, i as f64).to3(0.0), b: Vec2::new(9.0, i as f64).to3(0.0) });
    let copy = |block: &str, x: f64| EntityKind::Insert(Insert { block: block.into(), insert: Vec2::new(x, 0.0).to3(0.0), ..Insert::default() });
    // 1,100 lines, 1,100 times over: two of them are past the limit of 2,000,000.
    let mut handle = 0xF000_0000;
    for (name, of) in [("ROW", None), ("SHEET", Some("ROW"))] {
        let mut b = Block::new(name);
        for i in 0..1100 {
            handle += 1;
            let kind = of.map_or_else(|| line(i), |of| copy(of, 10.0 * i as f64));
            b.entities.push(Entity { handle: Handle(handle), common: Common::default(), kind });
        }
        d.blocks.insert(name.into(), std::sync::Arc::new(b));
    }
    for i in 0..2 {
        d.add(&Space::Model, Common::default(), copy("SHEET", 20_000.0 * f64::from(i))).unwrap();
    }
    let first = d.model.handles()[0].hex();
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.session.open_drawing(d, "cut", None);
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    painted_text(&mut app, &ctx, pos2(700.0, 450.0));
    let listed = |app: &CadApp| app.canvas.list.as_ref().map(|l| (l.truncated, l.prims.len())).unwrap();
    let (cut, all) = listed(&app);
    assert!(cut);
    let whole = 1100 * 1100;
    assert!(all > whole && all < 2 * whole, "{all}");
    for regen in ["regen", "regenall"] {
        app.run("erase", serde_json::json!({ "handles": [first] })).unwrap();
        painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        assert_eq!(listed(&app), (true, all - whole), "the erase only takes out what it erased");
        app.run(regen, serde_json::json!({})).unwrap();
        painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        assert_eq!(listed(&app), (false, whole), "{regen}");
        assert!(app.session.undo().is_ok());
        app.run(regen, serde_json::json!({})).unwrap();
        painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        assert_eq!(listed(&app), (true, all));
    }
}

/// Both clicks of a Shift+double-click in one egui pass: egui reports a double-click per frame,
/// and a slow frame can hold both releases. (The framework's input hook keeps one pointer press
/// per pass, so this drives the canvas pass directly.) The first release places LINE's first
/// point; the last release, the double-click, places none and Zoom Previous runs.
#[test]
fn both_clicks_of_a_shift_double_click_in_one_pass_place_the_first_point_and_zoom_previous() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let xf = Xf { rect, center: Vec2::ZERO, scale: 20.0, twist: 0.0 };
    app.canvas.rect = Some(rect);
    app.canvas.xf = Some(xf);
    app.session.execute("view.set", &serde_json::json!({"center": [0.0, 0.0], "height": 30.0})).unwrap();
    let height = |app: &CadApp| app.session.state().map(|s| s.view().height).unwrap_or(f64::NAN);
    let start = height(&app);
    app.run("zoom", serde_json::json!({"mode": "in"})).unwrap();
    let zoomed = height(&app);
    assert!(zoomed < start, "zoom in must shrink the view height (start={start}, in={zoomed})");
    app.start("line");
    let first_prompt = app.session.prompt_text();

    let ctx = egui::Context::default(); // a bare context: no framework input hook to split the clicks
    let center = rect.center();
    let next = center + vec2(3.0, 0.0);
    let s = egui::Modifiers::SHIFT;
    let raw = egui::RawInput {
        screen_rect: Some(rect),
        time: Some(1.0),
        events: vec![
            egui::Event::ModifiersChanged(s),
            egui::Event::PointerMoved(center),
            egui::Event::PointerButton { pos: center, button: egui::PointerButton::Primary, pressed: true, modifiers: s },
            egui::Event::PointerButton { pos: center, button: egui::PointerButton::Primary, pressed: false, modifiers: s },
            egui::Event::PointerButton { pos: next, button: egui::PointerButton::Primary, pressed: true, modifiers: s },
            egui::Event::PointerButton { pos: next, button: egui::PointerButton::Primary, pressed: false, modifiers: s },
        ],
        ..Default::default()
    };
    // A first frame gives the drawing its widget, as the app has before any click: hover and the
    // hit test read the previous pass.
    let id = crate::framework::drawing_id();
    let mut warm = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), time: Some(0.9), ..Default::default() }, |ui| {
        let _ = ui.interact(rect, id, Sense::click_and_drag());
    });
    warm.textures_delta.clear();
    let mut dbl = false;
    let mut click_used = false;
    let mut out = ctx.run_ui(raw, |ui| {
        dbl = ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let pointer = PointerInput {
            hover_pos: ui.input(|i| i.pointer.hover_pos()),
            mods: ui.input(|i| i.modifiers),
            middle_down: false,
            pressed_primary: ui.input(|i| i.pointer.primary_clicked()),
            pressed_secondary: false,
            dbl_middle: false,
            dbl_primary: dbl,
        };
        let nav = Navigation { rect, tiles: &[], response: &response, xf, pointer };
        let _ = navigate_canvas(&mut app, ui, &nav);
        click_used = handle_presses(
            &mut app,
            ui,
            &PressContext { rect, xf, inside: true, middle_down: false, mods: s, grip_clicks: true, layout_mode: false },
        );
    });
    out.textures_delta.clear();

    assert!(dbl, "egui reports the double-click of the frame");
    assert!(click_used, "the canvas took the first release as a click");
    assert!(app.session.running.is_some(), "the zoom gesture must not cancel the running LINE");
    assert_ne!(app.session.prompt_text(), first_prompt, "the first release placed LINE's first point");
    assert!(
        !app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, cadcraft_doc::EntityKind::Line(_))),
        "the last release (the double-click) placed no point"
    );
    let back = height(&app);
    assert!((back - start).abs() < 1e-6, "a Shift+double-click must restore the previous view (start={start}, back={back})");
}

/// With no command running, a Shift+double-click on a grip is Zoom Previous and nothing else:
/// the first click makes the grip hot, and the second must not click a grip in the view it just
/// brought back and toggle it cold again.
#[test]
fn a_shift_double_click_on_a_grip_toggles_it_only_once() {
    fn step(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>, time: f64) {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let mut raw = egui::RawInput { screen_rect: Some(rect), time: Some(time), events, ..Default::default() };
        app.raw_input_hook(ctx, &mut raw);
        app.before_input(ctx);
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    app.canvas.zoom_pending = false;
    app.session.execute("line", &serde_json::json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
    // The UCS icon would sit at its origin, under the pointer at the view centre, and its click
    // menu would take the second click before the drawing sees it.
    app.session.execute("ucsicon", &serde_json::json!({ "on": false })).unwrap();
    app.session.execute("view.set", &serde_json::json!({ "center": [0.0, 0.0], "height": 30.0 })).unwrap();
    let line = app.session.doc().unwrap().model.handles()[0];
    app.session.set_selection(vec![line]);
    for i in 0..4 {
        step(&mut app, &ctx, Vec::new(), 0.05 * f64::from(i));
    }
    let height = |app: &CadApp| app.session.state().map(|s| s.view().height).unwrap_or(f64::NAN);
    let start = height(&app);
    app.run("zoom", serde_json::json!({ "mode": "in" })).unwrap();
    assert!(height(&app) < start, "zoom in must shrink the view height (start={start}, in={})", height(&app));

    // The line's start grip is at the view centre in both views, and so is the pointer.
    let at = app.canvas.rect.expect("the drawing area is laid out").center();
    let s = egui::Modifiers::SHIFT;
    let click = |app: &mut CadApp, t: f64| {
        step(
            app,
            &ctx,
            vec![
                egui::Event::ModifiersChanged(s),
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: s },
            ],
            t,
        );
        step(
            app,
            &ctx,
            vec![
                egui::Event::ModifiersChanged(s),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: s },
            ],
            t + 0.05,
        );
    };
    click(&mut app, 1.0);
    assert_eq!(app.canvas.hot_grips, vec![(line, 0)], "the first click makes the grip hot");
    click(&mut app, 1.1);
    let back = height(&app);
    assert!((back - start).abs() < 1e-6, "the second click is Zoom Previous (start={start}, back={back})");
    assert_eq!(app.canvas.hot_grips, vec![(line, 0)], "the second click must not toggle the grip in the restored view");
}
