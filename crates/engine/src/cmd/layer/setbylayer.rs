//! SETBYLAYER: give objects back their layer's colour, linetype, lineweight, transparency and
//! plot style.
//!
//! The JSON form (`setbylayer {handles?, properties?, byBlock?, includeBlocks?}`) never prompts.
//! The typed form asks "Change ByBlock to ByLayer?" and "Include blocks?" once the objects are
//! chosen, and takes a Settings option for the property list while it asks for objects.
//!
//! Objects on locked layers are left alone and counted. "Include blocks" also reaches the objects
//! inside the definitions of the selected block references (and of the blocks nested in them),
//! which every reference to those blocks then shows; a walk that stops at the block limit reports
//! itself as partial (`truncated`). Materials are not modelled by CADCraft, so
//! `material` is refused instead of being accepted and ignored.

use std::collections::HashSet;

use cadcraft_color::Color;
use cadcraft_doc::{Common, Entity, EntityKind, Handle, Lineweight, Transparency};
use serde_json::{Value, json};

use super::super::machines::{SelOutcome, SelectPhase};
use super::{bad, bool_or, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// The properties SETBYLAYER can reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Props {
    color: bool,
    linetype: bool,
    lineweight: bool,
    transparency: bool,
    plot_style: bool,
}

impl Props {
    const ALL: Props = Props { color: true, linetype: true, lineweight: true, transparency: true, plot_style: true };

    /// The `properties` parameter: a non-empty list of names (a repeated name counts once).
    fn from_json(p: &Value) -> Result<Props> {
        let Some(v) = p.get("properties").filter(|v| !v.is_null()) else { return Ok(Props::ALL) };
        let list = v.as_array().ok_or_else(|| bad("setbylayer", "`properties` must be an array of property names"))?;
        if list.is_empty() || list.len() > 16 {
            return Err(bad("setbylayer", "`properties` must name at least one property (at most 16 entries)"));
        }
        let mut out = Props { color: false, linetype: false, lineweight: false, transparency: false, plot_style: false };
        for name in list {
            let name = name.as_str().ok_or_else(|| bad("setbylayer", "`properties` must be an array of property names"))?;
            match name.to_ascii_lowercase().as_str() {
                "color" | "colour" => out.color = true,
                "linetype" => out.linetype = true,
                "lineweight" => out.lineweight = true,
                "transparency" => out.transparency = true,
                "plotstyle" => out.plot_style = true,
                "material" => return Err(bad("setbylayer", "materials are not supported yet")),
                other => {
                    let shown: String = other.chars().take(40).collect();
                    return Err(bad("setbylayer", format!("unknown property `{shown}` (color, linetype, lineweight, transparency, plotStyle)")));
                }
            }
        }
        Ok(out)
    }

    fn names(&self) -> Vec<&'static str> {
        [
            (self.color, "color"),
            (self.linetype, "linetype"),
            (self.lineweight, "lineweight"),
            (self.transparency, "transparency"),
            (self.plot_style, "plotStyle"),
        ]
        .into_iter()
        .filter_map(|(on, n)| on.then_some(n))
        .collect()
    }
}

fn is(value: &str, word: &str) -> bool {
    value.eq_ignore_ascii_case(word)
}

/// Set the chosen properties of `c` to ByLayer (a ByBlock one only when `by_block`); whether
/// anything changed.
fn reset(c: &mut Common, props: Props, by_block: bool) -> bool {
    let mut changed = false;
    if props.color && c.color != Color::ByLayer && (by_block || c.color != Color::ByBlock) {
        c.color = Color::ByLayer;
        changed = true;
    }
    if props.linetype && !is(&c.linetype, "ByLayer") && (by_block || !is(&c.linetype, "ByBlock")) {
        c.linetype = "ByLayer".into();
        changed = true;
    }
    if props.lineweight && c.lineweight != Lineweight::ByLayer && (by_block || c.lineweight != Lineweight::ByBlock) {
        c.lineweight = Lineweight::ByLayer;
        changed = true;
    }
    if props.transparency && c.transparency != Transparency::ByLayer && (by_block || c.transparency != Transparency::ByBlock) {
        c.transparency = Transparency::ByLayer;
        changed = true;
    }
    if props.plot_style && !is(&c.plot_style, "ByLayer") && (by_block || !is(&c.plot_style, "ByBlock")) {
        c.plot_style = "ByLayer".into();
        changed = true;
    }
    changed
}

/// An attribute's own colour, linetype and lineweight override its definition's; an override that
/// is not ByLayer goes back to ByLayer like the same property of an object does.
fn reset_attribs(attribs: &mut [cadcraft_doc::Attrib], props: Props, by_block: bool) -> bool {
    let mut changed = false;
    for a in attribs {
        if props.color
            && let Some(c) = a.props.color.as_mut()
            && *c != Color::ByLayer
            && (by_block || *c != Color::ByBlock)
        {
            *c = Color::ByLayer;
            changed = true;
        }
        if props.linetype
            && let Some(t) = a.props.linetype.as_mut()
            && !is(t, "ByLayer")
            && (by_block || !is(t, "ByBlock"))
        {
            *t = "ByLayer".into();
            changed = true;
        }
        if props.lineweight
            && let Some(w) = a.props.lineweight.as_mut()
            && *w != Lineweight::ByLayer
            && (by_block || *w != Lineweight::ByBlock)
        {
            *w = Lineweight::ByLayer;
            changed = true;
        }
    }
    changed
}

/// [`reset`] for an object, plus the own properties of the attributes of a block reference.
fn reset_entity(e: &mut Entity, props: Props, by_block: bool) -> bool {
    let mut changed = reset(&mut e.common, props, by_block);
    if let EntityKind::Insert(i) = &mut e.kind {
        changed |= reset_attribs(&mut i.attribs, props, by_block);
    }
    changed
}

fn would_change(e: &Entity, props: Props, by_block: bool) -> bool {
    reset_entity(&mut e.clone(), props, by_block)
}

/// Most block definitions one run walks: a nesting loop or a pathological drawing stops here. A
/// run that stops here says so (`truncated`), since the definitions past it keep their overrides.
const MAX_BLOCKS: usize = 100_000;

pub(super) fn run_setbylayer(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let props = Props::from_json(p)?;
    let by_block = bool_or(p, "byBlock", true);
    let include_blocks = bool_or(p, "includeBlocks", true);
    if hs.is_empty() {
        return Err(bad("setbylayer", "select objects"));
    }

    // Decide everything on the drawing as it is, then change it: a rejected call touches nothing.
    let d = s.doc()?;
    let on_locked = |c: &Common| d.layer(&c.layer).is_some_and(|l| l.locked);
    let mut change: Vec<Handle> = Vec::new();
    let mut locked: Vec<Handle> = Vec::new();
    let mut blocks: Vec<String> = Vec::new();
    // Definitions already queued, by the definition's own name: `B` and `b` can be two blocks, and
    // two spellings of one name are one.
    let mut seen_blocks: HashSet<String> = HashSet::new();
    // While a reference is edited in place only the working set is open to change; the block
    // definitions are written back by REFCLOSE, so they are never written here.
    let editing = d.refedit.as_ref();
    let mut outside: Vec<Handle> = Vec::new();
    let mut blocks_left = 0usize;
    let mut found = 0usize;
    for h in &hs {
        let Some(e) = d.entity(*h) else { continue };
        found += 1;
        if editing.is_some_and(|r| !r.is_working(*h)) {
            outside.push(*h);
            continue;
        }
        if on_locked(&e.common) {
            locked.push(*h);
            continue;
        }
        if would_change(e, props, by_block) {
            change.push(*h);
        }
        if let (true, EntityKind::Insert(i)) = (include_blocks, &e.kind)
            && let Some(b) = d.block(&i.block)
            && seen_blocks.insert(b.name.clone())
        {
            if editing.is_some() {
                blocks_left += 1;
            } else {
                blocks.push(b.name.clone());
            }
        }
    }
    if found == 0 {
        return Err(bad("setbylayer", "none of the handles names an object"));
    }
    // The blocks to change: the referenced ones and, breadth first, the ones nested in them.
    let mut inner: Vec<(String, Vec<Handle>)> = Vec::new();
    let mut inner_locked = 0usize;
    let mut next = 0;
    while next < blocks.len() && next < MAX_BLOCKS {
        let name = blocks[next].clone();
        next += 1;
        // An xref's objects belong to another file.
        let Some(b) = d.block(&name).filter(|b| b.xref_path.is_none()) else { continue };
        let mut hit = Vec::new();
        for e in b.entities.iter() {
            if on_locked(&e.common) {
                inner_locked += 1;
                continue;
            }
            if would_change(e, props, by_block) {
                hit.push(e.handle);
            }
            if let EntityKind::Insert(i) = &e.kind
                && let Some(nested) = d.block(&i.block)
                && seen_blocks.insert(nested.name.clone())
            {
                blocks.push(nested.name.clone());
            }
        }
        if !hit.is_empty() {
            // The definition's own spelling: a reference may spell the name in another case.
            inner.push((b.name.clone(), hit));
        }
    }
    // Definitions still queued when the walk stopped are not changed: the run is partial. This is
    // apart from `blocksLeft`, which counts the definitions REFEDIT keeps out on purpose.
    // An xref definition is never walked, so one still queued does not make the run partial.
    let truncated = blocks[next..].iter().any(|n| d.block(n).is_some_and(|b| b.xref_path.is_none()));

    let mut in_blocks = 0usize;
    // Nothing to change leaves the drawing, and the Undo history, untouched.
    if !change.is_empty() || !inner.is_empty() {
        let d = s.doc_mut()?;
        for h in &change {
            d.modify_entity(*h, |e| {
                reset_entity(e, props, by_block);
            })?;
        }
        for (name, hit) in &inner {
            if let Some(b) = d.blocks.get_mut(name) {
                let b = std::sync::Arc::make_mut(b);
                for h in hit {
                    if b.entities.modify(*h, |e| {
                        reset_entity(e, props, by_block);
                    }) {
                        in_blocks += 1;
                    }
                }
            }
        }
    }
    let skipped = locked.len() + inner_locked;
    Ok(json!({
        "changed": change.len(),
        "changedInBlocks": in_blocks,
        "locked": locked.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "lockedInBlocks": inner_locked,
        "outside": outside.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "blocksLeft": blocks_left,
        "truncated": truncated,
        "properties": props.names(),
        "message": message(change.len() + in_blocks, skipped, outside.len(), blocks_left, truncated.then_some(MAX_BLOCKS)),
    }))
}

/// The run's summary; `stopped_at` is the block limit when the walk stopped there.
fn message(changed: usize, locked: usize, outside: usize, blocks_left: usize, stopped_at: Option<usize>) -> String {
    let mut m = format!("{changed} object(s) set to ByLayer.");
    if outside > 0 {
        m.push_str(&format!(" {outside} object(s) were not in the working set and were left as they are."));
    }
    if blocks_left > 0 {
        m.push_str(" Block definitions are not changed while a reference is edited in place.");
    }
    if let Some(limit) = stopped_at {
        m.push_str(&format!(
            " Only partly done: the walk stopped after {limit} block definitions, and the nested blocks past them were not changed."
        ));
    }
    if locked > 0 {
        m.push_str(&format!(" {locked} object(s) on locked layers were left as they are."));
    }
    m
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Objects,
    /// Settings: toggle properties until Enter.
    Settings,
    ByBlock,
    Blocks,
}

/// The SETBYLAYER prompt sequence.
pub(super) struct SetByLayer {
    stage: Stage,
    sel: SelectPhase,
    props: Props,
    by_block: bool,
    /// The REFEDIT in force when the objects were picked (its [`RefEdit::instance`]; `None` outside
    /// one). The run is bound to that edit, not to its reference: a REFEDIT closed and started
    /// again on the same reference is a new working set. If an edit starts or ends before the run
    /// is confirmed, the picked objects were chosen under other rules, so nothing is changed.
    edit: Option<u64>,
}

impl Default for SetByLayer {
    fn default() -> Self {
        SetByLayer { stage: Stage::Objects, sel: SelectPhase::default(), props: Props::ALL, by_block: true, edit: None }
    }
}

/// The instance of the REFEDIT in progress, if one is active.
fn active_edit(s: &Session) -> Option<u64> {
    s.doc().ok().and_then(|d| d.refedit.as_ref().map(|r| r.instance))
}

const TOGGLES: &[&str] = &["Color", "Linetype", "LWeight", "Transparency", "Plotstyle"];

impl SetByLayer {
    fn toggle(&mut self, s: &mut Session, word: &str) {
        let p = Prompt::new("", Accept::TEXT).kw(TOGGLES);
        let Some(k) = p.match_keyword(word) else {
            s.echo("*Invalid option*");
            return;
        };
        let (flag, label) = match k.as_str() {
            "Color" => (&mut self.props.color, "Color"),
            "Linetype" => (&mut self.props.linetype, "Linetype"),
            "LWeight" => (&mut self.props.lineweight, "Lineweight"),
            "Transparency" => (&mut self.props.transparency, "Transparency"),
            _ => (&mut self.props.plot_style, "Plot style"),
        };
        *flag = !*flag;
        let state = if *flag { "will" } else { "will not" };
        s.echo(format!("{label} {state} be set to ByLayer."));
    }

    fn finish(&self, s: &mut Session, include_blocks: bool) -> Result<Step> {
        // REFCLOSE (or REFEDIT) can run while this waits for Include blocks, from the JSON form.
        // A run picked under one edit never writes after that edit has ended, or under another one.
        if active_edit(s) != self.edit {
            s.set_selection(Vec::new());
            s.echo("A REFEDIT started or ended while this run was waiting for input; nothing was changed.");
            return Ok(Step::Done);
        }
        if self.props.names().is_empty() {
            s.set_selection(Vec::new());
            s.echo("Every property is switched off in Settings; nothing was changed.");
            return Ok(Step::Done);
        }
        let handles: Vec<String> = self.sel.picked.iter().map(|h| h.hex()).collect();
        let r = run_setbylayer(
            s,
            &json!({ "handles": handles, "properties": self.props.names(), "byBlock": self.by_block, "includeBlocks": include_blocks }),
        );
        s.set_selection(Vec::new());
        match r {
            Ok(r) => {
                if let Some(m) = r.get("message").and_then(Value::as_str) {
                    s.echo(m.to_string());
                }
            }
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }
}

fn yes_no(prompt: &Prompt, i: &Input) -> Option<bool> {
    match i {
        Input::Enter => Some(true),
        Input::Text(t) | Input::Keyword(t) => match prompt.match_keyword(t)?.as_str() {
            "Yes" => Some(true),
            _ => Some(false),
        },
        _ => None,
    }
}

impl Interactive for SetByLayer {
    fn name(&self) -> &'static str {
        "SETBYLAYER"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.stage = Stage::ByBlock;
            self.edit = active_edit(s);
        }
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Objects => {
                let p = self.sel.prompt();
                if self.sel.removing { p } else { p.kw(&["Settings"]) }
            }
            Stage::Settings => Prompt::new("Property to switch", Accept::TEXT).kw(TOGGLES).default("done"),
            Stage::ByBlock => Prompt::new("Change ByBlock to ByLayer?", Accept::TEXT).kw(&["Yes", "No"]).default("Yes"),
            Stage::Blocks => Prompt::new("Include blocks? (Yes: every instance of a changed block shows the change, selected or not)", Accept::TEXT)
                .kw(&["Yes", "No"])
                .default("Yes"),
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            Stage::Objects => {
                if let Input::Text(t) | Input::Keyword(t) = &i
                    && !self.sel.removing
                    && self.prompt(s).match_keyword(t).is_some()
                {
                    self.stage = Stage::Settings;
                    return Ok(Step::Continue);
                }
                match self.sel.feed(s, &i)? {
                    SelOutcome::More => {}
                    SelOutcome::Empty => return Ok(Step::Done),
                    SelOutcome::Done(_) => {
                        self.stage = Stage::ByBlock;
                        self.edit = active_edit(s);
                    }
                }
            }
            Stage::Settings => match i {
                Input::Enter => self.stage = Stage::Objects,
                Input::Text(t) | Input::Keyword(t) if t.eq_ignore_ascii_case("done") => self.stage = Stage::Objects,
                Input::Text(t) | Input::Keyword(t) => self.toggle(s, &t),
                _ => {}
            },
            Stage::ByBlock => {
                if let Some(v) = yes_no(&self.prompt(s), &i) {
                    self.by_block = v;
                    self.stage = Stage::Blocks;
                }
            }
            Stage::Blocks => {
                if let Some(v) = yes_no(&self.prompt(s), &i) {
                    return self.finish(s, v);
                }
            }
        }
        Ok(Step::Continue)
    }
}
