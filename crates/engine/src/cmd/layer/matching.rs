//! Typed LAYMCH: select objects, then an object on the layer they go to (or that layer by Name).
//!
//! The JSON form (`laymch {handles?, layer}`) never prompts.

use serde_json::{Value, json};

use super::super::machines::{SelOutcome, SelectPhase};
use super::merge::xref_layer;
use super::prompts::NAME;
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Picking the objects to move.
    #[default]
    Objects,
    Target,
    TargetName,
}

/// The LAYMCH prompt sequence.
#[derive(Default)]
pub(super) struct LayerMatch {
    stage: Stage,
    sel: SelectPhase,
}

impl LayerMatch {
    /// Move the objects to layer `name`; a name the drawing can't take asks again.
    fn apply(&self, s: &mut Session, name: &str) -> Result<Step> {
        let Some(layer) = s.doc()?.layer(name).map(|l| l.name.clone()) else {
            s.echo(format!("Layer \"{name}\" not found."));
            return Ok(Step::Continue);
        };
        if xref_layer(&layer) {
            s.echo(format!("Cannot move objects to xref-dependent layer \"{layer}\"."));
            return Ok(Step::Continue);
        }
        // The JSON body directly: the running command records the single undo step.
        let handles: Vec<String> = self.sel.picked.iter().map(|h| h.hex()).collect();
        let r = super::run_laymch(s, &json!({ "handles": handles, "layer": layer }))?;
        let n = r.get("changed").and_then(Value::as_u64).unwrap_or_default();
        s.echo(format!("{n} object(s) moved to layer \"{layer}\"."));
        // The objects left out: on locked layers, or outside the working set.
        if let Some(m) = r.get("message").and_then(Value::as_str) {
            s.echo(m.to_string());
        }
        Ok(Self::done(s))
    }

    /// The objects picked at the prompt don't stay selected afterwards.
    fn done(s: &mut Session) -> Step {
        s.set_selection(Vec::new());
        Step::Done
    }
}

impl Interactive for LayerMatch {
    fn name(&self) -> &'static str {
        "LAYMCH"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.stage = Stage::Target;
        }
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Objects => self.sel.prompt(),
            Stage::Target => Prompt::new("Select object on target layer", Accept::SELECT).kw(&["Name"]),
            // It also takes a click on an object, whose layer it then uses.
            Stage::TargetName => {
                let mut p = Prompt::new("Enter target layer name", Accept { point: true, ..NAME }).quoted_names();
                p.picks_one = true;
                p
            }
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.stage, i) {
            (Stage::Objects, i) => match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(_) => self.stage = Stage::Target,
            },
            // A pick at the name prompt answers it too: the picked object's layer.
            (Stage::Target | Stage::TargetName, Input::Pick(hs)) => {
                self.stage = Stage::Target;
                if let Some(l) = hs.iter().find_map(|h| Some(s.doc().ok()?.entity(*h)?.common.layer.clone())) {
                    return self.apply(s, &l);
                }
            }
            // A click in the drawing at the name prompt arrives as a point: the object under it.
            (Stage::TargetName, Input::Point(p)) => match crate::cmd::curves::pick_at(s, p) {
                Some(h) => return self.input(s, Input::Pick(vec![h])),
                None => s.refuse("*Invalid selection*"),
            },
            // At "Select object" prompts the selection layer hands typed keywords over as text.
            (Stage::Target, Input::Text(t) | Input::Keyword(t)) => match self.prompt(s).match_keyword(&t) {
                Some(_) => self.stage = Stage::TargetName,
                None => s.echo("*Invalid selection*"),
            },
            (Stage::Target, Input::Enter) => return Ok(Self::done(s)),
            (Stage::TargetName, Input::Text(t) | Input::Keyword(t)) => {
                self.stage = Stage::Target;
                return self.apply(s, t.trim());
            }
            (Stage::TargetName, Input::Enter) => self.stage = Stage::Target,
            _ => {}
        }
        Ok(Step::Continue)
    }
}
