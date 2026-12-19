//! Bringing another drawing's symbol tables and blocks into this one (INSERT of a file, IMPORT,
//! paste, COMPARE export).
//!
//! Both drawings are hostile input, so the work is linear in their sizes: names are looked up in a
//! set built once per table, and a generated block name continues from the last one allocated for
//! its prefix instead of probing every taken number again (CWE-407).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadcraft_doc::Drawing;

/// Add the entries of `theirs` whose names `ours` lacks (compared without letter case; a name that
/// exists keeps `ours`' definition). Returns how many were added.
pub(crate) fn merge_named<T: Clone>(ours: &mut Vec<T>, theirs: &[T], name: fn(&T) -> &str) -> usize {
    let mut have: HashSet<String> = ours.iter().map(|o| name(o).to_ascii_uppercase()).collect();
    let mut added = 0;
    for t in theirs {
        if have.insert(name(t).to_ascii_uppercase()) {
            ours.push(t.clone());
            added += 1;
        }
    }
    added
}

/// Which blocks of `src` to copy into `d`, and under which name: a new name keeps its own, a
/// generated (anonymous `*…`) block whose name is taken gets a fresh generated name, and a named
/// block `d` already has (or `defining`, the block being defined from `src`) keeps `d`'s
/// definition (not copied).
pub(crate) fn block_renames(d: &Drawing, src: &Drawing, defining: Option<&str>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut taken: BTreeSet<String> = d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
    taken.extend(defining.map(str::to_ascii_uppercase));
    // Preserved layout block names are taken too: an incoming block under one of
    // them would be written twice (the layout's record and the block definition)
    // and both definitions would route into the layout on reopen.
    let layout_names: std::collections::HashSet<String> = {
        // In the writer's layout order, so the reserved set is the one the
        // writer emits (active layout first, then tab order).
        let layouts = d.paper_space_layouts();
        cadcraft_doc::Layout::block_record_names(&layouts).iter().map(|n| n.to_ascii_uppercase()).collect()
    };
    taken.extend(layout_names.iter().cloned());
    // Generated destinations also stay clear of every source name, processed or
    // not: renaming `B` onto a later source block's own `B1` would then shadow
    // that block (its INSERTs would draw `B`'s geometry instead of its own).
    let src_names: std::collections::HashSet<String> = src.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
    // The next number to try per generated prefix: numbers below it are taken.
    let mut next: HashMap<String, usize> = HashMap::new();
    for (name, b) in &src.blocks {
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("*MODEL_SPACE") || upper.starts_with("*PAPER_SPACE") {
            continue;
        }
        let to = if !taken.contains(&upper) {
            name.clone()
        } else if b.anonymous || name.starts_with('*') || upper.starts_with("$TD_AUDIT_GENERATED_(") || layout_names.contains(&upper) {
            let prefix: String = name.chars().take_while(|c| !c.is_ascii_digit()).collect();
            let cursor = next.entry(prefix.to_ascii_uppercase()).or_insert(1);
            // The suffix fits the 255-byte block-name limit: the prefix is
            // truncated on a char boundary to make room for it.
            let candidate = |i: usize| {
                let suffix = i.to_string();
                let room = 255usize.saturating_sub(suffix.len());
                let mut base = prefix.clone();
                if base.len() > room {
                    let mut cut = room;
                    while cut > 0 && !base.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    base.truncate(cut);
                }
                format!("{base}{suffix}")
            };
            match (*cursor..=1_000_000)
                .map(|i| (i, candidate(i)))
                .find(|(_, n)| !taken.contains(&n.to_ascii_uppercase()) && !src_names.contains(&n.to_ascii_uppercase()))
            {
                Some((i, n)) => {
                    *cursor = i + 1;
                    n
                }
                None => continue,
            }
        } else {
            continue;
        };
        taken.insert(to.to_ascii_uppercase());
        out.insert(name.clone(), to);
    }
    out
}

/// The names the copied source blocks take, found as `Drawing::block` finds a block: a reference
/// may spell a name differently from its definition. Shared by every import path (insert-file,
/// exchange, paste) so their references remap identically.
#[derive(Default)]
pub(crate) struct Renames {
    pub(crate) exact: BTreeMap<String, String>,
    upper: BTreeMap<String, String>,
}

impl Renames {
    pub(crate) fn new(exact: BTreeMap<String, String>) -> Self {
        let mut upper = BTreeMap::new();
        for (from, to) in &exact {
            upper.entry(from.to_ascii_uppercase()).or_insert_with(|| to.clone());
        }
        Renames { exact, upper }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&String> {
        self.exact.get(name).or_else(|| self.upper.get(&name.to_ascii_uppercase()))
    }
}

/// Point the dimension styles the source brought at their renamed arrowhead blocks. The styles
/// this drawing already had (`own`, lower-case names) name this drawing's blocks.
pub(crate) fn rename_style_arrows(d: &mut Drawing, own: &BTreeSet<String>, renames: &Renames) {
    for st in d.dim_styles.iter_mut().filter(|t| !own.contains(&t.name.to_ascii_lowercase())) {
        for arrow in [&mut st.arrow_block, &mut st.arrow_block1, &mut st.arrow_block2, &mut st.leader_arrow_block] {
            if let Some(n) = renames.get(arrow.trim()) {
                arrow.clone_from(n);
            }
        }
    }
}

/// Point a copied block's array parameters at the renamed blocks: the source
/// (needed for ARRAYEDIT reset even when every item is a replacement, where no
/// surviving item names it) and any replaced items' blocks.
pub(crate) fn remap_array_refs(b: &mut cadcraft_doc::Block, renames: &Renames) {
    if let Some(array) = &mut b.array {
        if let Some(n) = renames.get(&array.source) {
            array.source = n.clone();
        }
        for item in &mut array.replaced {
            if let Some(n) = renames.get(&item.block) {
                item.block = n.clone();
            }
        }
    }
}

/// Point the arrowhead blocks a dimension's or a leader's `overrides` name at their renamed
/// blocks. Only a block that was renamed changes the value: a number naming a block that kept
/// its name stays as it was given.
pub(crate) fn rename_override_arrows(overrides: &mut serde_json::Map<String, serde_json::Value>, renames: &Renames) {
    for (key, value) in overrides.iter_mut() {
        if crate::cmd::blocks::purge::is_arrow_override(key)
            && let Some(b) = crate::cmd::blocks::purge::override_name(value)
            && let Some(n) = renames.get(&b).filter(|n| **n != b)
        {
            *value = serde_json::json!(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cadcraft_doc::{Block, Layer};

    use super::*;

    #[test]
    fn merge_keeps_ours_and_adds_the_rest_without_regard_to_case() {
        let mut ours = vec![Layer::new("Walls")];
        let theirs = vec![Layer::new("WALLS"), Layer::new("Doors"), Layer::new("doors")];
        assert_eq!(merge_named(&mut ours, &theirs, |l| &l.name), 1);
        assert_eq!(ours.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Walls", "Doors"]);
    }

    /// Many colliding anonymous blocks get consecutive names in one pass, not a rescan each.
    #[test]
    fn anonymous_collisions_take_consecutive_numbers() {
        let mut d = Drawing::new_imperial();
        let mut src = Drawing::new_imperial();
        for i in 1..=5000 {
            let mut b = Block::new(&format!("*U{i}"));
            b.anonymous = true;
            d.blocks.insert(b.name.clone(), Arc::new(b.clone()));
            src.blocks.insert(b.name.clone(), Arc::new(b));
        }
        let started = std::time::Instant::now();
        let renames = block_renames(&d, &src, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(renames.len(), 5000);
        assert_eq!(renames.get("*U1").map(String::as_str), Some("*U5001"));
        let distinct: HashSet<&String> = renames.values().collect();
        assert_eq!(distinct.len(), 5000);
        // Every new name is the next free number: nothing below 5001 is free, nothing above 10000 is needed.
        assert!(renames.values().all(|n| n.strip_prefix("*U").and_then(|i| i.parse::<u32>().ok()).is_some_and(|i| (5001..=10000).contains(&i))));
    }

    /// An ordinary incoming block whose name a destination layout holds is
    /// renamed like an anonymous one, not kept under the layout's name.
    #[test]
    fn blocks_colliding_with_layout_names_are_renamed() {
        let mut d = Drawing::new_imperial();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("*D1".into());
        d.layouts.push(second);
        let mut src = Drawing::new_imperial();
        src.blocks.insert("*D1".into(), Arc::new(Block::new("*D1")));
        let renames = block_renames(&d, &src, None);
        assert_eq!(renames.get("*D1").map(String::as_str), Some("*D2"));
    }

    /// A renamed ordinary block's destination must not swallow a later source
    /// block's own name: with `B` layout-held and source blocks `B` and `B1`,
    /// `B` renames clear of `B1` and the original `B1` keeps its name.
    #[test]
    fn generated_destinations_avoid_unprocessed_source_names() {
        let mut d = Drawing::new_imperial();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("B".into());
        d.layouts.push(second);
        let mut src = Drawing::new_imperial();
        src.blocks.insert("B".into(), Arc::new(Block::new("B")));
        src.blocks.insert("B1".into(), Arc::new(Block::new("B1")));
        let renames = block_renames(&d, &src, None);
        assert_eq!(renames.get("B").map(String::as_str), Some("B2"), "B renames clear of the source's own B1");
        assert_eq!(renames.get("B1").map(String::as_str), Some("B1"), "the original B1 keeps its name");
    }

    /// A generated-name block from the other file colliding with ours is renamed
    /// like an anonymous block, not silently dropped onto our definition.
    #[test]
    fn generated_name_collisions_are_renamed_like_anonymous_blocks() {
        let mut d = Drawing::new_imperial();
        let mut src = Drawing::new_imperial();
        d.blocks.insert("$TD_AUDIT_GENERATED_(1F3)".into(), Arc::new(Block::new("$TD_AUDIT_GENERATED_(1F3)")));
        src.blocks.insert("$TD_AUDIT_GENERATED_(1F3)".into(), Arc::new(Block::new("$TD_AUDIT_GENERATED_(1F3)")));
        let renames = block_renames(&d, &src, None);
        let renamed = renames.get("$TD_AUDIT_GENERATED_(1F3)").expect("the colliding generated block is renamed");
        assert_ne!(renamed, "$TD_AUDIT_GENERATED_(1F3)");
        assert!(renamed.starts_with("$TD_AUDIT_GENERATED_("), "renamed to {renamed}");
    }

    /// A generated destination for a name already at the 255-byte block-name
    /// limit truncates the prefix so the numeric suffix still fits.
    #[test]
    fn generated_destinations_fit_the_block_name_limit() {
        let long = "A".repeat(255);
        let mut d = Drawing::new_imperial();
        d.blocks.insert(long.clone(), Arc::new(Block::new(&long)));
        let mut src = Drawing::new_imperial();
        let mut b = Block::new(&long);
        b.anonymous = true;
        src.blocks.insert(long.clone(), Arc::new(b));
        let renames = block_renames(&d, &src, None);
        let to = renames.get(&long).expect("the colliding block is renamed");
        assert!(to.len() <= 255, "destination fits the limit: {} bytes", to.len());
        assert_ne!(to, &long);
    }

    /// Rename lookups resolve a differently-cased reference to the renamed
    /// definition (DXF names are case-insensitive; spellings survive reading).
    #[test]
    fn renames_resolve_case_insensitively() {
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        assert_eq!(r.get("B").map(String::as_str), Some("B1"));
        assert_eq!(r.get("b").map(String::as_str), Some("B1"));
        assert_eq!(r.get("C"), None);
    }

    /// Copied dimension styles follow block renames in their arrow fields;
    /// styles the destination already had keep naming its own blocks.
    #[test]
    fn style_arrows_follow_renames_except_own_styles() {
        let mut d = Drawing::new_imperial();
        d.dim_styles.first_mut().unwrap().arrow_block = "B".into();
        let mut copied = d.dim_styles.first().unwrap().clone();
        copied.name = "Copied".into();
        copied.arrow_block = "B".into();
        copied.arrow_block1 = "b".into();
        d.dim_styles.push(copied);
        let own: BTreeSet<String> = d.dim_styles.iter().take(1).map(|s| s.name.to_ascii_lowercase()).collect();
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        rename_style_arrows(&mut d, &own, &r);
        assert_eq!(d.dim_styles.len(), 2);
        assert_eq!(d.dim_styles[0].arrow_block, "B", "own style untouched");
        assert_eq!(d.dim_styles[1].arrow_block, "B1", "copied style follows the rename");
        assert_eq!(d.dim_styles[1].arrow_block1, "B1", "differently-cased reference follows too");
    }

    /// Only arrow overrides naming renamed blocks change; other values stay.
    #[test]
    fn override_arrows_follow_renames() {
        use serde_json::json;
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        let mut o = serde_json::Map::new();
        o.insert("arrowBlock1".to_string(), json!("B"));
        o.insert("arrowBlock2".to_string(), json!("b"));
        o.insert("dimtxsty".to_string(), json!("Standard"));
        rename_override_arrows(&mut o, &r);
        assert_eq!(o["arrowBlock1"], json!("B1"));
        assert_eq!(o["arrowBlock2"], json!("B1"));
        assert_eq!(o["dimtxsty"], json!("Standard"));
    }
}
