//! Groups of MTEXT records that the model does not hold, kept as read
//! ([`cadcraft_doc::foreign::KeptGroups`]) and written back while the entity is still as it was
//! read (#4182).
//!
//! The reader takes them from the file's records once the drawing is built, with a fingerprint
//! of the model fields they describe. The writer compares the entity it is about to write with
//! that fingerprint: equal, the kept groups stand in for what the model would have written;
//! different (the entity was edited), the entity is written from the model.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use cadcraft_doc::foreign::KeptGroups;
use cadcraft_doc::{MText, RawTag};
use craft_dxf::Tag;

fn raw(t: &Tag) -> RawTag {
    RawTag { code: t.code, value: t.str() }
}

fn finish(h: DefaultHasher) -> u64 {
    h.finish()
}

/// The model fields an MTEXT's defined height and extents (groups 46, 42, 43) depend on. The
/// insertion point, rotation and attachment do not change them, so a moved or rotated text keeps
/// them.
pub(crate) fn mtext_fingerprint(t: &MText) -> u64 {
    let mut h = DefaultHasher::new();
    t.contents.hash(&mut h);
    t.style.hash(&mut h);
    for v in [t.height, t.width, t.line_spacing] {
        v.to_bits().hash(&mut h);
    }
    t.line_spacing_exact.hash(&mut h);
    format!("{:?}", t.columns).hash(&mut h);
    finish(h)
}

/// An MTEXT's groups outside the model: its drawing direction (72) when it is not "by style"
/// (5), which holds whatever is edited, and its defined height (46) and extents (42, 43), which
/// hold while its text, style and size do. `tags` are the record's groups after the type.
pub(crate) fn mtext_groups(tags: &[Tag], t: &MText) -> Option<KeptGroups> {
    let own = crate::dxf_read::mtext_dxf::before_columns(tags);
    let first = |code: i32| own.iter().find(|x| x.code == code);
    let always: Vec<RawTag> = first(72).filter(|x| x.i64() != 5).map(raw).into_iter().collect();
    let sized: Vec<RawTag> = [46, 42, 43].into_iter().filter_map(first).map(raw).collect();
    if always.is_empty() && sized.is_empty() {
        return None;
    }
    let parts = if sized.is_empty() { Vec::new() } else { vec![(0, sized)] };
    Some(KeptGroups { fingerprint: mtext_fingerprint(t), always, parts })
}
