//! View menu: ZOOM (with Realtime and Dynamic), PAN, REGEN, REDRAW, named views (VIEW), the view
//! twist (DVIEW TWist), layout switching.

use cadcraft_doc::{BlockBoundsCache, Drawing, Space, entity_bounds_cached};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::machines::{SelectRun, number};
use super::{CommandSpec, bad, bool_or, f64_or, f64_req, ok, point_param, point_req, str_param, targets};

use crate::view::{Refused, usable_view};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step, View};

pub(crate) mod dview;
mod named_views;
mod vports;

pub(super) use vports::{config_names, config_tiles, model_vports, tile_model};

pub fn specs() -> Vec<CommandSpec> {
    let mut v = vec![
        CommandSpec::new("zoom", "Zoom", run_zoom)
            .alias(&["z"])
            .params("{mode: extents|all|window|previous|in|out|center|dynamic|scale|realtime|object, p1?, p2?, center?, height?, factor?, xp?: bool (scale relative to paper space: in a viewport, `factor` paper units per model unit), limits?: bool (scale relative to the limits)} (center/dynamic: `center` + `height`, or `factor` with `xp`/`limits`; realtime: `factor` about the view centre; typed: Enter at the first prompt starts Realtime) → {refused?: why a fit (extents, all, window, object) left the view alone, as said on the command line}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(ZoomM::default()))),
        CommandSpec::new("zoom.realtime", "Zoom Realtime", |s, p| zoom(s, &with_mode(p.clone(), "realtime", None)))
            .menu(&["View", "Zoom", "Realtime"])
            .params("{factor} (> 1 zooms in, about the view centre); interactive: drag up to zoom in, down to zoom out, Esc or Enter ends")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(ZoomM { start: ZoomStart::Realtime, ..Default::default() }))),
        CommandSpec::new("zoom.dynamic", "Zoom Dynamic", |s, p| zoom(s, &with_mode(p.clone(), "dynamic", None)))
            .menu(&["View", "Zoom", "Dynamic"])
            .params("{center, height}; interactive: a view box over the drawing extents, a point places it, the next sizes it, Enter accepts")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(ZoomM { start: ZoomStart::Dynamic, ..Default::default() }))),
        CommandSpec::new("zoom.previous", "Zoom Previous", |s, _| zoom(s, &json!({"mode":"previous"})))
            .menu(&["View", "Zoom", "Previous"])
            .noundo()
            .transparent(),
        CommandSpec::new("zoom.window", "Zoom Window", |s, p| zoom(s, &with_mode(p.clone(), "window", None)))
            .menu(&["View", "Zoom", "Window"])
            .params("{p1, p2}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(ZoomM { window: true, ..Default::default() }))),
        CommandSpec::new("zoom.in", "Zoom In", |s, _| zoom(s, &json!({"mode":"in"}))).menu(&["View", "Zoom", "In"]).noundo().transparent(),
        CommandSpec::new("zoom.out", "Zoom Out", |s, _| zoom(s, &json!({"mode":"out"}))).menu(&["View", "Zoom", "Out"]).noundo().transparent(),
        CommandSpec::new("zoom.all", "Zoom All", |s, _| zoom(s, &json!({"mode":"all"}))).menu(&["View", "Zoom", "All"]).noundo().transparent(),
        CommandSpec::new("zoom.extents", "Zoom Extents", |s, _| zoom(s, &json!({"mode":"extents"})))
            .menu(&["View", "Zoom", "Extents"])
            .noundo()
            .transparent(),
        CommandSpec::new("zoom.object", "Zoom Object", |s, p| {
            zoom(s, &json!({"mode":"object", "handles": p.get("handles").cloned().unwrap_or(Value::Null)}))
        })
        .menu(&["View", "Zoom", "Object"])
        .params("{handles?}")
        .noundo()
        .transparent()
        .interactive(|_| Ok(Box::new(SelectRun::new("zoom.object", "ZOOM")))),
        CommandSpec::new("pan", "Pan", run_pan)
            .menu(&["View", "Pan", "Realtime"])
            .alias(&["p"])
            .params("{delta: [dx,dy]} | {from, to} | {center}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(PanM))),
        CommandSpec::new("-pan", "Pan", run_pan)
            .params("{delta: [dx,dy]} | {from, to} | {center}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(PanPointsM::default()))),
        CommandSpec::new("pan.left", "Pan Left", |s, _| pan_frac(s, Vec2::new(-0.25, 0.0))).menu(&["View", "Pan", "Left"]).noundo().transparent(),
        CommandSpec::new("pan.right", "Pan Right", |s, _| pan_frac(s, Vec2::new(0.25, 0.0))).menu(&["View", "Pan", "Right"]).noundo().transparent(),
        CommandSpec::new("pan.up", "Pan Up", |s, _| pan_frac(s, Vec2::new(0.0, 0.25))).menu(&["View", "Pan", "Up"]).noundo().transparent(),
        CommandSpec::new("pan.down", "Pan Down", |s, _| pan_frac(s, Vec2::new(0.0, -0.25))).menu(&["View", "Pan", "Down"]).noundo().transparent(),
        CommandSpec::new("regen", "Regen", |s, _| {
            // Table formulas are recalculated (as on UPDATEFIELD).
            super::table::recalc(s, None)?;
            s.touch();
            s.state_mut()?.regens += 1;
            Ok(json!({"message": "Regenerating model."}))
        })
        .menu(&["View", "Regen"])
        .alias(&["re"])
        .noundo(),
        CommandSpec::new("regenall", "Regen All", |s, _| {
            s.touch();
            s.state_mut()?.regens += 1;
            Ok(json!({"message": "Regenerating all viewports."}))
        })
        .menu(&["View", "Regen All"])
        .alias(&["rea"])
        .noundo(),
        CommandSpec::new("redraw", "Redraw", |s, _| {
            s.touch();
            ok()
        })
        .menu(&["View", "Redraw"])
        .alias(&["r"])
        .noundo()
        .transparent(),
        dview::spec(),
        CommandSpec::new("view.set", "Set View", run_view_set)
            .params("{center: [x,y], height, twist?: degrees (default: keep the current twist; in a layout viewport it is the viewport's twist, an undoable edit; not in Paper space)}")
            .noundo(),
        CommandSpec::new("view.get", "Get View", |s, _| {
            let v = s.state()?.view();
            Ok(json!({"center": [v.center.x, v.center.y], "height": v.height, "twist": v.twist.to_degrees(), "viewportPx": [s.viewport_px.0, s.viewport_px.1]}))
        })
        .noundo(),
        CommandSpec::new("layout.set", "Switch Layout", run_layout_set).params("{name: \"Model\" | layout name}").noundo(),
    ];
    v.extend(named_views::specs());
    v.extend(vports::specs());
    v
}

fn ext_bounds(s: &Session) -> Result<Bounds2> {
    let space = s.space();
    Ok(s.doc()?.extents(&space))
}

/// Fit the view to `b`. A refused fit keeps the view, says why on the command line and returns
/// that message. (ZOOM's result carries it as `refused`: most callers echo a result's `message`
/// and would say it twice. The `cmd {json}` command line prints every result, this one too.)
fn fit(s: &mut Session, b: Bounds2) -> Result<Option<&'static str>> {
    if b.is_empty() {
        return Ok(None);
    }
    let (w, h) = s.viewport_px;
    let st = s.state_mut()?;
    let aspect = st.zoom_aspect(w / h.max(1.0));
    // A twisted view fits the box the bounds make on screen. Near the limits of a number the
    // margin or the turn overflows corners of the box, or its span, or the view holding it would
    // be taller than a number: the view stays, and the command line says so (#3812). A
    // viewport at a large scale can refuse a view as too small instead.
    let twist = st.zoom_frame().twist;
    let refused = match View::twisted_box_whole(b, twist) {
        None => Some(Refused::TooLarge),
        Some((center, bw, bh)) => {
            let height = bh.max(bw / aspect.max(1e-6)).max(1e-9);
            st.try_zoom_frame(View { center, height, twist }).err()
        }
    };
    let said = refused.map(Refused::zoom_message);
    if let Some(m) = said {
        s.echo(m);
    }
    Ok(said)
}

/// Fit the objects whose boxes are `boxes` as ZOOM Object does when none of them is in view, and
/// say whether the view moved. IMPORT adds objects at their own coordinates, and a drawing far
/// from the current view landed off screen, leaving a blank canvas with no sign of what was added
/// (#2174). A view that shows any of the boxes is left alone, and so is a layout viewport, whose
/// view is part of the drawing.
pub(crate) fn bring_into_view(s: &mut Session, boxes: &[Bounds2]) -> Result<bool> {
    let (w, h) = s.viewport_px;
    let st = s.state()?;
    let b = boxes.iter().fold(Bounds2::EMPTY, |u, b| u.union(b));
    if b.is_empty() || st.active_viewport().is_some() {
        return Ok(false);
    }
    let v = st.view();
    let aspect = w / h.max(1.0);
    // A box as it sits on the screen, turned by the view's twist.
    let screen = |center: Vec2, width: f64, height: f64| {
        let c = center.rotate(v.twist);
        Bounds2::new(c - Vec2::new(width, height) * 0.5, c + Vec2::new(width, height) * 0.5)
    };
    let shown = screen(v.center, v.height * aspect, v.height);
    // The view as it sits in the world: its corners turned back.
    let world = Bounds2::from_points(shown.corners().map(|p| p.rotate(-v.twist)));
    // Each object on its own: objects on both sides of the view make a box over it, with none of
    // them in it. Two rectangles turned to each other are apart exactly when one's sides or the
    // other's keep them apart (separating axes), so a box is in view when it overlaps the view
    // both along the screen's sides and along the world's. Judged on the screen alone, an object's
    // box, turned and enclosed there, also takes in boxes beside a turned view.
    let in_view = |b: &Bounds2| {
        let (center, bw, bh) = View::twisted_box(*b, v.twist);
        !b.is_empty() && shown.intersects(&screen(center, bw, bh)) && world.intersects(b)
    };
    if boxes.iter().any(in_view) {
        return Ok(false);
    }
    if b.width() > 0.0 || b.height() > 0.0 {
        let padded = b.expand(b.height().max(b.width()) * 0.05);
        // Near the limits of a number the margin or the turn overflows, and the corners lost to it
        // leave a box that is not the objects' (none at all, or part of it): the view stays.
        if !padded.corners().iter().all(|p| p.rotate(v.twist).is_finite()) {
            return Ok(false);
        }
        fit(s, padded)?;
    } else {
        // A lone point has no size to fit: centre it at the current zoom.
        s.state_mut()?.set_zoom_frame(View { center: b.center(), ..v });
    }
    // A view too large to keep (its height overflows, as on a very narrow canvas) is refused,
    // and the view stays where it was.
    Ok(s.state()?.view() != v)
}

/// The least part of a box, along each side of the screen, that counts as seeing it.
const SEEN_PART: f64 = 0.5;
/// The least size on screen, against the view's, at which something can be told from a speck.
const SEEN_SIZE: f64 = 0.02;

impl Session {
    /// Fit `b`, something just added to the drawing, when the view does not show it: it lies
    /// mostly outside the view, or is a speck in it. Says whether the view moved. A layout
    /// viewport's view is part of the drawing and is left alone.
    pub fn bring_box_into_view(&mut self, b: Bounds2) -> Result<bool> {
        let (w, h) = self.viewport_px;
        let st = self.state()?;
        if b.is_empty() || st.active_viewport().is_some() {
            return Ok(false);
        }
        if b.width() <= 0.0 && b.height() <= 0.0 {
            return bring_into_view(self, &[b]);
        }
        let v = st.view();
        let (view_w, view_h) = (v.height * w / h.max(1.0), v.height);
        let (center, bw, bh) = View::twisted_box(b, v.twist);
        // The box's place on screen, from the middle of the view.
        let off = (center - v.center).rotate(v.twist);
        let part = |off: f64, size: f64, view: f64| {
            let shown = (off + size / 2.0).min(view / 2.0) - (off - size / 2.0).max(-view / 2.0);
            if size > 0.0 { shown / size } else { f64::from(u8::from(shown >= 0.0)) }
        };
        let seen = part(off.x, bw, view_w).min(part(off.y, bh, view_h)) >= SEEN_PART;
        if seen && (bw / view_w).max(bh / view_h) >= SEEN_SIZE {
            return Ok(false);
        }
        let padded = b.expand(b.width().max(b.height()) * 0.05);
        if fit(self, padded)?.is_some() {
            return Ok(false);
        }
        Ok(self.state()?.view() != v)
    }
}

pub(crate) fn zoom(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = str_param(p, "mode").unwrap_or("extents").to_ascii_lowercase();
    // The message a refused fit put on the command line, returned too (as `refused`, not
    // `message`, which most callers echo: it would be said twice).
    let mut refused = None;
    match mode.as_str() {
        "extents" | "e" => refused = s.zoom_extents()?,
        "all" | "a" => {
            let b = ext_bounds(s)?.union(&s.zoom_limits()?);
            refused = fit(s, b.expand(b.height().max(b.width()) * 0.02))?;
        }
        "window" | "w" => {
            let a = point_req("zoom", p, "p1")?;
            let b = point_req("zoom", p, "p2")?;
            refused = fit(s, Bounds2::new(a, b))?;
        }
        "previous" | "p" => {
            let st = s.state_mut()?;
            if let Some(v) = st.view_history.pop() {
                st.set_view_quiet(v);
            } else {
                return Ok(json!({"message": "No previous view saved."}));
            }
        }
        "in" | "out" => {
            let f = if mode == "in" { 2.0 } else { 0.5 };
            let st = s.state_mut()?;
            let v = st.zoom_frame();
            st.set_zoom_frame(View { height: v.height / f, ..v });
        }
        "center" | "c" | "dynamic" | "d" => {
            let c = point_req("zoom", p, "center")?;
            let cur = s.state()?.zoom_frame();
            let h = if p.get("factor").is_some() { factor_height(s, p, cur.height)? } else { f64_or(p, "height", cur.height) };
            s.state_mut()?.set_zoom_frame(View { center: c, height: h.max(1e-9), ..cur });
        }
        "scale" | "s" => {
            let v = s.state()?.zoom_frame();
            let height = factor_height(s, p, v.height)?;
            s.state_mut()?.set_zoom_frame(View { height, ..v });
        }
        "realtime" => {
            let v = s.state()?.zoom_frame();
            let f = f64_req("zoom", p, "factor")?;
            if f <= 0.0 {
                return Err(bad("zoom", "factor must be positive"));
            }
            s.state_mut()?.set_zoom_frame(View { height: (v.height / f).clamp(1e-9, 1e12), ..v });
        }
        "object" | "o" => {
            let hs = targets(s, p)?;
            let d = s.doc()?;
            let mut cache = BlockBoundsCache::default();
            let b = hs.iter().filter_map(|h| d.entity(*h)).fold(Bounds2::EMPTY, |a, e| a.union(&entity_bounds_cached(d, e, 0, &mut cache)));
            refused = fit(s, b.expand(b.height().max(b.width()) * 0.05))?;
        }
        _ => return Err(bad("zoom", "unknown mode")),
    }
    // No `touch`: a zoom changes the view, not the drawing. The canvas follows the view by
    // itself and regenerates in the background (AutoCAD redraws instead of regenerating);
    // zooming an unlocked viewport changes the drawing, which shows on its own.
    Ok(refused.map_or(Value::Null, |m| json!({ "refused": m })))
}

/// The view height for a zoom `factor`: relative to the current height `cur` (nX), to paper space
/// with `xp` (nXP; in a viewport `factor` paper units per model unit, elsewhere like nX), or to
/// the limits with `limits` (a plain n: 1 fits the limits).
fn factor_height(s: &Session, p: &Value, cur: f64) -> Result<f64> {
    let f = f64_req("zoom", p, "factor")?;
    if f <= 0.0 {
        return Err(bad("zoom", "factor must be positive"));
    }
    let st = s.state()?;
    if bool_or(p, "xp", false)
        && let Some(vp) = st.zoom_viewport()
    {
        return Ok(vp.height / f);
    }
    if bool_or(p, "limits", false) {
        let lim = s.zoom_limits()?;
        let (w, h) = s.viewport_px;
        let aspect = st.zoom_aspect(w / h.max(1.0)).max(1e-6);
        return Ok(lim.height().max(lim.width() / aspect).max(1e-9) / f);
    }
    Ok(cur / f)
}

/// A typed zoom factor: `n` (relative to the limits), `nX` (to the current view) or `nXP` (to
/// paper space), as `zoom` scale parameters.
fn typed_factor(t: &str) -> Option<Value> {
    let tl = t.trim().to_ascii_lowercase();
    let (num, rel) = if let Some(n) = tl.strip_suffix("xp") {
        (n, "xp")
    } else if let Some(n) = tl.strip_suffix('x') {
        (n, "x")
    } else {
        (tl.as_str(), "limits")
    };
    let f = number(num.trim()).filter(|f| *f > 0.0)?;
    Some(json!({ "factor": f, "xp": rel == "xp", "limits": rel == "limits" }))
}

fn with_mode(mut p: Value, mode: &str, center: Option<Vec2>) -> Value {
    if let Some(o) = p.as_object_mut() {
        o.insert("mode".into(), json!(mode));
        if let Some(c) = center {
            o.insert("center".into(), json!([c.x, c.y]));
        }
    }
    p
}

fn run_zoom(s: &mut Session, p: &Value) -> Result<Value> {
    zoom(s, if p.is_null() { &Value::Null } else { p })
}

fn pan_frac(s: &mut Session, f: Vec2) -> Result<Value> {
    let (w, h) = s.viewport_px;
    let st = s.state_mut()?;
    let v = st.view();
    let ww = v.height * w / h.max(1.0);
    // Screen directions: in a twisted view the drawing is turned by the twist.
    st.set_view(View { center: v.center + Vec2::new(f.x * ww, f.y * v.height).rotate(-v.twist), ..v });
    ok()
}

fn run_pan(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.state_mut()?;
    let v = st.view();
    let c = if let Some(c) = point_param(p, "center") {
        c
    } else if let Some(d) = point_param(p, "delta") {
        v.center - d
    } else {
        let a = point_req("pan", p, "from")?;
        let b = point_req("pan", p, "to")?;
        v.center - (b - a)
    };
    st.set_view(View { center: c, ..v });
    ok()
}

fn run_view_set(s: &mut Session, p: &Value) -> Result<Value> {
    let c = point_req("view.set", p, "center")?;
    let h = f64_req("view.set", p, "height")?;
    if h <= 0.0 {
        return Err(bad("view.set", "height must be positive"));
    }
    let twist = match p.get("twist") {
        Some(t) => t.as_f64().filter(|t| t.is_finite()).ok_or_else(|| bad("view.set", "twist must be a number of degrees"))?.to_radians(),
        None => s.state()?.view().twist,
    };
    // As DVIEW TWist: the Model tab's view or the active layout viewport turns; a layout sheet
    // (paper space) is never twisted.
    let target = match dview::target(s) {
        Ok(t) => Some(t),
        Err(_) if twist == 0.0 => None,
        Err(e) => return Err(e),
    };
    let before = (s.state()?.doc.clone(), s.state()?.selection.clone());
    let twist = match target {
        Some(t @ dview::Target::Viewport(_)) => {
            dview::set_twist(s, t, twist)?;
            s.state()?.view().twist
        }
        Some(dview::Target::Model) => cadcraft_geom::norm_angle(twist),
        None => 0.0,
    };
    if !s.state_mut()?.set_view(View { center: c, height: h, twist }) {
        s.state_mut()?.restore_drawing(before.0);
        return Err(bad("view.set", "the view is too large to show. Nothing was changed"));
    }
    if let Some(dview::Target::Viewport(h)) = target {
        dview::record_viewport_edit(s, before, h)?;
    }
    ok()
}

/// Bounds of the currently visible entities in `space`, excluding entities and block contents
/// on layers that are turned off or frozen.
fn visible_extents(doc: &Drawing, space: &Space) -> Bounds2 {
    let mut b = Bounds2::EMPTY;
    let mut cache = BlockBoundsCache::default();
    if let Some(store) = doc.space(space) {
        for e in store.iter() {
            if doc.is_visible(e) && !Drawing::is_sheet_viewport(space, e) {
                b = b.union(&entity_bounds_cached(doc, e, 0, &mut cache));
            }
        }
    }
    b
}

fn run_layout_set(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").unwrap_or("Model");
    let space = if name.eq_ignore_ascii_case("model") {
        Space::Model
    } else {
        let l = s.doc()?.layout(name).ok_or_else(|| bad("layout.set", format!("no layout `{name}`")))?;
        Space::Paper(l.name.clone())
    };
    s.pending_window = None;
    s.space_switches = s.space_switches.wrapping_add(1);
    let (vw, vh) = s.viewport_px;
    let st = s.state_mut()?;
    st.space = space.clone();
    st.mspace = None;
    st.selection.clear();
    if matches!(space, Space::Paper(_)) && !st.views.iter().any(|(sp, _)| sp == &space) {
        fit_paper_view(st, (vw, vh));
    }
    s.touch();
    ok()
}

/// Set the shown layout's view to its first fit: its visible content, or its sheet when empty.
/// Whether it set one: not for a model space, nor a layout with nothing to fit.
pub(crate) fn fit_paper_view(st: &mut crate::DocState, (vw, vh): (f64, f64)) -> bool {
    let space = st.space.clone();
    let Space::Paper(n) = &space else { return false };
    // Why: fit only visible content on the automatic initial switch so far-away geometry on
    // turned-off layers does not push the visible title block out of sight; explicit
    // ZOOM Extents continues to use `Drawing::extents` (which includes turned-off layers).
    let ext = visible_extents(&st.doc, &space);
    // The canvas's aspect too: a view as tall as the sheet alone is too narrow for a wider sheet.
    let aspect = st.zoom_aspect(vw / vh.max(1.0)).max(1e-6);
    if !ext.is_empty() && ext.width().is_finite() && ext.height().is_finite() {
        let (center, bw, bh) = View::twisted_box(ext, 0.0);
        let height = bh.max(bw / aspect).max(1e-6) * 1.15;
        let v = View { center, height, twist: 0.0 };
        // A fit a number can't hold (its margin overflows) is not stored and not a fit: the caller
        // falls back to ZOOM Extents, which holds it at the limit.
        let stored = usable_view(&v);
        if stored {
            st.set_view_quiet(v);
        }
        return stored;
    }
    if let Some(sh) = cadcraft_render::layout_sheet(&st.doc, n) {
        // Default paper view: the layout's displayed sheet, the canvas's width too.
        let v = View { center: sh.bounds().center(), height: sh.size.y.max(sh.size.x / aspect) * 1.15, twist: 0.0 };
        if usable_view(&v) {
            st.set_view_quiet(v);
            return true;
        }
    }
    false
}

impl Session {
    /// The shown space's fit on the UI's first frame, made once the canvas has its real size. A
    /// layout with no sheet view of its own fits its visible content, as its first switch does;
    /// anything else, or a layout with nothing to fit, fits its extents as ZOOM Extents does.
    pub fn fit_on_first_frame(&mut self) -> Result<Option<&'static str>> {
        // The sheet is fitted, not the viewport MSPACE may have entered before the first paint: a
        // view set there is written to the viewport's own view, which a first fit must not edit.
        // As DocState::set_model_view_quiet does, take MSPACE out for the fit and put it back.
        let st = self.state_mut()?;
        st.first_frame_fits.retain(|space| *space != st.space);
        let mspace = st.mspace.take();
        let px = self.viewport_px;
        let fitted = self.state_mut().map(|st| fit_paper_view(st, px));
        let said = match fitted {
            Ok(true) => Ok(None),
            Ok(false) => self.zoom_extents(),
            Err(e) => Err(e),
        };
        if let Ok(st) = self.state_mut() {
            st.mspace = mspace;
        }
        said
    }
}

#[derive(Default)]
struct ZoomM {
    window: bool,
    first: Option<Vec2>,
    stage: ZoomStage,
    /// Where the command starts (View > Zoom > Realtime / Dynamic skip the first prompt).
    start: ZoomStart,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ZoomStart {
    #[default]
    Prompt,
    Realtime,
    Dynamic,
}

/// The Center, Scale, Realtime and Dynamic options' own prompts.
#[derive(Clone, Copy, Default)]
enum ZoomStage {
    #[default]
    Main,
    Center,
    CenterHeight(Vec2),
    Scale,
    Realtime,
    Dynamic(DynBox),
}

/// The prompt of Zoom Realtime; [`Session::realtime_zoom_active`] recognises the mode by it.
const REALTIME_PROMPT: &str = "Drag up to zoom in or down to zoom out; press Esc or Enter to exit";

/// Zoom Dynamic: the view box shown over the drawing extents. A point places the box, the next
/// one sizes it (its left edge stays), and so on; Enter shows what the box holds.
#[derive(Clone, Copy)]
struct DynBox {
    /// The screen view and the zoom frame before the overview.
    screen: View,
    frame: View,
    /// The drawing extents (the limits when empty).
    extents: Bounds2,
    center: Vec2,
    height: f64,
    /// Width / height of the area being zoomed.
    aspect: f64,
    /// The next point sizes the box (else it places it).
    sizing: bool,
}

impl DynBox {
    fn rect(c: Vec2, h: f64, aspect: f64) -> Bounds2 {
        let half = Vec2::new(h * aspect / 2.0, h / 2.0);
        Bounds2::new(c - half, c + half)
    }
    /// The box a point `p` makes: centred on it, or (sizing) reaching it from the left edge.
    fn moved(&self, p: Vec2) -> (Vec2, f64) {
        if !self.sizing {
            return (p, self.height);
        }
        let left = self.center.x - self.height * self.aspect / 2.0;
        let w = (p.x - left).max(self.height * self.aspect * 1e-3).max(1e-9);
        (Vec2::new(left + w / 2.0, self.center.y), w / self.aspect)
    }
}

impl ZoomM {
    /// Start Realtime: one view history entry for the whole drag session (Zoom Previous).
    fn realtime(&mut self, s: &mut Session) -> Result<Step> {
        let st = s.state_mut()?;
        let v = st.view();
        st.view_history.push(v);
        if st.view_history.len() > 50 {
            st.view_history.remove(0);
        }
        self.stage = ZoomStage::Realtime;
        Ok(Step::Continue)
    }
    /// Start Dynamic: zoom out to show the extents and the current view, and put the view box
    /// where the view was. (Esc leaves the overview; Zoom Previous returns.)
    fn dynamic(&mut self, s: &mut Session) -> Result<Step> {
        let (w, h) = s.viewport_px;
        let st = s.state()?;
        let (screen, frame) = (st.view(), st.zoom_frame());
        let aspect = st.zoom_aspect(w / h.max(1.0)).max(1e-6);
        let ext = ext_bounds(s)?;
        let extents = if ext.is_empty() { s.zoom_limits()? } else { ext };
        let all = extents.union(&DynBox::rect(frame.center, frame.height, aspect));
        fit(s, all.expand(all.height().max(all.width()) * 0.05))?;
        self.stage = ZoomStage::Dynamic(DynBox { screen, frame, extents, center: frame.center, height: frame.height, aspect, sizing: false });
        Ok(Step::Continue)
    }
}

impl Interactive for ZoomM {
    fn name(&self) -> &'static str {
        "ZOOM"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        match self.start {
            ZoomStart::Prompt => Ok(Step::Continue),
            ZoomStart::Realtime => self.realtime(s),
            ZoomStart::Dynamic => self.dynamic(s),
        }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.stage {
            ZoomStage::Main => {}
            ZoomStage::Realtime => return Prompt::new(REALTIME_PROMPT, Accept { enter: true, ..Accept::default() }),
            ZoomStage::Dynamic(b) if b.sizing => {
                let left = Vec2::new(b.center.x - b.height * b.aspect / 2.0, b.center.y);
                return Prompt::new("Specify size of view box", Accept::POINT).default("accept").base(left);
            }
            ZoomStage::Dynamic(_) => return Prompt::new("Specify center of view box", Accept::POINT).default("accept"),
            ZoomStage::Center => return Prompt::new("Specify center point", Accept::POINT),
            ZoomStage::CenterHeight(_) => {
                let h = s.state().map(|st| st.zoom_frame().height).unwrap_or(1.0);
                return Prompt::new("Enter magnification or height", Accept::NUMBER).default(format!("{h:.4}"));
            }
            ZoomStage::Scale => return Prompt::new("Enter a scale factor (nX or nXP)", Accept::NUMBER),
        }
        match (self.window, self.first) {
            (false, None) => Prompt::new("Specify corner of window, enter a scale factor (nX or nXP)", Accept::POINT_OR_NUMBER)
                .kw(&["All", "Center", "Dynamic", "Extents", "Previous", "Scale", "Window", "Object"])
                .default("real time"),
            (true, None) => Prompt::new("Specify first corner", Accept::POINT),
            (_, Some(a)) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let bad_factor = || crate::EngineError::Other("Requires a scale factor (n, nX or nXP).".into());
        match (self.stage, &i) {
            (_, Input::Cancel) | (ZoomStage::Main, _) => {}
            (ZoomStage::Realtime, Input::Enter) => return Ok(Step::Done),
            (ZoomStage::Realtime, _) => return Ok(Step::Continue),
            (ZoomStage::Dynamic(b), Input::Enter) => {
                // Back to the view before the overview without a history entry, then zoom from it.
                let st = s.state_mut()?;
                st.set_view_quiet(b.screen);
                if st.view_history.last() == Some(&b.screen) {
                    st.view_history.pop();
                }
                st.set_zoom_frame(View { center: b.center, height: b.height, twist: b.frame.twist });
                return Ok(Step::Done);
            }
            (ZoomStage::Dynamic(mut b), Input::Point(p)) => {
                (b.center, b.height) = b.moved(*p);
                b.sizing = !b.sizing;
                self.stage = ZoomStage::Dynamic(b);
                return Ok(Step::Continue);
            }
            (ZoomStage::Dynamic(_), _) => return Err(crate::EngineError::Other("Requires a point, or Enter to accept the view.".into())),
            (ZoomStage::Center, Input::Point(c)) => {
                self.stage = ZoomStage::CenterHeight(*c);
                return Ok(Step::Continue);
            }
            (ZoomStage::Center, Input::Enter) => return Ok(Step::Done),
            (ZoomStage::Center, _) => return Err(crate::EngineError::Other("Requires a point.".into())),
            (ZoomStage::CenterHeight(c), Input::Enter) => {
                zoom(s, &json!({ "mode": "center", "center": [c.x, c.y] }))?;
                return Ok(Step::Done);
            }
            (ZoomStage::CenterHeight(c), Input::Text(t)) => {
                let tl = t.trim().to_ascii_lowercase();
                // A plain number is the new view height; nX / nXP a magnification.
                let p = if tl.ends_with('x') || tl.ends_with("xp") {
                    typed_factor(&tl).ok_or_else(bad_factor)?
                } else {
                    json!({ "height": number(&tl).filter(|h| *h > 0.0).ok_or_else(bad_factor)? })
                };
                zoom(s, &with_mode(p, "center", Some(c)))?;
                return Ok(Step::Done);
            }
            (ZoomStage::Scale, Input::Text(t)) => {
                zoom(s, &with_mode(typed_factor(t).ok_or_else(bad_factor)?, "scale", None))?;
                return Ok(Step::Done);
            }
            (ZoomStage::Scale, Input::Enter) => return Ok(Step::Done),
            (_, _) => return Err(bad_factor()),
        }
        match i {
            Input::Keyword(k) => {
                let mode = match k.as_str() {
                    "All" => "all",
                    "Extents" => "extents",
                    "Previous" => "previous",
                    "Dynamic" => return self.dynamic(s),
                    "Window" => {
                        self.window = true;
                        return Ok(Step::Continue);
                    }
                    "Center" => {
                        self.stage = ZoomStage::Center;
                        return Ok(Step::Continue);
                    }
                    "Scale" => {
                        self.stage = ZoomStage::Scale;
                        return Ok(Step::Continue);
                    }
                    "Object" => "object",
                    _ => return Err(crate::EngineError::Other("Invalid option keyword.".into())),
                };
                zoom(s, &json!({ "mode": mode }))?;
                Ok(Step::Done)
            }
            Input::Point(p) => match self.first {
                None => {
                    self.first = Some(p);
                    Ok(Step::Continue)
                }
                Some(a) => {
                    fit(s, Bounds2::new(a, p))?;
                    Ok(Step::Done)
                }
            },
            Input::Text(t) => {
                // nX: relative to the current view; nXP: to paper space; n: to the limits.
                let p = typed_factor(&t).ok_or_else(|| crate::EngineError::Other("Requires a point, scale factor or option keyword.".into()))?;
                zoom(s, &with_mode(p, "scale", None))?;
                Ok(Step::Done)
            }
            // Enter at the first prompt: Realtime (the default), as in AutoCAD.
            Input::Enter if !self.window && self.first.is_none() => self.realtime(s),
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<cadcraft_doc::EntityKind> {
        use super::helpers::{line, lwpoly, rect_vertices};
        let rect = |r: Bounds2| lwpoly(rect_vertices(r.min, r.max), true);
        if let ZoomStage::Dynamic(b) = self.stage {
            // The extents, the view before, and the box: where it is and where the cursor puts it.
            let (center, height) = b.moved(c);
            let next = DynBox::rect(center, height, b.aspect);
            let mut out = vec![
                rect(b.extents),
                rect(DynBox::rect(b.frame.center, b.frame.height, b.aspect)),
                rect(DynBox::rect(b.center, b.height, b.aspect)),
                rect(next),
            ];
            if !b.sizing {
                out.push(line(next.min, next.max));
                out.push(line(Vec2::new(next.min.x, next.max.y), Vec2::new(next.max.x, next.min.y)));
            }
            return out;
        }
        self.first.map(|a| vec![rect(Bounds2::new(a, c))]).unwrap_or_default()
    }
}

impl Session {
    /// ZOOM is in its Realtime mode: the UI turns vertical drags into [`Session::realtime_zoom`].
    pub fn realtime_zoom_active(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.id.starts_with("zoom")) && self.current_prompt().is_some_and(|p| p.message == REALTIME_PROMPT)
    }
    /// One step of a Realtime zoom drag of `dy` pixels (down is positive): dragging up half the
    /// drawing area's height zooms in 2x, down zooms out, about the centre of the view. Does
    /// nothing outside Realtime.
    pub fn realtime_zoom(&mut self, dy: f64) -> Result<()> {
        if !self.realtime_zoom_active() || !dy.is_finite() {
            return Ok(());
        }
        let half = (self.viewport_px.1 / 2.0).max(1.0);
        let f = 2f64.powf((-dy / half).clamp(-16.0, 16.0));
        let st = self.state_mut()?;
        let v = st.view();
        st.set_view_quiet(View { height: (v.height / f).clamp(1e-9, 1e12), ..v });
        self.touch();
        Ok(())
    }
    /// PAN is in its realtime mode: the UI turns left-button drags into [`Session::realtime_pan`].
    pub fn realtime_pan_active(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.id == "pan") && self.current_prompt().is_some_and(|p| p.message == REALTIME_PAN_PROMPT)
    }
    /// One step of a realtime pan drag of `dx`, `dy` screen pixels (y down): the drawing follows
    /// the cursor. Does nothing outside realtime PAN.
    pub fn realtime_pan(&mut self, dx: f64, dy: f64) -> Result<()> {
        if !self.realtime_pan_active() || !dx.is_finite() || !dy.is_finite() {
            return Ok(());
        }
        let px = self.viewport_px.1.max(1.0);
        let st = self.state_mut()?;
        let v = st.view();
        let scale = px / v.height;
        // A twisted view (DVIEW TWist) turns the screen drag into the drawing's axes.
        // Only the view moves, as with a middle-button drag: no new revision, so the canvas keeps
        // its display list and does not rebuild the drawing's geometry on every frame.
        st.set_view_quiet(View { center: v.center - Vec2::new(dx / scale, -dy / scale).rotate(-v.twist), ..v });
        Ok(())
    }
    /// The zoom of a mouse wheel scroll by `delta` points (up zooms in): ZOOMFACTOR is the
    /// percentage one notch ([`WHEEL_NOTCH`]) magnifies by, as in AutoCAD (60, the default, zooms
    /// in 1.6 times), and the same notches back undo it. ZOOMWHEEL 1 reverses the direction.
    /// Only the mouse wheel goes through here; pinch and the 3D mouse zoom by other routes.
    pub fn wheel_zoom_factor(&self, delta: f64) -> f64 {
        if !delta.is_finite() {
            return 1.0;
        }
        let notch = (f64::from(self.settings.zoomfactor.clamp(3, 100)) / 100.0).ln_1p();
        let sign = if self.settings.zoomwheel { -1.0 } else { 1.0 };
        (sign * delta / WHEEL_NOTCH * notch).clamp(-40.0, 40.0).exp()
    }
}

/// How many points one notch of a mouse wheel scrolls: egui's `line_scroll_speed` on the desktop,
/// where a notch is a line, and the 100 pixels most browsers report for one. The canvas converts a
/// notch a browser reports in lines or pages to the same.
pub const WHEEL_NOTCH: f64 = if cfg!(target_arch = "wasm32") { 100.0 } else { 40.0 };

/// The prompt of realtime PAN; [`Session::realtime_pan_active`] recognises the mode by it.
const REALTIME_PAN_PROMPT: &str = "Drag to pan; press Esc or Enter to exit";

/// PAN: realtime. Dragging with the left button moves the drawing with the cursor until Esc or
/// Enter; the whole session is one Zoom Previous entry.
struct PanM;

impl Interactive for PanM {
    fn name(&self) -> &'static str {
        "PAN"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let st = s.state_mut()?;
        let v = st.view();
        st.view_history.push(v);
        if st.view_history.len() > 50 {
            st.view_history.remove(0);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new(REALTIME_PAN_PROMPT, Accept { enter: true, ..Accept::default() })
    }
    fn input(&mut self, _s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

/// -PAN: a base point and a second point, or a displacement (a point, then Enter).
#[derive(Default)]
struct PanPointsM {
    first: Option<Vec2>,
}

impl Interactive for PanPointsM {
    fn name(&self) -> &'static str {
        "-PAN"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.first {
            None => Prompt::new("Specify base point or displacement (drag with the middle mouse button for realtime pan)", Accept::POINT),
            Some(a) => Prompt::new("Specify second point", Accept::POINT).base(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.first, i) {
            (None, Input::Point(p)) => {
                self.first = Some(p);
                Ok(Step::Continue)
            }
            (Some(a), Input::Point(b)) => {
                run_pan(s, &json!({ "from": [a.x, a.y], "to": [b.x, b.y] }))?;
                Ok(Step::Done)
            }
            // Enter at the second point: the first point is the displacement, as typed in the
            // current UCS. The point arrives in world coordinates, so take the UCS origin off
            // (0,0 in a moved UCS does not pan).
            (Some(p), Input::Enter) => {
                let d = p - s.input_ucs().origin.xy();
                run_pan(s, &json!({ "delta": [d.x, d.y] }))?;
                Ok(Step::Done)
            }
            (None, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::Drawing;

    #[test]
    fn layout_set_initial_view_uses_sheet_paper_units_and_orientation() {
        // Imperial MEASUREMENT = 0, but layout explicitly uses mm (paper_mm = Some(true))
        // with width_mm > height_mm already in landscape order.
        let mut d = Drawing::new_imperial();
        let l = d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
        l.page.width_mm = 297.0;
        l.page.height_mm = 210.0;
        l.page.landscape = true;
        l.page.paper_mm = Some(true);

        let mut s = Session::new();
        s.state_mut().unwrap().doc = d.into();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let v = s.state().unwrap().view();
        let sh = cadcraft_render::paper::sheet(s.doc().unwrap(), "Layout1").unwrap();
        assert!(v.center.dist(sh.bounds().center()) < 1e-9, "expected sheet center {:?}, got {:?}", sh.bounds().center(), v.center);
        assert!(v.center.x > v.center.y, "landscape sheet should stay wider than tall: {:?}", v.center);
        assert!((v.height - sh.size.y * 1.15).abs() < 1e-9, "expected sheet height {}, got {}", sh.size.y * 1.15, v.height);
    }

    #[test]
    fn layout_set_initial_view_frames_scaled_and_positioned_sheet() {
        let mut d = Drawing::new_metric();
        let l = d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
        l.page.width_mm = 210.0;
        l.page.height_mm = 297.0;
        l.page.landscape = true;
        l.page.paper_mm = Some(true);
        l.page.scale = 0.5;
        l.limits = Some((Vec2::new(4.0, 2.0), Vec2::new(598.0, 422.0)));

        let mut s = Session::new();
        s.state_mut().unwrap().doc = d.into();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let v = s.state().unwrap().view();
        let sh = cadcraft_render::layout_sheet(s.doc().unwrap(), "Layout1").unwrap();
        assert!(v.center.dist(sh.bounds().center()) < 1e-9, "expected {:?}, got {:?}", sh.bounds().center(), v.center);
        assert!((v.height - sh.size.y * 1.15).abs() < 1e-9, "expected {}, got {}", sh.size.y * 1.15, v.height);
    }
}
