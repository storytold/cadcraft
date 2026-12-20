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
    // The next number to try per generated prefix: numbers below it are taken.
    let mut next: HashMap<String, usize> = HashMap::new();
    for (name, b) in &src.blocks {
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("*MODEL_SPACE") || upper.starts_with("*PAPER_SPACE") {
            continue;
        }
        let to = if !taken.contains(&upper) {
            name.clone()
        } else if b.anonymous || name.starts_with('*') {
            let prefix: String = name.chars().take_while(|c| !c.is_ascii_digit()).collect();
            let cursor = next.entry(prefix.to_ascii_uppercase()).or_insert(1);
            match (*cursor..=1_000_000).map(|i| (i, format!("{prefix}{i}"))).find(|(_, n)| !taken.contains(&n.to_ascii_uppercase())) {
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

/// The blocks to transfer together with dynamic data. A named source graph must not be
/// mapped onto a different graph with the same name: its cached values are keyed by node ID.
/// Static name collisions keep the ordinary merge policy. Within one drawing an unchanged
/// graph stays shared, as before; a changed graph gets a new definition from the clipboard.
pub(crate) fn transfer_block_renames(
    d: &Drawing,
    src: &Drawing,
    defining: Option<&str>,
    same_drawing: bool,
) -> Result<BTreeMap<String, String>, String> {
    use cadcraft_doc::dynblock::{ObjectIndex, dynamic_block_in, is_dynamic_block_in};

    let mut out = block_renames(d, src, defining);
    // A generated name must not take another incoming block's original name either.
    let mut taken: HashSet<String> = d.blocks.keys().chain(src.blocks.keys()).chain(out.values()).map(|n| n.to_ascii_uppercase()).collect();
    taken.extend(defining.map(str::to_ascii_uppercase));
    let source = std::cell::OnceCell::new();
    let dest = std::cell::OnceCell::new();
    let mut next = HashMap::<String, usize>::new();
    for name in src.blocks.keys() {
        if name.starts_with('*') || out.contains_key(name) {
            continue;
        }
        if src.foreign.records.get(&("BLOCK_RECORD".into(), name.to_ascii_uppercase())).is_none_or(|x| x.xdict.is_none()) {
            continue;
        }
        let source = source.get_or_init(|| ObjectIndex::new(src));
        if !is_dynamic_block_in(src, source, name) {
            continue;
        }
        if same_drawing
            && let Some(model) = dynamic_block_in(src, source, name)
            && dynamic_block_in(d, dest.get_or_init(|| ObjectIndex::new(d)), name).as_ref() == Some(&model)
        {
            continue;
        }
        // Leave room for a numerical suffix, including when a file uses very long names.
        let prefix = if name.len() <= 240 { name.as_str() } else { "DYN" };
        let cursor = next.entry(prefix.to_ascii_uppercase()).or_insert(1);
        let (i, fresh) = (*cursor..=1_000_000)
            .map(|i| (i, format!("{prefix}${i}")))
            .find(|(_, n)| taken.insert(n.to_ascii_uppercase()))
            .ok_or_else(|| format!("No free name for dynamic block \"{name}\"."))?;
        *cursor = i + 1;
        out.insert(name.clone(), fresh);
    }
    Ok(out)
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

    #[test]
    fn dynamic_transfer_reserves_incoming_and_existing_names() {
        use cadcraft_doc::dynblock::{ParameterSpec, add_parameter};
        use cadcraft_doc::geom::Vec3;

        let mut d = Drawing::new_metric();
        let mut src = Drawing::new_metric();
        for name in ["Box", "Other", "Box$2"] {
            d.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        for name in ["BOX", "Other", "Box$1"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        add_parameter(&mut src, "BOX", &ParameterSpec::Point { at: Vec3::ZERO, label: None, label_at: Vec3::ZERO, grips: 1 }).unwrap();
        let renames = transfer_block_renames(&d, &src, None, false).unwrap();
        assert_eq!(renames.get("BOX").map(String::as_str), Some("BOX$3"));
        assert_eq!(renames.get("Box$1").map(String::as_str), Some("Box$1"));
        assert!(!renames.contains_key("Other"));
        assert!(!transfer_block_renames(&src, &src, None, true).unwrap().contains_key("BOX"));
    }
}
