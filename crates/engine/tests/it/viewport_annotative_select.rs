//! Annotative objects seen through an active MSPACE layout viewport are picked and selected at the
//! viewport's annotation scale (`DocState::anno_view`), matching how the viewport draws them and
//! places their grips, rather than at `CANNOSCALE` (#4335).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Handle, Space, ViewportBounds};
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::select::{self, SelectKind, SelectMode};
use serde_json::{Value, json};

fn setvar(s: &mut Session, name: &str, value: Value) {
    s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
}

fn handle(r: &Value) -> Handle {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).and_then(Handle::parse_hex).unwrap()
}

/// Annotative text "NOTE" at (0, 0) with paper height 0.25 supporting 1:1 and 1:50, CANNOSCALE
/// reset to 1:1, and an active Layout1 viewport at 1:50 (MSPACE).
fn viewport_at_50_with_text() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let text = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [text.hex()], "add": "1:50" })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));

    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();
    assert!((s.anno_view().unwrap() - 50.0).abs() < 1e-9);
    (s, text, vh)
}

#[test]
fn annotative_text_in_active_viewport_is_picked_at_viewport_scale() {
    let (mut s, text, _vh) = viewport_at_50_with_text();
    let d = s.doc().unwrap();
    let mut vb = ViewportBounds::with_anno_scale(s.viewport_frozen(), s.anno_view());
    let drawn = vb.entity_bounds(d, d.entity(text).unwrap());
    // At 1:50, paper height 0.25 draws 12.5 units tall, far beyond the 0.25-unit 1:1 box.
    assert!(drawn.height() > 10.0, "expected 1:50 bounds, got {drawn:?}");
    let mid = drawn.center();
    assert!(mid.y > 4.0, "midpoint should sit well outside the 1:1 box: {mid:?}");

    // Direct select command at midpoint picks the text.
    let picked = s.execute("select", &json!({ "at": [mid.x, mid.y], "aperture": 0.5 })).unwrap();
    assert_eq!(picked["handles"], json!([text.hex()]), "pick on 1:50 text: {picked}");

    // idle_click and pick_object also find it through the viewport.
    s.set_selection(Vec::new());
    s.idle_click(mid, false).unwrap();
    assert_eq!(s.selection(), vec![text]);
    assert_eq!(s.pick_object(&Space::Model, mid, 0.5).unwrap(), Some(text));

    // A window that only covers the tiny 1:1 box does NOT enclose the 1:50 text, whereas a window
    // enclosing the 1:50 bounds does.
    let small_window = Bounds2::new(Vec2::new(-0.5, -0.5), Vec2::new(2.0, 1.0));
    assert!(select::select_window_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), small_window, false).is_empty());
    let big_window = drawn.expand(1.0);
    assert_eq!(select::select_window_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), big_window, false), vec![text]);

    // Crossing window, fence, and crossing/window polygon over the 1:50 text all select it.
    let crossing_box = Bounds2::new(mid - Vec2::new(0.5, 0.5), mid + Vec2::new(0.5, 0.5));
    assert_eq!(select::select_window_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), crossing_box, true), vec![text]);
    let fence = [Vec2::new(drawn.min.x - 1.0, mid.y), Vec2::new(drawn.max.x + 1.0, mid.y)];
    assert_eq!(select::select_fence_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), &fence), vec![text]);
    let cpoly = [
        Vec2::new(drawn.min.x - 1.0, mid.y - 0.5),
        Vec2::new(drawn.max.x + 1.0, mid.y - 0.5),
        Vec2::new(drawn.max.x + 1.0, mid.y + 0.5),
        Vec2::new(drawn.min.x - 1.0, mid.y + 0.5),
    ];
    assert_eq!(select::select_polygon_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), &cpoly, true), vec![text]);
    let wpoly = [
        Vec2::new(big_window.min.x, big_window.min.y),
        Vec2::new(big_window.max.x, big_window.min.y),
        Vec2::new(big_window.max.x, big_window.max.y),
        Vec2::new(big_window.min.x, big_window.max.y),
    ];
    assert_eq!(select::select_polygon_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), &wpoly, false), vec![text]);
    let mut mode = SelectMode { kind: SelectKind::Window, pts: vec![big_window.min, big_window.max] };
    assert_eq!(mode.select_in_view(s.doc().unwrap(), &Space::Model, s.select_view()), Some(vec![text]));
    mode.kind = SelectKind::Fence;
    mode.pts = fence.to_vec();
    assert_eq!(mode.select_in_view(s.doc().unwrap(), &Space::Model, s.select_view()), Some(vec![text]));

    // Leaving the viewport back to the Model tab (CANNOSCALE = 1:1) restores 1:1 picking.
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert_eq!(s.anno_view(), None);
    let miss = s.execute("select", &json!({ "at": [mid.x, mid.y], "aperture": 0.5 })).unwrap();
    assert_eq!(miss["selected"], json!(0), "in Model space at 1:1, the 1:50 midpoint should miss");
}

fn viewport_at_50_with_offset_text() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let text = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [text.hex()], "add": "1:50" })).unwrap();
    // Move only the 1:50 representation to (100, 100); 1:1 remains at (0, 0).
    s.execute("grip.move", &json!({ "handle": text.hex(), "index": 0, "to": [100, 100] })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));

    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [100, 100] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();
    (s, text)
}

#[test]
fn annotative_text_moved_at_viewport_scale_is_picked_where_viewport_draws_it() {
    let (mut s, text) = viewport_at_50_with_offset_text();
    let d = s.doc().unwrap();
    let mut vb = ViewportBounds::with_anno_scale(s.viewport_frozen(), s.anno_view());
    let drawn = vb.entity_bounds(d, d.entity(text).unwrap());
    assert!(drawn.min.x > 95.0 && drawn.min.y > 95.0, "1:50 bounds should be near (100, 100): {drawn:?}");

    // Clicking where 1:50 draws it succeeds; clicking where 1:1 sits at the origin misses.
    let hit = s.execute("select", &json!({ "at": [drawn.center().x, drawn.center().y], "aperture": 0.5 })).unwrap();
    assert_eq!(hit["handles"], json!([text.hex()]));
    let miss_origin = s.execute("select", &json!({ "at": [0.1, 0.1], "aperture": 0.05 })).unwrap();
    assert_eq!(miss_origin["selected"], json!(0), "1:1 origin position must not be picked in a 1:50 viewport");
}

#[test]
fn stretch_does_not_count_offset_text_when_only_the_viewport_representation_crosses() {
    let (mut s, text) = viewport_at_50_with_offset_text();
    let window = [[99, 99], [105, 105]];
    let selected = s.execute("select", &json!({ "window": window, "crossing": true })).unwrap();
    assert_eq!(selected["handles"], json!([text.hex()]));
    let d = s.doc().unwrap();
    let before = d.entity(text).unwrap().clone();
    assert!(!d.layer(&before.common.layer).unwrap().locked);

    let result = s.execute("stretch", &json!({ "window": window, "delta": [5, 0] })).unwrap();
    assert_eq!(s.doc().unwrap().entity(text).unwrap(), &before);
    assert_eq!(result["stretched"], 0);
}

#[test]
fn annotative_text_in_indexed_drawing_is_picked_at_viewport_scale() {
    let (mut s, text, _vh) = viewport_at_50_with_text();
    // Push model space past MIN_INDEXED (256) so SpatialIndex serves the query.
    for i in 0..270 {
        let x = 500.0 + f64::from(i);
        s.execute("line", &json!({ "points": [[x, 0.0], [x, 1.0]] })).unwrap();
    }
    assert!(s.doc().unwrap().model.len() >= cadcraft_engine::spatial::MIN_INDEXED);

    let d = s.doc().unwrap();
    let mut vb = ViewportBounds::with_anno_scale(s.viewport_frozen(), s.anno_view());
    let mid = vb.entity_bounds(d, d.entity(text).unwrap()).center();
    assert!(mid.y > 4.0);

    assert_eq!(select::pick_in_view(d, &Space::Model, s.select_view(), mid, 0.5), Some(text));
    assert_eq!(select::pick_all_in_view(d, &Space::Model, s.select_view(), mid, 0.5), vec![text]);
}

#[test]
fn annotative_mtext_and_blank_mtext_follow_viewport_scale() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let mtext = handle(&s.execute("mtext", &json!({ "at": [0, 0], "text": "LABEL", "height": 0.25, "width": 2.0 })).unwrap());
    let blank = handle(&s.execute("mtext", &json!({ "at": [200, 0], "text": "   ", "height": 0.25, "width": 2.0 })).unwrap());
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [mtext.hex(), blank.hex()], "add": "1:50" })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));

    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();

    // Non-blank MTEXT at 1:50: top-left attach puts text from y = 0 down to y = -12.5, width 100.
    let mtext_hit = s.execute("select", &json!({ "at": [10.0, -6.0], "aperture": 0.5 })).unwrap();
    assert_eq!(mtext_hit["handles"], json!([mtext.hex()]));

    // Blank MTEXT at (200, 0) at 1:50: width 100, height 12.5 -> (250, -6) is inside the 1:50 frame
    // and far outside the 1:1 frame (200..202, -0.25..0).
    let blank_hit = s.execute("select", &json!({ "at": [250.0, -6.0], "aperture": 0.5 })).unwrap();
    assert_eq!(blank_hit["handles"], json!([blank.hex()]));
}

#[test]
fn annotative_object_hidden_at_viewport_scale_is_not_selected() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    // Only supports 1:1 (does NOT add 1:50).
    let text = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "ONLY1", "height": 1.0 })).unwrap());
    setvar(&mut s, "ANNOALLVISIBLE", json!(0));

    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();

    // Even though CANNOSCALE is 1:1, the active 1:50 viewport hides `text`.
    let d = s.doc().unwrap();
    let view = s.select_view();
    assert_eq!(select::pick_in_view(d, &Space::Model, view, Vec2::new(1.0, 0.5), 1.0), None);
    assert!(select::select_window_in_view(d, &Space::Model, view, Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(20.0, 20.0)), true).is_empty());
    assert!(select::select_fence_in_view(d, &Space::Model, view, &[Vec2::new(-1.0, 0.5), Vec2::new(10.0, 0.5)]).is_empty());
    let all = s.execute("selectall", &json!({})).unwrap();
    assert_eq!(all["selected"], json!(0));

    // Group expansion (PICKSTYLE=1) must also skip the 1:1-only annotative member hidden in the
    // 1:50 viewport when another visible member of the same group is picked.
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    let line = handle(&s.execute("line", &json!({ "points": [[50, 0], [60, 0]] })).unwrap());
    s.execute("group", &json!({ "name": "G1", "handles": [line.hex(), text.hex()] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();
    let picked = s.execute("select", &json!({ "at": [55.0, 0.0], "aperture": 0.5 })).unwrap();
    assert_eq!(picked["handles"], json!([line.hex()]), "group expansion must not pull in hidden annotative member");
}

#[test]
fn annotative_block_reference_is_picked_at_viewport_scale() {
    let mut s = Session::new();
    let line = handle(&s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap());
    let blk = s.execute("block", &json!({ "name": "Tag", "base": [0, 0], "handles": [line.hex()], "annotative": true })).unwrap();
    let ins = Handle::parse_hex(blk["insert"].as_str().unwrap()).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:50"));
    s.execute("objectscale", &json!({ "handles": [ins.hex()], "add": "1:50" })).unwrap();
    setvar(&mut s, "CANNOSCALE", json!("1:1"));

    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();

    // At 1:50 the 1-unit line inside the annotative block spans (0, 0)..(50, 0); clicking at (30, 0)
    // picks it in the 1:50 viewport and misses in Model space at 1:1.
    let hit = s.execute("select", &json!({ "at": [30.0, 0.0], "aperture": 0.5 })).unwrap();
    assert_eq!(hit["handles"], json!([ins.hex()]));
    let fence = select::select_fence_in_view(s.doc().unwrap(), &Space::Model, s.select_view(), &[Vec2::new(30.0, -2.0), Vec2::new(30.0, 2.0)]);
    assert_eq!(fence, vec![ins]);
}
