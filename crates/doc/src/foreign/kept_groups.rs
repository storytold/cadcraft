//! Model fingerprints for retained text and multileader data.

use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::{Drawing, Entity, EntityKind, MLeader, MText, TextStyle};

/// The model fields an MTEXT's defined height and extents (groups 46, 42, 43) depend on. The
/// insertion point, rotation and attachment do not change them, so a moved or rotated text keeps
/// them. `style` is the text style the MTEXT names, as the drawing has it: a style whose font or
/// width factor changed lays the same text out differently.
pub fn mtext_fingerprint(t: &MText, style: Option<&TextStyle>) -> u64 {
    let mut h = DefaultHasher::new();
    t.contents.hash(&mut h);
    t.style.hash(&mut h);
    format!("{style:?}").hash(&mut h);
    for v in [t.height, t.width, t.line_spacing] {
        v.to_bits().hash(&mut h);
    }
    t.line_spacing_exact.hash(&mut h);
    format!("{:?}", t.columns).hash(&mut h);
    h.finish()
}

/// A multileader's whole model, the multileader style it names (its landing gap is one of the
/// groups kept) and the text styles it lays its text out with: the one its own text names and
/// the one its multileader style names, and the base of the block it holds as content.
pub fn mleader_fingerprint(d: &Drawing, m: &MLeader) -> u64 {
    mleader_snapshot(d, m).0
}

/// The fingerprint and whether each of its referenced records exists.
fn mleader_snapshot(d: &Drawing, m: &MLeader) -> (u64, [bool; 4]) {
    let mut h = DefaultHasher::new();
    format!("{m:?}").hash(&mut h);
    let style = d.mleader_styles.iter().find(|s| s.name.eq_ignore_ascii_case(&m.style));
    format!("{style:?}").hash(&mut h);
    let own_text = m.text.as_ref().map(|t| d.text_styles.by_name(&t.style));
    let style_text = style.map(|s| d.text_styles.by_name(&s.text_style));
    for text in [own_text, style_text].into_iter().flatten() {
        format!("{text:?}").hash(&mut h);
    }
    // The matrix of block content (group 47) is made from the block's base.
    let base = m.block.as_ref().and_then(|b| d.block(&b.block)).map(|b| b.base);
    format!("{base:?}").hash(&mut h);
    (h.finish(), [style.is_some(), own_text.flatten().is_some(), style_text.flatten().is_some(), base.is_some()])
}

/// Carry the retained MTEXT and MULTILEADER fingerprints through a symbol-only rename.
/// Call after renaming both the symbols and their uses. The drawing keeps its entity handles.
/// A reference that starts or stops resolving can change the layout and needs fresh groups.
/// An already stale snapshot stays stale, even if its fingerprint matches after the rename.
pub fn carry_renamed_kept_groups(d: &mut Drawing, before: &Drawing) {
    if d.foreign.kept.is_empty() {
        return;
    }
    let old: HashMap<_, _> = all_entities(before)
        .filter(|e| {
            matches!(e.kind, EntityKind::MText(_) | EntityKind::MLeader(_)) && d.foreign.kept.get(&e.handle).is_some_and(|k| !k.parts.is_empty())
        })
        .map(|e| (e.handle, &e.kind))
        .collect();
    let updates: Vec<_> = all_entities(d)
        .filter_map(|e| {
            let (old, new, same_refs) = match (*old.get(&e.handle)?, &e.kind) {
                (EntityKind::MText(a), EntityKind::MText(b)) => {
                    let sa = before.text_styles.by_name(&a.style);
                    let sb = d.text_styles.by_name(&b.style);
                    (mtext_fingerprint(a, sa), mtext_fingerprint(b, sb), sa.is_some() == sb.is_some())
                }
                (EntityKind::MLeader(a), EntityKind::MLeader(b)) => {
                    let (old, old_refs) = mleader_snapshot(before, a);
                    let (new, new_refs) = mleader_snapshot(d, b);
                    (old, new, old_refs == new_refs)
                }
                _ => return None,
            };
            let stored = d.foreign.kept.get(&e.handle)?.fingerprint;
            if old != new && stored == old && same_refs {
                Some((e.handle, Some(new)))
            } else if old != new && stored == new {
                Some((e.handle, None))
            } else {
                None
            }
        })
        .collect();
    if !updates.is_empty() {
        let kept = &mut Arc::make_mut(&mut d.foreign).kept;
        for (h, fingerprint) in updates {
            if let Some(groups) = kept.get_mut(&h) {
                match fingerprint {
                    Some(fingerprint) => groups.fingerprint = fingerprint,
                    None => groups.parts.clear(),
                }
            }
        }
    }
}

fn all_entities(d: &Drawing) -> impl Iterator<Item = &Entity> {
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().map(|b| &b.entities))
        .flat_map(|s| s.iter().map(Arc::as_ref))
}
