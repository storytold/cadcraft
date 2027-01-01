//! Double-clicking text with no command running edits it, as in AutoCAD (#842).

use cadcraft_engine::doc::{Common, EntityKind, Space, Viewport};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, ImeEvent, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("text", json!({ "at": [0, 0], "text": "HELLO", "height": 2.5 })).unwrap();
    app.run("mtext", json!({ "at": [0, 20], "text": "first\\Psecond", "height": 2.5, "width": 20 })).unwrap();
    app.run("line", json!({ "points": [[30, 0], [30, 20]] })).unwrap();
    app.session.execute("view.set", &json!({ "center": [15, 10], "height": 40 })).unwrap();
    app.canvas.zoom_pending = false;
    // 60 frames a second: the default step (0.25 s) spreads two clicks past the double-click delay.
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
    h.run_steps(5);
    h
}

fn double_click(h: &mut Harness<'_, CadApp>, at: Vec2) {
    let pos: Pos2 = h.state().canvas.xf.unwrap().to_screen(at);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(2);
}

fn text_at(h: &Harness<'_, CadApp>, i: usize) -> String {
    let d = h.state().session.doc().unwrap();
    let e = d.model.iter().nth(i).unwrap();
    match &e.kind {
        EntityKind::Text(t) => t.value.clone(),
        EntityKind::MText(t) => t.contents.clone(),
        k => panic!("not text: {}", k.type_name()),
    }
}

#[test]
fn double_click_on_text_starts_textedit_for_that_object() {
    for (i, at, old, new) in [(0, Vec2::new(4.0, 1.2), "HELLO", "HELLO WORLD"), (1, Vec2::new(3.0, 18.8), "first\nsecond", "edited")] {
        let mut h = harness();
        double_click(&mut h, at);
        let s = &h.state().session;
        assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("textedit"), "object {i}");
        let p = s.current_prompt().unwrap();
        assert_eq!(p.message, "Enter new text", "object {i}: the clicked text is already picked");
        assert_eq!(p.default.as_deref(), Some(old), "object {i}");
        h.state_mut().session.input(Input::Text(new.into())).unwrap();
        h.run_steps(2);
        assert_eq!(text_at(&h, i), new);
        // TEXTEDIT goes on asking for objects (its Multiple mode), as AutoCAD's does.
        assert_eq!(h.state().session.current_prompt().unwrap().message, "Select an annotation object");
    }
}

#[test]
fn double_clicked_text_takes_ime_composition_and_commit() {
    let mut h = harness();
    double_click(&mut h, Vec2::new(4.0, 1.2));
    assert_eq!(h.state().session.current_prompt().unwrap().message, "Enter new text");
    // Without a CJK font (none installed, no craft-fonts) the text box draws 中文 as boxes,
    // which the harness takes for a bug. The IME path below is the same either way.
    let drawable = h.ctx.fonts_mut(|view| {
        [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
            .into_iter()
            .all(|family| view.has_glyphs(&egui::FontId::new(12.0, family), "中文"))
    });
    if !drawable {
        h.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    }
    // The double-clicked TEXT is edited in place (#842): composition goes into its box, not the
    // command line, and the commit is inserted exactly once (#1761).
    h.event(Event::Ime(ImeEvent::Preedit { text: "zhong".into(), active_range_chars: None }));
    h.run_steps(1);
    assert!(h.state().cmd.preedit.is_empty());
    assert!(h.state().cmd.buffer.is_empty());
    h.event(Event::Ime(ImeEvent::Commit("中文".into())));
    h.run_steps(1);
    assert!(h.state().cmd.buffer.is_empty());
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(text_at(&h, 0), "中文");
}

#[test]
fn double_click_elsewhere_starts_no_command() {
    for at in [Vec2::new(30.0, 5.0), Vec2::new(15.0, 30.0)] {
        let mut h = harness();
        double_click(&mut h, at);
        assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), None, "{at:?}");
    }
}

/// A layout in paper space, with a viewport and a paper-space TEXT beside it.
fn layout_harness() -> Harness<'static, CadApp> {
    let mut session = Session::new();
    session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = Viewport {
        id: 2,
        center: Vec3::new(70.0, 60.0, 0.0),
        width: 100.0,
        height: 80.0,
        view_center: Vec2::new(0.0, 0.0),
        view_height: 80.0,
        ..Default::default()
    };
    session.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.run("text", json!({ "at": [150, 10], "text": "TITLE", "height": 5 })).unwrap();
    app.session.execute("view.set", &json!({ "center": [100, 60], "height": 160 })).unwrap();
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
    h.run_steps(5);
    h
}

/// Double-clicking a paper-space text on a layout edits it, as on the Model tab; before, the
/// double-click only tried to enter a viewport there and did nothing.
#[test]
fn double_click_on_a_layouts_paper_space_text_starts_textedit() {
    let mut h = layout_harness();
    assert!(h.state().session.state().unwrap().mspace.is_none(), "the layout starts in paper space");
    double_click(&mut h, Vec2::new(155.0, 12.0));
    let s = &h.state().session;
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("textedit"));
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Enter new text");
    assert_eq!(p.default.as_deref(), Some("TITLE"));
    assert!(s.state().unwrap().mspace.is_none(), "it stays in paper space");
}

/// Double-clicking inside a viewport, where there is no paper-space text, still enters it.
#[test]
fn double_click_inside_a_layout_viewport_still_enters_it() {
    let mut h = layout_harness();
    double_click(&mut h, Vec2::new(70.0, 60.0));
    let s = &h.state().session;
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), None);
    assert!(s.state().unwrap().mspace.is_some(), "the viewport is made the active one");
}

/// #1081: double-clicking a multileader's text edits it, as for TEXT and MTEXT.
#[test]
fn double_click_on_a_multileaders_text_starts_textedit() {
    let mut h = harness();
    h.state_mut().run("mleader", json!({ "points": [[16, -10], [20, -5]], "text": "example text" })).unwrap();
    h.run_steps(3);
    let at = h
        .state()
        .session
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::MLeader(m) = &e.kind { m.text.as_ref().map(|t| t.insert.xy()) } else { None })
        .unwrap();
    double_click(&mut h, at + Vec2::new(1.0, -0.05));
    let s = &h.state().session;
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("textedit"));
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Enter new text");
    assert_eq!(p.default.as_deref(), Some("example text"));
    assert!(s.editing_mtext().is_some(), "the in-place editor opens on it");
}

/// Double-clicking an array with no command running selects it and opens the live Array window
/// (ARRAYEDIT) on it; the click is consumed (no grip edit). A non-array double-click opens nothing.
#[test]
fn double_click_on_an_array_starts_arrayedit_and_selects_it() {
    let mut h = harness();
    // The line at x=30, y=0..20 is the array's source; array it into 3 columns spaced 5 apart.
    let line = {
        let d = h.state().session.doc().unwrap();
        d.model.iter().find_map(|e| if let EntityKind::Line(_) = &e.kind { Some(e.handle) } else { None }).unwrap()
    };
    let a = h.state_mut().run("arrayrect", json!({ "handles": [line.hex()], "rows": 1, "cols": 3, "colSpacing": 5 })).unwrap();
    let a = a["handle"].as_str().unwrap().to_string();
    h.run_steps(3);
    // Double-click the array's first item (the source line at x=30).
    double_click(&mut h, Vec2::new(30.0, 5.0));
    let s = &h.state().session;
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("arrayedit"), "the live Array window runs ARRAYEDIT");
    assert_eq!(s.selection().iter().map(|x| x.hex()).collect::<Vec<_>>(), vec![a.clone()], "the array is selected");
    assert_eq!(h.state().ui.dialog.as_deref(), Some("array"), "the Array window is open");
    // Double-clicking a non-array (the text at 0,0) still edits the text, not an array.
    let mut h2 = harness();
    double_click(&mut h2, Vec2::new(4.0, 1.2));
    assert_eq!(h2.state().session.running.as_ref().map(|r| r.id.as_str()), Some("textedit"), "text still edits text");
    // Empty space opens no window.
    let mut h3 = harness();
    double_click(&mut h3, Vec2::new(15.0, 30.0));
    assert_eq!(h3.state().session.running.as_ref().map(|r| r.id.as_str()), None, "empty space opens nothing");
}

#[test]
fn edit_text_multiline_box_grows_with_line_count() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let box_height = |text: &str| -> f32 {
        let mut app = CadApp::new(Session::new(), Services::default());
        let r = app.run("mtext", json!({ "at": [0, 0], "text": text, "height": 2.5 })).unwrap();
        let handle = r["handle"].as_str().unwrap().to_string();
        app.ui.dialog = Some(format!("textedit:{handle}"));
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(900.0, 700.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(5);
        h.get_by_role_and_label(Role::MultilineTextInput, "Text").rect().height()
    };
    let short = box_height("a\\Pb");
    let ten_lines = box_height("1\\P2\\P3\\P4\\P5\\P6\\P7\\P8\\P9\\P10");
    assert!(ten_lines > short, "10-line Edit Text box ({ten_lines}) should be taller than 2-line ({short})");
}
