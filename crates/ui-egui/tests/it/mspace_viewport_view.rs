//! Panning and zooming inside the active MSPACE viewport (#688). Its contents are drawn apart
//! from the layout's list, built for an area around the viewport and moved to the current view,
//! so realtime navigation redraws them without rebuilding anything. They used to stay frozen:
//! realtime navigation changes the viewport's view without a new revision, and the layout's list
//! kept showing the old view until some command rebuilt it.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Circle, Common, Drawing, EntityKind, Handle, Line, Space, Viewport};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::render::VIEWPORT_CONTENT;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::gpu_origin_stability::{SETTLE_ATTEMPTS, font_stamp};

/// Model space: a line from (0,0) to (20,0). Layout1: an 8×6 viewport centred at (5,4) on paper,
/// looking at model (10,0) 40 units high (0.15 paper units per model unit), so the line spans
/// paper x 3.5..6.5 at y 4. `clipped`: the viewport is clipped by a circle of radius 2.9.
fn harness(clipped: bool) -> Harness<'static, CadApp> {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip =
        clipped.then(|| d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap());
    let active = d
        .add(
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
                clip,
                on: true,
                ucs: None,
                ucs_per_viewport: false,
                from_below: false,
                extra: Vec::new(),
                twist: 0.0,
            }),
        )
        .unwrap();
    harness_with(d, active)
}

/// Drive the app in Layout1 with `d` and `active` as the MSPACE viewport, settling startup and
/// the first shared-drawing copy.
fn harness_with(d: Drawing, active: Handle) -> Harness<'static, CadApp> {
    let mut session = Session::empty();
    session.open_drawing(d, "MSPACE view regression", None);
    session.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    session.execute("view.set", &json!({"center":[5,4],"height":10})).unwrap();
    session.execute("mspace", &json!({"handle": active.hex()})).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    // The first view change after opening copies the drawing, still shared with its saved
    // state; the copy is a new document to the canvas and builds once. Get it out of the way.
    {
        let st = h.state_mut().session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(v);
    }
    h.run_steps(2);
    h
}

/// Where the viewport's contents are on paper, and how many times they were built.
fn content(h: &Harness<'_, CadApp>) -> (Bounds2, u64) {
    h.state().canvas.viewport_content().expect("the active viewport's contents")
}

/// The model geometry the layout's own list draws through viewports, on paper.
fn in_layout_list(h: &Harness<'_, CadApp>) -> Bounds2 {
    let list = h.state().canvas.list.as_ref().expect("a display list");
    list.prims
        .iter()
        .filter(|p| p.handle == VIEWPORT_CONTENT)
        .fold(Bounds2::EMPTY, |b, p| b.union(&Bounds2::from_points(list.points(p).iter().copied())))
}

fn revision(h: &Harness<'_, CadApp>) -> u64 {
    h.state().session.state().unwrap().revision
}

/// A middle-drag or trackpad pan step: the quiet view change of realtime navigation.
fn pan(h: &mut Harness<'_, CadApp>, dx: f64) {
    let st = h.state_mut().session.state_mut().unwrap();
    let v = st.view();
    st.set_view_quiet(cadcraft_engine::View { center: v.center - Vec2::new(dx, 0.0), height: v.height, twist: v.twist });
}

/// A wheel step zooming in by `f` about the viewport's view centre.
fn zoom(h: &mut Harness<'_, CadApp>, f: f64) {
    let about = h.state().session.state().unwrap().active_viewport().unwrap().1.view_center;
    h.state_mut().session.zoom_about(f, about).unwrap();
}

/// The line, on paper at y 4, spans x `min_x..max_x`.
fn spans(b: Bounds2, min_x: f64, max_x: f64) -> bool {
    (b.min.x - min_x).abs() < 1e-9 && (b.max.x - max_x).abs() < 1e-9 && (b.min.y - 4.0).abs() < 1e-9
}

/// Drive frames until `ready` sees the finished background build, with a safety deadline.
fn wait_for(h: &mut Harness<'static, CadApp>, mut ready: impl FnMut(&CadApp) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ready(h.state()) {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for the background build");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A primary click at `at`, processed in one frame.
fn click_at(h: &mut Harness<'_, CadApp>, at: egui::Pos2) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Run a check that counts rebuilds. Another test of this binary that registers a font meanwhile
/// also rebuilds the contents (see `font_stamp`), so a failure counts only when the fonts stayed
/// the same; otherwise the check runs again from the start.
fn with_steady_fonts(check: fn()) {
    for _ in 0..SETTLE_ATTEMPTS {
        let stamp = font_stamp();
        match std::panic::catch_unwind(check) {
            Ok(()) => return,
            Err(failure) if font_stamp() == stamp => std::panic::resume_unwind(failure),
            Err(_) => {}
        }
    }
    panic!("the font set kept changing during every attempt");
}

#[test]
fn panning_inside_the_active_viewport_moves_its_contents_without_rebuilding() {
    with_steady_fonts(panning_moves_the_contents);
}

fn panning_moves_the_contents() {
    let mut h = harness(false);
    let (before, builds) = content(&h);
    assert!(spans(before, 3.5, 6.5), "{before:?}");
    // The layout's own list leaves the active viewport's contents out.
    assert!(in_layout_list(&h).is_empty());
    let rev = revision(&h);
    // Panning the model view 4 units left moves the contents 4 × 0.15 = 0.6 paper units right.
    for _ in 0..2 {
        pan(&mut h, 2.0);
        h.run_steps(2);
    }
    assert_eq!(revision(&h), rev, "a realtime pan makes no new revision");
    let (after, after_builds) = content(&h);
    assert!(spans(after, 4.1, 7.1), "{after:?}");
    assert_eq!(after_builds, builds, "panning within the built area only moves the geometry");
    // Panning past the area built around the viewport (half its larger side, 4 paper units =
    // 26.7 model units) builds it again around the new view.
    pan(&mut h, 30.0);
    h.run_steps(1);
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n)| n > builds));
    let (far, far_builds) = content(&h);
    assert!(far_builds > builds);
    assert!(spans(far, 8.6, 11.6), "{far:?}");
}

#[test]
fn panning_after_a_selection_window_reuses_the_viewport_contents() {
    with_steady_fonts(|| {
        let mut h = harness(false);
        let s = &mut h.state_mut().session;
        s.idle_click(Vec2::new(22.0, 2.0), false).unwrap();
        s.idle_click(Vec2::new(18.0, -2.0), false).unwrap();
        assert_eq!(s.selection().len(), 1);
        assert!(s.selection_windows().is_some_and(|w| !w.is_empty()));

        pan(&mut h, 1.0);
        h.run_steps(2);
        let (_, builds) = content(&h);
        for _ in 0..3 {
            pan(&mut h, 1.0);
            h.run_steps(2);
            assert_eq!(content(&h).1, builds, "a selection window should not force a rebuild");
        }
        assert!(h.state().session.selection_windows().is_some_and(|w| !w.is_empty()));
    });
}

#[test]
fn zooming_inside_the_active_viewport_rebuilds_per_2x_and_once_it_settles() {
    with_steady_fonts(zooming_rebuilds_the_contents);
}

fn zooming_rebuilds_the_contents() {
    let mut h = harness(false);
    let (_, builds) = content(&h);
    let rev = revision(&h);
    // One wheel step of √2 scales the built geometry: the line spans 5 ± 1.5√2 on paper.
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(2);
    let half = 1.5 * std::f64::consts::SQRT_2;
    let (b, n) = content(&h);
    assert!(spans(b, 5.0 - half, 5.0 + half), "{b:?}");
    assert_eq!(n, builds, "zooming within 2x of the built view only scales it");
    // At rest it is built again at the exact view (dash lengths and curve detail follow the
    // viewport's scale); the geometry stays where it is.
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.run_steps(1);
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n)| n == builds + 1));
    let (b, n) = content(&h);
    assert_eq!(n, builds + 1);
    assert!(spans(b, 5.0 - half, 5.0 + half), "{b:?}");
    // Two quick steps of √2 (2x from the built view) build again straight away: the line
    // doubles to 5 ± 3√2 (the viewport spans 1..9).
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n2)| n2 == n + 1));
    let (b, n2) = content(&h);
    assert_eq!(n2, n + 1);
    assert!(spans(b, 5.0 - 2.0 * half, 5.0 + 2.0 * half), "{b:?}");
    assert_eq!(revision(&h), rev);
}

#[test]
fn a_settled_zoom_rebuilds_the_viewport_contents_in_the_background() {
    with_steady_fonts(a_settled_zoom_rebuilds_in_the_background);
}

fn a_settled_zoom_rebuilds_in_the_background() {
    let mut h = harness(false);
    let (_, builds) = content(&h);
    // One wheel step stays inside the 2x band; once the view has been still for the settle time,
    // the exact view is built again.
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.run_steps(1);
    assert_eq!(content(&h).1, builds, "the old viewport list stays drawn until the background build lands");
    assert!(h.state().canvas.building(), "the viewport rebuild runs in the background");
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n)| n > builds));
    assert!(!h.state().canvas.building(), "the background build finished");
}

#[test]
fn rapid_view_changes_install_a_finished_build_for_its_own_view() {
    with_steady_fonts(rapid_view_changes_install_a_finished_build);
}

fn rapid_view_changes_install_a_finished_build() {
    let mut h = harness(false);
    let (_, builds) = content(&h);
    // Cross the 2x band to start a background rebuild, then change the view again while it
    // runs. The finished build is installed for the view it was built for; its area still
    // covers the newer view, which the drawing maps to.
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the first view change started a background build");
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n)| n == builds + 1));
    let (b, n) = content(&h);
    assert_eq!(n, builds + 1, "the finished build was installed while the view changed");
    let half = 1.5 * std::f64::consts::SQRT_2;
    assert!(spans(b, 5.0 - 2.0 * half, 5.0 + 2.0 * half), "{b:?}");
}

#[test]
fn panning_every_frame_past_the_margin_installs_a_build_while_the_motion_continues() {
    with_steady_fonts(panning_past_the_margin_installs_a_build);
}

fn panning_past_the_margin_installs_a_build() {
    let mut h = harness(false);
    let (_, builds) = content(&h);
    // One model unit (0.15 paper units) per frame stays inside the half-viewport margin; after
    // 27 frames the panned view leaves the area built around the starting view. The background
    // rebuild for the crossed margin must land while the pan keeps moving, not only at rest.
    let mut frames = 0;
    while content(&h).1 == builds && frames < 120 {
        pan(&mut h, 1.0);
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(2));
        frames += 1;
    }
    let (b, n) = content(&h);
    assert!(frames >= 27, "the pan crossed the built area only after {frames} frames");
    assert!(n > builds, "a background build installed while the pan kept moving (frames {frames})");
    let shift = 0.15 * frames as f64;
    assert!(spans(b, 3.5 + shift, 6.5 + shift), "the installed build follows the current view: {b:?}");
}

#[test]
fn without_a_stencil_buffer_a_clipped_viewport_updates_the_layout_while_panning_every_frame() {
    with_steady_fonts(a_clipped_viewport_updates_while_panning_every_frame);
}

fn a_clipped_viewport_updates_while_panning_every_frame() {
    let mut h = harness(true);
    assert!(h.state().canvas.viewport_content().is_none());
    let mut last = in_layout_list(&h);
    assert!(spans(last, 3.5, 6.5), "{last:?}");
    let mut advanced = false;
    for _ in 0..120 {
        pan(&mut h, 1.0);
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = in_layout_list(&h);
        if b.max.x > last.max.x + 1e-9 {
            // The first build was started after the first pan; installing it leaves the layout
            // one frame behind the still-moving view.
            assert!(spans(b, 3.5 + 0.15, 6.5 + 0.15), "the layout follows the moving view: {b:?}");
            advanced = true;
            break;
        }
        last = b;
    }
    assert!(advanced, "the clipped viewport's layout list updated while the pan kept moving");
}

#[test]
fn view_only_document_copies_keep_viewport_rebuilds_in_the_background() {
    with_steady_fonts(view_only_copies_keep_rebuilds_in_the_background);
}

fn view_only_copies_keep_rebuilds_in_the_background() {
    let mut h = harness(false);
    let rev = revision(&h);
    let doc_copy = h.state().session.state().unwrap().doc.clone();
    let ptr = std::sync::Arc::as_ptr(&doc_copy) as usize;
    let (_, builds) = content(&h);
    // The first zoom step copies the shared drawing while changing only the viewport's view.
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    let st = h.state().session.state().unwrap();
    assert_eq!(st.revision, rev);
    assert_ne!(std::sync::Arc::as_ptr(&st.doc) as usize, ptr, "the shared drawing was copied");
    assert_eq!(content(&h).1, builds, "an in-band view change keeps the installed geometry");
    // Crossing the 2x band must still use the background worker after the copy.
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    assert_eq!(content(&h).1, builds, "the copied document's view change starts a background build");
    assert!(h.state().canvas.building(), "the background build runs for the copied document");
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some_and(|(_, n)| n == builds + 1));
    assert_eq!(content(&h).1, builds + 1);
}

#[test]
fn a_drawing_edit_replaces_a_pending_viewport_rebuild_with_a_synchronous_one() {
    with_steady_fonts(a_drawing_edit_replaces_a_pending_viewport_rebuild);
}

fn a_drawing_edit_replaces_a_pending_viewport_rebuild() {
    let mut h = harness(false);
    let (_, builds) = content(&h);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the viewport rebuild is running in the background");
    h.state_mut().session.execute("line", &json!({"points": [[0, 5], [20, 5]]})).unwrap();
    h.run_steps(1);
    assert!(!h.state().canvas.building(), "the edit cancels the pending background viewport build");
    let (b, n) = content(&h);
    assert_eq!(n, builds + 1, "the edited drawing is built synchronously");
    assert!(b.max.y > 4.1, "the new line is in the rebuilt viewport content: {b:?}");
}

#[test]
fn without_a_stencil_buffer_a_view_only_document_copy_still_rebuilds_in_the_background() {
    with_steady_fonts(a_view_only_document_copy_still_rebuilds_in_the_background);
}

fn a_view_only_document_copy_still_rebuilds_in_the_background() {
    let mut h = harness(true);
    assert!(h.state().canvas.viewport_content().is_none());
    let rev = revision(&h);
    let doc_copy = h.state().session.state().unwrap().doc.clone();
    let ptr = std::sync::Arc::as_ptr(&doc_copy) as usize;
    pan(&mut h, 2.0);
    h.run_steps(1);
    let st = h.state().session.state().unwrap();
    assert_eq!(st.revision, rev);
    assert_ne!(std::sync::Arc::as_ptr(&st.doc) as usize, ptr, "the shared drawing was copied");
    assert!(h.state().canvas.building(), "the layout list rebuild still runs in the background");
    wait_for(&mut h, |app| {
        let list = app.canvas.list.as_ref().expect("a display list");
        let b = list
            .prims
            .iter()
            .filter(|p| p.handle == VIEWPORT_CONTENT)
            .fold(Bounds2::EMPTY, |b, p| b.union(&Bounds2::from_points(list.points(p).iter().copied())));
        spans(b, 3.8, 6.8)
    });
    assert_eq!(revision(&h), rev);
}

#[test]
fn a_drawing_edit_replaces_a_pending_clipped_viewport_layout_rebuild() {
    with_steady_fonts(a_drawing_edit_replaces_a_pending_clipped_layout_rebuild);
}

fn a_drawing_edit_replaces_a_pending_clipped_layout_rebuild() {
    let mut h = harness(true);
    assert!(h.state().canvas.viewport_content().is_none());
    pan(&mut h, 2.0);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the clipped viewport layout rebuild is running in the background");
    h.state_mut().session.execute("line", &json!({"points": [[0, 5], [20, 5]]})).unwrap();
    h.run_steps(1);
    assert!(!h.state().canvas.building(), "the edit cancels the pending layout build");
    let b = in_layout_list(&h);
    assert!(b.max.y > 4.1, "the edited drawing is in the rebuilt layout list: {b:?}");
}

#[test]
fn leaving_the_viewport_cancels_a_background_rebuild() {
    with_steady_fonts(leaving_the_viewport_cancels_the_rebuild);
}

fn leaving_the_viewport_cancels_the_rebuild() {
    let mut h = harness(false);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the viewport rebuild is running in the background");
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(2);
    assert!(h.state().canvas.viewport_content().is_none());
    assert!(!h.state().canvas.building(), "leaving the viewport cancels the background build");
    // A late result from the cancelled build must not bring the viewport content back.
    std::thread::sleep(std::time::Duration::from_millis(30));
    h.run_steps(2);
    assert!(h.state().canvas.viewport_content().is_none());
}

#[test]
fn undoing_an_interactive_move_restores_the_rendered_drawing() {
    let mut h = harness(false);
    h.state_mut().session.script("MOCORO ALL  0,0 M 5,0\n").unwrap();
    h.run_steps(1);
    let (moved, _) = content(&h);
    assert!(spans(moved, 4.25, 7.25), "the moved line is drawn: {moved:?}");
    h.state_mut().session.script("U\n").unwrap();
    h.run_steps(1);
    let (back, _) = content(&h);
    assert!(spans(back, 3.5, 6.5), "undo restores the rendered drawing: {back:?}");
}

#[test]
fn dview_preview_cancels_a_pending_viewport_rebuild() {
    with_steady_fonts(dview_preview_cancels_a_pending_rebuild);
}

fn dview_preview_cancels_a_pending_rebuild() {
    let mut h = harness(false);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    zoom(&mut h, std::f64::consts::SQRT_2);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the viewport rebuild is running in the background");
    h.state_mut().session.cmdline("dview").unwrap();
    h.state_mut().session.cmdline("").unwrap();
    assert!(h.state().session.display_only().is_some(), "DVIEW is previewing the sample set");
    h.run_steps(1);
    assert!(!h.state().canvas.building(), "the preview cancels the viewport rebuild it does not draw");
}

#[test]
fn leaving_the_viewport_puts_its_contents_back_in_the_layout() {
    let mut h = harness(false);
    pan(&mut h, 4.0);
    h.run_steps(2);
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(2);
    assert!(h.state().canvas.viewport_content().is_none());
    let b = in_layout_list(&h);
    assert!(spans(b, 4.1, 7.1), "{b:?}");
}

#[test]
fn without_a_stencil_buffer_a_clipped_viewport_follows_realtime_navigation_in_the_layout_list() {
    let mut h = harness(true);
    // No stencil buffer to clip its outline with (the CPU canvas, the web): the layout's list
    // keeps drawing its contents. On the GPU see `gpu_viewport_stencil.rs`.
    assert!(h.state().canvas.viewport_content().is_none());
    assert!(spans(in_layout_list(&h), 3.5, 6.5));
    // Realtime navigation makes no new revision; the list follows the viewport's view anyway.
    for _ in 0..2 {
        pan(&mut h, 2.0);
        h.run_steps(1);
    }
    wait_for(&mut h, |app| {
        let list = app.canvas.list.as_ref().expect("a display list");
        let b = list
            .prims
            .iter()
            .filter(|p| p.handle == VIEWPORT_CONTENT)
            .fold(Bounds2::EMPTY, |b, p| b.union(&Bounds2::from_points(list.points(p).iter().copied())));
        !app.canvas.building() && spans(b, 4.1, 7.1)
    });
    let b = in_layout_list(&h);
    assert!(spans(b, 4.1, 7.1), "{b:?}");
}

#[test]
fn without_a_stencil_buffer_twist_change_rebuilds_the_clipped_viewport_list() {
    with_steady_fonts(twist_change_rebuilds_the_clipped_viewport_list);
}

fn twist_change_rebuilds_the_clipped_viewport_list() {
    let mut h = harness(true);
    assert!(h.state().canvas.viewport_content().is_none());
    let rev = revision(&h);
    {
        let st = h.state_mut().session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { twist: std::f64::consts::FRAC_PI_2, ..v });
    }
    h.run_steps(1);
    assert_eq!(revision(&h), rev, "a realtime view twist makes no new revision");
    assert!(h.state().canvas.building(), "the twisted clipped viewport rebuilds in the background");
    wait_for(&mut h, |app| {
        let list = app.canvas.list.as_ref().expect("a display list");
        let b = list
            .prims
            .iter()
            .filter(|p| p.handle == VIEWPORT_CONTENT)
            .fold(Bounds2::EMPTY, |b, p| b.union(&Bounds2::from_points(list.points(p).iter().copied())));
        (b.min.x - 5.0).abs() < 1e-9 && (b.max.x - 5.0).abs() < 1e-9 && (b.min.y - 2.5).abs() < 1e-9 && (b.max.y - 5.5).abs() < 1e-9
    });
    assert_eq!(revision(&h), rev);
}

#[test]
fn panning_and_returning_to_paper_space_without_a_paint_keeps_the_paper_list_fresh() {
    let mut h = harness(true);
    // Render the paper-space layout at the original viewport view.
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(1);
    wait_for(&mut h, |app| !app.canvas.building());
    assert!(spans(in_layout_list(&h), 3.5, 6.5));
    // Enter the clipped viewport, pan quietly and return to paper space without a paint in
    // between: the drawing's stored viewport view changed, so the paper list must follow it.
    h.state_mut().session.execute("mspace", &json!({})).unwrap();
    pan(&mut h, 4.0);
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(1);
    wait_for(&mut h, |app| !app.canvas.building());
    h.run_steps(1);
    let b = in_layout_list(&h);
    assert!(spans(b, 4.1, 7.1), "paper space shows the panned viewport view: {b:?}");
}

#[test]
fn leaving_a_clipped_viewport_after_quiet_navigation_keeps_the_paper_list_fresh() {
    with_steady_fonts(leaving_after_quiet_navigation_keeps_the_paper_list_fresh);
}

fn leaving_after_quiet_navigation_keeps_the_paper_list_fresh() {
    let mut h = harness(true);
    // Render the paper-space layout at the original viewport view.
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(1);
    wait_for(&mut h, |app| !app.canvas.building());
    assert!(spans(in_layout_list(&h), 3.5, 6.5));
    // Enter the clipped viewport, pan quietly, then return to paper space before the replacement
    // background list lands.
    h.state_mut().session.execute("mspace", &json!({})).unwrap();
    h.run_steps(1);
    pan(&mut h, 4.0);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the clipped viewport pan rebuilds in the background");
    h.state_mut().session.execute("pspace", &json!({})).unwrap();
    h.run_steps(1);
    wait_for(&mut h, |app| !app.canvas.building());
    h.run_steps(1);
    let b = in_layout_list(&h);
    assert!(spans(b, 4.1, 7.1), "paper space shows the panned viewport view: {b:?}");
}

#[test]
fn without_a_stencil_buffer_a_clipped_viewport_view_change_rebuilds_in_the_background() {
    with_steady_fonts(a_clipped_viewport_view_change_rebuilds_in_the_background);
}

fn a_clipped_viewport_view_change_rebuilds_in_the_background() {
    let mut h = harness(true);
    assert!(h.state().canvas.viewport_content().is_none());
    let rev = revision(&h);
    pan(&mut h, 2.0);
    h.run_steps(1);
    assert!(h.state().canvas.building(), "the clipped viewport's layout rebuild runs in the background");
    wait_for(&mut h, |app| {
        let list = app.canvas.list.as_ref().expect("a display list");
        let b = list
            .prims
            .iter()
            .filter(|p| p.handle == VIEWPORT_CONTENT)
            .fold(Bounds2::EMPTY, |b, p| b.union(&Bounds2::from_points(list.points(p).iter().copied())));
        spans(b, 3.8, 6.8)
    });
    assert_eq!(revision(&h), rev, "realtime navigation makes no new revision");
    assert!(!h.state().canvas.building(), "the background build finished");
}

/// A click while a clipped viewport without a stencil buffer shows the old layout list in its
/// built projection picks the object drawn under the pointer, not the one the newer stored
/// viewport view would put there.
#[test]
fn a_click_on_a_stale_clipped_viewport_follows_the_projection_shown() {
    let mut d = Drawing::new_imperial();
    let a = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, -5.0, 0.0), b: Vec3::new(0.0, 5.0, 0.0) })).unwrap();
    let b = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(10.0, -5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let clip = d.add(&paper, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(5.0, 4.0, 0.0), radius: 2.9 })).unwrap();
    let active = d
        .add(
            &paper,
            Common::default(),
            EntityKind::Viewport(Viewport {
                center: Vec3::new(5.0, 4.0, 0.0),
                width: 8.0,
                height: 6.0,
                view_center: Vec2::new(0.0, 0.0),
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
    let mut h = harness_with(d, active);
    wait_for(&mut h, |app| !app.canvas.building());
    let at = h.state().canvas.xf.unwrap().to_screen(Vec2::ZERO);
    // Pan quietly so model B sits where the installed layout list still draws A.
    {
        let st = h.state_mut().session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: Vec2::new(10.0, 0.0), height: v.height, twist: v.twist });
    }
    click_at(&mut h, at);
    assert_eq!(h.state().session.selection(), vec![a], "the click picked the object drawn under the pointer");
    assert_ne!(a, b);
}

/// In a separately drawn viewport the installed list has no geometry yet where a pan exposes
/// new model space; a click there must not pick live drawing objects that are not drawn.
#[test]
fn a_click_in_an_unrendered_part_of_the_viewport_picks_nothing() {
    let (mut h, at) = unrendered_far_line();
    click_at(&mut h, at);
    assert!(h.state().session.selection().is_empty(), "an unrendered area picked live geometry: {:?}", h.state().session.selection());
}

/// An uncovered press is delivered to a waiting Lisp pick as a miss, not as the idle implied
/// selection window.
#[test]
fn an_uncovered_click_answers_a_lisp_pick_as_a_miss() {
    let (mut h, at) = unrendered_far_line();
    h.state_mut().session.cmdline("(setq picked (entsel))").unwrap();
    assert!(h.state().session.prompting());
    click_at(&mut h, at);
    let s = &h.state().session;
    assert!(s.prompting(), "the routine still waits for a pick");
    assert!(s.pending_window.is_none(), "the click did not open an idle selection window");
    assert!(s.selection().is_empty(), "the click did not pick the unseen line");
    assert!(s.log.iter().any(|l| l.contains("Missed, try again.")), "{:?}", s.log);
}

/// Send one control-channel request to an app and return its result.
fn control(app: &mut CadApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _reply) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Outcome::Done(v) => {
            assert_eq!(v["ok"], true, "{v}");
            v["result"].clone()
        }
        Outcome::Screenshot { .. } => panic!("{method} took a screenshot"),
    }
}

/// A control pointer click in screen coordinates acts on the drawing the canvas presents: in a
/// blank part of the active viewport still waiting for its background rebuild it picks nothing
/// and a pending Lisp pick misses, like a press on the canvas. Explicit world coordinates stay
/// explicit input.
#[test]
fn screen_control_clicks_in_an_unrendered_part_of_the_viewport_pick_nothing() {
    let screen_far = |h: &mut Harness<'static, CadApp>| {
        // A frame after the quiet pan updates the interaction transform while the installed
        // viewport content is still the old one waiting for its background rebuild.
        let rect = h.state().canvas.rect.expect("the canvas has a rect");
        let view = h.state().session.state().unwrap().view();
        let xf = cadcraft_ui_egui::canvas::Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
        h.state_mut().canvas.xf = Some(xf);
        xf.to_screen(Vec2::new(-57.5, 0.0))
    };

    let (mut h, _at) = unrendered_far_line();
    let ctx = h.ctx.clone();
    let at = screen_far(&mut h);
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": at.x, "y": at.y, "space": "screen"}));
    assert!(h.state().session.selection().is_empty(), "a screen control click picked unseen geometry: {:?}", h.state().session.selection());

    let (mut h, _at) = unrendered_far_line();
    let ctx = h.ctx.clone();
    let at = screen_far(&mut h);
    h.state_mut().session.cmdline("(setq picked (entsel))").unwrap();
    assert!(h.state().session.prompting());
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": at.x, "y": at.y, "space": "screen"}));
    let s = &h.state().session;
    assert!(s.prompting(), "the Lisp pick still waits for a drawn object");
    assert!(s.selection().is_empty(), "the Lisp pick selected unseen geometry: {:?}", s.selection());
    assert!(s.log.iter().any(|l| l.contains("Missed, try again.")), "{:?}", s.log);

    let (mut h, _at, _raw) = unrendered_far_click(Vec2::new(-57.5, 0.0));
    let ctx = h.ctx.clone();
    let at = screen_far(&mut h);
    let raw = h.state().canvas.xf.expect("the canvas interaction transform").to_world(at);
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": raw.x, "y": raw.y}));
    assert_eq!(h.state().session.selection().len(), 1, "explicit world coordinates still select");
}

/// A screen control click drops an open selection window whose corner is in an undrawn part of
/// the active viewport before it could complete that window against live geometry.
#[test]
fn a_screen_control_click_drops_an_uncovered_window_before_completing_it() {
    let (mut h, _at) = unrendered_far_line();
    let ctx = h.ctx.clone();
    let rect = h.state().canvas.rect.expect("the canvas has a rect");
    let view = h.state().session.state().unwrap().view();
    let xf = cadcraft_ui_egui::canvas::Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
    h.state_mut().canvas.xf = Some(xf);
    h.state_mut().session.pending_window = Some(cadcraft_engine::PendingWindow { id: 0, corner: Vec2::new(-62.0, -10.0), during_command: false });
    let click = Vec2::new(-40.0, 10.0);
    let at = xf.to_screen(click);
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": at.x, "y": at.y, "space": "screen"}));
    assert!(h.state().session.selection().is_empty(), "the uncovered window selected live geometry: {:?}", h.state().session.selection());
    let corner = h.state().session.pending_window.expect("the covered click opened a fresh window").corner;
    assert!(corner.near(click, 1e-3), "the old uncovered corner was completed instead: {corner:?}");
}

/// A window entered with two world-coordinate control clicks is independent of painted coverage.
#[test]
fn world_control_clicks_can_complete_a_window_in_unrendered_model_space() {
    let (mut h, _at) = unrendered_far_line();
    let ctx = h.ctx.clone();
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": -62.0, "y": -7.0}));
    assert!(h.state().session.pending_window.is_some());
    control(h.state_mut(), &ctx, "ui.pointer", json!({"x": -54.0, "y": 7.0}));
    assert!(h.state().session.pending_window.is_none(), "both world points completed the window");
    assert!(!h.state().session.selection().is_empty(), "the window selected live model geometry");
}

/// A separately drawn active viewport holding a line far outside its initially built area, with
/// the view panned quietly so that line is visible only in the area still waiting to be drawn.
/// Runs `setup` before the quiet pan, then returns the harness, the screen point at `model`, and
/// the world point it maps to.
fn unrendered_far_click_with(
    model: Vec2,
    setup: impl FnOnce(&mut Session),
) -> (Harness<'static, CadApp>, egui::Pos2, Vec2, cadcraft_ui_egui::canvas::Xf) {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let _hidden_for_now =
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-60.0, -5.0, 0.0), b: Vec3::new(-55.0, 5.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let active = d
        .add(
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
    let mut h = harness_with(d, active);
    wait_for(&mut h, |app| app.canvas.viewport_content().is_some() && !app.canvas.building());
    setup(&mut h.state_mut().session);
    // Pan quietly far enough that the far line enters the viewport outside the area the
    // installed content list was built for.
    let view = h.state().session.state().unwrap().view();
    {
        let st = h.state_mut().session.state_mut().unwrap();
        st.set_view_quiet(cadcraft_engine::View { center: Vec2::new(view.center.x - 55.0, view.center.y), height: view.height, twist: view.twist });
    }
    let rect = h.state().canvas.rect.expect("the canvas has a rect");
    let current = h.state().session.state().unwrap().view();
    let xf = cadcraft_ui_egui::canvas::Xf { rect, center: current.center, scale: f64::from(rect.height()) / current.height, twist: current.twist };
    let at = xf.to_screen(model);
    let raw = xf.to_world(at);
    (h, at, raw, xf)
}

fn unrendered_far_click(model: Vec2) -> (Harness<'static, CadApp>, egui::Pos2, Vec2) {
    let (h, at, raw, _) = unrendered_far_click_with(model, |_| {});
    (h, at, raw)
}

fn unrendered_far_line() -> (Harness<'static, CadApp>, egui::Pos2) {
    let (h, at, _) = unrendered_far_click(Vec2::new(-57.5, 0.0));
    (h, at)
}

/// An uncovered press must not let a pending one-shot object snap resolve against live geometry
/// that the viewport has not drawn; the point stays at the grid point the cursor showed.
#[test]
fn an_uncovered_click_does_not_resolve_a_snap_override_against_unseen_geometry() {
    let (mut h, at, _, _) = unrendered_far_click_with(Vec2::new(-59.65, -4.85), |s| {
        s.settings.snapmode = true;
        s.start("line").unwrap();
        s.cmdline("end").unwrap();
    });
    assert_eq!(h.state().session.snap_override(), Some(cadcraft_engine::snap::mode::END));
    click_at(&mut h, at);
    let s = &h.state().session;
    assert_eq!(s.snap_override(), None, "the click consumed the one-shot override");
    assert!(s.last_point.near(Vec2::new(-59.5, -5.0), 1e-6), "the click used the grid point the cursor showed: {:?}", s.last_point);
    assert!(s.last_point.dist(Vec2::new(-60.0, -5.0)) > 0.1, "the click snapped to unseen geometry: {:?}", s.last_point);
}

/// An uncovered press at Select objects must not open an implied window that a drag would then
/// complete against live geometry the viewport has not drawn.
#[test]
fn an_uncovered_press_drag_does_not_select_unseen_objects() {
    let (mut h, at, _, xf) = unrendered_far_click_with(Vec2::new(-55.5, -4.8), |s| {
        s.start("select").unwrap();
    });
    let release = xf.to_screen(Vec2::new(-66.0, 1.0));
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=3 {
        h.event(Event::PointerMoved(at + (release - at) * (i as f32 / 3.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerMoved(release));
    h.event(Event::PointerButton { pos: release, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let s = &h.state().session;
    assert!(s.selection().is_empty(), "unseen geometry was selected: {:?}", s.selection());
    assert!(s.pending_window.is_none(), "a coverage miss opened an implied window");
}

/// A layout list that draws the active viewport apart still embeds the views of the other
/// viewports: quiet navigation in one of them between paints must update the list.
#[test]
fn a_split_layout_list_tracks_quiet_changes_to_its_other_viewports() {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(20.0, 0.0, 0.0) })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let viewport = |x: f64, id: u32| Viewport {
        center: Vec3::new(x, 4.0, 0.0),
        width: 5.0,
        height: 4.0,
        view_center: Vec2::new(10.0, 0.0),
        view_height: 40.0,
        id,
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
    };
    let a = d.add(&paper, Common::default(), EntityKind::Viewport(viewport(2.5, 2))).unwrap();
    let b = d.add(&paper, Common::default(), EntityKind::Viewport(viewport(7.5, 3))).unwrap();
    let mut h = harness_with(d, a);
    wait_for(&mut h, |app| !app.canvas.building());
    let before = in_layout_list(&h);
    assert!(spans(before, 6.5, 8.5), "the layout list draws the other viewport: {before:?}");
    let rev = revision(&h);
    // A held snapshot makes the quiet pan copy the shared drawing without bumping the revision.
    let _snapshot = h.state().session.state().unwrap().doc.clone();
    // Select B, pan it quietly and reselect A before the next paint: A is drawn apart, but the
    // layout list embeds B's view and must follow it.
    h.state_mut().session.execute("mspace", &json!({"handle": b.hex()})).unwrap();
    pan(&mut h, 10.0);
    h.state_mut().session.execute("mspace", &json!({"handle": a.hex()})).unwrap();
    h.run_steps(2);
    assert_eq!(revision(&h), rev, "quiet navigation makes no new revision");
    let after = in_layout_list(&h);
    assert!(spans(after, 7.5, 9.5), "the layout list follows the quiet change to the viewport it embeds: {after:?}");
}

/// A viewport that shows the model from below can't be entered. A double-click on one leaves the
/// active viewport and the selection as they are, and a viewport turned to that side while it is
/// active is not shown as open (#4437).
#[test]
fn a_viewport_seen_from_below_is_never_shown_as_open() {
    let mut h = harness(false);
    let (active, line) = {
        let st = h.state().session.state().unwrap();
        (st.active_viewport().unwrap(), st.doc.model.iter().next().unwrap().handle)
    };
    let below = Viewport { center: Vec3::new(9.6, 4.0, 0.0), width: 1.0, id: 3, from_below: true, ..active.1 };
    h.state_mut().session.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(below)).unwrap();
    h.state_mut().session.set_selection(vec![line]);
    h.run_steps(2);
    let pos = {
        let st = h.state().session.state().unwrap();
        h.state().canvas.xf.unwrap().to_screen(st.active_viewport().unwrap().1.paper_to_model(Vec2::new(9.6, 5.0)))
    };
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false, true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    let st = h.state().session.state().unwrap();
    assert_eq!(st.active_viewport().map(|(v, _)| v), Some(active.0));
    assert_eq!(h.state().session.selection(), vec![line]);
    assert!(h.query_by_label("MODEL").is_some());
    let turn = |e: &mut cadcraft_engine::doc::Entity| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.from_below = true;
        }
    };
    h.state_mut().session.doc_mut().unwrap().modify_entity(active.0, turn).unwrap();
    h.run_steps(2);
    assert!(h.query_by_label("MODEL").is_none() && h.query_by_label("PAPER").is_some());
}
