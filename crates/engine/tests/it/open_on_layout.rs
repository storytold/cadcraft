//! A drawing saved on a layout tab (`$TILEMODE` 0) opens on it, and each layout opens on the part
//! of its sheet it was saved showing: the centre and height of its own paper-space viewport (id 1).
//! The files are built here: a drawing through the writer, with the header variable added as text.
//! The expected numbers are the ones typed into the file.

use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space, Viewport};
use cadcraft_engine::{Session, View};
use cadcraft_geom::{Vec2, Vec3};

/// Two layouts, "A" (first tab) and "B", each with the sheet viewport given (centre, height), and
/// a model line. `current` is the layout `*Paper_Space` holds; `tilemode` the header's value.
fn file(tilemode: Option<i32>, current: Option<&str>, sheets: [Option<(Vec2, f64)>; 2]) -> Vec<u8> {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1), Layout::new("B", 2)].into();
    d.active_layout = current.map(Into::into);
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
    d.add(&Space::Model, Common::default(), line).unwrap();
    for (name, sheet) in ["A", "B"].into_iter().zip(sheets) {
        if let Some((center, height)) = sheet {
            let vp = Viewport {
                center: center.to3(0.0),
                width: height * 1.5,
                height,
                view_center: Vec2::ZERO,
                view_height: 100.0,
                id: 1,
                ..Viewport::default()
            };
            d.add(&Space::Paper(name.into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
        }
    }
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    match tilemode {
        Some(t) => with_tilemode(&text, t),
        None => text.into_bytes(),
    }
}

/// `text` (a DXF) with `$TILEMODE` added as the first header variable.
fn with_tilemode(text: &str, t: i32) -> Vec<u8> {
    let mut out = String::new();
    let mut done = false;
    for l in text.split_inclusive('\n') {
        out.push_str(l);
        if !done && l.trim() == "HEADER" {
            let nl = if l.ends_with("\r\n") { "\r\n" } else { "\n" };
            out.push_str(&format!("  9{nl}$TILEMODE{nl} 70{nl}{t}{nl}"));
            done = true;
        }
    }
    assert!(done);
    out.into_bytes()
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::new();
    s.open_drawing(cadcraft_io::read(bytes, "t.dxf").unwrap(), "t", None);
    s
}

const A: (Vec2, f64) = (Vec2::new(30.0, 20.0), 60.0);
const B: (Vec2, f64) = (Vec2::new(150.0, 100.0), 210.0);

fn paper(s: &Session) -> (Vec2, f64) {
    let v = s.state().unwrap().view();
    (v.center, v.height)
}

#[test]
fn tilemode_0_opens_on_the_current_layout() {
    let s = open(&file(Some(0), Some("B"), [None, None]));
    assert_eq!(s.state().unwrap().space, Space::Paper("B".into()));
}

#[test]
fn tilemode_0_without_a_marked_layout_opens_on_the_first_tab() {
    let s = open(&file(Some(0), None, [None, None]));
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
}

#[test]
fn tilemode_1_and_none_open_on_model() {
    for t in [Some(1), None] {
        let s = open(&file(t, Some("B"), [Some(A), Some(B)]));
        assert_eq!(s.state().unwrap().space, Space::Model, "{t:?}");
    }
}

#[test]
fn the_layout_opens_on_its_sheet_view() {
    let s = open(&file(Some(0), Some("B"), [Some(A), Some(B)]));
    assert_eq!(paper(&s), B);
}

#[test]
fn another_layout_shows_its_own_sheet_view_on_the_first_switch() {
    let mut s = open(&file(Some(0), Some("B"), [Some(A), Some(B)]));
    s.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
    assert_eq!(paper(&s), A);
    s.execute("layout.set", &serde_json::json!({ "name": "B" })).unwrap();
    assert_eq!(paper(&s), B);
}

#[test]
fn a_file_opened_on_model_switches_to_the_sheet_view_too() {
    let mut s = open(&file(Some(1), None, [Some(A), Some(B)]));
    s.execute("layout.set", &serde_json::json!({ "name": "B" })).unwrap();
    assert_eq!(paper(&s), B);
}

#[test]
fn a_layout_without_a_sheet_viewport_keeps_the_default_first_view() {
    let mut s = open(&file(Some(1), None, [None, Some(B)]));
    s.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
    let (c, h) = paper(&s);
    // The default is the sheet in its own units, not anything the other layout holds.
    assert!(h > 0.0 && (c, h) != A && (c, h) != B, "{c:?} {h}");
    // The same file with no sheet viewports at all gives the same default.
    let mut plain = open(&file(Some(1), None, [None, None]));
    plain.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
    assert_eq!(paper(&plain), (c, h));
}

#[test]
fn a_layout_opened_on_without_a_sheet_viewport_is_fitted_like_a_switch_to_it() {
    let open_on = open(&file(Some(0), None, [None, None]));
    let mut switched = open(&file(Some(1), None, [None, None]));
    switched.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
    assert_eq!(open_on.state().unwrap().space, Space::Paper("A".into()));
    assert_eq!(paper(&open_on), paper(&switched));
}

#[test]
fn an_unusable_sheet_viewport_height_is_not_a_view() {
    let mut s = open(&file(Some(1), None, [Some((Vec2::new(1.0, 1.0), 0.0)), None]));
    s.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
    assert!(paper(&s).1 > 1e-6);
    assert_ne!(paper(&s), (Vec2::new(1.0, 1.0), 0.0));
}

#[test]
fn the_model_view_is_kept_when_the_drawing_opens_on_a_layout() {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    d.header.set_saved_view(Vec2::new(500.0, 400.0), 80.0);
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    let mut s = open(&with_tilemode(&text, 0));
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    let v: View = s.state().unwrap().view();
    assert_eq!((v.center, v.height), (Vec2::new(500.0, 400.0), 80.0));
}

/// A host drawing on layout "A" (current, `$TILEMODE` 0) whose paper space holds a reference to
/// the xref `x.dxf`, a long line from (-reach, -reach) to (reach, reach) in its model space; the
/// sheet viewport is given, if any. With `model`, the Model tab holds a reference too.
fn xref_host(dir: &crate::temp_dir::TempDir, sheet: Option<(Vec2, f64)>, reach: f64, model: bool) -> String {
    let mut x = Drawing::new_metric();
    let far = EntityKind::Line(Line { a: Vec3::new(-reach, -reach, 0.0), b: Vec3::new(reach, reach, 0.0) });
    x.add(&Space::Model, Common::default(), far).unwrap();
    dir.file("x.dxf", cadcraft_io::write(&x, "x.dxf").unwrap());

    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    let mut block = cadcraft_doc::Block::new("XR");
    block.xref_path = Some("x.dxf".into());
    d.blocks.insert("XR".into(), std::sync::Arc::new(block));
    let insert = || EntityKind::Insert(cadcraft_doc::Insert { block: "XR".into(), ..Default::default() });
    d.add(&Space::Paper("A".into()), Common::default(), insert()).unwrap();
    if model {
        d.add(&Space::Model, Common::default(), insert()).unwrap();
    }
    if let Some((center, height)) = sheet {
        let vp = Viewport { center: center.to3(0.0), width: height * 1.5, height, id: 1, ..Viewport::default() };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    }
    let text = String::from_utf8(cadcraft_io::write(&d, "h.dxf").unwrap()).unwrap();
    dir.file("h.dxf", with_tilemode(&text, 0))
}

#[test]
fn a_layouts_derived_fit_includes_the_content_of_its_xrefs() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("open-layout-xref");
    let path = xref_host(&dir, None, 40_000.0, false);
    let mut s = Session::new();
    s.execute("open", &serde_json::json!({ "path": path })).unwrap();
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    let (_, height) = paper(&s);
    assert!(height > 30_000.0, "the xref's line is in the first view of the layout: {height}");
}

#[test]
fn a_layouts_saved_sheet_view_is_kept_when_its_xrefs_load() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("open-layout-xref-sheet");
    let path = xref_host(&dir, Some(A), 40_000.0, false);
    let mut s = Session::new();
    s.execute("open", &serde_json::json!({ "path": path })).unwrap();
    assert_eq!(paper(&s), A);
}

#[test]
fn zoom_on_open_includes_model_references_without_moving_the_saved_sheet() {
    use serde_json::json;

    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("fit-model-xref");
    let path = xref_host(&dir, Some(A), 40_000.0, true);
    let mut host = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    host.header.set_saved_view(Vec2::new(0.0, 0.0), 10.0);
    let text = String::from_utf8(cadcraft_io::write(&host, "saved.dxf").unwrap()).unwrap();
    let saved = dir.file("saved.dxf", with_tilemode(&text, 0));
    for enabled in [0, 1] {
        let mut s = Session::new();
        s.execute("options", &json!({ "ZOOMONOPEN": enabled })).unwrap();
        s.execute("open", &json!({ "path": saved })).unwrap();
        assert_eq!(paper(&s), A);
        s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
        let View { center, height, .. } = s.state().unwrap().view();
        if enabled == 1 {
            assert!(center.x.abs() < 1e-6 && center.y.abs() < 1e-6, "centre of the reference: {center:?}");
            assert!((height - 88_000.0).abs() < 1e-6, "80,000 units with the opening margin: {height}");
        } else {
            assert!((height - 10.0).abs() < 1e-6, "preserve the stored model view: {height}");
        }
    }
}

#[test]
fn zoom_on_open_keeps_a_saved_view_when_the_only_reference_is_missing() {
    use serde_json::json;

    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("fit-missing-xref");
    let mut d = Drawing::new_metric();
    let mut block = cadcraft_doc::Block::new("XR");
    block.xref_path = Some("missing.dxf".into());
    d.blocks.insert("XR".into(), std::sync::Arc::new(block));
    let insert = cadcraft_doc::Insert { block: "XR".into(), ..Default::default() };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    d.header.set_saved_view(A.0, A.1);
    let path = dir.file("host.dxf", cadcraft_io::write(&d, "host.dxf").unwrap());
    let mut s = Session::new();
    s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
    let r = s.execute("open", &json!({"path": path})).unwrap();
    assert!(!s.doc().unwrap().model.is_empty() && s.doc().unwrap().extents(&Space::Model).is_empty());
    if r["saved_view"] == false && r["view_refused"] == false {
        s.fit_on_first_frame().unwrap();
    }
    assert_eq!(paper(&s), A);
    assert_eq!(r["saved_view"], true, "{r}");
    assert_eq!(r["view_refused"], false, "{r}");
}

#[test]
fn zoom_on_open_keeps_the_saved_view_when_repair_removes_everything() {
    use serde_json::json;

    crate::refedit_xref::hooks();
    for reach in [1000.0, 1e308] {
        let mut d = Drawing::new_metric();
        for x in [-reach, reach] {
            let point = Vec3::new(x, 0.0, 0.0);
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: point, b: point })).unwrap();
        }
        d.header.set_saved_view(A.0, A.1);
        let data = cadcraft_engine::cmd::file::base64_encode(&cadcraft_io::write(&d, "t.dxf").unwrap());
        let mut s = Session::new();
        s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
        let r = s.execute("recover", &json!({"data": data, "name": "t.dxf", "copy": true})).unwrap();
        assert_eq!(r["fixed"], 2, "{r}");
        assert!(s.doc().unwrap().model.is_empty());
        if r["saved_view"] == false && r["view_refused"] == false {
            s.fit_on_first_frame().unwrap();
        }
        assert_eq!(paper(&s), A);
        assert_eq!(r["view_refused"], false, "{r}");
        assert_eq!(r["saved_view"], true, "{r}");
    }
}

#[test]
fn zoom_on_open_does_not_override_a_templates_starting_view() {
    use serde_json::json;

    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("fit-template");
    let mut d = Drawing::new_metric();
    let line = Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(900.0, 0.0, 0.0) };
    d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
    d.header.set_saved_view(A.0, A.1);
    let path = dir.file("template.dxf", cadcraft_io::write(&d, "template.dxf").unwrap());
    let mut s = Session::new();
    s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
    s.execute("new", &json!({"template": path})).unwrap();
    assert_eq!(paper(&s), A);
    assert!(!s.state().unwrap().first_frame_fit_pending());
}

#[test]
fn zoom_on_open_uses_the_preference_from_before_cancelling_a_routine() {
    use serde_json::json;

    crate::refedit_xref::hooks();
    let data = cadcraft_engine::cmd::file::base64_encode(&file(Some(0), Some("A"), [Some(A), None]));
    let mut s = Session::new();
    s.viewport_px = (1600.0, 400.0);
    s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
    s.cmdline(r#"(defun *error* (msg) (setvar "ZOOMONOPEN" 0) (princ))"#).unwrap();
    s.cmdline(r#"(command "LINE" "0,0" pause)"#).unwrap();
    assert!(s.running.is_some());
    s.execute("open", &json!({"data": data, "name": "sheets.dxf"})).unwrap();
    assert!(!s.settings.zoom_on_open, "the cancellation handler changed the preference");
    assert_eq!(paper(&s), A);
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.viewport_px = (400.0, 1200.0);
    if s.state().unwrap().first_frame_fit_pending() {
        s.fit_on_first_frame().unwrap();
    }
    assert!(s.state().unwrap().view().height / 3.0 >= 100.0);
}

#[test]
fn a_template_without_a_model_view_uses_the_first_canvas_size() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("fit-template-canvas");
    // The writer supplies a VPORT on the extents. Use just our model line so the
    // template really has no starting view.
    let data = b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n100\n21\n50\n0\nENDSEC\n0\nEOF\n";
    let path = dir.file("template.dxf", data);
    let mut s = Session::new();
    s.viewport_px = (1600.0, 400.0);
    s.execute("new", &serde_json::json!({"template": path})).unwrap();
    assert!(s.doc().unwrap().header.saved_view().is_none());
    let provisional = s.state().unwrap().view();
    s.viewport_px = (400.0, 1200.0);
    if s.state().unwrap().first_frame_fit_pending() {
        s.fit_on_first_frame().unwrap();
    }
    let v = s.state().unwrap().view();
    assert!(v.height > provisional.height && v.height / 3.0 >= 100.0, "{v:?}");
    assert!(!s.state().unwrap().is_dirty());
}

fn pending_sheet() -> Session {
    crate::refedit_xref::hooks();
    let data = cadcraft_engine::cmd::file::base64_encode(&file(Some(0), Some("A"), [None, Some(B)]));
    let mut s = Session::new();
    s.viewport_px = (1600.0, 400.0);
    s.execute("open", &serde_json::json!({"data": data, "name": "sheets.dxf"})).unwrap();
    assert_eq!(s.layout_space(), Space::Paper("A".into()));
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.viewport_px = (400.0, 1200.0);
    s
}

#[test]
fn a_pending_fit_follows_a_renamed_sheet_through_undo_and_redo() {
    use serde_json::json;

    let mut s = pending_sheet();
    s.execute("layout.rename", &json!({"to": "Sheet"})).unwrap();
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.undo().unwrap();
    assert_eq!(s.layout_space(), Space::Paper("A".into()));
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.redo().unwrap();
    s.execute("layout.set", &json!({"name": "Sheet"})).unwrap();
    if s.state().unwrap().first_frame_fit_pending() {
        s.fit_on_first_frame().unwrap();
    }
    let sheet = cadcraft_render::paper::sheet(s.doc().unwrap(), "Sheet").unwrap();
    assert!(paper(&s).1 / 3.0 >= sheet.size.x);
    assert!(!s.state().unwrap().first_frame_fit_pending());
}

#[test]
fn undoing_a_swap_of_sheet_names_keeps_each_view_and_its_pending_fit() {
    check_swapped_views(false);
}

#[test]
fn undoing_a_swap_and_an_extra_tab_keeps_each_view_and_its_pending_fit() {
    check_swapped_views(true);
}

fn check_swapped_views(add_tab: bool) {
    use serde_json::json;

    let mut s = pending_sheet();
    s.execute("undo", &json!({"mode": "begin"})).unwrap();
    for (from, to) in [("A", "Temp"), ("B", "A"), ("Temp", "B")] {
        s.execute("layout.rename", &json!({"from": from, "to": to})).unwrap();
    }
    if add_tab {
        s.execute("layout.new", &json!({"name": "C"})).unwrap();
    }
    s.execute("undo", &json!({"mode": "end"})).unwrap();
    assert_eq!(s.layout_space(), Space::Paper("B".into()));

    s.undo().unwrap();
    assert_eq!(s.layout_space(), Space::Paper("A".into()));
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.execute("layout.set", &json!({"name": "B"})).unwrap();
    assert_eq!(paper(&s), B);
    assert!(!s.state().unwrap().first_frame_fit_pending());

    // Redo with the other sheet current. Its stored viewport must stay with it.
    s.redo().unwrap();
    assert_eq!(s.layout_space(), Space::Paper("A".into()));
    assert_eq!(paper(&s), B);
    assert!(!s.state().unwrap().first_frame_fit_pending());
    s.execute("layout.set", &json!({"name": "B"})).unwrap();
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.fit_on_first_frame().unwrap();
    let sheet = cadcraft_render::paper::sheet(s.doc().unwrap(), "B").unwrap();
    assert!(paper(&s).1 / 3.0 >= sheet.size.x);
}

/// The first switch to B with no session view, as when Undo brings a deleted tab back.
fn first_fit_of_b(s: &Session) -> (Vec2, f64) {
    let mut plain = open(&file(Some(1), None, [None, None]));
    plain.viewport_px = s.viewport_px;
    plain.execute("layout.set", &serde_json::json!({"name": "B"})).unwrap();
    paper(&plain)
}

#[test]
fn undoing_a_replacement_fits_the_restored_sheet_instead_of_showing_the_replacements_zoom() {
    use serde_json::json;

    let mut s = pending_sheet();
    s.execute("undo", &json!({"mode": "begin"})).unwrap();
    s.execute("layout.delete", &json!({"name": "B"})).unwrap();
    s.execute("layout.new", &json!({"name": "C"})).unwrap();
    s.execute("layout.set", &json!({"name": "C"})).unwrap();
    assert!(s.state_mut().unwrap().set_view(View { center: A.0, height: A.1, twist: 0.0 }));
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.execute("undo", &json!({"mode": "end"})).unwrap();

    s.undo().unwrap();
    s.execute("layout.set", &json!({"name": "B"})).unwrap();
    assert_ne!(paper(&s), A);
    assert_eq!(paper(&s), first_fit_of_b(&s));
    s.redo().unwrap();
    assert_eq!(s.layout_space(), Space::Model);
}

#[test]
fn undoing_a_copy_with_the_same_name_and_order_leaves_the_removed_tab() {
    use serde_json::json;

    let mut s = pending_sheet();
    s.execute("undo", &json!({"mode": "begin"})).unwrap();
    s.execute("layout.delete", &json!({"name": "B"})).unwrap();
    s.execute("layout.copy", &json!({"from": "A", "to": "B"})).unwrap();
    s.execute("undo", &json!({"mode": "end"})).unwrap();
    s.execute("layout.set", &json!({"name": "B"})).unwrap();
    s.state_mut().unwrap().request_first_frame_fit();
    s.undo().unwrap();
    assert_eq!(s.layout_space(), Space::Model);
    s.execute("layout.set", &json!({"name": "B"})).unwrap();
    assert!(!s.state().unwrap().first_frame_fit_pending());
    assert_eq!(paper(&s), first_fit_of_b(&s));
}

#[test]
fn the_block_editor_cannot_consume_the_host_drawings_pending_fit() {
    use cadcraft_engine::blockedit::CURRENT_DRAWING;
    use serde_json::json;

    crate::refedit_xref::hooks();
    let data = cadcraft_engine::cmd::file::base64_encode(&file(Some(1), None, [None, None]));
    let mut s = Session::new();
    s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
    s.execute("open", &json!({"data": data, "name": "host.dxf"})).unwrap();
    assert!(s.state().unwrap().first_frame_fit_pending());
    s.execute("bedit", &json!({"name": CURRENT_DRAWING})).unwrap();
    assert!(!s.state().unwrap().first_frame_fit_pending());
    s.execute("bclose", &json!({"save": false})).unwrap();
    assert!(s.state().unwrap().first_frame_fit_pending());
}

#[test]
fn reusing_a_deleted_sheets_name_does_not_inherit_its_pending_fit() {
    use serde_json::json;

    let mut s = pending_sheet();
    s.execute("layout.delete", &json!({"name": "A"})).unwrap();
    s.execute("layout.rename", &json!({"from": "B", "to": "A"})).unwrap();
    s.execute("layout.set", &json!({"name": "A"})).unwrap();
    if s.state().unwrap().first_frame_fit_pending() {
        s.fit_on_first_frame().unwrap();
    }
    assert_eq!(paper(&s), B);
}

#[test]
fn a_refused_model_fit_from_an_xref_does_not_refuse_the_layout_shown() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("open-layout-xref-refused");
    // Extents no view holds: the Model fit is refused once the xref loads (both tabs reference
    // it), and the layout shown (with no sheet view of its own) still gets its first-frame fit.
    let path = xref_host(&dir, None, 1e308, true);
    let mut s = Session::new();
    let r = s.execute("open", &serde_json::json!({ "path": path })).unwrap();
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    // OPEN reports the layout shown, not the refused Model fit behind it.
    assert_eq!(r["view_refused"], serde_json::json!(false), "{r}");
    // The layout's own fit holds its sheet: its xref's extents overflow, so the sheet is the fit.
    let sheet = cadcraft_render::paper::sheet(s.doc().unwrap(), "A").unwrap();
    assert!(paper(&s).1 >= sheet.size.y, "the sheet is in view: {:?} {:?}", paper(&s), sheet.size);
    // And Model's own fit is genuinely refused: ZOOM Extents there keeps the view and says why.
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    let z = s.execute("zoom", &serde_json::json!({ "mode": "extents" })).unwrap();
    assert!(z["refused"].is_string(), "the Model fit is refused: {z}");
}

#[test]
fn an_empty_layouts_first_frame_is_as_wide_as_its_sheet_on_a_narrow_canvas() {
    let mut s = open(&file(Some(0), None, [None, None]));
    s.viewport_px = (400.0, 800.0);
    s.fit_on_first_frame().unwrap();
    let v = s.state().unwrap().view();
    let sheet = cadcraft_render::paper::sheet(s.doc().unwrap(), "A").unwrap();
    // The canvas is half as wide as it is tall: the view shows the sheet's width too, not only
    // its height.
    assert!(v.height * 0.5 >= sheet.size.x, "the sheet's width is in view: {v:?} {:?}", sheet.size);
    assert!(v.height >= sheet.size.y, "the sheet's height is in view: {v:?} {:?}", sheet.size);
}

#[test]
fn the_recover_reply_reports_a_restored_layout_view_as_saved() {
    crate::refedit_xref::hooks();
    let bytes = file(Some(0), None, [Some(A), None]);
    let data = cadcraft_engine::cmd::file::base64_encode(&bytes);
    let mut s = Session::new();
    let r = s.execute("recover", &serde_json::json!({ "data": data, "name": "t.dxf" })).unwrap();
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    assert_eq!(paper(&s), A);
    assert_eq!(r["saved_view"], serde_json::json!(true));
    // A layout with no sheet viewport opens on a fit made at the session's canvas size, which a
    // viewer's first frame replaces with a fit at its own.
    let derived = cadcraft_engine::cmd::file::base64_encode(&file(Some(0), None, [None, None]));
    let r = s.execute("recover", &serde_json::json!({ "data": derived, "name": "t.dxf" })).unwrap();
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    assert_eq!(r["saved_view"], serde_json::json!(false));
}

#[test]
fn recover_refits_a_layout_after_the_repair_removes_junk_that_stretched_its_fit() {
    crate::refedit_xref::hooks();
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    let real = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
    // A zero-length line far away: the audit removes it, but it stretches the fit before that.
    let junk = EntityKind::Line(Line { a: Vec3::new(1e6, 1e6, 0.0), b: Vec3::new(1e6, 1e6, 0.0) });
    for kind in [real, junk] {
        d.add(&Space::Paper("A".into()), Common::default(), kind).unwrap();
    }
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    let data = cadcraft_engine::cmd::file::base64_encode(&with_tilemode(&text, 0));
    let mut s = Session::new();
    let r = s.execute("recover", &serde_json::json!({ "data": data, "name": "t.dxf" })).unwrap();
    assert_eq!(r["fixed"], serde_json::json!(1), "{r}");
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    let (_, height) = paper(&s);
    assert!(height < 1000.0, "the layout is fitted to what is left: {height}");
}

#[test]
fn recover_refits_the_model_after_the_repair_when_the_layout_shown_has_no_sheet_view() {
    crate::refedit_xref::hooks();
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    // Two zero-length lines at the ends of a span no view holds: the Model fit is refused until
    // the audit removes them. The layout shown has no sheet view, so it is not refused.
    for x in [-1e308, 1e308] {
        let junk = EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), junk).unwrap();
    }
    let real = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
    d.add(&Space::Model, Common::default(), real).unwrap();
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    let data = cadcraft_engine::cmd::file::base64_encode(&with_tilemode(&text, 0));
    let mut s = Session::new();
    let r = s.execute("recover", &serde_json::json!({ "data": data, "name": "t.dxf" })).unwrap();
    assert_eq!(r["fixed"], serde_json::json!(2), "{r}");
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    let v: View = s.state().unwrap().view();
    // The Model is refitted to the line left, not left at the default view (ten units high).
    assert!(v.height > 50.0 && (v.center.x - 50.0).abs() < v.height && (v.center.y - 25.0).abs() < v.height, "{v:?}");
}

#[test]
fn the_first_frame_fit_of_a_layout_fits_the_sheet_and_leaves_an_active_viewport_alone() {
    use cadcraft_doc::Handle;
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    d.header.set_i64("TILEMODE", 0);
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
    d.add(&Space::Paper("A".into()), Common::default(), line).unwrap();
    // A viewport of the layout's own, not its sheet viewport (id 1): the layout has no sheet view.
    let vp = Viewport {
        center: Vec3::new(50.0, 25.0, 0.0),
        width: 60.0,
        height: 40.0,
        view_center: Vec2::new(7.0, 8.0),
        view_height: 90.0,
        id: 2,
        ..Viewport::default()
    };
    let h: Handle = d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let mut s = Session::new();
    s.open_drawing(d, "t", None);
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    // MSPACE entered in it before the first paint.
    s.execute("mspace", &serde_json::json!({ "handle": h.hex() })).unwrap();
    let before = format!("{:?}", s.doc().unwrap().entity(h).unwrap().kind);
    s.viewport_px = (600.0, 800.0);
    s.fit_on_first_frame().unwrap();
    // The viewport is the drawing's own: a fit of the sheet is not an edit of it, and MSPACE stays.
    assert_eq!(format!("{:?}", s.doc().unwrap().entity(h).unwrap().kind), before);
    assert_eq!(s.state().unwrap().mspace, Some(h));
    // The sheet itself is fitted to the line (the narrow canvas decides the height), not left at
    // the default view, as back from PSPACE it would show.
    let pv = s.state().unwrap().paper_view();
    assert!((pv.center.x - 50.0).abs() < 1.0 && (pv.center.y - 25.0).abs() < 1.0, "{pv:?}");
    assert!(pv.height >= 100.0 / 0.75 && pv.height < 400.0, "{pv:?}");
}

#[test]
fn a_view_set_inside_an_unlocked_viewport_settles_the_pending_fit() {
    use cadcraft_doc::Handle;
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1)].into();
    d.header.set_i64("TILEMODE", 0);
    let vp = Viewport { center: Vec3::new(50.0, 25.0, 0.0), width: 60.0, height: 40.0, id: 2, ..Viewport::default() };
    let h: Handle = d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let mut s = Session::new();
    s.open_drawing(d, "t", None);
    s.execute("mspace", &serde_json::json!({ "handle": h.hex() })).unwrap();
    s.state_mut().unwrap().request_first_frame_fit();
    assert!(s.state().unwrap().first_frame_fit_pending());
    let set = View { center: Vec2::new(7.0, 8.0), height: 90.0, twist: 0.0 };
    assert!(s.state_mut().unwrap().set_view(set));
    assert!(!s.state().unwrap().first_frame_fit_pending(), "the view just set is not moved by the first frame");
}
