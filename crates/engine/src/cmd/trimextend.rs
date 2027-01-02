//! TRIM and EXTEND: the prompt sequence and the JSON forms. Quick and Standard modes
//! (TRIMEXTENDMODE), cutting/boundary edges, Fence, Crossing, Project (PROJMODE), Edge (EDGEMODE),
//! eRase and Undo. The geometry of one trim or extend is in modify.rs.

use crate::cmd::own_undo::OwnUndo;
use std::cell::RefCell;
use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};
use cadcraft_geom::{Bounds2, Line, Segment, Vec2, line_line};
use serde_json::{Value, json};

use super::curves::KW;
use super::helpers::{line, lwpoly, rect_vertices};
use super::modify::{
    EdgeSet, Edges, NO_CUT, edge_segments, extend_against, extend_kind, extended, json_pick_error, trim_against, trim_kind, trimmed,
};
use super::{bad, point_param, points_param};
use crate::select::PickCoverage;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Most fence points the JSON form takes.
const MAX_FENCE: usize = 10_000;
/// Most picks a Fence or Crossing preview works out ([`TrimM`]'s `highlight_all`). It works them
/// all out again on every cursor move, so a fence across a crowded drawing shows no part highlight
/// at all rather than slow the drawing area down; the fence itself still trims everything it
/// crosses.
pub const PREVIEW_MAX_PICKS: usize = 64;

/// TRIMEXTENDMODE: 1 (default) Quick, 0 Standard.
fn quick_mode(s: &Session) -> bool {
    s.doc().map(|d| d.header.i64("TRIMEXTENDMODE", 1) != 0).unwrap_or(true)
}
/// EDGEMODE: 1 extends cutting and boundary edges virtually (Standard mode).
fn edge_mode(s: &Session) -> bool {
    s.doc().map(|d| d.header.i64("EDGEMODE", 0) != 0).unwrap_or(false)
}
/// PROJMODE: 0 None, 1 UCS (default), 2 View. Drawings are 2D (every object lies in the XY
/// plane), so the three give the same result; the setting is kept for scripts and the DWG.
fn proj_mode(s: &Session) -> i64 {
    s.doc().map(|d| d.header.i64("PROJMODE", 1)).unwrap_or(1)
}

/// Whether a trim error says the object meets no cutting edge (a Quick-mode trim then erases it).
/// A closed curve cut at one point meets one, and is left as it is.
fn misses_edges(e: &EngineError) -> bool {
    matches!(e, EngineError::Other(m) if m == NO_CUT)
}

/// Trim or extend `h` at `at`. A Quick-mode (`quick`) trim of an object no cutting edge crosses
/// erases it. Returns what `h` became: its pieces, `h` itself first (none when it was erased).
fn apply(s: &mut Session, h: Handle, at: Vec2, extending: bool, edges: Edges, quick: bool) -> Result<Vec<Handle>> {
    let cut = edge_segments(s, edges, h)?;
    apply_against(s, h, at, extending, edges, &cut, quick)
}

/// [`apply`] with `cut` the edges `h` can meet.
fn apply_against(s: &mut Session, h: Handle, at: Vec2, extending: bool, edges: Edges, cut: &[Segment], quick: bool) -> Result<Vec<Handle>> {
    if extending {
        extend_against(s, h, at, cut)?;
        return Ok(vec![h]);
    }
    match trim_against(s, h, at, edges, cut) {
        Err(e) if quick && misses_edges(&e) => {
            s.doc_mut()?.remove_entity(h);
            Ok(Vec::new())
        }
        r => r,
    }
}

/// Trim (or extend) every object the fence `pts` crosses, at each crossing (extend: at the first).
/// Returns how many trims or extends were made. `screen`: the points came from screen clicks, so
/// hit testing follows the installed viewport annotation context.
fn fence(s: &mut Session, pts: &[Vec2], extending: bool, edges: Edges, quick: bool, screen: bool) -> Result<usize> {
    let (work, tol) = fence_work(s, pts, screen)?;
    run_picks(s, work, extending, edges, quick, tol)
}

/// What a fence through `pts` trims or extends: each object it crosses with its crossings, in
/// fence order, and the tolerance they were found to.
fn fence_work(s: &Session, pts: &[Vec2], screen: bool) -> Result<(Vec<(Handle, Vec<Vec2>)>, f64)> {
    let space = s.space();
    let d = &*s.pick_doc_for_screen(screen)?;
    let fb = Bounds2::from_points(pts.iter().copied());
    let tol = crate::select::window_tol(&fb);
    let filter = s.screen_pick_filter(screen);
    let coverage = filter.and_then(|f| f.coverage).map(PickCoverage::new);
    let visible = |p| coverage.is_none_or(|quad| quad.is_some_and(|q| q.contains(p)));
    let mut work: Vec<(Handle, Vec<Vec2>)> = Vec::new();
    for h in crate::select::select_fence_crossings_in(d, &space, s.viewport_frozen(), pts) {
        if filter.is_some_and(|f| !f.handles.contains(&h)) {
            continue;
        }
        let Some(e) = d.entity(h) else { continue };
        let polys = crate::select::hit_polylines(d, e, tol);
        let mut xs: Vec<Vec2> = Vec::new();
        for f in pts.windows(2) {
            let (Some(a), Some(b)) = (f.first(), f.get(1)) else { continue };
            let fl = Line::new(*a, *b);
            // Crossings along this fence segment, in fence order.
            let mut here: Vec<Vec2> = polys
                .iter()
                .flat_map(|pl| pl.windows(2).filter_map(|w| line_line(&fl, &Line::new(*w.first()?, *w.get(1)?))))
                .filter(|x| visible(*x))
                .filter(|x| !xs.iter().any(|y| y.near(*x, tol)))
                .collect();
            here.sort_by(|x, y| x.dist(*a).total_cmp(&y.dist(*a)));
            here.dedup_by(|x, y| x.near(*y, tol));
            xs.extend(here);
        }
        // Nothing cuts a block reference: one pick says so. A fence can cross the boundary of a
        // very large fill in one thousands of times, and each pick measures the distance to it.
        if matches!(e.kind, EntityKind::Insert(_)) {
            xs.truncate(1);
        }
        work.push((h, xs));
    }
    Ok((work, tol))
}

/// How far along a segment from its end a crossing window's pick is kept: past the 5e-7 within
/// which a pick is on a polyline's own cut at that vertex. A cut this near the end is taken as at
/// the end, the pick landing just past it.
const OFF_VERTEX: f64 = 1e-6;

/// Trim (or extend) every object a crossing window from `a` to `b` touches, picked at its point
/// in the window nearest the first corner `a`. `screen`: the corners came from screen clicks.
fn crossing(s: &mut Session, a: Vec2, b: Vec2, extending: bool, edges: Edges, quick: bool, screen: bool) -> Result<usize> {
    let (work, tol) = crossing_work(s, a, b, screen)?;
    run_picks(s, work, extending, edges, quick, tol)
}

/// What a crossing window from `a` to `b` trims or extends: each object it touches with its pick
/// point, and the tolerance they were found to.
fn crossing_work(s: &Session, a: Vec2, b: Vec2, screen: bool) -> Result<(Vec<(Handle, Vec<Vec2>)>, f64)> {
    let space = s.space();
    let d = &*s.pick_doc_for_screen(screen)?;
    let bx = Bounds2::new(a, b);
    let tol = crate::select::window_tol(&bx);
    let filter = s.screen_pick_filter(screen);
    let coverage = filter.and_then(|f| f.coverage).map(PickCoverage::new);
    let sides = [
        Line::new(bx.min, Vec2::new(bx.max.x, bx.min.y)),
        Line::new(Vec2::new(bx.max.x, bx.min.y), bx.max),
        Line::new(bx.max, Vec2::new(bx.min.x, bx.max.y)),
        Line::new(Vec2::new(bx.min.x, bx.max.y), bx.min),
    ];
    let inside = |p: Vec2| bx.expand(tol).contains(p) && coverage.is_none_or(|quad| quad.is_some_and(|q| q.contains(p)));
    let mut work: Vec<(Handle, Vec<Vec2>)> = Vec::new();
    for h in crate::select::select_window_in(d, &space, s.viewport_frozen(), bx, true) {
        if filter.is_some_and(|f| !f.handles.contains(&h)) {
            continue;
        }
        let Some(e) = d.entity(h) else { continue };
        let mut best: Option<Vec2> = None;
        for pl in crate::select::hit_polylines(d, e, tol) {
            for w in pl.windows(2) {
                let (Some(p), Some(q)) = (w.first(), w.get(1)) else { continue };
                let seg = Line::new(*p, *q);
                // Kept off the segment's ends: a vertex, where two segments meet, is a cut of a
                // polyline that is one of its own edges, and a pick on a cut trims nothing. No
                // further than [`OFF_VERTEX`] (or `tol`, in a smaller window), so the pick stays
                // before a cut near the end, whatever the window's size.
                let e = (tol.min(OFF_VERTEX) / seg.len()).min(0.5);
                let visible_ends = coverage.flatten().and_then(|quad| quad.clip_segment(*p, *q)).into_iter().flat_map(|(u, v)| [u, v]);
                let cands = [seg.at(e), seg.at(1.0 - e), seg.at(seg.param_of(a).clamp(e, 1.0 - e))]
                    .into_iter()
                    .chain(sides.iter().filter_map(|sd| line_line(sd, &seg)))
                    .chain(visible_ends.filter(|r| r != p && r != q));
                for c in cands.filter(|c| inside(*c)) {
                    if best.is_none_or(|b| c.dist(a) < b.dist(a)) {
                        best = Some(c);
                    }
                }
            }
        }
        if let Some(p) = best {
            work.push((h, vec![p]));
        }
    }
    Ok((work, tol))
}

/// What [`run_picks`] would change, worked out without changing the drawing: for each trim, the
/// piece it removes (a whole object Quick mode erases), and for each extend the stretch it adds,
/// with the handle of the object it belongs to. Each object is trimmed at its picks in turn, as
/// `run_picks` does, against edges that include what the run has already made of other objects
/// ([`EdgeSet`]), so the preview of a fence or a crossing window is what it will do. `px`: the
/// tolerance the changes are drawn to.
fn picks_preview(
    s: &Session,
    work: &[(Handle, Vec<Vec2>)],
    extending: bool,
    edges: Edges,
    quick: bool,
    tol: f64,
    px: f64,
) -> Vec<(Handle, EntityKind)> {
    let Ok(d) = s.doc() else { return Vec::new() };
    // Gathered at the first pick that needs them: a window that crosses nothing asks on every move.
    let mut edge_set: Option<EdgeSet> = None;
    let mut out = Vec::new();
    // Handles for the pieces a trim makes, apart from any in the drawing.
    let mut next = u64::MAX;
    let mut fresh = || {
        next -= 1;
        Handle(next)
    };
    for (h, picks) in work {
        let Some(orig) = d.entity(*h) else { continue };
        if crate::cmd::curves::is_locked(s, *h) || matches!(orig.kind, EntityKind::Insert(_)) {
            continue;
        }
        let entity = |handle: Handle, kind: &EntityKind| Entity { handle, common: orig.common.clone(), kind: kind.clone() };
        let mut live: Vec<(Handle, EntityKind)> = vec![(*h, orig.kind.clone())];
        for x in picks {
            let target = live
                .iter()
                .enumerate()
                .map(|(i, (ph, k))| (i, crate::select::entity_distance_within(d, &entity(*ph, k), *x, tol, 3.0 * tol)))
                .filter(|(_, dist)| *dist <= 3.0 * tol)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            let Some(i) = target else { continue };
            let Some((ph, piece)) = live.get(i).cloned() else { continue };
            let set = match &mut edge_set {
                Some(set) => set,
                none => match EdgeSet::gather(s, edges, None) {
                    Ok(set) => none.insert(set),
                    Err(e) => {
                        log::trace!("trim/extend: no edges: {e}");
                        return Vec::new();
                    }
                },
            };
            if extending {
                match extend_kind(&piece, *x, &set.bounding(ph)) {
                    Ok(grown) => {
                        out.extend(uncovered(d, &entity(ph, &grown), std::slice::from_ref(&piece), px).into_iter().map(|k| (*h, k)));
                        set.replace(d, ph, [(ph, &grown)]);
                    }
                    Err(e) => log::trace!("trim/extend: cannot extend {ph:?}: {e}"),
                }
                break;
            }
            let itself = edges.only.is_none_or(|o| o.contains(&ph));
            match trim_kind(&piece, *x, itself, &set.cutting(ph, &piece)) {
                Ok(Some(kept)) => {
                    out.extend(uncovered(d, &entity(ph, &piece), &kept, px).into_iter().map(|k| (*h, k)));
                    live.remove(i);
                    let kept: Vec<_> = kept.into_iter().enumerate().map(|(n, k)| (if n == 0 { ph } else { fresh() }, k)).collect();
                    set.replace(d, ph, kept.iter().map(|(h, k)| (*h, k)));
                    live.extend(kept);
                }
                Err(err) if quick && misses_edges(&err) => {
                    out.push((*h, piece));
                    live.remove(i);
                    set.replace(d, ph, []);
                }
                Ok(None) => {}
                Err(e) => log::trace!("trim/extend: cannot trim {ph:?}: {e}"),
            }
        }
    }
    out
}

/// Trim (or extend) each object at its pick points. A trim leaves the object in pieces, so later
/// picks go to the piece within `tol` of the point (none: that part is already gone).
fn run_picks(s: &mut Session, work: Vec<(Handle, Vec<Vec2>)>, extending: bool, edges: Edges, quick: bool, tol: f64) -> Result<usize> {
    let mut n = 0;
    let mut last_err = None;
    // Gathered at the first pick that needs them, before anything has changed.
    let mut edge_set: Option<EdgeSet> = None;
    for (h, picks) in work {
        // A block reference is refused without looking whether each pick is on it: that draws
        // everything in the block, at every place the fence crosses it.
        if s.doc()?.entity(h).is_some_and(|e| matches!(e.kind, EntityKind::Insert(_))) {
            if let Some(x) = picks.first() {
                last_err = apply_against(s, h, *x, extending, edges, &[], quick).err().or(last_err);
            }
            continue;
        }
        let mut live = vec![h];
        for x in picks {
            let target = {
                let d = s.doc()?;
                live.iter()
                    .filter_map(|l| d.entity(*l).map(|e| (*l, crate::select::entity_distance_within(d, e, x, tol, 3.0 * tol))))
                    .filter(|(_, dist)| *dist <= 3.0 * tol)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(l, _)| l)
            };
            let Some(t) = target else { continue };
            // Refused whatever the edges are, so without looking for them.
            if crate::cmd::curves::is_locked(s, t) {
                last_err = apply_against(s, t, x, extending, edges, &[], quick).err().or(last_err);
                continue;
            }
            let set = match &mut edge_set {
                Some(set) => set,
                none => none.insert(EdgeSet::gather(s, edges, None)?),
            };
            let cut = match s.doc()?.entity(t) {
                Some(e) if !extending => set.cutting(t, &e.kind),
                _ => set.bounding(t),
            };
            match apply_against(s, t, x, extending, edges, &cut, quick) {
                Ok(new) => {
                    let d = s.doc()?;
                    set.replace(d, t, new.iter().filter_map(|h| Some((*h, &d.entity(*h)?.kind))));
                    live.retain(|l| *l != t);
                    live.extend(new);
                    n += 1;
                }
                Err(e) => last_err = Some(e),
            }
            if extending {
                break;
            }
        }
    }
    match (n, last_err) {
        (0, Some(e)) => Err(e),
        (0, None) => Err(EngineError::Other("No objects found.".into())),
        _ => Ok(n),
    }
}

/// The JSON forms' `edgeMode`: "extend" / "none" (or true / false).
fn edge_mode_param(cmd: &str, p: &Value) -> Result<bool> {
    match p.get("edgeMode") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(t)) => match t.trim().to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "extend" => Ok(true),
            "none" | "noextend" => Ok(false),
            _ => Err(bad(cmd, "`edgeMode` must be \"extend\" or \"none\"")),
        },
        Some(_) => Err(bad(cmd, "`edgeMode` must be \"extend\" or \"none\"")),
    }
}

fn run(s: &mut Session, p: &Value, extending: bool) -> Result<Value> {
    let cmd = if extending { "extend" } else { "trim" };
    let only: Option<Vec<Handle>> =
        p.get("edges").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().and_then(Handle::parse_hex)).collect());
    let quick = match p.get("mode") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str().map(|m| m.trim().to_ascii_lowercase()).as_deref() {
            Some("quick") => true,
            Some("standard") => false,
            _ => return Err(bad(cmd, "`mode` must be \"quick\" or \"standard\"")),
        },
    };
    let edges = Edges { only: only.as_deref(), implied: edge_mode_param(cmd, p)? };
    let key = if extending { "extended" } else { "trimmed" };
    if p.get("fence").is_some_and(|v| !v.is_null()) {
        let pts = points_param(p, "fence")
            .filter(|v| (2..=MAX_FENCE).contains(&v.len()))
            .ok_or_else(|| bad(cmd, "`fence` needs two or more points [[x,y], ...]"))?;
        let n = fence(s, &pts, extending, edges, quick, false)?;
        return Ok(json!({ key: n }));
    }
    if p.get("crossing").is_some_and(|v| !v.is_null()) {
        let c = points_param(p, "crossing").filter(|v| v.len() == 2).ok_or_else(|| bad(cmd, "`crossing` needs two corners [[x,y], [x,y]]"))?;
        let (Some(a), Some(b)) = (c.first(), c.get(1)) else { return Err(bad(cmd, "`crossing` needs two corners")) };
        let n = crossing(s, *a, *b, extending, edges, quick, false)?;
        return Ok(json!({ key: n }));
    }
    let h = super::targets(s, p)?.first().copied().ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let pick = point_param(p, "pick").ok_or_else(|| {
        bad(
            cmd,
            if extending {
                "`pick` ([x, y]) is required: point toward the boundary to extend to, selecting the nearer end"
            } else {
                "`pick` ([x, y]) is required: select the portion of the object to trim away"
            },
        )
    })?;
    // Diagnose only an existing single-pick JSON failure. Successful calls, Quick-mode
    // erasure, fence/crossing and the interactive command keep their existing behavior.
    let r = apply(s, h, pick, extending, edges, quick).map_err(|e| json_pick_error(s, h, pick, edges, extending, e))?;
    if extending { Ok(Value::Null) } else { Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>() })) }
}

pub(crate) fn run_trim(s: &mut Session, p: &Value) -> Result<Value> {
    run(s, p, false)
}

pub(crate) fn run_extend(s: &mut Session, p: &Value) -> Result<Value> {
    run(s, p, true)
}

// ---------------- the prompt sequence ----------------

#[derive(Clone, PartialEq)]
enum Stage {
    /// "Select object to trim or shift-select to extend".
    Pick,
    /// "Select objects or <select all>": the cutting/boundary edges picked so far.
    Edges(Vec<Handle>),
    /// Fence points so far.
    Fence(Vec<Vec2>),
    /// Quick mode's two-point fence, started by a pick in empty space: its first point.
    QuickFence(Vec2),
    /// A crossing window: its first corner once picked.
    Crossing(Option<Vec2>),
    Mode,
    Project,
    Edge,
    /// "Select objects to erase or <exit>": the objects picked so far.
    Erase(Vec<Handle>),
}

pub(crate) struct TrimM {
    extend: bool,
    /// Cutting/boundary edges; `None`: all objects.
    edges: Option<Vec<Handle>>,
    stage: Stage,
    /// Whether the current fence or crossing has a screen-clicked point (use the installed
    /// viewport annotation context when it completes).
    fence_screen: bool,
    /// The drawing before each trim, extend or erase, for Undo.
    undo: OwnUndo<()>,
    /// The edges of the object under the cursor, for the rollover highlight ([`CutCache`]).
    cut: RefCell<Option<CutCache>>,
}

/// The cutting or boundary edges of the object under the cursor, kept while the drawing, the
/// object and the modes stay the same. The rollover highlight works a trim out at every cursor
/// move, and in Quick mode the edges are every object in the drawing: gathering them once keeps
/// moving the cursor along one object cheap.
struct CutCache {
    doc: usize,
    h: Handle,
    quick: bool,
    implied: bool,
    cut: Vec<Segment>,
}

impl TrimM {
    pub(crate) fn new(extend: bool) -> Self {
        TrimM { extend, edges: None, stage: Stage::Pick, fence_screen: false, undo: OwnUndo::default(), cut: RefCell::new(None) }
    }
    /// What a click on `h` at `cursor` changes: the piece a trim removes (the whole object when a
    /// Quick-mode trim erases it), or the stretch an extend adds. `None` when the click would
    /// change nothing or can't be worked out; the rollover highlight then shows the whole object.
    fn change(&self, s: &Session, h: Handle, cursor: Vec2) -> Option<Vec<EntityKind>> {
        let (quick, implied) = (quick_mode(s), edge_mode(s));
        let doc = Arc::as_ptr(&s.state().ok()?.doc) as usize;
        let mut cache = self.cut.borrow_mut();
        if !cache.as_ref().is_some_and(|c| c.doc == doc && c.h == h && c.quick == quick && c.implied == implied) {
            let cut = match edge_segments(s, self.edges(quick, implied), h) {
                Ok(cut) => cut,
                Err(err) => {
                    log::trace!("trim/extend: no edge segments for {h:?}: {err}");
                    return None;
                }
            };
            *cache = Some(CutCache { doc, h, quick, implied, cut });
        }
        let cut = &cache.as_ref()?.cut;
        let d = s.doc().ok()?;
        let e = d.entity(h)?;
        // Half a pixel: finer than the eye can tell apart, coarse enough to stay quick.
        let tol = (s.pixel_size() / 2.0).max(1e-9);
        let extending = self.extend ^ (s.shift_down && s.person_input());
        let part = if extending {
            let kind = match extended(s, h, cursor, cut) {
                Ok(kind) => kind,
                Err(err) => {
                    log::trace!("trim/extend: cannot extend {h:?}: {err}");
                    return None;
                }
            };
            let grown = Entity { kind, ..(**e).clone() };
            uncovered(d, &grown, std::slice::from_ref(&e.kind), tol)
        } else {
            match trimmed(s, h, cursor, self.edges(quick, implied), cut) {
                Ok(Some(kept)) => uncovered(d, e, &kept, tol),
                Ok(None) => return None,
                Err(err) if quick && misses_edges(&err) => vec![e.kind.clone()],
                Err(err) => {
                    log::trace!("trim/extend: cannot trim {h:?}: {err}");
                    return None;
                }
            }
        };
        (!part.is_empty()).then_some(part)
    }
    fn edges(&self, quick: bool, implied: bool) -> Edges<'_> {
        Edges { only: self.edges.as_deref(), implied: !quick && implied }
    }
    fn select_edges(&mut self, s: &mut Session) {
        let extending = self.extend ^ (s.shift_down && s.person_input());
        s.echo(if extending { "Select boundary edges ..." } else { "Select cutting edges ..." });
        s.set_selection(Vec::new());
        self.stage = Stage::Edges(Vec::new());
    }
    /// Run `f` as one undoable step of the command; a step that changed nothing records none.
    fn step(&mut self, s: &mut Session, f: impl FnOnce(&mut Self, &mut Session) -> Result<()>) -> Result<()> {
        let before = s.state()?.doc.clone();
        let r = f(self, s);
        if !Arc::ptr_eq(&before, &s.state()?.doc) {
            self.undo.push(before, ());
        }
        r
    }
    fn option(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let word = match &i {
            Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
            Input::Enter => String::new(),
            _ => return Ok(Step::Continue),
        };
        let stage = self.stage.clone();
        let invalid = || EngineError::Other("Invalid option keyword.".into());
        match stage {
            Stage::Mode => {
                let quick = match word.as_str() {
                    "" => quick_mode(s),
                    w if w.starts_with('q') => true,
                    w if w.starts_with('s') => false,
                    _ => return Err(invalid()),
                };
                s.doc_mut()?.header.set_i64("TRIMEXTENDMODE", i64::from(quick));
                if quick {
                    self.edges = None;
                    self.stage = Stage::Pick;
                } else {
                    self.select_edges(s);
                }
            }
            Stage::Project => {
                let v = match word.as_str() {
                    "" => proj_mode(s),
                    w if w.starts_with('n') => 0,
                    w if w.starts_with('u') => 1,
                    w if w.starts_with('v') => 2,
                    _ => return Err(invalid()),
                };
                s.doc_mut()?.header.set_i64("PROJMODE", v);
                self.stage = Stage::Pick;
            }
            Stage::Edge => {
                let v = match word.as_str() {
                    "" => edge_mode(s),
                    w if w.starts_with('e') => true,
                    w if w.starts_with('n') => false,
                    _ => return Err(invalid()),
                };
                s.doc_mut()?.header.set_i64("EDGEMODE", i64::from(v));
                self.stage = Stage::Pick;
            }
            _ => {}
        }
        Ok(Step::Continue)
    }
}

impl Interactive for TrimM {
    fn holds_point(&self) -> bool {
        match &self.stage {
            Stage::Fence(pts) => !pts.is_empty(),
            Stage::QuickFence(_) | Stage::Crossing(Some(_)) => true,
            _ => false,
        }
    }
    fn name(&self) -> &'static str {
        if self.extend { "EXTEND" } else { "TRIM" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let preselected = if s.settings.pickfirst { s.selection() } else { Vec::new() };
        s.set_selection(Vec::new());
        let quick = quick_mode(s);
        let proj = match proj_mode(s) {
            0 => "None",
            2 => "View",
            _ => "UCS",
        };
        s.echo(format!(
            "Current settings: Projection={proj}, Edge={}, Mode={}",
            if edge_mode(s) { "Extend" } else { "None" },
            if quick { "Quick" } else { "Standard" }
        ));
        if !preselected.is_empty() {
            self.edges = Some(preselected);
        } else if !quick {
            self.select_edges(s);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match &self.stage {
            Stage::Pick => {
                let shift = s.shift_down && s.person_input();
                let extending = self.extend ^ shift;
                let (msg, first) = if extending {
                    let msg =
                        if shift { "Select object to extend or release Shift to trim" } else { "Select object to extend or shift-select to trim" };
                    (msg, "Boundary edges")
                } else {
                    let msg =
                        if shift { "Select object to trim or release Shift to extend" } else { "Select object to trim or shift-select to extend" };
                    (msg, "cuTting edges")
                };
                let mut kw = vec![first, "Fence", "Crossing", "mOde", "Project"];
                if !quick_mode(s) {
                    kw.push("Edge");
                }
                if !extending {
                    kw.push("eRase");
                }
                kw.push("Undo");
                Prompt::new(msg, Accept::POINT).kw(&kw)
            }
            Stage::Edges(_) => Prompt::new("Select objects or", Accept::SELECT).default("select all"),
            Stage::Erase(_) => Prompt::new("Select objects to erase or", Accept::SELECT).default("exit"),
            Stage::Fence(pts) => match pts.last() {
                None => Prompt::new("Specify first fence point", Accept::POINT),
                Some(l) => Prompt::new("Specify next fence point", Accept::POINT).kw(&["Undo"]).base(*l),
            },
            Stage::QuickFence(a) => Prompt::new("Specify next fence point", Accept::POINT).base(*a),
            Stage::Crossing(None) => Prompt::new("Specify first corner", Accept::POINT),
            Stage::Crossing(Some(_)) => Prompt::new("Specify opposite corner", Accept::POINT),
            Stage::Mode => {
                let extending = self.extend ^ (s.shift_down && s.person_input());
                let msg = if extending { "Enter an extend mode option" } else { "Enter a trim mode option" };
                Prompt::new(msg, KW).kw(&["Quick", "Standard"]).default(if quick_mode(s) { "Quick" } else { "Standard" })
            }
            Stage::Project => {
                let cur = match proj_mode(s) {
                    0 => "None",
                    2 => "View",
                    _ => "Ucs",
                };
                Prompt::new("Enter a projection option", KW).kw(&["None", "Ucs", "View"]).default(cur)
            }
            Stage::Edge => Prompt::new("Enter an implied edge extension mode", KW).kw(&["Extend", "No extend"]).default(if edge_mode(s) {
                "Extend"
            } else {
                "No extend"
            }),
        }
    }
    fn before_input(&mut self, s: &Session) {
        self.undo.enter(s);
    }
    fn after_input(&mut self, s: &Session) {
        self.undo.leave(s);
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // A click in a blank part of the installed viewport starts no implied fence or
        // crossing, and cannot add to or complete a selection already waiting for a point.
        if s.click_is_empty() && matches!(i, Input::Point(_)) {
            return Ok(Step::Continue);
        }
        // The edges may change (picked again, Undo): gather them afresh for the highlight.
        self.cut.take();
        let quick = quick_mode(s);
        let implied = edge_mode(s);
        let extending = self.extend ^ (s.shift_down && s.person_input());
        match self.stage.clone() {
            Stage::Mode | Stage::Project | Stage::Edge => self.option(s, i),
            Stage::Edges(mut picked) => {
                match i {
                    Input::Pick(hs) => {
                        for h in hs {
                            if !picked.contains(&h) {
                                picked.push(h);
                            }
                        }
                        s.set_selection(picked.clone());
                        self.stage = Stage::Edges(picked);
                    }
                    Input::Enter => {
                        s.set_selection(Vec::new());
                        self.edges = if picked.is_empty() { None } else { Some(picked) };
                        self.stage = Stage::Pick;
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            Stage::Erase(mut picked) => {
                match i {
                    Input::Pick(hs) => {
                        for h in hs {
                            if !picked.contains(&h) {
                                picked.push(h);
                            }
                        }
                        s.set_selection(picked.clone());
                        self.stage = Stage::Erase(picked);
                    }
                    Input::Enter => {
                        s.set_selection(Vec::new());
                        self.step(s, |_, s| {
                            let d = s.doc_mut()?;
                            for h in &picked {
                                let locked = d.entity(*h).and_then(|e| d.layer(&e.common.layer)).is_some_and(|l| l.locked);
                                if !locked {
                                    d.remove_entity(*h);
                                }
                            }
                            Ok(())
                        })?;
                        self.stage = Stage::Pick;
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            Stage::Fence(mut pts) => {
                match i {
                    Input::Point(p) => {
                        self.fence_screen |= s.screen_pointer_input();
                        pts.push(p);
                        self.stage = Stage::Fence(pts);
                    }
                    Input::Keyword(k) if k == "Undo" => {
                        pts.pop();
                        self.stage = Stage::Fence(pts);
                    }
                    Input::Enter => {
                        let screen = std::mem::take(&mut self.fence_screen);
                        self.stage = Stage::Pick;
                        if pts.len() >= 2 {
                            let r = self.step(s, |m, s| fence(s, &pts, extending, m.edges(quick, implied), quick, screen).map(|_| ()));
                            if let Err(e) = r {
                                s.echo(e.to_string());
                            }
                        }
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            Stage::QuickFence(a) => {
                let screen = std::mem::take(&mut self.fence_screen) || s.screen_pointer_input();
                self.stage = Stage::Pick;
                if let Input::Point(b) = i {
                    let r = self.step(s, |m, s| fence(s, &[a, b], extending, m.edges(quick, implied), quick, screen).map(|_| ()));
                    if let Err(e) = r {
                        s.echo(e.to_string());
                    }
                }
                Ok(Step::Continue)
            }
            Stage::Crossing(first) => {
                match (first, i) {
                    (None, Input::Point(p)) => {
                        self.fence_screen = s.screen_pointer_input();
                        self.stage = Stage::Crossing(Some(p));
                    }
                    (Some(a), Input::Point(b)) => {
                        let screen = std::mem::take(&mut self.fence_screen) || s.screen_pointer_input();
                        self.stage = Stage::Pick;
                        let r = self.step(s, |m, s| crossing(s, a, b, extending, m.edges(quick, implied), quick, screen).map(|_| ()));
                        if let Err(e) = r {
                            s.echo(e.to_string());
                        }
                    }
                    (_, Input::Enter) => {
                        self.fence_screen = false;
                        self.stage = Stage::Pick;
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            Stage::Pick => match i {
                Input::Point(p) => {
                    let ap = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
                    let space = s.space();
                    let Some(h) = s.pick_object(&space, p, ap)? else {
                        // A pick in empty space starts a two-point fence in Quick mode (as in
                        // AutoCAD, #1594) and a crossing window in Standard mode.
                        self.fence_screen = s.screen_pointer_input();
                        self.stage = if quick { Stage::QuickFence(p) } else { Stage::Crossing(Some(p)) };
                        return Ok(Step::Continue);
                    };
                    let r = self.step(s, |m, s| apply(s, h, p, extending, m.edges(quick, implied), quick).map(|_| ()));
                    if let Err(e) = r {
                        s.echo(e.to_string());
                    }
                    Ok(Step::Continue)
                }
                Input::Enter => Ok(Step::Done),
                Input::Keyword(k) => {
                    match k.as_str() {
                        "cuTting edges" | "Boundary edges" => self.select_edges(s),
                        "Fence" => {
                            self.fence_screen = false;
                            self.stage = Stage::Fence(Vec::new());
                        }
                        "Crossing" => {
                            self.fence_screen = false;
                            self.stage = Stage::Crossing(None);
                        }
                        "mOde" => self.stage = Stage::Mode,
                        "Project" => self.stage = Stage::Project,
                        "Edge" => self.stage = Stage::Edge,
                        "eRase" => {
                            s.set_selection(Vec::new());
                            self.stage = Stage::Erase(Vec::new());
                        }
                        "Undo" => match self.undo.pop() {
                            Ok((doc, ())) => {
                                crate::cmd::own_undo::put_back(s, doc)?;
                            }
                            Err(why) => s.echo(why),
                        },
                        _ => {}
                    }
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
        }
    }
    fn highlight(&self, s: &Session, h: Handle, cursor: Vec2) -> Option<Vec<EntityKind>> {
        if self.stage != Stage::Pick {
            return None;
        }
        self.change(s, h, cursor)
    }
    fn highlight_all(&self, s: &Session, cursor: Vec2) -> Option<Vec<(Handle, EntityKind)>> {
        let (quick, implied) = (quick_mode(s), edge_mode(s));
        let found = match &self.stage {
            Stage::Fence(pts) if !pts.is_empty() => {
                let pts: Vec<Vec2> = pts.iter().copied().chain(std::iter::once(cursor)).collect();
                fence_work(s, &pts, true)
            }
            Stage::QuickFence(a) => fence_work(s, &[*a, cursor], true),
            Stage::Crossing(Some(a)) => crossing_work(s, *a, cursor, true),
            _ => return None,
        };
        let (work, tol) = found.ok()?;
        if work.iter().map(|(_, picks)| picks.len()).sum::<usize>() > PREVIEW_MAX_PICKS {
            return None;
        }
        let px = (s.pixel_size() / 2.0).max(1e-9);
        let extending = self.extend ^ (s.shift_down && s.person_input());
        Some(picks_preview(s, &work, extending, self.edges(quick, implied), quick, tol, px))
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        match &self.stage {
            Stage::Fence(pts) if !pts.is_empty() => pts
                .iter()
                .copied()
                .chain(std::iter::once(c))
                .collect::<Vec<_>>()
                .windows(2)
                .filter_map(|w| Some(line(*w.first()?, *w.get(1)?)))
                .collect(),
            Stage::QuickFence(a) => vec![line(*a, c)],
            Stage::Crossing(Some(a)) => vec![lwpoly(rect_vertices(*a, c), true)],
            _ => Vec::new(),
        }
    }
}

/// The stretches of `e`'s outline that none of `others` runs along, as polylines flattened to
/// `tol`: what a trim takes away (the object less the pieces it keeps), or what an extend adds
/// (the object as extended less the object as it was). Each segment of the outline is first split
/// where one of `others` ends on it, so a stretch is either all on them or all off them.
fn uncovered(d: &Drawing, e: &Entity, others: &[EntityKind], tol: f64) -> Vec<EntityKind> {
    // Two flattenings of one curve, each within `tol` of it, lie within twice that of each other.
    let near = 3.0 * tol;
    let theirs: Vec<Vec<Vec2>> =
        chains(others.iter().flat_map(|k| crate::select::hit_polylines(d, &Entity { kind: k.clone(), ..e.clone() }, tol)).collect());
    let ends: Vec<Vec2> = theirs.iter().flat_map(|pl| [pl.first().copied(), pl.last().copied()]).flatten().collect();
    // Their segments, each with its box and the ends of the piece it belongs to, worked out once:
    // the test below runs for every stretch of the outline.
    let spans: Vec<(Line, Bounds2, Vec2, Vec2)> = theirs
        .iter()
        .flat_map(|pl| {
            let ends = (pl.first().copied(), pl.last().copied());
            pl.windows(2).filter_map(move |w| {
                let (a, b) = (*w.first()?, *w.get(1)?);
                Some((Line::new(a, b), Bounds2::from_points([a, b]), ends.0?, ends.1?))
            })
        })
        .collect();
    // On them: near one of them, and not only near one of their ends (a point just past where a
    // piece ends is near that end, yet off the piece). A segment whose box is farther than `near`
    // from the point can't be that near it, so it is passed over without working out its distance.
    let on_theirs = |p: Vec2| {
        spans.iter().any(|(l, b, first, last)| {
            if p.x < b.min.x - near || p.x > b.max.x + near || p.y < b.min.y - near || p.y > b.max.y + near {
                return false;
            }
            let c = l.closest(p);
            c.dist(p) <= near && !(c.near(*first, 1e-12 * (1.0 + c.len())) || c.near(*last, 1e-12 * (1.0 + c.len())))
        })
    };
    let mut out = Vec::new();
    let mut run: Vec<Vec2> = Vec::new();
    let mut flush = |run: &mut Vec<Vec2>| {
        if run.len() >= 2 {
            out.push(lwpoly(std::mem::take(run).into_iter().map(cadcraft_geom::PolyVertex::new).collect(), false));
        }
        run.clear();
    };
    for pl in chains(crate::select::hit_polylines(d, e, tol)) {
        for w in pl.windows(2) {
            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else { continue };
            let ab = Line::new(a, b);
            let len = ab.len();
            if len <= 0.0 {
                continue;
            }
            let mut ts: Vec<f64> = ends.iter().filter(|p| ab.closest(**p).dist(**p) <= near).map(|p| ab.param_of(*p).clamp(0.0, 1.0)).collect();
            ts.extend([0.0, 1.0]);
            ts.sort_by(f64::total_cmp);
            // Only cuts that are one point as far as f64 can tell: a tolerance in drawing units
            // that grew with the distance from the origin merged real cuts far from it.
            ts.dedup_by(|x, y| (*x - *y).abs() * len <= 64.0 * f64::EPSILON * (1.0 + a.len()));
            for t in ts.windows(2) {
                let (Some(&t0), Some(&t1)) = (t.first(), t.get(1)) else { continue };
                let (p, q) = (ab.at(t0), ab.at(t1));
                if on_theirs(ab.at((t0 + t1) / 2.0)) {
                    flush(&mut run);
                } else {
                    if run.last().is_none_or(|l| !l.near(p, 1e-12 * (1.0 + p.len()))) {
                        flush(&mut run);
                        run.push(p);
                    }
                    run.push(q);
                }
            }
        }
        flush(&mut run);
    }
    out
}

/// `pls` with each one that starts where the one before it ends joined onto it: a curve's
/// flattening may come as many short pieces, one after the other.
fn chains(pls: Vec<Vec<Vec2>>) -> Vec<Vec<Vec2>> {
    let mut out: Vec<Vec<Vec2>> = Vec::new();
    for pl in pls {
        match (out.last_mut(), pl.first()) {
            (Some(last), Some(&first)) if last.last().is_some_and(|l| l.near(first, 1e-12 * (1.0 + first.len()))) => {
                last.extend(pl.into_iter().skip(1));
            }
            _ => out.push(pl),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::modify::GATHERED;

    /// A fence takes as many looks over the whole drawing for its edges however many objects it
    /// crosses: one at every crossing made a fence across a large plan take half a minute.
    #[test]
    fn a_fence_gathers_the_edges_once_for_all_its_crossings() {
        for cmd in ["trim", "extend"] {
            let gathered = |crossed: usize| {
                let mut s = Session::new();
                for x in [0.0, 10.0] {
                    s.execute("line", &json!({ "points": [[x, -5.0], [x, 500.0]] })).unwrap();
                }
                for y in 0..crossed {
                    s.execute("line", &json!({ "points": [[2, y], [if cmd == "trim" { 15 } else { 8 }, y]] })).unwrap();
                }
                GATHERED.set(0);
                let r = s.execute(cmd, &json!({ "fence": [[5, -1], [5, 400]] })).unwrap();
                assert_eq!(r[if cmd == "trim" { "trimmed" } else { "extended" }], json!(crossed), "{cmd}");
                GATHERED.get()
            };
            assert_eq!(gathered(20), gathered(2), "{cmd}");
        }
    }

    /// Every leg of a long zigzag is cut in turn, each time leaving new pieces that are edges too.
    #[test]
    fn a_fence_cuts_every_leg_of_a_long_zigzag() {
        const LEGS: usize = 120;
        let mut s = Session::new();
        let points: Vec<_> = (0..=LEGS).map(|i| json!([i, if i % 2 == 0 { 0 } else { 10 }])).collect();
        s.execute("pline", &json!({ "points": points })).unwrap();
        for y in [4, 6] {
            s.execute("line", &json!({ "points": [[-5, y], [LEGS + 5, y]] })).unwrap();
        }
        s.execute("trim", &json!({ "fence": [[-1, 5], [LEGS + 1, 5]] })).unwrap();
        let pieces: Vec<_> = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_))).cloned().collect();
        assert_eq!(pieces.len(), LEGS + 1);
        for e in &pieces {
            let b = cadcraft_doc::entity_bounds(s.doc().unwrap(), e, 0);
            assert!(b.max.y < 4.001 || b.min.y > 5.999, "{b:?}");
        }
    }

    /// Flattening a spline of thousands of spans steps over the one narrow spike the edge crosses;
    /// the fence must see that edge as a single pick does.
    #[test]
    fn a_fence_keeps_an_edge_that_only_a_spike_of_a_long_spline_meets() {
        let kept = |how: &str| {
            let mut s = Session::new();
            let control: Vec<_> = (0..=8192).map(|i| json!([i, if i == 16 { 1000 } else { 0 }])).collect();
            let h = s.execute("spline", &json!({ "control": control, "degree": 1 })).unwrap()["handle"].clone();
            s.execute("line", &json!({ "points": [[0, 900], [40, 900]] })).unwrap();
            let p = match how {
                "fence" => json!({ "mode": "quick", "fence": [[5000, -1], [5000, 1]] }),
                _ => json!({ "mode": "quick", "handle": h, "pick": [5000, 0] }),
            };
            s.execute("trim", &p).unwrap();
            s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Spline(_))).count()
        };
        assert_eq!(kept("fence"), 1, "cut at the spike, not erased");
        assert_eq!(kept("fence"), kept("pick"));
    }

    /// The flattened form of a short arc at the tip of a very thin ellipse ends before the tip.
    #[test]
    fn a_fence_keeps_an_edge_at_the_tip_of_a_thin_elliptical_arc() {
        let mut s = Session::new();
        s.execute("ellipse", &json!({ "center": [0, 0], "major": [1000, 0], "ratio": 0.001, "start": -7.162, "end": 7.162 })).unwrap();
        s.execute("line", &json!({ "points": [[999.99, -0.5], [999.99, 0.5]] })).unwrap();
        s.execute("trim", &json!({ "mode": "quick", "fence": [[998, 0.05], [998, 0.08]] })).unwrap();
        assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Ellipse(_))), "cut at the edge, not erased");
    }

    /// With a negative weight a spline runs far outside its control points, past where it is
    /// flattened to.
    #[test]
    fn a_fence_keeps_an_edge_that_only_a_spline_with_a_negative_weight_meets() {
        let mut s = Session::new();
        let d = s.doc_mut().unwrap();
        let h = d.new_handle();
        let spline = cadcraft_doc::geom::Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            control: vec![Vec2::new(-0.01, 0.0), Vec2::new(0.0, 0.01), Vec2::new(0.01, 0.0)],
            weights: vec![1.0, -0.91, 0.83],
            ..Default::default()
        };
        d.model.push(Entity::new(h, EntityKind::Spline(spline)));
        s.execute("line", &json!({ "points": [[-1, -7.6], [1, -7.6]] })).unwrap();
        s.execute("trim", &json!({ "mode": "quick", "fence": [[-1, -0.2], [0, -0.2]] })).unwrap();
        assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Spline(_))), "cut at the edge, not erased");
    }

    /// A window across the box of a text, but not on its letters, comes on every move of the
    /// cursor: it must not walk the drawing for edges nothing will meet. Nor must a fence across a locked object.
    #[test]
    fn a_pick_that_can_change_nothing_does_not_gather_the_edges() {
        let mut s = Session::new();
        s.execute("text", &json!({ "at": [0, 0], "height": 1, "text": "LEVEL il." })).unwrap();
        s.execute("line", &json!({ "points": [[200, 0], [210, 0]] })).unwrap();
        let d = s.doc_mut().unwrap();
        d.layers.push(cadcraft_doc::Layer { name: "Fixed".into(), locked: true, ..Default::default() });
        let line = d.model.iter().last().unwrap().handle;
        d.modify_entity(line, |e| e.common.layer = "Fixed".into()).unwrap();
        for p in [
            json!({ "fence": [[7, -3], [7, 3]] }),
            json!({ "crossing": [[7, -3], [7, 3]] }),
            json!({ "crossing": [[400, 0], [401, 1]] }),
            json!({ "mode": "quick", "fence": [[205, -1], [205, 1]] }),
        ] {
            GATHERED.set(0);
            assert!(s.execute("trim", &p).is_err());
            assert_eq!(GATHERED.get(), 0, "{p}");
        }
        assert!(s.doc().unwrap().entity(line).is_some(), "a locked object stays");
    }
}
