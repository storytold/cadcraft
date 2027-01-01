//! LAYMRG and LAYDEL: merge layers into another layer, and delete a layer together with every
//! object on it (model space, layouts and block definitions). LAYDEL also deletes the block
//! attributes on it.
//!
//! The JSON forms (`laymrg {from, to}`, `laydel {names}`) never prompt. Typed, both pick layers by
//! selecting objects on them (or by Name), then ask for confirmation before changing anything.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadcraft_doc::{Attrib, Drawing, Entity, EntityKind, EntityStore, Handle, NamedMap};
use serde_json::{Value, json};

use super::super::blocks::{object_attribs, object_attribs_mut, referenced_block};
use super::super::{bad, find_command, str_param};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Layers whose names carry `|` belong to an attached xref and are managed by it.
pub(super) fn xref_layer(name: &str) -> bool {
    name.contains('|')
}

fn protected(name: &str) -> bool {
    name == "0" || name.eq_ignore_ascii_case("Defpoints")
}

/// `key` as one name or a list of names.
fn names_param(p: &Value, key: &str) -> Vec<String> {
    match p.get(key) {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).take(10_000).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// Why `name` can't be merged away or deleted (`None`: it can). `delete`: LAYDEL's rules, which
/// also keep the current layer.
fn source_refusal(d: &Drawing, name: &str, delete: bool) -> Option<String> {
    let verb = if delete { "delete" } else { "merge" };
    if protected(name) {
        return Some(format!("Cannot {verb} layer \"{name}\" (layer 0 and Defpoints always stay)."));
    }
    if xref_layer(name) {
        return Some(format!("Cannot {verb} xref-dependent layer \"{name}\"."));
    }
    if delete && d.header.str("CLAYER", "0").eq_ignore_ascii_case(name) {
        return Some(format!("Cannot delete the current layer \"{name}\"."));
    }
    None
}

/// The drawing's spelling of each named layer, checked as sources. Duplicates collapse.
fn resolve_sources(d: &Drawing, cmd: &str, names: &[String], delete: bool) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        // Prefer the exact table name; typed names have historically allowed surrounding spaces.
        let l = d.layer(n).or_else(|| d.layer(n.trim())).ok_or_else(|| bad(cmd, format!("no layer `{n}`")))?;
        if let Some(why) = source_refusal(d, &l.name, delete) {
            return Err(bad(cmd, why));
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&l.name)) {
            out.push(l.name.clone());
        }
    }
    if out.is_empty() {
        return Err(bad(cmd, if delete { "`names` is required" } else { "`from` is required" }));
    }
    Ok(out)
}

/// Every entity store whose objects belong to this drawing: model space, layouts and the block
/// definitions (an attached xref's blocks are left alone; they come from its file).
/// `f` gets each store with objects on the `set` layers and returns how many it changed. With the
/// Block Editor open on the block `edited`, its objects are in model space, so what `f` changes in
/// its entry in the block table, another copy of them, isn't counted.
fn for_each_store(d: &mut Drawing, set: &HashSet<String>, edited: Option<&str>, mut f: impl FnMut(&mut EntityStore) -> usize) -> usize {
    let mut n = f(&mut d.model);
    for layout in &mut d.layouts {
        n += f(&mut layout.entities);
    }
    for (key, block) in d.blocks.iter_mut() {
        // Copy-on-write: only definitions that use the layers are touched.
        if block.xref_path.is_none() && block.entities.iter().any(|e| references_layer(e, set)) {
            let changed = f(&mut std::sync::Arc::make_mut(block).entities);
            if edited != Some(key.as_str()) {
                n += changed;
            }
        }
    }
    n
}

fn references_layer(e: &cadcraft_doc::Entity, set: &HashSet<String>) -> bool {
    set.contains(&e.common.layer.to_ascii_lowercase())
        || object_attribs(e).iter().any(|a| a.props.layer.as_ref().is_some_and(|l| set.contains(&l.to_ascii_lowercase())))
}

/// The proxy objects, wherever they are, with graphics on one of the `set` layers.
fn proxies_on(d: &Drawing, set: &HashSet<String>) -> HashSet<Handle> {
    let drawn_on =
        |e: &Entity| matches!(&e.kind, EntityKind::Unknown(u) if u.graphics.iter().any(|g| set.contains(&g.common.layer.to_ascii_lowercase())));
    let blocks = d.blocks.values().flat_map(|b| b.entities.iter());
    let layouts = d.layouts.iter().flat_map(|l| l.entities.iter());
    d.model.iter().chain(layouts).chain(blocks).filter(|e| drawn_on(e)).map(|e| e.handle).collect()
}

fn on_layers<'a>(store: &'a EntityStore, set: &'a HashSet<String>) -> impl Iterator<Item = Handle> + 'a {
    store.iter().filter(|e| set.contains(&e.common.layer.to_ascii_lowercase())).map(|e| e.handle)
}

/// Tags (lower case) of the attribute definitions on the layers being deleted, for every block
/// under its own name: two blocks' names can differ only in case.
type TagsByBlock = NamedMap<BTreeSet<String>>;

/// Tags (lower case) of the attribute definitions of `entities` on one of the `set` layers. The
/// first definition of a tag is the one that counts, as when it is drawn.
fn tags_on(entities: &EntityStore, set: &HashSet<String>) -> BTreeSet<String> {
    let mut seen = HashSet::new();
    let mut tags = BTreeSet::new();
    for e in entities.iter() {
        if let EntityKind::AttDef(a) = &e.kind {
            let tag = a.tag.to_ascii_lowercase();
            if seen.insert(tag.clone()) && set.contains(&e.common.layer.to_ascii_lowercase()) {
                tags.insert(tag);
            }
        }
    }
    tags
}

/// The attributes defined on one of the `set` layers: an attribute with no layer of its own draws
/// on its definition's.
///
/// `edited` is the block open in the Block Editor. Its entry in the block table has the definition
/// as last saved, with the layer names the editor has now, and the editor's model space has the
/// edited one. A tag counts only if both have it on the layers: the edit may yet be saved under
/// another name (BSAVEAS), which leaves the saved definition to the references there are, and a
/// value once erased is gone.
fn defined_on(d: &Drawing, set: &HashSet<String>, edited: Option<&str>) -> TagsByBlock {
    let mut out = TagsByBlock::default();
    for (key, block) in d.blocks.iter() {
        let mut tags = tags_on(&block.entities, set);
        if edited == Some(key.as_str()) {
            let now = tags_on(&d.model, set);
            tags.retain(|t| now.contains(t));
        }
        out.insert(key.clone(), tags);
    }
    out
}

/// Whether attribute `a` of reference `e` is on one of the `set` layers: its own, or, without one,
/// its definition's (`defined`: [`defined_on`]).
fn attrib_on(e: &Entity, a: &Attrib, set: &HashSet<String>, defined: &TagsByBlock) -> bool {
    match &a.props.layer {
        Some(l) => set.contains(&l.to_ascii_lowercase()),
        // The reference's block is found as `Drawing::block` finds it: by its exact name first.
        None => referenced_block(e).and_then(|b| defined.by_name(&b)).is_some_and(|tags| tags.contains(&a.tag.to_ascii_lowercase())),
    }
}

/// Delete the attributes of `e` on one of the `set` layers and return how many.
fn erase_from(e: &mut Entity, set: &HashSet<String>, defined: &TagsByBlock) -> usize {
    let keep: Vec<bool> = object_attribs(e).iter().map(|a| !attrib_on(e, a, set, defined)).collect();
    let Some(attribs) = object_attribs_mut(e) else { return 0 };
    let before = attribs.len();
    let mut keep = keep.into_iter();
    attribs.retain(|_| keep.next().unwrap_or(true));
    before - attribs.len()
}

/// Delete the attributes on the `set` layers from the references that stay, wherever
/// [`for_each_store`] looks for objects, and return how many. With the Block Editor open on the
/// block `edited`, its objects are in model space, so what is erased from its entry in the block
/// table, another copy of them, isn't counted. Nor is what an object of a block definition loses
/// that its copy in an open REFEDIT lost too. The objects REFSET took out of that edit go back into
/// the block as they are kept there, so they lose theirs as well, uncounted: each has a copy.
fn erase_attribs(d: &mut Drawing, set: &HashSet<String>, defined: &TagsByBlock, edited: Option<&str>) -> usize {
    let holds = |e: &Entity| object_attribs(e).iter().any(|a| attrib_on(e, a, set, defined));
    // Each object changed, with how many attributes it lost.
    let erase = |store: &mut EntityStore| -> Vec<(Handle, usize)> {
        let hs: Vec<Handle> = store.iter().filter(|e| holds(e)).map(|e| e.handle).collect();
        hs.into_iter()
            .map(|h| {
                let mut n = 0;
                store.modify(h, |e| n = erase_from(e, set, defined));
                (h, n)
            })
            .collect()
    };
    // The block object each copy of an open REFEDIT stands for, and what the copies lost.
    let mut copies: HashMap<Handle, Handle> = HashMap::new();
    if let Some(r) = &mut d.refedit {
        copies.extend(r.items.iter().filter_map(|i| Some((i.copy, i.source?))).chain(r.ghosts.iter().copied()));
        for e in &mut r.released {
            erase_from(e, set, defined);
        }
    }
    let mut lost: HashMap<Handle, usize> = HashMap::new();
    let mut n = 0;
    for store in std::iter::once(&mut d.model).chain(d.layouts.iter_mut().map(|l| &mut l.entities)) {
        for (h, erased) in erase(store) {
            n += erased;
            if let Some(source) = copies.get(&h) {
                lost.insert(*source, erased);
            }
        }
    }
    for (key, block) in d.blocks.iter_mut() {
        // Copy-on-write: only definitions that hold such an attribute are touched.
        if block.xref_path.is_none() && block.entities.iter().any(|e| holds(e)) {
            let erased = erase(&mut std::sync::Arc::make_mut(block).entities);
            if edited != Some(key.as_str()) {
                n += erased.into_iter().map(|(h, erased)| erased.saturating_sub(lost.get(&h).copied().unwrap_or(0))).sum::<usize>();
            }
        }
    }
    n
}

/// Drop the removed layers from every layout viewport's frozen list and colour overrides.
pub(super) fn forget_in_viewports(d: &mut Drawing, set: &HashSet<String>) {
    for layout in &mut d.layouts {
        let hs: Vec<Handle> = layout
            .entities
            .iter()
            .filter(|e| match &e.kind {
                EntityKind::Viewport(v) => {
                    v.frozen_layers.iter().any(|l| set.contains(&l.to_ascii_lowercase()))
                        || v.layer_colors.iter().any(|(l, _)| set.contains(&l.to_ascii_lowercase()))
                }
                _ => false,
            })
            .map(|e| e.handle)
            .collect();
        for h in hs {
            layout.entities.modify(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    v.frozen_layers.retain(|l| !set.contains(&l.to_ascii_lowercase()));
                    v.layer_colors.retain(|(l, _)| !set.contains(&l.to_ascii_lowercase()));
                }
            });
        }
    }
}

/// Point every layout viewport's frozen list and colour overrides at a renamed layer.
pub(super) fn rename_in_viewports(d: &mut Drawing, old: &str, new: &str) {
    for layout in &mut d.layouts {
        let hs: Vec<Handle> = layout
            .entities
            .iter()
            .filter(|e| match &e.kind {
                EntityKind::Viewport(v) => {
                    v.frozen_layers.iter().any(|l| l.eq_ignore_ascii_case(old)) || v.layer_colors.iter().any(|(l, _)| l.eq_ignore_ascii_case(old))
                }
                _ => false,
            })
            .map(|e| e.handle)
            .collect();
        for h in hs {
            layout.entities.modify(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    for l in &mut v.frozen_layers {
                        if l.eq_ignore_ascii_case(old) {
                            *l = new.to_string();
                        }
                    }
                    for (l, _) in &mut v.layer_colors {
                        if l.eq_ignore_ascii_case(old) {
                            *l = new.to_string();
                        }
                    }
                }
            });
        }
    }
}

/// Viewport freezes and colour overrides after XREF Bind. `renamed` and `merged` give, by the
/// lower-case old name, the name each of the xref's layers has now. Those in `renamed` kept their
/// own settings, and their entries move to the new name. Those in `merged` went into a layer that
/// was already there (the drawing's own, or one just renamed), which keeps its settings in every
/// viewport: their entries go. An entry already there under a name a renamed layer takes was no
/// layer's: it goes too, so it can't apply to the bound layer. Gives the names of the layers
/// merged into where a viewport showed the two differently.
pub(crate) fn bind_in_viewports(d: &mut Drawing, renamed: &HashMap<String, String>, merged: &HashMap<String, String>) -> BTreeSet<String> {
    let taken: HashSet<String> = renamed.values().map(|n| n.to_ascii_lowercase()).collect();
    // Renames an entry of a layer that kept its settings; false for one that goes.
    let moved = |name: &mut String| {
        let old = name.to_ascii_lowercase();
        match renamed.get(&old) {
            Some(new) => {
                new.clone_into(name);
                true
            }
            None => !merged.contains_key(&old) && !taken.contains(&old),
        }
    };
    let mut differed = BTreeSet::new();
    for layout in &mut d.layouts {
        let mut hs: Vec<Handle> = Vec::new();
        for e in layout.entities.iter() {
            let EntityKind::Viewport(v) = &e.kind else { continue };
            // By the names the renamed layers have now; a merged layer is still under its old one.
            let now = |l: &str| {
                let l = l.to_ascii_lowercase();
                renamed.get(&l).map_or(l, |n| n.to_ascii_lowercase())
            };
            let kept = |l: &str| !taken.contains(&l.to_ascii_lowercase());
            let frozen: HashSet<String> = v.frozen_layers.iter().filter(|l| kept(l)).map(|l| now(l)).collect();
            // A layer listed twice is drawn in its first colour.
            let mut colors = HashMap::new();
            for (l, c) in v.layer_colors.iter().filter(|(l, _)| kept(l)) {
                colors.entry(now(l)).or_insert(*c);
            }
            // Compared while both layers' entries are still there; either may be the only one.
            for (old, new) in merged {
                let own = new.to_ascii_lowercase();
                if frozen.contains(old) != frozen.contains(&own) || colors.get(old) != colors.get(&own) {
                    differed.insert(own);
                }
            }
            let listed = |l: &String| {
                let l = l.to_ascii_lowercase();
                renamed.contains_key(&l) || merged.contains_key(&l) || taken.contains(&l)
            };
            if v.frozen_layers.iter().chain(v.layer_colors.iter().map(|(l, _)| l)).any(listed) {
                hs.push(e.handle);
            }
        }
        for h in hs {
            layout.entities.modify(h, |e| {
                let EntityKind::Viewport(v) = &mut e.kind else { return };
                v.frozen_layers.retain_mut(&moved);
                v.layer_colors.retain_mut(|(name, _)| moved(name));
            });
        }
    }
    // Each once, spelled as the layer is: two of the xref's layers may give its name two ways.
    differed.into_iter().map(|n| d.layer(&n).map_or(n, |l| l.name.clone())).collect()
}

fn lower_set(names: &[String]) -> HashSet<String> {
    names.iter().map(|n| n.to_ascii_lowercase()).collect()
}

/// `laymrg {from: [names] | name, to}`: move every object on the `from` layers to `to`, then
/// delete the `from` layers. Merging away the current layer makes the target current. If a hatch
/// loses its association, the reply includes the warning in `notes`.
pub(super) fn run_laymrg(s: &mut Session, p: &Value) -> Result<Value> {
    let to = str_param(p, "to").ok_or_else(|| bad("laymrg", "`to` is required"))?;
    let d = s.doc()?;
    // A layer merge changes every local definition and deletes table records. REFEDIT also
    // holds snapshots of released objects which a merge cannot rewrite safely.
    if d.refedit.is_some() {
        return Err(bad("laymrg", "finish REFEDIT before merging layers"));
    }
    if let Some(a) = p.get("from").and_then(Value::as_array)
        && (a.len() > 10_000 || a.iter().any(|n| !n.is_string()))
    {
        return Err(bad("laymrg", "`from` must contain at most 10000 layer names"));
    }
    let target = d.layer(to).or_else(|| d.layer(to.trim())).ok_or_else(|| bad("laymrg", format!("no layer `{to}`")))?.name.clone();
    if xref_layer(&target) {
        return Err(bad("laymrg", format!("cannot merge into xref-dependent layer \"{target}\"")));
    }
    let sources = resolve_sources(d, "laymrg", &names_param(p, "from"), false)?;
    if sources.iter().any(|n| n.eq_ignore_ascii_case(&target)) {
        return Err(bad("laymrg", format!("cannot merge layer \"{target}\" into itself")));
    }
    let set = lower_set(&sources);
    let edited = s.state()?.edited_key().map(str::to_string);
    let d = s.doc_mut()?;
    // The objects that change layer, and those whose proxy graphics do, which the hatch check needs.
    let mut changed = proxies_on(d, &set);
    let moved = for_each_store(d, &set, edited.as_deref(), |store| {
        let hs: Vec<Handle> = store.iter().filter(|e| references_layer(e, &set)).map(|e| e.handle).collect();
        for h in &hs {
            store.modify(*h, |e| {
                if set.contains(&e.common.layer.to_ascii_lowercase()) {
                    e.common.layer.clone_from(&target);
                    changed.insert(*h);
                }
                for a in object_attribs_mut(e).into_iter().flatten() {
                    if a.props.layer.as_ref().is_some_and(|l| set.contains(&l.to_ascii_lowercase())) {
                        a.props.layer = Some(target.clone());
                    }
                }
            });
        }
        hs.len()
    });
    forget_in_viewports(d, &set);
    // Proxy graphics drawn on a merged layer move to the target, as its objects do.
    for source in &sources {
        d.rename_proxy_layer(source, &target);
    }
    d.rename_xdata_layers(|n| set.contains(&n.to_ascii_lowercase()).then(|| target.clone()));
    // Check hatch exclusions once everything drawn on a merged layer is on the target.
    let into: HashMap<String, String> = set.iter().map(|l| (l.clone(), target.clone())).collect();
    let notes = crate::cmd::hatch::reconcile_traced_layers(d, &into, &lower_set(std::slice::from_ref(&target)), Some(&changed));
    d.layers.retain(|l| !set.contains(&l.name.to_ascii_lowercase()));
    super::forget_in_copies(d, |l| set.contains(&l.to_ascii_lowercase()));
    let mut msg = format!("Merged {} into \"{target}\": {} moved.", quoted(&sources), plural(moved, "object"));
    if set.contains(&d.header.str("CLAYER", "0").to_ascii_lowercase()) {
        if let Some(l) = d.layer_mut(&target) {
            l.frozen = false;
        }
        d.header.set_str("CLAYER", &target);
        msg.push_str(&format!("\nLayer \"{target}\" is now current."));
    }
    let mut result = json!({ "merged": sources, "into": target, "moved": moved, "message": msg });
    if !notes.is_empty() {
        result["notes"] = json!(notes);
    }
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(result)
}

/// `laydel {names: [...] | name}`: delete the layers, every object on them and the block
/// attributes on them.
pub(super) fn run_laydel(s: &mut Session, p: &Value) -> Result<Value> {
    let mut names = names_param(p, "names");
    names.extend(names_param(p, "name"));
    let sources = resolve_sources(s.doc()?, "laydel", &names, true)?;
    let set = lower_set(&sources);
    // Before the definitions on those layers are deleted.
    let edited = s.state()?.edited_key().map(str::to_string);
    let defined = defined_on(s.doc()?, &set, edited.as_deref());
    let d = s.doc_mut()?;
    let erased = for_each_store(d, &set, edited.as_deref(), |store| {
        let hs: Vec<Handle> = on_layers(store, &set).collect();
        for h in &hs {
            store.remove(*h);
        }
        hs.len()
    });
    let attributes = erase_attribs(d, &set, &defined, edited.as_deref());
    forget_in_viewports(d, &set);
    // A proxy isn't deleted for drawing on a deleted layer (its parts can't be); they fall back
    // to layer 0, the proxy's own layer.
    for source in &sources {
        d.rename_proxy_layer(source, "0");
    }
    d.rename_xdata_layers(|n| set.contains(&n.to_ascii_lowercase()).then(|| "0".to_string()));
    d.layers.retain(|l| !set.contains(&l.name.to_ascii_lowercase()));
    super::forget_in_copies(d, |l| set.contains(&l.to_ascii_lowercase()));
    s.set_selection(Vec::new());
    let more = if attributes > 0 { format!(", plus {}", plural(attributes, "attribute")) } else { String::new() };
    let msg = format!("Deleted {} and {}{more}.", quoted(&sources), plural(erased, "object"));
    Ok(json!({ "deleted": sources, "erased": erased, "erasedAttributes": attributes, "message": msg }))
}

fn quoted(names: &[String]) -> String {
    let list = names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    if names.len() == 1 { format!("layer {list}") } else { format!("layers {list}") }
}

// ---------------- typed: LAYMRG / LAYDEL ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Picking the layers to merge or delete.
    Source,
    SourceName,
    Target,
    TargetName,
    Confirm,
}

/// Keyword-only prompt.
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };
/// A layer name (may contain spaces); numbers are names too.
pub(super) const NAME: Accept = Accept { number: true, ..Accept::TEXT };

/// The LAYMRG and LAYDEL prompt sequence.
pub(super) struct LayerRemove {
    delete: bool,
    stage: Stage,
    sources: Vec<String>,
    target: Option<String>,
}

impl LayerRemove {
    pub(super) fn merge() -> Self {
        LayerRemove { delete: false, stage: Stage::Source, sources: Vec::new(), target: None }
    }
    pub(super) fn delete() -> Self {
        LayerRemove { delete: true, ..LayerRemove::merge() }
    }

    fn id(&self) -> &'static str {
        if self.delete { "laydel" } else { "laymrg" }
    }

    fn add_source(&mut self, s: &mut Session, name: &str) {
        let Some(d) = s.try_doc() else { return };
        let Some(l) = d.layer(name.trim()) else {
            s.echo(format!("Layer \"{}\" not found.", name.trim()));
            return;
        };
        let name = l.name.clone();
        if let Some(why) = source_refusal(d, &name, self.delete) {
            s.echo(why);
            return;
        }
        if !self.sources.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            self.sources.push(name);
        }
        s.echo(format!("Selected layers: {}.", self.sources.join(", ")));
    }

    fn set_target(&mut self, s: &mut Session, name: &str) {
        let Some(d) = s.try_doc() else { return };
        let Some(l) = d.layer(name.trim()) else {
            s.echo(format!("Layer \"{}\" not found.", name.trim()));
            return;
        };
        let name = l.name.clone();
        if xref_layer(&name) {
            s.echo(format!("Cannot merge into xref-dependent layer \"{name}\"."));
        } else if self.sources.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            s.echo(format!("Cannot merge layer \"{name}\" into itself."));
        } else {
            self.target = Some(name);
            self.confirm(s);
        }
    }

    /// Show the warning and ask.
    fn confirm(&mut self, s: &mut Session) {
        s.echo("******** WARNING ********");
        match &self.target {
            Some(t) if !self.delete => s.echo(format!("You are about to merge {} into layer \"{t}\".", quoted(&self.sources))),
            _ => s.echo(format!("You are about to delete {} and every object and block attribute on it from this drawing.", quoted(&self.sources))),
        }
        s.echo("Do you wish to continue?");
        self.stage = Stage::Confirm;
    }

    fn layers_of(s: &Session, hs: &[Handle]) -> Vec<String> {
        let Ok(d) = s.doc() else { return Vec::new() };
        let mut out: Vec<String> = Vec::new();
        for l in hs.iter().filter_map(|h| d.entity(*h)).map(|e| e.common.layer.clone()) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&l)) {
                out.push(l);
            }
        }
        out
    }

    /// Run the JSON body directly: the running command records the single undo step.
    fn apply(&self, s: &mut Session) -> Result<Step> {
        let spec = find_command(self.id()).ok_or_else(|| EngineError::UnknownCommand(self.id().into()))?;
        let p = match &self.target {
            Some(t) if !self.delete => json!({ "from": self.sources, "to": t }),
            _ => json!({ "names": self.sources }),
        };
        let r = (spec.run)(s, &p)?;
        if let Some(m) = r.get("message").and_then(Value::as_str) {
            for l in m.lines() {
                s.echo(l.to_string());
            }
        }
        Ok(Step::Done)
    }
}

impl Interactive for LayerRemove {
    fn name(&self) -> &'static str {
        if self.delete { "LAYDEL" } else { "LAYMRG" }
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Source => {
                let msg = if self.delete { "Select object on layer to delete" } else { "Select object on layer to merge" };
                let kw: &[&str] = if self.sources.is_empty() { &["Name"] } else { &["Name", "Undo"] };
                Prompt::new(msg, Accept::SELECT).kw(kw)
            }
            Stage::SourceName => Prompt::new("Enter layer name", NAME).quoted_names(),
            Stage::Target => Prompt::new("Select object on target layer", Accept::SELECT).kw(&["Name"]),
            Stage::TargetName => Prompt::new("Enter target layer name", NAME).quoted_names(),
            // The question itself is echoed with the warning: "[Yes/No] <No>:" follows it.
            Stage::Confirm => Prompt::new("", KW).kw(&["Yes", "No"]).default("No"),
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // At "Select object" prompts the selection layer hands typed keywords over as text.
        let i = match i {
            Input::Text(t) if matches!(self.stage, Stage::Source | Stage::Target) => match self.prompt(s).match_keyword(&t) {
                Some(k) => Input::Keyword(k),
                None => Input::Text(t),
            },
            other => other,
        };
        match (self.stage, i) {
            (_, Input::Cancel) => return Ok(Step::Cancel),
            (Stage::Source, Input::Pick(hs)) => {
                for l in Self::layers_of(s, &hs) {
                    self.add_source(s, &l);
                }
            }
            (Stage::Source, Input::Keyword(k)) if k == "Name" => self.stage = Stage::SourceName,
            (Stage::Source, Input::Keyword(k)) if k == "Undo" => {
                self.sources.pop();
                s.echo(format!("Selected layers: {}.", self.sources.join(", ")));
            }
            (Stage::Source, Input::Enter) => {
                if self.sources.is_empty() {
                    return Ok(Step::Done);
                }
                if self.delete {
                    self.confirm(s);
                } else {
                    self.stage = Stage::Target;
                }
            }
            (Stage::SourceName, Input::Text(t) | Input::Keyword(t)) => {
                // Layer names never contain commas: a list adds each one.
                for n in t.split(',').map(str::trim).filter(|n| !n.is_empty()).take(1000) {
                    self.add_source(s, n);
                }
                self.stage = Stage::Source;
            }
            (Stage::SourceName, Input::Enter) => self.stage = Stage::Source,
            (Stage::Target, Input::Pick(hs)) => {
                if let Some(l) = Self::layers_of(s, &hs).first() {
                    self.set_target(s, l);
                }
            }
            (Stage::Target, Input::Keyword(k)) if k == "Name" => self.stage = Stage::TargetName,
            (Stage::Target, Input::Enter) => return Ok(Step::Done),
            (Stage::TargetName, Input::Text(t) | Input::Keyword(t)) => {
                self.stage = Stage::Target;
                self.set_target(s, &t);
            }
            (Stage::TargetName, Input::Enter) => self.stage = Stage::Target,
            (Stage::Confirm, Input::Keyword(k)) if k == "Yes" => return self.apply(s),
            (Stage::Confirm, Input::Keyword(_) | Input::Enter) => return Ok(Step::Done),
            (Stage::Confirm, _) => s.echo("Enter Yes or No."),
            (_, Input::Text(_) | Input::Keyword(_)) => s.echo("*Invalid selection*"),
            _ => {}
        }
        Ok(Step::Continue)
    }
}
