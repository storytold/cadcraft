//! What is kept for an object that is copied inside its own drawing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{Foreign, ForeignExtra, ForeignKey, ForeignObject, data_store_owner, data_store_records, is_handle_group};
use crate::{Handle, RawTag};

/// Point the handles in `tags` ([`is_handle_group`]) that name one of `links` (old handle to new)
/// at the new one. The others stay: they name what a copy shares with its original (a material, a
/// scale, a block).
pub fn follow_handles(tags: &mut [RawTag], links: &BTreeMap<Handle, Handle>) {
    for t in tags.iter_mut().filter(|t| is_handle_group(t.code)) {
        if let Some(to) = Handle::parse_hex(t.value.trim()).and_then(|h| links.get(&h)) {
            t.value = to.hex();
        }
    }
}

/// `x` as a copy has it. An extension dictionary that is not kept has no copy, and what outside
/// `links` reacts to the original does not react to its copy.
fn copied(x: &ForeignExtra, links: &BTreeMap<Handle, Handle>) -> ForeignExtra {
    let mut x = x.clone();
    x.xdict = x.xdict.and_then(|h| links.get(&h).copied());
    x.reactors = x.reactors.iter().filter_map(|h| links.get(h).copied()).collect();
    for tags in [&mut x.xdata, &mut x.props, &mut x.tail] {
        follow_handles(tags, links);
    }
    x
}

/// The record key of the same attribute of the reference's copy, when `key` is an attribute's: it is
/// known by its reference's handle, its tag and its place.
fn attribute_of_copy(key: &ForeignKey, copies: &BTreeMap<Handle, Handle>) -> Option<ForeignKey> {
    let (insert, rest) = key.1.split_once('/').filter(|_| key.0 == "ATTRIB")?;
    let to = copies.get(&Handle::parse_hex(insert)?)?;
    Some((key.0.clone(), format!("{}/{rest}", to.hex())))
}

fn copy_attribute_baselines<T: Clone>(entries: &mut BTreeMap<ForeignKey, T>, copies: &BTreeMap<Handle, Handle>) {
    let added: Vec<_> = entries.iter().filter_map(|(key, value)| Some((attribute_of_copy(key, copies)?, value.clone()))).collect();
    entries.extend(added);
}

/// Take the entry `key` out of a dictionary's groups.
fn without_entry(tags: &mut Vec<RawTag>, key: &str) {
    if let Some(at) = tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(key)) {
        let end = tags.get(at + 1).map_or(at + 1, |t| if matches!(t.code, 350 | 360) { at + 2 } else { at + 1 });
        tags.drain(at..end);
    }
}

/// The objects `tags` owns.
fn owned_by(tags: &[RawTag]) -> impl Iterator<Item = Handle> {
    tags.iter().filter(|t| matches!(t.code, 350 | 360)).filter_map(|t| Handle::parse_hex(t.value.trim()))
}

/// The objects `roots` and all they own, each once, however many they are: what is left out here is
/// lost with the original.
fn whole_trees<'a>(index: &BTreeMap<Handle, &'a ForeignObject>, roots: impl IntoIterator<Item = Handle>) -> Vec<&'a ForeignObject> {
    let mut objects = Vec::new();
    let mut owned: VecDeque<Handle> = roots.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(h) = owned.pop_front() {
        if let Some(o) = index.get(&h)
            && seen.insert(h)
        {
            objects.push(*o);
            owned.extend(owned_by(&o.tags));
        }
    }
    objects
}

/// A data store with the records of `solids` alone; empty when it has none of them.
fn geometry_of(store: &[RawTag], solids: &BTreeSet<Handle>) -> Vec<RawTag> {
    let records = data_store_records(store);
    let is_record = |r: &[RawTag]| r.first().is_some_and(|t| t.value.trim().eq_ignore_ascii_case("ACDSRECORD"));
    let kept = |r: &[RawTag]| data_store_owner(r).and_then(|t| Handle::parse_hex(t.value.trim())).is_some_and(|h| solids.contains(&h));
    if !records.iter().any(|r| is_record(r) && kept(r)) {
        return Vec::new();
    }
    let head = store.len() - records.iter().map(|r| r.len()).sum::<usize>().min(store.len());
    let rest = records.into_iter().filter(|r| !is_record(r) || kept(r)).flatten();
    store.iter().take(head).chain(rest).cloned().collect()
}

impl Foreign {
    /// Keep for the copies of objects (`copies`: an object of this drawing to its copy in it) what
    /// is kept for the objects themselves: colour book colours and other properties, texts and
    /// references as they were read, the data of attributes, the geometry of solids in the data
    /// store, and extension dictionaries (fields, the values of a dynamic block reference), whose
    /// objects are copied under handles from `fresh`. What names a copied object names its copy.
    /// `copies` gains what else has a copy: the objects of the dictionaries, and the attributes that
    /// something names.
    pub fn keep_for_copies(&mut self, copies: &mut BTreeMap<Handle, Handle>, mut fresh: impl FnMut() -> Handle) {
        // An attribute's own handle, which its dictionary names as the owner, stands for the
        // attribute of the copied reference under a handle of its own.
        let owners: Vec<(Handle, ForeignKey)> = self.targets.iter().filter_map(|(h, k)| Some((*h, attribute_of_copy(k, copies)?))).collect();
        for (old, key) in owners {
            self.targets.insert(*copies.entry(old).or_insert_with(&mut fresh), key);
        }
        let attribs: Vec<(ForeignKey, ForeignExtra)> =
            self.records.iter().filter_map(|(k, x)| Some((attribute_of_copy(k, copies)?, x.clone()))).collect();
        let entities: Vec<(Handle, ForeignExtra)> = copies.iter().filter_map(|(from, to)| Some((*to, self.entities.get(from)?.clone()))).collect();
        let roots: Vec<Handle> = entities.iter().map(|(_, x)| x).chain(attribs.iter().map(|(_, x)| x)).filter_map(|x| x.xdict).collect();
        self.copy_dictionaries(&roots, copies, fresh);
        self.entities.extend(entities.iter().map(|(to, x)| (*to, copied(x, copies))).filter(|(_, x)| !x.is_empty()));
        self.records.extend(attribs.iter().map(|(key, x)| (key.clone(), copied(x, copies))));
        // Keep the values as read, even if the editor has since changed what the field displays.
        copy_attribute_baselines(&mut self.attrib_values, copies);
        copy_attribute_baselines(&mut self.attrib_contents, copies);
        for (from, to) in &*copies {
            if let Some(value) = self.text_values.get(from).cloned() {
                self.text_values.insert(*to, value);
            }
            if let Some(contents) = self.attdef_contents.get(from).cloned() {
                self.attdef_contents.insert(*to, contents);
            }
            if let Some(fits) = self.text_fits.get(from).cloned() {
                self.text_fits.insert(*to, fits);
            }
            if let Some(tag) = self.text_fit_tags.get(from).cloned() {
                self.text_fit_tags.insert(*to, tag);
            }
            if let Some(placed) = self.placements.get(from).cloned() {
                self.placements.insert(*to, placed);
            }
            if let Some(table) = self.tables.get(from).cloned() {
                self.tables.insert(*to, table);
            }
        }
        self.copy_geometry(copies);
    }

    /// What is kept for objects of this drawing that are written to a drawing of their own, for
    /// their `copies` there (this drawing's object to its copy, as [`Foreign::keep_for_copies`]
    /// takes them). No handle of the copies or from `fresh` may be one of this drawing's. A record
    /// that names something else of this drawing keeps its handle, which saving clears when the
    /// other drawing has no such object. A reference to a dynamic block leaves what says so
    /// behind: the other drawing has only the block it shows.
    pub fn for_copies_elsewhere(&self, copies: &mut BTreeMap<Handle, Handle>, mut fresh: impl FnMut() -> Handle) -> Foreign {
        fn of<T: Clone>(all: &BTreeMap<Handle, T>, copies: &BTreeMap<Handle, Handle>) -> BTreeMap<Handle, T> {
            copies.keys().filter_map(|h| Some((*h, all.get(h)?.clone()))).collect()
        }
        let mut out = Foreign {
            entities: of(&self.entities, copies),
            records: self.records.iter().filter(|(k, _)| attribute_of_copy(k, copies).is_some()).map(|(k, x)| (k.clone(), x.clone())).collect(),
            text_fits: of(&self.text_fits, copies),
            text_fit_tags: of(&self.text_fit_tags, copies),
            placements: of(&self.placements, copies),
            tables: of(&self.tables, copies),
            targets: self.targets.clone(),
            target_spellings: self.target_spellings.clone(),
            data_store: self.data_store.clone(),
            classes: self.classes.clone(),
            complete_class_table: self.complete_class_table,
            class_order: self.class_order.clone(),
            version: self.version.clone(),
            older_styles: self.older_styles,
            ..Foreign::default()
        };
        // The originals of what is copied, which only this drawing has.
        let index = self.object_index();
        let roots: BTreeSet<Handle> = out.entities.values().chain(out.records.values()).filter_map(|x| x.xdict).collect();
        for dictionary in roots.iter().filter_map(|h| index.get(h)) {
            let mut dictionary = ForeignObject::clone(dictionary);
            without_entry(&mut dictionary.tags, "AcDbBlockRepresentation");
            out.objects.push(dictionary);
        }
        let owned: Vec<Handle> = out.objects.iter().flat_map(|o| owned_by(&o.tags)).collect();
        out.objects.extend(whole_trees(&index, owned).into_iter().filter(|o| !roots.contains(&o.handle)).cloned());
        let originals = out.objects.len();
        out.keep_for_copies(copies, &mut fresh);
        out.objects.drain(..originals);
        let new: BTreeSet<Handle> = copies.values().copied().collect();
        out.entities.retain(|h, _| new.contains(h));
        out.text_fits.retain(|h, _| new.contains(h));
        out.text_fit_tags.retain(|h, _| new.contains(h));
        out.placements.retain(|h, _| new.contains(h));
        out.tables.retain(|h, _| new.contains(h));
        out.records.retain(|k, _| !self.records.contains_key(k));
        out.data_store = geometry_of(&out.data_store, &new);
        if out.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("FIELD")) {
            out.adopt_field_list(self, fresh(), fresh());
        }
        out
    }

    /// Copy the dictionaries `roots` with what they own; `links` gains each object's copy.
    fn copy_dictionaries(&mut self, roots: &[Handle], links: &mut BTreeMap<Handle, Handle>, mut fresh: impl FnMut() -> Handle) {
        let index = self.object_index();
        // An object two dictionaries own is copied once.
        let objects = whole_trees(&index, roots.iter().copied());
        for o in &objects {
            links.entry(o.handle).or_insert_with(&mut fresh);
        }
        let copies: Vec<ForeignObject> = objects
            .into_iter()
            .filter_map(|o| {
                let mut copy = ForeignObject { handle: *links.get(&o.handle)?, ..o.clone() };
                follow_handles(&mut copy.tags, links);
                copy.tags.iter_mut().filter(|t| t.code == 5).for_each(|t| t.value = copy.handle.hex());
                Some(copy)
            })
            .collect();
        self.objects.extend(copies);
    }

    /// Copy the data store's records of the solids in `copies`.
    fn copy_geometry(&mut self, copies: &BTreeMap<Handle, Handle>) {
        let mut added = Vec::new();
        for rec in data_store_records(&self.data_store) {
            let is_record = rec.first().is_some_and(|t| t.value.trim().eq_ignore_ascii_case("ACDSRECORD"));
            let owner = data_store_owner(rec).and_then(|t| Handle::parse_hex(t.value.trim()));
            if is_record && owner.is_some_and(|h| copies.contains_key(&h)) {
                let mut rec = rec.to_vec();
                follow_handles(&mut rec, copies);
                added.extend(rec);
            }
        }
        self.data_store.extend(added);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(groups: &[(i32, &str)]) -> Vec<RawTag> {
        groups.iter().map(|(c, v)| RawTag { code: *c, value: (*v).into() }).collect()
    }

    fn value(tags: &[RawTag], code: i32) -> Vec<String> {
        tags.iter().filter(|t| t.code == code).map(|t| t.value.clone()).collect()
    }

    /// A copied reference's attribute and a copied solid have what the original's have, each naming
    /// its own; what both share is still shared.
    #[test]
    fn attributes_and_solids_of_copies_have_their_own_data() {
        let (insert, solid) = (Handle(0x10), Handle(0x11));
        let mut f = Foreign::default();
        let key = |insert: &str| ("ATTRIB".to_string(), format!("{insert}/ROOM/0"));
        f.targets.insert(Handle(0x12), key("10"));
        f.records.insert(key("10"), ForeignExtra { xdict: Some(Handle(0x40)), props: tags(&[(347, "50")]), ..Default::default() });
        f.objects.push(ForeignObject {
            handle: Handle(0x40),
            kind: "DICTIONARY".into(),
            tags: tags(&[(5, "40"), (330, "12"), (3, "A"), (360, "41")]),
        });
        f.objects.push(ForeignObject {
            handle: Handle(0x41),
            kind: "XRECORD".into(),
            tags: tags(&[(5, "41"), (330, "40"), (340, "50"), (340, "10")]),
        });
        f.data_store = tags(&[(70, "2"), (0, "ACDSSCHEMA"), (90, "0"), (0, "ACDSRECORD"), (90, "0"), (320, "11"), (310, "ACIS")]);
        let stored = f.data_store.clone();

        let mut next = 0x100;
        let mut copies = BTreeMap::from([(insert, Handle(0x20)), (solid, Handle(0x21))]);
        f.keep_for_copies(&mut copies, || {
            next += 1;
            Handle(next)
        });

        let (was, copy) = (&f.records[&key("10")], &f.records[&key("20")]);
        assert_eq!(was.xdict, Some(Handle(0x40)));
        assert_eq!(copy.props, was.props, "a shared material");
        let object = |h: Handle| f.objects.iter().find(|o| o.handle == h).unwrap();
        let dictionary = object(copy.xdict.unwrap());
        assert_ne!(copy.xdict, was.xdict);
        let owner = Handle::parse_hex(&value(&dictionary.tags, 330)[0]).unwrap();
        assert_eq!(f.targets[&owner], key("20"));
        assert_eq!(copies.get(&Handle(0x12)), Some(&owner), "for what else names the attribute");
        let record = object(Handle::parse_hex(&value(&dictionary.tags, 360)[0]).unwrap());
        assert_eq!(value(&record.tags, 340), ["50", "20"]);
        assert_eq!(value(&object(Handle(0x41)).tags, 340), ["50", "10"], "the original's stay");

        // In a drawing of its own a copy has the same, and nothing of the originals.
        let mut elsewhere = BTreeMap::from([(insert, Handle(0x30))]);
        let part = f.for_copies_elsewhere(&mut elsewhere, || {
            next += 1;
            Handle(next)
        });
        assert_eq!(part.records.keys().collect::<Vec<_>>(), [&key("30")]);
        let dictionary = part.records[&key("30")].xdict.unwrap();
        assert_eq!(part.objects.len(), 2);
        assert!(part.objects.iter().any(|o| o.handle == dictionary));
        assert!(part.objects.iter().all(|o| f.objects.iter().all(|was| was.handle != o.handle)));
        assert!(part.data_store.is_empty());
        let part = f.for_copies_elsewhere(&mut BTreeMap::from([(solid, Handle(0x31))]), || Handle(0));
        let owners: Vec<_> = data_store_records(&part.data_store).iter().filter_map(|r| data_store_owner(r)).map(|t| t.value.clone()).collect();
        assert_eq!(owners, ["31"]);

        let records = data_store_records(&f.data_store);
        assert_eq!(f.data_store[..stored.len()], stored);
        let owners: Vec<_> = records.iter().filter_map(|r| data_store_owner(r)).map(|t| t.value.as_str()).collect();
        assert_eq!(owners, ["11", "21"]);
        assert_eq!(value(records[2], 310), ["ACIS"]);
    }

    #[test]
    fn copied_multiline_fields_keep_the_loaded_values_and_occurrences() {
        let mut f = Foreign::default();
        let key = |h| crate::field::attrib_key(h, "T", 1);
        f.text_values.insert(Handle(1), "MODEL".into());
        f.attdef_contents.insert(Handle(1), "{MODEL}".into());
        f.attrib_values.insert(key(Handle(2)), "Sheet".into());
        f.attrib_contents.insert(key(Handle(2)), "{Sheet}".into());

        let mut copies = BTreeMap::from([(Handle(1), Handle(10)), (Handle(2), Handle(11))]);
        let mut next = 12;
        f.keep_for_copies(&mut copies, || {
            next += 1;
            Handle(next)
        });
        assert_eq!(next, 12);

        for def in [Handle(1), Handle(10)] {
            assert_eq!(f.text_values[&def], "MODEL");
            assert_eq!(&*f.attdef_contents[&def], "{MODEL}");
        }
        for h in [Handle(2), Handle(11)] {
            assert_eq!(f.attrib_values[&key(h)], "Sheet");
            assert_eq!(&*f.attrib_contents[&key(h)], "{Sheet}");
            assert!(!f.attrib_values.contains_key(&crate::field::attrib_key(h, "T", 0)));
        }
    }

    /// However many objects a dictionary owns, its copy owns copies of them.
    #[test]
    fn a_large_dictionary_is_copied_whole() {
        let (entity, root) = (Handle(1), Handle(0x10));
        let records: Vec<Handle> = (0..5_000).map(|i| Handle(0x100 + i)).collect();
        let mut f = Foreign::default();
        f.entities.insert(entity, ForeignExtra { xdict: Some(root), ..Default::default() });
        let entries = records.iter().map(|h| RawTag { code: 360, value: h.hex() }).collect();
        f.objects.push(ForeignObject { handle: root, kind: "DICTIONARY".into(), tags: entries });
        f.objects.extend(records.iter().map(|h| ForeignObject { handle: *h, kind: "XRECORD".into(), tags: tags(&[(330, "10")]) }));

        // In a drawing of its own too, in a dictionary inside another.
        let mut nested = f.clone();
        let outer = Handle(0x11);
        nested.objects.push(ForeignObject { handle: outer, kind: "DICTIONARY".into(), tags: tags(&[(360, "10")]) });
        nested.entities.insert(entity, ForeignExtra { xdict: Some(outer), ..Default::default() });
        let mut next = 0x10000;
        let part = nested.for_copies_elsewhere(&mut BTreeMap::from([(entity, Handle(2))]), || {
            next += 1;
            Handle(next)
        });
        assert_eq!(part.objects.len(), nested.objects.len());

        f.keep_for_copies(&mut BTreeMap::from([(entity, Handle(2))]), || {
            next += 1;
            Handle(next)
        });

        let copy = f.entities[&Handle(2)].xdict.unwrap();
        let copied: BTreeSet<Handle> = f.objects[1 + records.len()..].iter().map(|o| o.handle).filter(|h| *h != copy).collect();
        assert_eq!(copied.len(), records.len());
        assert!(records.iter().chain([&root]).all(|h| !copied.contains(h)));
        let copy = f.objects.iter().find(|o| o.handle == copy).unwrap();
        let owned: BTreeSet<Handle> = value(&copy.tags, 360).iter().filter_map(|h| Handle::parse_hex(h)).collect();
        assert_eq!(owned, copied);
    }
}
