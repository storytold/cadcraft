//! ATTDISP (attribute display: ATTMODE) and ATTSYNC (block references brought in line with
//! their block's attribute definitions).

use std::collections::BTreeSet;
use std::sync::Arc;

use cadcraft_doc::{Attrib, Block, Entity, EntityKind, Handle, Insert, TagKey};
use serde_json::{Value, json};

use crate::cmd::curves::KW;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::qselect::wildcard;
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn attdisp_spec() -> CommandSpec {
    CommandSpec::new("attdisp", "Attribute Display", run_attdisp)
        .params("{mode: \"normal\" | \"on\" | \"off\"} (sets ATTMODE to 1 / 2 / 0) → {attmode}")
        .interactive(|_| Ok(Box::new(AttdispM)))
        .transparent()
}

/// Returns the View > Attribute Display > Normal, On and Off commands, which set ATTMODE as the matching ATTDISP option does.
pub(super) fn attdisp_menu_specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("attdisp.normal", "Normal", |s, _| set_attmode(s, 1))
            .menu(&["View", "Attribute Display", "Normal"])
            .params("{} (ATTDISP Normal: ATTMODE 1) → {attmode}"),
        CommandSpec::new("attdisp.on", "On", |s, _| set_attmode(s, 2))
            .menu(&["View", "Attribute Display", "On"])
            .params("{} (ATTDISP ON: ATTMODE 2) → {attmode}"),
        CommandSpec::new("attdisp.off", "Off", |s, _| set_attmode(s, 0))
            .menu(&["View", "Attribute Display", "Off"])
            .params("{} (ATTDISP OFF: ATTMODE 0) → {attmode}"),
    ]
}

pub(super) fn attsync_spec() -> CommandSpec {
    CommandSpec::new("attsync", "Synchronize Attributes", run_attsync)
        .menu(&["Modify", "Object", "Attribute", "Synchronize Attributes"])
        .params(
            "{name} or {handle} (a reference of the block), check?: bool (change nothing: only report the conflicts) → {block, references, checked?, conflicts?: [{reference, tags}] (references, by handle, that lose a distinct value because a tag occurs more often than its definitions: matching occurrences are kept in order; attributes whose tag the block doesn't define, or defines as constant, are removed and not listed)}",
        )
        .interactive(|_| Ok(Box::new(AttsyncM::default())))
}

// ---------------- ATTDISP ----------------

/// ATTDISP's keyword for an ATTMODE value.
fn attdisp_keyword(mode: i64) -> &'static str {
    match mode {
        0 => "OFF",
        2 => "ON",
        _ => "Normal",
    }
}

/// ATTMODE for an ATTDISP keyword: Normal shows the visible attributes, ON all, OFF none.
fn attmode(keyword: &str) -> Option<i64> {
    match keyword.trim().to_ascii_lowercase().as_str() {
        "normal" | "n" => Some(1),
        "on" => Some(2),
        "off" => Some(0),
        _ => None,
    }
}

fn set_attmode(s: &mut Session, mode: i64) -> Result<Value> {
    s.doc_mut()?.header.set_i64("ATTMODE", mode);
    Ok(json!({ "attmode": mode }))
}

fn run_attdisp(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = str_param(p, "mode").and_then(attmode).ok_or_else(|| bad("attdisp", "`mode` (\"normal\", \"on\" or \"off\") is required"))?;
    set_attmode(s, mode)
}

struct AttdispM;

impl Interactive for AttdispM {
    fn name(&self) -> &'static str {
        "ATTDISP"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let cur = s.doc().map(|d| d.header.i64("ATTMODE", 1)).unwrap_or(1);
        Prompt::new("Enter attribute visibility setting", KW).kw(&["Normal", "ON", "OFF"]).default(attdisp_keyword(cur))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Keyword(k) | Input::Text(k) => {
                let mode = attmode(&k).ok_or_else(|| EngineError::Other("Invalid option keyword.".into()))?;
                set_attmode(s, mode)?;
                Ok(Step::Done)
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

// ---------------- ATTSYNC ----------------

/// The attributes `ins` gets from the definitions `defs` of its block `blk`: placed, styled and
/// shown as defined, keeping the values of attributes whose tag (any case) is still defined.
/// Properties set on single attributes (layer, colour, …) go back to the definitions', as in AutoCAD.
pub(super) fn synced(blk: &Block, defs: &[&Attrib], ins: &Insert) -> Vec<Attrib> {
    synced_with_fields(blk, defs, ins, |_, _| false)
}

fn synced_with_fields(blk: &Block, defs: &[&Attrib], ins: &Insert, keep_contents: impl Fn(&str, usize) -> bool) -> Vec<Attrib> {
    let m = ins.transform(blk.base.xy());
    // The reference's attributes by tag, gathered once for all the definitions (#1923).
    // DXF fields belong to an occurrence of a tag. Copying the first value to every
    // occurrence would make the writer mistake a sync for an explicit text edit.
    let mut carried = std::collections::BTreeMap::new();
    for a in &ins.attribs {
        let (values, _) = carried.entry(TagKey(&a.tag)).or_insert_with(|| (Vec::new(), 0usize));
        values.push(a);
    }
    #[cfg(test)]
    let mut carried = carried.into_iter().map(|(tag, attrib)| (tests::MeasuredTag(tag), attrib)).collect::<std::collections::BTreeMap<_, _>>();
    defs.iter()
        .map(|ad| {
            let mut k = EntityKind::Text(ad.text.clone());
            k.transform(&m);
            let mut t = if let EntityKind::Text(t) = k { t } else { ad.text.clone() };
            let key = TagKey(&ad.tag);
            #[cfg(test)]
            let key = tests::MeasuredTag(key);
            let mut multiline = ad.multiline.as_ref().map(|ml| ml.transformed(&m));
            if let Some((values, next)) = carried.get_mut(&key) {
                // A new definition without a matching occurrence still inherits the first value.
                let old = values.get(*next).copied().unwrap_or(values[0]);
                t.value.clone_from(&old.text.value);
                // Refresh placement from the definition without turning a field into a literal on save.
                if *next < values.len()
                    && let (Some(src), Some(dst)) = (&old.multiline, &mut multiline)
                    && keep_contents(&old.tag, *next)
                {
                    dst.mtext.contents.clone_from(&src.mtext.contents);
                    dst.read_as.clone_from(&src.read_as);
                }
                *next += 1;
            }
            Attrib {
                tag: ad.tag.clone(),
                text: t,
                invisible: ad.invisible,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline,
                modes: ad.modes.for_reference(),
            }
        })
        .collect()
}

/// The references of `name` among `ents`.
fn references<'a>(d: &cadcraft_doc::Drawing, ents: impl Iterator<Item = &'a Arc<Entity>>, name: &str) -> Vec<Handle> {
    let Some(target) = d.block(name) else { return Vec::new() };
    ents.filter_map(|e| {
        let EntityKind::Insert(i) = &e.kind else { return None };
        (i.block.eq_ignore_ascii_case(name) && std::ptr::eq(d.block(&i.block)?, target)).then_some(e.handle)
    })
    .collect()
}

/// Apply an edit to every reference of block `name` in model space, layouts and other blocks.
/// Returns how many references there were.
pub(super) fn update_reference_entities(d: &mut cadcraft_doc::Drawing, name: &str, mut update: impl FnMut(&mut Entity)) -> usize {
    let mut n = 0;
    let spaces: Vec<cadcraft_doc::Space> =
        std::iter::once(cadcraft_doc::Space::Model).chain(d.layouts.iter().map(|l| cadcraft_doc::Space::Paper(l.name.clone()))).collect();
    for sp in spaces {
        let Some(store) = d.space(&sp) else { continue };
        let hs = references(d, store.iter(), name);
        let Some(store) = d.space_mut(&sp) else { continue };
        for h in hs {
            n += usize::from(store.modify(h, &mut update));
        }
    }
    let nested: Vec<_> = d
        .blocks
        .iter()
        .filter(|(k, _)| k.as_str() != name)
        .filter_map(|(key, b)| {
            let hs = references(d, b.entities.iter(), name);
            (!hs.is_empty()).then(|| (key.clone(), hs))
        })
        .collect();
    for (key, hs) in nested {
        let Some(b) = d.blocks.get_mut(&key) else { continue };
        let b = Arc::make_mut(b);
        for h in hs {
            n += usize::from(b.entities.modify(h, &mut update));
        }
    }
    n
}

/// How many references block `name` has (in model space, layouts and other blocks).
pub(super) fn reference_count(d: &cadcraft_doc::Drawing, name: &str) -> usize {
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
    spaces.chain(d.blocks.iter().filter(|(k, _)| k.as_str() != name).map(|(_, b)| &b.entities)).map(|st| references(d, st.iter(), name).len()).sum()
}

/// Carry values over when references are synced now. With sync deferred, remember the new
/// room-label field while leaving reference attribute names as they were.
pub(super) fn rename_tag(s: &mut Session, name: &str, old: &str, new: &str, sync_now: bool) -> Result<()> {
    let old = old.trim();
    let mut linked = false;
    update_reference_entities(s.doc_mut()?, name, |e| {
        if let Some(area) = super::roomtag::rename_attribute(e, old, new) {
            linked |= area;
        } else if sync_now && let EntityKind::Insert(ins) = &mut e.kind {
            for a in ins.attribs.iter_mut().filter(|a| a.tag.eq_ignore_ascii_case(old)) {
                a.tag = new.to_string();
            }
        }
    });
    if linked && !sync_now {
        s.echo(format!("Room label attribute renamed to {new}. Run ATTSYNC to show its area."));
    }
    Ok(())
}

/// The attribute definitions of `blk` that references carry (constant ones are not).
pub(super) fn attdefs(blk: &Block) -> Vec<&Attrib> {
    blk.entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::AttDef(a) if !a.constant => Some(a),
            _ => None,
        })
        .collect()
}

/// The block and its name in the block table, which its own name can spell in another case.
pub(super) fn entry(s: &Session, name: &str) -> Result<(String, Arc<Block>)> {
    super::block_entry(s.doc()?, name)
        .map(|(key, b)| (key.clone(), b.clone()))
        .ok_or_else(|| EngineError::Other(format!("Block \"{name}\" not found.")))
}

/// Report a tag once if an excess occurrence loses a value absent from the retained occurrences.
fn conflicting_tags(defs: &[&Attrib], ins: &Insert) -> Vec<String> {
    if ins.attribs_by_tag().len() == ins.attribs.len() {
        return Vec::new();
    }
    let mut slots = std::collections::BTreeMap::new();
    for ad in defs {
        let (remaining, _) = slots.entry(TagKey(&ad.tag)).or_insert_with(|| (0usize, BTreeSet::new()));
        *remaining += 1;
    }
    let mut tags = BTreeSet::new();
    for a in &ins.attribs {
        let tag = TagKey(&a.tag);
        if let Some((remaining, kept)) = slots.get_mut(&tag) {
            if *remaining > 0 {
                *remaining -= 1;
                kept.insert(a.text.value.as_str());
            } else if !kept.contains(a.text.value.as_str()) {
                tags.insert(tag);
            }
        }
    }
    defs.iter().filter(|ad| tags.remove(&TagKey(&ad.tag))).map(|ad| ad.tag.clone()).collect()
}

/// The references of block `name` (in model space, layouts and other blocks) that lose values in
/// a sync with `defs`, as `{reference, tags}`: see [`conflicting_tags`]. The key isn't `handle`, which
/// marks what a command returns to act on next (`{last}` in `cadcraft-cli run`).
fn conflicts(d: &cadcraft_doc::Drawing, name: &str, defs: &[&Attrib]) -> Vec<Value> {
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
    spaces
        .chain(d.blocks.iter().filter(|(k, _)| k.as_str() != name).map(|(_, b)| &b.entities))
        .flat_map(|st| references(d, st.iter(), name).into_iter().filter_map(move |h| st.get(h)))
        .filter_map(|e| {
            let EntityKind::Insert(ins) = &e.kind else { return None };
            let tags = conflicting_tags(defs, ins);
            (!tags.is_empty()).then(|| json!({ "reference": e.handle.hex(), "tags": tags }))
        })
        .collect()
}

/// Synchronize every reference of block `name` (in model space, layouts and other blocks).
/// Returns the block's name in the block table, how many references were updated and the
/// [`conflicts`] there were, which are echoed too.
pub(super) fn sync(s: &mut Session, name: &str) -> Result<(String, usize, Vec<Value>)> {
    let (key, blk) = entry(s, name)?;
    let defs = attdefs(&blk);
    super::roomtag::check_sync_tags(s.doc()?, &key, &defs, None, "attsync")?;
    super::roomtag::check_unit_change(s.doc()?, &key, &blk, None, true, "attsync")?;
    let lost = conflicts(s.doc()?, &key, &defs);
    let d = s.doc_mut()?;
    let foreign = Arc::clone(&d.foreign);
    let n = update_reference_entities(d, &key, |e| {
        super::roomtag::prepare_field_sync(e);
        if let EntityKind::Insert(ins) = &mut e.kind {
            ins.attribs = synced_with_fields(&blk, &defs, ins, |tag, nth| {
                !foreign.attrib_contents.is_empty() && foreign.attrib_contents.contains_key(&cadcraft_doc::field::attrib_key(e.handle, tag, nth))
            });
            super::raise_attributes(&e.common, ins, blk.base.z);
            super::roomtag::complete_field_sync(e);
        }
    });
    // The references have new ATTRIBs: names given to the old ones hold no longer (#1660).
    s.state_mut()?.expire_names();
    if !lost.is_empty() {
        s.echo(format!(
            "Excess attributes with distinct values dropped in {} reference{}: {}",
            lost.len(),
            if lost.len() == 1 { "" } else { "s" },
            super::attin::listed(&lost, "; ")
        ));
    }
    Ok((key, n, lost))
}

/// Whether block `name` has attribute definitions.
pub(super) fn has_attdefs(s: &Session, name: &str) -> bool {
    s.doc().ok().and_then(|d| d.block(name)).is_some_and(|b| b.entities.iter().any(|e| matches!(&e.kind, EntityKind::AttDef(a) if !a.constant)))
}

/// The boolean `key`, `default` when absent or null. Anything else is refused: taken as the
/// default, it would run a sync that drops values the caller meant to keep or only check.
pub(super) fn flag(cmd: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, format!("`{key}` must be true or false, not {v}"))),
    }
}

/// What [`sync`] would return for block `name`, changing nothing.
pub(super) fn check_sync(s: &Session, name: &str) -> Result<(String, usize, Vec<Value>)> {
    let (key, blk) = entry(s, name)?;
    let d = s.doc()?;
    let (n, lost) = (reference_count(d, &key), conflicts(d, &key, &attdefs(&blk)));
    Ok((key, n, lost))
}

fn run_attsync(s: &mut Session, p: &Value) -> Result<Value> {
    let check = flag("attsync", p, "check", false)?;
    let name = match str_param(p, "name") {
        Some(n) => n.to_string(),
        None => {
            let h = targets(s, p)?.first().copied().ok_or_else(|| bad("attsync", "`name` (or `handle` of a block reference) is required"))?;
            match s.doc()?.entity(h).map(|e| &e.kind) {
                Some(EntityKind::Insert(i)) => i.block.clone(),
                _ => return Err(bad("attsync", "`handle` is not a block reference")),
            }
        }
    };
    let (mut r, lost) = if check {
        let (block, n, lost) = check_sync(s, &name)?;
        (json!({ "block": block, "references": n, "checked": true }), lost)
    } else {
        let (block, n, lost) = sync(s, &name)?;
        (json!({ "block": block, "references": n }), lost)
    };
    if !lost.is_empty() {
        r["conflicts"] = json!(lost);
    }
    Ok(r)
}

/// Names of the blocks with attribute definitions that match `spec` (comma-separated wildcards).
pub(super) fn blocks_with_attdefs(s: &Session, spec: &str) -> Vec<String> {
    let Ok(d) = s.doc() else { return Vec::new() };
    d.blocks
        .values()
        .filter(|b| !b.anonymous && spec.split(',').any(|p| wildcard(p.trim(), &b.name)) && has_attdefs(s, &b.name))
        .map(|b| b.name.clone())
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Option,
    List,
    Name,
    Select,
    Confirm,
}

#[derive(Default)]
struct AttsyncM {
    stage: Stage,
    /// The stage to return to after `?`.
    back: Stage,
    sel: SelectPhase,
    /// The block picked by Select, waiting for confirmation.
    picked: String,
}

impl AttsyncM {
    /// Sync `name` (when it has attributes) and end; otherwise say why and keep prompting.
    fn finish(&mut self, s: &mut Session, name: &str) -> Result<Step> {
        if s.doc()?.block(name).is_none() {
            return Err(EngineError::Other(format!("Block \"{name}\" not found.")));
        }
        if !has_attdefs(s, name) {
            return Err(EngineError::Other(format!("Block \"{name}\" has no attribute definitions.")));
        }
        let (block, n, _) = sync(s, name)?;
        s.echo(format!("ATTSYNC block {block}: {n} reference{} synchronized.", if n == 1 { "" } else { "s" }));
        Ok(Step::Done)
    }
}

impl Interactive for AttsyncM {
    fn name(&self) -> &'static str {
        "ATTSYNC"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Option => Prompt::new("Enter an option", KW).kw(&["?", "Name", "Select"]).default("Select"),
            Stage::List => Prompt::new("Enter block(s) to list", Accept::TEXT).default("*"),
            Stage::Name => Prompt::new("Enter name of block to sync", Accept::TEXT).kw(&["?"]),
            Stage::Select => Prompt::new("Select a block", Accept::SELECT),
            Stage::Confirm => Prompt::new(format!("ATTSYNC block {}?", self.picked), KW).kw(&["Yes", "No"]).default("Yes"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            Stage::Option => match &i {
                Input::Keyword(k) if k == "?" => {
                    self.back = Stage::Option;
                    self.stage = Stage::List;
                }
                Input::Keyword(k) if k == "Name" => self.stage = Stage::Name,
                Input::Keyword(_) | Input::Enter => {
                    self.sel = SelectPhase::single();
                    self.stage = Stage::Select;
                }
                _ => return Err(EngineError::Other("Invalid option keyword.".into())),
            },
            Stage::List => {
                let spec = match &i {
                    Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                    Input::Text(_) | Input::Enter => "*".to_string(),
                    _ => return Ok(Step::Continue),
                };
                let names = blocks_with_attdefs(s, &spec);
                s.echo(if names.is_empty() {
                    "No blocks with attributes match.".to_string()
                } else {
                    format!("Blocks with attributes: {}", names.join(", "))
                });
                self.stage = self.back;
            }
            Stage::Name => match &i {
                Input::Keyword(k) if k == "?" => {
                    self.back = Stage::Name;
                    self.stage = Stage::List;
                }
                Input::Text(t) if !t.trim().is_empty() => return self.finish(s, t.trim()),
                Input::Enter => return Ok(Step::Done),
                _ => {}
            },
            Stage::Select => match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => {
                    s.set_selection(Vec::new());
                    let block = hs.iter().find_map(|h| match s.doc().ok()?.entity(*h).map(|e| &e.kind) {
                        Some(EntityKind::Insert(ins)) => Some(ins.block.clone()),
                        _ => None,
                    });
                    self.sel = SelectPhase::single();
                    match block {
                        Some(b) if has_attdefs(s, &b) => {
                            self.picked = b;
                            self.stage = Stage::Confirm;
                        }
                        Some(b) => return Err(EngineError::Other(format!("Block \"{b}\" has no attribute definitions."))),
                        None => return Err(EngineError::Other("That object is not a block reference.".into())),
                    }
                }
            },
            Stage::Confirm => match &i {
                Input::Keyword(k) if k == "No" => return Ok(Step::Done),
                Input::Keyword(_) | Input::Enter => {
                    let name = self.picked.clone();
                    return self.finish(s, &name);
                }
                _ => return Err(EngineError::Other("Invalid option keyword.".into())),
            },
        }
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    std::thread_local! {
        static SYNC_CROSS_PROBES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    /// Use the actual tag ordering and count only probes between different fixture sets.
    pub(super) struct MeasuredTag<'a>(pub(super) TagKey<'a>);

    impl MeasuredTag<'_> {
        fn record(&self, other: &Self) {
            let TagKey(left) = self.0;
            let TagKey(right) = other.0;
            let sides = (left.as_bytes().first(), right.as_bytes().first());
            if matches!(sides, (Some(b'A'), Some(b'D')) | (Some(b'D'), Some(b'A'))) {
                SYNC_CROSS_PROBES.with(|count| count.set(count.get().map(|n| n + 1)));
            }
        }
    }

    impl PartialEq for MeasuredTag<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.record(other);
            self.0 == other.0
        }
    }

    impl Eq for MeasuredTag<'_> {}

    impl PartialOrd for MeasuredTag<'_> {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    impl Ord for MeasuredTag<'_> {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            self.record(other);
            self.0.cmp(&other.0)
        }
    }

    #[test]
    fn sync_uses_indexed_cross_set_tag_matching() {
        const N: usize = 512;
        let mut s = Session::new();
        s.execute("attdef", &json!({"tag":"T", "default":"d", "at":[0, 1], "height":1.0})).unwrap();
        s.execute("line", &json!({"points":[[0, 0], [10, 0]]})).unwrap();
        let ids: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("block", &json!({"name":"B", "base":[0, 0], "keep":"delete", "handles":ids})).unwrap();
        let added = s.execute("insert", &json!({"name":"B", "at":[0, 0], "attribs":{"T":"v"}})).unwrap();
        let handle = Handle::parse_hex(added["handle"].as_str().unwrap()).unwrap();
        let doc = s.doc().unwrap();
        let blk = doc.block("B").unwrap();
        let base = (*attdefs(blk)[0]).clone();
        let EntityKind::Insert(mut ins) = doc.entity(handle).unwrap().kind.clone() else { panic!("insert expected") };
        let value = ins.attribs[0].clone();
        let defs: Vec<_> = (0..N).map(|i| Attrib { tag: format!("D{i:05}"), ..base.clone() }).collect();
        let defs: Vec<_> = defs.iter().collect();
        ins.attribs = (0..N).map(|i| Attrib { tag: format!("A{i:05}"), ..value.clone() }).collect();

        SYNC_CROSS_PROBES.with(|count| count.set(Some(0)));
        let result = synced(blk, &defs, &ins);
        let probes = SYNC_CROSS_PROBES.with(|count| count.replace(None).unwrap());
        assert_eq!(result.len(), N);
        assert!(result.iter().all(|a| a.text.value == "d"));
        // No cross-set comparisons means this lookup was bypassed, whereas a scan does N*N.
        assert!((N..N * N / 8).contains(&probes), "expected indexed cross-set work, got {probes}");
    }

    #[test]
    fn attdisp_keywords_map_to_attmode() {
        assert_eq!([attmode("Normal"), attmode("on"), attmode("OFF"), attmode("x")], [Some(1), Some(2), Some(0), None]);
        assert_eq!([attdisp_keyword(0), attdisp_keyword(1), attdisp_keyword(2)], ["OFF", "Normal", "ON"]);
    }
}
