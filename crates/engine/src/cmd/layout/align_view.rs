//! ALIGNSPACE: a layout viewport's view set from points, so that one or two points of the model
//! lie on given points of the sheet (#5401).
//!
//! The behaviour follows the public BricsCAD command reference (AlignSpace) and nanoCAD online help:
//! one pair of points pans the view, two pairs also scale and turn it. The prompts are our own.

use cadcraft_doc::{EntityKind, Handle, Space, Viewport};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::super::{bad, points_param, targets};
use super::new_viewport::{decimal, scale_name};
use super::viewports::{any_viewport_at, viewport_at, viewports_in};
use super::{MIN_VIEW, run_mspace, run_pspace, space_viewports, target_layout, try_layout_viewports, viewport_json};
use crate::cmd::helpers::line;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step, View};

const CMD: &str = "alignspace";

/// The model view `v` shows.
fn view_of(v: &Viewport) -> View {
    View { center: v.view_center, height: v.view_height, twist: v.twist }
}

fn other(m: impl Into<String>) -> EngineError {
    EngineError::Other(m.into())
}

/// Whether two points are far enough apart to give a direction and a length.
fn apart(a: Vec2, b: Vec2) -> bool {
    let size = [a.x, a.y, b.x, b.y].into_iter().fold(1.0, |m: f64, v| m.max(v.abs()));
    let d = (b - a).len();
    d.is_finite() && d > size * 1e-12
}

/// How far, in radians, the rounding of their coordinates can turn the line from `a` to `b`.
fn turn_error(a: Vec2, b: Vec2) -> f64 {
    let size = [a.x, a.y, b.x, b.y].into_iter().fold(0.0, |m: f64, v| m.max(v.abs()));
    2.0 * f64::EPSILON * size / (b - a).len()
}

/// `v` with its view moved so that `model[i]` is seen at `paper[i]`: panned for one pair, also
/// scaled and turned for two. Refuses a view that cannot place the points at the requested sheet positions.
fn aligned(v: &Viewport, model: &[Vec2], paper: &[Vec2]) -> Result<Viewport> {
    let mut v = v.clone();
    let mut dropped_turn = None;
    let (first, to) = match (model, paper) {
        ([m], [p]) => (*m, *p),
        ([m, m2], [p, p2]) => {
            if !apart(*m, *m2) {
                return Err(other("The two points in the model are the same."));
            }
            if !apart(*p, *p2) {
                return Err(other("The two points on the sheet are the same."));
            }
            // Match the model and sheet offsets, with the model mirrored for a view from below.
            let mut model_delta = *m2 - *m;
            if v.from_below {
                model_delta.x = -model_delta.x;
            }
            let paper_delta = *p2 - *p;
            v.view_height = v.height * (model_delta.len() / paper_delta.len());
            let turn = paper_delta.angle() - model_delta.angle();
            let turn = turn.sin().atan2(turn.cos());
            // Two lines that run the same way differ by the rounding of the points they are drawn
            // through, which grows with the coordinates and shrinks with the distance between them.
            let error = 1e-12 + turn_error(*m, *m2) + turn_error(*p, *p2);
            if turn.abs() <= error {
                v.twist = 0.0;
                dropped_turn = Some(turn);
            } else {
                v.twist = turn;
            }
            (*m, *p)
        }
        _ => return Err(bad(CMD, "`model` and `paper` must hold the same number of points: one or two each")),
    };
    let placed = place(&v, model, paper, first, to);
    // A turn left out as rounding is kept when the points cannot be placed without it.
    match (placed, dropped_turn) {
        (Err(_), Some(turn)) => {
            v.twist = turn;
            place(&v, model, paper, first, to)
        }
        (placed, _) => placed,
    }
}

/// `v` with its centre set so that `first` is seen at `to`, when that puts every pair of `model`
/// and `paper` at its place on the sheet.
fn place(v: &Viewport, model: &[Vec2], paper: &[Vec2], first: Vec2, to: Vec2) -> Result<Viewport> {
    let mut v = v.clone();
    // Invert the sheet offset with a zero model centre to keep small pans at large coordinates.
    v.view_center = Vec2::ZERO;
    v.view_center = first - v.paper_to_model(to);
    let usable = v.view_height.is_finite() && v.view_height > MIN_VIEW && v.scale().is_finite() && v.scale() > 0.0;
    if !usable || !v.view_center.is_finite() || !v.twist.is_finite() {
        return Err(other("The view these points give is too small or too large."));
    }
    // Storing the centre can round away the pan. Judge the error in paper units, where the
    // size of the viewport and large model coordinates cannot hide it.
    // The coordinates of a survey are rounded too, and a detail magnifies that: a millionth of the
    // viewport allows for it, and is still less than a sheet shows. A requested sheet offset far
    // from the sheet centre adds only the few units in the last place its own arithmetic can lose,
    // so it never hides a pan of the size the view can show.
    for (&m, &p) in model.iter().zip(paper) {
        let offset = p - v.center.xy();
        let error = v.model_to_paper(m) - p;
        let tolerance = |offset: f64| v.height * 1e-6 + offset.abs() * 4.0 * f64::EPSILON;
        if !error.is_finite() || error.x.abs() > tolerance(offset.x) || error.y.abs() > tolerance(offset.y) {
            return Err(other("The viewport cannot align these points at the current coordinate precision."));
        }
    }
    Ok(v)
}

/// Viewport `h`, when its view can be changed.
fn unlocked(s: &Session, h: Handle) -> Result<Viewport> {
    match s.doc()?.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Viewport(v)) if v.locked => {
            Err(other(format!("Viewport {} is locked, so its view can't be changed. Unlock it first.", h.hex())))
        }
        Some(EntityKind::Viewport(v)) if v.height > MIN_VIEW && v.view_height > MIN_VIEW => Ok(v.clone()),
        Some(EntityKind::Viewport(_)) => Err(other(format!("Viewport {} has no usable view.", h.hex()))),
        _ => Err(bad(CMD, "no such viewport")),
    }
}

/// Refuses viewport `h` when its view can't be changed, or when it is turned off: it shows nothing
/// then, so no point can be picked in it.
fn pickable(s: &Session, h: Handle) -> Result<()> {
    if unlocked(s, h)?.on { Ok(()) } else { Err(other(format!("Viewport {} is turned off. Turn it on first.", h.hex()))) }
}

/// The viewport of layout `space` that is meant when none is given or selected: the one being
/// worked in, or the only one.
fn working_in(s: &Session, space: &Space) -> Result<Option<Handle>> {
    if s.layout_space() == *space
        && let Some((h, _)) = s.state()?.active_viewport()
    {
        return Ok(Some(h));
    }
    Ok(match space_viewports(s.doc()?, space).as_slice() {
        [(h, _)] => Some(*h),
        _ => None,
    })
}

/// ALIGNSPACE's JSON form.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let space = target_layout(s, CMD, p)?;
    let given = p.get("handle").is_some() || p.get("handles").is_some();
    let named = if given || s.space() == space { viewports_in(s.doc()?, &space, &targets(s, p)?) } else { Vec::new() };
    let h = match named.as_slice() {
        [h] => Some(*h),
        [] if given => return Err(bad(CMD, "`handle` is not a viewport of the layout")),
        [] => working_in(s, &space)?,
        _ => return Err(bad(CMD, "one viewport at a time")),
    };
    let h = h.ok_or_else(|| bad(CMD, "no viewport given (pass `handle` or select a viewport)"))?;
    let v = unlocked(s, h)?;
    let (model, paper) = (points_param(p, "model").unwrap_or_default(), points_param(p, "paper").unwrap_or_default());
    let new = aligned(&v, &model, &paper)?;
    let mut out = viewport_json(h, &new);
    let changed = new != v;
    if let Some(o) = out.as_object_mut() {
        o.insert("scaleName".into(), json!(scale_name(s.doc()?, new.scale())));
        o.insert("changed".into(), json!(changed));
    }
    if changed {
        s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Viewport(new))?;
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, Default)]
enum Stage {
    #[default]
    Viewport,
    /// The points in the model, picked inside the viewport.
    Model(Handle),
    Model2(Handle, Vec2),
    /// Where they go, picked on the sheet: the points in the model, and the first one's place.
    Paper(Handle, Vec2, Option<Vec2>),
    Paper2(Handle, [Vec2; 2], Vec2),
}

/// ALIGNSPACE typed at the command line.
#[derive(Default)]
pub(super) struct AlignSpaceM {
    stage: Stage,
    /// The viewport that was being worked in when the command started: entered again after it.
    from: Option<Handle>,
    /// The view each viewport had when it was first entered. The points in the model can be looked
    /// for with a pan or a zoom, which leaving the command takes back.
    views: Vec<(Handle, View)>,
    /// The stay in the space the next point is for ([`Session::pick_space`]).
    shown: Option<(u64, u64, Space, Option<Handle>, u64)>,
}

impl AlignSpaceM {
    /// Goes into viewport `h` for the points in the model, unless it is [not for it](pickable).
    fn enter(&mut self, s: &mut Session, h: Handle) -> Result<()> {
        pickable(s, h)?;
        if s.state()?.active_viewport().is_none_or(|(a, _)| a != h) {
            run_mspace(s, &json!({ "handle": h.hex() }))?;
        }
        if !self.views.iter().any(|(v, _)| *v == h) {
            self.views.push((h, view_of(&unlocked(s, h)?)));
        }
        self.stage = Stage::Model(h);
        self.shown = s.pick_space();
        Ok(())
    }

    /// Goes to the sheet, for the places of the points or for another viewport.
    fn leave(&mut self, s: &mut Session, next: Stage) -> Result<()> {
        // `@` starts from where the first point is seen now, not from its place in the model. Asked
        // for before anything is left: the viewport may have been locked meanwhile.
        let at = match next {
            Stage::Paper(h, m, _) => Some(unlocked(s, h)?.model_to_paper(m)),
            _ => None,
        };
        if s.state()?.mspace.is_some() {
            run_pspace(s, &Value::Null)?;
        }
        if let Some(at) = at {
            s.set_last_point(at);
        }
        self.stage = next;
        self.shown = s.pick_space();
        Ok(())
    }

    /// Puts back the views the viewports had before they were entered. One locked since keeps the
    /// view it was locked with.
    fn restore_views(&mut self, s: &mut Session) {
        let views = std::mem::take(&mut self.views);
        let (Some((drawing, epoch, space, ..)), Some(now)) = (&self.shown, s.pick_space()) else { return };
        if (*drawing, *epoch) != (now.0, now.1) {
            return;
        }
        for (h, view) in views {
            if unlocked(s, h).is_ok_and(|v| view_of(&v) != view)
                && let Ok(st) = s.state_mut()
            {
                st.put_viewport_view(space, h, view);
            }
        }
    }

    /// Puts back the space the command started in.
    fn back(&self, s: &mut Session) {
        let back = match self.from {
            Some(h) if s.try_state().is_some_and(|st| st.mspace != Some(h)) => run_mspace(s, &json!({ "handle": h.hex() })),
            None if s.try_state().is_some_and(|st| st.mspace.is_some()) => run_pspace(s, &Value::Null),
            _ => return,
        };
        if let Err(e) = back {
            s.echo(e.to_string());
        }
    }

    fn finish(&self, s: &mut Session, h: Handle, model: &[Vec2], paper: &[Vec2]) -> Result<Step> {
        let points = |ps: &[Vec2]| ps.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
        let r = run(s, &json!({ "handle": h.hex(), "model": points(model), "paper": points(paper) }))?;
        // A turn too small to read is left out.
        let twist = decimal(r["twist"].as_f64().unwrap_or_default());
        let turned = if matches!(twist.as_str(), "0" | "-0") { String::new() } else { format!(", turned {twist}°") };
        s.echo(format!("Viewport scale {}{turned}.", r["scaleName"].as_str().unwrap_or_default()));
        self.back(s);
        Ok(Step::Done)
    }
}

impl Interactive for AlignSpaceM {
    fn holds_point(&self) -> bool {
        !matches!(self.stage, Stage::Viewport)
    }
    fn name(&self) -> &'static str {
        "ALIGNSPACE"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        // In the Model tab, or in the Block Editor, this says why not.
        let space = target_layout(s, CMD, &Value::Null)?;
        let open = try_layout_viewports(s).unwrap_or_default();
        self.from = s.state()?.active_viewport().map(|(h, _)| h);
        self.shown = s.pick_space();
        // Inside a viewport the selection is of the model.
        let selected = if self.from.is_none() { viewports_in(s.doc()?, &space, &s.selection()) } else { Vec::new() };
        let one = match selected.as_slice() {
            [] => working_in(s, &space)?,
            [h] => Some(*h),
            _ => None,
        };
        if open.is_empty() && one.is_none() {
            s.echo("There is no viewport to align in this layout.");
            return Ok(Step::Done);
        }
        if let Some(h) = one
            && let Err(e) = self.enter(s, h)
        {
            s.echo(e.to_string());
            // With no other that can be entered, there is nothing to ask for.
            if !open.iter().any(|(o, v)| *o != h && !v.from_below && pickable(s, *o).is_ok()) {
                return Ok(Step::Done);
            }
            self.leave(s, Stage::Viewport)?;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.stage {
            Stage::Viewport => Prompt::new("Select viewport to align", Accept::POINT),
            Stage::Model(_) => {
                let others = try_layout_viewports(s).is_some_and(|v| v.len() > 1);
                let p = Prompt::new("Specify first point in the viewport", Accept::POINT);
                if others { p.kw(&["Viewport"]) } else { p }
            }
            Stage::Model2(_, a) => Prompt::new("Specify second point in the viewport, or press ENTER to only pan", Accept::POINT).base(a),
            Stage::Paper(..) => Prompt::new("Specify where the first point goes on the sheet", Accept::POINT),
            Stage::Paper2(.., a) => Prompt::new("Specify where the second point goes on the sheet", Accept::POINT).base(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // Another tab or viewport shown meanwhile is left alone: a point there means something else.
        if s.pick_space() != self.shown {
            self.restore_views(s);
            return Ok(Step::Cancel);
        }
        match (self.stage, i) {
            (Stage::Viewport, Input::Enter) => {
                self.restore_views(s);
                self.back(s);
                return Ok(Step::Done);
            }
            (Stage::Viewport, i @ (Input::Point(_) | Input::Pick(_))) => {
                let found = match &i {
                    Input::Point(p) => viewport_at(s, *p).or_else(|| any_viewport_at(s, *p)),
                    Input::Pick(hs) => viewports_in(s.doc()?, &s.layout_space(), hs).first().copied(),
                    _ => None,
                };
                self.enter(s, found.ok_or_else(|| other("No viewport found there."))?)?;
            }
            (Stage::Model(_), Input::Keyword(k) | Input::Text(k)) if matches!(k.trim().to_ascii_lowercase().as_str(), "viewport" | "v") => {
                self.leave(s, Stage::Viewport)?;
            }
            (Stage::Model(h), Input::Point(m)) => self.stage = Stage::Model2(h, m),
            (Stage::Model2(h, m), Input::Enter) => self.leave(s, Stage::Paper(h, m, None))?,
            (Stage::Model2(h, m), Input::Point(m2)) => {
                if !apart(m, m2) {
                    return Err(other("That is the first point. Pick another one."));
                }
                self.leave(s, Stage::Paper(h, m, Some(m2)))?;
            }
            (Stage::Paper(h, m, None), Input::Point(p)) => return self.finish(s, h, &[m], &[p]),
            (Stage::Paper(h, m, Some(m2)), Input::Point(p)) => self.stage = Stage::Paper2(h, [m, m2], p),
            (Stage::Paper2(h, model, p), Input::Point(p2)) => return self.finish(s, h, &model, &[p, p2]),
            (_, Input::Keyword(_) | Input::Text(_)) => return Err(other("Requires a point.")),
            _ => {}
        }
        Ok(Step::Continue)
    }
    fn cancelled(&mut self, s: &mut Session) {
        self.restore_views(s);
        if s.pick_space() == self.shown {
            self.back(s);
        }
    }
    /// The line between the points in the model; on the sheet, how far the first one goes, then the
    /// line both will lie on.
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let from = match self.stage {
            Stage::Viewport | Stage::Model(_) => None,
            Stage::Model2(_, a) | Stage::Paper2(.., a) => Some(a),
            Stage::Paper(h, m, _) => unlocked(s, h).ok().map(|v| v.model_to_paper(m)),
        };
        from.map(|a| line(a, c)).into_iter().collect()
    }
}
