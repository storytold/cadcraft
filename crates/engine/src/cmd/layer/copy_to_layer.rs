//! COPYTOLAYER: copy objects onto another layer, optionally displaced.
//!
//! The JSON form (`copytolayer {handles?, layer, create?, delta? | from?, to?}`) never prompts. The
//! typed form takes the objects, then the destination layer (an object on it, or its name with the
//! Name option, offering to create a name the drawing does not have), then an optional
//! displacement as COPY takes one. The originals are left as they are; the copies get new handles.
//! A new layer starts as a copy of the current layer's settings.

use cadcraft_geom::{Mat3, Vec2};
use serde_json::{Value, json};

use super::super::curves::pick_at;
use super::super::machines::{SelOutcome, SelectPhase};
use super::super::modify::{say_skipped, skipped_json, transform_entities_quiet};
use super::super::point_req;
use super::merge::xref_layer;
use super::prompts::NAME;
use super::{bad, bool_or, str_param, targets, valid_name};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn run_copytolayer(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let given_name = str_param(p, "layer").filter(|n| !n.trim().is_empty()).ok_or_else(|| bad("copytolayer", "`layer` is required"))?;
    let create = bool_or(p, "create", true);
    // No displacement at all copies in place; one that is given but unreadable is an error, not zero.
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let delta = if given("delta") {
        point_req("copytolayer", p, "delta")?
    } else if given("from") || given("to") {
        point_req("copytolayer", p, "to")? - point_req("copytolayer", p, "from")?
    } else {
        Vec2::new(0.0, 0.0)
    };
    if hs.is_empty() {
        return Err(bad("copytolayer", "select objects"));
    }
    let d = s.doc()?;
    // A layer is named as the drawing stores it, spaces included: only a name the drawing lacks
    // is trimmed, as the one to make.
    let name = if d.layer(given_name).is_some() { given_name } else { given_name.trim() };
    let layer = match d.layer(name) {
        Some(l) if xref_layer(&l.name) => return Err(bad("copytolayer", format!("cannot copy objects to xref-dependent layer `{}`", l.name))),
        Some(l) => l.name.clone(),
        None if !create => return Err(bad("copytolayer", format!("no layer `{name}`"))),
        None if !valid_name(name) || xref_layer(name) => return Err(bad("copytolayer", "invalid layer name")),
        None => name.to_string(),
    };
    // Nothing the copy can make: refuse before a layer is created.
    if !hs.iter().any(|h| d.entity(*h).is_some_and(|e| e.kind.transforms())) {
        return Err(bad("copytolayer", "none of the objects can be copied"));
    }
    let new_layer = d.layer(&layer).is_none();
    if new_layer {
        let cur = d.header.str("CLAYER", "0");
        let mut l = d.layer(&cur).cloned().unwrap_or_else(|| cadcraft_doc::Layer::new(&layer));
        l.name = layer.clone();
        l.description = String::new();
        s.doc_mut()?.layers.push(l);
    }
    say_skipped(s, &hs);
    let copies = transform_entities_quiet(s, &hs, &Mat3::translate(delta), true)?;
    let d = s.doc_mut()?;
    for h in &copies {
        d.modify_entity(*h, |e| e.common.layer = layer.clone())?;
    }
    let hidden = d.layer(&layer).is_some_and(|l| !l.on || l.frozen);
    Ok(json!({
        "handles": copies.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "layer": layer,
        "created": new_layer,
        "hidden": hidden,
        "skipped": skipped_json(s, &hs),
    }))
}

/// The names, in lower case, of the layers that stand before the layer `name` in the table.
fn layers_before(d: &cadcraft_doc::Drawing, name: &str) -> Vec<String> {
    let at = d.layers.position_by_name(name).unwrap_or(0);
    d.layers.iter().take(at).map(|l| l.name.to_ascii_lowercase()).collect()
}

/// Whether the layer now called `name` has a layer before it that was not before the layer chosen
/// under that name (`before`, from [`layers_before`]).
fn replaced(d: &cadcraft_doc::Drawing, name: &str, before: &[String]) -> bool {
    let before: std::collections::HashSet<&str> = before.iter().map(String::as_str).collect();
    layers_before(d, name).iter().any(|n| !before.contains(n.as_str()))
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Objects,
    Target,
    TargetName,
    /// "Layer … does not exist. Create it?" for this name.
    Create(String),
    Base,
    Displacement,
    Second(Vec2),
}

/// The COPYTOLAYER prompt sequence.
pub(super) struct CopyToLayer {
    stage: Stage,
    sel: SelectPhase,
    layer: String,
    /// Whether the user agreed to make `layer`: a layer that was there when it was chosen and is gone
    /// when the copy is made is not made again.
    may_create: bool,
    /// The layers that stood before the chosen existing layer when it was chosen (see `replaced`).
    before: Option<Vec<String>>,
}

impl Default for CopyToLayer {
    fn default() -> Self {
        CopyToLayer { stage: Stage::Objects, sel: SelectPhase::default(), layer: String::new(), may_create: false, before: None }
    }
}

impl CopyToLayer {
    /// Copy with `delta` and end.
    fn finish(&self, s: &mut Session, delta: Vec2) -> Result<Step> {
        let handles: Vec<String> = self.sel.picked.iter().map(|h| h.hex()).collect();
        // A destination that was there when it was chosen and is gone now is refused here, and so is
        // a name whose trimmed form is another layer: the copy call would otherwise look for the
        // trimmed name and land on that other layer.
        let d = s.doc()?;
        let swapped = self.layer.trim() != self.layer && d.layer(self.layer.trim()).is_some();
        if d.layer(&self.layer).is_none() && (!self.may_create || swapped) {
            s.set_selection(Vec::new());
            s.echo(format!("no layer `{}`", self.layer));
            return Ok(Step::Done);
        }
        // Layers have no identity apart from their name, so this is a check that catches the common
        // case, not every one. The layers that stood before the chosen one stand for it: a layer made
        // under its old name after it was renamed has a layer before it that was not there when it
        // was chosen. Layers that went away, and layers added after it, do not change which layer it
        // is. A rename of an earlier layer is refused too (safe), and an earlier layer renamed into
        // the chosen name while the chosen layer is renamed away is not caught.
        if self.before.as_ref().is_some_and(|before| replaced(d, &self.layer, before)) {
            s.set_selection(Vec::new());
            s.echo(format!("Layer \"{}\" is no longer the layer that was chosen; nothing was copied.", self.layer));
            return Ok(Step::Done);
        }
        let r = run_copytolayer(s, &json!({ "handles": handles, "layer": self.layer, "create": self.may_create, "delta": [delta.x, delta.y] }));
        s.set_selection(Vec::new());
        match r {
            Ok(r) => {
                let n = r.get("handles").and_then(Value::as_array).map_or(0, Vec::len);
                s.echo(format!("{n} object(s) copied to layer \"{}\".", self.layer));
                if r.get("hidden").and_then(Value::as_bool) == Some(true) {
                    s.echo(format!("Layer \"{}\" is off or frozen, so the copies are not shown.", self.layer));
                }
            }
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }

    /// The destination is the layer `name`: ask about creating it when the drawing lacks it.
    fn target(&mut self, s: &mut Session, name: &str) -> Result<()> {
        let d = s.doc()?;
        match d.layer(name).map(|l| l.name.clone()) {
            Some(l) if xref_layer(&l) => {
                s.echo(format!("Cannot copy objects to xref-dependent layer \"{l}\"."));
                self.stage = Stage::Target;
            }
            Some(l) => {
                self.before = Some(layers_before(d, &l));
                self.layer = l;
                self.may_create = false;
                self.stage = Stage::Base;
            }
            None if !valid_name(name) || xref_layer(name) => {
                s.echo(format!("Invalid layer name \"{}\".", name.chars().take(60).collect::<String>()));
                self.stage = Stage::Target;
            }
            None => self.stage = Stage::Create(name.to_string()),
        }
        Ok(())
    }
}

fn yes_no(prompt: &Prompt, i: &Input) -> Option<bool> {
    match i {
        Input::Enter => Some(true),
        Input::Text(t) | Input::Keyword(t) => prompt.match_keyword(t).map(|k| k == "Yes"),
        _ => None,
    }
}

impl Interactive for CopyToLayer {
    fn name(&self) -> &'static str {
        "COPYTOLAYER"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.stage = Stage::Target;
        }
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.stage {
            Stage::Objects => self.sel.prompt(),
            Stage::Target => Prompt::new("Select object on destination layer", Accept::SELECT).kw(&["Name"]),
            Stage::TargetName => {
                let mut p = Prompt::new("Enter destination layer name", Accept { point: true, ..NAME });
                p.picks_one = true;
                p
            }
            Stage::Create(name) => {
                Prompt::new(format!("Layer \"{name}\" does not exist. Create it?"), Accept::TEXT).kw(&["Yes", "No"]).default("Yes")
            }
            Stage::Base => Prompt::new("Specify base point", Accept::POINT).kw(&["Displacement", "Exit"]).default("Exit"),
            Stage::Displacement => Prompt::new("Specify displacement", Accept::POINT),
            Stage::Second(base) => Prompt::new("Specify second point or <use first point as displacement>", Accept::POINT).base(*base),
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.stage.clone(), i) {
            (Stage::Objects, i) => match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(_) => self.stage = Stage::Target,
            },
            // An object on the destination layer, or a click on one at the name prompt.
            (Stage::Target | Stage::TargetName, Input::Pick(hs)) => {
                if let Some(l) = hs.iter().find_map(|h| Some(s.doc().ok()?.entity(*h)?.common.layer.clone())) {
                    self.target(s, &l)?;
                }
            }
            (Stage::TargetName, Input::Point(p)) => match pick_at(s, p) {
                Some(h) => return self.input(s, Input::Pick(vec![h])),
                None => s.echo("*Invalid selection*"),
            },
            (Stage::Target, Input::Text(t) | Input::Keyword(t)) => match self.prompt(s).match_keyword(&t) {
                Some(_) => self.stage = Stage::TargetName,
                None => s.echo("*Invalid selection*"),
            },
            (Stage::Target, Input::Enter) => {
                s.set_selection(Vec::new());
                return Ok(Step::Done);
            }
            (Stage::TargetName, Input::Text(t) | Input::Keyword(t)) => {
                let name = t.trim().to_string();
                self.target(s, &name)?;
            }
            (Stage::TargetName, Input::Enter) => self.stage = Stage::Target,
            (Stage::Create(name), i) => match yes_no(&self.prompt(s), &i) {
                Some(true) => {
                    self.layer = name;
                    self.before = None;
                    self.may_create = true;
                    self.stage = Stage::Base;
                }
                Some(false) => self.stage = Stage::TargetName,
                None => {}
            },
            (Stage::Base, Input::Enter) => return self.finish(s, Vec2::new(0.0, 0.0)),
            (Stage::Base, Input::Point(p)) => self.stage = Stage::Second(p),
            (Stage::Base, Input::Text(t) | Input::Keyword(t)) => match self.prompt(s).match_keyword(&t).as_deref() {
                Some("Exit") => return self.finish(s, Vec2::new(0.0, 0.0)),
                Some(_) => self.stage = Stage::Displacement,
                None => s.echo("*Invalid option*"),
            },
            (Stage::Displacement, Input::Point(p)) => return self.finish(s, p),
            (Stage::Second(base), Input::Point(p)) => return self.finish(s, p - base),
            (Stage::Second(base), Input::Enter) => return self.finish(s, base),
            _ => {}
        }
        Ok(Step::Continue)
    }
}
