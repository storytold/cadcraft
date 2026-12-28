//! The handles in the xdata (group 1005) of objects copied into another drawing.

use std::collections::BTreeMap;
use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityStore, Handle, RawTag};

/// Point each group 1005 handle in `xdata` at what `lookup` gives for it. A handle of an object the
/// drawing does not have becomes 0, no object, so it never names an unrelated one there.
/// `linked`: the room label link is live, [`relink`](crate::cmd::blocks::roomtag::relink) wrote it.
pub(super) fn remap_handles(xdata: &mut [RawTag], linked: bool, lookup: impl Fn(Handle) -> Option<Handle>) {
    let mut skip = false;
    for t in xdata {
        if t.code == 1001 {
            skip = linked && t.value.trim().eq_ignore_ascii_case(crate::cmd::blocks::roomtag::APP);
        } else if t.code == 1005 && !skip {
            t.value = Handle::parse_hex(t.value.trim()).and_then(&lookup).unwrap_or(Handle(0)).hex();
        }
    }
}

/// Point the xdata handles of the objects of `store` that are among the `copies` (old handle to
/// new) at the copies of what they named. `stays`: this handle names the same object here as
/// before. Any other becomes 0 ([`remap_handles`]).
pub(super) fn follow(store: &mut EntityStore, copies: &BTreeMap<Handle, Handle>, stays: impl Fn(Handle) -> bool) {
    follow_among(store, copies.values().copied(), copies, stays);
}

/// [`follow`] for the `objects` of `store`.
fn follow_among(
    store: &mut EntityStore,
    objects: impl IntoIterator<Item = Handle>,
    copies: &BTreeMap<Handle, Handle>,
    stays: impl Fn(Handle) -> bool,
) {
    for h in objects {
        if store.get(h).is_some_and(|e| has_handles(e)) {
            store.modify(h, |e| {
                let linked = crate::cmd::blocks::roomtag::is_linked(e);
                remap_handles(&mut e.common.xdata, linked, |old| if stays(old) { Some(old) } else { copies.get(&old).copied() });
            });
        }
    }
}

/// [`follow`] in the blocks `names` of `d`, whose objects are all copies.
pub(super) fn follow_in_blocks<'a>(
    d: &mut Drawing,
    names: impl IntoIterator<Item = &'a String>,
    copies: &BTreeMap<Handle, Handle>,
    stays: impl Fn(Handle) -> bool,
) {
    for name in names {
        let Some(b) = d.blocks.get_mut(name) else { continue };
        let linked: Vec<Handle> = b.entities.iter().filter(|e| has_handles(e)).map(|e| e.handle).collect();
        if !linked.is_empty() {
            follow_among(&mut Arc::make_mut(b).entities, linked, copies, &stays);
        }
    }
}

pub(super) fn has_handles(e: &Entity) -> bool {
    e.common.xdata.iter().any(|t| t.code == 1005)
}
