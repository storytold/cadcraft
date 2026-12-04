//! Layer states from LISP (#3001): AutoCAD's `layerstate-save`, `-restore`, `-has`, `-delete`,
//! `-rename` and `-getnames`, and BricsCAD's `vl-layerstates-save`, `-restore`, `-has`,
//! `-delete`, `-rename` and `-list`.
//!
//! They act on the drawing's saved layer states (`Drawing::layer_states`, the store LAYERSTATE and
//! the DXF and DWG files use), through the same lookup and restore as LAYERSTATE: a state keeps the
//! mask of the properties a restore sets. CADCraft keeps no viewport overrides with a state, so
//! viewport arguments are accepted and ignored; AutoCAD's restore flag 4 (restore as viewport
//! overrides) with a viewport gives nil. The snapshot states the named views keep (`*VIEW name`)
//! are not listed and can't be touched here.

use cadcraft_doc::{Drawing, LayerState};

use super::LispError;
use super::drawing::arity;
use super::eval::{Ctx, Flow};
use super::value::Value;
use crate::cmd::layer::{restore_state, state_index};

/// Saved states a drawing keeps through LISP; a loop that names states forever stops here.
const MAX_STATES: usize = 4096;

/// The bit no layer property of CADCraft's toggles, set in every mask AutoCAD saves.
const NO_PROPERTY: u32 = 512;

fn flow(v: Value) -> Result<Flow, LispError> {
    Ok(Flow::Value(v))
}

fn truth(b: bool) -> Value {
    if b { Value::t() } else { Value::Nil }
}

/// A state name: a string, or (as BricsCAD allows) a symbol.
fn state_name(v: &Value) -> Result<String, LispError> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        Value::Sym(s) => Ok(s.name().to_string()),
        other => Err(LispError::bad_arg("stringp", other)),
    }
}

/// An optional integer argument; absent or nil is `None`.
fn int_arg(v: Option<&Value>) -> Result<Option<i32>, LispError> {
    match v {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Int(i)) => Ok(Some(*i)),
        Some(other) => Err(LispError::bad_arg("fixnump", other)),
    }
}

/// A usable state name: not empty, not a hidden (`*`) name, none of the characters symbol table
/// names can't hold.
fn valid_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.trim().starts_with('*') && !n.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c))
}

/// The saved state called `name`: as it is spelled, else without the blanks around it.
fn position(d: &Drawing, name: &str) -> Option<usize> {
    let shown = |i: &usize| d.layer_states.get(*i).is_some_and(|st| !st.name.starts_with('*'));
    state_index(d, name).filter(shown).or_else(|| state_index(d, name.trim()).filter(shown))
}

/// The state called `name` of the current drawing, looked up without marking the drawing changed:
/// a call that finds nothing must not record an undo step, which would clear redo.
fn find(ctx: &Ctx<'_>, name: &str) -> Option<LayerState> {
    let d = ctx.s.doc().ok()?;
    d.layer_states.get(position(d, name)?).cloned()
}

/// What a restore does to the drawing's layers that the state doesn't hold.
#[derive(Clone, Copy, Default)]
struct Others {
    off: bool,
    freeze: bool,
}

/// Restore `st`, and turn off or freeze the layers it doesn't hold as `others` says. The current
/// layer is never frozen.
fn apply(d: &mut Drawing, st: &LayerState, others: Others) {
    restore_state(d, st);
    if !others.off && !others.freeze {
        return;
    }
    let held: std::collections::HashSet<String> = st.layers.iter().map(|l| l.name.to_ascii_lowercase()).collect();
    let current = d.header.str("CLAYER", "0");
    for l in d.layers.iter_mut().filter(|l| !held.contains(&l.name.to_ascii_lowercase())) {
        if others.off {
            l.on = false;
        }
        if others.freeze && !l.name.eq_ignore_ascii_case(&current) {
            l.frozen = true;
        }
    }
}

/// The mask a `layerstate-save` keeps; `None` for bits that name no layer property.
fn save_mask(mask: Option<i32>) -> Option<u32> {
    match mask {
        None | Some(-1) => Some(LayerState::ALL),
        Some(m) => u32::try_from(m).ok().filter(|m| m & !LayerState::ALL == 0).map(|m| m | NO_PROPERTY),
    }
}

/// A BricsCAD property mask; `None` (or any of -1, 1023 and 65535) is every property.
fn bricscad_mask(mask: Option<i32>) -> Option<u32> {
    match mask {
        None | Some(-1 | 1023 | 65535) => Some(LayerState::ALL),
        Some(m) => u32::try_from(m).ok().map(|m| m & LayerState::ALL),
    }
}

/// `(layerstate-save name mask viewport)`: T when the layers are saved as `name` (a state of that
/// name is replaced), nil when the name or the mask is unusable. A restore sets the properties the
/// mask names; an absent or nil mask is every property.
pub fn save(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    save_as(ctx, &a, save_mask)
}

/// `(vl-layerstates-save name [mask [viewport]])`, BricsCAD's.
pub fn vl_save(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    save_as(ctx, &a, |m| bricscad_mask(m).map(|m| m | NO_PROPERTY))
}

fn save_as(ctx: &mut Ctx<'_>, a: &[Value], mask: impl Fn(Option<i32>) -> Option<u32>) -> Result<Flow, LispError> {
    arity(a, 1, 3)?;
    let name = state_name(&a[0])?;
    let Some(mask) = mask(int_arg(a.get(1))?) else { return flow(Value::Nil) };
    if !valid_name(&name) {
        return flow(Value::Nil);
    }
    let Ok(d) = ctx.s.doc() else { return flow(Value::Nil) };
    let at = position(d, &name);
    if at.is_none() && d.layer_states.len() >= MAX_STATES {
        return flow(Value::Nil);
    }
    // A state saved again keeps its own name: `" base "` must not become a second `"base"`.
    let stored = at.and_then(|i| d.layer_states.get(i)).map_or_else(|| name.trim().to_string(), |st| st.name.clone());
    let Ok(d) = ctx.s.doc_mut() else { return flow(Value::Nil) };
    let state = LayerState { mask, ..LayerState::new(&stored, d.layers.clone(), d.header.str("CLAYER", "0")) };
    match at.and_then(|i| d.layer_states.get_mut(i)) {
        Some(slot) => *slot = state,
        None => d.layer_states.push(state),
    }
    ctx.s.touch();
    flow(Value::t())
}

/// `(layerstate-restore name viewport [restoreflags])`: put the state's layers back. Flag 1 turns
/// off and flag 2 freezes the layers the state doesn't hold; flag 4 (as viewport overrides) with
/// a viewport is nil, as CADCraft keeps no viewport overrides. The state's layer names, nil when
/// there is no such state or it holds no layers.
pub fn restore(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 3)?;
    let name = state_name(&a[0])?;
    let flags = int_arg(a.get(2))?.unwrap_or(0);
    if flags & 4 != 0 && a.get(1).is_some_and(|v| !matches!(v, Value::Nil)) {
        return flow(Value::Nil);
    }
    let Some(st) = find(ctx, &name) else { return flow(Value::Nil) };
    let Ok(d) = ctx.s.doc_mut() else { return flow(Value::Nil) };
    apply(d, &st, Others { off: flags & 1 != 0, freeze: flags & 2 != 0 });
    ctx.s.touch();
    flow(Value::list(st.layers.iter().map(|l| Value::str(&l.name)).collect::<Vec<_>>()))
}

/// `(vl-layerstates-restore name [mask [viewport [undefaction]]])`, BricsCAD's: put back those
/// of the state's properties the mask names (all of them when it is absent, nil, -1, 1023 or
/// 65535); `undefaction` 1 turns off and 2 freezes the layers the state doesn't hold. T, or nil
/// when there is no such state.
pub fn vl_restore(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 4)?;
    let name = state_name(&a[0])?;
    let Some(mask) = bricscad_mask(int_arg(a.get(1))?) else { return flow(Value::Nil) };
    let undef = int_arg(a.get(3))?.unwrap_or(0);
    let Some(mut st) = find(ctx, &name) else { return flow(Value::Nil) };
    st.mask &= mask;
    let Ok(d) = ctx.s.doc_mut() else { return flow(Value::Nil) };
    apply(d, &st, Others { off: undef == 1, freeze: undef == 2 });
    ctx.s.touch();
    flow(Value::t())
}

/// `(layerstate-has name)`: T when a state of that name is saved.
pub fn has(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let name = state_name(&a[0])?;
    flow(truth(ctx.s.doc().is_ok_and(|d| position(d, &name).is_some())))
}

/// `(layerstate-delete name)`: T when the state is deleted, nil when there is none.
pub fn delete(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let name = state_name(&a[0])?;
    let Some(i) = ctx.s.doc().ok().and_then(|d| position(d, &name)) else { return flow(Value::Nil) };
    let Ok(d) = ctx.s.doc_mut() else { return flow(Value::Nil) };
    if i < d.layer_states.len() {
        d.layer_states.remove(i);
    }
    ctx.s.touch();
    flow(Value::t())
}

/// `(layerstate-getnames [hidden [xref]])`, `(vl-layerstates-list)`: the saved state names, nil
/// when there are none. CADCraft keeps no hidden or xref states apart from the named views' own,
/// so the arguments are accepted and ignored.
pub fn getnames(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 2)?;
    let names: Vec<Value> = ctx
        .s
        .doc()
        .map(|d| d.layer_states.iter().filter(|st| !st.name.starts_with('*')).map(|st| Value::str(&st.name)).collect())
        .unwrap_or_default();
    flow(Value::list(names))
}

/// `(layerstate-rename old new)`: T when renamed; nil when there is no `old`, `new` is unusable
/// or another state has that name.
pub fn rename(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let (old, new) = (state_name(&a[0])?, state_name(&a[1])?);
    if !valid_name(&new) {
        return flow(Value::Nil);
    }
    let Ok(d) = ctx.s.doc() else { return flow(Value::Nil) };
    let Some(i) = position(d, &old) else { return flow(Value::Nil) };
    // The name is stored without its blanks, so that is the name another state must not have.
    let other = |j: usize| j != i;
    if position(d, &new).is_some_and(other) || state_index(d, new.trim()).is_some_and(other) {
        return flow(Value::Nil);
    }
    let Ok(d) = ctx.s.doc_mut() else { return flow(Value::Nil) };
    if let Some(st) = d.layer_states.get_mut(i) {
        st.name = new.trim().to_string();
    }
    ctx.s.touch();
    flow(Value::t())
}
