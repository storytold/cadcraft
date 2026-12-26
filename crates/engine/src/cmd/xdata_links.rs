//! The handles in the xdata (group 1005) of objects copied into another drawing.

use std::collections::BTreeMap;

use cadcraft_doc::{EntityStore, Handle, RawTag};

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
/// before. Any other becomes 0 ([`remap_handles`]). A room label's own link is left to
/// [`relink`](crate::cmd::blocks::roomtag::relink).
pub(super) fn follow(store: &mut EntityStore, copies: &BTreeMap<Handle, Handle>, stays: impl Fn(Handle) -> bool) {
    for h in copies.values() {
        if store.get(*h).is_some_and(|e| e.common.xdata.iter().any(|t| t.code == 1005)) {
            store.modify(*h, |e| {
                remap_handles(&mut e.common.xdata, true, |old| if stays(old) { Some(old) } else { copies.get(&old).copied() });
            });
        }
    }
}
