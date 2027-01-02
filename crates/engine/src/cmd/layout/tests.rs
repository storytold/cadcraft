use super::*;

fn session_with_model() -> Session {
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("circle 50,25 20").unwrap();
    s
}

fn viewports(s: &Session, layout: &str) -> Vec<(Handle, Viewport)> {
    s.doc()
        .unwrap()
        .layout(layout)
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((e.handle, v.clone())) } else { None })
        .collect()
}

#[test]
fn new_layout_gets_viewport_zoomed_to_extents() {
    let mut s = session_with_model();
    let r = s.execute("layout.new", &json!({})).unwrap();
    assert_eq!(r["name"], "Layout3");
    let vps = viewports(&s, "Layout3");
    assert_eq!(vps.len(), 1);
    let (_, v) = &vps[0];
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout3").unwrap();
    assert!((v.width - sheet.printable.width()).abs() < 1e-9 && (v.height - sheet.printable.height()).abs() < 1e-9);
    assert!(v.id >= 2);
    // Model extents (0,0)..(100,45) are centred and fully visible.
    assert!(v.view_center.near(Vec2::new(50.0, 22.5), 1e-6));
    let model_w = v.view_height * v.width / v.height;
    assert!(model_w >= 100.0 && v.view_height >= 45.0);
    // The render shows model geometry inside the viewport only.
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Paper("Layout3".into()), &cadcraft_render::Options::default());
    let rect = Bounds2::new(v.center.xy() - Vec2::new(v.width, v.height) / 2.0, v.center.xy() + Vec2::new(v.width, v.height) / 2.0).expand(1e-9);
    let content: Vec<_> = list.prims.iter().filter(|p| p.handle == cadcraft_render::VIEWPORT_CONTENT).collect();
    assert!(content.len() >= 2);
    assert!(content.iter().all(|p| list.points(p).iter().all(|q| rect.contains(*q))));
    assert!(list.sheet.is_some());
    // Undo removes the layout.
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("Layout3").is_none());
}

#[test]
fn rename_keeps_the_active_layout_whatever_its_case() {
    let mut s = session_with_model();
    s.doc_mut().unwrap().active_layout = Some("layout1".into());
    s.execute("layout.rename", &json!({"from": "Layout1", "to": "Sheet A"})).unwrap();
    assert_eq!(s.doc().unwrap().active_layout.as_deref(), Some("Sheet A"));
}

#[test]
fn rename_copy_delete() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("layout.rename", &json!({"to": "Sheet A"})).unwrap();
    assert_eq!(s.space(), Space::Paper("Sheet A".into()));
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "Layout2"})).is_err(), "duplicate");
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "a/b"})).is_err(), "bad char");
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "model"})).is_err(), "reserved");
    s.execute("mview", &json!({"p1": [1, 1], "p2": [5, 4]})).unwrap();
    let r = s.execute("layout.copy", &json!({"from": "Sheet A"})).unwrap();
    assert_eq!(r["name"], "Sheet A (2)");
    let a = viewports(&s, "Sheet A");
    let b = viewports(&s, "Sheet A (2)");
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_ne!(a[0].0, b[0].0, "copied entities get new handles");
    s.execute("layout.delete", &json!({"name": "sheet a"})).unwrap();
    assert_eq!(s.space(), Space::Model, "deleting the current layout returns to Model");
    s.execute("layout", &json!({"option": "delete", "name": "Layout2"})).unwrap();
    assert!(s.execute("layout.delete", &json!({"name": "Sheet A (2)"})).is_err(), "last layout stays");
    let l = s.execute("layout", &json!({"option": "list"})).unwrap();
    assert_eq!(l.as_array().unwrap().len(), 1);
    assert!(s.execute("layout.delete", &json!({"name": "Model"})).is_err());
}

#[test]
fn new_layout_from_the_menu_asks_for_a_name() {
    let mut s = session_with_model();
    s.start("layout.new").unwrap();
    assert_eq!(s.current_prompt().map(|p| p.display()).as_deref(), Some("Enter name of new layout <Layout3>:"));
    s.cmdline("Layout1").unwrap();
    assert!(s.running.is_some(), "a taken name asks again");
    s.cmdline("Sheet A").unwrap();
    // The name is all it asks: no model area, no tab change.
    assert!(s.running.is_none());
    s.start("layout.new").unwrap();
    s.cmdline("").unwrap();
    let d = s.doc().unwrap();
    assert!(d.layout("Sheet A").is_some() && d.layout("Layout3").is_some(), "Enter takes the default name");
}

/// LAYOUT.NEWAREA asks the name, then the area; Enter takes the whole drawing.
#[test]
fn new_layout_from_area_asks_a_name_then_the_area() {
    let mut s = session_with_model();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet A").unwrap();
    assert!(s.running.is_some() && s.current_prompt().is_some_and(|p| p.message.contains("first corner of the model area")));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().layout("Sheet A").is_some());
}

/// The viewport of layout `name`.
fn only_viewport(s: &Session, name: &str) -> Viewport {
    let v = viewports(s, name);
    assert_eq!(v.len(), 1, "one viewport");
    v.into_iter().next().map(|(_, v)| v).unwrap()
}

/// A `window` zooms the new layout's viewport to that part of the model.
#[test]
fn a_new_layout_can_show_a_window_of_the_model() {
    let mut s = session_with_model();
    s.execute("layout.new", &json!({"name": "Sheet W", "window": [[10, 10], [30, 20]]})).unwrap();
    let v = only_viewport(&s, "Sheet W");
    assert!(v.view_center.dist(Vec2::new(20.0, 15.0)) < 1e-9, "centred on the window: {:?}", v.view_center);
    let aspect = v.width / v.height;
    assert!(v.view_height >= 10.0 && v.view_height * aspect >= 20.0, "the whole window is in view");
    assert!(v.view_height <= (10.0_f64).max(20.0 / aspect) * 1.02 + 1e-9, "and not much more: {}", v.view_height);
    // Without a window the viewport shows the model extents, as before.
    s.execute("layout.new", &json!({"name": "Sheet E"})).unwrap();
    let e = only_viewport(&s, "Sheet E");
    assert!(e.view_height > v.view_height * 2.0, "extents are larger than the window");
}

/// A window without area, or not two corners, is an error that leaves no layout behind.
#[test]
fn a_bad_layout_window_adds_no_layout() {
    let mut s = session_with_model();
    let before = s.doc().unwrap().layouts.len();
    for w in [
        json!([[1, 1], [1, 9]]),
        json!([[1, 1], [9, 1]]),
        json!([[1, 1]]),
        json!("all"),
        json!([[1, 1], ["a", 2]]),
        json!([[f64::MAX, 0], [-f64::MAX, 1]]),
    ] {
        assert!(s.execute("layout.new", &json!({"name": "Bad", "window": w})).is_err(), "{w}");
    }
    assert_eq!(s.doc().unwrap().layouts.len(), before, "no layout is left behind");
}

/// The interactive command shows the Model tab, takes two corners and shows the new layout.
#[test]
fn new_layout_picks_the_model_area_in_the_model_tab() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet P").unwrap();
    assert_eq!(s.space(), Space::Model, "the Model tab is shown to pick the area");
    s.cmdline("10,10").unwrap();
    assert!(s.current_prompt().is_some_and(|p| p.message == "Specify opposite corner"));
    // A window without width re-asks for the first corner and adds nothing.
    s.cmdline("10,30").unwrap();
    assert!(s.current_prompt().is_some_and(|p| p.message.contains("first corner")), "{:?}", s.current_prompt().map(|p| p.message));
    assert!(s.doc().unwrap().layout("Sheet P").is_none());
    s.cmdline("10,10").unwrap();
    s.cmdline("30,20").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.space(), Space::Paper("Sheet P".into()), "the new layout is shown");
    let v = only_viewport(&s, "Sheet P");
    assert!(v.view_center.dist(Vec2::new(20.0, 15.0)) < 1e-9, "{:?}", v.view_center);
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("Sheet P").is_none(), "one undo step");
}

/// A tab shown while the corners are picked ends the command instead of reading points in that space.
#[test]
fn new_layout_ends_if_another_tab_is_shown_while_picking() {
    let mut s = session_with_model();
    let before = s.doc().unwrap().layouts.len();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet T").unwrap();
    assert_eq!(s.space(), Space::Model);
    // A tab shown meanwhile: the next point must not be taken for a model corner.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.cmdline("10,10").unwrap();
    assert!(s.running.is_none(), "the command ended");
    assert_eq!(s.layout_space(), Space::Paper("Layout1".into()), "the tab that was shown stays");
    assert_eq!(s.doc().unwrap().layouts.len(), before, "no layout was added");
}

/// MVIEW New makes the viewport as large as the window at the scale, locked, in one undo step.
#[test]
fn mview_new_is_the_window_at_the_scale() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let before = viewports(&s, "Layout1").len();
    // The scale is a name from the drawing's list, a ratio or a number.
    s.doc_mut().unwrap().scales.push(cadcraft_doc::AnnoScale { name: "Detail".into(), paper_units: 1.0, drawing_units: 20.0 });
    for (scale, factor) in [(json!("1:20"), 0.05), (json!("detail"), 0.05), (json!("1:25"), 0.04), (json!(0.1), 0.1)] {
        let r = s.execute("mview", &json!({"option": "new", "window": [[10, 40], [50, 10]], "scale": scale, "at": [5, 4]})).unwrap();
        let v = viewports(&s, "Layout1").pop().unwrap().1;
        assert!((v.width - 40.0 * factor).abs() < 1e-9 && (v.height - 30.0 * factor).abs() < 1e-9, "{scale}: {} x {}", v.width, v.height);
        assert!((v.height / v.view_height - factor).abs() < 1e-9, "{scale}: {}", v.height / v.view_height);
        assert!(v.view_center.near(Vec2::new(30.0, 25.0), 1e-9) && v.center.xy().near(Vec2::new(5.0, 4.0), 1e-9));
        assert!(v.locked && v.id >= 2);
        assert_eq!((&r["locked"], &r["onSheet"]), (&json!(true), &json!(true)), "{r}");
        s.undo().unwrap();
        assert_eq!(viewports(&s, "Layout1").len(), before, "one undo step");
    }
    // Partly off the printable area it is still made, and the result says so.
    let r = s.execute("mview", &json!({"option": "new", "window": [[0, 0], [100, 50]], "scale": 1, "locked": false})).unwrap();
    assert_eq!((&r["locked"], &r["onSheet"]), (&json!(false), &json!(false)), "{r}");
    assert!(!viewports(&s, "Layout1").pop().unwrap().1.locked);
}

/// Without a scale MVIEW New takes the largest of the drawing's scales at which the window fits on
/// the sheet, and a smaller round one when the list has none.
#[test]
fn mview_new_defaults_to_the_largest_scale_that_fits() {
    let mut s = session_with_model();
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap().printable;
    let listed: Vec<f64> = s.doc().unwrap().scales.iter().map(|x| x.paper_units / x.drawing_units).collect();
    let smallest = listed.iter().copied().fold(f64::MAX, f64::min);
    let fits = |w: f64, h: f64, scale: f64| w * scale <= sheet.width() && h * scale <= sheet.height();
    for (w, h) in [(100.0, 45.0), (3.0, 40.0), (0.5, 0.25), (sheet.width() / smallest * 7.0, 10.0), (10.0, sheet.height() / smallest * 5000.0)] {
        let r = s.execute("mview", &json!({"option": "new", "layout": "Layout1", "window": [[0, 0], [w, h]]})).unwrap();
        let scale = r["scale"].as_f64().unwrap();
        assert!(fits(w, h, scale) && r["onSheet"] == true, "{w} x {h}: {r}");
        if fits(w, h, smallest) {
            assert!(listed.contains(&scale), "{w} x {h}: {r}");
            assert!(listed.iter().all(|x| *x <= scale || !fits(w, h, *x)), "{w} x {h}: a larger scale fits: {r}");
        } else {
            assert!(!fits(w, h, scale * 3.0), "{w} x {h}: not much smaller than needed: {r}");
            assert!(r["scaleName"].as_str().unwrap().starts_with("1:"), "{r}");
        }
    }
}

#[test]
fn a_bad_mview_new_adds_no_viewport() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let before = viewports(&s, "Layout1").len();
    let window = json!([[0, 0], [10, 5]]);
    for p in [
        json!({}),
        json!({"window": [[1, 1], [1, 9]]}),
        json!({"window": [[1, 1]]}),
        json!({"window": window, "scale": 0}),
        json!({"window": window, "scale": "1:0"}),
        json!({"window": window, "scale": "big"}),
        json!({"window": window, "scale": 1e300}),
        json!({"window": window, "scale": 1e-300}),
        json!({"window": window, "at": [1]}),
        json!({"window": window, "at": "here"}),
        json!({"window": window, "locked": "yes"}),
        json!({"window": window, "layout": "Nowhere"}),
    ] {
        let mut p = p;
        p["option"] = json!("new");
        assert!(s.execute("mview", &p).is_err(), "{p}");
        assert_eq!(viewports(&s, "Layout1").len(), before, "{p}");
    }
}

/// Typed MVIEW New: the area is picked in the Model tab, then the viewport is placed in the layout.
#[test]
fn mview_new_picks_the_area_in_the_model_tab_then_the_place() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let layout = Space::Paper("Layout1".into());
    let before = viewports(&s, "Layout1").len();
    let asks = |s: &Session, text: &str| s.current_prompt().is_some_and(|p| p.message.contains(text));
    s.start("mview").unwrap();
    s.cmdline("new").unwrap();
    assert_eq!(s.space(), Space::Model, "the Model tab is shown to pick the area");
    // An area without width asks for the first corner again.
    s.cmdline("10,10").unwrap();
    s.cmdline("10,40").unwrap();
    assert!(asks(&s, "first corner of the model area") && s.space() == Space::Model);
    s.cmdline("10,10").unwrap();
    s.cmdline("50,40").unwrap();
    assert!(s.space() == layout && asks(&s, "center of the viewport"));
    // Another scale: a wrong one asks again, and the viewport at the cursor follows the new one.
    s.cmdline("scale").unwrap();
    let _ = s.cmdline("big");
    assert!(asks(&s, "viewport scale"));
    s.cmdline("?").unwrap();
    assert!(asks(&s, "viewport scale"), "the list asks again");
    s.cmdline("1:20").unwrap();
    assert!(asks(&s, "center of the viewport"));
    let shown = s.preview(Vec2::new(3.0, 3.0));
    let Some(EntityKind::LwPolyline(outline)) = shown.first().map(|e| &e.kind) else { panic!("{shown:?}") };
    let corners = Bounds2::from_points(outline.vertices.iter().map(|v| v.p));
    assert!(corners.min.near(Vec2::new(2.0, 2.25), 1e-9) && corners.max.near(Vec2::new(4.0, 3.75), 1e-9), "{corners:?}");
    s.cmdline("5,4").unwrap();
    assert!(s.running.is_none() && s.space() == layout);
    let v = viewports(&s, "Layout1").pop().unwrap().1;
    assert!((v.width - 2.0).abs() < 1e-9 && (v.height - 1.5).abs() < 1e-9 && v.locked, "{} x {}", v.width, v.height);
    assert!(v.center.xy().near(Vec2::new(5.0, 4.0), 1e-9) && v.view_center.near(Vec2::new(30.0, 25.0), 1e-9));
    s.undo().unwrap();
    assert_eq!(viewports(&s, "Layout1").len(), before, "one undo step");
    // Enter puts it in the middle of the printable area.
    for text in ["mview", "new", "10,10", "50,40", ""] {
        s.cmdline(text).unwrap();
    }
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap().printable;
    assert!(s.running.is_none() && viewports(&s, "Layout1").pop().unwrap().1.center.xy().near(sheet.center(), 1e-9));
}

/// The size MVIEW New gives is in the sheet's units, whatever units the drawing shows lengths in, and
/// a size no viewport can have asks for another scale.
#[test]
fn mview_new_tells_the_size_in_paper_units() {
    let mut s = session_with_model();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3", "landscape": true})).unwrap();
    s.execute("units", &json!({"lunits": 4})).unwrap();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    for text in ["mview", "new", "0,0", "3000,2000", "scale", "1:50"] {
        s.cmdline(text).unwrap();
    }
    assert!(s.log.last().is_some_and(|l| l.contains("60 x 40 mm")), "{:?}", s.log.last());
    s.cancel();
    for text in ["mview", "new", "0,0", "3000,0.000001"] {
        s.cmdline(text).unwrap();
    }
    assert!(s.current_prompt().is_some_and(|p| p.message == "Enter viewport scale"), "{:?}", s.log.last());
    s.cmdline("1").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none() && viewports(&s, "Layout1").pop().is_some_and(|(_, v)| v.width == 3000.0));
    assert!(s.log.last().is_some_and(|l| l.contains("outside the printable area")), "{:?}", s.log.last());
}

/// Cancelling MVIEW New shows the layout again; a tab shown meanwhile ends it and stays.
#[test]
fn mview_new_returns_to_the_layout_unless_another_tab_is_shown() {
    let mut s = session_with_model();
    let before = [viewports(&s, "Layout1").len(), viewports(&s, "Layout2").len()];
    for (tab, steps) in [("Layout1", &["10,10"][..]), ("Layout2", &["10,10"]), ("Layout2", &["10,10", "50,40"])] {
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        s.start("mview").unwrap();
        s.cmdline("new").unwrap();
        for text in steps {
            s.cmdline(text).unwrap();
        }
        if tab == "Layout1" {
            s.cancel();
        } else {
            s.execute("layout.set", &json!({"name": tab})).unwrap();
            s.cmdline("5,4").unwrap();
        }
        assert!(s.running.is_none(), "{tab} {steps:?}");
        assert_eq!(s.space(), Space::Paper(tab.into()), "{tab} {steps:?}");
        assert_eq!([viewports(&s, "Layout1").len(), viewports(&s, "Layout2").len()], before, "{tab} {steps:?}");
    }
    // Another tab and back is not the same stay in the Model tab: the first corner is not kept, and
    // the tab that was chosen stays.
    for escape in [false, true] {
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        for text in ["mview", "new", "10,10"] {
            s.cmdline(text).unwrap();
        }
        s.execute("layout.set", &json!({"name": "Layout2"})).unwrap();
        s.execute("layout.set", &json!({"name": "Model"})).unwrap();
        if escape {
            s.cancel()
        } else {
            s.cmdline("50,40").unwrap()
        };
        assert!(s.running.is_none() && s.space() == Space::Model, "escape {escape}");
        assert_eq!([viewports(&s, "Layout1").len(), viewports(&s, "Layout2").len()], before, "escape {escape}");
    }
    // With the layout gone the command ends too.
    s.execute("layout.set", &json!({"name": "Layout2"})).unwrap();
    for text in ["mview", "new", "10,10"] {
        s.cmdline(text).unwrap();
    }
    s.execute("layout.delete", &json!({"name": "Layout2"})).unwrap();
    s.cmdline("50,40").unwrap();
    assert!(s.running.is_none());
    // With the Model tab shown before New there is no layout to place it in.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.start("mview").unwrap();
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    let _ = s.cmdline("new");
    assert!(s.current_prompt().is_some_and(|p| p.message == "Specify corner of viewport"), "no area is asked for");
}

/// The opposite-corner prompt is a window corner, so ortho does not bend it.
#[test]
fn the_opposite_corner_is_not_bent_by_ortho() {
    let mut s = session_with_model();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet O").unwrap();
    s.cmdline("10,10").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(p.corner && p.base == Some(Vec2::new(10.0, 10.0)), "a window's opposite corner prompt");
}

/// Esc puts back the tab the command started in and adds no layout.
#[test]
fn cancelling_new_layout_puts_the_tab_back() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout2"})).unwrap();
    let before = s.doc().unwrap().layouts.len();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet C").unwrap();
    assert_eq!(s.space(), Space::Model);
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(s.space(), Space::Paper("Layout2".into()), "back in the tab it started in: {:?}", s.log);
    assert_eq!(s.doc().unwrap().layouts.len(), before);
    // Esc at the name prompt changes nothing either.
    s.start("layout.newarea").unwrap();
    s.cancel();
    assert_eq!(s.space(), Space::Paper("Layout2".into()));
}

/// Esc after the user chose another tab leaves that tab shown, not the one the command started in.
#[test]
fn cancelling_new_layout_keeps_a_tab_chosen_meanwhile() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout2"})).unwrap();
    s.start("layout.newarea").unwrap();
    s.cmdline("Sheet K").unwrap();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(s.space(), Space::Paper("Layout1".into()), "the tab chosen meanwhile stays: {:?}", s.log);
}
#[test]
fn mview_arrangements_and_interactive() {
    let mut s = session_with_model();
    assert!(s.execute("mview", &json!({"p1": [0, 0], "p2": [1, 1]})).is_err(), "not in model space");
    s.execute("mview", &json!({"layout": "Layout2", "count": 4})).unwrap();
    assert_eq!(viewports(&s, "Layout2").len(), 4);
    s.execute("vports.3", &json!({"layout": "Layout2", "p1": [0, 0], "p2": [9, 6]})).unwrap();
    let v = viewports(&s, "Layout2");
    assert_eq!(v.len(), 7);
    let total: f64 = v[4..].iter().map(|(_, v)| v.width * v.height).sum();
    assert!((total - 54.0).abs() < 1e-9, "three viewports tile the window");
    // Interactive MVIEW: two corners.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.cmdline("mview").unwrap();
    s.cmdline("1,1").unwrap();
    s.cmdline("6,4").unwrap();
    assert!(s.running.is_none());
    let v = viewports(&s, "Layout1");
    assert_eq!(v.len(), 1);
    assert!((v[0].1.width - 5.0).abs() < 1e-9 && (v[0].1.height - 3.0).abs() < 1e-9);
    // MVIEW 2 → arrangement (Enter: Vertical) → Fit (Enter).
    s.cmdline("mview").unwrap();
    s.cmdline("2").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(viewports(&s, "Layout1").len(), 3);
    // One undo step per MVIEW.
    s.undo().unwrap();
    assert_eq!(viewports(&s, "Layout1").len(), 1);
    // In model space the interactive command ends at once.
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.cmdline("vports.4").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn viewport_scale_lock_and_layers() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let r = s.execute("mview", &json!({"p1": [1, 1], "p2": [5, 4]})).unwrap();
    let h = r["viewports"][0].as_str().unwrap().to_string();
    let out = s.execute("viewport.set", &json!({"handle": h, "scale": "1:20", "center": [50, 20]})).unwrap();
    assert!((out[0]["viewHeight"].as_f64().unwrap() - 60.0).abs() < 1e-9);
    assert!((out[0]["scale"].as_f64().unwrap() - 0.05).abs() < 1e-12);
    s.execute("viewport.set", &json!({"handle": h, "locked": true})).unwrap();
    assert!(s.execute("viewport.set", &json!({"handle": h, "scale": 0.1})).is_err(), "locked");
    s.execute("viewport.set", &json!({"handle": h, "scale": 0.1, "locked": false})).unwrap();
    s.execute("vplayer", &json!({"handle": h, "freeze": ["0", "Walls"]})).unwrap();
    s.execute("vplayer", &json!({"handle": h, "thaw": "walls"})).unwrap();
    let v = viewports(&s, "Layout1");
    assert_eq!(v[0].1.frozen_layers, vec!["0".to_string()]);
    s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": "red"}})).unwrap();
    assert!(s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": "bylayer"}})).is_err());
    assert!(s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": [1]}})).is_err());
    let vv = viewports(&s, "Layout1");
    assert_eq!(vv[0].1.layer_colors, vec![("Walls".to_string(), cadcraft_color::Color::Index(1))]);
    s.execute("vplayer", &json!({"handle": h, "colors": {"walls": null}})).unwrap();
    assert!(viewports(&s, "Layout1")[0].1.layer_colors.is_empty());
    assert!((v[0].1.view_height - 30.0).abs() < 1e-9);
    // Layer 0 frozen in the viewport: nothing of the model shows.
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_render::Options::default());
    assert!(list.prims.iter().all(|p| p.handle != cadcraft_render::VIEWPORT_CONTENT));
    for bad_p in
        [json!({"handle": h, "scale": "0:0"}), json!({"handle": h, "scale": -1}), json!({"handle": h, "viewHeight": 0}), json!({"handle": "FFFFFF"})]
    {
        assert!(s.execute("viewport.set", &bad_p).is_err(), "{bad_p}");
    }
}

/// The paper name of layout `name`.
fn paper_of(s: &Session, name: &str) -> String {
    s.doc().unwrap().layout(name).unwrap().page.paper.clone()
}

/// One change given to several layouts is applied to each, as one undo step.
#[test]
fn pagesetup_applies_one_change_to_several_layouts_in_one_step() {
    let mut s = Session::new();
    s.execute("layout.new", &json!({"name": "Sheet 3"})).unwrap();
    let a1 = paper_of(&s, "Layout1");
    assert_ne!(a1, "ISO A3 (420.00 x 297.00 MM)", "the test needs another starting paper");
    let r = s.execute("pagesetup", &json!({"layouts": ["Layout1", "layout2"], "paper": "A3", "plotStyleTable": "monochrome.ctb"})).unwrap();
    assert_eq!(r["layouts"].as_array().map(Vec::len), Some(2));
    for n in ["Layout1", "Layout2"] {
        let page = &s.doc().unwrap().layout(n).unwrap().page;
        assert_eq!((page.width_mm.max(page.height_mm), page.plot_style_table.as_str()), (420.0, "monochrome.ctb"), "{n}");
    }
    assert_ne!(paper_of(&s, "Sheet 3"), paper_of(&s, "Layout1"), "a layout not named keeps its settings");
    // "all" takes every layout; one undo step reverts all of it.
    s.execute("pagesetup", &json!({"layouts": "all", "landscape": false})).unwrap();
    assert!(s.doc().unwrap().layouts.iter().all(|l| !l.page.landscape));
    s.undo().unwrap();
    assert!(s.doc().unwrap().layouts.iter().any(|l| l.page.landscape), "the whole change is one undo step");
}

/// A change a layout refuses leaves every layout as it was.
#[test]
fn pagesetup_for_several_layouts_is_all_or_nothing() {
    let mut s = Session::new();
    let before: Vec<String> = ["Layout1", "Layout2"].iter().map(|n| paper_of(&s, n)).collect();
    for p in [
        json!({"layouts": ["Layout1", "Nope"], "paper": "A3"}),
        json!({"layouts": ["Layout1", "Layout2"], "paper": "Z12"}),
        json!({"layouts": ["Layout1"], "layout": "Layout2", "paper": "A3"}),
        json!({"layouts": ["Model"], "paper": "A3"}),
        json!({"layouts": [], "paper": "A3"}),
        json!({"layouts": "Layout1", "paper": "A3"}),
        json!({"layouts": [7], "paper": "A3"}),
    ] {
        assert!(s.execute("pagesetup", &p).is_err(), "{p}");
    }
    let after: Vec<String> = ["Layout1", "Layout2"].iter().map(|n| paper_of(&s, n)).collect();
    assert_eq!(before, after, "a refused change leaves every layout as it was");
}

/// A change a later layout refuses also undoes the layouts already changed.
#[test]
fn pagesetup_for_several_layouts_rolls_back_a_partial_change() {
    let mut s = Session::new();
    // Layout1 already stores the display area, so it takes `display`; Layout2 does not.
    s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.plot_area = "display".into();
    let before: Vec<String> = ["Layout1", "Layout2"].iter().map(|n| paper_of(&s, n)).collect();
    let r = s.execute("pagesetup", &json!({"layouts": ["Layout1", "Layout2"], "paper": "A3", "plotArea": "display"}));
    assert!(r.is_err(), "Layout2 refuses the display area");
    let after: Vec<String> = ["Layout1", "Layout2"].iter().map(|n| paper_of(&s, n)).collect();
    assert_eq!(before, after, "Layout1 is back as it was after Layout2 refused");
}
/// #2836: picking a paper sets the layout's paper units from it. In a new drawing (imperial,
/// MEASUREMENT 0) ISO A0 was 46.81 x 33.11 units, the inch equivalent; now it is 1189 x 841.
/// An inch paper gives the layout back the drawing's units.
#[test]
fn pagesetup_paper_sets_the_layout_paper_units() {
    let mut s = Session::new();
    assert_eq!(cadcraft_render::paper::paper_unit_mm(s.doc().unwrap()), 25.4, "a new drawing is imperial");
    let size = |s: &Session| {
        let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
        ((sheet.size.x * 100.0).round() / 100.0, (sheet.size.y * 100.0).round() / 100.0, sheet.unit_mm)
    };
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A0", "landscape": true})).unwrap();
    assert_eq!(r["page"]["paperMm"], true);
    assert_eq!(size(&s), (1189.0, 841.0, 1.0), "ISO A0 in millimetres");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ANSI D"})).unwrap();
    assert_eq!(size(&s), (34.0, 22.0, 25.4), "ANSI D in the drawing's inches");
    // A custom size replaces the named paper in the same call and keeps the layout's units.
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "width": 254, "height": 508})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, None, "the layout still follows MEASUREMENT");
    assert_eq!(size(&s), (20.0, 10.0, 25.4), "the custom size in the layout's inches");
}

/// #2836 through a device: the built-in devices list every standard size, so a paper picked in
/// Page Setup with CADCraft PDF as the device comes from the device's list. It sets the layout's
/// paper units as a paper picked with no device does.
#[test]
fn pagesetup_device_paper_sets_the_layout_paper_units() {
    let mut s = Session::new();
    let size = |s: &Session| {
        let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
        ((sheet.size.x * 100.0).round() / 100.0, (sheet.size.y * 100.0).round() / 100.0, sheet.unit_mm)
    };
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "CADCraft PDF", "landscape": true})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ISO A0 (841.00 x 1189.00 MM)"})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.device, "CADCraft PDF");
    assert_eq!(size(&s), (1189.0, 841.0, 1.0), "ISO A0 from the device's list in millimetres");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ANSI D"})).unwrap();
    assert_eq!(size(&s), (34.0, 22.0, 25.4), "ANSI D from the device's list in the drawing's inches");
    // An explicit choice in the same call wins over the paper's own units (#3249).
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "paperUnits": "mm"})).unwrap();
    assert_eq!(size(&s), (914.4, 609.6, 1.0));
}

#[test]
fn pagesetup_paper_table() {
    let mut s = Session::new();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3", "landscape": true, "margins": [5, 5, 5, 5]})).unwrap();
    assert_eq!(r["page"]["widthMm"], 297.0);
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    // An imperial drawing, but a metric paper: the layout's paper units are millimetres (#2836).
    assert!((sheet.size.x - 420.0).abs() < 1e-9 && (sheet.size.y - 297.0).abs() < 1e-9);
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "Z12"})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "margins": [1, 2]})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "width": 1e308, "height": 5})).is_err());
    assert!(s.execute("pagesetup", &json!({"paper": "A4"})).is_err(), "model tab needs a layout");
    for area in ["display", "limits"] {
        let e = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": area})).unwrap_err();
        assert!(e.to_string().contains("not available yet"), "{area}: {e}");
    }
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "Layout"})).unwrap();
    assert_eq!(r["page"]["plotArea"], "layout");
    let report = s.execute("pagesetup", &Value::Null).unwrap();
    assert!(report["papers"].as_array().unwrap().len() >= 10);
    s.execute("pagesetup", &json!({"layout": "Layout2", "width": 500, "height": 300})).unwrap();
    let p = &s.doc().unwrap().layout("Layout2").unwrap().page;
    assert_eq!((p.width_mm, p.height_mm), (300.0, 500.0));
}

#[test]
fn pagesetup_sets_the_plot_offset_and_refuses_a_bad_one() {
    // The plot offset (#3821) is a saved page setting: set, reported, and bounded.
    let mut s = Session::new();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [12.5, -3]})).unwrap();
    assert_eq!(r["page"]["plotOffset"], json!([12.5, -3.0]));
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_offset, [12.5, -3.0]);
    for bad in [json!([1]), json!([1, 2, 3]), json!(["1", 2]), json!([1, null]), json!([1e12, 0]), json!(5)] {
        assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": bad})).is_err(), "{bad}");
    }
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_offset, [12.5, -3.0], "a refused offset changes nothing");
    assert!(s.execute("pagesetup", &json!({"layout": "Model", "plotOffset": [1, 1]})).is_err(), "Model keeps only its plot style table");
}

#[test]
fn pagesetup_paper_units_make_an_inch_sheet_metric() {
    // An ARCH D sheet in a drawing that measures in millimetres (#3249): the page setup's paper
    // units decide the paper-space unit, so the sheet can be 914.4 x 609.6 mm.
    let mut s = Session::new();
    s.execute("units", &json!({"insunits": 4})).unwrap();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "paperUnits": "mm"})).unwrap();
    assert_eq!(r["page"]["paperMm"], true);
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((sheet.size.x - 914.4).abs() < 1e-9 && (sheet.size.y - 609.6).abs() < 1e-9, "{:?}", sheet.size);
    s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "Inches"})).unwrap();
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((sheet.size.x - 36.0).abs() < 1e-9 && (sheet.size.y - 24.0).abs() < 1e-9, "{:?}", sheet.size);
    s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "millimeters"})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, Some(true));
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "feet"})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": 4})).is_err());
}

#[test]
fn pagesetup_paper_units_inches_overrides_metric_measurement() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "MEASUREMENT", "value": 1})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true})).unwrap();
    // Without an explicit paperUnits choice, MEASUREMENT = 1 keeps the sheet in millimetres.
    let metric = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((metric.size.x - 914.4).abs() < 1e-9 && (metric.size.y - 609.6).abs() < 1e-9, "{:?}", metric.size);
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "inches"})).unwrap();
    assert_eq!(r["page"]["paperMm"], false);
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, Some(false));
    let inch = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((inch.size.x - 36.0).abs() < 1e-9 && (inch.size.y - 24.0).abs() < 1e-9, "{:?}", inch.size);
}

/// The Plot dialog's Apply to Layout sends the layout's paper every time. Resubmitting the paper
/// the layout already has keeps an explicit paper-units choice; a different paper still sets
/// the units from that paper (#2836, #3249).
#[test]
fn pagesetup_same_paper_keeps_explicit_paper_units() {
    let mut s = Session::new();
    let units = |s: &Session| s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm;
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "paperUnits": "mm"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "lineweights": true})).unwrap();
    assert_eq!(units(&s), Some(true), "millimetres on an inch paper survive resubmitting it");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "paperUnits": "inches"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ISO A4 (210.00 x 297.00 MM)"})).unwrap();
    assert_eq!(units(&s), Some(false), "inches on a metric paper survive resubmitting it by its full name");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3"})).unwrap();
    assert_eq!(units(&s), Some(true), "a different paper still sets the units");
}

fn fake_plot(d: &Drawing, space: &Space, opts: &Value) -> std::result::Result<Vec<u8>, String> {
    let _ = d;
    Ok(format!("%PDF-1.4 fake {space:?} {opts}").into_bytes())
}

#[test]
fn a_typed_plot_keeps_the_file_out_of_the_history_where_there_is_no_file_system() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    assert!(io().and_then(|h| h.plot).is_some(), "every test that installs hooks gives them a plotter");
    // `publish` answers with one `data` per sheet, `pdfbook` with one per book.
    let lines = [r#"plot {"paper":"A4"}"#, r#"print {}"#, r#"-plot {}"#, r#"exportpdf {}"#, r#"publish {}"#, r#"pdfbook {}"#];
    for line in lines {
        for no_file_system in [false, true] {
            let mut s = session_with_model();
            s.execute("rectang", &json!({"p1": [0, 0], "p2": [420, 297]})).unwrap(); // a sheet frame for PDFBOOK
            s.no_file_system = no_file_system;
            let mark = s.log_mark();
            s.cmdline(line).unwrap();
            let history = s.log_since(mark).join("\n");
            assert!(history.contains("\"bytes\""), "{line}: the plot is reported: {history}");
            // A script or the control channel reads `data` from the history of a desktop session.
            assert_eq!(history.contains("\"data\""), !no_file_system, "{line}: {history}");
            assert_eq!(history.contains("\"path\""), no_file_system, "{line}: how to get the file: {history}");
        }
    }
    // The call itself still returns the file.
    let mut s = session_with_model();
    s.no_file_system = true;
    assert!(s.execute("plot", &json!({})).unwrap()["data"].is_string());
}

#[test]
fn plot_goes_through_the_hook() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    let mut s = session_with_model();
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let r = s.execute("plot", &json!({"layout": "Layout1", "paper": "A4"})).unwrap();
    let data = super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    let text = String::from_utf8(data).unwrap();
    assert!(text.starts_with("%PDF") && text.contains("Paper(\"Layout1\")") && text.contains("A4"));
    let r = s.execute("exportpdf", &json!({})).unwrap();
    assert_eq!(r["layout"], "Model");
    let baseline = String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(!baseline.contains("\"center\"") && !baseline.contains("\"offset\""), "omitted options remain omitted: {baseline}");
    assert!(s.execute("plot", &json!({"layout": "Nope"})).is_err());
    // Plot area and a ratio scale reach the plotter as a model-space window and a number.
    let opts = |r: Value| String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    let p = json!({"layout": "Model", "plotArea": "window", "window": [[10, 0], [0, 5]], "fit": false, "scale": "1:2"});
    let text = opts(s.execute("plot", &p).unwrap());
    assert!(text.contains(r#""window":[[0.0,0.0],[10.0,5.0]]"#) && text.contains(r#""scale":0.5"#), "{text}");
    let text = opts(s.execute("plot", &json!({"layout": "Model", "center": false, "offset": [12.5, -7.0]})).unwrap());
    assert!(text.contains(r#""center":false"#) && text.contains(r#""offset":[12.5,-7.0]"#), "{text}");
    for offset in [json!([1]), json!([1, 2, 3]), json!([f64::NAN, 0]), json!([100_001, 0])] {
        assert!(s.execute("plot", &json!({"layout": "Model", "center": false, "offset": offset})).is_err());
    }
    assert!(s.execute("plot", &json!({"layout": "Model", "output": "svg", "center": false, "offset": [0, 0]})).is_err());
    assert!(opts(s.execute("plot", &json!({"layout": "Model", "plotArea": "limits"})).unwrap()).contains(r#""window":[[0.0,0.0],"#));
    assert!(s.execute("plot", &json!({"layout": "Model", "plotArea": "window"})).is_err(), "window needs corners");
    assert!(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "display"})).is_err(), "a layout has no display area");
    assert!(s.execute("plot", &json!({"layout": "Model", "scale": -1})).is_err());
    // Image output holds one sheet: several `layouts` would report pages:N but write one render.
    for out in ["x.png", "x.svg"] {
        let e = s.execute("plot", &json!({"path": out, "layouts": ["Layout1", "Layout2"]})).unwrap_err();
        assert!(e.to_string().contains("layouts"), "{e}");
    }
    for output in ["png", "jpg", "JPEG"] {
        assert!(s.execute("plot", &json!({"output": output, "layouts": ["Layout1", "Layout2"]})).is_err(), "{output} holds one sheet");
    }
    // `layout` and `layouts` naming different sheets are refused (the reply would name one sheet and the render another); agreeing ones pass.
    for p in
        [json!({"output": "png", "layout": "Model", "layouts": ["Layout1"]}), json!({"output": "pdf", "layout": "Layout1", "layouts": ["Model"]})]
    {
        let e = s.execute("plot", &p).unwrap_err().to_string();
        assert!(e.contains("different"), "{e}");
    }
    assert_eq!(s.execute("plot", &json!({"output": "png", "layout": "layout1", "layouts": ["Layout1"]})).unwrap()["layout"], "Layout1");
    let one = s.execute("plot", &json!({"output": "png", "layouts": ["Layout1"]})).unwrap();
    assert_eq!(one["layout"], "Layout1");
    let text = String::from_utf8(super::super::file::base64_decode(one["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(text.contains("Paper(\"Layout1\")"), "one sheet renders that layout, not the session space: {text}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = std::env::temp_dir().join(format!("cadcraft-plot-test-{}.pdf", std::process::id()));
        let ps = path.to_string_lossy().to_string();
        let r = s.execute("plot", &json!({"path": ps})).unwrap();
        assert!(r["bytes"].as_u64().unwrap() > 0);
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&path);
    }
}

/// An explicit `modelView` (Multi-Plot's plan view for detected sheet frames) is not
/// overwritten by the live Model tab's view twist.
#[test]
fn explicit_model_view_beats_the_live_twist() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return;
    }
    let mut s = session_with_model();
    let view = s.state().unwrap().view();
    s.state_mut().unwrap().set_view(crate::View { twist: std::f64::consts::FRAC_PI_2, ..view });
    let opts = |r: Value| -> Value {
        let text = String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
        let start = text.find('{').unwrap();
        serde_json::from_str(&text[start..]).unwrap()
    };
    let live = opts(s.execute("plot", &json!({ "layout": "Model" })).unwrap());
    assert!(
        live["modelView"]["twist"].as_f64().is_some_and(|t| (t - std::f64::consts::FRAC_PI_2).abs() < 1e-9),
        "the live twist is sent by default: {live}"
    );
    let plan = opts(s.execute("plot", &json!({ "layout": "Model", "modelView": { "twist": 0.0, "center": [0.0, 0.0] } })).unwrap());
    assert_eq!(plan["modelView"], json!({ "twist": 0.0, "center": [0.0, 0.0] }), "an explicit plan view wins: {plan}");
}

/// A saved Model page setup's device is not named in the call, so `plot {layout: Model, output: png}`
/// with no path still returns a PNG, not the saved PDF device's format; the other way round too.
#[test]
fn model_plot_explicit_output_is_not_overridden_by_the_saved_model_device() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let a4 = cadcraft_render::paper_size("A4").unwrap();
    let saved = |device: &str| PageSetup {
        device: device.into(),
        paper: a4.name.into(),
        width_mm: a4.width_mm,
        height_mm: a4.height_mm,
        ..PageSetup::default()
    };
    let text = |r: &Value| String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    let mut s = Session::new();
    s.doc_mut().unwrap().model_page = Some(saved("CADCraft PDF"));
    let r = s.execute("plot", &json!({ "layout": "Model", "output": "png" })).unwrap();
    assert_eq!(r["format"], "png", "an explicit output is kept over the saved PDF device: {r}");
    assert!(text(&r).contains("\"output\":\"png\""), "the plotter is asked for PNG: {}", text(&r));
    // With no explicit output the saved device still decides.
    let r = s.execute("plot", &json!({ "layout": "Model" })).unwrap();
    assert_eq!(r["format"], "pdf", "the saved Model device still picks the output: {r}");
    // A saved PNG device does not turn an explicit svg into PNG either.
    s.doc_mut().unwrap().model_page = Some(saved("CADCraft PNG"));
    let r = s.execute("plot", &json!({ "layout": "Model", "output": "svg" })).unwrap();
    assert_eq!(r["format"], "svg", "an explicit output is kept over the saved PNG device: {r}");
}

#[test]
fn hostile_layout_params() {
    let mut s = session_with_model();
    let long = "x".repeat(300);
    for (c, p) in [
        ("layout.new", json!({"name": ""})),
        ("layout.new", json!({"name": long})),
        ("layout.new", json!({"name": "a\u{0}b"})),
        ("layout.new", json!({"name": "Layout1"})),
        ("mview", json!({"layout": "Layout1", "p1": [1e308, -1e308], "p2": [-1e308, 1e308]})),
        ("mview", json!({"layout": "Layout1", "p1": [1, 1], "p2": [1, 1]})),
        ("mview", json!({"layout": "Layout1", "count": 99})),
        ("mview", json!({"layout": "Layout1", "count": -1})),
        ("layout.rename", json!({"from": "Layout1"})),
        ("layout.copy", json!({"from": "nope"})),
        ("viewport.set", json!({"handles": ["zz"]})),
    ] {
        assert!(s.execute(c, &p).is_err(), "{c} {p}");
    }
}

#[test]
fn mspace_edits_model_through_viewport() {
    let mut s = session_with_model();
    let before = s.doc().unwrap().model.len();
    s.execute("layout.new", &json!({"name": "L"})).unwrap();
    s.execute("layout.set", &json!({"name": "L"})).unwrap();
    assert!(s.execute("mspace", &json!({"at": [-1000, -1000]})).is_err());
    let vps = viewports(&s, "L");
    let (h, vp) = vps.iter().find(|(_, v)| v.id != 1).cloned().unwrap();
    s.execute("mspace", &json!({"at": [vp.center.x, vp.center.y]})).unwrap();
    assert_eq!(s.space(), Space::Model);
    assert_eq!(s.layout_space(), Space::Paper("L".into()));
    // The screen view in MSPACE maps the viewport centre to its model view centre.
    let st = s.state().unwrap();
    let (pv, v) = (st.paper_view(), st.view());
    let k = vp.view_height / vp.height;
    assert!((v.height - pv.height * k).abs() < 1e-9);
    // New geometry goes to model space.
    s.cmdline("circle 10,10 3").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), before + 1);
    // Zooming changes the viewport's model view, not the sheet.
    s.state_mut().unwrap().set_view(crate::View { center: v.center, height: v.height / 2.0, twist: v.twist });
    let vp2 = viewports(&s, "L").into_iter().find(|(x, _)| *x == h).unwrap().1;
    assert!((vp2.view_height - vp.view_height / 2.0).abs() < 1e-9);
    assert_eq!(s.state().unwrap().paper_view(), pv);
    s.execute("pspace", &json!({})).unwrap();
    assert_eq!(s.space(), Space::Paper("L".into()));
    s.execute("mspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    assert!(s.state().unwrap().mspace.is_none());
}

/// PLOT and EXPORTPDF help name the `device` parameter, and PLOT's help every built-in device (#2557).
#[test]
fn plot_help_names_the_device_and_the_built_in_devices() {
    for id in ["plot", "exportpdf"] {
        let help = crate::find_command(id).map(|c| c.params).unwrap_or_default();
        assert!(help.contains("device?"), "{id}: {help}");
    }
    let help = crate::find_command("plot").map(|c| c.params).unwrap_or_default();
    for name in ["CADCraft PDF", "CADCraft PNG", "CADCraft JPEG", "CADCraft SVG"] {
        assert!(super::super::plotters::find_device(name).is_some(), "{name} is not a device");
        assert!(help.contains(name), "plot help lacks {name}");
    }
}

/// The path's extension picks the plot format as EXPORT does, in any case; one that names no
/// format (or none) is refused instead of writing a PDF under that name, and a device that writes
/// another format is refused.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn plot_path_extension_picks_the_format_like_export() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let mut s = session_with_model();
    let dir = std::env::temp_dir().join(format!("cadcraft-plot-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: &str| dir.join(n).to_string_lossy().to_string();
    let upper = s.execute("plot", &json!({"path": path("X.PNG")})).unwrap();
    assert_eq!(upper["format"], "png", "an upper-case extension still picks png");
    let e = s.execute("plot", &json!({"path": path("x.txt")})).unwrap_err().to_string();
    assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
    assert!(!dir.join("x.txt").exists(), "nothing written under an unknown extension");
    let e = s.execute("plot", &json!({"path": path("noext")})).unwrap_err().to_string();
    assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
    assert!(!dir.join("noext").exists());
    let e = s.execute("plot", &json!({"path": path("y.png"), "device": "CADCraft PDF"})).unwrap_err().to_string();
    assert!(e.contains("writes pdf") && e.contains("png"), "{e}");
    // A device that resolves to none, or a null/unknown `output`, names no format: the refusal stands.
    for p in [
        json!({"path": path("x.txt"), "device": "None"}),
        json!({"path": path("x.txt"), "output": null}),
        json!({"path": path("x.txt"), "output": "bogus"}),
    ] {
        let e = s.execute("plot", &p).unwrap_err().to_string();
        assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
        assert!(!dir.join("x.txt").exists(), "nothing written under an unknown extension");
    }
    // An explicit output still decides for an odd name.
    assert_eq!(s.execute("plot", &json!({"path": path("z.txt"), "output": "pdf"})).unwrap()["format"], "pdf");
    // But one that contradicts the extension is refused, as a device that does is (#2585 review).
    let e = s.execute("plot", &json!({"path": path("w.png"), "output": "svg"})).unwrap_err().to_string();
    assert!(e.contains("svg") && e.contains("png"), "{e}");
    assert!(!dir.join("w.png").exists(), "nothing written when `output` and the path disagree");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn osnap_in_mspace_skips_vplayer_frozen_layers() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "Hidden"})).unwrap();
    s.execute("line", &json!({"points": [[60, -25], [70, -25]]})).unwrap();
    let line_h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("properties.set", &json!({"handles": [line_h], "layer": "Hidden"})).unwrap();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("mview", &json!({"p1": [20, 20], "p2": [220, 120]})).unwrap();
    let vp_h = viewports(&s, "Layout1").last().unwrap().0;
    s.execute("vplayer", &json!({"handles": [vp_h], "freeze": ["Hidden"]})).unwrap();
    s.execute("mspace", &json!({"handle": vp_h})).unwrap();

    let ap = s.pixel_size() * s.settings.aperture.max(1.0);
    let d = ap * 0.5;
    let model_before = s.doc().unwrap().model.len();
    for (ovr, pt, name) in [
        ("end", format!("{},-25", 60.0 + d), "Endpoint"),
        ("mid", format!("{},-25", 65.0 + d), "Midpoint"),
        ("nea", format!("63,{}", -25.0 + d), "Nearest"),
    ] {
        s.cmdline("line").unwrap();
        s.cmdline(ovr).unwrap();
        s.cmdline(&pt).unwrap();
        assert_eq!(
            s.log.last().map(String::as_str),
            Some(format!("No {name} found for specified point.").as_str()),
            "{ovr} should not snap to a line on a VPLAYER-frozen layer; log: {:?}",
            s.log
        );
        s.cmdline("").unwrap();
    }
    assert_eq!(s.doc().unwrap().model.len(), model_before, "no new line should be created");

    // Running osnaps through snap_cursor must also ignore the VPLAYER-frozen layer.
    s.settings.osmode = crate::snap::mode::END | crate::snap::mode::MID | crate::snap::mode::NEA;
    let cs = s.snap_cursor(
        cadcraft_geom::Vec2::new(60.0 + d, -25.0),
        &crate::snap::tracking::CursorQuery { base: None, deferred: false, corner: false, aperture: ap, tol: ap, now: 0.0, shift: false },
    );
    assert!(cs.snap.is_none(), "running osnap should not snap to a VPLAYER-frozen line: {:?}", cs.snap);

    // A block reference on layer "0" containing an entity on "Hidden" must also not snap.
    s.execute("block", &json!({"name": "B", "base": [60, -25], "handles": [line_h]})).unwrap();
    let model_with_block = s.doc().unwrap().model.len();
    s.cmdline("line").unwrap();
    s.cmdline("end").unwrap();
    s.cmdline(&format!("{},-25", 60.0 + d)).unwrap();
    assert_eq!(
        s.log.last().map(String::as_str),
        Some("No Endpoint found for specified point."),
        "end should not snap to a block entity on a VPLAYER-frozen layer; log: {:?}",
        s.log
    );
    s.cmdline("").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), model_with_block);
}

#[test]
fn layout_set_frames_extents_away_from_origin() {
    let mut s = Session::new();
    s.doc_mut().unwrap().layouts.push(cadcraft_doc::Layout::new("COVER", 2));
    let paper = Space::Paper("COVER".into());
    s.doc_mut()
        .unwrap()
        .add(
            &paper,
            cadcraft_doc::Common::default(),
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                a: cadcraft_geom::Vec3::new(12049.0, 4307.0, 0.0),
                b: cadcraft_geom::Vec3::new(12449.0, 4594.0, 0.0),
            }),
        )
        .unwrap();
    s.execute("layout.set", &json!({"name": "COVER"})).unwrap();
    let v = s.state().unwrap().view();
    assert!((v.center.x - 12249.0).abs() < 1e-6, "center.x={}", v.center.x);
    assert!((v.center.y - 4450.5).abs() < 1e-6, "center.y={}", v.center.y);
    assert!(v.height >= 287.0, "height={}", v.height);
}

#[test]
fn layout_set_ignores_off_layer_entities_far_from_visible_content() {
    let mut s = Session::new();
    let paper = Space::Paper("COVER".into());
    {
        let doc = s.doc_mut().unwrap();
        doc.layouts.push(cadcraft_doc::Layout::new("COVER", 2));
        let mut off_layer = cadcraft_doc::Layer::new("HIDDEN_REF");
        off_layer.on = false;
        doc.layers.push(off_layer);
        doc.add(
            &paper,
            cadcraft_doc::Common::default(),
            cadcraft_doc::EntityKind::Polyline3d(cadcraft_doc::Polyline3d {
                points: vec![
                    cadcraft_geom::Vec3::new(12000.0, 4000.0, 0.0),
                    cadcraft_geom::Vec3::new(12400.0, 4000.0, 0.0),
                    cadcraft_geom::Vec3::new(12400.0, 4300.0, 0.0),
                    cadcraft_geom::Vec3::new(12000.0, 4300.0, 0.0),
                ],
                closed: true,
            }),
        )
        .unwrap();
        doc.add(
            &paper,
            cadcraft_doc::Common { layer: "HIDDEN_REF".into(), ..Default::default() },
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                a: cadcraft_geom::Vec3::new(1_000_000.0, 1_000_000.0, 0.0),
                b: cadcraft_geom::Vec3::new(1_000_100.0, 1_000_100.0, 0.0),
            }),
        )
        .unwrap();
    }
    s.execute("layout.set", &json!({"name": "COVER"})).unwrap();
    let v = s.state().unwrap().view();
    assert!((v.center.x - 12200.0).abs() < 1e-6, "center.x={}", v.center.x);
    assert!((v.center.y - 4150.0).abs() < 1e-6, "center.y={}", v.center.y);
    assert!(v.height >= 300.0 && v.height < 2000.0, "height={}", v.height);

    // Explicit ZOOM Extents continues to include entities on turned-off layers.
    s.execute("zoom", &json!({"mode": "extents"})).unwrap();
    let after_zoom = s.state().unwrap().view();
    assert!(after_zoom.center.x > 100_000.0, "zoom extents center.x={}", after_zoom.center.x);
    assert!(after_zoom.height > v.height * 100.0, "zoom extents height={}", after_zoom.height);
}

#[test]
fn layout_set_falls_back_to_sheet_when_all_layers_hidden() {
    let mut s = Session::new();
    let paper = Space::Paper("ALL_OFF".into());
    {
        let doc = s.doc_mut().unwrap();
        doc.layouts.push(cadcraft_doc::Layout::new("ALL_OFF", 2));
        let mut off_layer = cadcraft_doc::Layer::new("OFF_LAYER");
        off_layer.on = false;
        doc.layers.push(off_layer);
        let mut frozen_layer = cadcraft_doc::Layer::new("FROZEN_LAYER");
        frozen_layer.frozen = true;
        doc.layers.push(frozen_layer);
        doc.add(
            &paper,
            cadcraft_doc::Common { layer: "OFF_LAYER".into(), ..Default::default() },
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                a: cadcraft_geom::Vec3::new(12000.0, 4000.0, 0.0),
                b: cadcraft_geom::Vec3::new(12400.0, 4300.0, 0.0),
            }),
        )
        .unwrap();
        doc.add(
            &paper,
            cadcraft_doc::Common { layer: "FROZEN_LAYER".into(), ..Default::default() },
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                a: cadcraft_geom::Vec3::new(15000.0, 5000.0, 0.0),
                b: cadcraft_geom::Vec3::new(15400.0, 5300.0, 0.0),
            }),
        )
        .unwrap();
    }
    let (expected_center, expected_height) = {
        let doc = s.doc().unwrap();
        let page = doc.layout("ALL_OFF").map(|l| l.page.clone()).unwrap_or_default();
        let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
        let unit = if doc.header.i64("MEASUREMENT", 0) == 1 { 1.0 } else { 1.0 / 25.4 };
        (cadcraft_geom::Vec2::new(w * unit / 2.0, h * unit / 2.0), h * unit * 1.15)
    };
    s.execute("layout.set", &json!({"name": "ALL_OFF"})).unwrap();
    let v = s.state().unwrap().view();
    assert!((v.center.x - expected_center.x).abs() < 1e-6, "center.x={}", v.center.x);
    assert!((v.center.y - expected_center.y).abs() < 1e-6, "center.y={}", v.center.y);
    assert!((v.height - expected_height).abs() < 1e-6, "height={}", v.height);
}

#[test]
fn modelpagesetup_saves_model_plot_settings_and_model_page_reads_them() {
    let mut s = Session::new();
    let r = s
        .execute(
            "modelpagesetup",
            &json!({
                "paper": "A3",
                "landscape": true,
                "margins": [5.0, 5.0, 5.0, 5.0],
                "scaleToFit": false,
                "scale": 0.5,
                "plotArea": "window",
                "window": [[1.0, 2.0], [300.0, 200.0]],
                "center": true,
                "lineweights": false,
                "plotTransparency": true,
                "plotStyleTable": "monochrome.ctb",
                "displayPlotStyles": true,
            }),
        )
        .unwrap();
    assert_eq!(r["layout"], "Model");
    let page = s.doc().unwrap().model_page.clone().unwrap();
    assert_eq!(page.paper, cadcraft_render::paper_size("A3").unwrap().name);
    assert!(page.landscape && !page.scale_to_fit && page.center && !page.lineweights && page.plot_transparency && page.show_plot_styles);
    assert_eq!(page.scale, 0.5);
    assert_eq!(page.plot_area, "window");
    assert_eq!(page.plot_window, [1.0, 2.0, 300.0, 200.0]);
    assert_eq!(page.margins_mm, [5.0; 4]);
    assert_eq!(page.plot_style_table, "monochrome.ctb");
    // The page a Model plot starts from is the saved setup.
    let started = cadcraft_render::paper::model_page(s.doc().unwrap());
    assert_eq!((started.paper.as_str(), started.plot_area.as_str(), started.scale), (page.paper.as_str(), "window", 0.5));
    // Reporting without changes returns the saved page.
    let got = s.execute("modelpagesetup", &json!({})).unwrap();
    assert_eq!(got["page"]["paper"], page.paper);
    // Model has no layout plot area.
    assert!(s.execute("modelpagesetup", &json!({ "plotArea": "layout" })).is_err());
    // Undo takes the saved setup back out.
    s.undo().unwrap();
    assert!(s.doc().unwrap().model_page.is_none());
}

#[test]
fn modelpagesetup_rejects_malformed_margins_arrays() {
    let mut s = Session::new();
    for bad in [
        json!([10, "x", 10, 10, 10]),
        json!([10, "x", 10, 10]),
        json!([10, 10, 10, 10, 10]),
        json!([10, 10, 10]),
        json!("10,10,10,10"),
        json!([10, 10, 10, 1001]),
    ] {
        assert!(s.execute("modelpagesetup", &json!({ "margins": bad.clone() })).is_err(), "margins {bad} must be refused");
    }
    assert!(s.doc().unwrap().model_page.is_none(), "a refused setup saves nothing");
    s.execute("modelpagesetup", &json!({ "margins": [1, 2, 3, 4] })).unwrap();
    assert_eq!(s.doc().unwrap().model_page.as_ref().unwrap().margins_mm, [1.0, 2.0, 3.0, 4.0]);
}
