use cadcraft_engine::cmd::WHEEL_NOTCH;

use super::{CadApp, Handle, Input, Vec2};

/// The vertical wheel scroll this frame that zooms, in points, read from the raw wheel events so
/// each notch zooms by its whole step at once, as in standard CAD (#660). egui's smoothed delta
/// spreads a notch over several frames, so quick notches lag behind the wheel. On the desktop,
/// units convert to points as egui does (a line is `line_scroll_speed` points, a page the view's
/// height). On the web, a browser that doesn't count in pixels sends 3 lines (Firefox's default) or
/// 1 page for a notch, so those convert to one [`WHEEL_NOTCH`]. macOS speeds a wheel up: the faster it
/// turns, the more lines each event has, hundreds from a free-spinning one. Such an event, which
/// names a wheel as its source, counts for one notch at most (#4930). Events egui turns into a pinch zoom
/// (⌘/Ctrl) or a sideways scroll (⇧) are left out, as it does.
pub(super) fn wheel_zoom_points(events: &[egui::Event], opts: &egui::InputOptions, page: f32) -> f32 {
    let (line, page) = if cfg!(target_arch = "wasm32") {
        let notch = WHEEL_NOTCH as f32;
        (notch / 3.0, notch)
    } else {
        (opts.line_scroll_speed, page)
    };
    let points: f32 = events
        .iter()
        .filter_map(|e| match e {
            egui::Event::MouseWheel { unit, delta, source, modifiers, .. }
                if !modifiers.matches_any(opts.zoom_modifier) && !modifiers.matches_any(opts.horizontal_scroll_modifier) =>
            {
                Some(match (unit, source) {
                    (egui::MouseWheelUnit::Point, _) => delta.y,
                    (egui::MouseWheelUnit::Line, egui::MouseWheelSource::Wheel) => delta.y.clamp(-1.0, 1.0) * line,
                    (egui::MouseWheelUnit::Line, _) => delta.y * line,
                    (egui::MouseWheelUnit::Page, _) => delta.y * page,
                })
            }
            _ => None,
        })
        .sum();
    if points.is_finite() { points } else { 0.0 }
}

/// The model space tiles on screen (none without tiling): each tile's rectangle in `full`.
/// Start TEXTEDIT on the text, mtext, attribute definition, dimension or multileader text at `p`
/// (the objects its shortcut menu offers Edit Text for, multileaders, #1081, and dimensions, #842);
/// false when there is none.
pub(super) fn edit_text_at(app: &mut CadApp, p: Vec2) -> bool {
    use cadcraft_engine::doc::EntityKind;
    let is_text = cadcraft_engine::cmd::curves::pick_at(&app.session, p).and_then(|h| {
        app.session.doc().ok()?.entity(h).map(|e| match &e.kind {
            EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Dimension(_) => true,
            EntityKind::MLeader(m) => m.text.is_some(),
            _ => false,
        })
    });
    if is_text != Some(true) {
        return false;
    }
    app.start("textedit");
    if let Err(e) = app.session.input(Input::Point(p)) {
        app.session.echo(e.to_string());
    }
    true
}

/// The block reference with an attribute that can be changed that a double-click at world point
/// `p` lands on: on its geometry, as a pick takes it, or on one of its attributes' text where the
/// renderer draws it (attribute text is drawn as part of the reference, not as an object of its
/// own). The topmost of those wins, so an object drawn over the reference takes the click. `None`
/// when there is none or the reference has only constant attributes.
///
/// Geometry uses the ordinary pick, including its CANNOSCALE behavior in MSPACE. The extra text
/// hit uses the scale at which the view draws the text. It only applies to double-clicks. The
/// EATTEDIT selection prompt uses the ordinary pick alone, which takes a reference in the box
/// around its attribute text's strokes, or only on the strokes while an XCLIP boundary is active,
/// so that prompt can miss clicks that a double-click takes.
pub(super) fn editable_block_at(app: &mut CadApp, p: Vec2) -> Option<Handle> {
    use cadcraft_engine::doc::Space;
    let aperture = cadcraft_engine::cmd::curves::pick_aperture(&app.session);
    let st = app.session.state().ok()?;
    // Inside the active MSPACE viewport the edited space is model space, seen at the viewport's
    // scale (read in place, as `DocState::edit_space` finds that viewport).
    let viewport = st.mspace.and_then(|h| st.doc.space(&st.space)?.get(h)).and_then(|e| match &e.kind {
        cadcraft_engine::doc::EntityKind::Viewport(v) if v.height > 1e-12 && v.view_height > 1e-12 => Some(v.view_height / v.height),
        _ => None,
    });
    let space = st.edit_space();
    let store = st.doc.space(&space)?;
    let anno = match (viewport, &space) {
        (Some(scale), _) => cadcraft_render::AnnoView::Viewport(scale),
        (None, Space::Paper(_)) => cadcraft_render::AnnoView::Sheet,
        (None, _) => cadcraft_render::AnnoView::Model,
    };
    let frozen = st.viewport_frozen();
    let picked = cadcraft_engine::cmd::curves::pick_at(&app.session, p);
    let click = cadcraft_render::AttribClick { at: p, aperture, picked, frozen, anno };
    app.canvas.sync_attribute_drawing(Some(st.uid));
    cadcraft_render::attribute_reference_at(&st.doc, store, click, &mut app.canvas.attrib_targets)
}

/// The hatch under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn hatch_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.pick_doc(), &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    matches!(st.doc.entity(h)?.kind, cadcraft_doc::EntityKind::Hatch(_)).then_some(h)
}

/// The array under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn array_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.pick_doc(), &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    st.doc.array_params(st.doc.entity(h)?).is_some().then_some(h)
}

#[cfg(test)]
mod hatch_pick_tests {
    use cadcraft_engine::Session;
    use cadcraft_geom::Vec2;
    use serde_json::json;

    use crate::{CadApp, Services};

    #[test]
    fn hatch_at_finds_a_hatch_under_the_cursor_only() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap()["handle"].as_str().unwrap().to_string();
        app.session.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap();
        assert_eq!(super::hatch_at(&app, Vec2::new(5.0, 5.0), 10.0).map(|h| h.hex()), Some(hx));
        assert_eq!(super::hatch_at(&app, Vec2::new(25.0, 0.0), 10.0), None, "a line is not a hatch");
        assert_eq!(super::hatch_at(&app, Vec2::new(60.0, 60.0), 10.0), None);
    }

    #[test]
    fn double_clicking_a_hatch_opens_the_hatch_edit_dialog() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap()["handle"].as_str().unwrap().to_string();
        let _ = app.session.zoom_extents();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        let frame = |app: &mut CadApp, events: Vec<egui::Event>, time: f64| {
            app.logic(&ctx);
            let input = egui::RawInput { screen_rect: screen, events, time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.ui(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, Vec::new(), 0.0);
        let at = app.canvas.xf.unwrap().to_screen(Vec2::new(5.0, 5.0));
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::default() };
        frame(&mut app, vec![egui::Event::PointerMoved(at)], 0.1);
        frame(&mut app, vec![button(true), button(false)], 0.2);
        frame(&mut app, vec![button(true), button(false)], 0.3);
        frame(&mut app, Vec::new(), 0.4);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
        assert_eq!(app.hatch_dlg.as_ref().map(|s| s.edit.iter().map(|h| h.hex()).collect::<Vec<_>>()), Some(vec![hx]));
        // The double-click (at the hatch's centre grip) only opens the dialog: no grip edit.
        assert!(app.session.running.is_none(), "{:?}", app.session.running.as_ref().map(|r| r.machine.name()));
    }
}
