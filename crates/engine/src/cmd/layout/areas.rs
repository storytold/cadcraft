//! The part of the model each layout shows: `layout.areas` lists the rectangle every layout
//! viewport covers in model space, `layout.setarea` moves or resizes one of them.
//!
//! A viewport keeps its shape, so an area keeps its aspect ratio: it is a centre and a height,
//! and its width follows from the viewport's.

use cadcraft_doc::{EntityKind, Handle, Space, Viewport};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::super::{bad, point_param};
use crate::{Result, Session};

/// The largest model extent an area may have.
const MAX_EXTENT: f64 = 1e12;

/// The corners `[min, max]` of the model area `v` shows, or `None` for a viewport that shows nothing.
fn window(v: &Viewport) -> Option<[Vec2; 2]> {
    if v.id == 1 || !(v.height > 1e-12 && v.view_height > 1e-12) {
        return None;
    }
    let half = Vec2::new(v.view_height * v.width / v.height, v.view_height) * 0.5;
    Some([v.view_center - half, v.view_center + half])
}

/// `layout.areas`: every layout's viewports, in tab order, with the model area each shows.
pub(super) fn run_areas(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let mut layouts: Vec<_> = d.layouts.iter().collect();
    layouts.sort_by_key(|l| l.tab_order);
    let mut areas = Vec::new();
    for l in layouts {
        for e in l.entities.iter() {
            let EntityKind::Viewport(v) = &e.kind else { continue };
            let Some([a, b]) = window(v) else { continue };
            areas.push(json!({
                "layout": l.name,
                "tabOrder": l.tab_order,
                "handle": e.handle.hex(),
                "window": [[a.x, a.y], [b.x, b.y]],
                "on": v.on,
                "locked": v.locked,
                "clipped": v.clip.is_some(),
            }));
        }
    }
    Ok(Value::Array(areas))
}

/// The widest (or, inverted, the tallest) proportion a window may have for a viewport to take it. A more
/// extreme window would shrink the viewport's short side below what a viewport can be.
const MAX_PROPORTION: f64 = 1e4;

/// The shortest side, in paper units, a viewport may be left with by a window that gives it a new proportion.
const MIN_VIEWPORT_SIDE: f64 = 1e-6;

/// Whether the viewport can take window `w`'s proportion: neither side is thousands of times the other.
pub(super) fn proportion_ok(w: Bounds2) -> bool {
    let a = w.width() / w.height();
    (1.0 / MAX_PROPORTION..=MAX_PROPORTION).contains(&a)
}

/// Make viewport `h` show exactly the model window `w`, whatever its proportion. The viewport takes
/// the window's proportion: the biggest such rectangle inside its current one, with the same centre,
/// so the scale stays and it stays on the sheet. A viewport clipped by an object keeps its shape and
/// shows the whole window with room to spare.
pub(super) fn fit_viewport(s: &mut Session, h: Handle, w: Bounds2) -> Result<()> {
    let (ww, wh) = (w.width(), w.height());
    // Refused before anything changes: a window this long or this tall would shrink the viewport's short
    // side to nothing, and a viewport that small is no longer listed or selectable.
    // A viewport clipped by an object keeps its shape: neither check below applies to it.
    let unclipped = matches!(s.doc()?.entity(h).map(|e| &e.kind), Some(EntityKind::Viewport(v)) if v.clip.is_none());
    if unclipped && !proportion_ok(w) {
        return Err(bad("layout.setarea", "the window is too long or too tall for a viewport to take its proportion"));
    }
    // The rectangle the viewport would have, worked out before anything changes: neither side may fall
    // below what a viewport can be (`window()` skips smaller ones), so it stays listed and selectable.
    if let Some(cadcraft_doc::EntityKind::Viewport(v)) = s.doc()?.entity(h).map(|e| &e.kind)
        && v.clip.is_none()
    {
        let k = (v.width / ww).min(v.height / wh);
        if !(ww * k >= MIN_VIEWPORT_SIDE && wh * k >= MIN_VIEWPORT_SIDE) {
            return Err(bad("layout.setarea", "the window would leave the viewport too small to use"));
        }
    } else if let Some(EntityKind::Viewport(v)) = s.doc()?.entity(h).map(|e| &e.kind) {
        // A clipped viewport keeps its shape and shows the whole window: the view it ends with has the
        // same limits as one given by `center` and `height`.
        let aspect = v.width / v.height.max(1e-12);
        let view_height = wh.max(ww / aspect);
        if !(view_height < MAX_EXTENT && view_height * aspect < MAX_EXTENT) {
            return Err(bad("layout.setarea", "the window is too large for the viewport to show"));
        }
    }
    s.doc_mut()?.modify_entity(h, |e| {
        let EntityKind::Viewport(v) = &mut e.kind else { return };
        v.view_center = w.center();
        if v.clip.is_none() {
            // The scale (paper units per model unit) that fits the window in the current rectangle.
            let k = (v.width / ww).min(v.height / wh);
            v.width = ww * k;
            v.height = wh * k;
            v.view_height = wh;
        } else {
            let aspect = v.width / v.height.max(1e-12);
            v.view_height = wh.max(ww / aspect);
        }
    })?;
    Ok(())
}

/// `layout.setarea {handle, window?: [[x1, y1], [x2, y2]], center?: [x, y], height?}`: show another part of
/// the model through a viewport. `window` shows exactly that area, of any proportion: the viewport takes
/// its shape (see [`fit_viewport`]). Without it, `center` moves the area and `height` resizes it keeping the
/// viewport's shape; the one left out stays. A locked viewport is refused, as for a zoom inside it.
pub(super) fn run_setarea(s: &mut Session, p: &Value) -> Result<Value> {
    let given = p.get("handle").and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)));
    let keep = s.state()?.doc.clone();
    let r = (|| {
        let h = match (given, p.get("layout").and_then(Value::as_str)) {
            (Some(h), _) => h,
            (None, Some(name)) => viewport_of_layout(s, name, p)?,
            (None, None) => return Err(bad("layout.setarea", "`handle` or `layout` is required")),
        };
        set_area(s, p, h)
    })();
    if r.is_err() {
        // A refused call leaves the drawing as it was, the viewport made for it included, and no undo step.
        s.state_mut()?.restore_drawing(keep);
    }
    r
}

/// The viewport of layout `name` that `layout.setarea` acts on: the layout's first viewport, or, when it has none, a new one over the printable area (which needs a `window`).
fn viewport_of_layout(s: &mut Session, name: &str, p: &Value) -> Result<Handle> {
    let name = super::layout_name("layout.setarea", s.doc()?, name)?;
    let existing =
        s.doc()?.layout(&name).and_then(|l| l.entities.iter().find(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1)).map(|e| e.handle));
    if let Some(h) = existing {
        return Ok(h);
    }
    let Some(w) = super::window_param(p, "layout.setarea")? else {
        return Err(bad("layout.setarea", "a layout without a viewport needs a `window`"));
    };
    if !proportion_ok(w) {
        return Err(bad("layout.setarea", "the window is too long or too tall for a viewport to take its proportion"));
    }
    let rect = super::printable(s, &name)?;
    let h = super::add_viewports(s, &Space::Paper(name), rect, 1, "")?
        .first()
        .copied()
        .ok_or_else(|| bad("layout.setarea", "the layout could not get a viewport"))?;
    Ok(h)
}

fn set_area(s: &mut Session, p: &Value, h: Handle) -> Result<Value> {
    let space = s.doc()?.space_of(h);
    let Some(Space::Paper(layout)) = space else {
        return Err(bad("layout.setarea", "`handle` is not a layout viewport"));
    };
    let current = match s.doc()?.space(&Space::Paper(layout.clone())).and_then(|st| st.get(h)).map(|e| e.kind.clone()) {
        Some(EntityKind::Viewport(v)) if v.id != 1 => v,
        _ => return Err(bad("layout.setarea", "`handle` is not a layout viewport")),
    };
    if current.locked {
        return Err(bad("layout.setarea", "the viewport is locked"));
    }
    if super::super::curves::is_locked(s, h) {
        return Err(bad("layout.setarea", "the viewport's layer is locked"));
    }
    if let Some(w) = super::window_param(p, "layout.setarea")? {
        fit_viewport(s, h, w)?;
        return Ok(json!({ "layout": layout, "handle": h.hex(), "window": [[w.min.x, w.min.y], [w.max.x, w.max.y]] }));
    }
    let center = match p.get("center").filter(|c| !c.is_null()) {
        Some(_) => point_param(p, "center").map(|c| Vec2::new(c.x, c.y)).ok_or_else(|| bad("layout.setarea", "`center` is [x, y]"))?,
        None => current.view_center,
    };
    let height = match p.get("height").filter(|v| !v.is_null()) {
        Some(v) => v.as_f64().ok_or_else(|| bad("layout.setarea", "`height` is a number"))?,
        None => current.view_height,
    };
    let width = height * current.width / current.height.max(1e-12);
    let finite = center.is_finite() && height.is_finite();
    if !finite
        || !(height > 1e-9 && height < MAX_EXTENT && width > 1e-9 && width < MAX_EXTENT)
        || center.x.abs() > MAX_EXTENT
        || center.y.abs() > MAX_EXTENT
    {
        return Err(bad("layout.setarea", "the area needs a finite centre and a height above zero"));
    }
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.view_center = center;
            v.view_height = height;
        }
    })?;
    Ok(json!({ "layout": layout, "handle": h.hex(), "center": [center.x, center.y], "height": height }))
}

/// A layout viewport that shows model space, with its clip outline built once for many point tests.
pub(crate) struct ShownArea {
    v: Viewport,
    clip: Option<cadcraft_render::clip::PolyClip>,
}

/// The viewports of the layout called `name` (any case) that show model space, or `None` when
/// there is no such layout. A viewport that is off, invisible or hidden (HIDEOBJECTS) shows nothing, as when
/// drawn; its layer is not checked.
pub(crate) fn layout_viewports(d: &cadcraft_doc::Drawing, name: &str) -> Option<Vec<ShownArea>> {
    let l = d.layout(name)?;
    Some(
        l.entities
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Viewport(v) if v.on && d.viewport_displays(e) && !d.is_hidden_object(e.handle) && window(v).is_some() => {
                    Some(ShownArea { v: v.clone(), clip: cadcraft_render::viewport_clip(d, e.handle, v) })
                }
                _ => None,
            })
            .collect(),
    )
}

/// Is the model point `at` in the area one of `viewports` shows: its sheet image (twist and
/// scale applied) is inside the viewport's clip outline, or its rectangle when it is not clipped?
pub(crate) fn shows(viewports: &[ShownArea], at: Vec2) -> bool {
    viewports.iter().any(|a| super::viewports::inside(a.clip.as_ref(), &a.v, a.v.model_to_paper(at)))
}
