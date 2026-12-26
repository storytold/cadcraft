//! PLAN: a plan view of a UCS. The view turns so that the UCS's X axis lies along the screen's
//! X: the current UCS, a saved one, or World. The current UCS itself does not change.
//!
//! It turns what DVIEW TWist turns: the Model tab's view (a view change, in the view history), or
//! the active layout viewport's (an undoable edit of the viewport; a locked one is refused). On a
//! layout with no active viewport it is not available. The centre and height of the view stay. A
//! UCS tilted out of the XY plane, or turned over (Z down), has no plan view here yet.

use serde_json::{Value, json};

use super::super::ucs::list;
use super::super::{CommandSpec, bad, str_param};
use super::dview;
use crate::ucs::{UcsFrame, named};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("plan", "Plan View", run_plan)
            .params(
                "{option?: current|ucs|world (default current, or ucs when `name` is given), name?: a saved UCS (ucs)} → {twist} (the view \
                 twist in degrees). Turns the Model tab's view, or the active layout viewport's (an undoable edit), so that the UCS's X \
                 axis is level; the UCS does not change. Not in Paper space.",
            )
            .noundo()
            .interactive(|s| start(s, Stage::Option)),
        CommandSpec::new("plan.current", "Current UCS", |s, _| run_plan(s, &json!({ "option": "current" })))
            .menu(&["View", "3D Views", "Plan View", "Current UCS"])
            .params("{} (as `plan` current)")
            .noundo(),
        CommandSpec::new("plan.world", "World UCS", |s, _| run_plan(s, &json!({ "option": "world" })))
            .menu(&["View", "3D Views", "Plan View", "World UCS"])
            .params("{} (as `plan` world)")
            .noundo(),
        CommandSpec::new("plan.named", "Named UCS", |s, p| run_plan(s, &json!({ "option": "ucs", "name": p.get("name") })))
            .menu(&["View", "3D Views", "Plan View", "Named UCS"])
            .params("{name} (a saved UCS, as `plan` ucs)")
            .noundo()
            .interactive(|s| start(s, Stage::Name)),
    ]
}

/// The interactive PLAN from `stage`; refused as it starts where there is no view to turn.
fn start(s: &Session, stage: Stage) -> Result<Box<dyn Interactive>> {
    dview::target(s)?;
    Ok(Box::new(PlanM { stage }))
}

/// A saved UCS's frame.
fn saved(s: &Session, name: &str) -> Result<UcsFrame> {
    let (frame, name) = named(s.doc()?, name).ok_or_else(|| EngineError::Other(format!("Cannot find UCS \"{}\".", name.trim())))?;
    if !frame.is_planar() {
        return Err(EngineError::Other(format!("UCS \"{name}\" is tilted out of the XY plane or turned over: its plan view is not available yet.")));
    }
    Ok(frame)
}

/// The current UCS, if CADCraft can look straight down on it.
fn current(s: &Session) -> Result<UcsFrame> {
    let frame = s.ucs();
    if !frame.is_planar() {
        return Err(EngineError::Other("The current UCS is tilted out of the XY plane or turned over: its plan view is not available yet.".into()));
    }
    Ok(frame)
}

/// Turn the view so that `frame`'s X axis lies along the screen's X.
fn show(s: &mut Session, frame: UcsFrame) -> Result<Value> {
    let target = dview::target(s)?;
    let before = dview::snapshot(s)?;
    // The drawing appears turned by the twist, so the UCS's own turn is taken back.
    dview::set_twist(s, target, -frame.rotation())?;
    if let dview::Target::Viewport(h) = target {
        dview::record_viewport_edit(s, before, h, "Plan")?;
    }
    Ok(json!({ "twist": s.state()?.view().twist.to_degrees() }))
}

/// `PLAN` as JSON.
fn run_plan(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty());
    let option = str_param(p, "option").unwrap_or(if name.is_some() { "ucs" } else { "current" });
    let frame = match option.trim().to_ascii_lowercase().as_str() {
        "current" | "c" => current(s)?,
        "ucs" | "u" => saved(s, name.ok_or_else(|| bad("plan", "`name` (a saved UCS) is required"))?)?,
        "world" | "w" => UcsFrame::WORLD,
        _ => return Err(bad("plan", "unknown option (current, ucs or world)")),
    };
    show(s, frame)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Option,
    Name,
}

/// PLAN, interactive.
struct PlanM {
    stage: Stage,
}

impl Interactive for PlanM {
    fn name(&self) -> &'static str {
        "PLAN"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Option => Prompt::new("Enter an option", Accept::TEXT).kw(&["Current", "Ucs", "World"]).default("Current"),
            Stage::Name => Prompt::new("Enter name of UCS", Accept::TEXT).kw(&["?"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let frame = match (self.stage, i) {
            (Stage::Option, Input::Enter) => current(s)?,
            (Stage::Option, Input::Keyword(k)) => match k.as_str() {
                "Current" => current(s)?,
                "World" => UcsFrame::WORLD,
                _ => {
                    self.stage = Stage::Name;
                    return Ok(Step::Continue);
                }
            },
            (Stage::Name, Input::Keyword(_)) => {
                let l = list(s, "*");
                s.echo(l);
                return Ok(Step::Continue);
            }
            (Stage::Name, Input::Text(t)) => saved(s, &t)?,
            (Stage::Name, Input::Enter) => return Ok(Step::Done),
            _ => return Err(EngineError::Other("Invalid option keyword.".into())),
        };
        show(s, frame)?;
        Ok(Step::Done)
    }
}
