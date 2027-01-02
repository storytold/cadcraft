//! LAYWALK: look through a drawing layer by layer.
//!
//! While the command runs the drawing area shows a copy of the drawing with only the chosen layers
//! on ([`Interactive::shown_doc`]). The drawing itself is not touched, so ending the command needs
//! no undo step, and a save or an autosave meanwhile writes the layers as they are. Only Keep, and
//! the JSON form with `layers`, change the layers, as one undo step.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::{Drawing, EntityKind, Layer};
use serde_json::{Value, json};

use super::super::bad;
use super::super::machines::{SelOutcome, SelectPhase};
use super::merge::{self, NAME};
use super::prev_push_keep;
use crate::lisp::builtins::wild_match;
use crate::{EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Most layers the List option prints.
const MAX_LISTED: usize = 500;

/// A layer as LAYWALK lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkLayer {
    pub name: String,
    pub color: Color,
    /// Objects on it in the model, the layouts and the block definitions (0: nothing uses it).
    pub objects: usize,
    /// It is on and thawed in the drawing.
    pub visible: bool,
}

impl WalkLayer {
    /// The name the walk knows it by: without regard to ASCII case, as the drawing looks layers up,
    /// so `Ä` and `ä` are two layers.
    pub fn key(&self) -> String {
        key(&self.name)
    }
}

/// The running LAYWALK, for its window. Layers are named by their keys ([`WalkLayer::key`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LayerWalk {
    /// The drawing's layers by name, ignoring case.
    pub layers: Arc<Vec<WalkLayer>>,
    /// The layers chosen, without the held ones. `None`: none chosen yet, the drawing shows as it is.
    pub chosen: Option<HashSet<String>>,
    /// Layers that stay in view whatever is chosen.
    pub held: HashSet<String>,
    /// The command is waiting for objects whose layers to show.
    pub picking: bool,
}

impl LayerWalk {
    /// Whether the drawing area shows `layer` now.
    pub fn shows(&self, layer: &WalkLayer) -> bool {
        shows(self.chosen.as_ref().filter(|_| !self.picking), &self.held, layer)
    }
}

fn shows(chosen: Option<&HashSet<String>>, held: &HashSet<String>, layer: &WalkLayer) -> bool {
    let k = key(&layer.name);
    chosen.map_or(layer.visible, |c| c.contains(&k) || held.contains(&k))
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// The drawing's layers with how many objects each has.
fn walk_layers(d: &Drawing) -> Vec<WalkLayer> {
    let mut n: HashMap<String, usize> = HashMap::new();
    let mut add = |layer: &str| match n.get_mut(layer) {
        Some(c) => *c += 1,
        None => {
            n.insert(layer.to_string(), 1);
        }
    };
    let ents = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    for e in ents {
        add(&e.common.layer);
        // An attribute can sit on a layer of its own, and so can what a proxy draws.
        super::super::blocks::object_attribs(e).iter().filter_map(|a| a.props.layer.as_ref()).for_each(|l| add(l));
        if let EntityKind::Unknown(u) = &e.kind {
            u.graphics.iter().filter(|g| !g.common.layer.eq_ignore_ascii_case(&e.common.layer)).for_each(|g| add(&g.common.layer));
        }
    }
    let mut by_key: HashMap<String, usize> = HashMap::new();
    for (l, c) in n {
        *by_key.entry(key(&l)).or_default() += c;
    }
    let mut v: Vec<WalkLayer> = d
        .layers
        .iter()
        .map(|l| WalkLayer {
            name: l.name.clone(),
            color: l.color,
            objects: by_key.get(&key(&l.name)).copied().unwrap_or(0),
            visible: l.on && !l.frozen,
        })
        .collect();
    v.sort_by_cached_key(|l| l.name.to_lowercase());
    v
}

/// The layers `names` stand for: each a layer's name (as it is or in quotes, else without the spaces
/// around it), else a pattern (`A-*`), without regard to case. One that matches no layer is refused, so nothing
/// is taken for shown that isn't.
fn resolve<'a>(layers: &[WalkLayer], names: impl IntoIterator<Item = &'a str>) -> std::result::Result<HashSet<String>, String> {
    let keys: HashSet<String> = layers.iter().map(WalkLayer::key).collect();
    let mut out = HashSet::new();
    for given in names.into_iter().filter(|n| !n.trim().is_empty()) {
        // No layer name has a quote in it.
        let given = given.trim().strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(given);
        let n = given.trim();
        if let Some(k) = [given, n].map(key).into_iter().find(|k| keys.contains(k)) {
            out.insert(k);
            continue;
        }
        let pattern = n.to_lowercase();
        let hits: Vec<&String> = keys.iter().filter(|l| wild_match(&l.to_lowercase(), &pattern)).collect();
        if hits.is_empty() {
            return Err(format!("No layer matches \"{n}\"."));
        }
        out.extend(hits.into_iter().cloned());
    }
    if out.is_empty() { Err("Enter a layer name.".into()) } else { Ok(out) }
}

/// Put `keep` on and thawed, and turn the other layers off, the frozen ones too: thawed later, they
/// stay out of view. True when that changes one.
fn set_shown(layers: &mut [Layer], keep: &HashSet<String>) -> bool {
    let mut changed = false;
    for l in layers {
        if keep.contains(&key(&l.name)) {
            changed |= !l.on || l.frozen;
            l.on = true;
            l.frozen = false;
        } else if l.on {
            changed = true;
            l.on = false;
        }
    }
    changed
}

/// Leave only `keep` on in the drawing. A current layer that goes off gives way to the first
/// layer kept, as in LAYISO, so new objects can be seen, and to one that plots if there is one; an
/// xref's layer can't be current. Nothing stays selected, as in LAYOFF: it may be out of view.
fn keep_shown(s: &mut Session, keep: &HashSet<String>) -> Result<Value> {
    let d = s.doc()?;
    let mut layers = d.layers.to_vec();
    let shown = layers.iter().filter(|l| keep.contains(&key(&l.name))).count();
    if !set_shown(&mut layers, keep) {
        // No step is taken, but what is selected may be out of view all the same.
        s.set_selection(Vec::new());
        return Ok(json!({ "shown": shown, "changed": false, "message": "The drawing already shows only these layers." }));
    }
    let current = d.header.str("CLAYER", "0");
    let next = if keep.contains(&key(&current)) {
        None
    } else {
        let mut names: Vec<&Layer> = layers.iter().filter(|l| keep.contains(&key(&l.name)) && !merge::xref_layer(&l.name)).collect();
        names.sort_by_cached_key(|l| (!l.plot, key(&l.name)));
        Some(names.first().map(|l| l.name.clone()))
    };
    let d = s.doc_mut()?;
    prev_push_keep(d);
    for (l, new) in d.layers.iter_mut().zip(&layers) {
        l.on = new.on;
        l.frozen = new.frozen;
    }
    let mut message = format!("{shown} of {} layers stay on.", layers.len());
    match next {
        None => {}
        Some(Some(name)) => {
            d.header.set_str("CLAYER", &name);
            message += &format!(" {name} is now the current layer.");
        }
        Some(None) => message += &format!(" The current layer {current} is off."),
    }
    s.set_selection(Vec::new());
    Ok(json!({ "shown": shown, "changed": true, "message": message }))
}

pub(super) fn run_laywalk(s: &mut Session, p: &Value) -> Result<Value> {
    let layers = walk_layers(s.doc()?);
    let names: Vec<&str> = match p.get("layers") {
        None | Some(Value::Null) => {
            let list: Vec<Value> = layers.iter().map(|l| json!({ "name": l.name, "objects": l.objects, "shown": l.visible })).collect();
            return Ok(json!({ "layers": list }));
        }
        Some(Value::String(t)) => t.split(',').collect(),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().ok_or_else(|| bad("laywalk", "`layers` must be layer names"))).collect::<Result<_>>()?,
        Some(_) => return Err(bad("laywalk", "`layers` must be a layer name or a list of them")),
    };
    let keep = resolve(&layers, names).map_err(|e| bad("laywalk", e))?;
    keep_shown(s, &keep)
}

/// What was worked out for the drawing as it is; the drawing is held, so another one can't be
/// taken for it.
struct Seen {
    doc: Arc<Drawing>,
    layers: Arc<Vec<WalkLayer>>,
    /// The drawing with only the layers of the walk on, until the choice changes.
    shown: Option<Arc<Drawing>>,
}

/// The LAYWALK prompt sequence.
#[derive(Default)]
pub(super) struct Walk {
    chosen: Option<HashSet<String>>,
    held: HashSet<String>,
    picking: Option<SelectPhase>,
    seen: RefCell<Option<Seen>>,
}

impl Walk {
    fn layers(&self, s: &Session) -> Option<Arc<Vec<WalkLayer>>> {
        let doc = &s.state().ok()?.doc;
        let mut seen = self.seen.borrow_mut();
        if let Some(c) = seen.as_ref().filter(|c| Arc::ptr_eq(&c.doc, doc)) {
            return Some(c.layers.clone());
        }
        let layers = Arc::new(walk_layers(doc));
        *seen = Some(Seen { doc: doc.clone(), layers: layers.clone(), shown: None });
        Some(layers)
    }

    /// Show `chosen` (lower-case names) and the held layers. The revision tells the canvas: the
    /// copy it shows next can land where the last one was in memory.
    fn choose(&mut self, s: &mut Session, chosen: Option<HashSet<String>>, held: HashSet<String>) {
        self.chosen = chosen;
        self.held = held;
        if let Some(c) = self.seen.get_mut() {
            c.shown = None;
        }
        if let Ok(st) = s.state_mut() {
            st.revision += 1;
        }
    }

    /// Say what is on show: the one layer chosen with its place in the list, or how many.
    fn report(&self, s: &mut Session) {
        let Some(layers) = self.layers(s) else { return };
        let one = self.chosen.as_ref().filter(|c| c.len() == 1).and_then(|c| layers.iter().position(|l| c.contains(&key(&l.name))));
        let text = match one.and_then(|i| Some((i, layers.get(i)?))) {
            Some((i, l)) => format!("Layer \"{}\": {}, {} of {}.", l.name, merge::plural(l.objects, "object"), i + 1, layers.len()),
            None => {
                let n = layers.iter().filter(|l| shows(self.chosen.as_ref(), &self.held, l)).count();
                format!("Showing {n} of {} layers.", layers.len())
            }
        };
        s.echo(text);
    }

    /// Go to the next (or previous) layer by name, past the held ones and round the ends. It goes
    /// on from the layer on show, also when that one is held now.
    fn step(&mut self, s: &mut Session, back: bool) {
        let Some(layers) = self.layers(s) else { return };
        let names: Vec<String> = layers.iter().map(|l| key(&l.name)).collect();
        let (n, last) = (names.len(), names.len().saturating_sub(1));
        let at = self.chosen.as_ref().filter(|c| c.len() == 1).and_then(|c| names.iter().position(|k| c.contains(k)));
        // With none on show: before the first, or past the last.
        let from = at.unwrap_or(if back { 0 } else { last });
        let mut round = (1..=n).filter_map(|by| {
            let to = if back { from + n - by } else { from + by };
            names.get(to % n)
        });
        match round.find(|k| !self.held.contains(*k)) {
            Some(k) => {
                self.choose(s, Some(HashSet::from([k.clone()])), self.held.clone());
                self.report(s);
            }
            None => s.echo("Every layer is held."),
        }
    }

    /// Hold the chosen layers in view, or let them go when all of them are held already.
    fn hold(&mut self, s: &mut Session) -> Result<()> {
        let none = || EngineError::Other("Show the layers to hold first.".into());
        let chosen = self.chosen.clone().filter(|c| !c.is_empty()).ok_or_else(none)?;
        let mut held = self.held.clone();
        if chosen.iter().all(|k| held.contains(k)) {
            held.retain(|k| !chosen.contains(k));
            s.echo(format!("{} let go.", merge::plural(chosen.len(), "layer")));
        } else {
            held.extend(chosen.iter().cloned());
            s.echo(format!("{} held in view.", merge::plural(chosen.len(), "layer")));
        }
        self.choose(s, Some(chosen), held);
        Ok(())
    }

    fn list(&self, s: &mut Session) {
        let Some(layers) = self.layers(s) else { return };
        for l in layers.iter().take(MAX_LISTED) {
            let mark = if self.held.contains(&key(&l.name)) {
                " (held)"
            } else if shows(self.chosen.as_ref(), &self.held, l) {
                " (shown)"
            } else {
                ""
            };
            s.echo(format!("  {}: {}{mark}", l.name, merge::plural(l.objects, "object")));
        }
        if layers.len() > MAX_LISTED {
            s.echo(format!("  {} more layers.", layers.len() - MAX_LISTED));
        }
    }

    fn pick(&mut self, s: &mut Session, mut phase: SelectPhase, i: &Input) -> Result<()> {
        match phase.feed(s, i)? {
            SelOutcome::More => self.picking = Some(phase),
            SelOutcome::Empty => {}
            SelOutcome::Done(hs) => {
                let d = s.doc()?;
                let chosen: HashSet<String> = hs.iter().filter_map(|h| Some(key(&d.entity(*h)?.common.layer))).collect();
                // The picks only name layers: nothing stays selected.
                s.set_selection(Vec::new());
                if !chosen.is_empty() {
                    self.choose(s, Some(chosen), self.held.clone());
                    self.report(s);
                }
            }
        }
        Ok(())
    }
}

impl Interactive for Walk {
    fn name(&self) -> &'static str {
        "LAYWALK"
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.picking {
            Some(p) => p.prompt(),
            None => Prompt::new("Enter layer names to show", NAME)
                .kw(&["Pick", "Next", "pRevious", "All", "Hold", "List", "Keep", "eXit"])
                .default("eXit")
                .quoted_names(),
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        if let Some(phase) = self.picking.take() {
            self.pick(s, phase, &i)?;
            return Ok(Step::Continue);
        }
        match i {
            Input::Enter => return Ok(Step::Done),
            Input::Keyword(k) => match k.as_str() {
                "Pick" => self.picking = Some(SelectPhase::default()),
                "Next" => self.step(s, false),
                "pRevious" => self.step(s, true),
                "All" => {
                    let all = self.layers(s).map(|l| l.iter().map(|l| key(&l.name)).collect());
                    self.choose(s, all, self.held.clone());
                    self.report(s);
                }
                "Hold" => self.hold(s)?,
                "List" => self.list(s),
                "Keep" => {
                    let mut keep = self.chosen.clone().ok_or_else(|| EngineError::Other("Show the layers to keep first.".into()))?;
                    keep.extend(self.held.iter().cloned());
                    // A layer deleted since it was chosen is not there to keep.
                    let layers = self.layers(s).unwrap_or_default();
                    keep.retain(|k| layers.iter().any(|l| key(&l.name) == *k));
                    if keep.is_empty() {
                        return Err(EngineError::Other("Show the layers to keep first.".into()));
                    }
                    let r = keep_shown(s, &keep)?;
                    if let Some(m) = r.get("message").and_then(Value::as_str) {
                        s.echo(m.to_string());
                    }
                    return Ok(Step::Done);
                }
                _ => return Ok(Step::Done),
            },
            Input::Text(t) => {
                let layers = self.layers(s).unwrap_or_default();
                let chosen = resolve(&layers, t.split(',')).map_err(EngineError::Other)?;
                self.choose(s, Some(chosen), self.held.clone());
                self.report(s);
            }
            _ => {}
        }
        Ok(Step::Continue)
    }

    fn shown_doc(&self, s: &Session) -> Option<Arc<Drawing>> {
        // Objects are picked in the drawing as it is.
        if self.picking.is_some() {
            return None;
        }
        let chosen = self.chosen.as_ref()?;
        self.layers(s)?;
        let mut seen = self.seen.borrow_mut();
        let c = seen.as_mut()?;
        if c.shown.is_none() {
            let mut d = Drawing::clone(&c.doc);
            let show: HashSet<String> = chosen.union(&self.held).cloned().collect();
            for l in d.layers.iter_mut() {
                l.on = show.contains(&key(&l.name));
                l.frozen &= !l.on;
            }
            c.shown = Some(Arc::new(d));
        }
        c.shown.clone()
    }

    fn layer_walk(&self, s: &Session) -> Option<LayerWalk> {
        Some(LayerWalk { layers: self.layers(s)?, chosen: self.chosen.clone(), held: self.held.clone(), picking: self.picking.is_some() })
    }

    fn set_layer_walk(&mut self, s: &mut Session, chosen: Option<HashSet<String>>, held: HashSet<String>) {
        self.choose(s, chosen, held);
    }

    /// A layer a program deleted or renamed leaves the choice, so one made later under its name is
    /// another layer and is not shown or kept unless it is chosen again.
    fn doc_edited(&mut self, s: &mut Session) {
        let Some(layers) = self.layers(s) else { return };
        let keys: HashSet<String> = layers.iter().map(WalkLayer::key).collect();
        let kept = |set: &HashSet<String>| set.iter().filter(|k| keys.contains(*k)).cloned().collect::<HashSet<String>>();
        let chosen = self.chosen.as_ref().map(kept);
        let held = kept(&self.held);
        if chosen.as_ref().map_or(0, HashSet::len) != self.chosen.as_ref().map_or(0, HashSet::len) || held.len() != self.held.len() {
            self.choose(s, chosen, held);
        }
    }
}
