use super::{CadApp, Handle, Input, Vec2};

/// The vertical wheel scroll this frame that zooms, in points, read from the raw wheel events so
/// each notch zooms by its whole step at once, as in standard CAD (#660). egui's smoothed delta
/// spreads a notch over several frames, so quick notches lag behind the wheel. Units convert to
/// points as egui does (a line is `line_scroll_speed` points, a page the view's height), and
/// events egui turns into a pinch zoom (⌘/Ctrl) or a sideways scroll (⇧) are left out, as it does.
pub(super) fn wheel_zoom_points(events: &[egui::Event], opts: &egui::InputOptions, page: f32) -> f32 {
    let points: f32 = events
        .iter()
        .filter_map(|e| match e {
            egui::Event::MouseWheel { unit, delta, modifiers, .. }
                if !modifiers.matches_any(opts.zoom_modifier) && !modifiers.matches_any(opts.horizontal_scroll_modifier) =>
            {
                let per = match unit {
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Line => opts.line_scroll_speed,
                    egui::MouseWheelUnit::Page => page,
                };
                Some(delta.y * per)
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

/// The hatch under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn hatch_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    matches!(st.doc.entity(h)?.kind, cadcraft_doc::EntityKind::Hatch(_)).then_some(h)
}

/// The array under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn array_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), w, aperture)?;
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

    /// WCAG 2.1 contrast ratio between two sRGB colours.
    fn contrast_ratio(a: egui::Color32, b: egui::Color32) -> f64 {
        let lin = |u: u8| {
            let c = f64::from(u) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: egui::Color32| 0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b());
        let (l1, l2) = (lum(a), lum(b));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    #[test]
    fn block_editor_palette_meets_contrast_in_dark_and_light_themes() {
        for (name, base) in [("Dark", crate::theme::Tokens::DARK), ("Light", crate::theme::Tokens::LIGHT)] {
            let bedit = base.for_block_editor();
            assert_ne!(bedit.canvas, base.canvas, "{name}: distinct from Model Space");
            assert_ne!(bedit.canvas, base.paper, "{name}: distinct from pure-white Paper Space sheet");
            let ink_ratio = contrast_ratio(bedit.canvas_ink, bedit.canvas);
            assert!(ink_ratio >= 4.5, "{name}: canvas_ink contrast {ink_ratio:.2}:1 < 4.5:1");
            let crosshair_ratio = contrast_ratio(bedit.crosshair, bedit.canvas);
            assert!(crosshair_ratio >= 4.5, "{name}: crosshair contrast {crosshair_ratio:.2}:1 < 4.5:1");
            let marker_ratio = contrast_ratio(crate::theme::Tokens::LIGHT.icon_accent, bedit.canvas);
            assert!(marker_ratio >= 3.0, "{name}: base-point marker contrast {marker_ratio:.2}:1 < 3.0:1");
        }
    }

    #[test]
    fn block_editor_paints_distinct_light_background_with_dark_aci7_contrast() {
        let dark = crate::theme::Tokens::DARK;
        let bedit_tokens = dark.for_block_editor();
        assert_ne!(bedit_tokens.canvas, dark.canvas, "distinct from dark Model Space");
        assert_ne!(bedit_tokens.canvas, dark.paper, "distinct from pure-white Paper Space sheet");
        assert!(bedit_tokens.canvas.r() > 180 && bedit_tokens.canvas.g() > 180 && bedit_tokens.canvas.b() > 180, "light background");
        assert!(bedit_tokens.crosshair.r() < 80, "dark high-contrast crosshair on light Block Editor background");

        let mut app = CadApp::new(Session::new(), Services::default());
        let l = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        app.run("block", json!({ "name": "SYM", "base": [0, 0], "handles": [l] })).unwrap();
        app.run("bedit", json!({ "name": "SYM" })).unwrap();

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        app.logic(&ctx);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: screen, ..Default::default() }, |ui| app.ui(ui));
        out.textures_delta.clear();
        let a11y = out.platform_output.accesskit_update.as_ref().expect("accesskit tree emitted");
        let labels: Vec<&str> = a11y.nodes.iter().filter_map(|(_, n)| n.label()).collect();
        assert!(labels.iter().any(|l| l.contains("Close")), "Block Editor Close control in accessibility tree: {labels:?}");
        let mut saw_light_bg = false;
        let mut saw_dark_stroke = false;
        fn scan(shape: &egui::Shape, bg: egui::Color32, saw_bg: &mut bool, saw_dark: &mut bool) {
            match shape {
                egui::Shape::Rect(r) if r.fill == bg => *saw_bg = true,
                egui::Shape::LineSegment { stroke, .. } if stroke.color.r() < 40 && stroke.color.g() < 40 && stroke.color.b() < 40 => {
                    *saw_dark = true;
                }
                egui::Shape::Path(egui::epaint::PathShape { stroke, .. }) if matches!(stroke.color, egui::epaint::ColorMode::Solid(c) if c.r() < 40 && c.g() < 40 && c.b() < 40) =>
                {
                    *saw_dark = true;
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| scan(s, bg, saw_bg, saw_dark)),
                _ => {}
            }
        }
        for s in &out.shapes {
            scan(&s.shape, dark.block_editor_canvas, &mut saw_light_bg, &mut saw_dark_stroke);
        }
        assert!(saw_light_bg, "Block Editor canvas should be filled with the light block_editor_canvas token");
        assert!(saw_dark_stroke, "ACI-7 entity geometry should render dark against the light Block Editor background");
    }

    #[test]
    fn block_editor_tiled_viewports_all_use_light_background_palette() {
        let dark = crate::theme::Tokens::DARK;
        let mut app = CadApp::new(Session::new(), Services::default());
        let l = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        app.run("block", json!({ "name": "SYM", "base": [0, 0], "handles": [l] })).unwrap();
        app.run("bedit", json!({ "name": "SYM" })).unwrap();
        app.run("vports.2", json!({})).unwrap();

        let ctx = egui::Context::default();
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        app.logic(&ctx);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: screen, ..Default::default() }, |ui| app.ui(ui));
        out.textures_delta.clear();

        let bedit_ink = dark.for_block_editor().canvas_ink;
        let mut light_fills = 0usize;
        let mut dark_labels = 0usize;
        fn scan_tiles(shape: &egui::Shape, light: egui::Color32, ink: egui::Color32, fills: &mut usize, labels: &mut usize) {
            match shape {
                egui::Shape::Rect(r) if r.rect.width() > 200.0 && r.rect.height() > 200.0 && r.fill == light => {
                    *fills += 1;
                }
                egui::Shape::Text(t) if t.galley.text().contains("2D Wireframe") => {
                    let color = t.override_text_color.or_else(|| t.galley.job.sections.first().map(|sec| sec.format.color));
                    assert_eq!(color, Some(ink), "viewport label should use Block Editor canvas_ink");
                    *labels += 1;
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| scan_tiles(s, light, ink, fills, labels)),
                _ => {}
            }
        }
        for s in &out.shapes {
            scan_tiles(&s.shape, dark.block_editor_canvas, bedit_ink, &mut light_fills, &mut dark_labels);
        }
        assert!(light_fills >= 2, "both active and inactive tiles should use light block_editor_canvas (got {light_fills})");
        assert!(dark_labels >= 2, "both active and inactive tile viewport labels should use dark canvas_ink (got {dark_labels})");
    }
}
