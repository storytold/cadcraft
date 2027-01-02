//! Layers: LAYER (programmatic sub-ids, -LAYER prompts), layer tools (LAYMCUR, LAYISO, LAYOFF, LAYFRZ…).

mod copy_to_layer;
mod invert;
mod matching;
mod prompts;
mod setbylayer;
mod state_prompts;
pub(crate) mod walk;

use std::collections::BTreeMap;

use cadcraft_color::Color;
use cadcraft_doc::{EntityKind, Layer, Lineweight};
use serde_json::{Value, json};

use super::blocks::xref::load::{Sym, rename_refs};
use super::machines::SelectRun;
use super::{CommandSpec, bad, bool_or, ok, str_param, targets};

use crate::{EngineError, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("layer.invertothers", "Invert Other Layer States", invert::run)
            .params("{name, property: on|frozen|locked} → {changed, currentLayerSkipped}; current layer is not frozen"),
        CommandSpec::new("layer", "Layers", run_list)
            .menu(&["Format", "Layers"])
            .alias(&["la", "layers", "-layer"])
            .params("{} → layers, states (typed -LAYER: option prompts)")
            .interactive(|_| Ok(Box::new(prompts::LayerM::default()))),
        CommandSpec::new("layer.new", "New Layer", run_new).params("{name, color?, linetype?, lineweight? (mm), current?: bool}"),
        CommandSpec::new("layer.set", "Set Layer Properties", run_set)
            .params("{name, on?, frozen?, locked?, plot? (never true for Defpoints), color?, linetype?, lineweight?, transparency?, description?, newVpFreeze?, plotStyle? (named plot style), newName?}"),
        CommandSpec::new("layer.current", "Make Current", run_current)
            .menu(&["Format", "Layer Tools", "Make Current"])
            .alias(&["clayer"])
            .params("{name}"),
        CommandSpec::new("layer.delete", "Delete Layer", run_delete).params("{name}"),
        CommandSpec::new("laymcur", "Make Object's Layer Current", run_laymcur)
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::single("laymcur", "LAYMCUR", "Select an object on the layer to be made current")))),
        CommandSpec::new("laymch", "Layer Match", run_laymch)
            .menu(&["Format", "Layer Tools", "Layer Match"])
            .params("{handles?, layer}")
            .interactive(|_| Ok(Box::new(matching::LayerMatch::default()))),
        CommandSpec::new("copytolayer", "Copy Objects to New Layer", copy_to_layer::run_copytolayer)
            .alias(&["-copytolayer"])
            .menu(&["Format", "Layer Tools", "Copy Objects to New Layer"])
            .params("{handles?, layer, create?: bool (default true: a layer the drawing lacks is made from the current layer's settings), delta?: [dx,dy] | from?, to?: [x,y]} → {handles, layer, created, hidden (the layer is off or frozen), skipped}")
            .interactive(|_| Ok(Box::new(copy_to_layer::CopyToLayer::default()))),
        CommandSpec::new("laycur", "Change to Current Layer", run_laycur)
            .menu(&["Format", "Layer Tools", "Change to Current Layer"])
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::new("laycur", "LAYCUR")))),
        CommandSpec::new("setbylayer", "Change to ByLayer", setbylayer::run_setbylayer)
            .menu(&["Modify", "Change to ByLayer"])
            .params("{handles?, properties?: [color, linetype, lineweight, transparency, plotStyle] (default all), byBlock?: bool (default true: ByBlock values too), includeBlocks?: bool (default true: the definitions of selected block references too; changing a shared definition also changes every instance of it, including instances that were not selected)}")
            .interactive(|_| Ok(Box::new(setbylayer::SetByLayer::default()))),
        CommandSpec::new("layiso", "Isolate Layer", run_layiso)
            .menu(&["Format", "Layer Tools", "Isolate Layer"])
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::new("layiso", "LAYISO")))),
        CommandSpec::new("layuniso", "Unisolate Layer", run_layuniso).menu(&["Format", "Layer Tools", "Unisolate Layer"]),
        CommandSpec::new("laywalk", "Browse Layers...", walk::run_laywalk)
            .alias(&["-laywalk"])
            .menu(&["Format", "Layer Tools", "Browse Layers..."])
            .params("{layers?: name, pattern such as A-*, or a list of them (these stay on, the other layers go off; without it nothing changes)} → {shown, changed} or {layers: [{name, objects, shown}]}")
            .interactive(|_| Ok(Box::new(walk::Walk::default()))),
        CommandSpec::new("layfrz", "Freeze Layer", |s, p| set_obj_layers(s, p, |l| l.frozen = true))
            .menu(&["Format", "Layer Tools", "Freeze Layer"])
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::single("layfrz", "LAYFRZ", "Select an object on the layer to be frozen")))),
        CommandSpec::new("layoff", "Layer Off", |s, p| set_obj_layers(s, p, |l| l.on = false))
            .menu(&["Format", "Layer Tools", "Layer Off"])
            .params("{handles?}")
            // Layer Off stays active until Enter or Esc, as in AutoCAD (#1418): one object per
            // pick and the prompt comes straight back.
            .interactive(|_| Ok(Box::new(SelectRun::repeat("layoff", "LAYOFF", "Select an object on the layer to be turned off")))),
        CommandSpec::new("laylck", "Lock Layer", |s, p| set_obj_layers(s, p, |l| l.locked = true))
            .menu(&["Format", "Layer Tools", "Lock Layer"])
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::single("laylck", "LAYLCK", "Select an object on the layer to be locked")))),
        CommandSpec::new("layulk", "Unlock Layer", |s, p| set_obj_layers(s, p, |l| l.locked = false))
            .menu(&["Format", "Layer Tools", "Unlock Layer"])
            .params("{handles?}")
            .interactive(|_| Ok(Box::new(SelectRun::single("layulk", "LAYULK", "Select an object on the layer to be unlocked")))),
        CommandSpec::new("layon", "Turn All Layers On", |s, _| all_layers(s, |l| l.on = true)),
        CommandSpec::new("laythw", "Thaw All Layers", |s, _| all_layers(s, |l| l.frozen = false)),
        CommandSpec::new("layerp", "Previous Layer", run_layerp)
            .menu(&["Format", "Layer Tools", "Previous Layer"])
            .params("{} → {message, linetypesKept?: {count, layers (the first few)}: layers whose saved linetype the drawing no longer has}"),
        CommandSpec::new("layerstate.save", "Save Layer State", run_state_save)
            .menu(&["Format", "Layer States Manager..."])
            .params("{name, mask? (properties restoring sets: 1 on, 2 frozen, 4 locked, 8 plot, 16 new viewport freeze, 32 color, 64 linetype, 128 lineweight, 256 plot style, 1024 transparency; default all)}"),
        CommandSpec::new("layerstate.restore", "Restore Layer State", run_state_restore)
            .params("{name} → {message, linetypesKept: {count, layers (the first few)}} when the drawing no longer has a saved linetype, else null"),
        CommandSpec::new("layerstate.list", "List Layer States", run_state_list).params("{} → states").noundo(),
        CommandSpec::new("layerstate.delete", "Delete Layer State", run_state_delete).params("{name}"),
        CommandSpec::new("layerstate.rename", "Rename Layer State", run_state_rename).params("{from, to}"),
        CommandSpec::new("laymrg", "Layer Merge", merge::run_laymrg)
            .menu(&["Format", "Layer Tools", "Layer Merge"])
            .params("{from: [names], to} (moves the objects to `to`, then deletes the source layers) → {merged, into, moved, message, notes? (warnings for hatches that lost their links)}")
            .interactive(|_| Ok(Box::new(merge::LayerRemove::merge()))),
        CommandSpec::new("laydel", "Layer Delete", merge::run_laydel)
            .menu(&["Format", "Layer Tools", "Layer Delete"])
            .params("{names: [...]} (deletes the layers, every object on them and the block attributes on them) → {deleted, erased, erasedAttributes, message}")
            .interactive(|_| Ok(Box::new(merge::LayerRemove::delete()))),
    ]
}

fn layer_json(l: &Layer, current: bool) -> Value {
    json!({
        "name": l.name, "on": l.on, "frozen": l.frozen, "locked": l.locked, "plot": l.plot,
        "color": l.color.name(), "colorRgb": l.color.resolve(Color::Index(7), Color::Index(7)).hex(),
        "linetype": l.linetype, "lineweight": l.lineweight.name(), "transparency": l.transparency,
        "description": l.description, "current": current, "newVpFreeze": l.vp_freeze_new, "plotStyle": l.plot_style,
    })
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let cur = d.header.str("CLAYER", "0");
    let used = used_layers(d);
    let layers: Vec<Value> = d
        .layers
        .iter()
        .map(|l| {
            let mut v = layer_json(l, l.name.eq_ignore_ascii_case(&cur));
            if let Some(o) = v.as_object_mut() {
                o.insert("used".into(), json!(used.contains(&l.name.to_ascii_lowercase())));
            }
            v
        })
        .collect();
    Ok(json!({ "layers": layers, "states": d.layer_states.iter().map(|st| st.name.clone()).collect::<Vec<_>>() }))
}

/// Lower-case names of layers that have objects on them (model, layouts and block definitions),
/// or that proxy graphics draw on: AutoCAD keeps those too.
pub fn used_layers(d: &cadcraft_doc::Drawing) -> std::collections::HashSet<String> {
    let mut set = object_layers(d);
    set.extend(d.xdata_layers());
    set
}

/// [`used_layers`] without the ones only XDATA names.
fn object_layers(d: &cadcraft_doc::Drawing) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let ents = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    for e in ents.take(5_000_000) {
        note_layers(e, &mut set);
    }
    set
}

/// The layers `e` needs: its own, those of its block attributes, which can each have another, and
/// those its proxy graphics draw on.
fn layers_of(e: &cadcraft_doc::Entity) -> impl Iterator<Item = &str> {
    let attribs = super::blocks::object_attribs(e).iter().filter_map(|a| a.props.layer.as_deref());
    let graphics = if let EntityKind::Unknown(u) = &e.kind { u.graphics.as_slice() } else { &[] };
    std::iter::once(e.common.layer.as_str()).chain(attribs).chain(graphics.iter().map(|g| g.common.layer.as_str()))
}

/// The name a user knows block `b` by: a changed dynamic block has that of its definition. `None`
/// for a block the program made, such as an array's, which can't be opened.
fn known_name(d: &cadcraft_doc::Drawing, b: &cadcraft_doc::Block) -> Option<String> {
    let named = !b.anonymous && !b.name.starts_with('*');
    if named { Some(b.name.clone()) } else { super::blocks::bedit::dynamic_definition(d, &b.name) }
}

/// Whether one of `objects` is on the layer, or has an object on it in a block the program made.
fn hold<'a>(
    d: &'a cadcraft_doc::Drawing,
    objects: impl Iterator<Item = &'a std::sync::Arc<cadcraft_doc::Entity>>,
    on_it: impl Fn(&cadcraft_doc::Entity) -> bool,
) -> bool {
    use super::blocks::purge::{array_blocks, object_blocks};
    let mut inside: Vec<String> = Vec::new();
    for e in objects {
        if on_it(e) {
            return true;
        }
        inside.extend(object_blocks(e));
    }
    // Each block is walked once, so this ends, cycles included.
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = inside.pop() {
        let Some(b) = d.block(&name) else { continue };
        if !seen.insert(std::ptr::from_ref(b)) || known_name(d, b).is_some() {
            continue;
        }
        if b.entities.iter().any(|e| on_it(e)) {
            return true;
        }
        inside.extend(b.entities.iter().flat_map(|e| object_blocks(e)));
        inside.extend(array_blocks(b));
    }
    false
}

/// Why the layer `name`, which has objects on it or is named by XDATA, can't be deleted. Objects
/// that are only in block definitions can't be picked in the drawing, so the blocks are named
/// (#5655).
fn in_use(d: &cadcraft_doc::Drawing, name: &str) -> String {
    let on_it = |e: &cadcraft_doc::Entity| layers_of(e).any(|l| l.eq_ignore_ascii_case(name));
    // The Block Editor keeps the drawing's model space in a block of its own.
    let outside = d.blocks.get(crate::blockedit::OUTSIDE).map(|b| &b.entities);
    let spaces = [&d.model].into_iter().chain(outside).chain(d.layouts.iter().map(|l| &l.entities));
    if hold(d, spaces.flat_map(|es| es.iter()), on_it) {
        return "it has objects on it".into();
    }
    const NAMED: usize = 3;
    let blocks: std::collections::BTreeSet<String> =
        d.blocks.values().filter_map(|b| known_name(d, b).filter(|_| hold(d, b.entities.iter(), on_it))).collect();
    let mut names = blocks.iter().take(NAMED).map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    match blocks.len() {
        0 if !object_layers(d).contains(&name.to_ascii_lowercase()) => "it is named by xdata".into(),
        // Left by an erased array, for example, until PURGE.
        0 => "a block that nothing uses has objects on it".into(),
        1 => format!("block {names} has objects on it"),
        n => {
            if n > NAMED {
                names += &format!(" and {} more", n - NAMED);
            }
            format!("blocks {names} have objects on it")
        }
    }
}

/// Add the lower-case names of the layers `e` draws on to `set`.
fn note_layers(e: &cadcraft_doc::Entity, set: &mut std::collections::HashSet<String>) {
    for layer in layers_of(e) {
        let layer = layer.to_ascii_lowercase();
        if !set.contains(&layer) {
            set.insert(layer);
        }
    }
}

/// Of the layers a copy added after the first `before`, take out each one that only XDATA names
/// and that spells an earlier layer with letters of another case. `coming` are the objects about
/// to be added. [`respell_xdata_layers`] gives their references the earlier name once the objects
/// are in.
pub(crate) fn drop_xdata_respellings(d: &mut cadcraft_doc::Drawing, before: usize, coming: &[cadcraft_doc::Entity]) {
    // Nothing is scanned unless a name is spelled twice. Past the scan's limit a layer that
    // objects are on could look unused, so all stay.
    let mut seen = std::collections::HashSet::new();
    let twice = d.layers.iter().enumerate().any(|(i, l)| !seen.insert(cadcraft_doc::name_key(&l.name)) && i >= before);
    if !twice || !super::blocks::purge::scan_reads_everything(d) {
        return;
    }
    let mut on = object_layers(d);
    for e in coming {
        note_layers(e, &mut on);
    }
    let mut keys: std::collections::HashSet<String> = d.layers.iter().take(before).map(|l| cadcraft_doc::name_key(&l.name)).collect();
    let mut at = 0;
    d.layers.retain(|l| {
        at += 1;
        at <= before || keys.insert(cadcraft_doc::name_key(&l.name)) || on.contains(&l.name.to_ascii_lowercase())
    });
}

/// Where no layer is spelled like one of the XDATA layer names `names` (ASCII case aside) but one
/// differs from it only in the case of other letters, give the references that layer's name: a
/// saved file takes the two for one, and PURGE, rename and delete then find it. Call it once the
/// objects carrying `names` are in the drawing.
pub(crate) fn respell_xdata_layers<'a>(d: &mut cadcraft_doc::Drawing, names: impl IntoIterator<Item = &'a str>) {
    respell_with(d, &mut LayerKeys::default(), names);
}

/// [`respell_xdata_layers`] asking `keys` (which must know the layers of `d`) instead of scanning
/// the layer table for each name.
fn respell_with<'a>(d: &mut cadcraft_doc::Drawing, keys: &mut LayerKeys, names: impl IntoIterator<Item = &'a str>) {
    // Each name once.
    let names: std::collections::HashSet<&str> = names.into_iter().collect();
    let to: std::collections::HashMap<String, String> = names
        .into_iter()
        .filter(|n| d.layer(n).is_none())
        .filter_map(|n| Some((n.to_ascii_lowercase(), keys.colliding(d, n)?.to_string())))
        .collect();
    if !to.is_empty() {
        d.rename_xdata_layers(|n| to.get(&n.to_ascii_lowercase()).cloned());
    }
}

/// The layers of a drawing by [`cadcraft_doc::name_key`], for asking many names whether a layer
/// has them without a scan of the whole table for each (which a name no layer has costs, as
/// `colliding` falls back to one). Built when first asked, so an operation that asks for no
/// missing name pays nothing; it must not be kept past a change to the layer table other than
/// through [`LayerKeys::note`].
#[derive(Default)]
pub(crate) struct LayerKeys(Option<std::collections::HashMap<String, String>>);

impl LayerKeys {
    /// The first layer of `d` (in table order) that has the name `name` or differs from it only in
    /// the case of letters: the layer a new one by that name would collide with.
    pub(crate) fn colliding<'a>(&'a mut self, d: &cadcraft_doc::Drawing, name: &str) -> Option<&'a str> {
        let keys = self.0.get_or_insert_with(|| {
            let mut keys = std::collections::HashMap::new();
            for l in d.layers.iter() {
                keys.entry(cadcraft_doc::name_key(&l.name)).or_insert_with(|| l.name.clone());
            }
            keys
        });
        keys.get(&cadcraft_doc::name_key(name)).map(String::as_str)
    }

    /// Record that the layer `name` was added to the table.
    fn note(&mut self, name: &str) {
        if let Some(keys) = &mut self.0 {
            keys.entry(cadcraft_doc::name_key(name)).or_insert_with(|| name.to_string());
        }
    }
}

/// Whether `xdata` names a layer that the drawing doesn't have and that can't be made.
pub(crate) fn gone_xdata_layer(d: &cadcraft_doc::Drawing, xdata: &[cadcraft_doc::RawTag]) -> bool {
    cadcraft_doc::xdata_layer_names(xdata).any(|n| !can_make(n) && d.layer(n).is_none())
}

/// Whether a layer can be made for the XDATA layer name `name`.
pub(crate) fn can_make(name: &str) -> bool {
    valid_name(name) && name.trim() == name
}

/// Make the layers `xdata` names that the drawing lacks, as the layer an object is put on is made:
/// a command that writes XDATA must not leave it naming a layer the file won't hold. Call it once
/// the object is in the drawing: a name spelled otherwise than its layer is respelled, unless the
/// object already carried it (`had`).
pub(crate) fn ensure_xdata_layers(d: &mut cadcraft_doc::Drawing, xdata: &[cadcraft_doc::RawTag], had: &[cadcraft_doc::RawTag]) {
    let mut keys = LayerKeys::default();
    for name in cadcraft_doc::xdata_layer_names(xdata).filter(|n| can_make(n)) {
        make_xdata_layer(d, &mut keys, name);
    }
    let had: std::collections::HashSet<&str> = cadcraft_doc::xdata_layer_names(had).collect();
    respell_with(d, &mut keys, cadcraft_doc::xdata_layer_names(xdata).filter(|n| !had.contains(n)));
}

/// Make the layer `name`, unless the drawing has it, possibly spelled with letters of another case:
/// a file takes `Étage` and `étage` for one name, so a second layer is never made beside it.
fn make_xdata_layer(d: &mut cadcraft_doc::Drawing, keys: &mut LayerKeys, name: &str) {
    if keys.colliding(d, name).is_none() {
        d.layers.push(Layer::new(name));
        keys.note(name);
    }
}

/// Make the layers that XDATA anywhere in `d` names and `d` lacks, in the spelling written (the
/// first of two spellings of one name, in name order, makes the layer), and give every reference
/// the name of the layer it then finds ([`respell_xdata_layers`]). No layer is made for a name no
/// layer can have.
pub(crate) fn ensure_drawing_xdata_layers(d: &mut cadcraft_doc::Drawing) {
    let names = d.xdata_layer_spellings();
    let mut keys = LayerKeys::default();
    for name in names.iter().filter(|n| can_make(n)) {
        make_xdata_layer(d, &mut keys, name);
    }
    respell_with(d, &mut keys, names.iter().map(String::as_str));
}

/// Give the XDATA layer references of an object that is coming back (OOPS, `entdel`) which name a
/// layer of a detached xref that the drawing no longer has the layer 0, as detaching gives it to
/// the objects still in the drawing. No such layer can be made again: `|` is not allowed in a
/// layer's name. A drawing that has the layer again (UNDO of the detach) keeps the reference, also
/// when it spells the layer with letters of another case (the later respelling gives it the layer's
/// name). `keys` answers the case question (an ASCII-case lookup that misses then costs one hash
/// lookup, not a scan of the layer table): share one across the objects of a batch, as long as the
/// layer table does not change between them.
pub(crate) fn free_detached_xdata_layers(d: &cadcraft_doc::Drawing, keys: &mut LayerKeys, xdata: &mut [cadcraft_doc::RawTag]) {
    for name in cadcraft_doc::xdata_layer_names_mut(xdata) {
        if name.contains('|') && d.layer(name).is_none() && keys.colliding(d, name).is_none() {
            *name = "0".to_string();
        }
    }
}

/// [`ensure_xdata_layers`] for what a file kept for the objects `handles` that are coming back
/// (an attribute's XDATA, say): a purge while they were gone took a layer only that named.
pub(crate) fn ensure_kept_xdata_layers(d: &mut cadcraft_doc::Drawing, handles: &std::collections::HashSet<cadcraft_doc::Handle>) {
    if handles.is_empty() {
        return;
    }
    let names: std::collections::BTreeSet<String> = d.kept_xdata(handles).flat_map(cadcraft_doc::xdata_layer_names).map(str::to_string).collect();
    let mut keys = LayerKeys::default();
    for name in names.iter().filter(|n| can_make(n)) {
        make_xdata_layer(d, &mut keys, name);
    }
    respell_with(d, &mut keys, names.iter().map(String::as_str));
}

/// The first layer name in the XDATA `xdata` that the drawing lacks and no layer can be made for:
/// not a layer name (an empty one included), or a layer the drawing has in letters of another case.
/// A name the object already carries (`had`, as a file can hold one) is let be. `keys` answers the
/// case question: share one across the objects of a command.
pub(crate) fn unusable_xdata_layer<'a>(
    d: &cadcraft_doc::Drawing,
    keys: &mut LayerKeys,
    xdata: &'a [cadcraft_doc::RawTag],
    had: &[cadcraft_doc::RawTag],
) -> Option<&'a str> {
    // Not through `xdata_layer_names`, which leaves an empty name out.
    xdata
        .iter()
        .filter(|t| t.code == 1003)
        .map(|t| t.value.as_str())
        .find(|n| d.layer(n).is_none() && (!can_make(n) || keys.colliding(d, n).is_some()) && !had.iter().any(|h| h.code == 1003 && h.value == *n))
}

pub(super) fn parse_lw(v: &Value) -> Option<Lineweight> {
    if let Some(f) = v.as_f64() {
        return Some(Lineweight::Mm100((f * 100.0).round().clamp(0.0, 211.0) as u16));
    }
    match v.as_str()?.to_ascii_lowercase().as_str() {
        "bylayer" => Some(Lineweight::ByLayer),
        "byblock" => Some(Lineweight::ByBlock),
        "default" => Some(Lineweight::Default),
        s => s.trim_end_matches("mm").trim().parse::<f64>().ok().map(|f| Lineweight::Mm100((f * 100.0).round().clamp(0.0, 211.0) as u16)),
    }
}

const NEVER_PLOTS: &str = "layer Defpoints cannot be plotted";

fn apply(l: &mut Layer, p: &Value) -> Result<()> {
    if let Some(v) = p.get("on").and_then(Value::as_bool) {
        l.on = v;
    }
    if let Some(v) = p.get("frozen").and_then(Value::as_bool) {
        l.frozen = v;
    }
    if let Some(v) = p.get("locked").and_then(Value::as_bool) {
        l.locked = v;
    }
    if let Some(v) = p.get("plot").and_then(Value::as_bool) {
        if v && Layer::never_plots(&l.name) {
            return Err(bad("layer", NEVER_PLOTS));
        }
        l.plot = v;
    }
    if let Some(v) = str_param(p, "plotStyle").map(str::trim) {
        if v.is_empty() || v.eq_ignore_ascii_case("bylayer") || v.eq_ignore_ascii_case("byblock") {
            return Err(bad("layer", "a layer's plot style is a style name (such as Normal)"));
        }
        l.plot_style = v.chars().take(255).collect();
    }
    if let Some(c) = p.get("color") {
        let c = c
            .as_str()
            .and_then(Color::parse)
            .or_else(|| c.as_u64().and_then(|i| u8::try_from(i).ok()).filter(|i| *i > 0).map(Color::Index))
            .ok_or_else(|| bad("layer", "bad colour"))?;
        if matches!(c, Color::ByLayer | Color::ByBlock) {
            return Err(bad("layer", "a layer colour must be an index or true colour"));
        }
        l.color = c;
    }
    if let Some(lt) = str_param(p, "linetype") {
        l.linetype = lt.to_string();
    }
    if let Some(lw) = p.get("lineweight") {
        l.lineweight = parse_lw(lw).ok_or_else(|| bad("layer", "bad lineweight"))?;
    }
    if let Some(t) = p.get("transparency").and_then(Value::as_u64) {
        l.transparency = t.min(90) as u8;
    }
    if let Some(v) = p.get("newVpFreeze").and_then(Value::as_bool) {
        l.vp_freeze_new = v;
    }
    if let Some(d) = str_param(p, "description") {
        l.description = d.to_string();
    }
    Ok(())
}

/// The loaded linetype named by `linetype`, if given: a layer cannot use ByLayer, ByBlock or a
/// linetype the drawing does not have.
fn loaded_linetype(d: &cadcraft_doc::Drawing, cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(lt) = str_param(p, "linetype") else { return Ok(None) };
    if lt.eq_ignore_ascii_case("ByLayer") || lt.eq_ignore_ascii_case("ByBlock") {
        return Err(bad(cmd, "a layer linetype cannot be ByLayer or ByBlock"));
    }
    let t = d.linetype(lt).ok_or_else(|| bad(cmd, format!("linetype `{lt}` is not loaded (load it with LINETYPE)")))?;
    Ok(Some(t.name.clone()))
}

pub(crate) fn valid_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c))
}

fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layer.new", "`name` is required"))?.to_string();
    if !valid_name(&name) {
        return Err(bad("layer.new", "invalid layer name"));
    }
    // Validate before borrowing the drawing mutably, so a refused call records no undo step
    // and keeps what can be redone.
    let d = s.doc()?;
    if let Some(l) = d.layers.colliding(&name) {
        return Err(bad("layer.new", format!("layer `{}` already exists", l.name)));
    }
    let lt = loaded_linetype(d, "layer.new", p)?;
    let mut l = Layer::new(&name);
    apply(&mut l, p)?;
    if let Some(lt) = lt {
        l.linetype = lt;
    }
    let d = s.doc_mut()?;
    d.layers.push(l);
    if bool_or(p, "current", false) {
        d.header.set_str("CLAYER", &name);
    }
    ok()
}

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    set(s, p, &mut false)
}

/// `layer.set` as one step of a command: see [`prev_push_once`] for `kept`.
pub(crate) fn set(s: &mut Session, p: &Value, kept: &mut bool) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layer.set", "`name` is required"))?.to_string();
    let new_name = str_param(p, "newName").map(str::to_string);
    // Validate on a copy before borrowing the drawing mutably, so a rejected call
    // leaves the layer untouched and records no undo step.
    let d = s.doc()?;
    let cur = d.header.str("CLAYER", "0");
    let layer = d.layer(&name).ok_or_else(|| bad("layer.set", format!("no layer `{name}`")))?;
    let mut updated = layer.clone();
    let old = updated.name.clone();
    let lt = loaded_linetype(d, "layer.set", p)?;
    apply(&mut updated, p)?;
    if let Some(lt) = lt {
        updated.linetype = lt;
    }
    if p.get("frozen").and_then(Value::as_bool) == Some(true) && old.eq_ignore_ascii_case(&cur) {
        return Err(bad("layer.set", "cannot freeze the current layer"));
    }
    // A new name alone is no change for LAYERP, which leaves names as they are; nor is the plotting
    // that a layer renamed to Defpoints loses, as LAYERP can't give it back.
    let changes_settings = *layer != updated;
    if let Some(nn) = &new_name {
        if old == "0" || old.eq_ignore_ascii_case("Defpoints") {
            return Err(bad("layer.set", "cannot rename layer 0 or Defpoints"));
        }
        if !valid_name(nn) {
            return Err(bad("layer.set", "invalid layer name"));
        }
        super::blocks::refedit::check_rename(d, "layer.set", &old)?;
        if let Some(l) = d.layers.colliding_on_rename(&old, nn) {
            return Err(bad("layer.set", format!("layer `{}` already exists", l.name)));
        }
        // A layer that becomes Defpoints stops plotting.
        if Layer::never_plots(nn) {
            if p.get("plot").and_then(Value::as_bool) == Some(true) {
                return Err(bad("layer.set", NEVER_PLOTS));
            }
            updated.plot = false;
        }
    }
    if new_name.as_deref().is_none_or(|nn| nn == old.as_str()) && !changes_settings {
        return ok();
    }
    let stops_plotting = new_name.as_deref().is_some_and(Layer::never_plots) && d.layer(&old).is_some_and(|l| l.plot);
    let mut notes = Vec::new();
    let d = s.doc_mut()?;
    if changes_settings {
        prev_push_once(d, kept);
    }
    let l = d.layer_mut(&old).ok_or_else(|| bad("layer.set", format!("no layer `{name}`")))?;
    *l = updated;
    if let Some(nn) = new_name {
        l.name = nn.clone();
        cadcraft_doc::foreign::Foreign::rename_shared(&mut d.foreign, &["LAYER"], &old, &nn);
        // Re-point entities in model space, every layout and every block definition.
        repoint(&mut d.model, &old, &nn);
        for layout in &mut d.layouts {
            repoint(&mut layout.entities, &old, &nn);
        }
        for block in d.blocks.values_mut() {
            if block.entities.iter().any(|e| on_layer(e, &old)) {
                repoint(&mut std::sync::Arc::make_mut(block).entities, &old, &nn);
            }
        }
        // The objects REFSET took out of an open REFEDIT go back into the block as they are kept there.
        if let Some(r) = &mut d.refedit {
            r.released.iter_mut().filter(|e| on_layer(e, &old)).for_each(|e| repoint_one(e, &old, &nn));
        }
        merge::rename_in_viewports(d, &old, &nn);
        let renames = std::collections::HashMap::from([(old.to_ascii_lowercase(), nn.clone())]);
        rename_in_states(d, &renames);
        notes = super::hatch::rename_traced_layers(d, &renames);
        d.rename_proxy_layer(&old, &nn);
        d.rename_xdata_layers(|n| n.eq_ignore_ascii_case(&old).then(|| nn.clone()));
        if cur.eq_ignore_ascii_case(&old) {
            d.header.set_str("CLAYER", &nn);
        }
    }
    notes.into_iter().for_each(|n| s.echo(n));
    if stops_plotting {
        s.echo("Layer Defpoints cannot be plotted: plotting is now off.");
    }
    ok()
}

/// Whether `e`, or an attribute it carries, is on layer `name`: an attribute can sit on a layer of
/// its own.
fn on_layer(e: &cadcraft_doc::Entity, name: &str) -> bool {
    e.common.layer.eq_ignore_ascii_case(name)
        || super::blocks::object_attribs(e).iter().any(|a| a.props.layer.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(name)))
}

/// Point the objects and attributes on layer `old` at `new`.
fn repoint(store: &mut cadcraft_doc::EntityStore, old: &str, new: &str) {
    let hs: Vec<_> = store.iter().filter(|e| on_layer(e, old)).map(|e| e.handle).collect();
    for h in hs {
        store.modify(h, |e| repoint_one(e, old, new));
    }
}

/// [`repoint`] for one object.
fn repoint_one(e: &mut cadcraft_doc::Entity, old: &str, new: &str) {
    rename_refs(e, &|sym, n| (sym == Sym::Layer && n.eq_ignore_ascii_case(old)).then(|| new.to_string()));
}

fn run_current(s: &mut Session, p: &Value) -> Result<Value> {
    make_current(s, p, &mut false)
}

/// `layer.current` as one step of a command: see [`prev_push_once`] for `kept`.
fn make_current(s: &mut Session, p: &Value, kept: &mut bool) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layer.current", "`name` is required"))?.to_string();
    let d = s.doc()?;
    let l = d.layer(&name).ok_or_else(|| bad("layer.current", format!("no layer `{name}`")))?;
    // A frozen layer still has to be thawed, even if it is already current.
    if !l.frozen && d.header.str("CLAYER", "0") == l.name {
        return ok();
    }
    let thaws = l.frozen;
    let d = s.doc_mut()?;
    // LAYERP doesn't bring the old current layer back, so only a thaw needs the copy.
    if thaws {
        prev_push_once(d, kept);
    }
    let l = d.layer_mut(&name).ok_or_else(|| bad("layer.current", format!("no layer `{name}`")))?;
    l.frozen = false;
    let n = l.name.clone();
    d.header.set_str("CLAYER", &n);
    ok()
}

/// The header variables that keep a copy of layers, as JSON: LAYERP's of all of them, and
/// LAYUNISO's of those LAYISO turned off.
const LAYERP: &str = "CADCRAFT_LAYERP";
const LAYISO: &str = "CADCRAFT_LAYISO";
/// The header variable that keeps the current layer of [`LAYERP`]'s copy.
const LAYERP_CURRENT: &str = "CADCRAFT_LAYERPCURRENT";
/// The header variable that says [`LAYERP`]'s copy is of a LAYWALK Keep, after which LAYERP keeps the
/// current layer on when that turned it on. Any other copy leaves it empty.
const LAYERP_KEEP: &str = "CADCRAFT_LAYERPKEEP";

fn prev_push(d: &mut cadcraft_doc::Drawing) {
    let snap = serde_json::to_string(&d.layers).unwrap_or_default();
    d.header.set_str(LAYERP, &snap);
    let current = d.header.str("CLAYER", "0");
    d.header.set_str(LAYERP_CURRENT, &current);
    d.header.set_str(LAYERP_KEEP, "");
}

/// [`prev_push`] for a LAYWALK Keep.
fn prev_push_keep(d: &mut cadcraft_doc::Drawing) {
    prev_push(d);
    d.header.set_str(LAYERP_KEEP, "1");
}

/// Keep the layers for LAYERP before the first change a command makes. LAYERP undoes the whole
/// command, so one that changes layers in several steps passes the same `kept` to each of them.
fn prev_push_once(d: &mut cadcraft_doc::Drawing, kept: &mut bool) {
    if !std::mem::replace(kept, true) {
        prev_push(d);
    }
}

fn run_layerp(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    let layers: Vec<Layer> = serde_json::from_str(&d.header.str(LAYERP, "")).map_err(|_| bad("layerp", "No previous layer state."))?;
    // The current layer can't be frozen, and what is drawn on one that is off isn't seen. So one that
    // was so then gives way to the layer that was current then (LAYWALK shows a layer and makes it
    // current), or, after a LAYWALK Keep that turned it on, stays in view when there is no such layer
    // to go back to: none was kept, it is the layer that is current now, or the copy has dropped it
    // (deleted since) or has it off. A layer of that name made later is another layer. After any
    // other command, and for a current layer that is off now, the layers are put back as the copy
    // has them, as any other layer.
    let hidden = |name: &str| layers.iter().any(|l| !l.visible() && l.name.eq_ignore_ascii_case(name));
    let was_shown = |name: &str| layers.iter().any(|l| l.visible() && l.name.eq_ignore_ascii_case(name));
    let (now, then) = (d.header.str("CLAYER", "0"), d.header.str(LAYERP_CURRENT, ""));
    let keeps_on = d.layer(&now).is_some_and(Layer::visible) && !d.header.str(LAYERP_KEEP, "").is_empty();
    let mut stays = false;
    if hidden(&now) {
        let back = Some(&then).filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&now)).and_then(|t| d.layer(t));
        match back.map(|l| l.name.clone()).filter(|n| was_shown(n)) {
            Some(name) => d.header.set_str("CLAYER", &name),
            None => stays = keeps_on,
        }
    }
    // The settings of the layers the drawing has, not the table as it was: a layer keeps the name it
    // was given since, one added since stays and one deleted since doesn't come back.
    let kept = restore_layers(d, layers);
    let mut message = "Restored previous layer states.".to_string();
    if stays && let Some(l) = d.layer_mut(&now) {
        l.on = true;
        message += &format!(" {now} is the current layer and stays on.");
    }
    let mut out = json!({ "message": message });
    report_kept_linetypes(&mut out, &kept);
    Ok(out)
}

fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layer.delete", "`name` is required"))?.to_string();
    let existed = s.doc()?.layer(&name).is_some();
    delete(s, &name)?;
    if existed {
        forget_in_copies(s.doc_mut()?, |l| l.eq_ignore_ascii_case(&name));
    }
    ok()
}

/// Delete a layer if present, leaving [`forget_in_copies`] to the caller so bulk deletions can
/// update the copies once.
pub(crate) fn delete(s: &mut Session, name: &str) -> Result<()> {
    // Check refusals and existence before `doc_mut`, which alone records an undo step.
    let d = s.doc()?;
    // A refusal is a sentence the Layer Properties Manager shows as it is (#2860), so it names
    // the layer and the reason, not the command and its parameters.
    let refuse = |why: &str| Err(EngineError::Other(format!("Layer \"{name}\" was not deleted: {why}.")));
    if name == "0" {
        return refuse("layer 0 can't be deleted");
    }
    if name.eq_ignore_ascii_case("Defpoints") {
        return refuse("the Defpoints layer can't be deleted");
    }
    if d.header.str("CLAYER", "0").eq_ignore_ascii_case(name) {
        return refuse("it is the current layer");
    }
    if used_layers(d).contains(&name.to_ascii_lowercase()) {
        return refuse(&in_use(d, name));
    }
    if d.layer(name).is_none() {
        return Ok(());
    }
    let d = s.doc_mut()?;
    d.layers.retain(|l| !l.name.eq_ignore_ascii_case(name));
    merge::forget_in_viewports(d, &std::collections::HashSet::from([name.to_ascii_lowercase()]));
    Ok(())
}

fn obj_layers(s: &Session, p: &Value) -> Result<Vec<String>> {
    let hs = targets(s, p)?;
    let d = s.doc()?;
    let mut v: Vec<String> = hs.iter().filter_map(|h| d.entity(*h).map(|e| e.common.layer.clone())).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

fn run_laymcur(s: &mut Session, p: &Value) -> Result<Value> {
    let ls = obj_layers(s, p)?;
    let l = ls.first().cloned().ok_or_else(|| bad("laymcur", "select an object"))?;
    s.doc_mut()?.header.set_str("CLAYER", &l);
    Ok(json!({ "message": format!("{l} is now the current layer.") }))
}

fn run_laymch(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let layer = str_param(p, "layer").ok_or_else(|| bad("laymch", "`layer` is required"))?.to_string();
    let d = s.doc()?;
    if let Some(other) = d.layers.colliding(&layer).filter(|_| d.layer(&layer).is_none()) {
        return Err(bad("laymch", format!("layer `{}` already exists", other.name)));
    }
    move_to_layer(s, hs, &layer)
}

/// Put `hs` on `layer` (LAYMCH, LAYCUR), leaving the ones that can't be edited as they are and
/// saying how many those were.
fn move_to_layer(s: &mut Session, hs: Vec<cadcraft_doc::Handle>, layer: &str) -> Result<Value> {
    let (hs, left_out) = super::props::LeftOut::split(s, hs)?;
    // Nothing to move adds no layer and no undo step.
    if !hs.is_empty() {
        let d = s.doc_mut()?;
        d.ensure_layer(layer);
        for h in &hs {
            d.modify_entity(*h, |e| e.common.layer = layer.to_string())?;
        }
    }
    let mut r = json!({ "changed": hs.len() });
    left_out.add_to(&mut r, hs.len());
    Ok(r)
}

fn run_laycur(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let cur = s.doc()?.header.str("CLAYER", "0");
    move_to_layer(s, hs, &cur)
}

fn run_layiso(s: &mut Session, p: &Value) -> Result<Value> {
    let keep = obj_layers(s, p)?;
    if keep.is_empty() {
        return Err(bad("layiso", "select objects on the layers to isolate"));
    }
    let d = s.doc_mut()?;
    prev_push(d);
    let mut hidden: Vec<Layer> = Vec::new();
    for l in &mut d.layers {
        if l.on && !keep.iter().any(|k| k.eq_ignore_ascii_case(&l.name)) {
            hidden.push(l.clone());
            l.on = false;
        }
    }
    d.header.set_str(LAYISO, &serde_json::to_string(&hidden).unwrap_or_default());
    if let Some(k) = keep.first() {
        d.header.set_str("CLAYER", k);
    }
    Ok(json!({ "message": format!("Layer(s) {} have been isolated.", keep.join(", ")) }))
}

/// Turns on the layers LAYISO turned off, and nothing else: any other change made to a layer since
/// stays. A file can bring the variable in with layers that were off: those stay off.
fn run_layuniso(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let layers: Vec<Layer> = serde_json::from_str(&d.header.str(LAYISO, "")).map_err(|_| bad("layuniso", "No isolated layers."))?;
    let index = layer_index(d);
    let off: Vec<usize> = layers
        .iter()
        .filter(|l| l.on)
        .filter_map(|saved| index.get(&saved.name.to_ascii_lowercase()).copied())
        .filter(|&i| d.layers.get(i).is_some_and(|l| !l.on))
        .collect();
    // With all of them on again there is nothing to change, nor to undo.
    if off.is_empty() {
        return ok();
    }
    let d = s.doc_mut()?;
    prev_push(d);
    for i in off {
        if let Some(l) = d.layers.get_mut(i) {
            l.on = true;
        }
    }
    ok()
}

fn set_obj_layers(s: &mut Session, p: &Value, f: fn(&mut Layer)) -> Result<Value> {
    let ls = obj_layers(s, p)?;
    let d = s.doc_mut()?;
    let cur = d.header.str("CLAYER", "0");
    prev_push(d);
    for n in &ls {
        if let Some(l) = d.layer_mut(n) {
            let was_frozen = l.frozen;
            f(l);
            if l.frozen && !was_frozen && l.name.eq_ignore_ascii_case(&cur) {
                l.frozen = false;
            }
        }
    }
    s.set_selection(Vec::new());
    Ok(json!({ "layers": ls }))
}

fn all_layers(s: &mut Session, f: fn(&mut Layer)) -> Result<Value> {
    let d = s.doc_mut()?;
    prev_push(d);
    d.layers.iter_mut().for_each(f);
    ok()
}

fn run_state_save(s: &mut Session, p: &Value) -> Result<Value> {
    use cadcraft_doc::LayerState as S;
    let name = str_param(p, "name").ok_or_else(|| bad("layerstate.save", "`name` is required"))?.to_string();
    // As -LAYER stAte Save and layerstate.rename take names: none empty, over 255 characters, with a
    // control character or with one AutoCAD 2024 refuses (measured for Save).
    if !valid_name(&name) {
        return Err(bad("layerstate.save", "invalid name"));
    }
    // The properties restoring sets; bit 512, which no property toggles, is always set, as AutoCAD
    // 2024 saves it (measured: On alone is 513).
    let mask = match p.get("mask") {
        None | Some(Value::Null) => S::ALL,
        Some(v) => {
            let m = v.as_u64().filter(|m| m & !u64::from(S::ALL) == 0);
            m.and_then(|m| u32::try_from(m).ok()).ok_or_else(|| bad("layerstate.save", "`mask` must be a sum of layer state bits (0 to 2047)"))? | 512
        }
    };
    let d = s.doc_mut()?;
    let layers = d.layers.clone();
    let current = d.header.str("CLAYER", "0");
    // Replace the state Restore and Delete reach (the same spelling, else another case), so a
    // drawing keeps one state per name: AutoCAD 2024 finds states without regard to case. Its
    // -LAYER stAte Save and layerstate-save refuse `s1` after `S1` (measured), as the command line
    // here does; this command replaces, as it does a state of the same spelling. When a file holds
    // both `S1` and `s1`, only the one spelled so is replaced.
    if let Some(i) = state_index(d, &name) {
        d.layer_states.remove(i);
    }
    d.layer_states.push(S { mask, ..S::new(name, layers, current) });
    ok()
}

/// The saved state called `name`: the one spelled so, else the first whose name differs only in
/// case. AutoCAD 2024 finds layer states without regard to case (measured: Restore, Edit, Name
/// and Delete of `s1` reach `S1`); case is compared as for layers and view snapshots.
pub(super) fn state_index(d: &cadcraft_doc::Drawing, name: &str) -> Option<usize> {
    d.layer_states.iter().position(|st| st.name == name).or_else(|| d.layer_states.iter().position(|st| st.name.eq_ignore_ascii_case(name)))
}

fn run_state_restore(s: &mut Session, p: &Value) -> Result<Value> {
    state_restore(s, p, &mut false)
}

/// `layerstate.restore` as one step of a command: see [`prev_push_once`] for `kept`.
fn state_restore(s: &mut Session, p: &Value, kept: &mut bool) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layerstate.restore", "`name` is required"))?;
    let d = s.doc_mut()?;
    let st = state_index(d, name).and_then(|i| d.layer_states.get(i)).cloned().ok_or_else(|| bad("layerstate.restore", "no such layer state"))?;
    let before = (d.layers.clone(), d.header.str("CLAYER", "0"));
    let linetypes_kept = restore_state(d, &st);
    if d.layers != before.0 {
        // LAYERP goes back to the layers and to the current layer from before the state.
        let restored = (std::mem::replace(&mut d.layers, before.0), d.header.str("CLAYER", "0"));
        d.header.set_str("CLAYER", &before.1);
        prev_push_once(d, kept);
        d.layers = restored.0;
        d.header.set_str("CLAYER", &restored.1);
    }
    s.state_mut()?.restored_layer_state = Some(st.name);
    let mut out = Value::Null;
    report_kept_linetypes(&mut out, &linetypes_kept);
    Ok(out)
}

/// Restore a saved layer state as AutoCAD 2024 does (measured): first the current layer it
/// names, when the drawing has it and the restore doesn't leave it frozen, then on each drawing
/// layer the state names (without regard to case) the properties its mask covers. The current
/// layer is never frozen; other properties (descriptions, names) stay as they are.
/// Returns the layers that kept their linetype because the drawing no longer has the saved one.
pub(crate) fn restore_state(d: &mut cadcraft_doc::Drawing, st: &cadcraft_doc::LayerState) -> Vec<String> {
    use cadcraft_doc::LayerState as S;
    // A frozen layer only thaws with Frozen in the mask and an entry of its own: without one
    // AutoCAD 2024 keeps the current layer (measured).
    let thaws = |l: &Layer| st.mask & S::FROZEN != 0 && st.layers.iter().any(|saved| saved.name.eq_ignore_ascii_case(&l.name));
    if let Some(l) = d.layer(&st.current).filter(|l| !l.frozen || thaws(l)) {
        let name = l.name.clone();
        d.header.set_str("CLAYER", &name);
    }
    let current = d.header.str("CLAYER", "0");
    let index = layer_index(d);
    let has = |bit: u32| st.mask & bit != 0;
    let mut kept = Vec::new();
    for (i, saved) in last_entries(&index, &st.layers) {
        let Some(l) = d.layers.get_mut(i) else { continue };
        if has(S::ON) {
            l.on = saved.on;
        }
        if has(S::FROZEN) {
            l.frozen = saved.frozen && !l.name.eq_ignore_ascii_case(&current);
        }
        if has(S::LOCKED) {
            l.locked = saved.locked;
        }
        if has(S::PLOT) {
            l.plot = saved.plot && !Layer::never_plots(&l.name);
        }
        if has(S::VP_FREEZE_NEW) {
            l.vp_freeze_new = saved.vp_freeze_new;
        }
        if has(S::COLOR) {
            l.color = saved.color;
        }
        if has(S::LINETYPE) {
            if has_linetype(&d.linetypes, &saved.linetype) {
                l.linetype.clone_from(&saved.linetype);
            } else {
                kept.push(l.name.clone());
            }
        }
        if has(S::LINEWEIGHT) {
            l.lineweight = saved.lineweight;
        }
        if has(S::PLOT_STYLE) {
            l.plot_style.clone_from(&saved.plot_style);
        }
        if has(S::TRANSPARENCY) {
            l.transparency = saved.transparency;
        }
    }
    kept
}

/// Whether the drawing already looks as [`restore_state`] would leave it: each layer the state
/// names (without regard to case) has the properties the state's mask covers, and a layer the
/// drawing no longer has is skipped, as in the restore. A frozen layer is judged against the
/// current layer the restore would set; whether the current layer itself changes is not compared.
/// A state with no layers, or none of whose property bits are set (bit 512 is no property), matches
/// nothing.
pub fn state_is_applied(d: &cadcraft_doc::Drawing, st: &cadcraft_doc::LayerState) -> bool {
    use cadcraft_doc::LayerState as S;
    const PROPERTIES: u32 = S::ALL & !512;
    let has = |bit: u32| st.mask & bit != 0;
    // The current layer after a restore, worked out as `restore_state` does.
    let thaws = |l: &Layer| has(S::FROZEN) && st.layers.iter().any(|saved| saved.name.eq_ignore_ascii_case(&l.name));
    let mut current = d.header.str("CLAYER", "0");
    if let Some(l) = d.layer(&st.current).filter(|l| !l.frozen || thaws(l)) {
        current.clone_from(&l.name);
    }
    let mut compared = false;
    // Entries naming one layer (without regard to case) all land on it in the restore, so only
    // the last of them counts: walk from the end and skip a name already seen.
    let mut seen = std::collections::HashSet::new();
    for saved in st.layers.iter().rev() {
        if !seen.insert(saved.name.to_ascii_lowercase()) {
            continue;
        }
        let Some(l) = d.layer(&saved.name) else { continue };
        compared = true;
        let same = (!has(S::ON) || l.on == saved.on)
            && (!has(S::FROZEN) || l.frozen == (saved.frozen && !l.name.eq_ignore_ascii_case(&current)))
            && (!has(S::LOCKED) || l.locked == saved.locked)
            && (!has(S::PLOT) || l.plot == (saved.plot && !Layer::never_plots(&l.name)))
            && (!has(S::VP_FREEZE_NEW) || l.vp_freeze_new == saved.vp_freeze_new)
            && (!has(S::COLOR) || l.color == saved.color)
            && (!has(S::LINETYPE) || l.linetype == restored_linetype(&d.linetypes, &saved.linetype, &l.linetype))
            && (!has(S::LINEWEIGHT) || l.lineweight == saved.lineweight)
            && (!has(S::PLOT_STYLE) || l.plot_style == saved.plot_style)
            && (!has(S::TRANSPARENCY) || l.transparency == saved.transparency);
        if !same {
            return false;
        }
    }
    compared && st.mask & PROPERTIES != 0
}

/// Point every saved layer state, view snapshots included, and the layers LAYERP and LAYUNISO bring
/// back at renamed layers: `renames` holds the new names by lower-case old name. AutoCAD's states
/// hold layers by handle, so they follow a rename. An entry that already has a new name is of a
/// layer the drawing no longer has, as a layer can't be renamed to a name in use: it goes, or it
/// would set the renamed layer.
pub(crate) fn rename_in_states(d: &mut cadcraft_doc::Drawing, renames: &std::collections::HashMap<String, String>) {
    let new_names: std::collections::HashSet<String> = renames.values().map(|n| n.to_ascii_lowercase()).collect();
    let follow = |l: &mut Layer| {
        let name = l.name.to_ascii_lowercase();
        if let Some(new) = renames.get(&name) {
            l.name.clone_from(new);
            return true;
        }
        !new_names.contains(&name)
    };
    for key in [LAYERP, LAYISO] {
        if let Ok(mut layers) = serde_json::from_str::<Vec<Layer>>(&d.header.str(key, "")) {
            layers.retain_mut(follow);
            d.header.set_str(key, &serde_json::to_string(&layers).unwrap_or_default());
        }
    }
    if let Some(new) = renames.get(&d.header.str(LAYERP_CURRENT, "").to_ascii_lowercase()) {
        d.header.set_str(LAYERP_CURRENT, new);
    }
    for st in &mut d.layer_states {
        st.layers.retain_mut(follow);
        let current = st.current.to_ascii_lowercase();
        if let Some(new) = renames.get(&current) {
            st.current.clone_from(new);
        } else if new_names.contains(&current) {
            st.current.clear();
        }
    }
}

/// Drop deleted layers from the copies LAYERP and LAYUNISO keep: a layer made later with the name of
/// one of them is another layer, and must not get its settings.
pub(crate) fn forget_in_copies(d: &mut cadcraft_doc::Drawing, deleted: impl Fn(&str) -> bool) {
    for key in [LAYERP, LAYISO] {
        let Ok(mut layers) = serde_json::from_str::<Vec<Layer>>(&d.header.str(key, "")) else { continue };
        let before = layers.len();
        layers.retain(|l| !deleted(&l.name));
        if layers.len() != before
            && let Ok(text) = serde_json::to_string(&layers)
        {
            d.header.set_str(key, &text);
        }
    }
}

/// The copy of the layers LAYERP keeps follows a renamed linetype, as the layers and the saved
/// layer states do: put back as it was, it gave a layer a linetype the drawing no longer has
/// (#4776). LAYUNISO's copy follows too, though LAYUNISO sets no linetype. A copy that names it
/// nowhere, or does not read, stays as it is.
pub(crate) fn rename_linetype_in_copies(d: &mut cadcraft_doc::Drawing, from: &str, to: &str) {
    rename_linetypes_in_copies(d, |name| name.eq_ignore_ascii_case(from).then(|| to.to_string()));
}

/// [`rename_linetype_in_copies`] for any number of linetypes, with each copy read once:
/// `renamed` gives the new name of a linetype, and nothing for one that keeps its name.
pub(crate) fn rename_linetypes_in_copies(d: &mut cadcraft_doc::Drawing, renamed: impl Fn(&str) -> Option<String>) {
    for key in [LAYERP, LAYISO] {
        let Ok(mut layers) = serde_json::from_str::<Vec<Layer>>(&d.header.str(key, "")) else { continue };
        let mut changed = false;
        for l in &mut layers {
            if let Some(to) = renamed(&l.linetype) {
                l.linetype = to;
                changed = true;
            }
        }
        if changed && let Ok(text) = serde_json::to_string(&layers) {
            d.header.set_str(key, &text);
        }
    }
}

/// The linetype restoring gives a layer that has `now`: the saved one, unless the drawing lost it
/// since (PURGE, or an xref detached).
fn restored_linetype<'a>(table: &cadcraft_doc::NamedList<cadcraft_doc::Linetype>, saved: &'a str, now: &'a str) -> &'a str {
    if has_linetype(table, saved) { saved } else { now }
}

/// Whether the drawing still has the linetype `name`.
fn has_linetype(table: &cadcraft_doc::NamedList<cadcraft_doc::Linetype>, name: &str) -> bool {
    name.eq_ignore_ascii_case("Continuous") || table.by_name(name).is_some()
}

/// The saved entry that decides for each of the drawing's layers, by its position in the table
/// (`index`, see [`layer_index`]): of several entries for one layer the last.
fn last_entries<'a>(index: &std::collections::HashMap<String, usize>, saved: &'a [Layer]) -> BTreeMap<usize, &'a Layer> {
    saved.iter().filter_map(|l| Some((*index.get(&l.name.to_ascii_lowercase())?, l))).collect()
}

/// Say in a restore's result which layers (`kept`) kept their linetype: how many, and the first
/// few by name, so the line stays short in a drawing with many layers. Nothing when there are none.
pub(crate) fn report_kept_linetypes(out: &mut Value, kept: &[String]) {
    const SHOWN: usize = 5;
    if kept.is_empty() {
        return;
    }
    let shown = kept.get(..SHOWN).unwrap_or(kept);
    let more = if kept.len() > SHOWN { format!(" (and {} more)", kept.len() - SHOWN) } else { String::new() };
    let layers = if kept.len() == 1 { "1 layer".to_string() } else { format!("{} layers", kept.len()) };
    let note = format!("The drawing no longer has the saved linetype of {layers}, so the current one was kept: {}{more}.", shown.join(", "));
    let message = match out["message"].as_str() {
        Some(before) => format!("{before} {note}"),
        None => note,
    };
    out["message"] = json!(message);
    out["linetypesKept"] = json!({ "count": kept.len(), "layers": shown });
}

/// Linetypes kept in the copy from which LAYERP restores layers, for the layers the drawing still
/// has. LAYISO's copy does not count: LAYUNISO only turns its layers back on and gives them no
/// linetype, so that copy cannot bring one back.
pub(crate) fn linetypes_in_copies(d: &cadcraft_doc::Drawing) -> impl Iterator<Item = String> + '_ {
    serde_json::from_str::<Vec<Layer>>(&d.header.str(LAYERP, ""))
        .ok()
        .into_iter()
        .flatten()
        .filter(move |layer| d.layer(&layer.name).is_some())
        .map(|layer| layer.linetype)
}

/// Put the saved layers back over the drawing's layers of the same name (without regard to case);
/// saved layers the drawing no longer has are skipped, the current layer is never frozen, and a
/// layer keeps its linetype when the drawing no longer has the saved one. Both
/// lists can come from a file, so the drawing's layers are looked up in an index rather than
/// scanned per saved layer. Returns the layers that kept their linetype that way.
pub(crate) fn restore_layers(d: &mut cadcraft_doc::Drawing, saved: Vec<Layer>) -> Vec<String> {
    let current = d.header.str("CLAYER", "0");
    let index = layer_index(d);
    let mut kept = Vec::new();
    for (i, layer) in last_entries(&index, &saved) {
        let Some(l) = d.layers.get_mut(i) else { continue };
        let mut layer = layer.clone();
        layer.frozen &= !l.name.eq_ignore_ascii_case(&current);
        if !has_linetype(&d.linetypes, &layer.linetype) {
            layer.linetype.clone_from(&l.linetype);
            kept.push(layer.name.clone());
        }
        *l = layer;
        l.plot &= !Layer::never_plots(&l.name);
    }
    kept
}

/// The drawing's layers by lower-case name: the first of names that differ only in case, as
/// `Drawing::layer_mut` finds it.
fn layer_index(d: &cadcraft_doc::Drawing) -> std::collections::HashMap<String, usize> {
    let mut index = std::collections::HashMap::with_capacity(d.layers.len());
    for (i, l) in d.layers.iter().enumerate() {
        index.entry(l.name.to_ascii_lowercase()).or_insert(i);
    }
    index
}

fn run_state_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let states: Vec<Value> = d.layer_states.iter().map(|st| json!({ "name": st.name, "layers": st.layers.len() })).collect();
    let msg = if states.is_empty() {
        "No saved layer states.".to_string()
    } else {
        d.layer_states.iter().map(|st| st.name.clone()).collect::<Vec<_>>().join(", ")
    };
    Ok(json!({ "states": states, "message": msg }))
}

fn run_state_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layerstate.delete", "`name` is required"))?;
    let d = s.doc_mut()?;
    let i = state_index(d, name).ok_or_else(|| bad("layerstate.delete", "no such layer state"))?;
    let removed = d.layer_states.remove(i).name;
    let st = s.state_mut()?;
    if st.restored_layer_state.as_deref() == Some(removed.as_str()) {
        st.restored_layer_state = None;
    }
    ok()
}

fn run_state_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let from = str_param(p, "from").ok_or_else(|| bad("layerstate.rename", "`from` is required"))?;
    let to = str_param(p, "to").map(str::trim).ok_or_else(|| bad("layerstate.rename", "`to` is required"))?.to_string();
    if !valid_name(&to) {
        return Err(bad("layerstate.rename", "invalid name"));
    }
    let d = s.doc_mut()?;
    // A name in another case counts, the state's own too (AutoCAD 2024 refuses `S1` to `s1`,
    // measured).
    if d.layer_states.iter().any(|st| st.name.eq_ignore_ascii_case(&to)) {
        return Err(bad("layerstate.rename", format!("layer state `{to}` already exists")));
    }
    let st = state_index(d, from).and_then(|i| d.layer_states.get_mut(i)).ok_or_else(|| bad("layerstate.rename", "no such layer state"))?;
    let old = std::mem::replace(&mut st.name, to.clone());
    let doc = s.state_mut()?;
    if doc.restored_layer_state.as_deref() == Some(old.as_str()) {
        doc.restored_layer_state = Some(to);
    }
    ok()
}

// LAYMRG and LAYDEL.
mod merge;
pub(crate) use merge::bind_in_viewports;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// Restoring many saved layers, most of them missing, takes one pass and matches without case.
    #[test]
    fn restore_layers_matches_by_name_in_linear_time() {
        let mut d = cadcraft_doc::Drawing::new_imperial();
        d.layers = (0..20_000).map(|i| cadcraft_doc::Layer::new(&format!("L{i}"))).collect();
        let mut saved: Vec<cadcraft_doc::Layer> = (0..20_000).map(|i| cadcraft_doc::Layer::new(&format!("missing{i}"))).collect();
        let mut back = cadcraft_doc::Layer::new("l7");
        back.frozen = true;
        saved.push(back);
        let started = std::time::Instant::now();
        super::restore_layers(&mut d, saved);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert!(d.layer("L7").is_some_and(|l| l.frozen));
        assert_eq!(d.layers.len(), 20_000);
    }

    #[test]
    fn layer_states_save_list_restore_delete() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "color": 1 })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "base" })).unwrap();
        s.execute("layer.set", &json!({ "name": "A", "on": false, "color": 3 })).unwrap();
        let l = s.execute("layerstate.list", &json!({})).unwrap();
        assert_eq!(l["states"][0]["name"], "base");
        s.execute("layerstate.restore", &json!({ "name": "base" })).unwrap();
        let a = s.doc().unwrap().layer("A").unwrap().clone();
        assert!(a.on);
        assert_eq!(a.color, cadcraft_color::Color::Index(1));
        s.execute("layerstate.rename", &json!({ "from": "base", "to": "start" })).unwrap();
        assert!(s.execute("layerstate.delete", &json!({ "name": "base" })).is_err());
        s.execute("layerstate.delete", &json!({ "name": "start" })).unwrap();
        assert!(s.execute("layerstate.list", &json!({})).unwrap()["states"].as_array().unwrap().is_empty());
        // `used` flags in the layer list.
        s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap();
        let v = s.execute("layer", &json!({})).unwrap();
        let used: Vec<bool> = v["layers"].as_array().unwrap().iter().map(|l| l["used"].as_bool().unwrap()).collect();
        assert!(used.contains(&true) && used.contains(&false));
    }

    /// The state last restored is remembered with the drawing, follows a rename of it and goes
    /// with a delete of it; a failed restore leaves it as it was.
    #[test]
    fn the_last_restored_layer_state_follows_rename_and_delete() {
        let mut s = Session::new();
        s.execute("layerstate.save", &json!({ "name": "one" })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "two" })).unwrap();
        let restored = |s: &Session| s.state().unwrap().restored_layer_state.clone();
        assert_eq!(restored(&s), None);
        s.execute("layerstate.restore", &json!({ "name": "TWO" })).unwrap();
        assert_eq!(restored(&s).as_deref(), Some("two"), "the state's own spelling");
        assert!(s.execute("layerstate.restore", &json!({ "name": "none" })).is_err());
        assert_eq!(restored(&s).as_deref(), Some("two"));
        s.execute("layerstate.rename", &json!({ "from": "one", "to": "uno" })).unwrap();
        assert_eq!(restored(&s).as_deref(), Some("two"), "another state's rename leaves it");
        s.execute("layerstate.rename", &json!({ "from": "two", "to": "dos" })).unwrap();
        assert_eq!(restored(&s).as_deref(), Some("dos"));
        s.execute("layerstate.delete", &json!({ "name": "uno" })).unwrap();
        assert_eq!(restored(&s).as_deref(), Some("dos"));
        s.execute("layerstate.delete", &json!({ "name": "dos" })).unwrap();
        assert_eq!(restored(&s), None);
    }

    /// `state_is_applied` agrees with what a restore would leave (#4361): a state with no property
    /// bit (only bit 512, as `mask: 0` is saved) is never in force, and a frozen layer is judged
    /// against the current layer the restore would set, not the one that is current now.
    #[test]
    fn layer_state_is_applied_mirrors_the_restore() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "none", "mask": 0 })).unwrap();
        s.execute("layer.set", &json!({ "name": "B", "frozen": true })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "frozenb" })).unwrap();
        let applied = |s: &Session, name: &str| {
            let d = s.doc().unwrap();
            super::state_is_applied(d, d.layer_states.iter().find(|st| st.name == name).unwrap())
        };
        assert!(!applied(&s, "none"));
        assert!(applied(&s, "frozenb"));
        // B thawed and current: a restore would make A current and freeze B again.
        s.execute("layer.current", &json!({ "name": "B" })).unwrap();
        assert!(!s.doc().unwrap().layer("B").unwrap().frozen);
        assert!(!applied(&s, "frozenb"));
        s.execute("layerstate.restore", &json!({ "name": "frozenb" })).unwrap();
        assert!(applied(&s, "frozenb"));
    }

    #[test]
    fn layer_state_is_applied_expects_defpoints_to_stay_unplotted() {
        use cadcraft_doc::{Layer, LayerState};
        let mut s = Session::new();
        // A state that says Defpoints plots: the restore keeps it unplotted.
        let mut saved = Layer::new("Defpoints");
        saved.plot = true;
        let d = s.doc_mut().unwrap();
        d.layer_states.push(LayerState::new("plots", vec![saved], ""));
        s.execute("layerstate.restore", &json!({ "name": "plots" })).unwrap();
        let d = s.doc().unwrap();
        assert!(!d.layer("Defpoints").unwrap().plot);
        assert!(super::state_is_applied(d, &d.layer_states[0]), "the restored state is the one in force");
    }

    /// A state read from a file can name one layer twice (names differing only in case): the
    /// restore writes both entries to the same layer, so the last one wins and is what the
    /// comparison must check.
    #[test]
    fn layer_state_is_applied_judges_the_last_entry_of_a_repeated_name() {
        use cadcraft_doc::LayerState;
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
        let mut off = s.doc().unwrap().layer("Walls").unwrap().clone();
        off.on = false;
        let mut on = off.clone();
        on.name = "walls".into();
        on.on = true;
        let mut st = LayerState::new("dup", vec![off, on], "");
        st.mask = LayerState::ON | 512;
        s.doc_mut().unwrap().layer_states.push(st);
        // Walls starts on, which is also what the restore writes: turn it off first, so a restore
        // that does nothing fails here.
        s.execute("layer.set", &json!({ "name": "Walls", "on": false })).unwrap();
        let d = s.doc().unwrap();
        assert!(!d.layer("Walls").unwrap().on);
        assert!(!super::state_is_applied(d, &d.layer_states[0]));
        s.execute("layerstate.restore", &json!({ "name": "dup" })).unwrap();
        let d = s.doc().unwrap();
        assert!(d.layer("Walls").unwrap().on);
        assert!(super::state_is_applied(d, &d.layer_states[0]));
    }

    /// Restoring follows AutoCAD 2024 (measured with -LAYER stAte and states written into a DXF):
    /// the current layer first, then only the properties the mask covers; the current layer stays
    /// thawed; a current layer that is empty or gone leaves the current layer as it is.
    #[test]
    fn layer_state_restore_follows_the_mask_and_current_layer() {
        use cadcraft_color::Color;
        use cadcraft_doc::LayerState;
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "color": 1, "current": true })).unwrap();
        s.execute("layer.new", &json!({ "name": "B" })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "all" })).unwrap();
        let saved = s.doc().unwrap().layer_states[0].clone();
        assert_eq!((saved.mask, saved.current.as_str()), (LayerState::ALL, "A"));
        // Only On: A's colour stays green, B comes back on (AutoCAD's S7, mask 513).
        let d = s.doc_mut().unwrap();
        d.layer_states.push(LayerState { name: "on".into(), mask: LayerState::ON | 512, ..saved.clone() });
        s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
        s.execute("layer.set", &json!({ "name": "B", "on": false, "locked": true })).unwrap();
        s.execute("layer.current", &json!({ "name": "B" })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "on" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.header.str("CLAYER", ""), "A");
        let (a, b) = (d.layer("A").unwrap(), d.layer("B").unwrap());
        assert_eq!((a.color, b.on, b.locked), (Color::Index(3), true, true));
        // Every property.
        s.execute("layerstate.restore", &json!({ "name": "all" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!((d.layer("A").unwrap().color, d.layer("B").unwrap().locked), (Color::Index(1), false));
        // A state that freezes B with no current layer of its own (or one that is gone), restored
        // with B current: B stays current and thawed; A is turned off.
        for current in ["", "NOSUCH"] {
            let mut frozen = s.doc().unwrap().layers.clone();
            for l in &mut frozen {
                l.frozen = l.name == "B";
                l.on = l.name != "A";
            }
            s.doc_mut().unwrap().layer_states.push(LayerState::new(format!("f{current}"), frozen.clone(), current));
            s.execute("layer.current", &json!({ "name": "B" })).unwrap();
            s.execute("layerstate.restore", &json!({ "name": format!("f{current}") })).unwrap();
            let d = s.doc().unwrap();
            assert_eq!(d.header.str("CLAYER", ""), "B", "{current:?}");
            assert!(!d.layer("B").unwrap().frozen && !d.layer("A").unwrap().on, "{current:?}");
            // Naming A current, it becomes current and B freezes.
            s.doc_mut().unwrap().layer_states.push(LayerState::new("fA", frozen, "A"));
            s.execute("layerstate.restore", &json!({ "name": "fA" })).unwrap();
            let d = s.doc().unwrap();
            assert_eq!(d.header.str("CLAYER", ""), "A");
            assert!(d.layer("B").unwrap().frozen);
            s.doc_mut().unwrap().layer_states.retain(|st| st.name != "fA");
            s.execute("layerstate.restore", &json!({ "name": "all" })).unwrap();
        }
        // A current layer the state's mask leaves frozen doesn't become current (AutoCAD's S9: On
        // only, current B; restored with A current and B frozen).
        let mut on_only = s.doc().unwrap().layer_states[0].clone();
        (on_only.name, on_only.mask, on_only.current) = ("S9".into(), LayerState::ON | 512, "B".into());
        s.doc_mut().unwrap().layer_states.push(on_only);
        s.execute("layer.current", &json!({ "name": "A" })).unwrap();
        s.execute("layer.set", &json!({ "name": "B", "frozen": true })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "S9" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.header.str("CLAYER", ""), "A");
        assert!(d.layer("B").unwrap().frozen);
        // With Frozen in the mask B is thawed and made current.
        let mut thaw = s.doc().unwrap().layer_states[0].clone();
        (thaw.name, thaw.current) = ("thaw".into(), "B".into());
        s.doc_mut().unwrap().layer_states.push(thaw);
        s.execute("layerstate.restore", &json!({ "name": "thaw" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.header.str("CLAYER", ""), "B");
        assert!(!d.layer("B").unwrap().frozen);
        // Frozen in the mask, but no entry for B (a state written elsewhere): nothing would thaw
        // B, so A stays current and B frozen (AutoCAD 2024, measured).
        let mut no_entry = s.doc().unwrap().layer_states[0].clone();
        (no_entry.name, no_entry.current) = ("no entry".into(), "B".into());
        no_entry.layers.retain(|l| l.name != "B");
        s.doc_mut().unwrap().layer_states.push(no_entry);
        s.execute("layer.current", &json!({ "name": "A" })).unwrap();
        s.execute("layer.set", &json!({ "name": "B", "frozen": true })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "no entry" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.header.str("CLAYER", ""), "A");
        assert!(d.layer("B").unwrap().frozen);
        // An entry spelled in another case is B's (layer names ignore case, as the restore of the
        // properties does): B is thawed and made current.
        let mut other_case = s.doc().unwrap().layer_states[0].clone();
        (other_case.name, other_case.current) = ("other case".into(), "B".into());
        for l in other_case.layers.iter_mut().filter(|l| l.name == "B") {
            l.name = "b".into();
        }
        s.doc_mut().unwrap().layer_states.push(other_case);
        s.execute("layerstate.restore", &json!({ "name": "other case" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.header.str("CLAYER", ""), "B");
        assert!(!d.layer("B").unwrap().frozen);
        // What a state doesn't hold stays: the description.
        s.execute("layer.set", &json!({ "name": "A", "description": "kept" })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "all" })).unwrap();
        assert_eq!(s.doc().unwrap().layer("A").unwrap().description, "kept");
    }

    /// Plotting, freezing in new viewports, linetype, lineweight, plot style and transparency each
    /// come back under their own mask bit only: a state of one bit restores that property and
    /// leaves the other five as they are.
    #[test]
    fn layer_state_restores_each_property_under_its_own_bit_only() {
        use cadcraft_doc::{Drawing, LayerState as S, Lineweight};
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "all" })).unwrap();
        let saved = s.doc().unwrap().layer_states[0].clone();
        let props = |d: &Drawing| {
            let l = d.layer("A").unwrap();
            (l.plot, l.vp_freeze_new, l.linetype.clone(), l.lineweight, l.plot_style.clone(), l.transparency)
        };
        let change = |d: &mut Drawing| {
            let l = d.layer_mut("A").unwrap();
            (l.plot, l.vp_freeze_new, l.linetype, l.lineweight, l.plot_style, l.transparency) =
                (false, true, "DASHED".into(), Lineweight::from_dxf(50), "Thick".into(), 40);
        };
        let before = props(s.doc().unwrap());
        change(s.doc_mut().unwrap());
        let after = props(s.doc().unwrap());
        for bit in [S::PLOT, S::VP_FREEZE_NEW, S::LINETYPE, S::LINEWEIGHT, S::PLOT_STYLE, S::TRANSPARENCY] {
            let name = format!("b{bit}");
            s.doc_mut().unwrap().layer_states.push(S { name: name.clone(), mask: bit | 512, ..saved.clone() });
            change(s.doc_mut().unwrap());
            s.execute("layerstate.restore", &json!({ "name": name })).unwrap();
            let mut want = after.clone();
            match bit {
                S::PLOT => want.0 = before.0,
                S::VP_FREEZE_NEW => want.1 = before.1,
                S::LINETYPE => want.2.clone_from(&before.2),
                S::LINEWEIGHT => want.3 = before.3,
                S::PLOT_STYLE => want.4.clone_from(&before.4),
                _ => want.5 = before.5,
            }
            assert_eq!(props(s.doc().unwrap()), want, "mask {bit}");
        }
    }

    #[test]
    fn rejected_layer_set_changes_nothing() {
        let mut s = Session::new();
        // Layer 0 is current; freezing it is rejected and must not apply the colour either.
        let before = s.doc().unwrap().layer("0").unwrap().clone();
        let undo = s.state().unwrap().undo.len();
        assert!(s.execute("layer.set", &json!({ "name": "0", "frozen": true, "color": 3 })).is_err());
        assert_eq!(s.doc().unwrap().layer("0").unwrap(), &before);
        assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step for a rejected call");
        // Same for a rejected rename.
        assert!(s.execute("layer.set", &json!({ "name": "0", "newName": "X", "color": 3 })).is_err());
        assert_eq!(s.doc().unwrap().layer("0").unwrap(), &before);
        assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step for a rejected call");
        // A valid colour-only edit of the current layer still applies.
        s.execute("layer.set", &json!({ "name": "0", "color": 3 })).unwrap();
        assert_ne!(s.doc().unwrap().layer("0").unwrap(), &before);
    }

    /// Names that differ only in the case of a letter, accented ones included, are one layer to a
    /// reader of the saved file: the second is refused wherever a layer is named (#4392).
    #[test]
    fn a_layer_name_that_differs_only_in_case_is_refused() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "Étage", "color": 1 })).unwrap();
        s.execute("layer.new", &json!({ "name": "Other" })).unwrap();
        let line = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].clone();
        let before = s.doc().unwrap().layers.clone();
        for (cmd, p) in [
            ("layer.new", json!({ "name": "étage", "color": 5 })),
            ("layer.set", json!({ "name": "Other", "newName": "étage" })),
            ("copytolayer", json!({ "handles": [line], "layer": "étage", "create": true })),
            ("properties.set", json!({ "handles": [line], "layer": "étage" })),
            ("laymch", json!({ "handles": [line], "layer": "étage" })),
        ] {
            // Something to redo, which a refused call leaves there.
            s.execute("line", &json!({ "points": [[5, 0], [6, 1]] })).unwrap();
            s.undo().unwrap();
            let e = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(e.contains("Étage"), "{cmd}: {e}");
            assert_eq!(*s.doc().unwrap().layers, *before, "{cmd}");
            assert_eq!(s.state().unwrap().redo.len(), 1, "{cmd} is no step of its own");
        }
        // The layer itself may change its case, unless the drawing has another of that name already.
        s.execute("layer.set", &json!({ "name": "Étage", "newName": "étage" })).unwrap();
        assert!(s.doc().unwrap().layer("étage").is_some_and(|l| l.color == cadcraft_color::Color::Index(1)));
        s.doc_mut().unwrap().layers.push(cadcraft_doc::Layer::new("Étage"));
        s.execute("layer.set", &json!({ "name": "étage", "newName": "ÉTAGE" })).unwrap_err();
    }

    #[test]
    fn delete_and_purge_keep_layers_used_by_block_definitions() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "color": 1 })).unwrap();
        s.execute("layer.current", &json!({ "name": "A" })).unwrap();
        let l = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
        s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [l], "keep": "delete" })).unwrap();
        s.execute("layer.current", &json!({ "name": "0" })).unwrap();
        s.execute("insert", &json!({ "name": "B", "at": [5, 5] })).unwrap();
        let e = s.execute("layer.delete", &json!({ "name": "A" })).unwrap_err();
        assert_eq!(e.to_string(), "Layer \"A\" was not deleted: block \"B\" has objects on it.");
        s.execute("purge", &json!({})).unwrap();
        assert!(s.doc().unwrap().layer("A").is_some());
    }

    /// #5655: objects that are only in block definitions can't be found in the drawing, so the
    /// refusal names the blocks. An object in the drawing itself comes first.
    #[test]
    fn delete_names_the_blocks_that_use_the_layer() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        let line = |s: &mut Session| {
            let h = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
            s.execute("chprop", &json!({ "handles": [h], "layer": "A" })).unwrap();
            h
        };
        let why = |s: &mut Session| s.execute("layer.delete", &json!({ "name": "a" })).unwrap_err().to_string();
        let mut told = Vec::new();
        for name in ["B1", "B2", "B3", "B4", "B5"] {
            let h = line(&mut s);
            s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [h], "keep": "delete" })).unwrap();
            told.push(why(&mut s));
        }
        assert_eq!(told[0], "Layer \"a\" was not deleted: block \"B1\" has objects on it.");
        assert_eq!(told[2], "Layer \"a\" was not deleted: blocks \"B1\", \"B2\", \"B3\" have objects on it.");
        assert_eq!(told[4], "Layer \"a\" was not deleted: blocks \"B1\", \"B2\", \"B3\" and 2 more have objects on it.");
        line(&mut s);
        assert_eq!(why(&mut s), "Layer \"a\" was not deleted: it has objects on it.");
        // In the Block Editor too, where the drawing's objects wait in a block no one can open.
        s.execute("bedit", &json!({ "name": "B1" })).unwrap();
        s.execute("erase", &json!({ "handles": s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect::<Vec<_>>() })).unwrap();
        assert_eq!(why(&mut s), "Layer \"a\" was not deleted: it has objects on it.");
    }

    /// An associative array keeps its objects in blocks no one can open. The refusal tells where
    /// the array is instead of naming them (#5655).
    #[test]
    fn delete_does_not_name_the_blocks_of_an_array() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        let line = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].clone();
        s.execute("chprop", &json!({ "handles": [line], "layer": "A" })).unwrap();
        let array = json!({ "handles": [line], "rows": 2, "cols": 3, "rowSpacing": 4, "colSpacing": 2, "associative": true });
        let array = s.execute("arrayrect", &array).unwrap()["handle"].clone();
        let why = |s: &mut Session| s.execute("layer.delete", &json!({ "name": "A" })).unwrap_err().to_string();
        assert_eq!(why(&mut s), "Layer \"A\" was not deleted: it has objects on it.");
        let block = s.execute("block", &json!({ "name": "GRID", "base": [0, 0], "handles": [array], "keep": "convert" })).unwrap();
        assert_eq!(why(&mut s), "Layer \"A\" was not deleted: block \"GRID\" has objects on it.", "{block}");
    }

    #[test]
    fn delete_says_that_a_block_no_one_uses_has_the_objects() {
        use cadcraft_doc::{Block, Entity, EntityKind, Handle, Line};
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        let kind = EntityKind::Line(Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) });
        let mut line = Entity::new(Handle(0), kind);
        line.common.layer = "A".into();
        let mut b = Block::new("*U7");
        b.entities.push(line);
        s.doc_mut().unwrap().blocks.insert("*U7".into(), std::sync::Arc::new(b));
        let e = s.execute("layer.delete", &json!({ "name": "A" })).unwrap_err();
        assert_eq!(e.to_string(), "Layer \"A\" was not deleted: a block that nothing uses has objects on it.");
    }

    /// #2860: each refusal names the layer and says why, as the Layer Properties Manager shows it.
    #[test]
    fn delete_says_which_layer_was_kept_and_why() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
        let why = |s: &mut Session, name: &str| s.execute("layer.delete", &json!({ "name": name })).unwrap_err().to_string();
        assert_eq!(why(&mut s, "0"), "Layer \"0\" was not deleted: layer 0 can't be deleted.");
        assert_eq!(why(&mut s, "defpoints"), "Layer \"defpoints\" was not deleted: the Defpoints layer can't be deleted.");
        assert_eq!(why(&mut s, "a"), "Layer \"a\" was not deleted: it is the current layer.");
        assert!(s.doc().unwrap().layer("A").is_some());
    }

    /// A session with layers A, B and C and a proxy on layer 0 whose graphics draw a line on B
    /// (#3094).
    fn proxy_on_b() -> Session {
        use cadcraft_doc::{Common, Entity, EntityKind, Handle, Line, Space, Unknown};
        let mut s = Session::new();
        for name in ["A", "B", "C"] {
            s.execute("layer.new", &json!({ "name": name })).unwrap();
        }
        let line = Entity {
            handle: Handle(0),
            common: Common { layer: "B".into(), ..Common::default() },
            kind: EntityKind::Line(Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
        };
        let proxy = EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![line] });
        s.doc_mut().unwrap().add(&Space::Model, Common::default(), proxy).unwrap();
        s
    }

    fn graphics_layer(s: &Session) -> String {
        s.doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| match &e.kind {
                cadcraft_doc::EntityKind::Unknown(u) => u.graphics.first().map(|g| g.common.layer.clone()),
                _ => None,
            })
            .unwrap()
    }

    /// As in AutoCAD, PURGE and layer.delete keep a layer only proxy graphics draw on.
    #[test]
    fn layers_proxy_graphics_draw_on_are_in_use() {
        let mut s = proxy_on_b();
        assert!(s.execute("layer.delete", &json!({ "name": "B" })).is_err());
        s.execute("purge", &json!({})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.layer("B").is_some() && d.layer("A").is_none() && d.layer("C").is_none());
    }

    /// RENAME and LAYMRG take the graphics with the layer, LAYDEL drops them to layer 0.
    #[test]
    fn rename_merge_and_laydel_move_proxy_graphics() {
        let mut s = proxy_on_b();
        s.doc_mut().unwrap().proxy_layers = vec!["0".into(), "A".into(), "B".into(), "C".into()];
        s.execute("layer.set", &json!({ "name": "B", "newName": "B2" })).unwrap();
        assert_eq!(graphics_layer(&s), "B2");
        assert_eq!(s.doc().unwrap().proxy_layers, ["0", "A", "B2", "C"]);
        s.execute("laymrg", &json!({ "from": "B2", "to": "C" })).unwrap();
        assert_eq!(graphics_layer(&s), "C");
        assert_eq!(s.doc().unwrap().proxy_layers, ["0", "A", "C", "C"]);
        s.execute("laydel", &json!({ "name": "C" })).unwrap();
        assert_eq!(graphics_layer(&s), "0");
    }

    /// The same for linetypes: PURGE keeps one only proxy graphics draw with, and RENAME takes
    /// the graphics and the file's LTYPE order with it.
    #[test]
    fn linetypes_proxy_graphics_draw_with_are_in_use_and_renamed() {
        let mut s = proxy_on_b();
        for name in ["DASHED", "HIDDEN"] {
            s.execute("linetype", &json!({ "load": name })).unwrap();
        }
        let d = s.doc_mut().unwrap();
        d.proxy_linetypes = vec!["Continuous".into(), "DASHED".into(), "HIDDEN".into()];
        let h = d.model.iter().find(|e| matches!(e.kind, cadcraft_doc::EntityKind::Unknown(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Unknown(u) = &mut e.kind {
                u.graphics[0].common.linetype = "DASHED".into();
            }
        })
        .unwrap();
        s.execute("purge", &json!({})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.linetype("DASHED").is_some() && d.linetype("HIDDEN").is_none());
        s.execute("rename", &json!({ "table": "linetype", "from": "DASHED", "to": "DASH2" })).unwrap();
        let d = s.doc().unwrap();
        let linetype = d.model.iter().find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Unknown(u) => Some(u.graphics[0].common.linetype.clone()),
            _ => None,
        });
        assert_eq!(linetype.as_deref(), Some("DASH2"));
        assert_eq!(d.proxy_linetypes, ["Continuous", "DASH2", "HIDDEN"]);
    }

    /// A refused delete changes nothing: it records no undo step, so what was undone can still
    /// be redone.
    #[test]
    fn a_refused_delete_keeps_redo() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("layer.current", &json!({ "name": "0" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 5], [10, 5]] })).unwrap();
        s.execute("undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 1);
        for name in ["A", "0", "Defpoints"] {
            s.execute("layer.delete", &json!({ "name": name })).unwrap_err();
        }
        s.execute("redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 2);
    }

    #[test]
    fn deleting_a_missing_layer_keeps_redo() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        s.execute("layer.delete", &json!({ "name": "a" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.execute("undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().model.is_empty());
        assert!(s.doc().unwrap().layer("A").is_none());
        s.execute("layer.delete", &json!({ "name": "A" })).unwrap();
        s.execute("redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 1);
        assert!(s.doc().unwrap().layer("A").is_none());
    }

    #[test]
    fn rename_repoints_paper_space_and_block_entities() {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "color": "red", "current": true })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap();
        s.execute("selectall", &json!({})).unwrap();
        s.execute("block", &json!({ "name": "Part", "base": [0, 0], "keep": "delete" })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap();
        s.execute("layer.set", &json!({ "name": "A", "newName": "B" })).unwrap();
        let d = s.doc().unwrap();
        let on_layer = |name: &str| {
            let paper = d.layouts.iter().flat_map(|l| l.entities.iter());
            let blocks = d.blocks.values().flat_map(|b| b.entities.iter());
            paper.chain(blocks).filter(|e| e.common.layer == name).count()
        };
        assert_eq!(on_layer("A"), 0);
        assert_eq!(on_layer("B"), 2);
    }
}
