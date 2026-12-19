//! `layout.areas` and `layout.setarea`: the model area each layout viewport shows, read and edited.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [100, 0]]})).unwrap();
    s.execute("circle", &json!({"center": [50, 25], "radius": 20})).unwrap();
    s
}

fn areas(s: &mut Session) -> Vec<Value> {
    s.execute("layout.areas", &json!({})).unwrap().as_array().unwrap().clone()
}

fn corner(a: &Value, i: usize, axis: usize) -> f64 {
    a["window"][i][axis].as_f64().unwrap()
}

/// The viewport of the layout named `name`.
fn area_of(s: &mut Session, name: &str) -> Value {
    areas(s).into_iter().find(|a| a["layout"] == name).unwrap()
}

#[test]
fn every_layout_viewport_has_an_area_in_tab_order() {
    let mut s = session();
    assert!(areas(&mut s).is_empty(), "no layout, no area");
    s.execute("layout.new", &json!({"name": "B", "window": [[10, 10], [30, 20]]})).unwrap();
    s.execute("layout.new", &json!({"name": "A"})).unwrap();
    s.execute("layout.new", &json!({"name": "C", "viewport": false})).unwrap();
    let a = areas(&mut s);
    let names: Vec<&str> = a.iter().map(|x| x["layout"].as_str().unwrap()).collect();
    assert_eq!(names, ["B", "A"], "tab order; a layout without a viewport has no area");
    // B was made to show [10,10]-[30,20]: centred on it, the whole window in view, no more than the 2 % margin.
    let (cx, cy) = ((corner(&a[0], 0, 0) + corner(&a[0], 1, 0)) / 2.0, (corner(&a[0], 0, 1) + corner(&a[0], 1, 1)) / 2.0);
    assert!((cx - 20.0).abs() < 1e-9 && (cy - 15.0).abs() < 1e-9, "centre {cx},{cy}");
    assert!(corner(&a[0], 0, 0) <= 10.0 && corner(&a[0], 1, 0) >= 30.0 && corner(&a[0], 0, 1) <= 10.0 && corner(&a[0], 1, 1) >= 20.0);
    // The model extents, for the layout made without a window, hold the drawing.
    assert!(corner(&a[1], 0, 0) <= 0.0 && corner(&a[1], 1, 0) >= 100.0);
}

#[test]
fn setarea_moves_and_resizes_keeping_the_shape() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = area_of(&mut s, "A");
    let h = before["handle"].as_str().unwrap().to_string();
    let w0 = corner(&before, 1, 0) - corner(&before, 0, 0);
    let h0 = corner(&before, 1, 1) - corner(&before, 0, 1);

    s.execute("layout.setarea", &json!({"handle": h, "center": [100, 200]})).unwrap();
    let moved = area_of(&mut s, "A");
    assert!(((corner(&moved, 0, 0) + corner(&moved, 1, 0)) / 2.0 - 100.0).abs() < 1e-9);
    assert!(((corner(&moved, 0, 1) + corner(&moved, 1, 1)) / 2.0 - 200.0).abs() < 1e-9);
    assert!(((corner(&moved, 1, 0) - corner(&moved, 0, 0)) - w0).abs() < 1e-9, "a move keeps the size");

    s.execute("layout.setarea", &json!({"handle": h, "height": h0 * 2.0})).unwrap();
    let grown = area_of(&mut s, "A");
    let (w1, h1) = (corner(&grown, 1, 0) - corner(&grown, 0, 0), corner(&grown, 1, 1) - corner(&grown, 0, 1));
    assert!((h1 - h0 * 2.0).abs() < 1e-9 && (w1 - w0 * 2.0).abs() < 1e-9, "the width follows the height: {w1}x{h1}");
    assert!(((corner(&grown, 0, 0) + corner(&grown, 1, 0)) / 2.0 - 100.0).abs() < 1e-9, "a resize keeps the centre");
}

#[test]
fn setarea_is_one_undo_step() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = area_of(&mut s, "A");
    let h = before["handle"].as_str().unwrap();
    s.execute("layout.setarea", &json!({"handle": h, "center": [7, 8], "height": 99})).unwrap();
    assert_ne!(area_of(&mut s, "A")["window"], before["window"]);
    s.undo().unwrap();
    assert_eq!(area_of(&mut s, "A")["window"], before["window"], "one undo restores the area");
}

#[test]
fn setarea_refuses_what_is_not_an_area_and_changes_nothing() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = areas(&mut s);
    let h = before[0]["handle"].as_str().unwrap().to_string();
    let model_entity = s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap();
    let model_handle = model_entity["handle"].clone();
    let paper_viewport = {
        let d = s.doc().unwrap();
        let l = d.layout("A").unwrap();
        l.entities.iter().find_map(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Viewport(v) if v.id == 1).then(|| e.handle.hex()))
    };
    let bad: Vec<Value> = vec![
        json!({}),
        json!({"handle": "FFFFFF"}),
        json!({"handle": 12345678}),
        json!({"handle": "not a handle"}),
        json!({"handle": model_handle, "center": [1, 1]}),
        json!({"handle": h, "center": "x"}),
        json!({"handle": h, "center": [1]}),
        json!({"handle": h, "center": [1, "a"]}),
        json!({"handle": h, "center": [1e300, 0]}),
        json!({"handle": h, "center": [0, -1e300]}),
        json!({"handle": h, "height": 0}),
        json!({"handle": h, "height": -5}),
        json!({"handle": h, "height": 1e-12}),
        json!({"handle": h, "height": 1e300}),
        json!({"handle": h, "height": "tall"}),
        json!({"handle": h, "height": [1]}),
    ];
    for p in &bad {
        assert!(s.execute("layout.setarea", p).is_err(), "{p}");
    }
    if let Some(ps) = paper_viewport {
        assert!(s.execute("layout.setarea", &json!({"handle": ps, "center": [1, 1]})).is_err(), "the paper viewport is not an area");
    }
    assert_eq!(areas(&mut s), before, "nothing changed");
}

#[test]
fn a_locked_viewport_keeps_its_area() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = areas(&mut s);
    let h = before[0]["handle"].as_str().unwrap().to_string();
    s.execute("mview", &json!({"option": "lock", "handles": [h], "locked": true, "layout": "A"})).unwrap();
    assert_eq!(areas(&mut s)[0]["locked"], true);
    assert!(s.execute("layout.setarea", &json!({"handle": h, "center": [5, 5]})).is_err());
    assert_eq!(areas(&mut s)[0]["window"], before[0]["window"]);
}

#[test]
fn an_off_viewport_is_listed_as_off() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A"})).unwrap();
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    s.execute("mview", &json!({"option": "off", "handles": [h], "layout": "A"})).unwrap();
    assert_eq!(areas(&mut s)[0]["on"], false);
}

#[test]
fn renaming_and_deleting_layouts_shows_in_the_areas() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A"})).unwrap();
    s.execute("layout.new", &json!({"name": "B"})).unwrap();
    s.execute("layout.rename", &json!({"from": "A", "to": "Sheet 1"})).unwrap();
    s.execute("layout.delete", &json!({"name": "B"})).unwrap();
    let names: Vec<String> = areas(&mut s).iter().map(|a| a["layout"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["Sheet 1"]);
    s.undo().unwrap();
    assert_eq!(areas(&mut s).len(), 2, "undoing the delete brings the layout's area back");
}

#[test]
fn listing_areas_does_not_touch_the_undo_history() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A"})).unwrap();
    let rev = s.state().unwrap().revision;
    areas(&mut s);
    assert_eq!(s.state().unwrap().revision, rev);
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("A").is_none(), "the undo step is still the layout's creation");
}

/// The viewport of the layout `name`: (paper width, paper height, view height).
fn viewport_of(s: &Session, name: &str) -> (f64, f64, f64) {
    let d = s.doc().unwrap();
    d.layout(name)
        .unwrap()
        .entities
        .iter()
        .find_map(
            |e| if let cadcraft_doc::EntityKind::Viewport(v) = &e.kind { (v.id != 1).then_some((v.width, v.height, v.view_height)) } else { None },
        )
        .unwrap()
}

#[test]
fn a_window_of_any_proportion_is_shown_exactly_and_the_viewport_follows() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = viewport_of(&s, "A");
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    // Three times as wide as it is tall: a proportion the viewport did not have.
    s.execute("layout.setarea", &json!({"handle": h, "window": [[10, 10], [70, 30]]})).unwrap();
    let a = area_of(&mut s, "A");
    for (got, want) in [(corner(&a, 0, 0), 10.0), (corner(&a, 0, 1), 10.0), (corner(&a, 1, 0), 70.0), (corner(&a, 1, 1), 30.0)] {
        assert!((got - want).abs() < 1e-9, "the area is the window: {a}");
    }
    let (w, ht, vh) = viewport_of(&s, "A");
    assert!((w / ht - 3.0).abs() < 1e-9, "the viewport took the window's proportion: {w} x {ht}");
    assert!(w <= before.0 + 1e-9 && ht <= before.1 + 1e-9, "and stays inside its old rectangle: {before:?} -> {w} x {ht}");
    assert!((w - before.0).abs() < 1e-9 || (ht - before.1).abs() < 1e-9, "as large as it can be");
    assert!((vh - 20.0).abs() < 1e-9, "the view height is the window's");
    // One undo step.
    s.undo().unwrap();
    assert_eq!(viewport_of(&s, "A"), before, "undo restores the viewport and its view");
}

#[test]
fn a_clipped_viewport_keeps_its_shape_and_shows_the_whole_window() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    // A viewport clipped by some object (the entity need only exist).
    let any = s.doc().unwrap().layout("A").unwrap().entities.iter().map(|e| e.handle).find(|x| *x != hh).unwrap_or(hh);
    s.doc_mut()
        .unwrap()
        .modify_entity(hh, |e| {
            if let cadcraft_doc::EntityKind::Viewport(v) = &mut e.kind {
                v.clip = Some(any);
            }
        })
        .unwrap();
    let before = viewport_of(&s, "A");
    s.execute("layout.setarea", &json!({"handle": h, "window": [[10, 10], [70, 30]]})).unwrap();
    let (w, ht, _) = viewport_of(&s, "A");
    assert!((w - before.0).abs() < 1e-12 && (ht - before.1).abs() < 1e-12, "the clipped viewport keeps its shape");
    let a = area_of(&mut s, "A");
    assert!(
        corner(&a, 0, 0) <= 10.0 && corner(&a, 1, 0) >= 70.0 && corner(&a, 0, 1) <= 10.0 && corner(&a, 1, 1) >= 30.0,
        "the whole window is in view: {a}"
    );
}

/// A clipped viewport keeps its shape, so a window of a proportion an unclipped one cannot take is
/// shown through it all the same, and the viewport stays listed.
#[test]
fn a_clipped_viewport_takes_a_window_an_unclipped_one_refuses() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    assert!(s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [1e5, 1]]})).is_err(), "unclipped: refused");
    let any = s.doc().unwrap().layout("A").unwrap().entities.iter().map(|e| e.handle).find(|x| *x != hh).unwrap_or(hh);
    s.doc_mut()
        .unwrap()
        .modify_entity(hh, |e| {
            if let cadcraft_doc::EntityKind::Viewport(v) = &mut e.kind {
                v.clip = Some(any);
            }
        })
        .unwrap();
    s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [1e5, 1]]})).unwrap();
    assert_eq!(areas(&mut s).len(), 1, "the viewport is still listed");
}

#[test]
fn bad_windows_for_setarea_are_errors_that_change_nothing() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = areas(&mut s);
    let h = before[0]["handle"].as_str().unwrap().to_string();
    for w in [
        json!([[1, 1], [1, 9]]),
        json!([[1, 1], [9, 1]]),
        json!([[1, 1]]),
        json!("all"),
        json!([[1, 1], ["a", 2]]),
        json!([[0, 0], [1e300, 1]]),
        json!([[-1e300, 0], [1e300, 1]]),
        json!([[0, 0], [1e-12, 1e-12]]),
    ] {
        assert!(s.execute("layout.setarea", &json!({"handle": h, "window": w})).is_err(), "{w}");
    }
    assert_eq!(areas(&mut s), before, "nothing changed");
    // A locked viewport is refused for a window too.
    s.execute("mview", &json!({"option": "lock", "handles": [h], "locked": true, "layout": "A"})).unwrap();
    assert!(s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [5, 5]]})).is_err());
}

#[test]
fn a_new_layout_can_take_the_proportion_of_its_window() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "Plain", "window": [[0, 0], [60, 20]]})).unwrap();
    s.execute("layout.new", &json!({"name": "Fitted", "window": [[0, 0], [60, 20]], "adapt": true})).unwrap();
    let plain = viewport_of(&s, "Plain");
    let fitted = viewport_of(&s, "Fitted");
    assert!((fitted.0 / fitted.1 - 3.0).abs() < 1e-9, "the viewport has the window's proportion: {fitted:?}");
    assert!(fitted.0 <= plain.0 + 1e-9 && fitted.1 <= plain.1 + 1e-9, "inside the printable area the plain one fills: {plain:?} / {fitted:?}");
    assert!((plain.0 / plain.1 - 3.0).abs() > 1e-3, "without `adapt` the viewport keeps the printable area's shape");
    let a = area_of(&mut s, "Fitted");
    assert!((corner(&a, 0, 0) - 0.0).abs() < 1e-9 && (corner(&a, 1, 0) - 60.0).abs() < 1e-9, "the fitted layout shows exactly the window: {a}");
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("Fitted").is_none());
}

/// A window so long or so tall that the viewport's short side would vanish is refused before anything changes.
#[test]
fn extreme_proportions_are_refused_and_change_nothing() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = areas(&mut s);
    let viewport_before = viewport_of(&s, "A");
    let h = before[0]["handle"].as_str().unwrap().to_string();
    let layouts_before = s.doc().unwrap().layouts.len();
    for w in [json!([[0, 0], [1e11, 1e-8]]), json!([[0, 0], [1e-8, 1e11]]), json!([[0, 0], [100001, 10]]), json!([[0, 0], [10, 100001]])] {
        assert!(s.execute("layout.setarea", &json!({"handle": h, "window": w})).is_err(), "{w}");
        assert!(s.execute("layout.new", &json!({"name": "Thin", "window": w, "adapt": true})).is_err(), "{w}");
    }
    assert_eq!(areas(&mut s), before, "no area changed");
    assert_eq!(viewport_of(&s, "A"), viewport_before, "and the viewport kept its shape");
    assert_eq!(s.doc().unwrap().layouts.len(), layouts_before, "no layout was left behind");
    // The widest proportion still allowed works, and the viewport stays listed.
    s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [10000, 1]]})).unwrap();
    assert_eq!(areas(&mut s).len(), 1, "the viewport is still listed");
    let (w, ht, _) = viewport_of(&s, "A");
    assert!(w > 1e-9 && ht > 1e-9, "{w} x {ht}");
    // Without `adapt` a long window is fine for layout.new: the viewport keeps the printable area's shape.
    s.execute("layout.new", &json!({"name": "Long", "window": [[0, 0], [1e11, 1e-8]]})).unwrap();
}

/// A viewport that is already tiny can't take a window whose proportion would leave a side below what a
/// viewport can be: refused before anything changes.
#[test]
fn a_window_that_would_leave_a_tiny_viewport_too_small_is_refused() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(hh, |e| {
            if let cadcraft_doc::EntityKind::Viewport(v) = &mut e.kind {
                v.width = 1e-5;
                v.height = 1e-5;
            }
        })
        .unwrap();
    let before = (areas(&mut s), viewport_of(&s, "A"));
    // 1e4 : 1 is within the proportion limit, but the short side would be 1e-9.
    assert!(s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [1e4, 1]]})).is_err());
    assert_eq!((areas(&mut s), viewport_of(&s, "A")), before, "nothing changed");
}

/// The layouts a drawing starts with have no viewport and so no area: `layout.setarea` with a layout
/// name and a window gives one, and a refused window leaves the layout as it was.
#[test]
fn a_layout_without_a_viewport_gets_one_from_a_window() {
    let mut s = session();
    assert!(areas(&mut s).is_empty(), "the starting layouts show nothing");
    let before = s.doc().unwrap().layout("Layout1").unwrap().entities.len();
    assert!(s.execute("layout.setarea", &json!({"layout": "Layout1", "window": [[0, 0], [1e5, 1]]})).is_err(), "too thin");
    assert!(s.execute("layout.setarea", &json!({"layout": "Layout1"})).is_err(), "no window");
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().entities.len(), before, "nothing was left behind");
    s.execute("layout.setarea", &json!({"layout": "Layout1", "window": [[0, 0], [40, 20]]})).unwrap();
    let a = areas(&mut s);
    assert_eq!(a.len(), 1);
    assert_eq!(a[0]["layout"], "Layout1");
    // Once it has one, the layout name moves that viewport.
    s.execute("layout.setarea", &json!({"layout": "Layout1", "window": [[10, 10], [50, 30]]})).unwrap();
    assert_eq!(areas(&mut s).len(), 1, "still one viewport");
    assert!(corner(&area_of(&mut s, "Layout1"), 0, 0) >= 9.0);
}

/// A viewport on a locked layer keeps its area, as the grip and move commands keep it, and comes back to
/// work when the layer is unlocked.
#[test]
fn a_viewport_on_a_locked_layer_keeps_its_area() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let before = areas(&mut s);
    let h = before[0]["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    let layer = s.doc().unwrap().entity(hh).unwrap().common.layer.clone();
    s.execute("layer.set", &json!({"name": layer, "locked": true})).unwrap();
    assert!(s.execute("layout.setarea", &json!({"handle": h, "center": [5, 5]})).is_err(), "by handle");
    assert!(s.execute("layout.setarea", &json!({"layout": "A", "window": [[0, 0], [10, 10]]})).is_err(), "by layout name");
    assert_eq!(areas(&mut s), before, "nothing changed");
    s.execute("layer.set", &json!({"name": layer, "locked": false})).unwrap();
    s.execute("layout.setarea", &json!({"handle": h, "center": [5, 5]})).unwrap();
}

/// A refused `layout.setarea` that had made a viewport for its layout leaves the drawing as it was and
/// records no undo step of its own.
#[test]
fn a_refused_setarea_leaves_no_viewport_and_no_undo_step() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let entities = s.doc().unwrap().layout("Layout1").unwrap().entities.len();
    // The viewport made for the layout goes on the current layer; locked, it refuses the window after it exists.
    let layer = s.current_common().layer.clone();
    s.execute("layer.set", &json!({"name": layer, "locked": true})).unwrap();
    assert!(s.execute("layout.setarea", &json!({"layout": "Layout1", "window": [[0, 0], [40, 20]]})).is_err());
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().entities.len(), entities, "no viewport was left behind");
    // One undo takes back the layer lock: no step of the refused command lies on top of it.
    s.undo().unwrap();
    assert!(!s.doc().unwrap().layer(&layer).unwrap().locked, "the step undone is the lock's, not the refused command's");
}

/// The view a clipped viewport ends with is limited like the one `center` and `height` give.
#[test]
fn a_window_too_large_for_a_clipped_viewport_is_refused() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "A", "window": [[0, 0], [40, 20]]})).unwrap();
    let h = areas(&mut s)[0]["handle"].as_str().unwrap().to_string();
    let hh = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    let any = s.doc().unwrap().layout("A").unwrap().entities.iter().map(|e| e.handle).find(|x| *x != hh).unwrap_or(hh);
    s.doc_mut()
        .unwrap()
        .modify_entity(hh, |e| {
            if let cadcraft_doc::EntityKind::Viewport(v) = &mut e.kind {
                v.clip = Some(any);
            }
        })
        .unwrap();
    let before = (areas(&mut s), viewport_of(&s, "A"));
    assert!(s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [1e13, 1e13]]})).is_err());
    assert_eq!((areas(&mut s), viewport_of(&s, "A")), before, "nothing changed");
    s.execute("layout.setarea", &json!({"handle": h, "window": [[0, 0], [1e5, 1]]})).unwrap();
}
