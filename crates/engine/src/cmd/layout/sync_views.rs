//! VPSYNC: layout viewports that show one continuous picture with a master viewport (#5402).
//!
//! The behaviour follows the public GstarCAD and progeCAD descriptions of the command: the others
//! take the master's scale, twist and side of view, and are panned so that the model runs on
//! across the sheet from one to the next. The prompts are our own.

use cadcraft_doc::{EntityKind, Handle, Space, Viewport};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::super::curves::handle_value;
use super::super::helpers::{lwpoly, rect_vertices};
use super::super::{bad, targets};
use super::viewports::{any_viewport_at, viewports_in};
use super::{MIN_VIEW, run_mspace, run_pspace, target_layout, viewport_json};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

const CMD: &str = "vpsync";

fn other(m: impl Into<String>) -> EngineError {
    EngineError::Other(m.into())
}

/// Viewport `h`, when it has a usable view.
fn viewport(s: &Session, h: Handle) -> Result<&Viewport> {
    match s.doc()?.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Viewport(v)) if v.height > MIN_VIEW && v.view_height > MIN_VIEW => Ok(v),
        Some(EntityKind::Viewport(_)) => Err(other(format!("Viewport {} has no usable view.", h.hex()))),
        _ => Err(bad(CMD, "no such viewport")),
    }
}

fn is_locked(s: &Session, h: Handle) -> bool {
    matches!(s.try_doc().and_then(|d| d.entity(h)).map(|e| &e.kind), Some(EntityKind::Viewport(v)) if v.locked)
}

/// The viewports of layout `space` with a usable view, those turned off too: one can be picked, so
/// `All` takes it. A locked one keeps its view, whatever that is, and is reported.
fn all_in(s: &Session, space: &Space) -> Result<Vec<Handle>> {
    let all = s.doc()?.space(space).into_iter().flat_map(|st| st.iter());
    Ok(all
        .filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if !v.is_sheet()))
        .map(|e| e.handle)
        .filter(|h| is_locked(s, *h) || viewport(s, *h).is_ok())
        .collect())
}

/// `v` showing each point of the model where `master` would show it, were it that large.
fn following(master: &Viewport, v: &Viewport) -> Option<Viewport> {
    let mut v = v.clone();
    v.view_height = v.height / master.scale();
    v.view_center = master.paper_to_model(v.center.xy());
    (v.twist, v.from_below) = (master.view_twist(), master.from_below);
    (v.view_height.is_finite() && v.view_height > MIN_VIEW && v.view_center.is_finite()).then_some(v)
}

/// VPSYNC's JSON form.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let space = target_layout(s, CMD, p)?;
    let master = p.get("master").and_then(handle_value).ok_or_else(|| bad(CMD, "`master` (a viewport's handle) is required"))?;
    let [master] = viewports_in(s.doc()?, &space, &[master])[..] else { return Err(bad(CMD, "`master` is not a viewport of the layout")) };
    let given = match p.get("handles") {
        Some(Value::String(t)) if t.eq_ignore_ascii_case("all") => all_in(s, &space)?,
        None if p.get("handle").is_none() && s.space() != space => Vec::new(),
        _ => viewports_in(s.doc()?, &space, &targets(s, p)?),
    };
    let from = viewport(s, master)?.clone();
    let (mut lined_up, mut locked, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    for h in given.into_iter().filter(|h| *h != master) {
        // A locked one keeps its view, whatever that is.
        if is_locked(s, h) {
            locked.push(h.hex());
            continue;
        }
        let v = viewport(s, h)?;
        let new = following(&from, v).ok_or_else(|| other(format!("Viewport {} can't take the master's view.", h.hex())))?;
        lined_up.push(viewport_json(h, &new));
        if new != *v {
            changed.push((h, new));
        }
    }
    if lined_up.is_empty() {
        return Err(if locked.is_empty() {
            bad(CMD, "no other viewport given (pass `handles` or select viewports)")
        } else {
            other("The viewports are locked, so their views can't be changed. Unlock them first.")
        });
    }
    let count = changed.len();
    if count > 0 {
        let d = s.doc_mut()?;
        for (h, v) in changed {
            d.modify_entity(h, |e| e.kind = EntityKind::Viewport(v))?;
        }
    }
    Ok(json!({ "master": master.hex(), "viewports": lined_up, "locked": locked, "changed": count }))
}

/// VPSYNC typed at the command line.
#[derive(Default)]
pub(super) struct VpsyncM {
    master: Option<Handle>,
    picked: Vec<Handle>,
    /// `picked` was selected before the command: only the master is asked for.
    preselected: bool,
    /// The viewport that was being worked in when the command started: entered again after it.
    from: Option<Handle>,
    /// The stay in the layout the viewports are picked in ([`Session::pick_space`]).
    shown: Option<(u64, u64, Space, Option<Handle>, u64)>,
}

impl VpsyncM {
    /// The viewports a click or a selection means; [`Self::add`] says and leaves out one that is
    /// locked or has no usable view.
    fn found(s: &mut Session, i: &Input) -> Result<Vec<Handle>> {
        let found = match i {
            Input::Point(p) => any_viewport_at(s, *p).into_iter().collect(),
            Input::Pick(hs) => viewports_in(s.doc()?, &s.layout_space(), hs),
            _ => Vec::new(),
        };
        if found.is_empty() { Err(other("No viewport found there.")) } else { Ok(found) }
    }

    fn add(&mut self, s: &mut Session, found: Vec<Handle>) {
        let before = self.picked.len();
        let several = found.len() > 1;
        for h in found {
            if Some(h) == self.master {
                if !several {
                    s.echo("That is the master viewport.");
                }
            } else if is_locked(s, h) {
                s.echo(format!("Viewport {} is locked and keeps its view.", h.hex()));
            } else if let Err(e) = viewport(s, h) {
                // `All` leaves such a viewport out too; picking it would make every Enter fail.
                s.echo(e.to_string());
            } else if !self.picked.contains(&h) {
                self.picked.push(h);
            }
        }
        if self.picked.len() > before {
            s.echo(format!("{} viewport(s) selected.", self.picked.len()));
        }
    }

    fn finish(&self, s: &mut Session) -> Result<Step> {
        if let (Some(m), false) = (self.master, self.picked.is_empty()) {
            let hs: Vec<String> = self.picked.iter().map(|h| h.hex()).collect();
            let r = run(s, &json!({ "master": m.hex(), "handles": hs }))?;
            s.echo(format!("{} viewport(s) lined up with the master viewport.", r["viewports"].as_array().map_or(0, Vec::len)));
        }
        self.back(s);
        Ok(Step::Done)
    }

    /// Goes back into the viewport the command was started in.
    fn back(&self, s: &mut Session) {
        if let Some(h) = self.from
            && let Err(e) = run_mspace(s, &json!({ "handle": h.hex() }))
        {
            s.echo(e.to_string());
        }
    }
}

impl Interactive for VpsyncM {
    fn holds_point(&self) -> bool {
        self.master.is_some() || self.preselected
    }
    fn holds_object(&self) -> bool {
        self.master.is_some() || self.preselected
    }
    fn name(&self) -> &'static str {
        "VPSYNC"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        // In the Model tab, or in the Block Editor, this says why not.
        let space = target_layout(s, CMD, &Value::Null)?;
        if all_in(s, &space)?.len() < 2 {
            s.echo("This layout has no two viewports to line up.");
            return Ok(Step::Done);
        }
        self.from = s.state()?.active_viewport().map(|(h, _)| h);
        if self.from.is_some() {
            // The viewports are picked on the sheet.
            run_pspace(s, &Value::Null)?;
        } else if s.settings.pickfirst {
            let selected = viewports_in(s.doc()?, &space, &s.selection());
            if !selected.is_empty() {
                self.add(s, selected);
                self.preselected = !self.picked.is_empty();
            }
        }
        self.shown = s.pick_space();
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.master {
            None => Prompt::new("Select master viewport", Accept::POINT),
            Some(_) => Prompt::new("Select viewports to line up with it", Accept::POINT).kw(&["All"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // Another tab shown, or a viewport entered, meanwhile is left alone.
        if s.pick_space() != self.shown {
            return Ok(Step::Cancel);
        }
        match i {
            Input::Enter => return self.finish(s),
            Input::Keyword(k) | Input::Text(k) => match (self.master, k.trim().to_ascii_lowercase().as_str()) {
                (Some(_), "all" | "a") => {
                    let all = all_in(s, &s.layout_space())?;
                    self.add(s, all);
                    // With every other one locked there is still something to choose.
                    if !self.picked.is_empty() {
                        return self.finish(s);
                    }
                }
                _ => return Err(other("Requires a viewport.")),
            },
            i => {
                let found = Self::found(s, &i)?;
                if self.master.is_some() {
                    self.add(s, found);
                } else {
                    let [h] = found[..] else { return Err(other("Select one viewport.")) };
                    viewport(s, h)?;
                    self.master = Some(h);
                    self.picked.retain(|p| *p != h);
                    if self.preselected && !self.picked.is_empty() {
                        return self.finish(s);
                    }
                }
            }
        }
        Ok(Step::Continue)
    }
    fn cancelled(&mut self, s: &mut Session) {
        if s.pick_space() == self.shown {
            self.back(s);
        }
    }
    /// The frames of the viewports chosen so far and of the one under the cursor.
    fn highlight_all(&self, s: &Session, cursor: Vec2) -> Option<Vec<(Handle, EntityKind)>> {
        let hs = self.master.into_iter().chain(self.picked.iter().copied()).chain(any_viewport_at(s, cursor));
        let frame = |h: Handle| {
            let v = viewport(s, h).ok()?;
            let half = Vec2::new(v.width, v.height) * 0.5;
            Some((h, lwpoly(rect_vertices(v.center.xy() - half, v.center.xy() + half), true)))
        };
        Some(hs.filter_map(frame).collect())
    }
}
