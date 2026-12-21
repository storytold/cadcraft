//! View menu: ZOOM (with Realtime and Dynamic), PAN, REGEN, REDRAW, named views (VIEW), the view
//! twist (DVIEW TWist), layout switching.

use cadcraft_doc::{BlockBoundsCache, Drawing, Space, entity_bounds, entity_bounds_cached};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::machines::{SelectRun, number};
use super::{CommandSpec, bad, bool_or, f64_or, f64_req, ok, point_param, point_req, str_param, targets};

use crate::view::Refused;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step, View};

mod dview;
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
        CommandSpec::new("zoom.window", "Zoom Window", run_zoom)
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
            Ok(json!({"message": "Regenerating model."}))
        })
        .menu(&["View", "Regen"])
        .alias(&["re"])
        .noundo(),
        CommandSpec::new("regenall", "Regen All", |s, _| {
            s.touch();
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
            .params(VIEW_SET_PARAMS)
            .noundo(),
        // Returns center [x,y] and height (drawing units), twist (degrees), viewportPx, viewdir (the
        // view direction [x,y,z], from the centre toward the viewer; [0,0,1] is the plan view),
        // viewName (Top, Front, SW Isometric…, or 3D), and right/up (the screen's right and up
        // directions in the world).
        CommandSpec::new("view.get", "Get View", |s, _| {
            let v = s.state()?.view();
            let cam = v.camera();
            Ok(json!({
                "center": [v.center.x, v.center.y],
                "height": v.height,
                "twist": v.twist.to_degrees(),
                "viewportPx": [s.viewport_px.0, s.viewport_px.1],
                "viewdir": [v.dir.x, v.dir.y, v.dir.z],
                "viewName": cam.view_name(),
                "right": [cam.x.x, cam.x.y, cam.x.z],
                "up": [cam.y.x, cam.y.y, cam.y.z],
            }))
        })
        .noundo(),
        CommandSpec::new("3dorbit", "Orbit", run_3dorbit)
            .alias(&["3do", "orbit"])
            .params("{daz: degrees (about world Z), del: degrees (about the screen's horizontal axis), clamp?: bool (default true: within 2° of a world axis the view snaps onto it)} or {preset: name (as view.set)}; one of the two forms is required (typed, it is realtime: drag to orbit)")
            .noundo()
            .transparent()
            .interactive(|s| {
                orbit_allowed(s)?;
                Ok(Box::new(OrbitM))
            }),
        CommandSpec::new("view.roll", "Roll View", run_view_roll)
            .params("{angle?: degrees (default 90; positive counterclockwise), inPlane?: bool (default false)}: inPlane turns the view about its viewing direction by exactly `angle`; otherwise the view turns about world Z to the next compass direction that is a multiple of max(90°, |angle|)")
            .noundo()
            .transparent(),
        CommandSpec::new("plan", "Plan View", run_plan)
            .params("{}: look straight down onto the XY plane, untwisted, keeping the centre and zoom")
            .noundo()
            .transparent(),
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
    // A view fits the box the bounds make on screen (twisted, or seen in 3D). Near the limits of a
    // number the margin or the turn overflows corners of the box, or its span, or the view holding
    // it would be taller than a number: the view stays, and the command line says so (#3812). A
    // viewport at a large scale can refuse a view as too small instead.
    let frame = st.zoom_frame();
    let refused = match View::framed_box_whole(b, &frame) {
        None => Some(Refused::TooLarge),
        Some((center, bw, bh)) => {
            let height = bh.max(bw / aspect.max(1e-6)).max(1e-9);
            st.try_zoom_frame(View { center, height, ..frame }).err()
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
            let b = hs.iter().filter_map(|h| d.entity(*h)).fold(Bounds2::EMPTY, |a, e| a.union(&entity_bounds(d, e, 0)));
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
    st.set_view(View { center: v.center + v.screen_to_world(Vec2::new(f.x * ww, f.y * v.height)), ..v });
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

const VIEW_SET_PARAMS: &str = "{center?: [x,y] and height?: number > 0 (both or neither), twist?: degrees, and at most one of preset?: name (top, bottom, front, back, left, right, sw_isometric, se_isometric, ne_isometric, nw_isometric, home (the top view), or a navigation cube part such as front_top or top_front_right), viewdir?: [x,y,z] (the view direction, from the centre toward the viewer, not zero; [0,0,1] is the plan view), neighbor?: up|down|left|right (the view a quarter turn that way on screen)}. Unset parts keep the current view; twist defaults to the camera's own (0 for viewdir). In a layout viewport the twist and direction are an undoable edit of the viewport; a layout sheet is always seen from above, untwisted";

/// A view direction parameter: exactly three finite numbers, not all zero.
fn dir_param(cmd: &str, p: &Value, key: &str) -> Result<Option<cadcraft_geom::Vec3>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let nums: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(Value::as_f64).collect());
    match nums.as_deref() {
        Some(&[x, y, z]) if x.is_finite() && y.is_finite() && z.is_finite() && x.abs().max(y.abs()).max(z.abs()) > 0.0 => {
            // Scaled by its largest component first, so a tiny direction keeps its way when it is
            // made unit length (proportional directions are the same view).
            let m = x.abs().max(y.abs()).max(z.abs());
            Ok(Some(cadcraft_geom::Vec3::new(x / m, y / m, z / m).normalized()))
        }
        _ => Err(bad(cmd, format!("`{key}` must be three finite numbers [x,y,z], not all zero"))),
    }
}

/// An optional angle in degrees, as radians: a finite number or an error.
fn degrees_param(cmd: &str, p: &Value, key: &str) -> Result<Option<f64>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => {
            v.as_f64().filter(|t| t.is_finite()).map(|t| Some(t.to_radians())).ok_or_else(|| bad(cmd, format!("`{key}` must be a number of degrees")))
        }
    }
}

/// The camera of a preset name, or an error naming the parameter.
fn preset_camera(cmd: &str, name: &str) -> Result<cadcraft_geom::Camera3D> {
    cadcraft_geom::Camera3D::preset(name).ok_or_else(|| bad(cmd, format!("unknown view \"{name}\" (see view.set for the names)")))
}

/// Show view `v` on the Model tab or in the active layout viewport (where its twist and
/// direction are an undoable edit of the viewport). A layout sheet only takes a plan view
/// without twist. Nothing changes when the view can't be shown.
fn apply_view(s: &mut Session, cmd: &str, v: View) -> Result<()> {
    let turned = v.twist != 0.0 || !v.is_plan();
    let target = match dview::target(s) {
        Ok(t) => Some(t),
        Err(_) if !turned => None,
        // A layout sheet is always seen from above, untwisted.
        Err(e) => return Err(e),
    };
    let v = View { twist: cadcraft_geom::norm_angle(v.twist), ..v };
    // A locked viewport keeps its view direction and twist (zoom and pan included, as the
    // drawing area shows it).
    if let Some(dview::Target::Viewport(h)) = target
        && let Some((_, vp)) = s.state()?.active_viewport().filter(|(vh, vp)| *vh == h && vp.locked)
    {
        let same_dir = (v.dir.normalized() - vp.camera().to_view().0).len() < 1e-9 || (v.is_plan() && vp.is_plan());
        if !same_dir || (v.twist - cadcraft_geom::norm_angle(vp.view_twist())).abs() > 1e-9 {
            return Err(EngineError::Other("The viewport is locked.".into()));
        }
    }
    let before = (s.state()?.doc.clone(), s.state()?.selection.clone());
    if !s.state_mut()?.set_view(v) {
        s.state_mut()?.restore_drawing(before.0);
        return Err(bad(cmd, "the view is too large to show. Nothing was changed"));
    }
    if let Some(dview::Target::Viewport(h)) = target {
        dview::record_viewport_edit(s, before, h)?;
    }
    Ok(())
}

fn run_view_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.set";
    let has = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if has("center") != has("height") {
        return Err(bad(CMD, "`center` and `height` go together"));
    }
    let center_height = if has("center") {
        let c = point_req(CMD, p, "center")?;
        let h = f64_req(CMD, p, "height")?;
        if h <= 0.0 {
            return Err(bad(CMD, "height must be positive"));
        }
        Some((c, h))
    } else {
        None
    };
    let twist = degrees_param(CMD, p, "twist")?;
    let dir = dir_param(CMD, p, "viewdir")?;
    let preset = match p.get("preset").filter(|v| !v.is_null()) {
        Some(v) => Some(preset_camera(CMD, v.as_str().ok_or_else(|| bad(CMD, "`preset` must be a view name"))?)?),
        None => None,
    };
    let neighbor = match p.get("neighbor").filter(|v| !v.is_null()) {
        Some(v) => Some(
            v.as_str().and_then(|n| n.parse::<cadcraft_geom::NavDir>().ok()).ok_or_else(|| bad(CMD, "`neighbor` must be up, down, left or right"))?,
        ),
        None => None,
    };
    if [dir.is_some(), preset.is_some(), neighbor.is_some()].into_iter().filter(|b| *b).count() > 1 {
        return Err(bad(CMD, "give at most one of `preset`, `viewdir` and `neighbor`"));
    }
    if center_height.is_none() && twist.is_none() && dir.is_none() && preset.is_none() && neighbor.is_none() {
        return Err(bad(CMD, "nothing to set: give center and height, twist, preset, viewdir or neighbor"));
    }
    let cur = s.state()?.view();
    let mut v = cur;
    if let Some((c, h)) = center_height {
        (v.center, v.height) = (c, h);
    }
    if let Some(cam) = preset {
        v = v.with_camera(&cam);
    }
    if let Some(n) = neighbor {
        v = v.with_camera(&cur.camera().orthogonal_neighbor(n));
    }
    if let Some(d) = dir {
        (v.dir, v.twist) = (d.normalized(), 0.0);
    }
    if let Some(t) = twist {
        v.twist = t;
    }
    apply_view(s, CMD, v)?;
    ok()
}

/// `3DORBIT`: orbit the view by `daz`/`del` degrees, or turn it to a preset.
fn run_3dorbit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "3dorbit";
    let has = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let v = s.state()?.view();
    let next = if has("preset") {
        if has("daz") || has("del") {
            return Err(bad(CMD, "give either `preset` or `daz`/`del`, not both"));
        }
        let name = str_param(p, "preset").ok_or_else(|| bad(CMD, "`preset` must be a view name"))?;
        v.with_camera(&preset_camera(CMD, name)?)
    } else if has("daz") || has("del") {
        let angle = |k: &str| match p.get(k).filter(|x| !x.is_null()) {
            None => Ok(0.0),
            Some(x) => x.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(CMD, format!("`{k}` must be a number of degrees"))),
        };
        let clamp = bool_or(p, "clamp", true);
        v.with_camera(&v.camera().orbit(angle("daz")?, angle("del")?, clamp))
    } else {
        return Err(bad(
            CMD,
            "orbit needs `daz`/`del` (degrees) or a `preset`; in the drawing area, drag with Shift and the middle button or use the navigation cube",
        ));
    };
    apply_view(s, CMD, next)?;
    ok()
}

/// `view.roll`: turn the view about its viewing direction, or about world Z by compass steps.
fn run_view_roll(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.roll";
    let angle = degrees_param(CMD, p, "angle")?.map_or(90.0, f64::to_degrees);
    let v = s.state()?.view();
    let cam = v.camera();
    let cam = if bool_or(p, "inPlane", false) { cam.roll_in_plane(angle) } else { cam.roll_world_z(angle) };
    apply_view(s, CMD, v.with_camera(&cam))?;
    ok()
}

/// `PLAN`: the plan view, untwisted, about the current centre and zoom.
fn run_plan(s: &mut Session, _: &Value) -> Result<Value> {
    let v = s.state()?.view();
    apply_view(s, "plan", View::plan(v.center, v.height, 0.0))?;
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
    let (vw, vh) = s.viewport_px;
    let st = s.state_mut()?;
    st.space = space.clone();
    st.mspace = None;
    st.selection.clear();
    if let Space::Paper(n) = &space
        && !st.views.iter().any(|(sp, _)| sp == &space)
    {
        // Why: fit only visible content on the automatic initial switch so far-away geometry on
        // turned-off layers does not push the visible title block out of sight; explicit
        // ZOOM Extents continues to use `Drawing::extents` (which includes turned-off layers).
        let ext = visible_extents(&st.doc, &space);
        if !ext.is_empty() && ext.width().is_finite() && ext.height().is_finite() {
            let aspect = st.zoom_aspect(vw / vh.max(1.0));
            let (center, bw, bh) = View::twisted_box(ext, 0.0);
            let height = bh.max(bw / aspect.max(1e-6)).max(1e-6) * 1.15;
            st.set_view_quiet(View::plan(center, height, 0.0));
        } else if let Some(sh) = cadcraft_render::paper::sheet(&st.doc, n) {
            // Default paper view: the layout's sheet in its own paper units.
            st.set_view_quiet(View::plan(sh.bounds().center(), sh.size.y * 1.15, 0.0));
        }
    }
    s.touch();
    ok()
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
                st.set_zoom_frame(View { center: b.center, height: b.height, ..b.frame });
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
    /// 3DORBIT is in its realtime mode: the UI turns left-button drags into orbits of the view.
    pub fn realtime_orbit_active(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.id == "3dorbit") && self.current_prompt().is_some_and(|p| p.message == REALTIME_ORBIT_PROMPT)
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
        st.set_view_quiet(View { center: v.center - v.screen_to_world(Vec2::new(dx / scale, -dy / scale)), ..v });
        Ok(())
    }
    /// The zoom of a mouse wheel scroll by `delta` points (up zooms in): ZOOMFACTOR scales it
    /// (60, the default, zooms about 18% per wheel step), and ZOOMWHEEL 1 reverses the direction.
    /// Only the mouse wheel goes through here; pinch and the 3D mouse zoom by other routes.
    pub fn wheel_zoom_factor(&self, delta: f64) -> f64 {
        if !delta.is_finite() {
            return 1.0;
        }
        let k = f64::from(self.settings.zoomfactor.clamp(3, 100)) / 60.0;
        let sign = if self.settings.zoomwheel { -1.0 } else { 1.0 };
        (sign * delta / 300.0 * k).clamp(-40.0, 40.0).exp()
    }
}

/// The prompt of realtime 3DORBIT; [`Session::realtime_orbit_active`] recognises the mode by it.
const REALTIME_ORBIT_PROMPT: &str = "Drag to orbit; press Esc or Enter to exit";

/// Whether the view can orbit: not a layout sheet (always seen from above) nor a locked viewport.
fn orbit_allowed(s: &Session) -> Result<()> {
    if let dview::Target::Viewport(h) = dview::target(s)?
        && s.state()?.active_viewport().is_some_and(|(vh, vp)| vh == h && vp.locked)
    {
        return Err(EngineError::Other("The viewport is locked.".into()));
    }
    Ok(())
}

/// 3DORBIT typed: realtime. Dragging with the left button turns the view until Esc or Enter; the
/// whole session is one Zoom Previous entry. A layout sheet (always seen from above) and a locked
/// viewport refuse it as it starts.
struct OrbitM;

impl Interactive for OrbitM {
    fn name(&self) -> &'static str {
        "3DORBIT"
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
        Prompt::new(REALTIME_ORBIT_PROMPT, Accept { enter: true, ..Accept::default() })
    }
    fn input(&mut self, _s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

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
}
