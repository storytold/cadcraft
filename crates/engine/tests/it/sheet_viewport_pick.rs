//! A layout's own paper-space viewport (id 1) stands for the sheet. Its frame is not drawn,
//! plotted or counted in the extents, so no pick, selection or object snap takes it either; the
//! layout's other viewports stay as selectable as before. A drawing from another program has the
//! id-1 viewport as an ordinary entity of the layout.

use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Layout, Line, Space, Viewport};
use cadcraft_engine::{select, snap};
use cadcraft_geom::{Bounds2, Vec2, Vec3};

struct Sheet {
    d: Drawing,
    space: Space,
    sheet: Handle,
    inner: Handle,
    line: Handle,
}

/// Layout `L`: the sheet viewport (id 1, 90 x 60 centred at 45,30, so its frame runs 0..90 by
/// 0..60), an ordinary viewport (id 2, 40 x 20 at the same centre) and a line at y = 10.
fn sheet() -> Sheet {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("L", 1)].into();
    let space = Space::Paper("L".into());
    let vp = |id: u32, w: f64, h: f64| Viewport {
        center: Vec3::new(45.0, 30.0, 0.0),
        width: w,
        height: h,
        view_center: Vec2::new(45.0, 30.0),
        view_height: h,
        id,
        ..Viewport::default()
    };
    let sheet = d.add(&space, Common::default(), EntityKind::Viewport(vp(1, 90.0, 60.0))).unwrap();
    let inner = d.add(&space, Common::default(), EntityKind::Viewport(vp(2, 40.0, 20.0))).unwrap();
    let line = d.add(&space, Common::default(), EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(30.0, 10.0, 0.0) })).unwrap();
    Sheet { d, space, sheet, inner, line }
}

fn b(x0: f64, y0: f64, x1: f64, y1: f64) -> Bounds2 {
    Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1))
}

#[test]
fn a_pick_on_the_sheet_frame_takes_nothing_but_the_other_viewport_is_picked() {
    let s = sheet();
    // On the left edge of the sheet frame, and at its corner.
    assert_eq!(select::pick(&s.d, &s.space, Vec2::new(0.0, 30.0), 1.0), None);
    assert_eq!(select::pick(&s.d, &s.space, Vec2::new(0.0, 0.0), 1.0), None);
    assert!(select::pick_all(&s.d, &s.space, Vec2::new(0.0, 30.0), 1.0).is_empty());
    assert!(select::pick_all(&s.d, &s.space, Vec2::new(0.0, 0.0), 1.0).is_empty());
    // The ordinary viewport's frame, and the line, are picked.
    assert_eq!(select::pick(&s.d, &s.space, Vec2::new(25.0, 30.0), 1.0), Some(s.inner));
    assert_eq!(select::pick(&s.d, &s.space, Vec2::new(20.0, 10.0), 1.0), Some(s.line));
}

#[test]
fn windows_crossings_fences_and_polygons_leave_the_sheet_frame_out() {
    let s = sheet();
    let all = b(-5.0, -5.0, 95.0, 65.0);
    for crossing in [false, true] {
        let got = select::select_window(&s.d, &s.space, all, crossing);
        assert!(!got.contains(&s.sheet), "window, crossing {crossing}: {got:?}");
        assert!(got.contains(&s.inner) && got.contains(&s.line), "window, crossing {crossing}: {got:?}");
    }
    // A crossing window that touches only the sheet frame.
    assert!(select::select_window(&s.d, &s.space, b(-3.0, 28.0, 3.0, 32.0), true).is_empty());
    let fence = select::select_fence(&s.d, &s.space, &[Vec2::new(-5.0, 30.0), Vec2::new(95.0, 30.0)]);
    assert!(!fence.contains(&s.sheet) && fence.contains(&s.inner), "{fence:?}");
    let poly = [Vec2::new(-5.0, -5.0), Vec2::new(95.0, -5.0), Vec2::new(95.0, 65.0), Vec2::new(-5.0, 65.0)];
    for crossing in [false, true] {
        let got = select::select_polygon(&s.d, &s.space, &poly, crossing);
        assert!(!got.contains(&s.sheet) && got.contains(&s.inner), "polygon, crossing {crossing}: {got:?}");
    }
}

#[test]
fn object_snap_does_not_reach_the_sheet_frame() {
    let s = sheet();
    let at = |p: Vec2, modes: u32| snap::osnap(&s.d, &s.space, p, 1.0, modes, None, false);
    for modes in [snap::mode::END, snap::mode::MID, snap::mode::NEA] {
        assert!(at(Vec2::new(0.0, 0.0), modes).is_none(), "the sheet's corner, mode {modes}");
        assert!(at(Vec2::new(0.0, 30.0), modes).is_none(), "the sheet's edge, mode {modes}");
    }
    // The ordinary viewport's corner still snaps.
    let hit = at(Vec2::new(25.0, 20.0), snap::mode::END).expect("a corner of the other viewport");
    assert_eq!(hit.point, Vec2::new(25.0, 20.0));
}

#[test]
fn select_all_and_quick_select_leave_the_sheet_viewport_out() {
    let s0 = sheet();
    let mut s = cadcraft_engine::Session::new();
    s.open_drawing(s0.d, "t.dxf", None);
    s.execute("layout.set", &serde_json::json!({ "name": "L" })).unwrap();
    assert_eq!(s.state().unwrap().space, s0.space);
    s.execute("selectall", &serde_json::json!({})).unwrap();
    let all = s.selection();
    assert!(!all.contains(&s0.sheet) && all.contains(&s0.inner) && all.contains(&s0.line), "{all:?}");
    s.execute("qselect", &serde_json::json!({ "applyTo": "drawing", "mode": "new" })).unwrap();
    let got = s.selection();
    assert!(!got.contains(&s0.sheet) && got.contains(&s0.inner), "{got:?}");
}

#[test]
fn naming_the_sheet_viewport_by_handle_does_not_select_it() {
    let s0 = sheet();
    let mut s = cadcraft_engine::Session::new();
    s.open_drawing(s0.d, "t.dxf", None);
    s.execute("layout.set", &serde_json::json!({ "name": "L" })).unwrap();
    s.execute("select", &serde_json::json!({ "handles": [s0.sheet.hex(), s0.inner.hex()] })).unwrap();
    assert_eq!(s.selection(), vec![s0.inner]);
}

/// A VIEWPORT record in model space (a file from another program can hold one, with id 1) is not
/// a layout's own viewport: it is an ordinary object there, and is picked, selected and snapped to.
#[test]
fn a_viewport_with_id_1_in_model_space_is_an_ordinary_object() {
    let mut d = Drawing::new_metric();
    let vp = Viewport {
        center: Vec3::new(45.0, 30.0, 0.0),
        width: 90.0,
        height: 60.0,
        view_center: Vec2::new(45.0, 30.0),
        view_height: 60.0,
        id: 1,
        ..Viewport::default()
    };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Viewport(vp)).unwrap();
    assert_eq!(select::pick(&d, &Space::Model, Vec2::new(0.0, 30.0), 1.0), Some(h));
    assert_eq!(select::pick_all(&d, &Space::Model, Vec2::new(0.0, 30.0), 1.0), vec![h]);
    assert_eq!(select::select_window(&d, &Space::Model, b(-5.0, -5.0, 95.0, 65.0), false), vec![h]);
    assert_eq!(select::select_window(&d, &Space::Model, b(-3.0, 28.0, 3.0, 32.0), true), vec![h]);
    assert_eq!(select::select_fence(&d, &Space::Model, &[Vec2::new(-5.0, 30.0), Vec2::new(5.0, 30.0)]), vec![h]);
    assert!(snap::osnap(&d, &Space::Model, Vec2::new(0.0, 0.0), 1.0, snap::mode::END, None, false).is_some());
    let mut s = cadcraft_engine::Session::new();
    s.open_drawing(d, "t.dxf", None);
    s.execute("selectall", &serde_json::json!({})).unwrap();
    assert_eq!(s.selection(), vec![h]);
    s.execute("select", &serde_json::json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(s.selection(), vec![h]);
    s.execute("qselect", &serde_json::json!({ "applyTo": "drawing", "mode": "new" })).unwrap();
    assert_eq!(s.selection(), vec![h]);
}

/// A handle names its object wherever it lives: from model space, a layout's own viewport is
/// still not taken, by the space that holds it and not the one being edited.
#[test]
fn naming_a_layouts_sheet_viewport_by_handle_from_model_space_does_not_select_it() {
    let s0 = sheet();
    let mut s = cadcraft_engine::Session::new();
    s.open_drawing(s0.d, "t.dxf", None);
    assert_eq!(s.state().unwrap().space, Space::Model);
    s.execute("select", &serde_json::json!({ "handles": [s0.sheet.hex(), s0.inner.hex()] })).unwrap();
    assert_eq!(s.selection(), vec![s0.inner]);
}

/// A proxy that draws something on a layout, with the layout's own viewport: ERASE's "Select
/// objects" takes the proxy (main's rule) and still leaves the sheet viewport out (this one); with
/// no command running a click on the proxy takes nothing. The rules test different kinds (a proxy
/// is `Unknown`, the sheet viewport a `Viewport`), so neither changes the other.
#[test]
fn erase_on_a_layout_takes_a_drawn_proxy_and_leaves_the_sheet_viewport() {
    use cadcraft_doc::{Entity, Unknown};
    use cadcraft_engine::Input;
    let s0 = sheet();
    let mut d = s0.d;
    let drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(10.0, 40.0, 0.0), b: Vec3::new(30.0, 40.0, 0.0) }));
    let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
    let proxy = d.add(&s0.space, Common::default(), EntityKind::Unknown(unknown)).unwrap();
    let mut s = cadcraft_engine::Session::new();
    s.open_drawing(d, "t.dxf", None);
    s.execute("layout.set", &serde_json::json!({ "name": "L" })).unwrap();
    // No command running: the proxy is not picked up.
    s.idle_click(Vec2::new(20.0, 40.0), false).unwrap();
    assert!(s.selection().is_empty(), "{:?}", s.selection());
    // ERASE: a window round the whole sheet takes the proxy and everything but the sheet viewport.
    s.start("erase").unwrap();
    s.input(Input::Point(Vec2::new(-5.0, -5.0))).unwrap();
    s.input(Input::Point(Vec2::new(95.0, 65.0))).unwrap();
    s.input(Input::Enter).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(proxy).is_none(), "ERASE took the proxy on the layout");
    assert!(d.entity(s0.line).is_none() && d.entity(s0.inner).is_none(), "and the other objects");
    assert!(d.entity(s0.sheet).is_some(), "the sheet viewport is left");
}
