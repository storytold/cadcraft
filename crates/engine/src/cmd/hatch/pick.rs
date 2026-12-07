//! HATCHPICK: the Hatch and Gradient dialog's picks (internal points, boundary objects, a pattern
//! origin, or the hatches to edit), kept in the session for the dialog to take. It never changes
//! the drawing.

use cadcraft_doc::{EntityKind, Handle, HatchLoop};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::{HatchSettings, boundary_loops, boundary_object, corner_at, corner_loops, loops_at};
use crate::cmd::{bad, points_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// Upper bound on the points and objects one HATCHPICK keeps.
pub(crate) const MAX_PICKS: usize = 1000;

/// The first prompt's keywords: what to pick.
const MODES: [&str; 5] = ["Points", "Objects", "oRigin", "Hatch", "TileRect"];

/// What HATCHPICK picks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickMode {
    /// Internal points, each inside a closed boundary.
    #[default]
    Points,
    /// Two opposite corners of a rectangular custom-pattern tile.
    TileRect,
    /// Closed boundary objects.
    Objects,
    /// One point: the pattern origin.
    Origin,
    /// Hatches to edit.
    Hatch,
}

/// What the last HATCHPICK kept ([`Session::hatch_picks`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HatchPicks {
    pub mode: PickMode,
    pub points: Vec<Vec2>,
    /// Closed boundary objects (Objects) or hatches (Hatch).
    pub handles: Vec<Handle>,
    /// The pattern origin (Origin).
    pub origin: Option<Vec2>,
    /// Corners picked at "Pick internal point" (a figure's vertices, three or more), in pick
    /// order: one boundary through them (HATCH's `corners`).
    pub corners: Vec<Vec2>,
}

fn mode_named(t: &str) -> Option<PickMode> {
    Some(match t.trim().to_ascii_lowercase().as_str() {
        "points" | "p" => PickMode::Points,
        "tilerect" | "tile" => PickMode::TileRect,
        "objects" | "o" => PickMode::Objects,
        "origin" | "r" => PickMode::Origin,
        "hatch" | "h" => PickMode::Hatch,
        _ => return None,
    })
}

/// JSON form: `{points?, handles?}`, checked as the prompts check them.
pub(super) fn run_hatchpick(s: &mut Session, p: &Value) -> Result<Value> {
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if !given("points") && !given("handles") {
        return Err(bad("hatchpick", "give internal `points` or boundary `handles`"));
    }
    let mut picks = HatchPicks::default();
    let mut left_out = 0usize;
    if given("points") {
        let pts = points_param(p, "points").ok_or_else(|| bad("hatchpick", "`points` is an array of [x, y]"))?;
        if pts.len() > MAX_PICKS {
            return Err(bad("hatchpick", format!("at most {MAX_PICKS} points")));
        }
        for q in pts {
            loops_at(s, q).map_err(|_| bad("hatchpick", format!("no closed boundary around [{}, {}]", q.x, q.y)))?;
            picks.points.push(q);
        }
    }
    if given("handles") {
        let hs = targets(s, p)?;
        if hs.len() > MAX_PICKS {
            return Err(bad("hatchpick", format!("at most {MAX_PICKS} objects")));
        }
        // Kept: closed objects and the open curves (LINEs) that close a boundary together; the
        // rest is left out and counted, as the interactive picks do. None at all is an error.
        let (_, used) = boundary_loops(s.doc()?, &hs);
        let mut seen = std::collections::HashSet::new();
        for h in hs {
            if used.contains(&h) {
                if seen.insert(h) {
                    picks.handles.push(h);
                }
            } else {
                left_out += 1;
            }
        }
        if picks.handles.is_empty() {
            return Err(bad("hatchpick", "no selected object is closed or closes a boundary with the others"));
        }
        if picks.points.is_empty() {
            picks.mode = PickMode::Objects;
        }
    }
    let out = json!({
        "points": picks.points.iter().map(|q| [q.x, q.y]).collect::<Vec<_>>(),
        "handles": picks.handles.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "leftOut": left_out,
    });
    s.hatch_picks = Some(picks);
    Ok(out)
}

/// One pick, so Undo can drop it.
enum Pick {
    Point(Vec2, Vec<HatchLoop>),
    Objects(Vec<Handle>),
    /// A figure's vertex, picked at "Pick internal point".
    Corner(Vec2),
}

#[derive(Default)]
pub(super) struct HatchPickM {
    mode: Option<PickMode>,
    picks: Vec<Pick>,
    /// The loops of every object picked so far: separate LINEs close a boundary only together.
    object_loops: Vec<HatchLoop>,
    /// The boundary through the corners picked so far, once there are three.
    corner_loops: Vec<HatchLoop>,
}

impl HatchPickM {
    fn count(&self) -> usize {
        self.picks
            .iter()
            .map(|p| match p {
                Pick::Point(..) | Pick::Corner(_) => 1,
                Pick::Objects(hs) => hs.len(),
            })
            .sum()
    }
    fn keep(&self, s: &mut Session, mode: PickMode) {
        let mut out = HatchPicks { mode, ..HatchPicks::default() };
        for p in &self.picks {
            match p {
                Pick::Point(q, _) => out.points.push(*q),
                Pick::Corner(q) => out.corners.push(*q),
                Pick::Objects(hs) => out.handles.extend(hs.iter().copied()),
            }
        }
        // Fewer than three corners outline nothing.
        if out.corners.len() < 3 {
            out.corners.clear();
        }
        // Kept: closed objects and the curves that close a boundary together, not a stray line.
        if let Ok(d) = s.doc() {
            let used = boundary_loops(d, &out.handles).1;
            let picked = out.handles.len();
            out.handles.retain(|h| used.contains(h));
            if out.handles.len() < picked {
                s.echo(format!("{} selected object(s) close no boundary and are left out", picked - out.handles.len()));
            }
        }
        s.hatch_picks = Some(out);
    }
    fn objects(&self) -> Vec<Handle> {
        self.picks
            .iter()
            .flat_map(|p| match p {
                Pick::Point(..) | Pick::Corner(_) => &[][..],
                Pick::Objects(hs) => hs.as_slice(),
            })
            .copied()
            .collect()
    }
    fn corners(&self) -> Vec<Vec2> {
        self.picks.iter().filter_map(|p| if let Pick::Corner(q) = p { Some(*q) } else { None }).collect()
    }
    /// Trace the picked objects' and corners' loops again (after a pick or an Undo).
    fn retrace(&mut self, s: &Session) -> Result<()> {
        self.object_loops = boundary_loops(s.doc()?, &self.objects()).0;
        let corners = self.corners();
        self.corner_loops = if corners.len() >= 3 { corner_loops(s, &corners).unwrap_or_default() } else { Vec::new() };
        Ok(())
    }
}

impl Interactive for HatchPickM {
    fn name(&self) -> &'static str {
        "HATCHPICK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.mode {
            None => Prompt::new("Enter what to pick", Accept::TEXT).kw(&MODES),
            Some(PickMode::Points) => Prompt::new("Pick internal point", Accept::POINT).kw(&["Undo"]),
            Some(PickMode::TileRect) => {
                Prompt::new(if self.picks.is_empty() { "Pick first corner of tile" } else { "Pick opposite corner of tile" }, Accept::POINT)
                    .kw(&["Undo"])
            }
            Some(PickMode::Objects) => Prompt::new("Select objects", Accept::SELECT).kw(&["Undo"]),
            Some(PickMode::Origin) => Prompt::new("Specify the pattern origin", Accept::POINT),
            Some(PickMode::Hatch) => Prompt::new("Select hatch object", Accept::SELECT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(mode) = self.mode else {
            match &i {
                Input::Keyword(t) | Input::Text(t) => self.mode = mode_named(t),
                Input::Enter | Input::Cancel => return Ok(Step::Cancel),
                _ => {}
            }
            return Ok(Step::Continue);
        };
        match (mode, i) {
            (_, Input::Cancel) => Ok(Step::Cancel),
            (PickMode::Points | PickMode::TileRect | PickMode::Objects, Input::Keyword(k)) if k == "Undo" => {
                if self.picks.pop().is_none() {
                    s.echo("Nothing to undo.");
                }
                self.retrace(s)?;
                Ok(Step::Continue)
            }
            (PickMode::TileRect, Input::Enter) => Ok(Step::Continue),
            (PickMode::Points | PickMode::Objects, Input::Enter) => {
                if mode == PickMode::Objects && !self.picks.is_empty() && self.object_loops.is_empty() {
                    s.echo("The selected objects close no boundary.");
                }
                if (1..3).contains(&self.corners().len()) {
                    s.echo("Pick at least three corners.");
                }
                self.keep(s, mode);
                Ok(Step::Done)
            }
            (PickMode::Points, Input::Point(q)) => {
                if self.count() >= MAX_PICKS {
                    s.echo(format!("At most {MAX_PICKS} picks."));
                    return Ok(Step::Continue);
                }
                // A pick on a figure's vertex is a corner: three or more outline the boundary.
                if let Some(c) = corner_at(s, q) {
                    self.picks.push(Pick::Corner(c));
                    self.retrace(s)?;
                    let n = self.corners().len();
                    s.echo(if n < 3 { format!("Corner {n} picked") } else { format!("Corner {n} picked: Enter takes the area they outline") });
                    return Ok(Step::Continue);
                }
                match loops_at(s, q) {
                    Ok(l) => {
                        s.echo(format!("Analyzing the selected data... {} loop(s)", l.len()));
                        self.picks.push(Pick::Point(q, l));
                    }
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            (PickMode::TileRect, Input::Point(q)) => {
                if self.count() < 2 {
                    self.picks.push(Pick::Point(q, Vec::new()));
                }
                if self.count() >= 2 {
                    self.keep(s, mode);
                    Ok(Step::Done)
                } else {
                    Ok(Step::Continue)
                }
            }
            (PickMode::Objects, Input::Pick(hs)) => {
                let room = MAX_PICKS.saturating_sub(self.count());
                let picked = self.objects();
                // Closed objects, and open curves that may close a boundary with other picks.
                let taken: Vec<Handle> = {
                    let d = s.doc()?;
                    hs.iter().copied().filter(|h| !picked.contains(h) && d.entity(*h).is_some_and(|e| boundary_object(d, e))).take(room).collect()
                };
                let others = hs.iter().filter(|h| !taken.contains(h) && !picked.contains(h)).count();
                if !taken.is_empty() {
                    self.picks.push(Pick::Objects(taken.clone()));
                    self.retrace(s)?;
                }
                let loops = self.object_loops.len();
                s.echo(match (others, loops) {
                    (0, 0) => format!("{} found; they close no boundary yet", taken.len()),
                    (0, l) => format!("{} found, {l} boundary loop(s)", taken.len()),
                    (o, _) => format!("{} found, {o} cannot bound a hatch", taken.len()),
                });
                Ok(Step::Continue)
            }
            (PickMode::Origin, Input::Point(q)) => {
                s.hatch_picks = Some(HatchPicks { mode, origin: Some(q), ..HatchPicks::default() });
                Ok(Step::Done)
            }
            (PickMode::Hatch, Input::Pick(hs)) => {
                let hatches: Vec<Handle> = {
                    let d = s.doc()?;
                    hs.into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(_)))).take(MAX_PICKS).collect()
                };
                if hatches.is_empty() {
                    s.echo("No hatch selected.");
                    return Ok(Step::Continue);
                }
                s.hatch_picks = Some(HatchPicks { mode, handles: hatches, ..HatchPicks::default() });
                Ok(Step::Done)
            }
            (PickMode::Origin | PickMode::Hatch, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, _c: Vec2) -> Vec<EntityKind> {
        let loops: Vec<HatchLoop> = self
            .picks
            .iter()
            .flat_map(|p| match p {
                Pick::Point(_, l) => l.as_slice(),
                Pick::Objects(_) | Pick::Corner(_) => &[][..],
            })
            .chain(&self.object_loops)
            .chain(&self.corner_loops)
            .cloned()
            .collect();
        if loops.is_empty() {
            return Vec::new();
        }
        vec![HatchSettings::from(s, &Value::Null, false).hatch(loops)]
    }
}
