use cadcraft_doc::EntityKind;
use cadcraft_geom::Vec2;
use serde_json::json;

use crate::*;

fn kinds(s: &Session) -> Vec<&'static str> {
    s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect()
}

#[test]
fn line_via_command_line() {
    let mut s = Session::new();
    s.cmdline("LINE").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("10,0").unwrap();
    s.cmdline("@0,5").unwrap();
    s.cmdline("c").unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s), vec!["Line", "Line", "Line"]);
    // One undo step for the whole command.
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 0);
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3);
}

#[test]
fn edits_while_a_command_runs_redraw() {
    // The canvas rebuilds when (revision, doc pointer) changes; each new segment must change it (issue #4).
    fn key(s: &Session) -> (u64, usize) {
        let st = s.state().unwrap();
        (st.revision, Arc::as_ptr(&st.doc) as usize)
    }
    let mut s = Session::new();
    for (cmd, pts) in [("line", ["0,0", "10,0", "10,5", "0,5"]), ("pline", ["20,0", "30,0", "30,5", "20,5"])] {
        s.cmdline(cmd).unwrap();
        s.cmdline(pts[0]).unwrap();
        for p in &pts[1..] {
            let before = key(&s);
            s.cmdline(p).unwrap();
            assert_ne!(key(&s), before, "{cmd}: segment to {p} not redrawn");
        }
        s.cmdline("").unwrap();
    }
}

#[test]
fn line_undo_option_and_aliases() {
    let mut s = Session::new();
    s.cmdline("l 0,0 5,5 10,0 u").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 1);
    s.cmdline("").unwrap(); // Enter ends
    assert!(s.running.is_none());
}

#[test]
fn programmatic_undo_during_a_command_ends_it_first() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    // TEXT stays active, waiting for the next line.
    s.script("TEXT 0,0 5 0 HELLO\n").unwrap();
    assert!(s.running.is_some());
    assert_eq!(kinds(&s), vec!["Line", "Text"]);
    // Like Ctrl+Z during a command: end it (as Esc does), then undo it, not the line.
    s.execute("undo", &json!({})).unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s), vec!["Line"]);
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(kinds(&s), vec!["Line", "Text"]);
    // Redo while a command runs ends it the same way and leaves the drawing alone.
    s.script("TEXT 0,-10 5 0\n").unwrap();
    assert!(s.running.is_some());
    s.execute("redo", &json!({})).unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s), vec!["Line", "Text"]);
}

#[test]
fn undo_during_line_removes_the_last_segment_and_keeps_line_running() {
    let mut s = Session::new();
    s.cmdline("line 0,0 10,0 10,10 20,10").unwrap();
    assert_eq!(kinds(&s), vec!["Line", "Line", "Line"]);
    // Ctrl+Z / the U command / the menu (Session::start) act as the Undo keyword.
    s.start("u").unwrap();
    assert!(s.running.is_some());
    assert_eq!(kinds(&s), vec!["Line", "Line"]);
    s.start("u").unwrap();
    assert!(s.running.is_some());
    assert_eq!(kinds(&s), vec!["Line"]);
    // The command goes on from the last remaining point.
    s.cmdline("10,5").unwrap();
    assert_eq!(kinds(&s), vec!["Line", "Line"]);
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn undo_during_a_command_without_undo_keyword_ends_it_and_undoes() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    // LINE at its first point offers no Undo: Ctrl+Z ends it, then undoes the earlier line.
    s.cmdline("line").unwrap();
    assert!(s.running.is_some());
    s.start("u").unwrap();
    assert!(s.running.is_none());
    assert!(kinds(&s).is_empty());
    // TEXT offers no Undo keyword either.
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.script("TEXT 0,0 5 0 HELLO\n").unwrap();
    s.start("u").unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s), vec!["Line"]);
}

#[test]
fn polar_and_direct_distance() {
    let mut s = Session::new();
    s.cmdline("line 1,1").unwrap();
    s.cursor = Vec2::new(100.0, 1.0);
    s.cmdline("4").unwrap(); // direct distance along +X
    s.cmdline("@3<90").unwrap();
    s.cmdline("").unwrap();
    let ends: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.grips()).collect();
    assert!(ends[0][2].near(Vec2::new(5.0, 1.0), 1e-9));
    assert!(ends[1][2].near(Vec2::new(5.0, 4.0), 1e-9));
}

#[test]
fn circle_variants() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    s.cmdline("c 10,0 d 4").unwrap();
    s.cmdline("circle 3p 0,0 2,2 4,0").unwrap();
    s.cmdline("circle 2p 0,0 0,6").unwrap();
    let d = s.doc().unwrap();
    let radii: Vec<f64> = d.model.iter().filter_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c.radius) } else { None }).collect();
    assert_eq!(radii.len(), 4);
    assert!((radii[0] - 5.0).abs() < 1e-9);
    assert!((radii[1] - 2.0).abs() < 1e-9);
    assert!((radii[2] - 2.0).abs() < 1e-9);
    assert!((radii[3] - 3.0).abs() < 1e-9);
}

#[test]
fn rectangle_polygon_and_pline() {
    let mut s = Session::new();
    s.cmdline("rectang 0,0 4,3").unwrap();
    s.cmdline("polygon 6 10,10 i 2").unwrap();
    s.cmdline("pline 0,0 5,0 a 5,5 l 0,5 c").unwrap();
    let d = s.doc().unwrap();
    let mut it = d.model.iter();
    match &it.next().unwrap().kind {
        EntityKind::LwPolyline(p) => assert_eq!(p.vertices.len(), 4),
        _ => panic!(),
    }
    match &it.next().unwrap().kind {
        EntityKind::LwPolyline(p) => assert_eq!(p.vertices.len(), 6),
        _ => panic!(),
    }
    match &it.next().unwrap().kind {
        EntityKind::LwPolyline(p) => {
            assert!(p.closed);
            assert!(p.vertices[1].bulge.abs() > 0.1, "arc segment has a bulge");
        }
        _ => panic!(),
    }
}

#[test]
fn json_execute_and_errors() {
    let mut s = Session::new();
    let r = s.execute("circle", &json!({"center": [1, 2], "radius": 3})).unwrap();
    assert!(r["handle"].is_string());
    assert!(s.execute("circle", &json!({"center": [1, 2]})).is_err());
    assert!(s.execute("circle", &json!("not an object")).is_err());
    assert!(s.execute("nope", &json!({})).is_err());
    // Bad params don't create undo steps.
    assert_eq!(s.state().unwrap().undo.len(), 1);
}

/// A drawing is opened on the view it was saved at, as every other reader opens it. Fitting the
/// extents instead showed a drawing whose extents are dominated by far-off geometry at a view
/// hundreds of thousands of times its content: sub-pixel, and `ZOOM Extents` fits the same box
/// (#1602). The extents are still the fallback for a drawing that stores no view.
#[test]
fn a_drawing_opens_on_the_view_it_was_saved_at() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    for (a, b) in [([0.0, 0.0], [100.0, 60.0]), ([5e6, 5e6], [5e6 + 100.0, 5e6 + 60.0])] {
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(a[0], a[1], 0.0), b: cadcraft_geom::Vec3::new(b[0], b[1], 0.0) };
        d.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
    }
    d.header.set_saved_view(Vec2::new(50.0, 50.0), 20.0);

    let mut s = Session::new();
    s.open_drawing(d.clone(), "saved-view.dxf", None);
    assert_eq!(s.state().unwrap().view(), View { center: Vec2::new(50.0, 50.0), height: 20.0, twist: 0.0 });

    // No stored view: the extents, as before. They are what makes this drawing unusable without
    // the stored one -- the fit is more than a hundred thousand times taller than the detail.
    let mut plain = d.clone();
    plain.header.vars.remove("VIEWCTR");
    plain.header.vars.remove("VIEWSIZE");
    let mut s = Session::new();
    s.open_drawing(plain, "no-view.dxf", None);
    assert!(s.state().unwrap().view().height > 5e6, "{:?}", s.state().unwrap().view());

    // A stored view that cannot be shown is no view at all.
    let mut broken = d;
    broken.header.set("VIEWSIZE", cadcraft_doc::HVal::Real(0.0));
    let mut s = Session::new();
    s.open_drawing(broken, "broken-view.dxf", None);
    assert!(s.state().unwrap().view().height > 5e6, "{:?}", s.state().unwrap().view());
}

/// Resolving a drawing's xrefs after OPEN refits the view only for a drawing that stores none:
/// one saved at a view keeps it, xref or not (#1626 review).
#[test]
fn a_drawing_with_an_xref_keeps_the_view_it_was_saved_at() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(5e6, 5e6, 0.0) };
    d.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
    let mut xref = cadcraft_doc::Block::new("XR");
    xref.xref_path = Some("missing-xref.dxf".into());
    d.blocks.insert("XR".into(), std::sync::Arc::new(xref));
    let mut plain = d.clone();
    d.header.set_saved_view(Vec2::new(50.0, 50.0), 20.0);

    let mut s = Session::new();
    let i = s.open_drawing(d, "saved-view.dxf", None);
    crate::cmd::blocks::xref::after_open(&mut s, i);
    assert_eq!(s.state().unwrap().view(), View { center: Vec2::new(50.0, 50.0), height: 20.0, twist: 0.0 });

    // With no stored view, the xrefs' pass still frames the drawing.
    plain.header.vars.remove("VIEWCTR");
    plain.header.vars.remove("VIEWSIZE");
    let mut s = Session::new();
    let i = s.open_drawing(plain, "no-view.dxf", None);
    crate::cmd::blocks::xref::after_open(&mut s, i);
    assert!(s.state().unwrap().view().height > 5e6, "{:?}", s.state().unwrap().view());
}

/// A drawing opened on a layout tab that has xrefs and no stored model view: the xrefs' pass
/// frames the Model tab, not the sheet being shown.
#[test]
fn the_xref_pass_frames_the_model_tab_when_a_layout_is_shown() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    d.layouts = vec![cadcraft_doc::Layout::new("A", 1)].into();
    d.header.set_i64("TILEMODE", 0);
    let vp = cadcraft_doc::Viewport { center: cadcraft_geom::Vec3::new(30.0, 20.0, 0.0), width: 90.0, height: 60.0, id: 1, ..Default::default() };
    d.add(&Space::Paper("A".into()), cadcraft_doc::Common::default(), EntityKind::Viewport(vp)).unwrap();
    let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(5e6, 5e6, 0.0) };
    d.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
    let mut xref = cadcraft_doc::Block::new("XR");
    xref.xref_path = Some("missing-xref.dxf".into());
    d.blocks.insert("XR".into(), std::sync::Arc::new(xref));

    let mut s = Session::new();
    let i = s.open_drawing(d, "on-layout.dxf", None);
    crate::cmd::blocks::xref::after_open(&mut s, i);
    let st = s.state().unwrap();
    assert_eq!(st.space, Space::Paper("A".into()));
    assert_eq!(st.view(), View { center: Vec2::new(30.0, 20.0), height: 60.0, twist: 0.0 });
    assert!(st.model_view().height > 5e6, "{:?}", st.model_view());
}

/// A layout's saved sheet view is the centre and height of its own paper-space viewport (id 1);
/// no viewport, another id, or a height that cannot be shown is none.
#[test]
fn a_layouts_sheet_view_is_its_id_1_viewport() {
    let vp = |id: u32, height: f64| cadcraft_doc::Viewport {
        center: cadcraft_geom::Vec3::new(30.0, 20.0, 0.0),
        width: 90.0,
        height,
        id,
        ..Default::default()
    };
    let layout_with = |v: Option<cadcraft_doc::Viewport>| {
        let mut d = cadcraft_doc::Drawing::new_metric();
        d.layouts = vec![cadcraft_doc::Layout::new("A", 1)].into();
        if let Some(v) = v {
            d.add(&Space::Paper("A".into()), cadcraft_doc::Common::default(), EntityKind::Viewport(v)).unwrap();
        }
        d.layouts.iter().next().unwrap().clone()
    };
    assert_eq!(crate::view::sheet_view(&layout_with(Some(vp(1, 60.0)))), Some(View { center: Vec2::new(30.0, 20.0), height: 60.0, twist: 0.0 }));
    assert_eq!(crate::view::sheet_view(&layout_with(None)), None);
    assert_eq!(crate::view::sheet_view(&layout_with(Some(vp(2, 60.0)))), None);
    assert_eq!(crate::view::sheet_view(&layout_with(Some(vp(1, 0.0)))), None);
    assert_eq!(crate::view::sheet_view(&layout_with(Some(vp(1, f64::NAN)))), None);
}

#[test]
fn move_with_pickfirst_and_window_selection() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[5, 5], [6, 5]]})).unwrap();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(3.0, 3.0), height: 10.0, twist: 0.0 });
    // Window selection from left to right picks only the first line.
    s.cmdline("move").unwrap();
    s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
    s.input(Input::Point(Vec2::new(2.0, 1.0))).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("10,0").unwrap();
    assert!(s.running.is_none());
    let g: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.grips()[0]).collect();
    assert!(g[0].near(Vec2::new(10.0, 0.0), 1e-9));
    assert!(g[1].near(Vec2::new(5.0, 5.0), 1e-9));
}

/// #832: a crossing window drawn with no command running, then STRETCH, stretches like
/// STRETCH's own crossing window: only the vertices inside move. An object then added by a
/// pick moves whole, and a selection made by picks alone moves whole.
#[test]
fn stretch_uses_a_pickfirst_crossing_window() {
    let rect = |s: &mut Session| {
        s.cmdline("PLINE 0,0 10,0 10,5 0,5 C").unwrap();
        s.doc().unwrap().model.last().unwrap().handle
    };
    let verts = |s: &Session, h: Handle| -> Vec<(f64, f64)> {
        match &s.doc().unwrap().entity(h).unwrap().kind {
            EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| (v.p.x, v.p.y)).collect(),
            _ => panic!(),
        }
    };
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    let a = rect(&mut s);
    s.execute("circle", &json!({"center": [30, 0], "radius": 1})).unwrap();
    let c = s.doc().unwrap().model.last().unwrap().handle;
    // Right to left over the rectangle's right side: a crossing window.
    s.idle_click(Vec2::new(12.0, 6.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    // The circle joins by a pick.
    s.idle_click(Vec2::new(31.0, 0.0), false).unwrap();
    assert_eq!(s.selection(), vec![a, c]);
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("5,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(verts(&s, a), [(0.0, 0.0), (15.0, 0.0), (15.0, 5.0), (0.0, 5.0)]);
    match &s.doc().unwrap().entity(c).unwrap().kind {
        EntityKind::Circle(ci) => assert!((ci.center.x - 35.0).abs() < 1e-9, "the picked circle moves whole"),
        _ => panic!(),
    }

    // Picked, not windowed: moves whole.
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    let b = rect(&mut s);
    s.idle_click(Vec2::new(10.0, 2.0), false).unwrap();
    assert_eq!(s.selection(), vec![b]);
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("5,0").unwrap();
    assert_eq!(verts(&s, b), [(5.0, 0.0), (15.0, 0.0), (15.0, 5.0), (5.0, 5.0)]);
}

/// A crossing window that brings a whole group (PICKSTYLE 1) stretches only what it hit: the
/// group's other members move whole.
#[test]
fn stretch_moves_a_windowed_groups_other_members_whole() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    s.cmdline("PLINE 0,0 10,0 10,5 0,5 C").unwrap();
    let a = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("circle", &json!({"center": [30, 0], "radius": 1})).unwrap();
    let c = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("group", &json!({ "name": "G", "handles": [a.hex(), c.hex()] })).unwrap();
    s.idle_click(Vec2::new(12.0, 6.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    assert_eq!(s.selection().len(), 2, "the window brings the whole group");
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("5,0").unwrap();
    match &s.doc().unwrap().entity(a).unwrap().kind {
        EntityKind::LwPolyline(p) => {
            let xs: Vec<f64> = p.vertices.iter().map(|v| v.p.x).collect();
            assert_eq!(xs, [0.0, 15.0, 15.0, 0.0], "the windowed side stretches");
        }
        _ => panic!(),
    }
    match &s.doc().unwrap().entity(c).unwrap().kind {
        EntityKind::Circle(ci) => assert!((ci.center.x - 35.0).abs() < 1e-9, "the group's other member moves whole"),
        _ => panic!(),
    }
}

/// #832: with a pickfirst selection made by several windows, each object stretches only by the
/// windows that selected it: a window over part of an object it did not select leaves that
/// object's vertices alone.
#[test]
fn stretch_moves_an_objects_vertices_only_by_its_own_windows() {
    let verts = |s: &Session, h: Handle| -> Vec<(f64, f64)> {
        match &s.doc().unwrap().entity(h).unwrap().kind {
            EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| (v.p.x, v.p.y)).collect(),
            _ => panic!(),
        }
    };
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(15.0, 2.5), height: 40.0, twist: 0.0 });
    s.cmdline("PLINE 0,0 10,0 10,5 0,5 C").unwrap();
    let a = s.doc().unwrap().model.last().unwrap().handle;
    s.cmdline("PLINE 20,0 30,0 30,5 20,5 C").unwrap();
    let b = s.doc().unwrap().model.last().unwrap().handle;
    // Right to left over the first rectangle's left side: a crossing window selects it.
    s.idle_click(Vec2::new(2.0, 6.0), false).unwrap();
    s.idle_click(Vec2::new(-2.0, -1.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    // Left to right around the second rectangle and the first one's right side: a window
    // selects only what it encloses (the second rectangle).
    s.idle_click(Vec2::new(5.0, -1.0), false).unwrap();
    s.idle_click(Vec2::new(31.0, 6.0), false).unwrap();
    assert_eq!(s.selection(), vec![a, b]);
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("5,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(verts(&s, a), [(5.0, 0.0), (10.0, 0.0), (10.0, 5.0), (5.0, 5.0)], "only its own window's vertices");
    assert_eq!(verts(&s, b), [(25.0, 0.0), (35.0, 0.0), (35.0, 5.0), (25.0, 5.0)]);
}

/// An object picked first keeps moving whole when a later crossing window also takes it in,
/// as in STRETCH's own selection; after a grip edit the windows no longer apply and STRETCH asks
/// for objects again.
#[test]
fn a_pick_beats_a_later_window_and_an_edit_drops_the_windows() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    s.cmdline("LINE 0,0 10,0").unwrap();
    s.cmdline("").unwrap();
    let l = s.doc().unwrap().model.last().unwrap().handle;
    s.idle_click(Vec2::new(5.0, 0.0), false).unwrap();
    assert_eq!(s.selection(), vec![l]);
    // A crossing window over the line's right end.
    s.idle_click(Vec2::new(12.0, 1.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("0,3").unwrap();
    match &s.doc().unwrap().entity(l).unwrap().kind {
        EntityKind::Line(ln) => assert!(ln.a.y == 3.0 && ln.b.y == 3.0, "the picked line moves whole: {ln:?}"),
        _ => panic!(),
    }

    s.set_selection(Vec::new());
    s.idle_click(Vec2::new(12.0, 4.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, 2.0), false).unwrap();
    assert_eq!(s.selection(), vec![l]);
    assert!(s.selection_windows().is_some_and(|w| w.len() == 1));
    s.grip_edit(l, 1, Vec2::new(20.0, 3.0), crate::grips::GripMode::Stretch).unwrap();
    assert_eq!(s.selection_windows(), None, "the drawing changed after the window");
    s.cmdline("STRETCH").unwrap();
    assert!(s.prompt_text().contains("Select objects"), "{}", s.prompt_text());
}

/// An object a window selected still takes a new window after a grip edit left the old ones
/// behind: STRETCH stretches it by the new window instead of moving it whole.
#[test]
fn a_new_window_stretches_a_window_selected_object_after_a_grip_edit() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    s.cmdline("LINE 0,0 10,0").unwrap();
    s.cmdline("").unwrap();
    let l = s.doc().unwrap().model.last().unwrap().handle;
    // A crossing window over the line's right end, then that end moved by its grip.
    s.idle_click(Vec2::new(12.0, 1.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    let end = s.grips_of(l).unwrap().iter().position(|g| *g == Vec2::new(10.0, 0.0)).unwrap();
    s.grip_edit(l, end, Vec2::new(10.0, 1.0), crate::grips::GripMode::Stretch).unwrap();
    assert_eq!(s.selection_windows(), None);
    assert_eq!(s.selection(), vec![l]);
    // A new crossing window over its left end.
    s.idle_click(Vec2::new(1.0, 2.0), false).unwrap();
    s.idle_click(Vec2::new(-1.0, -1.0), false).unwrap();
    assert_eq!(s.selection_windows().map(|w| w.len()), Some(1));
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("0,3").unwrap();
    match &s.doc().unwrap().entity(l).unwrap().kind {
        EntityKind::Line(ln) => assert!(ln.a.xy() == Vec2::new(0.0, 3.0) && ln.b.xy() == Vec2::new(10.0, 1.0), "only the left end stretches: {ln:?}"),
        _ => panic!(),
    }
}

/// The Block Editor starts and ends with nothing selected, and with no selection windows left
/// over to stretch by.
#[test]
fn the_block_editor_forgets_the_selection_windows() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    let l = s.execute("line", &json!({ "points": [[20, 0], [22, 0]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "B", "base": [20, 0], "handles": [l] })).unwrap();
    s.cmdline("PLINE 0,0 10,0 10,5 0,5 C").unwrap();
    s.idle_click(Vec2::new(12.0, 6.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    assert!(s.selection_windows().is_some_and(|w| w.len() == 1));
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    assert_eq!(s.selection_windows(), Some(Vec::new()), "entering the Block Editor");
    s.state_mut()
        .unwrap()
        .selection_windows
        .push((crate::select::SelectArea::Box(cadcraft_geom::Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0))), Vec::new()));
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(s.selection_windows(), Some(Vec::new()), "leaving it");
}

/// UNDO forgets the windows of the selection it drops: an object picked afterwards stretches
/// whole, not by a window from before the UNDO.
#[test]
fn undo_forgets_the_selection_windows() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    s.cmdline("PLINE 0,0 10,0 10,5 0,5 C").unwrap();
    let a = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("circle", &json!({"center": [30, 0], "radius": 1})).unwrap();
    s.idle_click(Vec2::new(12.0, 6.0), false).unwrap();
    s.idle_click(Vec2::new(8.0, -1.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    s.undo().unwrap();
    assert_eq!(s.selection_windows(), Some(Vec::new()));
    s.idle_click(Vec2::new(10.0, 2.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    s.cmdline("STRETCH").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("5,0").unwrap();
    match &s.doc().unwrap().entity(a).unwrap().kind {
        EntityKind::LwPolyline(p) => {
            let v: Vec<(f64, f64)> = p.vertices.iter().map(|v| (v.p.x, v.p.y)).collect();
            assert_eq!(v, [(5.0, 0.0), (15.0, 0.0), (15.0, 5.0), (5.0, 5.0)], "a picked object moves whole");
        }
        _ => panic!(),
    }
}

#[test]
fn erase_all_and_selection_keywords() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    s.execute("circle", &json!({"center": [5, 0], "radius": 1})).unwrap();
    s.cmdline("erase").unwrap();
    s.cmdline("all").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 0);
}

#[test]
fn trim_line_between_edges() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[3, -2], [3, 2]]})).unwrap();
    s.execute("line", &json!({"points": [[7, -2], [7, 2]]})).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("trim", &json!({"handle": h.hex(), "pick": [5, 0]})).unwrap();
    let lines: Vec<_> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 0.0 && l.b.y == 0.0))
        .map(|e| e.kind.grips())
        .collect();
    assert_eq!(lines.len(), 2);
}

#[test]
fn extend_line_to_boundary() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[8, -2], [8, 2]]})).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("extend", &json!({"handle": h.hex(), "pick": [4.5, 0]})).unwrap();
    let g = s.doc().unwrap().entity(h).unwrap().kind.grips();
    assert!(g[2].near(Vec2::new(8.0, 0.0), 1e-9));
}

#[test]
fn properties_set_circle_size_and_dim_style() {
    // Issue #6: the Properties palette edits a circle's circumference/area and a dimension's style.
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let c = s.doc().unwrap().model.last().unwrap().handle;
    let radius = |s: &Session| match &s.doc().unwrap().entity(c).unwrap().kind {
        EntityKind::Circle(c) => c.radius,
        _ => f64::NAN,
    };
    s.execute("properties.set", &json!({"handles": [c.hex()], "circumference": 4.0 * std::f64::consts::PI})).unwrap();
    assert!((radius(&s) - 2.0).abs() < 1e-12);
    s.execute("properties.set", &json!({"handles": [c.hex()], "area": 9.0 * std::f64::consts::PI})).unwrap();
    assert!((radius(&s) - 3.0).abs() < 1e-12);
    // Zero, negative or non-numeric sizes are ignored.
    for v in [json!(0), json!(-5), json!("NaN"), json!(null)] {
        s.execute("properties.set", &json!({"handles": [c.hex()], "circumference": v, "area": v})).unwrap();
        assert!((radius(&s) - 3.0).abs() < 1e-12, "{v}");
    }
    s.execute("properties.set", &json!({"handles": [c.hex()], "area": 1e308})).unwrap();
    assert!(radius(&s).is_finite());

    s.execute("dimstyle", &json!({"name": "Big", "current": false})).unwrap();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [3, 8], "at": [6, 4]})).unwrap();
    let dm = s.doc().unwrap().model.last().unwrap().handle;
    let style = |s: &Session| match &s.doc().unwrap().entity(dm).unwrap().kind {
        EntityKind::Dimension(d) => d.style.clone(),
        _ => String::new(),
    };
    s.execute("properties.set", &json!({"handles": [dm.hex()], "dimStyle": "big"})).unwrap();
    assert_eq!(style(&s), "Big");
    assert!(s.execute("properties.set", &json!({"handles": [dm.hex()], "dimStyle": "Nope"})).is_err());
    assert_eq!(style(&s), "Big");
}

#[test]
fn properties_palette_current_property_commands() {
    // Issue #6: the commands the Properties palette runs with nothing selected.
    let mut s = Session::new();
    s.execute("linetype", &json!({"current": "ByBlock"})).unwrap();
    s.execute("lweight", &json!({"lineweight": 0.5})).unwrap();
    s.execute("setvar", &json!({"name": "THICKNESS", "value": 2.5})).unwrap();
    s.execute("dimstyle", &json!({"name": "Big", "current": false})).unwrap();
    s.execute("dimstyle.current", &json!({"name": "Big"})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Callout", "current": false})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Callout", "current": true})).unwrap();
    s.execute("tablestyle", &json!({"name": "Schedule", "current": false})).unwrap();
    s.execute("tablestyle", &json!({"name": "Schedule", "current": true})).unwrap();
    s.execute("style", &json!({"name": "Notes", "current": false})).unwrap();
    s.execute("style.current", &json!({"name": "Notes"})).unwrap();
    let h = &s.doc().unwrap().header;
    assert_eq!(h.str("CELTYPE", ""), "ByBlock");
    assert_eq!(h.i64("CELWEIGHT", 0), 50);
    assert_eq!(h.f64("THICKNESS", 0.0), 2.5);
    assert_eq!(h.str("DIMSTYLE", ""), "Big");
    assert_eq!(h.str("CMLEADERSTYLE", ""), "Callout");
    assert_eq!(h.str("CTABLESTYLE", ""), "Schedule");
    assert_eq!(h.str("TEXTSTYLE", ""), "Notes");
}

#[test]
fn pickadd_controls_idle_picks() {
    // Issue #6: the palette's PICKADD toggle must change how clicks select.
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let a = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("line", &json!({"points": [[0, 5], [10, 5]]})).unwrap();
    let b = s.doc().unwrap().model.last().unwrap().handle;
    let (pa, pb) = (Vec2::new(5.0, 0.0), Vec2::new(5.0, 5.0));
    // PICKADD on: picks add, Shift removes.
    s.idle_click(pa, false).unwrap();
    s.idle_click(pb, false).unwrap();
    assert_eq!(s.selection(), vec![a, b]);
    s.idle_click(pa, true).unwrap();
    assert_eq!(s.selection(), vec![b]);
    // PICKADD off: each pick replaces, Shift adds, Shift on a selected object removes it.
    s.execute("setvar", &json!({"name": "PICKADD", "value": 0})).unwrap();
    s.idle_click(pa, false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    s.idle_click(pb, true).unwrap();
    assert_eq!(s.selection(), vec![a, b]);
    s.idle_click(pa, true).unwrap();
    assert_eq!(s.selection(), vec![b]);
    s.idle_click(pa, false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    // A window replaces the selection too.
    s.idle_click(Vec2::new(-1.0, 4.0), false).unwrap();
    s.idle_click(Vec2::new(11.0, 6.0), false).unwrap();
    assert_eq!(s.selection(), vec![b]);
}

#[test]
fn fillet_two_lines() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [0, 10]]})).unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.handles();
    let r = s.execute("fillet", &json!({"h1": hs[0].hex(), "p1": [5, 0], "h2": hs[1].hex(), "p2": [0, 5], "radius": 2})).unwrap();
    assert!(r["arc"].is_string());
    let g = s.doc().unwrap().entity(hs[0]).unwrap().kind.grips();
    assert!(g[0].near(Vec2::new(10.0, 0.0), 1e-9) || g[2].near(Vec2::new(10.0, 0.0), 1e-9));
    assert!(g.iter().any(|p| p.near(Vec2::new(2.0, 0.0), 1e-9)));
}

#[test]
fn offset_zero_distance_is_rejected() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let r = s.execute("offset", &json!({"handle": "100", "distance": 0, "side": [1, 1]}));
    assert!(r.is_err(), "offset distance 0 made a coincident copy: {r:?}");
    assert_eq!(s.doc().unwrap().model.len(), 1);
}

#[test]
fn offset_circle_and_polyline() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    s.execute("offset", &json!({"handle": c["handle"], "distance": 1, "side": [0, 0]})).unwrap();
    let r = s.execute("rectang", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap();
    s.execute("offset", &json!({"handle": r["handle"], "distance": 1, "side": [5, 5]})).unwrap();
    let d = s.doc().unwrap();
    let last = d.model.last().unwrap();
    match &last.kind {
        EntityKind::LwPolyline(p) => {
            let b = cadcraft_geom::Bounds2::from_points(p.vertices.iter().map(|v| v.p));
            assert!(b.min.near(Vec2::new(1.0, 1.0), 1e-9), "{b:?}");
            assert!(b.max.near(Vec2::new(9.0, 9.0), 1e-9));
        }
        _ => panic!(),
    }
}

#[test]
fn copy_rotate_scale_mirror() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    let h = l["handles"][0].clone();
    s.execute("copy", &json!({"handles": [h], "delta": [0, 2], "count": 3})).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 4);
    s.execute("rotate", &json!({"handles": [h], "base": [0, 0], "angle": 90})).unwrap();
    s.execute("scale", &json!({"handles": [h], "base": [0, 0], "factor": 3})).unwrap();
    let hh = cadcraft_doc::Handle::parse_hex(h.as_str().unwrap()).unwrap();
    let g = s.doc().unwrap().entity(hh).unwrap().kind.grips();
    assert!(g[2].near(Vec2::new(0.0, 3.0), 1e-9));
    s.execute("mirror", &json!({"handles": [h], "p1": [-1, 0], "p2": [-1, 1]})).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 5);
}

#[test]
fn copy_and_rotate_drag_as_a_transform_of_the_selection() {
    fn start(cmd: &str) -> Session {
        let mut s = Session::new();
        s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
        for t in [cmd, "all", "", "0,0"] {
            s.cmdline(t).unwrap();
        }
        s
    }
    let s = start("copy");
    let (d, extra) = s.drag(Vec2::new(3.0, 4.0)).expect("COPY drags its selection");
    assert_eq!(d.handles.len(), 1);
    assert!(d.matrix.apply(Vec2::new(1.0, 0.0)).near(Vec2::new(4.0, 4.0), 1e-9));
    assert_eq!(extra.len(), 1, "the base-to-cursor line");

    let (d, _) = start("rotate").drag(Vec2::new(0.0, 5.0)).expect("ROTATE drags its selection");
    assert!(d.matrix.apply(Vec2::new(1.0, 0.0)).near(Vec2::new(0.0, 1.0), 1e-9));

    // MIRROR: geometry is mirrored by the matrix; text, which stays readable, is transformed
    // object by object and comes with the extra geometry.
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    s.execute("text", &json!({"at": [2, 2], "height": 1, "text": "A"})).unwrap();
    for t in ["mirror", "all", "", "0,0"] {
        s.cmdline(t).unwrap();
    }
    let (d, extra) = s.drag(Vec2::new(0.0, 5.0)).expect("MIRROR drags its selection");
    assert_eq!(d.handles.len(), 1, "the line is mirrored by the matrix");
    assert!(d.matrix.apply(Vec2::new(1.0, 0.0)).near(Vec2::new(-1.0, 0.0), 1e-9));
    assert_eq!(extra.len(), 2, "the base-to-cursor line and the text");
    let EntityKind::Text(t) = &extra[1].kind else { panic!("expected the text") };
    // The copy fills the box of its mirror image, so it starts its own width further out (#1169).
    let width = cadcraft_render::place_text_entity(s.doc().unwrap(), t, "A").1.width();
    assert!(t.insert.xy().near(Vec2::new(-2.0 - width, 2.0), 1e-9) && t.rotation.abs() < 1e-9, "mirrored, still reading left to right");

    // At "Erase source objects?" the copy stays mirrored in the picked line, wherever the cursor
    // goes, and the rubber band is gone (#2667).
    s.cmdline("0,1").unwrap();
    assert!(s.prompt_text().contains("Erase source objects?"));
    let (d, extra) = s.drag(Vec2::new(7.0, -3.0)).expect("MIRROR still shows the mirrored copy");
    assert_eq!(d.handles.len(), 1);
    assert!(d.matrix.apply(Vec2::new(1.0, 0.0)).near(Vec2::new(-1.0, 0.0), 1e-9), "mirrored in the line from 0,0 to 0,1");
    assert_eq!(extra.len(), 1, "only the text, no line to the cursor");
    let preview = s.preview(Vec2::new(7.0, -3.0));
    assert!(
        preview.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.b.xy().near(Vec2::new(-1.0, 0.0), 1e-9))),
        "the preview without a GPU shows the mirrored line too"
    );
    assert_eq!(preview.len(), 2, "the line and the text, no rubber band");

    // PASTECLIP drags the clipboard.
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    s.execute("copyclip", &json!({"handles": [l["handles"][0].clone()]})).unwrap();
    s.cmdline("pasteclip").unwrap();
    let (d, _) = s.drag(Vec2::new(5.0, 5.0)).expect("PASTECLIP drags the clipboard");
    assert!(d.clipboard && d.handles.is_empty());
    assert!(d.matrix.apply(s.clipboard_base).near(Vec2::new(5.0, 5.0), 1e-9));
}

#[test]
fn scale_reference_typed_and_picked() {
    // Issue #17: SCALE ▸ Reference scales by new length / reference length.
    fn end(s: &Session) -> Vec2 {
        let e = s.doc().unwrap().model.iter().next().unwrap();
        let EntityKind::Line(l) = &e.kind else { panic!("expected a line") };
        l.b.xy()
    }
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [56, 0]]})).unwrap();
    // Typed lengths: 56 → 100.
    for t in ["scale", "all", "", "0,0", "r"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.current_prompt().unwrap().message, "Specify reference length");
    s.cmdline("56").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify new length");
    s.cmdline("100").unwrap();
    assert!(s.running.is_none());
    assert!(end(&s).near(Vec2::new(100.0, 0.0), 1e-9));
    // Reference from two points, a zero new length is rejected, new length picked from the base point.
    for t in ["scale", "all", "", "0,0", "r", "0,0", "100,0"] {
        s.cmdline(t).unwrap();
    }
    s.cmdline("0").unwrap();
    assert!(s.running.is_some());
    s.cmdline("0,25").unwrap();
    assert!(s.running.is_none());
    assert!(end(&s).near(Vec2::new(25.0, 0.0), 1e-9));
    // A zero reference length is rejected and asked again.
    for t in ["scale", "all", "", "0,0", "r", "0"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.current_prompt().unwrap().message, "Specify reference length");
    s.cmdline("25").unwrap();
    s.cmdline("50").unwrap();
    assert!(end(&s).near(Vec2::new(50.0, 0.0), 1e-9));
}

#[test]
fn scale_reference_points_and_copy() {
    fn line_ends(s: &Session) -> Vec<Vec2> {
        s.doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Line(l) => Some(l.b.xy()),
                _ => None,
            })
            .collect()
    }
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    // Reference 10 via two points, then Points option with two points of length 30 -> (30, 0).
    for t in ["scale", "all", "", "0,0", "r", "0,0", "10,0"] {
        s.cmdline(t).unwrap();
    }
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Specify new length");
    assert!(p.keywords.contains(&"Points".to_string()));
    assert!(p.keywords.contains(&"Copy".to_string()));
    s.cmdline("p").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify first point");
    s.cmdline("5,5").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify second point");
    s.cmdline("5,35").unwrap();
    assert!(s.running.is_none());
    assert!(line_ends(&s)[0].near(Vec2::new(30.0, 0.0), 1e-9));

    // Coinciding Points are rejected without leaving the second-point prompt; a valid point completes.
    for t in ["scale", "all", "", "0,0", "r", "30", "p", "5,5", "5,5"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_some());
    assert_eq!(s.current_prompt().unwrap().message, "Specify second point");
    s.cmdline("5,25").unwrap();
    assert!(s.running.is_none());
    assert!(line_ends(&s)[0].near(Vec2::new(20.0, 0.0), 1e-9));

    // Copy entered inside Reference mode before reference length keeps the original and adds a scaled copy.
    for t in ["scale", "all", "", "0,0", "r", "c", "20", "40"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none());
    let ends = line_ends(&s);
    assert_eq!(ends.len(), 2);
    assert!(ends.iter().any(|p| p.near(Vec2::new(20.0, 0.0), 1e-9)));
    assert!(ends.iter().any(|p| p.near(Vec2::new(40.0, 0.0), 1e-9)));

    // Copy entered at "Specify new length" combined with Points scales a copy.
    for t in ["scale", "l", "", "0,0", "r", "40", "c", "p", "0,0", "10,0"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none());
    let ends = line_ends(&s);
    assert_eq!(ends.len(), 3);
    assert!(ends.iter().any(|p| p.near(Vec2::new(10.0, 0.0), 1e-9)));
}

#[test]
fn hot_grip_scale_scales_heights_and_thickness() {
    let mut s = Session::new();
    let r = s.execute("text", &json!({"at": [10, 0], "height": 2.0, "text": "H"})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let h2 = s
        .doc_mut()
        .unwrap()
        .add(
            &cadcraft_doc::Space::Model,
            cadcraft_doc::Common::default(),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(10.0, 0.0, 5.0), b: cadcraft_geom::Vec3::new(15.0, 0.0, 8.0) }),
        )
        .unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            e.common.thickness = 3.0;
            if let EntityKind::Text(t) = &mut e.kind {
                t.insert.z = 5.0;
            }
        })
        .unwrap();
    s.set_selection(vec![h, h2]);
    s.start_grip_edit(&[(h, 0)]).unwrap();
    // STRETCH -> MOVE -> ROTATE -> SCALE
    for _ in 0..3 {
        s.input(Input::Enter).unwrap();
    }
    assert!(s.current_prompt().unwrap().message.contains("** SCALE **"));
    s.cmdline("2").unwrap();
    assert!(s.running.is_none());
    let e = s.doc().unwrap().entity(h).unwrap();
    assert_eq!(e.common.thickness, 6.0);
    let EntityKind::Text(t) = &e.kind else { panic!("expected text") };
    assert_eq!(t.height, 4.0);
    // Selected grip is the SCALE base point and must remain stationary in all three coordinates.
    assert!((t.insert.x - 10.0).abs() < 1e-9);
    assert!(t.insert.y.abs() < 1e-9);
    assert!((t.insert.z - 5.0).abs() < 1e-9);

    let EntityKind::Line(l) = &s.doc().unwrap().entity(h2).unwrap().kind else { panic!("expected line") };
    assert!((l.a.x - 10.0).abs() < 1e-9 && l.a.y.abs() < 1e-9 && (l.a.z - 5.0).abs() < 1e-9);
    assert!((l.b.x - 20.0).abs() < 1e-9 && l.b.y.abs() < 1e-9 && (l.b.z - 11.0).abs() < 1e-9);

    // JSON `grip.scale` using `index` also keeps the selected grip stationary in 3D.
    s.execute("grip.scale", &json!({"handles": [h.hex()], "index": 0, "factor": 0.5})).unwrap();
    let e = s.doc().unwrap().entity(h).unwrap();
    assert_eq!(e.common.thickness, 3.0);
    let EntityKind::Text(t) = &e.kind else { panic!("expected text") };
    assert_eq!(t.height, 2.0);
    assert!((t.insert.x - 10.0).abs() < 1e-9 && t.insert.y.abs() < 1e-9 && (t.insert.z - 5.0).abs() < 1e-9);
}

#[test]
fn scale_reference_preview_and_drag() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();

    // Plain SCALE preview and drag.
    for t in ["scale", "all", "", "0,0"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.preview(Vec2::new(2.0, 0.0)).len(), 2);
    let (d, extra) = s.drag(Vec2::new(2.0, 0.0)).unwrap();
    assert!(d.matrix.apply(Vec2::new(10.0, 0.0)).near(Vec2::new(20.0, 0.0), 1e-9));
    assert_eq!(extra.len(), 1);

    // Enter accepts default reference length 1.0, then drag/preview at new length, then Points option.
    for t in ["r", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.current_prompt().unwrap().message, "Specify new length");
    let (d, extra) = s.drag(Vec2::new(3.0, 0.0)).unwrap();
    assert!(d.matrix.apply(Vec2::new(10.0, 0.0)).near(Vec2::new(30.0, 0.0), 1e-9));
    assert!(matches!(&extra[0].kind, EntityKind::Line(l) if l.a.xy().near(Vec2::ZERO, 1e-9) && l.b.xy().near(Vec2::new(3.0, 0.0), 1e-9)));
    assert_eq!(s.preview(Vec2::new(3.0, 0.0)).len(), 2);

    s.cmdline("p").unwrap();
    assert!(s.drag(Vec2::new(5.0, 0.0)).is_none());
    assert!(s.preview(Vec2::new(5.0, 0.0)).is_empty());
    s.cmdline("5,5").unwrap();
    let (d, extra) = s.drag(Vec2::new(5.0, 7.0)).unwrap();
    assert!(d.matrix.apply(Vec2::new(10.0, 0.0)).near(Vec2::new(20.0, 0.0), 1e-9));
    assert!(matches!(&extra[0].kind, EntityKind::Line(l) if l.a.xy().near(Vec2::new(5.0, 5.0), 1e-9) && l.b.xy().near(Vec2::new(5.0, 7.0), 1e-9)));
    assert_eq!(s.preview(Vec2::new(5.0, 7.0)).len(), 2);
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn select_then_reference_cancel_and_previews() {
    fn line_end(s: &Session) -> Vec2 {
        let e = s.doc().unwrap().model.iter().next().unwrap();
        let EntityKind::Line(l) = &e.kind else { panic!("expected line") };
        l.b.xy()
    }
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();

    // Reference before length is given: no drag/preview; after first point, only rubber-band preview; Enter cancels.
    for t in ["scale", "all", "", "0,0", "r"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.drag(Vec2::new(5.0, 0.0)).is_none());
    assert!(s.preview(Vec2::new(5.0, 0.0)).is_empty());
    s.cmdline("0,0").unwrap();
    let pv = s.preview(Vec2::new(5.0, 0.0));
    assert_eq!(pv.len(), 1);
    assert!(matches!(&pv[0].kind, EntityKind::Line(l) if l.a.xy().near(Vec2::ZERO, 1e-9) && l.b.xy().near(Vec2::new(5.0, 0.0), 1e-9)));
    assert!(s.drag(Vec2::new(5.0, 0.0)).is_none());
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(line_end(&s).near(Vec2::new(10.0, 0.0), 1e-9));

    // COPY and ROTATE previews also emit transformed geometry plus rubber-band.
    for cmd in ["copy", "rotate"] {
        let mut s = Session::new();
        s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        for t in [cmd, "all", "", "0,0"] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(s.preview(Vec2::new(4.0, 3.0)).len(), 2);
        s.input(Input::Cancel).unwrap();
    }
}

#[test]
fn hot_grip_scale_and_reference_point_picks() {
    let mut s = Session::new();
    let rl = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let l = cadcraft_doc::Handle::parse_hex(rl["handles"][0].as_str().unwrap()).unwrap();
    let rt = s.execute("text", &json!({"at": [10, 0], "height": 2.0, "text": "H"})).unwrap();
    let t = cadcraft_doc::Handle::parse_hex(rt["handle"].as_str().unwrap()).unwrap();
    s.doc_mut().unwrap().modify_entity(t, |e| e.common.thickness = 3.0).unwrap();

    // Hot-grip SCALE: coincident point is rejected; valid point scales line, text height, and thickness.
    s.set_selection(vec![l, t]);
    s.start_grip_edit(&[(l, 0)]).unwrap();
    for _ in 0..3 {
        s.input(Input::Enter).unwrap();
    }
    s.cmdline("0,0").unwrap();
    assert!(s.running.is_some());
    s.cmdline("2,0").unwrap();
    assert!(s.running.is_none());
    let EntityKind::Line(ln) = &s.doc().unwrap().entity(l).unwrap().kind else { panic!("expected line") };
    assert!(ln.b.xy().near(Vec2::new(20.0, 0.0), 1e-9));
    let te = s.doc().unwrap().entity(t).unwrap();
    assert_eq!(te.common.thickness, 6.0);
    let EntityKind::Text(tx) = &te.kind else { panic!("expected text") };
    assert_eq!(tx.height, 4.0);

    // Hot-grip SCALE Reference: zero new length point is rejected; valid point scales back by 0.5.
    s.set_selection(vec![l, t]);
    s.start_grip_edit(&[(l, 0)]).unwrap();
    for _ in 0..3 {
        s.input(Input::Enter).unwrap();
    }
    for cmd in ["r", "20", "0,0"] {
        s.cmdline(cmd).unwrap();
    }
    assert!(s.running.is_some());
    s.cmdline("10,0").unwrap();
    assert!(s.running.is_none());
    let EntityKind::Line(ln) = &s.doc().unwrap().entity(l).unwrap().kind else { panic!("expected line") };
    assert!(ln.b.xy().near(Vec2::new(10.0, 0.0), 1e-9));
    let te = s.doc().unwrap().entity(t).unwrap();
    assert_eq!(te.common.thickness, 3.0);
    let EntityKind::Text(tx) = &te.kind else { panic!("expected text") };
    assert_eq!(tx.height, 2.0);

    // Hot-grip ROTATE Reference with picked new-angle point.
    s.set_selection(vec![l]);
    s.start_grip_edit(&[(l, 0)]).unwrap();
    for _ in 0..2 {
        s.input(Input::Enter).unwrap();
    }
    for cmd in ["r", "0", "0,10"] {
        s.cmdline(cmd).unwrap();
    }
    assert!(s.running.is_none());
    let EntityKind::Line(ln) = &s.doc().unwrap().entity(l).unwrap().kind else { panic!("expected line") };
    assert!(ln.b.xy().near(Vec2::new(0.0, 10.0), 1e-9));

    // Hot-grip MIRROR with coincident point is rejected; eXit ends cleanly.
    s.set_selection(vec![l]);
    s.start_grip_edit(&[(l, 0)]).unwrap();
    for _ in 0..4 {
        s.input(Input::Enter).unwrap();
    }
    s.cmdline("0,0").unwrap();
    assert!(s.running.is_some());
    s.cmdline("x").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn layers_and_properties() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "Walls", "color": "red", "current": true})).unwrap();
    let c = s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    assert_eq!(s.doc().unwrap().entity(h).unwrap().common.layer, "Walls");
    assert!(s.execute("layer.set", &json!({"name": "Walls", "frozen": true})).is_err());
    s.execute("properties.set", &json!({"handles": [h.hex()], "color": 3, "radius": 4})).unwrap();
    let e = s.doc().unwrap().entity(h).unwrap();
    assert_eq!(e.common.color, cadcraft_color::Color::Index(3));
    assert!(matches!(&e.kind, EntityKind::Circle(c) if c.radius == 4.0));
    assert!(s.execute("layer.new", &json!({"name": "bad/name"})).is_err());
}

#[test]
fn properties_set_transparency() {
    use cadcraft_doc::Transparency;
    // Issue #132: `properties.set` used to ignore `transparency`.
    let mut s = Session::new();
    let r = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h = r["handles"][0].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    let tr = |s: &Session| s.doc().unwrap().entity(hh).unwrap().common.transparency;
    for (v, want) in [
        (json!(50), Transparency::Percent(50)),
        (json!("ByBlock"), Transparency::ByBlock),
        (json!("25%"), Transparency::Percent(25)),
        (json!(0), Transparency::Percent(0)),
        (json!("bylayer"), Transparency::ByLayer),
        (json!(90), Transparency::Percent(90)),
    ] {
        s.execute("properties.set", &json!({"handles": [h], "transparency": v})).unwrap();
        assert_eq!(tr(&s), want, "{v}");
    }
    // Out of range or not a transparency: an error, and the entity is unchanged.
    for v in [json!(91), json!(-1), json!("NaN"), json!("inf"), json!("half"), json!(null), json!([50])] {
        assert!(s.execute("properties.set", &json!({"handles": [h], "transparency": v})).is_err(), "{v}");
        assert_eq!(tr(&s), Transparency::Percent(90), "{v}");
    }
    // `properties` and `drawing.inspect` report it in the form `properties.set` takes.
    let p = s.execute("properties", &json!({"handles": [h]})).unwrap();
    assert_eq!(p["objects"][0]["transparency"], json!(90));
    s.execute("properties.set", &json!({"handles": [h], "transparency": "ByBlock"})).unwrap();
    let i = s.execute("drawing.inspect", &json!({"entities": true})).unwrap();
    assert_eq!(i["entities"][0]["transparency"], json!("ByBlock"));
}

#[test]
fn properties_set_thickness() {
    // Issue #1722: `properties.set` used to ignore `thickness` while still reporting a change.
    let mut s = Session::new();
    let r = s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    let th = |s: &Session| s.doc().unwrap().entity(hh).unwrap().common.thickness;
    s.execute("properties.set", &json!({"handles": [h], "thickness": 8})).unwrap();
    assert_eq!(th(&s), 8.0);
    let p = s.execute("properties", &json!({"handles": [h]})).unwrap();
    assert_eq!(p["objects"][0]["thickness"], json!(8.0));
    assert!(s.execute("properties.set", &json!({"handles": [h], "thickness": "thick"})).is_err());
    assert_eq!(th(&s), 8.0);
}

#[test]
fn zoom_extents_fits_drawing() {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 500.0);
    s.execute("line", &json!({"points": [[0, 0], [100, 10]]})).unwrap();
    s.execute("zoom.extents", &json!({})).unwrap();
    let v = s.state().unwrap().view();
    assert!((v.center.x - 50.0).abs() < 1e-9);
    assert!(v.height >= 50.0);
}

#[test]
fn setvar_point_variables_take_point_objects() {
    let mut s = Session::new();
    for name in ["SNAPBASE", "LIMMIN", "LIMMAX", "INSBASE"] {
        // GETVAR's own value (an object with z) writes back, and an {x, y} object equals the array form.
        let got = sysvars::get(&s, name).unwrap();
        s.execute("setvar", &json!({"name": name, "value": got})).unwrap();
        s.execute("setvar", &json!({"name": name, "value": {"x": 5, "y": 7}})).unwrap();
        assert_eq!(sysvars::get(&s, name), Some(json!({"x": 5.0, "y": 7.0, "z": 0.0})), "{name}");
        assert!(s.execute("setvar", &json!({"name": name, "value": {"x": "a", "y": 1}})).is_err());
    }
}

#[test]
fn sysvars_roundtrip() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "osmode", "value": 7})).unwrap();
    assert_eq!(s.settings.osmode, 7);
    s.execute("setvar", &json!({"name": "LTSCALE", "value": 2.5})).unwrap();
    assert_eq!(s.doc().unwrap().header.f64("LTSCALE", 0.0), 2.5);
    assert!(s.execute("setvar", &json!({"name": "ORTHOMODE", "value": "x"})).is_err());
    assert_eq!(sysvars::get(&s, "orthomode"), Some(json!(0)));
    // FONTALT is a process-wide font setting, not a drawing header variable.
    let r = s.execute("setvar", &json!({"name": "FONTALT", "value": "no-such-font-130"})).unwrap();
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("no-such-font-130")), "a font that isn't found is reported: {r}");
    for line in ["SETVAR", "FONTALT", "/no/such/folder/no-such-font-130.ttc"] {
        s.cmdline(line).unwrap();
    }
    assert!(s.log.iter().any(|l| l.contains("/no/such/folder/no-such-font-130.ttc was not found")), "{:?}", s.log);
    s.execute("setvar", &json!({"name": "FONTALT", "value": "no-such-font-130"})).unwrap();
    assert_eq!(sysvars::get(&s, "fontalt"), Some(json!("no-such-font-130")));
    assert!(s.doc().unwrap().header.get("FONTALT").is_none());
    assert!(s.execute("setvar", &json!({"name": "FONTALT", "value": 3})).is_err());
    let roots = crate::file_access::AutomationRoots::new(Some(&std::env::temp_dir()), None).unwrap();
    crate::file_access::confine(roots.as_ref(), || {
        let r = s.execute("setvar", &json!({"name": "FONTALT", "value": "missing-under-roots.ttf"})).unwrap();
        assert!(r.get("warnings").is_none(), "{r}");
        for line in ["SETVAR", "FONTALT", "missing-under-roots-2.ttf"] {
            s.cmdline(line).unwrap();
        }
        assert_eq!(sysvars::get(&s, "FONTALT"), Some(json!("missing-under-roots-2.ttf")));
        assert!(!s.log.iter().any(|l| l.contains("missing-under-roots-2.ttf was not found")));
    });
    let r = s.execute("setvar", &json!({"name": "FONTALT", "value": "."})).unwrap();
    assert!(r.get("warnings").is_none(), "cleared, nothing is missing: {r}");
    assert_eq!(sysvars::get(&s, "FONTALT"), Some(json!("")));
}

#[test]
fn setvar_clayer_keeps_numeric_layer_name() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "10"})).unwrap();
    s.execute("setvar", &json!({"name": "CLAYER", "value": "10"})).unwrap();
    assert_eq!(sysvars::get(&s, "CLAYER"), Some(json!("10")));
    let c = s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    assert_eq!(s.doc().unwrap().entity(h).unwrap().common.layer, "10");
    s.execute("setvar", &json!({"name": "CLAYER", "value": "0"})).unwrap();
    assert_eq!(sysvars::get(&s, "CLAYER"), Some(json!("0")));
    // Typed at the command line too.
    s.cmdline("SETVAR CLAYER 10").unwrap();
    assert!(s.running.is_none());
    assert_eq!(sysvars::get(&s, "CLAYER"), Some(json!("10")));
    // Numeric variables still parse typed text.
    s.execute("setvar", &json!({"name": "LUNITS", "value": "3"})).unwrap();
    assert_eq!(sysvars::get(&s, "LUNITS"), Some(json!(3)));
}

#[test]
fn setvar_at_command_line() {
    let mut s = Session::new();
    // One line, as typed in issue #30: Space separates the inputs.
    s.cmdline("SETVAR LUNITS 4").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().header.i64("LUNITS", 0), 4);
    // Step by step, offering the current value as the default.
    s.cmdline("setvar").unwrap();
    s.cmdline("luprec").unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("4"));
    s.cmdline("2").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().header.i64("LUPREC", 0), 2);
    // Enter keeps the value.
    s.cmdline("set osmode").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    // A value of the wrong type re-prompts and changes nothing.
    s.cmdline("SETVAR LUNITS abc").unwrap();
    assert!(s.running.is_some());
    assert_eq!(s.doc().unwrap().header.i64("LUNITS", 0), 4);
    s.cancel();
    // Unknown and read-only names end the command without creating or changing anything.
    s.cmdline("SETVAR NOSUCHVAR 1").unwrap();
    assert!(sysvars::get(&s, "NOSUCHVAR").is_none());
    s.cmdline("SETVAR DWGNAME").unwrap();
    assert!(s.running.is_none());
    assert!(s.execute("setvar", &json!({"name": "dbmod", "value": 0})).is_err());
    // `?` lists the variables.
    s.cmdline("SETVAR ?").unwrap();
    assert!(s.running.is_none());
}

/// #3273: GETVAR at the command line asks for a name and echoes its value, without changing it;
/// it said only that `name` was required.
#[test]
fn getvar_at_command_line() {
    let mut s = Session::new();
    let dimscale = sysvars::get(&s, "DIMSCALE").unwrap();
    // One line, as typed in the issue.
    s.cmdline("GETVAR DIMSCALE").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.last().is_some_and(|l| l.starts_with("DIMSCALE = ")), "{:?}", s.log.last());
    assert_eq!(sysvars::get(&s, "DIMSCALE").unwrap(), dimscale, "reading changes nothing");
    // Step by step, in any case.
    s.cmdline("getvar").unwrap();
    assert!(s.running.is_some());
    s.cmdline("lunits").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.last().is_some_and(|l| l.starts_with("LUNITS = ")), "{:?}", s.log.last());
    // An unknown name says so, and Enter ends it.
    s.cmdline("GETVAR NOSUCHVAR").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("Unknown variable NOSUCHVAR. Type SETVAR ? to list variables."));
    s.cmdline("getvar").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    // The command an agent runs is unchanged.
    assert_eq!(s.execute("getvar", &json!({"name": "dimscale"})).unwrap(), json!({"name": "DIMSCALE", "value": dimscale}));
}

#[test]
fn setvar_keeps_header_types() {
    let mut s = Session::new();
    assert!(s.execute("setvar", &json!({"name": "LUNITS", "value": "x"})).is_err());
    assert!(s.execute("setvar", &json!({"name": "LUNITS", "value": 2.5})).is_err());
    s.execute("setvar", &json!({"name": "LUNITS", "value": 3.0})).unwrap();
    assert_eq!(s.doc().unwrap().header.get("LUNITS"), Some(&cadcraft_doc::HVal::Int(3)));
    assert!(s.execute("setvar", &json!({"name": "LTSCALE", "value": "big"})).is_err());
    assert_eq!(s.doc().unwrap().header.f64("LTSCALE", 0.0), 1.0);
}

#[test]
fn setvar_rejects_out_of_range_units() {
    let mut s = Session::new();
    for (name, v) in [("LUPREC", 100), ("LUNITS", 9), ("LUNITS", 0), ("AUPREC", -5), ("AUNITS", 5)] {
        assert!(s.execute("setvar", &json!({"name": name, "value": v})).is_err(), "{name} {v}");
    }
    s.execute("setvar", &json!({"name": "LUPREC", "value": 8})).unwrap();
    assert_eq!(s.doc().unwrap().header.i64("LUPREC", 0), 8);
    assert_ne!(s.doc().unwrap().header.i64("LUNITS", 2), 9);
}

#[test]
fn setvar_rejects_out_of_range_osmode() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "OSMODE", "value": 4133})).unwrap();
    for v in [4294967296u64, 65536, 32768] {
        assert!(s.execute("setvar", &json!({"name": "OSMODE", "value": v})).is_err(), "{v}");
        assert_eq!(sysvars::get(&s, "OSMODE"), Some(json!(4133)), "{v}");
    }
    s.execute("setvar", &json!({"name": "OSMODE", "value": 0x7fff})).unwrap();
    assert_eq!(sysvars::get(&s, "OSMODE"), Some(json!(0x7fff)));
}

#[test]
fn dynamic_input_pointer_settings() {
    let mut s = Session::new();
    assert_eq!(sysvars::get(&s, "DYNPIFORMAT"), Some(json!(0)));
    assert_eq!(sysvars::get(&s, "dynpicoords"), Some(json!(0)));
    s.execute("setvar", &json!({"name": "dynpiformat", "value": 1})).unwrap();
    s.execute("setvar", &json!({"name": "DYNPICOORDS", "value": 1})).unwrap();
    assert!(s.settings.dynpi_cartesian && s.settings.dynpi_absolute);
    assert!(s.execute("setvar", &json!({"name": "DYNPIFORMAT", "value": "x"})).is_err());
}

#[test]
fn script_runs_commands() {
    let mut s = Session::new();
    s.script("LINE 0,0 10,0 10,10\n\nCIRCLE 5,5 2\nTEXT 0,-2 0.5 0 Hello world\n").unwrap();
    assert_eq!(kinds(&s), vec!["Line", "Line", "Circle", "Text"]);
    let t = s.doc().unwrap().model.last().unwrap();
    assert!(matches!(&t.kind, EntityKind::Text(t) if t.value == "Hello world"));
}

#[test]
fn scripts_allow_one_leading_utf8_bom() {
    for text in ["\u{feff}LINE 0,0 10,10\n\n", "\u{feff}; first comment\r\nLINE 0,0 10,10\r\n\r\n"] {
        let mut s = Session::new();
        s.script(text).unwrap();
        assert_eq!(kinds(&s), vec!["Line"]);
    }
}

/// Runs `text` with [`Session::script_report`]: the kinds drawn and the lines that failed.
fn report(text: &str) -> (Session, Vec<&'static str>, Vec<(usize, String)>) {
    let mut s = Session::new();
    let failures = s.script_report(text).failures.into_iter().map(|(n, e)| (n, e.to_string())).collect();
    let drawn = kinds(&s);
    assert!(!s.prompting() && !s.lisp_running(), "nothing is left waiting for input");
    (s, drawn, failures)
}

/// The numbers of the lines that failed.
fn lines(failures: &[(usize, String)]) -> Vec<usize> {
    failures.iter().map(|(n, _)| *n).collect()
}

#[test]
fn script_report_keeps_the_lines_that_are_fine() {
    // A blank line is Enter: it ends the LINE, and the unknown command on line 3 fails on its own.
    let mut s = Session::new();
    let f = s.script_report("LINE 0,0 10,0\n\nNOT_A_COMMAND\nCIRCLE 5,5 2\n").failures;
    assert_eq!(kinds(&s), vec!["Line", "Circle"], "the drawing survives the bad line");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].0, 3, "the position is the line in the script, counted with the blank separator");
    assert!(matches!(&f[0].1, EngineError::UnknownCommand(c) if c == "NOT_A_COMMAND"));
}

#[test]
fn script_report_is_empty_when_everything_runs() {
    let (_, drawn, f) = report("\u{feff}; a comment\r\nLINE 0,0 10,0\r\n\r\nCIRCLE 5,5 2\r\n");
    assert_eq!(drawn, vec!["Line", "Circle"]);
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn script_report_ends_a_command_that_rejected_its_input() {
    // `abc` is no radius: line 1 fails and CIRCLE ends with it, so line 2 starts a fresh LINE
    // instead of being read as CIRCLE's radius (#1528 review).
    let (_, drawn, f) = report("CIRCLE 5,5 abc\nLINE 0,0 10,0\n\n");
    assert_eq!(drawn, vec!["Line"], "the line, and no circle");
    assert_eq!(lines(&f), vec![1], "{f:?}");
}

#[test]
fn script_report_ends_a_lisp_routine_whose_prompt_refused_the_answer() {
    let (_, drawn, f) = report("(getreal)\nabc\nLINE 0,0 10,0\n\n");
    assert_eq!(drawn, vec!["Line"], "the line is no answer to getreal");
    assert_eq!(lines(&f), vec![2], "{f:?}");
}

/// Whatever refuses the answer, a line that a prompt doesn't take fails and the next line is none of
/// its business: a command that only says so, one that ignores the word, a selection mode, a point
/// modifier, a LISP value, a pick that finds nothing.
#[test]
fn script_report_fails_the_line_whose_answer_is_refused() {
    let square = "LINE 0,0 10,0\n\n";
    for (bad, why) in [
        ("SETVAR LUNITS abc", "invalid value for LUNITS"),
        ("ERASE abc", "*Invalid selection*"),
        ("ERASE W abc", "Invalid point."),
        ("ERASE W 0,0 abc", "Invalid point."),
        ("ERASE G nosuch", "No group named \"nosuch\"."),
        ("LINE FROM abc", "Invalid point."),
        ("LINE M2P 0,0 abc", "Invalid point."),
        ("CIRCLE 0,0 (quote (1))", "Invalid input: (1)"),
        ("CIRCLE 0,0 (car 1)", "; error: "),
        ("LINE 5,5 'ZOOM 'PAN", "A transparent command is already in progress."),
        ("FILLET 50,50", "*Invalid selection*"),
        ("DIMRADIUS 5,0", "Object selected is not a circle or arc."),
        ("TEXTFIT 5,0", "Object selected is not single-line text."),
        ("SCALE L  0,0 1e308", "the result is too large"),
        ("-HATCH 50,50", "Valid hatch boundary not found."),
        ("BREAK abc", "abc"),
        ("LENGTHEN 50,50", "*Invalid selection*"),
    ] {
        let (s, drawn, f) = report(&format!("{square}{bad}\nCIRCLE 5,5 2\n"));
        assert_eq!(drawn, vec!["Line", "Circle"], "{bad}: {f:?}");
        assert_eq!(lines(&f), vec![3], "{bad}: {f:?}");
        assert!(f[0].1.contains(why), "{bad}: {f:?}");
        assert_eq!(s.doc().unwrap().header.i64("LUNITS", 2), 2);
    }
}

/// Answers a prompt takes are none refused although it comes back unchanged: a list, a switch, a
/// selection that grows or shrinks, one of several picks, the lines of a text.
#[test]
fn script_report_takes_answers_that_leave_the_prompt_as_it_was() {
    let squares = "RECTANG 0,0 10,10\nRECTANG 20,0 30,10\n";
    for (script, kinds) in [
        ("ERASE L ALL U R L A L\n\n", 0..=2),
        ("-HATCH 5,5 25,5\n\n", 3..=4),
        ("SCALE ALL  0,0 C 2\n", 4..=4),
        ("-LAYER ? *\n\n", 2..=2),
        ("MLINE ST ?\n\n\n", 2..=2),
        ("MTEXT 0,0 5,5 one\ntwo\ntwo\n\n", 3..=3),
    ] {
        let (_, drawn, f) = report(&format!("{squares}{script}"));
        assert!(f.is_empty(), "{script}: {f:?}");
        assert!(kinds.contains(&drawn.len()), "{script}: {drawn:?}");
    }
}

/// A point or an Enter that -ATTDEF refuses fails its line too: a second endpoint on the first, and
/// Enter at the start point with no definition to align below.
#[test]
fn script_report_fails_a_refused_point_or_enter() {
    let asked = "-ATTDEF\n\nT\n\n\n";
    for (bad, line, why) in [("\n", 6, "No previous attribute definition"), ("J\nA\n0,0\n0,0\n", 9, "The second endpoint must differ")] {
        let (_, drawn, f) = report(&format!("{asked}{bad}CIRCLE 5,5 2\n"));
        assert_eq!(drawn, vec!["Circle"], "{bad:?}: {f:?}");
        assert_eq!(lines(&f), vec![line], "{bad:?}: {f:?}");
        assert!(f[0].1.contains(why), "{bad:?}: {f:?}");
    }
}

/// The blank lines that would have ended the failed command don't repeat it, however many there
/// are and with a comment between them: the next line would be read as the repeated command's input.
#[test]
fn script_report_skips_every_blank_line_after_a_failed_line() {
    for blank in ["\n", "\n\n", "\n \n\n", "\n; a comment\n\n"] {
        let (_, drawn, f) = report(&format!("CIRCLE 5,5 abc\n{blank}LINE 0,0 10,0\n\n"));
        assert_eq!(drawn, vec!["Line"], "{blank:?}: the line, and no circle");
        assert_eq!(lines(&f), vec![1], "{blank:?}: {f:?}");
    }
    // Once a line ran, a blank line is Enter again: it repeats CIRCLE.
    let (_, drawn, f) = report("NOT_A_COMMAND\n\nCIRCLE 5,5 2\n\n7,7 1\n");
    assert_eq!(drawn, vec!["Circle", "Circle"]);
    assert_eq!(lines(&f), vec![1], "{f:?}");
}

/// With one answer per line, the answers after the one that failed are not run as commands: `U`
/// would undo the circle before it, `C` start another, `E` and `ALL` erase everything (#1528).
#[test]
fn script_report_skips_the_other_answers_of_a_failed_command() {
    let circle = "CIRCLE 0,0 1\n";
    for (script, drawn, failed, skipped) in [
        ("LINE\n10,0\n20;0\nU\n20,0\n\n", vec!["Circle"], 4, vec![5, 6]),
        ("PLINE\n0,0\n10;0\n10,10\nC\nCIRCLE 50,50 5\n", vec!["Circle", "Circle"], 4, vec![5, 6]),
        ("TEXT 0,0 abc\nE\nALL\n\nLINE 0,0 10,0\n\n", vec!["Circle", "Line"], 2, vec![3, 4]),
        // The same for a command whose name is wrong, and a LISP routine's answers.
        ("LIEN\n0,0\nU\n\nLINE 0,0 10,0\n\n", vec!["Circle", "Line"], 2, vec![3, 4]),
        ("(progn (getreal) (getstring))\nabc\nU\n\n", vec!["Circle"], 3, vec![4]),
        // An alias with a point, or a name alone, can be an option.
        ("ARC\n0,0\nabc\nC 5,5\nCLOSE\nLINE 0,0 10,0\n\n", vec!["Circle", "Line"], 4, vec![5, 6]),
    ] {
        let mut s = Session::new();
        let r = s.script_report(&format!("{circle}{script}"));
        assert_eq!(kinds(&s), drawn, "{script}: {r:?}");
        assert_eq!(r.failures.iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![failed], "{script}: {r:?}");
        assert_eq!(r.skipped, skipped, "{script}: {r:?}");
    }
}

/// A call with JSON parameters asks nothing, so the line after one that fails is run, and such a
/// call is no answer to another command.
#[test]
fn script_report_goes_on_right_after_a_failed_json_call() {
    let r = |text: &str| {
        let mut s = Session::new();
        let r = s.script_report(text);
        (kinds(&s), r.failures.iter().map(|(n, _)| *n).collect::<Vec<_>>(), r.skipped)
    };
    assert_eq!(r("circle {\"center\": 1}\nC 5,5 2\n"), (vec!["Circle"], vec![1], vec![]));
    let circle = "circle {\"center\": [5, 5], \"radius\": 2}\n";
    assert_eq!(r(&format!("CIRCLE 5,5 abc\n{circle}")), (vec!["Circle"], vec![1], vec![]));
}

/// Enter at LINE's or ARC's first point with nothing to continue ends the command: its line fails,
/// so the points after it are not run.
#[test]
fn script_report_fails_a_line_with_nothing_to_continue() {
    for name in ["LINE", "ARC"] {
        let (_, drawn, f) = report(&format!("{name}\n\nCIRCLE 5,5 2\n"));
        assert_eq!(drawn, vec!["Circle"], "{name}: {f:?}");
        assert_eq!(lines(&f), vec![2], "{name}: {f:?}");
        assert!(f[0].1.contains("No line or arc to continue"), "{name}: {f:?}");
    }
}

#[test]
fn script_report_reports_an_unfinished_last_command() {
    let (_, drawn, f) = report("LINE 0,0 10,0\n\nCIRCLE 5,5\n");
    assert_eq!(drawn, vec!["Line"], "everything else is kept");
    assert_eq!(lines(&f), vec![3], "the line the unfinished command started on: {f:?}");
    assert!(f[0].1.contains("CIRCLE"), "{f:?}");
    // It can start on the line that ends the command before it.
    let (_, drawn, f) = report("CIRCLE 5,5\n2 CIRCLE 8,8\n");
    assert_eq!(drawn, vec!["Circle"]);
    assert_eq!(lines(&f), vec![2], "{f:?}");
    // TEXT keeps the height it was given as TEXTSIZE, and has no text yet.
    let (_, drawn, f) = report("LINE 0,0 10,0\n\nTEXT 0,0 2.5\n");
    assert_eq!(drawn, vec!["Line"]);
    assert_eq!(lines(&f), vec![3], "{f:?}");
    assert!(f[0].1.contains("TEXT"), "{f:?}");
}

/// A transparent command has a line of its own, and the command it interrupts keeps its own.
#[test]
fn script_report_names_the_line_of_a_transparent_command() {
    let (_, drawn, f) = report("LINE 0,0 10,0\n'ZOOM\n");
    assert_eq!(drawn, vec!["Line"], "the segment was drawn");
    assert_eq!(lines(&f), vec![2], "{f:?}");
    assert!(f[0].1.contains("ZOOM"), "{f:?}");
    let (_, _, f) = report("CIRCLE 0,0\n'ZOOM\n");
    assert_eq!(lines(&f), vec![1, 2], "both wait, each on its line: {f:?}");
    // ZOOM ended: CIRCLE still waits since line 1.
    let (_, _, f) = report("CIRCLE 0,0\n'ZOOM E\n");
    assert_eq!(lines(&f), vec![1], "{f:?}");
    assert!(f[0].1.contains("CIRCLE"), "{f:?}");
}

/// A LISP routine waits for its answer with no command running, or in a command it paused.
#[test]
fn script_report_reports_a_lisp_routine_still_waiting_at_the_end() {
    for waits in ["(getpoint)", "(progn (getreal \"Width: \") (command \"circle\" \"0,0\" 1))", "(command \"circle\" \"0,0\" pause)"] {
        let (_, drawn, f) = report(&format!("LINE 0,0 10,0\n\n{waits}\n"));
        assert_eq!(drawn, vec!["Line"], "{waits}");
        assert_eq!(lines(&f), vec![3], "{waits}: {f:?}");
        assert!(f[0].1.contains("LISP"), "{waits}: {f:?}");
    }
    // Its first answer came; the routine is still the one line 1 started.
    let (_, drawn, f) = report("(progn (getpoint) (command \"circle\" \"0,0\" 1) (getpoint))\n1,1\n");
    assert_eq!(drawn, vec!["Circle"], "what the routine drew is kept");
    assert_eq!(lines(&f), vec![1], "{f:?}");
    // The answer ended the routine, and the rest of its line started what waits now.
    for next in ["CIRCLE 0,0", "(getreal)"] {
        let (_, _, f) = report(&format!("(getreal)\n1 {next}\n"));
        assert_eq!(lines(&f), vec![2], "{next}: {f:?}");
    }
}

#[test]
fn script_report_ends_an_open_line_at_the_end_of_the_script() {
    // LINE without a closing blank line has drawn its segments: the end of the script ends it.
    let (_, drawn, f) = report("LINE 0,0 10,0 10,10");
    assert_eq!(drawn, vec!["Line", "Line"]);
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn command_line_still_reprompts_after_bad_input() {
    // Typed at the command line, a bad radius asks again; only a reporting script ends the
    // command, and only while it runs.
    let (mut s, ..) = report("CIRCLE 5,5 abc\n");
    s.cmdline("CIRCLE 5,5 abc").unwrap();
    assert!(s.running.is_some(), "still asking for the radius");
    s.cmdline("2").unwrap();
    assert_eq!(kinds(&s), vec!["Circle"]);
}

#[test]
fn script_splits_line_at_keyword_prompt() {
    let mut s = Session::new();
    s.script("POLYGON 6 200,20 I 15").unwrap();
    assert_eq!(kinds(&s), vec!["Polyline"]);
}

#[test]
fn enter_repeats_last_command() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 1").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    s.cmdline("5,5 1").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 2);
}

#[test]
fn cancel_keeps_partial_line_as_one_undo() {
    let mut s = Session::new();
    s.cmdline("line 0,0 1,0 2,0").unwrap();
    s.cancel();
    assert_eq!(s.doc().unwrap().model.len(), 2);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 0);
}

#[test]
fn an_edit_in_another_drawing_does_not_take_the_running_command() {
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    s.cmdline("line 0,0 10,0").unwrap();
    assert!(s.running.is_some());
    s.docs.push(DocState::new(cadcraft_doc::Drawing::new_metric(), "other", None));
    s.active = 1;
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    assert_eq!(s.docs[1].undo.len(), 1, "only the line drawn in this drawing");
    assert!(s.docs[1].undo[0].doc.model.is_empty(), "not the first drawing's circle");
    assert!(s.running.as_ref().unwrap().before.model.iter().any(|e| e.kind.type_name() == "Circle"));
    s.cancel();
    assert!(s.running.is_none());
    assert!(s.docs[1].undo.iter().all(|snap| snap.doc.model.iter().all(|e| e.kind.type_name() != "Circle")));
    s.active = 0;
    assert_eq!(s.undo().unwrap().as_deref(), Some("Line"));
    assert_eq!(kinds(&s), vec!["Circle"]);
}

#[test]
fn every_interactive_command_starts_and_cancels() {
    for c in command_specs().iter().filter(|c| c.interactive.is_some()) {
        let mut s = Session::new();
        if c.id == "vertexedit" {
            s.execute("line", &json!({"points":[[0,0],[5,0]]})).unwrap();
            let handle = s.doc().unwrap().model.last().unwrap().handle;
            s.set_selection(vec![handle]);
        }
        if (c.enabled)(&s).is_err() {
            // Unavailable in a new drawing (e.g. pasting with an empty clipboard): refused.
            assert!(s.start(c.id).is_err() && s.running.is_none(), "{}", c.id);
            continue;
        }
        s.start(c.id).unwrap();
        let _ = s.prompt_text();
        let _ = s.preview(Vec2::new(1.0, 1.0));
        s.input(Input::Point(Vec2::new(1.0, 2.0))).unwrap();
        let _ = s.preview(Vec2::new(3.0, 1.0));
        s.cancel();
        assert!(s.running.is_none(), "{} still running", c.id);
    }
}

#[test]
fn sample_drawing_builds() {
    let d = sample::bracket();
    assert!(d.model.len() > 30);
    let l = cadcraft_render::build(&d, &cadcraft_doc::Space::Model, &cadcraft_render::Options::default());
    assert!(l.prims.len() > 100);
}

#[test]
fn count_from_the_menu_shows_its_result() {
    let mut s = Session::new();
    s.cmdline("count").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("No block references in model space."));
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.cmdline("block Valve 0,0").unwrap();
    s.cmdline("insert Valve 10,0 1 1 0").unwrap();
    s.cmdline("count").unwrap();
    s.cmdline("").unwrap();
    let n = s.log.len();
    assert_eq!(&s.log[n - 3..], ["Block references in model space:", "  Valve: 2", "  Total: 2"]);
    let r = s.execute("count", &json!({"block": "Valve"})).unwrap();
    assert_eq!((r["count"].as_u64(), r["message"].as_str()), (Some(2), Some("Block Valve: 2 in model space.")));
}

#[test]
fn osnap_toggle() {
    let mut s = Session::new();
    s.execute("osnap", &json!({"modes": ["end", "mid", "cen"]})).unwrap();
    assert_eq!(s.settings.osmode, 7);
    s.execute("osnap", &json!({"on": false})).unwrap();
    assert!(s.settings.osmode & snap::mode::OFF != 0);
}

#[test]
fn dimlinear_interactive_and_continue() {
    let mut s = Session::new();
    s.cmdline("dimlinear 0,0 10,0 5,2").unwrap();
    assert!(s.running.is_none());
    s.cmdline("dimcontinue 25,0").unwrap();
    s.cmdline("").unwrap();
    let dims: Vec<_> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.clone()) } else { None }).collect();
    assert_eq!(dims.len(), 2);
    assert!(dims[1].p13.xy().near(Vec2::new(10.0, 0.0), 1e-9));
    assert!(dims[1].p14.xy().near(Vec2::new(25.0, 0.0), 1e-9));
    assert!(s.log.iter().any(|l| l.contains("Dimension text = 10.0000")));
}

#[test]
fn dim_auto_vertical_and_radius() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [3, 8], "at": [6, 4]})).unwrap();
    let c = s.execute("circle", &json!({"center": [20, 0], "radius": 2})).unwrap();
    s.execute("dimradius", &json!({"handle": c["handle"], "at": [23, 1]})).unwrap();
    let d = s.doc().unwrap();
    let kinds: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.kind) } else { None }).collect();
    assert!(matches!(kinds[0], cadcraft_doc::DimKind::Linear { rotation } if (rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12));
    assert!(matches!(kinds[1], cadcraft_doc::DimKind::Radius));
}

#[test]
fn area_of_hatch_excludes_island() {
    let mut s = Session::new();
    s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[4, 4], [6, 4], [6, 6], [4, 6]], "closed": true})).unwrap();
    s.execute("hatch", &json!({"points": [[1, 1]], "pattern": "SOLID"})).unwrap();
    let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(_) = &e.kind { Some(e.handle) } else { None }).unwrap();
    let r = s.execute("area", &json!({"handle": h.hex()})).unwrap();
    assert!((r["area"].as_f64().unwrap() - 96.0).abs() < 1e-6);
    assert!((r["perimeter"].as_f64().unwrap() - 48.0).abs() < 1e-6);
    // A loop nested inside the island is filled again: 100 - 36 + 4.
    let mut s = Session::new();
    s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[2, 2], [8, 2], [8, 8], [2, 8]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[4, 4], [6, 4], [6, 6], [4, 6]], "closed": true})).unwrap();
    s.execute("hatch", &json!({"points": [[1, 1]], "pattern": "SOLID"})).unwrap();
    let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(_) = &e.kind { Some(e.handle) } else { None }).unwrap();
    let r = s.execute("area", &json!({"handle": h.hex()})).unwrap();
    assert!((r["area"].as_f64().unwrap() - 68.0).abs() < 1e-6);
}

/// #4350: loops that share an edge, or part of one, are added or subtracted by what they enclose.
#[test]
fn area_of_hatch_whose_loops_share_an_edge() {
    let square = [[0, 0], [10, 0], [10, 10], [0, 10]];
    let cases = [
        ("island on the top edge", square, [[2, 10], [8, 10], [8, 8], [2, 8]], 88.0),
        ("the outer loop starts on the shared edge", [[10, 10], [0, 10], [0, 0], [10, 0]], [[2, 10], [8, 10], [8, 8], [2, 8]], 88.0),
        ("a rectangle beside the bottom edge", square, [[2, 0], [8, 0], [8, -3], [2, -3]], 118.0),
        ("two parallelograms side by side", [[0, 0], [10, 1], [10, 11], [0, 10]], [[0, 0], [10, 1], [10, -2], [0, -3]], 130.0),
    ];
    for (name, a, b, want) in cases {
        let mut s = Session::new();
        s.execute("rectang", &json!({"p1": [0, 0], "p2": [1, 1]})).unwrap();
        s.execute("hatch", &json!({"points": [[0.5, 0.5]], "pattern": "SOLID"})).unwrap();
        let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(_) = &e.kind { Some(e.handle) } else { None }).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Hatch(hatch) = &mut e.kind else { panic!("not a hatch") };
                let drawn = hatch.loops[0].clone();
                let vertices = |l: [[i32; 2]; 4]| l.map(|[x, y]| cadcraft_geom::PolyVertex::new(Vec2::new(f64::from(x), f64::from(y)))).to_vec();
                hatch.loops = [a, b].map(|l| cadcraft_doc::HatchLoop { vertices: vertices(l), ..drawn.clone() }).to_vec();
            })
            .unwrap();
        let r = s.execute("area", &json!({"handle": h.hex()})).unwrap();
        assert!((r["area"].as_f64().unwrap() - want).abs() < 1e-9, "{name}: {}", r["area"]);
    }
}

#[test]
fn hatch_by_pick_point_with_island() {
    let mut s = Session::new();
    s.execute("rectang", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap();
    s.execute("circle", &json!({"center": [5, 5], "radius": 2})).unwrap();
    s.cmdline("hatch 1,1").unwrap();
    s.cmdline("").unwrap();
    let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).unwrap();
    assert_eq!(h.loops.len(), 2, "outer boundary plus the circle island");
    // Hatches go to the back of the draw order.
    assert!(matches!(s.doc().unwrap().model.iter().next().unwrap().kind, EntityKind::Hatch(_)));
    // No boundary → error message, no hatch.
    let mut s2 = Session::new();
    s2.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    assert!(s2.execute("hatch", &json!({"points": [[1, 1]]})).is_err());
}

#[test]
fn hatch_from_overlapping_lines() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[-1, 0], [11, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[10, -1], [10, 6]]})).unwrap();
    s.execute("line", &json!({"points": [[11, 5], [-1, 5]]})).unwrap();
    s.execute("line", &json!({"points": [[0, 6], [0, -1]]})).unwrap();
    let r = s.execute("boundary", &json!({"points": [[3, 3]]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    let area = s.execute("area", &json!({"handle": r["handles"][0]})).unwrap();
    assert!((area["area"].as_f64().unwrap() - 50.0).abs() < 1e-6);
}

/// Outer rectangle [0,0]-[20,20] with a [5,5]-[10,10] square hole drawn as four LINEs or as one
/// closed polyline (issue #106).
fn square_hole_fixture(lines: bool) -> Session {
    let mut s = Session::new();
    s.execute("rectang", &json!({"p1": [0, 0], "p2": [20, 20]})).unwrap();
    let sq = [[5, 5], [10, 5], [10, 10], [5, 10]];
    if lines {
        for i in 0..4 {
            s.execute("line", &json!({"points": [sq[i], sq[(i + 1) % 4]]})).unwrap();
        }
    } else {
        s.execute("pline", &json!({"vertices": sq, "closed": true})).unwrap();
    }
    s
}

fn only_hatch(s: &Session) -> std::sync::Arc<cadcraft_doc::Entity> {
    let hs: Vec<_> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Hatch(_))).cloned().collect();
    assert_eq!(hs.len(), 1);
    hs[0].clone()
}

/// The hatch stores the outer rectangle plus the square island.
fn assert_outer_and_square_island(h: &cadcraft_doc::Hatch) {
    assert_eq!(h.loops.len(), 2, "outer boundary plus the square island");
    assert!(h.loops[0].outer && !h.loops[1].outer);
    let island: Vec<Vec2> = h.loops[1].vertices.iter().map(|v| v.p).collect();
    assert!((cadcraft_geom::shoelace(&island).abs() - 25.0).abs() < 1e-9);
    let b = cadcraft_geom::Bounds2::from_points(island.iter().copied());
    assert!(b.min.near(Vec2::new(5.0, 5.0), 1e-9) && b.max.near(Vec2::new(10.0, 10.0), 1e-9));
}

fn inside_open_hole(q: Vec2) -> bool {
    q.x > 5.0 + 1e-6 && q.x < 10.0 - 1e-6 && q.y > 5.0 + 1e-6 && q.y < 10.0 - 1e-6
}

#[test]
fn hatch_pick_point_keeps_island_of_separate_lines() {
    for lines in [true, false] {
        let mut s = square_hole_fixture(lines);
        s.execute("hatch", &json!({"points": [[2, 2]]})).unwrap();
        let e = only_hatch(&s);
        let EntityKind::Hatch(h) = &e.kind else { panic!("not a hatch") };
        assert_outer_and_square_island(h);
        // The rendered pattern never enters the hole.
        let d = s.doc().unwrap();
        let list = cadcraft_render::build_entities(d, std::iter::once(e.as_ref()), &cadcraft_render::Options::default());
        assert!(list.segment_count() > 0);
        for p in &list.prims {
            for w in list.points(p).windows(2) {
                for k in 0..=16 {
                    let q = w[0] + (w[1] - w[0]) * (k as f64 / 16.0);
                    assert!(!inside_open_hole(q), "pattern line through the hole at {q:?} (lines: {lines})");
                }
            }
        }
    }
    // The interactive form finds the same island.
    let mut s = square_hole_fixture(true);
    s.cmdline("hatch 2,2").unwrap();
    s.cmdline("").unwrap();
    let e = only_hatch(&s);
    let EntityKind::Hatch(h) = &e.kind else { panic!("not a hatch") };
    assert_outer_and_square_island(h);
}

#[test]
fn gradient_pick_point_keeps_island_of_separate_lines() {
    for lines in [true, false] {
        let mut s = square_hole_fixture(lines);
        s.execute("gradient", &json!({"points": [[2, 2]]})).unwrap();
        let e = only_hatch(&s);
        let EntityKind::Hatch(h) = &e.kind else { panic!("not a hatch") };
        assert_outer_and_square_island(h);
        let loops: Vec<Vec<Vec2>> = h.loops.iter().map(|l| l.vertices.iter().map(|v| v.p).collect()).collect();
        let tris = cadcraft_render::triangulate_evenodd(&loops);
        let area: f64 = tris.chunks(3).map(|t| cadcraft_geom::shoelace(t).abs()).sum();
        assert!((area - 375.0).abs() < 1e-6, "filled area {area} (lines: {lines})");
        let sample = Vec2::new(7.25, 7.75);
        assert!(!tris.chunks(3).any(|t| cadcraft_geom::point_in_polygon(t, sample)), "hole filled (lines: {lines})");
    }
}

#[test]
fn boundary_point_batch_is_capped() {
    let mut s = Session::new();
    let sq = [[0, 0], [20, 0], [20, 20], [0, 20]];
    for i in 0..4 {
        s.execute("line", &json!({"points": [sq[i], sq[(i + 1) % 4]]})).unwrap();
    }
    let many: Vec<_> = (0..100_000).map(|_| json!([2, 2])).collect();
    let t = std::time::Instant::now();
    assert!(s.execute("boundary", &json!({"points": many})).is_err());
    assert!(t.elapsed().as_secs() < 5);
    let ok: Vec<_> = (0..8).map(|_| json!([2, 2])).collect();
    assert!(s.execute("boundary", &json!({"points": ok})).is_ok());
}

#[test]
fn boundary_pick_point_keeps_island_of_separate_lines() {
    for lines in [true, false] {
        let mut s = square_hole_fixture(lines);
        let r = s.execute("boundary", &json!({"points": [[2, 2]]})).unwrap();
        let hs = r["handles"].as_array().unwrap();
        assert_eq!(hs.len(), 2, "outer and island polylines (lines: {lines})");
        let mut areas: Vec<f64> = hs.iter().map(|h| s.execute("area", &json!({"handle": h})).unwrap()["area"].as_f64().unwrap()).collect();
        areas.sort_by(f64::total_cmp);
        assert!((areas[0] - 25.0).abs() < 1e-6 && (areas[1] - 400.0).abs() < 1e-6, "{areas:?}");
    }
    // Four separate outer lines and no hole: still exactly one boundary.
    let mut s = Session::new();
    let sq = [[0, 0], [20, 0], [20, 20], [0, 20]];
    for i in 0..4 {
        s.execute("line", &json!({"points": [sq[i], sq[(i + 1) % 4]]})).unwrap();
    }
    let r = s.execute("boundary", &json!({"points": [[2, 2]]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    // Picking inside the line square bounds the square itself, with no island.
    let mut s = square_hole_fixture(true);
    let r = s.execute("boundary", &json!({"points": [[7, 7]]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1);
    let area = s.execute("area", &json!({"handle": r["handles"][0]})).unwrap();
    assert!((area["area"].as_f64().unwrap() - 25.0).abs() < 1e-6);
}

#[test]
fn block_insert_with_attributes() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    s.execute("attdef", &json!({"tag": "TAG", "prompt": "Tag?", "default": "A1", "at": [1.2, 0]})).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.cmdline("block").unwrap();
    s.cmdline("Valve").unwrap();
    s.cmdline("0,0").unwrap(); // pickfirst selection used
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().block("Valve").is_some());
    assert_eq!(s.doc().unwrap().model.len(), 1, "originals converted to one insert");
    s.cmdline("insert Valve 10,0 2 2 90 V-101").unwrap();
    let ins: Vec<_> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.clone()) } else { None }).collect();
    assert_eq!(ins.len(), 2);
    assert_eq!(ins[1].attribs[0].text.value, "V-101");
    assert!((ins[1].scale.x - 2.0).abs() < 1e-12);
    // Explode the scaled insert back into geometry.
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Circle(c) if (c.radius - 2.0).abs() < 1e-9)));
    // PURGE keeps the used block.
    s.execute("purge", &json!({})).unwrap();
    assert!(s.doc().unwrap().block("Valve").is_some());
}

#[test]
fn mleader_and_qdim() {
    let mut s = Session::new();
    s.cmdline("mleader 0,0 3,2").unwrap();
    s.cmdline("NOTE A").unwrap();
    assert!(
        s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::MLeader(m) if m.text.as_ref().is_some_and(|t| t.contents == "NOTE A")))
    );
    s.execute("line", &json!({"points": [[0, 0], [4, 0], [9, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).map(|e| e.handle.hex()).collect();
    let r = s.execute("qdim", &json!({"handles": hs, "at": [0, -2]})).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 2);
}

/// Click at `at` the way the canvas does: object snap for the current prompt, then the input.
fn snap_click(s: &mut Session, at: Vec2) {
    let prompt = s.current_prompt().unwrap();
    let hit = snap::osnap(s.doc().unwrap(), &cadcraft_doc::Space::Model, at, 0.5, s.settings.osmode, prompt.base, prompt.deferred);
    s.input(hit.map_or(Input::Point(at), |h| h.input())).unwrap();
}

fn line_ends(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a.xy(), l.b.xy())),
            _ => None,
        })
        .collect()
}

/// Distance from `c` to the infinite line through `p` and `q`.
fn line_dist(c: Vec2, p: Vec2, q: Vec2) -> f64 {
    ((q - p).cross(c - p) / p.dist(q)).abs()
}

#[test]
fn line_first_point_deferred_tangent() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    s.execute("osnap", &json!({"modes": ["tan"]})).unwrap();
    s.cmdline("line").unwrap();
    assert!(s.current_prompt().unwrap().deferred);
    snap_click(&mut s, Vec2::new(0.1, 5.2)); // the top of the circle: deferred tangent
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Specify next point");
    assert!(p.base.is_none() && p.deferred);
    // The rubber band already runs tangent from the circle to the cursor.
    let pv = s.preview(Vec2::new(20.0, 5.0));
    assert_eq!(pv.len(), 1);
    snap_click(&mut s, Vec2::new(20.0, 5.0)); // a free point
    let ends = line_ends(&s);
    assert_eq!(ends.len(), 1);
    let (a, b) = ends[0];
    assert!(b.near(Vec2::new(20.0, 5.0), 1e-9));
    assert!((a.len() - 5.0).abs() < 1e-9 && (line_dist(Vec2::ZERO, a, b) - 5.0).abs() < 1e-9 && a.y > 0.0);
    // The line goes on from the second point as usual.
    let p = s.current_prompt().unwrap();
    assert_eq!(p.base, Some(b));
    assert!(!p.deferred);
    s.cmdline("@0,5").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(line_ends(&s).len(), 2);
    assert!(line_ends(&s)[1].0.near(b, 1e-12));
}

#[test]
fn line_deferred_tangent_with_typed_polar() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    s.execute("osnap", &json!({"modes": ["tan"]})).unwrap();
    s.cmdline("line").unwrap();
    snap_click(&mut s, Vec2::new(0.1, 5.2)); // deferred TAN, near the top of the circle
    s.cmdline("@150<218").unwrap();
    s.cmdline("").unwrap();
    let ends = line_ends(&s);
    assert_eq!(ends.len(), 1);
    let (a, b) = ends[0];
    // The start is the tangent point on the circle.
    assert!((a.len() - 5.0).abs() < 1e-9, "start not on circle: {a:?}");
    // The typed direction and distance are exact.
    let v = b - a;
    assert!((v.len() - 150.0).abs() < 1e-9, "length was {}", v.len());
    let angle = v.y.atan2(v.x).to_degrees().rem_euclid(360.0);
    assert!((angle - 218.0).abs() < 1e-9, "angle was {angle}");
}

#[test]
fn line_belt_tangent_to_tangent() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 10").unwrap();
    s.cmdline("circle 30,0 4").unwrap();
    s.execute("osnap", &json!({"modes": ["tan"]})).unwrap();
    // Top of the large circle to the top of the small one: the outer (belt) tangent.
    s.cmdline("line").unwrap();
    snap_click(&mut s, Vec2::new(-1.0, 10.1));
    // Hovering the small circle previews the line the click will draw.
    let hover = snap::osnap(s.doc().unwrap(), &cadcraft_doc::Space::Model, Vec2::new(31.0, 4.1), 0.5, s.settings.osmode, None, true).unwrap();
    s.cursor_deferred = hover.deferred;
    let pv = s.preview(hover.point);
    s.cursor_deferred = None;
    snap_click(&mut s, Vec2::new(31.0, 4.1));
    s.cmdline("").unwrap();
    assert_eq!(pv.len(), 1);
    assert_eq!(Some(&pv[0].kind), s.doc().unwrap().model.iter().last().map(|e| &e.kind));
    // Bottom of the large one to the top of the small one: the crossed tangent.
    s.cmdline("line").unwrap();
    snap_click(&mut s, Vec2::new(0.0, -10.2));
    snap_click(&mut s, Vec2::new(30.0, 4.2));
    s.cmdline("").unwrap();
    let ends = line_ends(&s);
    assert_eq!(ends.len(), 2);
    for (a, b) in &ends {
        assert!((a.dist(Vec2::ZERO) - 10.0).abs() < 1e-9 && (b.dist(Vec2::new(30.0, 0.0)) - 4.0).abs() < 1e-9);
        assert!((line_dist(Vec2::ZERO, *a, *b) - 10.0).abs() < 1e-9);
        assert!((line_dist(Vec2::new(30.0, 0.0), *a, *b) - 4.0).abs() < 1e-9);
    }
    assert!(ends[0].0.y > 0.0 && ends[0].1.y > 0.0);
    assert!(ends[1].0.y < 0.0 && ends[1].1.y > 0.0);
}

#[test]
fn line_deferred_tangent_without_solution_reprompts() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 10").unwrap();
    s.cmdline("circle 0,0 4").unwrap();
    s.execute("osnap", &json!({"modes": ["tan"]})).unwrap();
    s.cmdline("line").unwrap();
    snap_click(&mut s, Vec2::new(0.0, 10.1));
    // A point inside the circle: no tangent; the command reports it and keeps prompting.
    snap_click(&mut s, Vec2::new(1.0, 1.0));
    assert!(s.running.is_some() && line_ends(&s).is_empty());
    assert!(s.current_prompt().unwrap().deferred);
    // Concentric circles: no common tangent either.
    snap_click(&mut s, Vec2::new(0.0, 4.1));
    assert!(s.running.is_some() && line_ends(&s).is_empty());
    // Undo drops the deferred first point.
    s.cmdline("u").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify first point");
    s.cmdline("20,0 30,0").unwrap();
    assert_eq!(line_ends(&s).len(), 1);
    s.cmdline("").unwrap();
    // Enter right after a deferred first point just ends the command.
    s.cmdline("line").unwrap();
    snap_click(&mut s, Vec2::new(0.0, 10.1));
    s.cmdline("").unwrap();
    assert!(s.running.is_none() && line_ends(&s).len() == 1);
}

#[test]
fn deferred_pick_elsewhere_is_a_plain_point() {
    let mut s = Session::new();
    let curve = snap::SnapCurve::Circle { center: Vec2::ZERO, radius: 5.0 };
    let d = snap::Deferred { mode: snap::mode::TAN, curve, at: Vec2::new(0.0, 5.0) };
    // CIRCLE's center prompt doesn't resolve deferred snaps: it gets the picked point.
    s.cmdline("circle").unwrap();
    assert!(!s.current_prompt().unwrap().deferred);
    s.input(Input::Deferred(d)).unwrap();
    s.cmdline("2").unwrap();
    let c = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        EntityKind::Circle(c) => Some(c.center.xy()),
        _ => None,
    });
    assert_eq!(c, Some(Vec2::new(0.0, 5.0)));
}

/// #85: an `arc` request that builds a zero-radius arc is refused and the drawing is unchanged.
#[test]
fn arc_refuses_zero_radius() {
    for params in [json!({"center": [0, 0], "radius": 0, "start": 0, "end": 90}), json!({"start": [0, 0], "center": [0, 0], "end": [1, 0]})] {
        let mut s = Session::new();
        let err = s.execute("arc", &params).unwrap_err().to_string();
        assert!(err.contains("do not define an arc"), "{params}: {err}");
        let info = s.execute("drawing.inspect", &json!({})).unwrap();
        assert_eq!(info["entityCount"], 0, "{params}: {info}");
        assert_eq!(info["dirty"], false, "{params}: {info}");
        assert_eq!(info["undo"], json!([]), "{params}: {info}");
    }
    // The positive-radius control still adds the quarter circle.
    let mut s = Session::new();
    s.execute("arc", &json!({"center": [0, 0], "radius": 5, "start": 0, "end": 90})).unwrap();
    match &s.doc().unwrap().model.iter().next().unwrap().kind {
        EntityKind::Arc(a) => assert_eq!((a.radius, a.start, a.end), (5.0, 0.0, std::f64::consts::FRAC_PI_2)),
        other => panic!("{other:?}"),
    }
}

/// The single polyline in a fresh drawing after typing `script`, then pressing Enter.
fn typed_pline(script: &str) -> cadcraft_doc::LwPolyline {
    let mut s = Session::new();
    for line in script.split('\n') {
        s.cmdline(line).unwrap();
    }
    s.cmdline("").unwrap();
    let d = s.doc().unwrap();
    let mut it = d.model.iter();
    let pl = match &it.next().unwrap().kind {
        EntityKind::LwPolyline(p) => p.clone(),
        other => panic!("{other:?}"),
    };
    assert!(it.next().is_none(), "one polyline");
    pl
}

/// (const_width, [(start_width, end_width) per vertex]).
fn widths(p: &cadcraft_doc::LwPolyline) -> (f64, Vec<(f64, f64)>) {
    (p.const_width, p.vertices.iter().map(|v| (v.start_width, v.end_width)).collect())
}

#[test]
fn pline_halfwidth_is_centre_to_edge() {
    // #83: half-width 0.5 at both prompts is a band 1.0 wide; Width keeps the total width.
    assert_eq!(typed_pline("pline 0,0 h 0.5 0.5 10,0").const_width, 1.0);
    assert_eq!(typed_pline("pline 0,0 w 0.5 0.5 10,0").const_width, 0.5);
    assert_eq!(typed_pline("pline 0,0 w 1 1 10,0").const_width, 1.0);
    // The ending half-width defaults to the starting one.
    assert_eq!(typed_pline("pline 0,0 h 0.5\n\n10,0").const_width, 1.0);
    // A half-width taper.
    assert_eq!(widths(&typed_pline("pline 0,0 h 0.5 0.1 10,0")), (0.0, vec![(1.0, 0.2), (0.0, 0.0)]));
}

#[test]
fn pline_width_answers_taper_the_next_segment() {
    // #104: the starting and ending widths are the segment's own, not one constant width.
    assert_eq!(widths(&typed_pline("pline 0,0 w 1 0.2 10,0")), (0.0, vec![(1.0, 0.2), (0.0, 0.0)]));
    assert_eq!(widths(&typed_pline("pline 0,0 w 0.2 1 10,0")), (0.0, vec![(0.2, 1.0), (0.0, 0.0)]));
    // Equal answers, or Enter at the ending prompt, stay one constant width.
    assert_eq!(widths(&typed_pline("pline 0,0 w 1 1 10,0")), (1.0, vec![(0.0, 0.0), (0.0, 0.0)]));
    assert_eq!(widths(&typed_pline("pline 0,0 w 1\n\n10,0")), (1.0, vec![(0.0, 0.0), (0.0, 0.0)]));
    // After a taper, later segments are uniform at the ending width.
    let p = typed_pline("pline 0,0 w 1 0.2 10,0 20,0 30,0");
    assert_eq!(widths(&p), (0.0, vec![(1.0, 0.2), (0.2, 0.2), (0.2, 0.2), (0.0, 0.0)]));
    // A width set mid-polyline applies from that segment on; the closing segment takes it too.
    let p = typed_pline("pline 0,0 10,0 w 2 2 10,10 c");
    assert!(p.closed);
    assert_eq!(widths(&p), (0.0, vec![(0.0, 0.0), (2.0, 2.0), (2.0, 2.0)]));
    // Undo drops the taper with its segment.
    let p = typed_pline("pline 0,0 10,0 w 1 0.2 20,0 u");
    assert_eq!(widths(&p), (0.0, vec![(0.0, 0.0), (0.0, 0.0)]));
}

/// PLINE against what AutoCAD 2024 stores for the same typed input (black-box: synthetic input
/// in accoreconsole, read back with `entget` and GETVAR).
#[test]
fn pline_undo_mode_and_plinewid_match_autocad() {
    // Undo after an arc segment returns to line mode, where `_L` is Length (a point gives the
    // length, along the last segment).
    let p = typed_pline(
        "pline -0.702422643378533,-28.46727901968281 -27.912058384977463,-34.74188138168937 -22.546524604415925,32.44142803067136 _U \
         25.831317263304115,13.510616645626207 _A -33.2372517304228,12.083585785350365 _U _L -22.546524604415925,32.44142803067136",
    );
    let want = [
        (-0.7024226433785329, -28.4672790196828),
        (-27.91205838497746, -34.74188138168937),
        (25.83131726330411, 13.5106166456262),
        (64.48701958199356, 48.21692560701169),
    ];
    assert_eq!(p.vertices.len(), want.len(), "{p:?}");
    for (v, (x, y)) in p.vertices.iter().zip(want) {
        assert!(v.p.near(Vec2::new(x, y), 1e-9 * x.abs().max(y.abs())) && v.bulge == 0.0, "{p:?}");
    }
    // PLINEWID is the width a new polyline starts with…
    let mut s = Session::new();
    s.cmdline("(setvar \"PLINEWID\" 0.75)").unwrap();
    s.cmdline("pline -21.06802233135781,9.943678105070298 -29.261665218975015,-28.460093326613574 7.898763272534772,6.73634194079888").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(&s.doc().unwrap().model.last().unwrap().kind, EntityKind::LwPolyline(p) if p.const_width == 0.75));
    // …and the ending width of the last Width or Halfwidth answer (half-width 0.5: PLINEWID 1).
    let mut s = Session::new();
    s.cmdline("pline -9.151085154682761,12.9438035725412 _W 0.0934460985004879 1.547654372298795").unwrap();
    assert_eq!(s.doc().unwrap().header.f64("PLINEWID", 0.0), 1.547654372298795);
    s.cmdline("19.161590651864245,38.23079339857958 26.720225103092986,-9.028145532375504 _H 0.5 0.5 -24.7035288980598,-14.309723714209586").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.doc().unwrap().header.f64("PLINEWID", 0.0), 1.0);
    // PLINEWID is an ordinary system variable: 0 until set, typed at the command line or set
    // with SETVAR, and that width is where the next polyline starts.
    let mut s = Session::new();
    let r = s.execute("getvar", &json!({"name": "PLINEWID"})).unwrap();
    assert_eq!(r["value"].as_f64(), Some(0.0), "{r}");
    s.cmdline("plinewid 0.5").unwrap();
    assert_eq!(s.doc().unwrap().header.f64("PLINEWID", 0.0), 0.5);
    s.cmdline("pline 0,0 10,0").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(&s.doc().unwrap().model.last().unwrap().kind, EntityKind::LwPolyline(p) if p.const_width == 0.5));
    // The JSON form starts there too, unless it gives a width or its vertices give theirs.
    let width = |s: &mut Session, p: serde_json::Value| {
        s.execute("pline", &p).unwrap();
        match &s.doc().unwrap().model.last().unwrap().kind {
            EntityKind::LwPolyline(p) => p.const_width,
            k => panic!("{k:?}"),
        }
    };
    assert_eq!(width(&mut s, json!({"vertices": [[0, 0], [10, 0]]})), 0.5);
    assert_eq!(width(&mut s, json!({"vertices": [[0, 0], [10, 0]], "width": 0})), 0.0);
    assert_eq!(width(&mut s, json!({"vertices": [{"p": [0, 0], "startWidth": 1, "endWidth": 2}, [10, 0]]})), 0.0);
}

#[test]
fn press_and_drag_selection_window() {
    let mut s = Session::new();
    s.cmdline("line 0,0 10,0").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("circle 50,50 1").unwrap();
    // No command: a drag from (-1,-1) to (11,1) is a window around the line only.
    assert!(s.begin_window(Vec2::new(-1.0, -1.0)));
    s.idle_click(Vec2::new(11.0, 1.0), false).unwrap();
    assert_eq!(s.selection().len(), 1);
    assert!(s.pending_window.is_none());
    // Dragging right to left is a crossing window: it also catches the circle it touches.
    s.set_selection(Vec::new());
    assert!(s.begin_window(Vec2::new(60.0, 60.0)));
    s.idle_click(Vec2::new(50.0, 40.0), false).unwrap();
    assert_eq!(s.selection().len(), 1);
    // A command asking for objects: the window feeds its selection.
    s.set_selection(Vec::new());
    s.cmdline("erase").unwrap();
    assert!(s.begin_window(Vec2::new(-1.0, -1.0)));
    s.input(Input::Point(Vec2::new(11.0, 1.0))).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(kinds(&s), vec!["Circle"]);
    // A drawing command never opens one, and neither does a hostile point.
    s.cmdline("line").unwrap();
    assert!(!s.begin_window(Vec2::ZERO));
    s.cancel();
    assert!(!s.begin_window(Vec2::new(f64::NAN, 0.0)));
    assert!(s.pending_window.is_none());
}

#[test]
fn block_rotation_property_turns_attribute_text() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "TAG", "at": [10, 0], "default": "D", "height": 2.5})).unwrap();
    let def = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [def.hex()], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [0, 0], "attribs": {"TAG": "hello"}})).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("properties.set", &json!({"handles": [h.hex()], "rotation": 90})).unwrap();
    let doc = s.doc().unwrap();
    let Some(EntityKind::Insert(i)) = doc.model.last().map(|e| &e.kind) else { panic!("no insert") };
    let t = &i.attribs[0].text;
    assert!((i.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(t.insert.x.abs() < 1e-9 && (t.insert.y - 10.0).abs() < 1e-9, "text at {:?}", t.insert);
    assert!((t.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert_eq!(t.value, "hello");
    assert!((t.height - 2.5).abs() < 1e-12);
}

#[test]
fn bare_variable_name_runs_setvar() {
    let mut s = Session::new();
    s.cmdline("pickadd").unwrap();
    assert!(s.current_prompt().is_some());
    s.cmdline("0").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(crate::sysvars::get(&s, "PICKADD"), Some(json!(0)));
    // Not a command and not a variable: still an error.
    assert!(s.cmdline("nosuchthing").is_err());
    // A dash or dot prefix never means a variable.
    assert!(s.cmdline("-pickadd").is_err());
}

#[test]
fn typed_ltscale_asks_for_the_scale() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "LTSCALE", "value": 2.5})).unwrap();
    s.cmdline("ltscale").unwrap();
    assert!(s.prompt_text().contains("Enter new linetype scale factor <2.5000>"), "{}", s.prompt_text());
    // A scale that is not positive is refused and asked again.
    s.cmdline("0").unwrap();
    assert!(s.current_prompt().is_some(), "asked again");
    s.cmdline("0.1").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(s.doc().unwrap().header.f64("LTSCALE", 0.0), 0.1);
    // Enter keeps the current scale.
    s.cmdline("lts").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(s.doc().unwrap().header.f64("LTSCALE", 0.0), 0.1);
}

#[test]
fn typed_limits_asks_for_the_corners() {
    // Issue #3181: typing LIMITS failed with "'min' ([x, y]) is required" instead of asking.
    let mut s = Session::new();
    s.cmdline("limits").unwrap();
    assert!(s.prompt_text().contains("Specify lower left corner or [ON/OFF] <0.0000,0.0000>"), "{}", s.prompt_text());
    // Text that is not a point is refused and asked again.
    s.cmdline("abc").unwrap();
    assert!(s.prompt_text().contains("Specify lower left corner"), "{}", s.prompt_text());
    s.cmdline("-10,-5").unwrap();
    assert!(s.prompt_text().contains("Specify upper right corner <12.0000,9.0000>"), "{}", s.prompt_text());
    s.cmdline("100,50").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((-10.0, -5.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((100.0, 50.0)));
    // Enter keeps each corner; the defaults show the current limits.
    s.cmdline("limits").unwrap();
    assert!(s.prompt_text().contains("<-10.0000,-5.0000>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("<100.0000,50.0000>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((-10.0, -5.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((100.0, 50.0)));
    // Both corners on one line, as in a script.
    s.cmdline("limits 0,0 420,297").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((0.0, 0.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((420.0, 297.0)));
}

#[test]
fn typed_limits_enter_sets_the_last_point_and_ortho_does_not_flatten_the_corner() {
    let mut s = Session::new();
    s.execute("limits", &json!({"min": [0, 0], "max": [420, 297]})).unwrap();
    // Enter accepts the lower left corner, and it becomes the last point, so a relative upper
    // corner resolves from it rather than from whatever was last picked.
    s.last_point = Vec2::new(200.0, 200.0);
    s.cmdline("limits").unwrap();
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("Specify upper right corner"), "{}", s.prompt_text());
    assert_eq!(s.last_point, Vec2::new(0.0, 0.0));
    s.cmdline("@10,10").unwrap();
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((10.0, 10.0)));
    // ORTHOMODE does not bend a distance typed at the opposite corner onto an axis: the upper
    // corner stays off the lower corner's horizontal and vertical.
    s.settings.orthomode = true;
    s.cursor = Vec2::new(10.0, 10.0);
    s.cmdline("limits 0,0").unwrap();
    s.cmdline("10").unwrap();
    assert!(s.current_prompt().is_none());
    let max = s.doc().unwrap().header.point("LIMMAX").unwrap();
    assert!(max.x > 1e-6 && max.y > 1e-6, "the corner was flattened: {max:?}");
}

#[test]
fn typed_limits_default_is_shown_in_the_ucs_and_enter_resets_the_last_z() {
    let mut s = Session::new();
    s.execute("limits", &json!({"min": [0, 0], "max": [420, 297]})).unwrap();
    // A typed Z on an earlier point is not carried onto a corner Enter accepts.
    s.cmdline("limits").unwrap();
    s.cmdline("0,0,7").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    s.cmdline("limits").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.last_point3().z, 0.0, "Enter kept the Z of an earlier typed point");
    // The rubber band runs from the lower left corner to the cursor.
    let band = s.preview(Vec2::new(30.0, 40.0));
    assert!(!band.is_empty(), "no rubber band from the lower left corner");
    s.cmdline("").unwrap();
    assert!(s.preview(Vec2::new(30.0, 40.0)).is_empty());
    // In a moved UCS, typing the shown default gives the stored corner back.
    s.execute("ucs", &json!({"option": "origin", "origin": [100, 50]})).unwrap();
    s.cmdline("limits").unwrap();
    let text = s.prompt_text();
    let shown = text.split('<').nth(1).and_then(|t| t.split('>').next()).unwrap().to_string();
    s.cmdline(&shown).unwrap();
    s.cmdline("").unwrap();
    let min = s.doc().unwrap().header.point("LIMMIN").unwrap();
    assert!(min.x.abs() < 1e-9 && min.y.abs() < 1e-9, "retyping the default {shown} moved the corner to {min:?}");
}

#[test]
fn typed_limits_keeping_both_corners_keeps_a_pending_redo() {
    // A missing or non-finite stored corner is still written when Enter keeps it.
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set("LIMMAX", cadcraft_doc::HVal::Point(cadcraft_geom::Vec3::new(f64::NAN, 9.0, 0.0)));
    s.cmdline("limits").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    let max = s.doc().unwrap().header.point("LIMMAX").unwrap();
    assert!(max.x.is_finite() && max.y.is_finite(), "the invalid corner was not repaired: {max:?}");
    // Keeping both valid corners changes nothing, so it does not clear the Redo of an undone line.
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert!(kinds(&s).is_empty());
    s.cmdline("limits").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(kinds(&s), vec!["Line"], "LIMITS with both corners kept cleared the pending Redo");
    // A stored corner with a non-zero Z still keeps the pending Redo when Enter keeps both corners.
    s.execute("undo", &json!({})).unwrap();
    s.doc_mut().unwrap().header.set("LIMMIN", cadcraft_doc::HVal::Point(cadcraft_geom::Vec3::new(0.0, 0.0, 5.0)));
    s.cmdline("limits").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(kinds(&s), vec!["Line"], "LIMITS with a stored non-zero Z cleared the pending Redo");
}

#[test]
fn a_non_finite_point_never_becomes_the_last_point() {
    // Every point used to be stored as the last point before the running command judged it, so a
    // non-finite point still answered a later `@` with itself, for the rest of the session.
    let mut s = Session::new();
    s.execute("limits", &json!({"min": [0, 0], "max": [420, 297]})).unwrap();
    s.last_point = Vec2::new(1.0, 2.0);
    s.cmdline("limits").unwrap();
    s.input(Input::Point(Vec2::new(f64::INFINITY, 0.0))).unwrap();
    assert!(s.prompt_text().contains("Specify lower left corner"), "the point was refused: {}", s.prompt_text());
    assert_eq!(s.last_point, Vec2::new(1.0, 2.0), "a refused point must not become the last point");
    // `@` alone answers with the last point the command took, which is still a point.
    s.cmdline("@").unwrap();
    assert!(s.prompt_text().contains("Specify upper right corner"), "{}", s.prompt_text());
}

#[test]
fn a_limits_corner_stored_as_non_finite_reads_as_the_default() {
    // A file may store $LIMMIN as a non-finite number: Enter must not keep it as the last point.
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set("LIMMIN", cadcraft_doc::HVal::Point(cadcraft_geom::Vec3::new(f64::INFINITY, 0.0, 0.0)));
    s.cmdline("limits").unwrap();
    assert!(s.prompt_text().contains("Specify lower left corner or [ON/OFF] <0.0000,0.0000>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert_eq!(s.last_point, Vec2::ZERO);
    assert!(s.prompt_text().contains("Specify upper right corner <12.0000,9.0000>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((0.0, 0.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((12.0, 9.0)));
}

#[test]
fn typed_limits_in_paper_space_leaves_model_limits_alone() {
    let mut s = Session::new();
    s.execute("limits", &json!({"min": [0, 0], "max": [420, 297]})).unwrap();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    assert!(s.space().is_paper());
    let err = s.cmdline("limits 1,1 2,2").unwrap_err().to_string();
    assert!(err.contains("sheet") && err.contains("Model space"), "{err}");
    assert!(s.current_prompt().is_none());
    let err = s.cmdline("limits").unwrap_err().to_string();
    assert!(err.contains("sheet") && err.contains("Model space"), "{err}");
    assert!(s.current_prompt().is_none());
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((0.0, 0.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((420.0, 297.0)));
}

#[test]
fn limits_on_off_in_a_script_leaves_limits_alone_and_runs_the_rest() {
    let mut s = Session::new();
    s.execute("limits", &json!({"min": [0, 0], "max": [420, 297]})).unwrap();
    s.script("LIMITS OFF\nLINE 0,0 5,5\n\n").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((0.0, 0.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((420.0, 297.0)));
    assert_eq!(kinds(&s), vec!["Line"]);
    assert!(s.log.iter().any(|l| l.contains("not supported")), "{:?}", s.log);
    s.script("LIMITS ON\n").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((0.0, 0.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((420.0, 297.0)));
}

#[test]
fn typed_limits_refuses_an_upper_right_corner_not_above_and_right() {
    let mut s = Session::new();
    s.cmdline("limits 100,100").unwrap();
    assert!(s.prompt_text().contains("Specify upper right corner <12.0000,9.0000>"), "{}", s.prompt_text());
    // The default (12, 9) is below and left of (100, 100): refused without overwriting LASTPOINT.
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("Specify upper right corner"), "{}", s.prompt_text());
    assert_eq!(s.last_point, Vec2::new(100.0, 100.0));
    for bad in ["100,100", "100,200", "200,100"] {
        s.cmdline(bad).unwrap();
        assert!(s.prompt_text().contains("Specify upper right corner"), "{bad}: {}", s.prompt_text());
    }
    s.cmdline("200,150").unwrap();
    assert!(s.current_prompt().is_none());
    let h = &s.doc().unwrap().header;
    assert_eq!(h.point("LIMMIN").map(|p| (p.x, p.y)), Some((100.0, 100.0)));
    assert_eq!(h.point("LIMMAX").map(|p| (p.x, p.y)), Some((200.0, 150.0)));
}

#[test]
fn format_thickness_asks_for_the_thickness() {
    let mut s = Session::new();
    s.start("thickness").unwrap();
    assert!(s.prompt_text().contains("Enter new value for THICKNESS <0.0000>"), "{}", s.prompt_text());
    // After text that is not a number, the prompt asks again.
    s.cmdline("thick").unwrap();
    assert!(s.current_prompt().is_some(), "asked again");
    assert_eq!(s.log.last().map(String::as_str), Some("Requires a number."));
    // A value out of range says so, and the prompt asks again.
    s.cmdline("2e12").unwrap();
    assert!(s.current_prompt().is_some(), "asked again");
    assert_eq!(s.log.last().map(String::as_str), Some("Requires a value between -1e12 and 1e12."));
    assert_eq!(s.doc().unwrap().header.f64("THICKNESS", 0.0), 0.0);
    // A negative thickness is accepted.
    s.cmdline("-1.5").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(s.doc().unwrap().header.f64("THICKNESS", 0.0), -1.5);
    // Typed, Enter keeps the current thickness.
    s.cmdline("thickness").unwrap();
    assert!(s.prompt_text().contains("<-1.5000>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(s.doc().unwrap().header.f64("THICKNESS", 0.0), -1.5);
    assert!(s.execute("thickness", &json!({"thickness": "thick"})).is_err());
    assert!(s.execute("thickness", &json!({"thickness": 1e13})).is_err());
}

#[test]
fn new_objects_take_the_current_thickness() {
    let mut s = Session::new();
    s.execute("thickness", &json!({"thickness": 2.5})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("arc", &json!({"center": [0, 0], "radius": 3, "start": 0, "end": 90})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    s.execute("point", &json!({"at": [1, 1]})).unwrap();
    s.execute("pline", &json!({"vertices": [[0, 0], [5, 0], [5, 5]]})).unwrap();
    s.execute("polygon", &json!({"sides": 6, "center": [20, 20], "radius": 2})).unwrap();
    s.execute("donut", &json!({"center": [30, 30], "inside": 1, "outside": 2})).unwrap();
    let thick: Vec<(&str, f64)> = s.doc().unwrap().model.iter().map(|e| (e.kind.type_name(), e.common.thickness)).collect();
    assert_eq!(thick.len(), 7, "{thick:?}");
    assert!(thick.iter().all(|(_, t)| *t == 2.5), "{thick:?}");
    // RECTANG keeps its own thickness option, and text does not take THICKNESS.
    s.execute("rectang", &json!({"p1": [0, 0], "p2": [4, 4]})).unwrap();
    assert_eq!(s.doc().unwrap().model.last().unwrap().common.thickness, 0.0);
    s.execute("rectang", &json!({"p1": [0, 0], "p2": [4, 4], "thickness": 1})).unwrap();
    assert_eq!(s.doc().unwrap().model.last().unwrap().common.thickness, 1.0);
    let before = s.doc().unwrap().model.len();
    s.cmdline("rectang 0,0 4,4").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), before + 1);
    assert_eq!(s.doc().unwrap().model.last().unwrap().common.thickness, 0.0);
    s.execute("text", &json!({"at": [0, 0], "text": "A"})).unwrap();
    assert_eq!(s.doc().unwrap().model.last().unwrap().common.thickness, 0.0);
    // An ellipse has no thickness.
    s.execute("ellipse", &json!({"center": [0, 0], "major": [4, 0], "ratio": 0.5})).unwrap();
    assert_eq!(s.doc().unwrap().model.last().unwrap().common.thickness, 0.0);
}

fn setvar_prompt_open(s: &Session) -> bool {
    s.running.as_ref().is_some_and(|r| r.id == "setvar")
}

#[test]
fn every_variable_name_starts_setvar_unless_it_is_a_command() {
    let mut s = Session::new();
    let names: Vec<String> = match crate::sysvars::list(&s) {
        Value::Object(m) => m.keys().cloned().collect(),
        _ => Vec::new(),
    };
    assert!(names.len() > 50, "expected the full variable list, got {}", names.len());
    let (mut prompted, mut read_only, mut commands) = (0, 0, 0);
    for n in &names {
        s.cancel();
        let lower = n.to_ascii_lowercase();
        let is_command = crate::cmd::find_command(&crate::cmd::resolve_alias(&lower)).is_some();
        let result = s.cmdline(&lower);
        if is_command {
            // A real command keeps its name (it may refuse to run without parameters, as a bare
            // CLAYER does); the variable is reached with SETVAR.
            assert!(!setvar_prompt_open(&s), "{n} is a command but started SETVAR");
            commands += 1;
        } else if let Err(e) = result {
            panic!("{n}: {e}");
        } else if setvar_prompt_open(&s) {
            prompted += 1;
        } else {
            // A read-only variable prints its value and ends.
            assert!(s.current_prompt().is_none(), "{n}: neither SETVAR nor finished");
            read_only += 1;
        }
    }
    s.cancel();
    assert!(prompted > 50 && read_only > 0, "prompted {prompted}, read-only {read_only}, commands {commands}");
}

#[test]
fn hostile_variable_like_input_never_panics() {
    let mut s = Session::new();
    let long = "a".repeat(1 << 20);
    for t in [
        "'",
        "''",
        "'''pickadd",
        "\0pickadd",
        "pickadd\0",
        " ",
        "\t",
        "pick add",
        "PICKADD\u{0}0",
        "ｐｉｃｋａｄｄ",
        "pickadd;0",
        "ÿ",
        &long,
        "pickadd\n0",
        "'\u{202e}pickadd",
    ] {
        s.cancel();
        let _ = s.cmdline(t);
    }
    s.cancel();
    // The session is still usable afterwards.
    s.cmdline("pickadd").unwrap();
    assert!(setvar_prompt_open(&s));
}

#[test]
fn chamfer_rejects_negative_distances() {
    let mut s = Session::new();
    let h1 = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h2 = s.execute("line", &json!({"points": [[0, 0], [0, 10]]})).unwrap();
    let before = format!("{:?}", s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>());
    let r = s.execute("chamfer", &json!({"h1": h1["handles"][0], "h2": h2["handles"][0], "p1": [5, 0], "p2": [0, 5], "d1": -3, "d2": 2}));
    assert!(r.is_err(), "negative chamfer distance accepted: {r:?}");
    let after = format!("{:?}", s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>());
    assert_eq!(before, after);
}

#[test]
fn array_counts_reject_invalid_values() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    for bad in [json!(-3), json!(0), json!(2.5)] {
        for key in ["count", "rows", "levels"] {
            let mut p = json!({"center": [0, 0], "associative": false});
            p[key] = bad.clone();
            assert!(s.execute("arraypolar", &p).is_err(), "arraypolar {key}={bad}");
        }
        for key in ["rows", "cols", "levels"] {
            let mut p = json!({"associative": false});
            p[key] = bad.clone();
            assert!(s.execute("arrayrect", &p).is_err(), "arrayrect {key}={bad}");
        }
    }
    s.execute("arraypolar", &json!({"center": [0, 0], "count": 1, "associative": false})).unwrap();
}

#[test]
fn setvar_rejects_non_finite_text_for_real_variables() {
    let mut s = Session::new();
    for name in ["LTSCALE", "TEXTSIZE", "SNAPANG"] {
        let before = s.execute("getvar", &json!({"name": name})).unwrap();
        for text in ["nan", "inf", "-inf"] {
            let r = s.execute("setvar", &json!({"name": name, "value": text}));
            assert!(r.is_err(), "SETVAR {name} {text} was accepted");
            assert_eq!(s.execute("getvar", &json!({"name": name})).unwrap(), before);
        }
    }
}

#[test]
fn a_proxy_is_drawn_but_no_selection_takes_it_in() {
    // A proxy's graphics are drawn and measured, but saving writes its record unchanged: an edit
    // could not hold. So a window round a line and a proxy, ALL, SELECTALL and a pick on the
    // proxy's graphics leave the proxy out, and MOVE moves the line alone.
    use cadcraft_doc::{Common, Entity, Handle, Line, Space, Unknown, entity_bounds};
    use cadcraft_geom::Vec3;
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle;
    let drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
    let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
    let proxy = s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Unknown(unknown)).unwrap();
    let bounds = |s: &Session| entity_bounds(s.doc().unwrap(), s.doc().unwrap().entity(proxy).unwrap(), 0);
    let before = bounds(&s);
    assert!(!before.is_empty(), "the proxy measures as its graphics");

    s.idle_click(Vec2::new(5.0, 5.0), false).unwrap();
    assert_eq!(s.selection(), Vec::<Handle>::new(), "a pick on the proxy's graphics");
    s.idle_click(Vec2::new(-1.0, -1.0), false).unwrap();
    s.idle_click(Vec2::new(11.0, 6.0), false).unwrap();
    assert_eq!(s.selection(), vec![line], "a window round both");
    s.execute("selectall", &json!({})).unwrap();
    assert_eq!(s.selection(), vec![line], "SELECTALL");

    s.execute("move", &json!({"delta": [0, 20]})).unwrap();
    let d = s.doc().unwrap();
    assert!(matches!(&d.entity(line).unwrap().kind, EntityKind::Line(l) if l.a.y == 20.0), "the line moved");
    assert_eq!(bounds(&s), before, "the proxy stayed where its record puts it");

    // Handles named outright leave the proxy out too.
    s.execute("select", &json!({"handles": [proxy.hex(), line.hex()]})).unwrap();
    assert_eq!(s.selection(), vec![line], "SELECT by handles");

    // Last passes over the proxy drawn last: it takes the line.
    s.set_selection(Vec::new());
    s.start("erase").unwrap();
    s.input(Input::Text("L".into())).unwrap();
    s.input(Input::Enter).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(line).is_none(), "Last took the line");
    assert!(d.entity(proxy).is_some(), "the proxy is kept");
}

/// A drawing with a line at y = 0 and a proxy whose picture is a line at y = 5 on layer `L5`.
fn proxy_drawing() -> (Session, cadcraft_doc::Handle, cadcraft_doc::Handle) {
    use cadcraft_doc::{Common, Entity, Handle, Line, Space, Unknown};
    use cadcraft_geom::Vec3;
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle;
    let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
    drawn.common.color = cadcraft_doc::color::Color::ByBlock;
    let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
    let common = Common { layer: "0".into(), color: cadcraft_doc::color::Color::Index(4), ..Common::default() };
    let proxy = s.doc_mut().unwrap().add(&Space::Model, common, EntityKind::Unknown(unknown)).unwrap();
    (s, line, proxy)
}

#[test]
fn erase_takes_a_proxy_but_move_does_not() {
    let (mut s, line, _) = proxy_drawing();
    // No command running: a click still leaves the proxy out, so nothing is picked up to edit.
    s.idle_click(Vec2::new(5.0, 5.0), false).unwrap();
    assert_eq!(s.selection(), Vec::<Handle>::new());
    // MOVE's "Select objects" leaves it out too.
    s.start("move").unwrap();
    // A window round both: the line moves, the proxy stays where it is.
    s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
    s.input(Input::Point(Vec2::new(11.0, 6.0))).unwrap();
    assert_eq!(s.selection(), vec![line], "the window took the line and left the proxy");
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 20.0))).unwrap();
    assert!(matches!(&s.doc().unwrap().entity(line).unwrap().kind, EntityKind::Line(l) if l.a.y == 20.0), "the line in the window moved");
    let (mut s, line, proxy) = proxy_drawing();
    // ERASE's takes it, by a pick and by a window, and takes the line with it.
    s.start("erase").unwrap();
    s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    s.input(Input::Enter).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none(), "the proxy is erased");
    assert!(d.entity(line).is_some(), "the line is not");
    let (mut s, line, proxy) = proxy_drawing();
    s.start("erase").unwrap();
    s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
    s.input(Input::Point(Vec2::new(11.0, 6.0))).unwrap();
    s.input(Input::Enter).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none() && d.entity(line).is_none(), "a window round both erases both");
    // Once the command is over, proxies are out of selections again.
    let (mut s, _, _) = proxy_drawing();
    s.idle_click(Vec2::new(5.0, 5.0), false).unwrap();
    assert_eq!(s.selection(), Vec::<Handle>::new());
}

#[test]
fn explode_turns_a_proxy_into_its_picture() {
    let (mut s, line, proxy) = proxy_drawing();
    s.start("explode").unwrap();
    s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    s.input(Input::Enter).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none(), "the proxy is gone");
    assert!(d.entity(line).is_some(), "the line stays");
    let lines: Vec<_> = d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 5.0 && l.b.y == 5.0)).collect();
    assert_eq!(lines.len(), 1, "its picture is an ordinary line now");
    assert_eq!(lines[0].common.color, cadcraft_doc::color::Color::Index(4), "ByBlock in the picture is the proxy's colour");
    // By handle, as a script does.
    let (mut s, _, proxy) = proxy_drawing();
    let r = s.execute("explode", &json!({"handles": [proxy.hex()]})).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(1));
    assert!(s.doc().unwrap().entity(proxy).is_none());
}

#[test]
fn explode_has_xp_and_xplode_aliases() {
    for alias in ["x", "xp", "XP", "xplode"] {
        assert_eq!(crate::cmd::resolve_alias(alias), "explode", "{alias}");
    }
}

#[test]
fn additional_tools_keeps_compatible_command_ids() {
    assert_eq!(crate::cmd::resolve_alias("-blockreplace"), "blockreplace");
    for id in [
        "blockreplace",
        "burst",
        "breakline",
        "mocoro",
        "txt2mtxt",
        "justifytext",
        "scaletext",
        "tcase",
        "tcount",
        "torient",
        "textfit",
        "alignspace",
    ] {
        let command = crate::cmd::find_command(id).expect("existing command id");
        assert!(command.menu.contains(&"Additional Tools"), "{id}: {:?}", command.menu);
        assert!(!command.menu.contains(&"Express Tools"));
    }
}

/// ZOOM's fits near the limits of an f64 (#3812). The 5% margin, or the view's twist, can overflow
/// corners of the box being fitted; the corners lost to it used to be dropped, and the view went
/// to the origin at height 1e-9 (none left) or to a fragment of the box (some left). Finite
/// corners further apart than a number holds made a span capped at f64::MAX, and the view framed
/// part of the box. Now such a fit keeps the view and says so. Fits whose boxes and heights a
/// number holds are unchanged; OPEN's now divides before multiplying, and OPEN and ZOOM Extents
/// drop a margin that alone would overflow the height.
mod zoom_fit_overflow {
    use super::*;
    use serde_json::Value;

    const TURN: f64 = std::f64::consts::FRAC_PI_4;
    /// Its box, padded, overflows (x is +-inf), so no corner of the padded box survives a turn.
    /// Unpadded, its corners are finite, turned or not, but further apart than a number holds.
    const MAX_SPAN: [(f64, f64); 2] = [(-f64::MAX, 1e300), (f64::MAX, 1e300)];
    /// Its box, padded or not, is finite; turned by TURN, (1.3e308, 1.3e308) has y = inf.
    const TURN_OVERFLOW: [(f64, f64); 2] = [(1.2e308, 1.3e308), (1.3e308, 1.3e308)];
    /// Its corners are finite, padded or not, but 2e308 apart (FredApps' review). Turned by TURN
    /// they are about 1.41e308 apart, which a number holds.
    const WIDE: [(f64, f64); 2] = [(-1e308, 0.0), (1e308, 0.0)];
    const START: View = View { center: Vec2 { x: 50.0, y: 25.0 }, height: 60.0, twist: 0.0 };
    const ZOOM_REFUSED: &str = "Too large to fit in the view; the view is unchanged.";
    const ZOOM_TOO_SMALL: &str = "Too small to show in the view; the view is unchanged.";
    const OPEN_REFUSED: &str = "The drawing is too large to fit in the view.";

    /// A drawing holding the line, its active tile turned by `twist` (OPEN keeps that twist), and
    /// with `xref` an xref whose file is missing (the xref pass then fits the host's extents).
    fn drawing(l: [(f64, f64); 2], twist: f64, xref: bool) -> (cadcraft_doc::Drawing, cadcraft_doc::Handle) {
        let mut d = cadcraft_doc::Drawing::new_imperial();
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(l[0].0, l[0].1, 0.0), b: cadcraft_geom::Vec3::new(l[1].0, l[1].1, 0.0) };
        let h = d.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
        d.vports.retain(|c| !c.is_active());
        if twist != 0.0 {
            let tile =
                cadcraft_doc::VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: START.center, height: START.height, aspect: 1.5, twist };
            d.vports.insert(0, cadcraft_doc::VportConfig { name: cadcraft_doc::VportConfig::ACTIVE.into(), tiles: vec![tile] });
        }
        if xref {
            let mut x = cadcraft_doc::Block::new("XR");
            x.xref_path = Some("zoom-fit-overflow-missing-xref.dxf".into());
            d.blocks.insert("XR".into(), std::sync::Arc::new(x));
        }
        (d, h)
    }

    fn session() -> Session {
        let mut s = Session::new();
        s.viewport_px = (1500.0, 1000.0);
        s
    }

    /// What a ZOOM did: the view before and after, whether the command line says the fit was
    /// refused, and the message ZOOM's result returns (none from Dynamic's overview, which the
    /// prompt starts).
    struct Zoomed {
        before: View,
        after: View,
        said: bool,
        replied: Option<String>,
    }

    /// Run ZOOM `mode` on the line in a view at START turned by `twist`.
    fn zoom(l: [(f64, f64); 2], twist: f64, mode: &str) -> Zoomed {
        let mut s = session();
        let (d, h) = drawing(l, twist, false);
        s.open_drawing(d, "zoom.dxf", None);
        s.state_mut().unwrap().set_view_quiet(View { twist, ..START });
        let before = s.state().unwrap().view();
        let echoed = s.log.len();
        let r = match mode {
            // The overview Dynamic starts with.
            "dynamic" => {
                s.start("zoom.dynamic").unwrap();
                Value::Null
            }
            "window" => {
                let p = |(x, y): (f64, f64)| json!([x, y]);
                s.execute("zoom", &json!({ "mode": "window", "p1": p(l[0]), "p2": p(l[1]) })).unwrap()
            }
            _ => s.execute("zoom", &json!({ "mode": mode, "handles": [h.hex()] })).unwrap(),
        };
        let after = s.state().unwrap().view();
        let said = s.log[echoed..].iter().any(|m| m == ZOOM_REFUSED);
        Zoomed { before, after, said, replied: r.get("refused").and_then(Value::as_str).map(String::from) }
    }

    #[test]
    fn a_fit_whose_turned_box_overflows_keeps_the_view_and_says_so() {
        let cases: &[([(f64, f64); 2], f64, &[&str])] = &[
            // Object, All and Dynamic pad the box, and no corner of it survives the turn: the
            // view went to the origin at height 1e-9. Extents fits the box unpadded: its turned
            // corners are finite (about +-1.27e308), further apart than a number holds, and the
            // capped span times 1.05 overflowed, so the view was refused without a word.
            (MAX_SPAN, TURN, &["object", "all", "dynamic", "extents"]),
            // Some corners survive: the view showed part of the line, at worst one end point.
            (TURN_OVERFLOW, TURN, &["object", "all", "dynamic", "extents", "window"]),
            // Not turned, the padded box is +-inf: the view stayed without a word. Unpadded
            // (Extents), the span was capped at f64::MAX and the view framed part of the line.
            (MAX_SPAN, 0.0, &["object", "all", "dynamic", "extents"]),
            // Finite corners 2e308 apart: the span was capped at f64::MAX, and the view framed
            // the middle of the line.
            (WIDE, 0.0, &["object", "all", "dynamic", "extents", "window"]),
        ];
        for (l, twist, modes) in cases {
            for mode in *modes {
                let z = zoom(*l, *twist, mode);
                assert_eq!((z.after, z.said), (z.before, true), "{mode} {l:?} twist {twist}");
                // The result says it too, for automation (Dynamic's overview has none).
                let replied = if *mode == "dynamic" { None } else { Some(ZOOM_REFUSED.to_string()) };
                assert_eq!(z.replied, replied, "{mode} {l:?} twist {twist}");
            }
        }
    }

    #[test]
    fn fits_a_number_holds_still_move_the_view() {
        // The line whose turn overflows fits whole when the view is not turned.
        for mode in ["object", "all", "dynamic", "extents", "window"] {
            let z = zoom(TURN_OVERFLOW, 0.0, mode);
            assert!(z.after != z.before && !z.said && z.replied.is_none(), "{mode}: {:?}", z.after);
            let half = z.after.height * 1.5 / 2.0;
            assert!(z.after.center.x - half <= 1.2e308 + 1e295 && z.after.center.x + half >= 1.3e308 - 1e295, "{mode}: {:?}", z.after);
        }
        // The wide line turned: its box on screen is about 1.41e308 across, which fits.
        let z = zoom(WIDE, TURN, "extents");
        assert!(z.after != z.before && !z.said && z.replied.is_none(), "{:?}", z.after);
        // An ordinary drawing in a turned view.
        let z = zoom([(0.0, 0.0), (100.0, 0.0)], TURN, "object");
        assert!(z.after != z.before && !z.said && z.after.twist == TURN, "{:?}", z.after);
        assert!(z.after.center.near(Vec2::new(50.0, 0.0), 1e-9), "{:?}", z.after);
    }

    /// OPEN of a drawing with no saved view: the view it opens on, and whether the command line
    /// says the fit was refused.
    fn open(l: [(f64, f64); 2], twist: f64) -> (View, bool) {
        let mut s = session();
        let (d, _) = drawing(l, twist, false);
        let i = s.open_drawing(d, "open.dxf", None);
        (s.docs[i].view(), s.log.iter().any(|m| m == OPEN_REFUSED))
    }

    /// The xref pass after OPEN on its own: the drawing opened, then moved to START (at the
    /// view's twist) so that the pass's fit shows; the view after the pass, and whether the pass
    /// says its fit was refused.
    fn xref_pass(l: [(f64, f64); 2], twist: f64) -> (View, bool) {
        let mut s = session();
        let (d, _) = drawing(l, twist, true);
        let i = s.open_drawing(d, "open.dxf", None);
        s.state_mut().unwrap().set_view_quiet(View { twist, ..START });
        let echoed = s.log.len();
        crate::cmd::blocks::xref::after_open(&mut s, i);
        (s.docs[i].view(), s.log[echoed..].iter().any(|m| m == OPEN_REFUSED))
    }

    #[test]
    fn open_fits_a_drawing_wider_than_max_over_the_canvas_height() {
        // 1e307 wide: the fit used to multiply by the canvas height (1000 px) first, overflow and
        // be refused, leaving the new-drawing view (6, 4.5) at height 10 (OPEN) or the view
        // before (the xref pass). Now the whole line is in the view, which is no more than
        // twice as wide as the line.
        for (path, (v, said)) in [("open", open(TURN_OVERFLOW, 0.0)), ("xref", xref_pass(TURN_OVERFLOW, 0.0))] {
            assert!(!said, "{path}");
            assert!(v.center.near(Vec2::new(1.25e308, 1.3e308), 1e293), "{path}: {v:?}");
            let width = v.height * 1.5;
            assert!((1e307..2e307).contains(&width), "{path}: {v:?}");
        }
    }

    #[test]
    fn open_keeps_the_twist_and_says_so_when_the_fit_is_refused() {
        // The turned box is wider than a number holds: OPEN's fit is refused, and the drawing
        // opened with twist 0, losing its tile's. Turned, one corner overflows: the drawing
        // opened on one end of the line at height 1e-6.
        for l in [MAX_SPAN, TURN_OVERFLOW] {
            assert_eq!(open(l, TURN), (View { twist: TURN, ..View::default() }, true), "{l:?}");
            // The xref pass keeps the view it finds. Its xref is missing, so the extents are the
            // ones OPEN said were too large: the pass does not say it again.
            assert_eq!(xref_pass(l, TURN), (View { twist: TURN, ..START }, false), "{l:?}");
        }
    }

    /// FredApps' review: every corner finite, the horizontal span not. OPEN used to take the span
    /// capped at f64::MAX, scale it to the canvas and open on the middle of the line.
    #[test]
    fn open_refuses_finite_corners_further_apart_than_a_number_holds() {
        assert_eq!(open(WIDE, 0.0), (View::default(), true));
        assert_eq!(xref_pass(WIDE, 0.0), (START, false));
        // The same across: finite corners, a vertical span a number can't hold.
        let tall = [(0.0, -1e308), (0.0, 1e308)];
        assert_eq!(open(tall, 0.0), (View::default(), true));
        let z = zoom(tall, 0.0, "extents");
        assert!(z.said && z.after == z.before, "{:?}", z.after);
        // Turned, the same line's box on screen is a number across, and OPEN fits it whole.
        let (v, said) = open(WIDE, TURN);
        assert!(!said && v.twist == TURN && v.center.near(Vec2::ZERO, 1e293), "{v:?}");
        assert!(v.height >= 1e308 * std::f64::consts::FRAC_1_SQRT_2, "{v:?}");
    }

    /// A box whose height a number holds, but not with the margin: OPEN (10%) refused it while
    /// ZOOM Extents (5%) fitted it, and above f64::MAX / 1.05 both refused it. Both now fit it
    /// with no room to spare, and so refuse the same boxes.
    #[test]
    fn open_and_extents_drop_a_margin_that_would_overflow() {
        // An ordinary box keeps room to spare around it, in OPEN and in ZOOM Extents.
        let low = [(0.0, 0.0), (0.0, 1000.0)];
        assert!(open(low, 0.0).0.height > 1000.0);
        assert!(zoom(low, 0.0, "extents").after.height > 1000.0);
        let tall = [(0.0, 0.0), (0.0, 1.75e308)];
        let (v, said) = open(tall, 0.0);
        assert!(!said && v.height >= 1.75e308 && v.center.near(Vec2::new(0.0, 0.875e308), 1e293), "{v:?}");
        let z = zoom(tall, 0.0, "extents");
        assert!(!z.said && z.replied.is_none() && z.after.height >= 1.75e308, "{:?}", z.after);
    }

    /// The toolbar, the menus and a typed command start ZOOM through `start`, which echoes a
    /// command's `message`: a refused fit says so once, in the log, not again from its result.
    #[test]
    fn a_refused_fit_started_as_a_command_is_said_once() {
        for name in ["zoom.extents", "zoom.all"] {
            let mut s = session();
            let (d, _) = drawing(MAX_SPAN, TURN, false);
            s.open_drawing(d, "zoom.dxf", None);
            s.state_mut().unwrap().set_view_quiet(View { twist: TURN, ..START });
            let echoed = s.log.len();
            s.start(name).unwrap();
            let said = s.log[echoed..].iter().filter(|m| *m == ZOOM_REFUSED).count();
            assert_eq!(said, 1, "{name}: {:?}", &s.log[echoed..]);
        }
    }

    /// A locked viewport keeps its scale, so a tiny window asks for a sheet view too small to
    /// keep: ZOOM said the window was too large.
    #[test]
    fn a_locked_viewport_refusing_a_tiny_view_says_it_is_too_small() {
        let mut s = session();
        s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
        // 1e6 drawing units across 100 sheet units: a 1e-9 high model view is 1e-13 on the sheet.
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    v.view_height = 1e6;
                    v.locked = true;
                }
            })
            .unwrap();
        s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
        let before = s.state().unwrap().view();
        let echoed = s.log.len();
        let r = s.execute("zoom", &json!({ "mode": "window", "p1": [0, 0], "p2": [1e-12, 1e-12] })).unwrap();
        assert_eq!(s.state().unwrap().view(), before);
        assert_eq!(r["refused"], ZOOM_TOO_SMALL);
        // Not `message`: whoever runs the command echoes that, and the fit already did.
        assert!(r.get("message").is_none(), "{r}");
        let said = &s.log[echoed..];
        assert!(said.iter().any(|m| m == ZOOM_TOO_SMALL) && !said.iter().any(|m| m == ZOOM_REFUSED), "{said:?}");
    }

    /// BEDIT fits the block's objects and then zooms out for room around them. Objects too large
    /// for a view keep the view the editor starts from, as the command line says, rather than
    /// being zoomed out from it.
    #[test]
    fn bedit_keeps_the_view_when_the_block_is_too_large_for_one() {
        let mut s = session();
        let (mut d, _) = drawing([(0.0, 0.0), (1.0, 0.0)], 0.0, false);
        let mut b = cadcraft_doc::Block::new("B");
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(WIDE[0].0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(WIDE[1].0, 0.0, 0.0) };
        b.entities.push(cadcraft_doc::Entity::new(d.new_handle(), EntityKind::Line(line)));
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        s.open_drawing(d, "bedit.dxf", None);
        let echoed = s.log.len();
        s.execute("bedit", &json!({ "name": "B" })).unwrap();
        assert!(s.log[echoed..].iter().any(|m| m == ZOOM_REFUSED), "{:?}", s.log);
        // The editor starts from the default view (it clears the drawing's views).
        assert_eq!(s.state().unwrap().view(), View::default());
    }

    /// A block whose fit is taller than `zoom_about` keeps: the fit stays, as the fit made it,
    /// instead of being cut down to that height. A block whose fit is under it gets its room, up
    /// to that height (never less than the fit); an ordinary block gets all of it.
    #[test]
    fn bedit_keeps_a_fit_that_the_room_around_it_would_cut_down() {
        let view_after_bedit = |len: f64| {
            let mut s = session();
            let (mut d, _) = drawing([(0.0, 0.0), (1.0, 0.0)], 0.0, false);
            let mut b = cadcraft_doc::Block::new("B");
            let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(0.0, len, 0.0) };
            b.entities.push(cadcraft_doc::Entity::new(d.new_handle(), EntityKind::Line(line)));
            d.blocks.insert("B".into(), std::sync::Arc::new(b));
            s.open_drawing(d, "bedit.dxf", None);
            let echoed = s.log.len();
            s.execute("bedit", &json!({ "name": "B" })).unwrap();
            assert!(!s.log[echoed..].iter().any(|m| m == ZOOM_REFUSED), "{:?}", s.log);
            let after = s.state().unwrap().view();
            // The fit alone, in the same editor.
            s.zoom_extents().unwrap();
            (after, s.state().unwrap().view())
        };
        // Large: fitted, and not cut down to the cap.
        let (after, fit) = view_after_bedit(1e13);
        assert!(after.height >= 1e13 && after == fit, "{after:?} {fit:?}");
        // The fit is under the cap, the fit with all its room is over it: room up to the cap.
        let (after, fit) = view_after_bedit(8.5e11);
        assert!(after.height > fit.height && after.height <= 1e12, "{after:?} {fit:?}");
        // Ordinary: the fit, and room around it (a third more).
        let (after, fit) = view_after_bedit(100.0);
        assert!(after.height > fit.height * 1.3 && after.height < fit.height * 1.4, "{after:?} {fit:?}");
        // About the view's centre: the block stays where the fit put it.
        assert!(after.center.near(fit.center, 1e-6), "{after:?} {fit:?}");
    }

    /// VIEW Window in a turned view: a window whose corner overflows once turned is refused, as
    /// one too large; the box left without that corner was saved as the view (part of the window).
    #[test]
    fn view_window_refuses_a_window_that_loses_a_corner_when_turned() {
        let mut s = session();
        let (d, _) = drawing([(0.0, 0.0), (1.0, 0.0)], TURN, false);
        s.open_drawing(d, "view.dxf", None);
        let r = s.execute("view", &json!({ "option": "window", "name": "FAR", "p1": [1.2e308, 1.2e308], "p2": [1.3e308, 1.3e308] }));
        assert_eq!(r.unwrap_err().to_string(), "The window is too large for a twisted view.");
        assert!(s.doc().unwrap().views.is_empty());
    }
}

#[test]
fn explode_takes_every_proxy_with_the_proxies_option() {
    // As a script: explode {"proxies": true}.
    let (mut s, line, proxy) = proxy_drawing();
    let r = s.execute("explode", &json!({"proxies": true})).unwrap();
    assert_eq!(r["exploded"], 1);
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none() && d.entity(line).is_some(), "only the proxy went");
    assert_eq!(d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 5.0)).count(), 1);
    assert_eq!(s.execute("explode", &json!({"proxies": true})).unwrap()["exploded"], 0, "nothing left to explode");
    // One UNDO brings the proxy back.
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(proxy).is_some(), "undone");
    // At the prompt: the Proxies option, typed.
    let (mut s, line, proxy) = proxy_drawing();
    s.start("explode").unwrap();
    s.cmdline("proxies").unwrap();
    assert!(s.running.is_none(), "the command is over");
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none() && d.entity(line).is_some());
}

#[test]
fn a_typed_window_takes_a_proxy_at_erase_and_explode_alike() {
    // `W` then two points, as typed, selects what the same window dragged does: the proxy too.
    for command in ["erase", "explode"] {
        let (mut s, line, proxy) = proxy_drawing();
        s.start(command).unwrap();
        s.cmdline("w").unwrap();
        s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
        s.input(Input::Point(Vec2::new(11.0, 6.0))).unwrap();
        s.input(Input::Enter).unwrap();
        let d = s.doc().unwrap();
        assert!(d.entity(proxy).is_none(), "{command}: the typed window takes the proxy");
        if command == "erase" {
            assert!(d.entity(line).is_none(), "erase: and the line");
        }
    }
    // MOVE's typed window still leaves it.
    let (mut s, line, _proxy) = proxy_drawing();
    s.start("move").unwrap();
    s.cmdline("w").unwrap();
    s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
    s.input(Input::Point(Vec2::new(11.0, 6.0))).unwrap();
    assert_eq!(s.selection(), vec![line], "the typed window took the line and left the proxy");
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 20.0))).unwrap();
    assert!(matches!(&s.doc().unwrap().entity(line).unwrap().kind, EntityKind::Line(l) if l.a.y == 20.0), "and moved the line");
}
