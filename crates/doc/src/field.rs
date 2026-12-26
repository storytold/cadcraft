//! Fields of text objects, read from the extension dictionary the file kept for the text
//! ([`crate::foreign`]): the field code and the value cached when the file was saved. Only the
//! `CTAB` variable is evaluated (#2412): it names the layout being drawn or plotted, which a
//! cached value (the tab the file was saved on) cannot say for a title block drawn on many sheets.
//! Everything else keeps showing its cached text.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};

use crate::foreign::{Foreign, ForeignExtra, ForeignKey, ForeignObject, is_handle_group};
use crate::{Handle, RawTag};

/// The longest field code read (a field's code is one string of a few hundred characters).
pub const MAX_CODE: usize = 64 * 1024;
/// The most objects taken out with one field ([`Foreign::drop_text_field`]).
const MAX_GONE: usize = 4 * MAX_CHILDREN;
/// The most child fields expanded into one field code.
const MAX_CHILDREN: usize = 64;
/// The most places in an MTEXT's contents tried for the one that displays the cached text.
const MAX_PLACES: usize = 8;

/// A plain child field, as its parent takes it in.
#[derive(Debug, Clone)]
struct Child {
    /// Its code between `%<` and `>%`.
    mark: Arc<str>,
    /// Its cached text.
    shown: Arc<str>,
}

/// A field object as read, before its children's texts are put in.
#[derive(Debug, Clone)]
struct Parsed {
    code: Arc<str>,
    /// Its own cached text.
    own: Arc<str>,
    children: Arc<[Handle]>,
}

/// The bytes that may be made by putting children's texts into fields, whatever the file.
const EXPANDED_FLOOR: usize = 4 * 1024 * 1024;
/// And with them, for each byte read from field objects: fields made differently can all name one
/// long child.
const EXPANDED_PER_PARSED: usize = 2;

/// What a field's code and children make: its code with theirs put in, and their texts put in
/// likewise (empty when they have none; `None` past [`MAX_CODE`]).
#[derive(Debug, Clone)]
struct Expanded {
    code: Arc<str>,
    shown: Option<Arc<str>>,
}

/// The steps of reading fields taken so far (see [`Foreign::field_in`]), each by handle. The
/// `FIELD` objects that texts link are all read and put together at once ([`Foreign::make_fields`]), so which of
/// them fit in [`EXPANDED_FLOOR`] and [`EXPANDED_PER_PARSED`] does not depend on which are
/// looked up first. Both the memory and the copying stay in proportion to the file.
#[derive(Debug, Default)]
pub(crate) struct FieldCache {
    /// The field dictionary each extension dictionary names.
    dictionaries: HashMap<Handle, Option<Handle>>,
    /// The `FIELD` object each field dictionary holds for the text.
    field_dictionaries: HashMap<Handle, Option<Handle>>,
    /// What each `FIELD` object a text links shows (with no [`TextField::loaded`], which is each
    /// text's own), `None` for one that cannot be read; not made until the first lookup.
    fields: Option<HashMap<Handle, Option<TextField>>>,
    /// Whether each `FIELD` object looked at has no cached text, and whether each child field
    /// looked at has one ([`Foreign::uncached`]).
    uncached: HashMap<Handle, bool>,
    child_shows: HashMap<Handle, bool>,
    /// The bytes read from the field objects.
    parsed: usize,
    /// The bytes made by putting children's texts into them.
    expanded: usize,
}

impl FieldCache {
    pub(crate) fn bytes(&self) -> usize {
        self.parsed + self.expanded
    }
}

/// What links an extension dictionary that holds a field.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Owner {
    Entity(Handle),
    Record(ForeignKey),
}

/// What names a handle: see [`Links`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Linker {
    /// A handle group ([`is_handle_group`]) of a kept object, extended data included (a field
    /// list's entries aside: they only index).
    Object { source: Handle, owner_or_reactor: bool },
    /// The extension dictionary link of an entity or a record.
    Dictionary,
    /// A reactor or a handle group of an entity or a record that survives unlinking.
    Retained,
    /// A named object dictionary entry.
    Named,
}

/// An entity or a record that links kept objects.
struct Holder {
    xdict: Option<Handle>,
    /// Whether it is written: what an erased entity links is no link.
    live: bool,
    /// Whether its text was edited and lets go of its field.
    edited: bool,
    /// Whether it has let go of its extension dictionary.
    unlinked: bool,
}

/// The most links looked at to decide whether the fields of one save can go; past it, a field
/// stays.
const MAX_LOOKS: usize = 1 << 22;

/// What links each handle: built once for all the fields dropped together.
struct Links {
    to: HashMap<Handle, HashMap<Linker, usize>>,
    holders: Vec<Holder>,
    places: HashMap<Owner, usize>,
    /// The field dictionary each extension dictionary of a holder names (`ACAD_FIELD`).
    names: HashMap<Handle, Handle>,
    /// How many written holders that are not edited link each extension dictionary.
    staying: HashMap<Handle, usize>,
    /// For each field dictionary, the extension dictionaries naming it that stay.
    sharers: HashMap<Handle, BTreeSet<u64>>,
    looks: usize,
    // Original ATTRIB handles are remapped through their record identities on save.
    attributes: HashMap<ForeignKey, Handle>,
    owners: HashMap<Handle, Handle>,
    trees: HashMap<Handle, Option<Arc<HashSet<Handle>>>>,
    transfers: HashMap<Handle, Transfer>,
}

impl Links {
    /// `held` are the groups the drawing's entities keep (xdata, unmodelled groups), `written`
    /// what is written (`None`: everything), `edited` the texts edited.
    fn new<'a>(f: &Foreign, held: impl IntoIterator<Item = (Handle, &'a RawTag)>, written: Option<Written>, edited: &[Owner]) -> Self {
        let mut links = Links {
            to: HashMap::new(),
            holders: Vec::new(),
            places: HashMap::new(),
            names: HashMap::new(),
            staying: HashMap::new(),
            sharers: HashMap::new(),
            looks: MAX_LOOKS,
            attributes: f.handles.iter().chain(&f.targets).filter(|(_, k)| k.0 == "ATTRIB").map(|(&h, k)| (k.clone(), h)).collect(),
            owners: HashMap::new(),
            trees: HashMap::new(),
            transfers: HashMap::new(),
        };
        for o in &f.objects {
            if let Some(owner) = owner_of(o).filter(|h| h.0 != 0) {
                links.owners.insert(o.handle, owner);
            }
            for (i, to) in links_of(o) {
                // Only 330 links can be rewritten by reown. XDATA and other pointers survive.
                let owner_or_reactor = o.tags.get(i).is_some_and(|t| t.code == 330);
                links.add(to, Linker::Object { source: o.handle, owner_or_reactor });
            }
        }
        let entities = f.entities.iter().map(|(&h, x)| (Owner::Entity(h), written.is_none_or(|w| w.entities.contains(&h)), x));
        // An attribute's record is written with that attribute only, not just with its insert.
        let records = f.records.iter().map(|(k, x)| (Owner::Record(k.clone()), k.0 != "ATTRIB" || written.is_none_or(|w| w.attribs.contains(k)), x));
        for (owner, live, x) in entities.chain(records) {
            let at = links.holder(owner, live);
            if let Some(h) = links.holders.get_mut(at) {
                h.xdict = x.xdict;
            }
            if !live {
                continue;
            }
            if let Some(h) = x.xdict {
                links.add(h, Linker::Dictionary);
            }
            let groups = x.props.iter().chain(&x.tail).chain(&x.xdata);
            for h in x.reactors.iter().copied().chain(groups.filter_map(handle_in)) {
                links.add(h, Linker::Retained);
            }
        }
        for (_, t) in held {
            if let Some(h) = handle_in(t) {
                links.add(h, Linker::Retained);
            }
        }
        for (_, h) in &f.dictionary {
            links.add(*h, Linker::Named);
        }
        for owner in edited {
            if let Some(h) = links.places.get(owner).and_then(|&at| links.holders.get_mut(at)) {
                h.edited = true;
            }
        }
        let mut looked = HashSet::new();
        for h in &links.holders {
            let Some(x) = h.xdict else { continue };
            if looked.insert(x)
                && let Some(o) = f.object(x)
            {
                f.object_index.count_save_work(o.tags.len());
                if let Some((_, _, fields)) = acad_entry(&o.tags, "ACAD_FIELD") {
                    links.names.insert(x, fields);
                }
            }
            if h.live && !h.edited {
                *links.staying.entry(x).or_insert(0) += 1;
                if let Some(&fields) = links.names.get(&x) {
                    links.sharers.entry(fields).or_default().insert(x.0);
                }
            }
        }
        links
    }

    fn holder(&mut self, owner: Owner, live: bool) -> usize {
        let holders = &mut self.holders;
        *self.places.entry(owner).or_insert_with(|| {
            holders.push(Holder { xdict: None, live, edited: false, unlinked: false });
            holders.len() - 1
        })
    }

    /// The text of `owner` keeps its field after all: it counts as one that was not edited.
    fn keep(&mut self, owner: &Owner) {
        let Some(h) = self.places.get(owner).and_then(|&at| self.holders.get_mut(at)) else { return };
        if !h.edited {
            return;
        }
        h.edited = false;
        let Some(x) = h.xdict.filter(|_| h.live) else { return };
        *self.staying.entry(x).or_insert(0) += 1;
        if let Some(&fields) = self.names.get(&x) {
            self.sharers.entry(fields).or_default().insert(x.0);
        }
    }

    /// Whether the field of `t` can still be taken from its text; a text that has to keep it is
    /// counted as staying ([`Self::keep`]).
    fn still_drops(&mut self, t: &mut Target, protected: &mut HashSet<Handle>) -> bool {
        // A dictionary another text keeps: this one only lets go of it.
        let shared = self.staying.get(&t.xdict).is_some_and(|&n| n > 0);
        // The field dictionary's links back to its owner and reactors go with it, or are
        // moved to the text that keeps it.
        t.handed_over = self.sharer(t.fields, t.xdict).is_some();
        let back = !t.orphans || t.handed_over;
        let keeps = !shared && self.linked_outside(t, back);
        if keeps {
            protected.insert(t.xdict);
            self.keep(&t.owner);
        }
        !keeps
    }

    /// The first extension dictionary (by handle) other than `xdict` that names `fields` and
    /// stays.
    fn sharer(&self, fields: Handle, xdict: Handle) -> Option<Handle> {
        self.sharers.get(&fields)?.iter().map(|&h| Handle(h)).find(|&h| h != xdict)
    }

    fn handle(&self, owner: &Owner) -> Option<Handle> {
        match owner {
            Owner::Entity(h) => Some(*h),
            Owner::Record(k) => self.attributes.get(k).copied(),
        }
    }

    /// What is left to do for the dictionaries that entities or attributes let go of, in one pass over the
    /// holders for all of them. First, for each dictionary of `handoff` (with the owner that let
    /// go of it) that a written holder still links: the dictionary, that owner and the new one,
    /// the first such holder (by handle) not edited, else the first edited one, which may keep the
    /// dictionary for its other entries. Second, for each dictionary, the others that let go of
    /// it: they are its reactors no more (the old owner's link is moved with the ownership).
    fn hand_over(&self, handoff: &HashMap<Handle, Handle>) -> (Vec<(Handle, Handle, Handle)>, HashMap<Handle, HashSet<Handle>>) {
        let mut best: HashMap<Handle, (bool, u64)> = HashMap::new();
        let mut left: HashMap<Handle, HashSet<Handle>> = HashMap::new();
        for (owner, &at) in &self.places {
            let Some(h) = self.handle(owner) else { continue };
            let Some(holder) = self.holders.get(at) else { continue };
            let Some(x) = holder.xdict else { continue };
            if holder.unlinked {
                if handoff.get(&x) != Some(&h) {
                    left.entry(x).or_default().insert(h);
                }
            } else if holder.live && handoff.contains_key(&x) {
                let this = (holder.edited, h.0);
                let first = best.entry(x).or_insert(this);
                *first = (*first).min(this);
            }
        }
        // With nobody to take it over, the old owner's link stays as it was.
        (best.into_iter().filter_map(|(x, (_, to))| Some((x, *handoff.get(&x)?, Handle(to)))).collect(), left)
    }

    fn add(&mut self, to: Handle, by: Linker) {
        if to.0 != 0 {
            *self.to.entry(to).or_default().entry(by).or_insert(0) += 1;
        }
    }

    fn unlinked(&mut self, owner: &Owner, xdict: Handle) {
        if let Some(h) = self.places.get(owner).and_then(|&at| self.holders.get_mut(at)) {
            h.unlinked = true;
        }
        if let Some(n) = self.to.get_mut(&xdict).and_then(|m| m.get_mut(&Linker::Dictionary)) {
            *n = n.saturating_sub(1);
        }
    }

    fn dictionary_links(&self, to: Handle) -> usize {
        self.to.get(&to).and_then(|m| m.get(&Linker::Dictionary)).copied().unwrap_or(0)
    }

    /// Whether something that stays links one of the objects of `set`. What does not count: the
    /// set itself, an edited text's link to its own extension dictionary, the entry by which an
    /// extension dictionary names `fields`, and, with `back`, the links `fields` itself has to
    /// its owner and reactors.
    fn linked_outside(&mut self, target: &Target, back: bool) -> bool {
        let fields = target.fields;
        let root = target.empties.then_some(target.xdict);
        // Shared trees stay intact during a transfer. Keep the per-text root separate
        // so even many hard links to an ownerless tree share one allocation.
        let tree = (!target.handed_over).then_some(&target.removed);
        for to in root.into_iter().chain(tree.into_iter().flat_map(|set| set.iter().copied())) {
            let Some(by) = self.to.get(&to) else { continue };
            for (by, &n) in by {
                let Some(left) = self.looks.checked_sub(1) else { return true };
                self.looks = left;
                let outside = n > 0
                    && match *by {
                        Linker::Object { source: o, owner_or_reactor } => {
                            let entry = !owner_or_reactor && to == fields && n == 1 && self.names.get(&o) == Some(&fields);
                            !((back && owner_or_reactor && o == fields) || root == Some(o) || tree.is_some_and(|set| set.contains(&o)) || entry)
                        }
                        Linker::Dictionary => self.staying.get(&to).is_some_and(|&n| n > 0),
                        Linker::Retained | Linker::Named => true,
                    };
                if outside {
                    return true;
                }
            }
        }
        false
    }
}

/// Extension dictionaries letting go of a single surviving field dictionary.
#[derive(Default)]
struct Transfer {
    departing: HashSet<Handle>,
    owner: Option<(Handle, Handle)>,
}

/// An edited text whose extension dictionary holds a field.
struct Target {
    owner: Owner,
    xdict: Handle,
    fields: Handle,
    /// What goes with the field when nothing else needs it.
    removed: Arc<HashSet<Handle>>,
    /// Whether the extension dictionary goes too (the field is its only entry).
    empties: bool,
    /// Whether the entry is a hard-owner link (group 360).
    hard: bool,
    /// Whether the dictionary owns the field dictionary, which `removed` does not hold (too
    /// large to take): removing the dictionary would leave the field without an owner.
    orphans: bool,
    /// The owner the extension dictionary names.
    owned_by: Option<Handle>,
    /// Whether another text kept the field when this one was last looked at.
    handed_over: bool,
}

/// What an extension dictionary that holds a field says ([`Target`]).
#[derive(Clone)]
struct Found {
    fields: Handle,
    removed: Arc<HashSet<Handle>>,
    empties: bool,
    hard: bool,
    orphans: bool,
    owned_by: Option<Handle>,
}

/// What of the drawing is written: its entities, and the records of its attributes.
#[derive(Clone, Copy)]
pub struct Written<'a> {
    pub entities: &'a HashSet<Handle>,
    pub attribs: &'a HashSet<ForeignKey>,
}

/// The places of a field list's entries: the groups 330 after its count (group 90), and the
/// count's place.
fn field_list_entries(o: &ForeignObject) -> Option<(usize, std::ops::Range<usize>)> {
    if !o.kind.to_ascii_uppercase().contains("FIELDLIST") {
        return None;
    }
    let count = o.tags.iter().position(|t| t.code == 90)?;
    let end = o.tags.iter().skip(count + 1).position(|t| t.code != 330).map_or(o.tags.len(), |k| count + 1 + k);
    Some((count, count + 1..end))
}

/// The handle a group holds, if it is one of the groups that hold one.
fn handle_in(t: &RawTag) -> Option<Handle> {
    is_handle_group(t.code).then(|| Handle::parse_hex(t.value.trim())).flatten()
}

/// The handles an object links ([`is_handle_group`]), a field list's entries aside.
fn links_of(o: &ForeignObject) -> impl Iterator<Item = (usize, Handle)> {
    let entries = field_list_entries(o).map_or(0..0, |(_, r)| r);
    o.tags.iter().enumerate().filter(move |(i, _)| !entries.contains(i)).filter_map(|(i, t)| Some((i, handle_in(t)?)))
}

/// The key of the kept record of an attribute ([`Foreign::attrib_field`]).
pub fn attrib_key(insert: Handle, tag: &str, nth: usize) -> ForeignKey {
    ("ATTRIB".to_string(), format!("{}/{}/{nth}", insert.hex(), tag.trim().to_ascii_uppercase()))
}

/// A text's field as the file stored it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextField {
    /// The field code (DXF group 2, with its continuation groups 3): `\AcVar ctab \f "%tc1"`, or
    /// text with `%<\AcVar ctab>%` fields in it.
    pub code: Arc<str>,
    /// The text the field showed when the file was saved (group 301).
    pub cached: Arc<str>,
    /// What the text read as when the file was loaded, for a field with no cached text of its
    /// own: the field shows only while the text still has it (an empty text counts). `None` when
    /// it is not known.
    pub loaded: Option<String>,
    /// Embedded MTEXT as read for a multiline attribute or definition. Its
    /// plain value in `loaded` still governs edits to the attribute value.
    pub loaded_contents: Option<Arc<str>>,
}

impl Foreign {
    /// The object with handle `h`: through the handle index (a lookup for each text of a drawing
    /// must not scan the objects), which is rebuilt once when the objects changed since.
    fn object(&self, h: Handle) -> Option<&ForeignObject> {
        self.objects.get(self.object_index.position(&self.objects, h)?)
    }

    /// Whether the text entity `entity` links a field with no cached text: neither its own nor,
    /// as a compound field keeps it, its children's. Said by the field objects alone, so it holds
    /// whether or not [`Self::text_field`] can read the field, which depends on the limits.
    pub fn text_field_uncached(&self, entity: Handle) -> bool {
        self.entities.get(&entity).and_then(|x| x.xdict).is_some_and(|x| self.uncached(x))
    }

    /// [`Self::text_field_uncached`] for the attribute [`Self::attrib_field`] names.
    pub fn attrib_field_uncached(&self, insert: Handle, tag: &str, nth: usize) -> bool {
        self.records.get(&attrib_key(insert, tag, nth)).and_then(|x| x.xdict).is_some_and(|x| self.uncached(x))
    }

    fn uncached(&self, xdict: Handle) -> bool {
        self.object_index.fields(&self.objects, |cache| {
            let Some(field) = self.field_object(xdict, cache) else { return false };
            if let Some(&known) = cache.uncached.get(&field) {
                return known;
            }
            let uncached = self.object(field).is_some_and(|o| {
                o.tags.iter().find(|t| t.code == 301).is_none_or(|t| t.value.is_empty())
                    // Expansion stops at MAX_CHILDREN, but any child can hold cached text.
                    // Scan each parent once and memoize only actual fields, never dangling links.
                    && !child_handles(o).any(|c| {
                        let Some(child) = self.object(c).filter(|o| o.kind.eq_ignore_ascii_case("FIELD")) else { return false };
                        *cache.child_shows.entry(c).or_insert_with(|| child.tags.iter().find(|t| t.code == 301).is_some_and(|t| !t.value.is_empty()))
                    })
            });
            cache.uncached.insert(field, uncached);
            uncached
        })
    }

    /// The field of the text entity `entity`, if its extension dictionary holds one
    /// (`ACAD_FIELD` -> `TEXT` -> a `FIELD` object).
    pub fn text_field(&self, entity: Handle) -> Option<TextField> {
        let mut field = self.field_in(self.entities.get(&entity)?.xdict?)?;
        field.loaded = self.text_values.get(&entity).cloned();
        field.loaded_contents = self.attdef_contents.get(&entity).cloned();
        Some(field)
    }

    /// Takes the field out of the text entity `entity` (the text keeps what it shows as plain
    /// text): its `ACAD_FIELD` entry, the field objects under it, and the extension dictionary
    /// when nothing else is left in it. Used when the text was edited, as a field does in the
    /// reference app.
    ///
    /// When another entity or record links the same extension dictionary, only this text is
    /// unlinked from it: the dictionary and its field stay, unchanged, for the other.
    ///
    /// A field another text's extension dictionary names too stays for that text, which then owns
    /// it. Otherwise the field objects (and an emptied dictionary) go only when nothing else links
    /// any of them (a handle group of an object, of an entity or a record, a named object
    /// dictionary entry; the drawing's field list only indexes); when something does, keep the tree under an
    /// inactive dictionary key so it cannot replace the edit when the file is reopened.
    ///
    /// Of the field, [`Self::field_objects_under`] takes the owned tree when it is within bounds
    /// ([`MAX_GONE`] objects, [`MAX_GONE`] * 4 links looked at; a child whose owner group names
    /// another object is not owned, a hard link to a child that names no owner counts as owning
    /// it). What it does not take links what would go, or stays unreferenced and harmless.
    ///
    /// This does not see the groups entities keep ([`Self::drop_fields`] takes them).
    pub fn drop_text_field(&mut self, entity: Handle) {
        self.drop_fields(&[entity], &[], [], None);
    }

    /// [`Self::drop_text_field`] for the attribute [`Self::attrib_field`] names.
    pub fn drop_attrib_field(&mut self, insert: Handle, tag: &str, nth: usize) {
        self.drop_fields(&[], &[(insert, tag.to_string(), nth)], [], None);
    }

    /// [`Self::drop_text_field`] for each of `texts` and [`Self::drop_attrib_field`] for each of
    /// `attribs` (reference, tag, place), looking over the objects once for all of them. `held`
    /// are the groups the drawing's entities keep (xdata, unmodelled groups), by entity, whose
    /// handles are links too; `written` what is written (`None`: everything).
    ///
    /// When another entity links the same extension dictionary and the unlinked entity owned
    /// it, that entity becomes its owner.
    ///
    /// A field tree needed by another object stays reachable under an inactive
    /// dictionary entry. The edited value then survives a save and reopen.
    pub fn drop_fields<'a>(
        &mut self,
        texts: &[Handle],
        attribs: &[(Handle, String, usize)],
        held: impl IntoIterator<Item = (Handle, &'a RawTag)>,
        written: Option<Written>,
    ) {
        let edited: Vec<Owner> = texts
            .iter()
            .map(|&h| Owner::Entity(h))
            .chain(attribs.iter().map(|(insert, tag, nth)| Owner::Record(attrib_key(*insert, tag, *nth))))
            .collect();
        let mut links = Links::new(self, held, written, &edited);
        let mut found = HashMap::new();
        let mut targets: Vec<Target> = edited.into_iter().filter_map(|owner| self.target(owner, &mut found, &mut links)).collect();
        // A text that must keep its field counts for the others as one not edited, which only
        // ever frees them (the field stays with it).
        let mut protected = HashSet::new();
        targets.retain_mut(|t| links.still_drops(t, &mut protected));
        // A later owner may have kept the tree, making its outgoing links count.
        targets.retain_mut(|t| t.handed_over || links.sharer(t.fields, t.xdict).is_none() || links.still_drops(t, &mut protected));
        // A live unedited sharer would have made still_drops unlink only the edited
        // owner. Here the tree must stay for some other link, not as an active field.
        for xdict in protected {
            self.deactivate_field(xdict);
        }
        let mut gone = HashSet::new();
        let mut handoff = HashMap::new();
        for t in targets {
            self.drop_field(t, &mut links, &mut gone, &mut handoff);
        }
        // Once for each dictionary, not from each text to the next: many can link one.
        self.object_index.count_save_work(links.places.len());
        let (owners, left) = links.hand_over(&handoff);
        for (fields, transfer) in links.transfers {
            self.leave_reactors(fields, &transfer.departing);
            if let Some((from, to)) = transfer.owner {
                self.reown(fields, from, to);
            }
        }
        for (xdict, who) in left {
            self.leave_reactors(xdict, &who);
        }
        for (xdict, from, to) in owners {
            if let Some(key) = self.handles.get(&to).filter(|k| k.0 == "ATTRIB") {
                self.targets.entry(to).or_insert_with(|| key.clone());
            }
            self.reown(xdict, from, to);
        }
        // Dictionaries were changed in place, which the shape of the objects does not show.
        self.object_index.forget_fields();
        if gone.is_empty() {
            return;
        }
        self.objects.retain(|o| !gone.contains(&o.handle));
        // The field list of the drawing names fields too: drop the entries that are gone and
        // fix its count.
        for o in &mut self.objects {
            let Some((count, entries)) = field_list_entries(o) else { continue };
            let listed: Vec<RawTag> = o.tags.get(entries.clone()).unwrap_or_default().to_vec();
            let kept: Vec<RawTag> = listed.into_iter().filter(|t| !Handle::parse_hex(t.value.trim()).is_some_and(|h| gone.contains(&h))).collect();
            let n = kept.len().to_string();
            o.tags.splice(entries, kept);
            if let Some(c) = o.tags.get_mut(count) {
                c.value = n;
            }
        }
    }

    /// Preserve every link and owner in a protected tree. Only ACAD_FIELD activates
    /// the field, so choose a different unused dictionary key, ignoring case.
    fn deactivate_field(&mut self, xdict: Handle) {
        let Some(at) = self.object_index.position(&self.objects, xdict) else { return };
        let Some(o) = self.objects.get_mut(at) else { return };
        self.object_index.count_save_work(o.tags.len());
        let Some((key, _, _)) = acad_entry(&o.tags, "ACAD_FIELD") else { return };
        let keys: HashSet<_> = o.tags.iter().filter(|t| t.code == 3).map(|t| t.value.trim().to_ascii_uppercase()).collect();
        for i in 0..=keys.len() {
            let name = format!("CADCRAFT_DETACHED_FIELD_{i}");
            if !keys.contains(&name) {
                o.tags[key].value = name;
                break;
            }
        }
    }

    /// The field of `owner`, if it has one, and what would go with it. `found` is what each
    /// extension dictionary looked at holds: many texts can link one, which is looked through
    /// once.
    fn target(&self, owner: Owner, found: &mut HashMap<Handle, Option<Found>>, links: &mut Links) -> Option<Target> {
        let xdict = self.extra(&owner)?.xdict?;
        let Found { fields, removed, empties, hard, orphans, owned_by } = found.entry(xdict).or_insert_with(|| self.found(xdict, links)).clone()?;
        Some(Target { owner, xdict, fields, removed, empties, hard, orphans, owned_by, handed_over: false })
    }

    fn found(&self, xdict: Handle, links: &mut Links) -> Option<Found> {
        let o = self.object(xdict)?;
        self.object_index.count_save_work(o.tags.len());
        let (_, at_handle, fields) = acad_entry(&o.tags, "ACAD_FIELD")?;
        let hard = o.tags.get(at_handle).is_some_and(|t| t.code == 360);
        // Nothing is touched unless the entry names a field dictionary: a file's groups can
        // make another link pass for the entry's.
        let owns = links.owners.get(&fields).map_or(hard, |&h| h == xdict);
        let tree = links
            .trees
            .entry(fields)
            .or_insert_with(|| {
                self.field_dictionary_text(fields)?;
                Some(Arc::new(self.field_objects_under(fields, &links.owners).unwrap_or_default()))
            })
            .as_ref()?;
        let removed = if owns { Arc::clone(tree) } else { Arc::default() };
        // A nested extension dictionary still needs its owner even after the last named entry goes.
        let empties = o.tags.iter().filter(|t| t.code == 3).take(2).count() == 1
            && !o.tags.iter().enumerate().any(|(i, t)| i != at_handle && matches!(t.code, 350 | 360));
        let orphans = empties && owns && !removed.contains(&fields);
        Some(Found { fields, removed, empties, hard, orphans, owned_by: owner_of(o) })
    }

    fn extra(&self, owner: &Owner) -> Option<&ForeignExtra> {
        match owner {
            Owner::Entity(h) => self.entities.get(h),
            Owner::Record(k) => self.records.get(k),
        }
    }

    /// Unlinks `owner` from its extension dictionary, and forgets it when nothing is left.
    fn unlink_dictionary(&mut self, owner: &Owner) {
        match owner {
            Owner::Entity(h) => {
                if let Some(x) = self.entities.get_mut(h) {
                    x.xdict = None;
                    if x.is_empty() {
                        self.entities.remove(h);
                    }
                }
            }
            Owner::Record(k) => {
                if let Some(x) = self.records.get_mut(k) {
                    x.xdict = None;
                    if x.is_empty() {
                        self.records.remove(k);
                    }
                }
            }
        }
    }

    /// One drop of [`Self::drop_fields`]: the objects to remove are added to `gone` (they are
    /// taken out of `objects` once, afterwards).
    /// A dictionary whose owner lets go of it while others link it is put in `handoff` with
    /// that owner.
    fn drop_field(&mut self, target: Target, links: &mut Links, gone: &mut HashSet<Handle>, handoff: &mut HashMap<Handle, Handle>) {
        let Target { owner, xdict, fields, removed, empties, hard, owned_by, .. } = target;
        // Another entity or record links the same extension dictionary: only this one lets go.
        if links.dictionary_links(xdict) > 1 {
            self.unlink_dictionary(&owner);
            links.unlinked(&owner, xdict);
            // A dictionary this entity owned is read back only for an entity it names as owner.
            if let Some(h) = links.handle(&owner)
                && owned_by == Some(h)
            {
                handoff.insert(xdict, h);
            }
            return;
        }
        let Some(at) = self.object_index.position(&self.objects, xdict) else { return };
        let Some((at_key, at_handle, _)) = self.objects.get(at).and_then(|o| acad_entry(&o.tags, "ACAD_FIELD")) else { return };
        if let Some(o) = self.objects.get_mut(at) {
            // Only the key and its handle: a dictionary entry has no other groups, so anything a
            // file puts between them is the dictionary's own (flags, owner, reactors) and stays.
            if at_key < at_handle && o.tags.get(at_handle).is_some() {
                o.tags.remove(at_handle);
                o.tags.remove(at_key);
            }
        }
        if empties {
            gone.insert(xdict);
            self.unlink_dictionary(&owner);
            links.unlinked(&owner, xdict);
        }
        // Another text still shows the field: it stays, owned by that text's dictionary when
        // this one owned it.
        if let Some(sharer) = links.sharer(fields, xdict) {
            let transfer = links.transfers.entry(fields).or_default();
            if transfer.owner.is_none() && links.owners.get(&fields).map_or(hard, |&h| h == xdict) {
                transfer.owner = Some((xdict, sharer));
            } else {
                transfer.departing.insert(xdict);
            }
        } else if !gone.contains(&fields) {
            gone.extend(removed.iter().copied());
        }
    }

    /// Takes `who` out of the reactors of the object `h`.
    fn leave_reactors(&mut self, h: Handle, who: &HashSet<Handle>) {
        let Some(at) = self.object_index.position(&self.objects, h) else { return };
        let Some(o) = self.objects.get_mut(at) else { return };
        self.object_index.count_save_work(o.tags.len());
        let mut depth = 0usize;
        o.tags.retain(|t| {
            match t.code {
                102 if t.value.trim().starts_with('{') => depth += 1,
                102 => depth = depth.saturating_sub(1),
                330 if depth > 0 => return !Handle::parse_hex(t.value.trim()).is_some_and(|x| who.contains(&x)),
                _ => {}
            }
            true
        });
    }

    /// Move the owner and its reactor to the surviving holder.
    fn reown(&mut self, h: Handle, from: Handle, to: Handle) {
        let Some(at) = self.object_index.position(&self.objects, h) else { return };
        let Some(o) = self.objects.get_mut(at) else { return };
        self.object_index.count_save_work(o.tags.len());
        let owner = owner_of(o).filter(|h| h.0 != 0);
        if owner.is_some_and(|h| h != from) {
            return;
        }
        let unowned = owner.is_none();
        let names = |t: &RawTag, h: Handle| t.code == 330 && Handle::parse_hex(t.value.trim()) == Some(h);
        let listed = o.tags.iter().any(|t| names(t, to));
        let mut depth = 0usize;
        let mut set = false;
        o.tags.retain_mut(|t| {
            match t.code {
                102 if t.value.trim().starts_with('{') => depth += 1,
                102 => depth = depth.saturating_sub(1),
                // A null owner group becomes `to`.
                330 if unowned && depth == 0 && !set => {
                    t.value = to.hex();
                    set = true;
                }
                _ if names(t, from) => {
                    // A reactor already there is not listed twice.
                    if depth > 0 && listed {
                        return false;
                    }
                    t.value = to.hex();
                }
                _ => {}
            }
            true
        });
        // No owner group at all: one goes after the handle.
        if unowned && !set {
            let at = o.tags.iter().position(|t| t.code == 5).map_or(0, |i| i + 1);
            o.tags.insert(at, RawTag { code: 330, value: to.hex() });
        }
    }

    /// The bounded tree under a field dictionary, independent of which text owns it.
    fn field_objects_under(&self, fields: Handle, owners: &HashMap<Handle, Handle>) -> Option<HashSet<Handle>> {
        let mut gone: HashSet<Handle> = HashSet::from([fields]);
        let mut queue = vec![fields];
        let (mut i, mut looked) = (0, 0usize);
        while let Some(h) = queue.get(i).copied() {
            i += 1;
            let Some(o) = self.object(h) else { continue };
            for t in o.tags.iter().take_while(|t| t.code < 1000).filter(|t| matches!(t.code, 350 | 360)) {
                looked += 1;
                if looked > 4 * MAX_GONE {
                    return None;
                }
                if let Some(c) = Handle::parse_hex(t.value.trim())
                    && !gone.contains(&c)
                    && self.object(c).is_some()
                    && owners.get(&c).map_or(t.code == 360, |&owner| owner == h)
                {
                    if gone.len() >= MAX_GONE {
                        return None;
                    }
                    gone.insert(c);
                    queue.push(c);
                }
            }
        }
        Some(gone)
    }

    /// The field of the attribute with tag `tag` of block reference `insert`, `nth` among the
    /// reference's attributes with that tag (the attribute's own handle is new on every save, so
    /// the file's attributes are kept by this identity).
    pub fn attrib_field(&self, insert: Handle, tag: &str, nth: usize) -> Option<TextField> {
        let key = attrib_key(insert, tag, nth);
        let mut field = self.field_in(self.records.get(&key)?.xdict?)?;
        field.loaded = self.attrib_values.get(&key).cloned();
        field.loaded_contents = self.attrib_contents.get(&key).cloned();
        Some(field)
    }

    /// The `FIELD` object the field dictionary `fields` holds under `TEXT`; `None` when `fields`
    /// is no such dictionary.
    fn field_dictionary_text(&self, fields: Handle) -> Option<&ForeignObject> {
        let dict = self.object(fields).filter(|o| o.kind.eq_ignore_ascii_case("DICTIONARY"))?;
        let (_, _, text) = acad_entry(&dict.tags, "TEXT")?;
        self.object(text).filter(|o| o.kind.eq_ignore_ascii_case("FIELD"))
    }

    /// Whether any field of the drawing names `CTAB`, so that what a text shows can depend on the
    /// tab it is drawn on.
    pub fn has_ctab_fields(&self) -> bool {
        // Asked at every spatial index lookup: worked out once per shape of the objects, and then
        // nothing is copied: the code's bytes (as [`code_of`] joins them, the name may be split
        // between two groups) are searched in place.
        self.object_index.ctab(&self.objects, || self.scan_ctab_fields())
    }

    fn scan_ctab_fields(&self) -> bool {
        self.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("FIELD")).any(|o| {
            let code = o.tags.iter().take_while(|t| t.code != 90).filter(|t| matches!(t.code, 2 | 3));
            let mut last = [0u8; 4];
            code.flat_map(|t| t.value.bytes()).take(MAX_CODE).any(|b| {
                let [_, x, y, z] = last;
                last = [x, y, z, b.to_ascii_lowercase()];
                &last == b"ctab"
            })
        })
    }

    /// The field the extension dictionary `xdict` holds for the text (`ACAD_FIELD` -> `TEXT` ->
    /// `FIELD`). Many texts may link one dictionary, and many dictionaries one field dictionary or
    /// field: each object is read once ([`crate::foreign::ObjectIndex::fields`]).
    fn field_in(&self, xdict: Handle) -> Option<TextField> {
        self.object_index.fields(&self.objects, |cache| {
            let field = self.field_object(xdict, cache)?;
            // Also made again for a field a text has come to link since.
            if !cache.fields.as_ref().is_some_and(|made| made.contains_key(&field)) {
                let made = self.make_fields(cache);
                cache.fields = Some(made);
            }
            cache.fields.as_ref()?.get(&field)?.clone()
        })
    }

    /// The `FIELD` object the extension dictionary `xdict` holds for the text.
    fn field_object(&self, xdict: Handle, cache: &mut FieldCache) -> Option<Handle> {
        let fields =
            *cache.dictionaries.entry(xdict).or_insert_with(|| self.object(xdict).and_then(|o| acad_entry(&o.tags, "ACAD_FIELD")).map(|(_, _, h)| h));
        let fields = fields?;
        *cache.field_dictionaries.entry(fields).or_insert_with(|| self.field_dictionary_text(fields).map(|o| o.handle))
    }

    /// Every `FIELD` object an entity or record links as looked up, with the codes of its
    /// children put in, in handle order. The budget comes from the bytes of every `FIELD` object
    /// of the file, linked or not (table cells have fields no text links), but only the linked
    /// ones spend it. One whose code would pass [`MAX_CODE`], or does not fit in what is left of
    /// the budget, has none: its text shows as stored, as with any field that cannot be read.
    /// Fields that share a code and children are put together once between them.
    fn make_fields(&self, cache: &mut FieldCache) -> HashMap<Handle, Option<TextField>> {
        cache.parsed = 0;
        cache.expanded = 0;
        let xdicts = self.entities.values().chain(self.records.values()).filter_map(|x| x.xdict);
        let linked: HashSet<Handle> = xdicts.filter_map(|x| self.field_object(x, cache)).collect();
        let mut made: HashMap<Handle, Option<TextField>> = linked.iter().map(|&h| (h, None)).collect();
        let mut handles: Vec<Handle> = self.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("FIELD")).map(|o| o.handle).collect();
        handles.sort_unstable_by_key(|h| h.0);
        handles.dedup();
        // All read first: the budget is that of the whole file. Only the linked ones are expanded.
        let mut children = HashMap::new();
        let mut read = Vec::new();
        for h in handles {
            let Some(parsed) = self.object(h).and_then(|o| self.parse_field(o)) else { continue };
            cache.parsed += parsed.code.len() + parsed.own.len() + parsed.children.len() * size_of::<Handle>();
            for &c in parsed.children.iter() {
                children.entry(c).or_insert_with(|| {
                    let child = self.read_child(c);
                    if let Some(c) = &child {
                        cache.parsed += c.mark.len() + c.shown.len();
                    }
                    child
                });
            }
            if linked.contains(&h) {
                read.push((h, parsed));
            }
        }
        let budget = EXPANDED_FLOOR.saturating_add(EXPANDED_PER_PARSED.saturating_mul(cache.parsed));
        let mut expansions: HashMap<(Arc<str>, Arc<[Handle]>), Option<Expanded>> = HashMap::new();
        for (h, parsed) in read {
            let expanded = expansions
                .entry((parsed.code.clone(), parsed.children.clone()))
                .or_insert_with(|| self.expand(&parsed, &children, budget.saturating_sub(cache.expanded), &mut cache.expanded));
            let Some(Expanded { code, shown }) = expanded.clone() else { continue };
            // No text to compare with (a writer that leaves group 301 out): the field is
            // evaluated wherever its text shows.
            let cached = if parsed.own.is_empty() { shown } else { Some(parsed.own) };
            if let Some(cached) = cached
                && !code.is_empty()
            {
                made.insert(h, Some(TextField { code, cached, loaded: None, loaded_contents: None }));
            }
        }
        made
    }

    /// `parsed` with its children's texts put in, adding the bytes made to `expanded`; `None`
    /// past [`MAX_CODE`], or when that would be more than `left`.
    fn expand(&self, parsed: &Parsed, known: &HashMap<Handle, Option<Child>>, left: usize, expanded: &mut usize) -> Option<Expanded> {
        let children: Vec<Option<&Child>> = parsed.children.iter().map(|h| known.get(h)?.as_ref()).collect();
        if !children.iter().any(Option::is_some) {
            return Some(Expanded { code: parsed.code.clone(), shown: Some(Arc::default()) });
        }
        let mark = |i: usize| children.get(i)?.map(|c| &*c.mark);
        let shown = |i: usize| children.get(i)?.map(|c| &*c.shown);
        // Children with no text of theirs leave nothing to compare with, whatever literal text
        // surrounds their marks.
        let childless = children.iter().flatten().all(|c| c.shown.is_empty());
        // Sized before anything is copied.
        let code_len = expanded_len(&parsed.code, mark)?;
        let size = code_len + if childless { 0 } else { expanded_len(&parsed.code, shown).unwrap_or(0) };
        if size > left {
            return None;
        }
        *expanded += size;
        self.object_index.count_field_expansion();
        let code = expand_marks(&parsed.code, mark)?;
        let shown = if childless { Some(Arc::default()) } else { expand_marks(&parsed.code, shown).map(Arc::from) };
        Some(Expanded { code: code.into(), shown })
    }

    /// The field object `field`, as it says itself.
    fn parse_field(&self, field: &ForeignObject) -> Option<Parsed> {
        self.object_index.count_field_read();
        let code = code_of(field)?;
        // What the text showed when it was saved: the field's own cached text, which a compound
        // field leaves empty (its children hold theirs), else its code with each child's text.
        let own = field.tags.iter().find(|t| t.code == 301).map(|t| t.value.as_str()).unwrap_or_default();
        if own.len() > MAX_CODE {
            return None;
        }
        let children = child_handles(field).take(MAX_CHILDREN).collect();
        Some(Parsed { code: code.into(), own: own.into(), children })
    }

    /// The child field `h`, when it is a plain field.
    fn read_child(&self, h: Handle) -> Option<Child> {
        let o = self.object(h).filter(|o| o.kind.eq_ignore_ascii_case("FIELD"))?;
        self.object_index.count_field_read();
        let inner = code_of(o)?;
        if inner.is_empty() || inner.contains("%<") {
            return None;
        }
        let shown = o.tags.iter().find(|t| t.code == 301).map(|t| t.value.as_str()).unwrap_or_default();
        Some(Child { mark: format!("%<{inner}>%").into(), shown: shown.into() })
    }
}

/// The child fields a compound field (`%<\_FldIdx 0>%`) names by index: the 360 handles between
/// the child count (90) and the next numeric group (97), in order. A child that is not a plain
/// field keeps its index mark, which no evaluation matches.
fn child_handles(field: &ForeignObject) -> impl Iterator<Item = Handle> + '_ {
    field
        .tags
        .iter()
        .skip_while(|t| t.code != 90)
        .skip(1)
        .take_while(|t| t.code != 97)
        .filter(|t| t.code == 360)
        .filter_map(|t| Handle::parse_hex(t.value.trim()))
}

/// The dictionary entry `key` of a dictionary's groups: the places of the key (group 3) and of
/// the handle it names (the first 350/360 after it outside a 102 `{`..`}` group, before the next
/// entry; the last one there when a group is left open, the extension dictionary group's own
/// link aside), and the handle.
fn acad_entry(tags: &[RawTag], key: &str) -> Option<(usize, usize, Handle)> {
    let at = tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(key))?;
    let rest = tags.get(at + 1..)?;
    // The entry's handle is the first 350/360 after the key outside a 102 `{`..`}` group (an
    // extension dictionary or reactor link of the dictionary itself), before the next key. A
    // group a file never closes would hide it; the handle then follows the group's own links,
    // so the last 350/360 before the next key is taken. An `{ACAD_XDICTIONARY` group's own link
    // (its first) is never taken.
    let mut depth = 0usize;
    let mut last = None;
    let mut own_link_due = false;
    for (k, t) in rest.iter().enumerate() {
        match t.code {
            3 => break,
            102 if t.value.trim().starts_with('{') => {
                depth += 1;
                own_link_due = t.value.trim().eq_ignore_ascii_case("{ACAD_XDICTIONARY");
            }
            102 => {
                depth = depth.saturating_sub(1);
                own_link_due = false;
            }
            350 | 360 if depth == 0 => return Some((at, at + 1 + k, Handle::parse_hex(t.value.trim())?)),
            350 | 360 if own_link_due => own_link_due = false,
            350 | 360 => last = Some(k),
            _ => {}
        }
    }
    if depth == 0 {
        return None;
    }
    let k = last?;
    Some((at, at + 1 + k, Handle::parse_hex(rest.get(k)?.value.trim())?))
}

/// The owner of an object: its first group 330 outside the reactor groups (102 `{`..`}`).
fn owner_of(o: &ForeignObject) -> Option<Handle> {
    let mut depth = 0usize;
    for t in o.tags.iter().take_while(|t| t.code < 1000) {
        match t.code {
            102 if t.value.trim().starts_with('{') => depth += 1,
            102 => depth = depth.saturating_sub(1),
            330 if depth == 0 => return Handle::parse_hex(t.value.trim()),
            _ => {}
        }
    }
    None
}

/// A field object's code: its groups 2 and 3 before the child count (90); `None` when they come
/// to more than [`MAX_CODE`] (a cut code could read as another).
fn code_of(field: &ForeignObject) -> Option<String> {
    let mut code = String::new();
    for t in field.tags.iter().take_while(|t| t.code != 90).filter(|t| matches!(t.code, 2 | 3)) {
        if t.value.len() > MAX_CODE.saturating_sub(code.len()) {
            return None;
        }
        code.push_str(&t.value);
    }
    Some(code)
}

/// What MTEXT contents display, formatting codes left out: enough to tell whether the contents
/// still say what a field cached.
fn displayed(contents: &str) -> String {
    let contents = craft_dxf::mtext::unescape_codes(contents);
    let mut out = String::new();
    for token in Tokens::new(&contents, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') => out.push('\n'),
            Token::Control('~') => out.push(' '),
            Token::Control(c @ ('\\' | '{' | '}')) => out.push(c),
            Token::Stack(raw) => out.push_str(raw),
            Token::Unknown(c) => {
                out.push('\\');
                out.push(c);
            }
            Token::Char('\r') => {}
            Token::Char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// `template` with each index mark `%<\_FldIdx N>%` replaced by `pick(N)` (a mark `pick` has no
/// text for stays), in one pass over `template`: what is put in is never searched for marks
/// again. `None` when the result would pass [`MAX_CODE`].
fn expand_marks<S: AsRef<str>>(template: &str, pick: impl Fn(usize) -> Option<S>) -> Option<String> {
    let mut out = String::new();
    mark_pieces(template, pick, |piece| out.push_str(piece))?;
    Some(out)
}

/// The length of [`expand_marks`], with nothing copied.
fn expanded_len<S: AsRef<str>>(template: &str, pick: impl Fn(usize) -> Option<S>) -> Option<usize> {
    mark_pieces(template, pick, |_| {})
}

/// Gives `put` the pieces of [`expand_marks`] in order, and returns their length; `None` when
/// it would pass [`MAX_CODE`], before the piece that passes it is given.
fn mark_pieces<S: AsRef<str>>(template: &str, pick: impl Fn(usize) -> Option<S>, mut put: impl FnMut(&str)) -> Option<usize> {
    const OPEN: &str = "%<\\_FldIdx ";
    let mut len = 0usize;
    // Checked first: a child's cached text has no limit of its own.
    let mut add = |piece: &str| {
        len = len.checked_add(piece.len()).filter(|&n| n <= MAX_CODE)?;
        put(piece);
        Some(len)
    };
    let mut rest = template;
    while let Some(start) = rest.find(OPEN) {
        add(rest.get(..start)?)?;
        let after = rest.get(start..)?;
        let Some(end) = after.find(">%") else {
            return add(after);
        };
        let mark = after.get(..end + 2)?;
        let index = after.get(OPEN.len()..end)?.trim().parse::<usize>().ok();
        match index.and_then(&pick) {
            Some(text) => add(text.as_ref())?,
            None => add(mark)?,
        };
        rest = after.get(end + 2..)?;
    }
    add(rest)
}

impl TextField {
    /// The text the field shows on the layout named `tab` (`Model` for model space), or `None`
    /// when the field is anything but literal text and `CTAB` variables: then its cached text
    /// stays. An unknown CTAB format preserves cached text when present. Without a cache,
    /// the layout name is shown as written. [`Self::text_for`] separately protects edits.
    pub fn text_on(&self, tab: &str) -> Option<String> {
        let code = self.code.trim();
        // With cached text, a format that is not known leaves that text; without, it shows the tab.
        let strict = !self.cached.is_empty();
        // A field that is the whole text carries no `%<` `>%` marks.
        if !code.contains("%<") {
            return ctab(code, tab, strict);
        }
        let mut out = String::new();
        let mut rest = &*self.code;
        while let Some(start) = rest.find("%<") {
            out.push_str(rest.get(..start)?);
            let after = rest.get(start + 2..)?;
            let end = after.find(">%")?;
            out.push_str(&ctab(after.get(..end)?.trim(), tab, strict)?);
            if out.len() > MAX_CODE {
                return None;
            }
            rest = after.get(end + 2..)?;
        }
        out.push_str(rest);
        (out.len() <= MAX_CODE).then_some(out)
    }

    /// The text to show for a text whose value is `value`, on `tab`: the field's, while the
    /// value still matches the cached text or, without a cache, the value loaded from the file.
    pub fn text_for(&self, value: &str, tab: &str) -> Option<String> {
        // The text the field started from: the cached text, else what the text read as when
        // loaded. Edited since, it keeps what it was edited to. With neither known, the field is
        // evaluated wherever it shows.
        let start = if self.cached.is_empty() { self.loaded.as_deref() } else { Some(&*self.cached) };
        if start.is_some_and(|s| s != value) {
            return None;
        }
        self.text_on(tab)
    }

    /// Replace the cached text in MTEXT with its value on `tab`. Without a cache,
    /// only the original, unedited contents provide a replacement anchor.
    pub fn in_contents(&self, contents: &str, tab: &str) -> Option<String> {
        // A layout name is literal text, even inside an MTEXT formatting group.
        let tab = tab.replace('\\', "\\\\").replace('{', "\\{").replace('}', "\\}");
        let shown = self.text_on(&tab)?;
        let visible;
        let anchor = if self.cached.is_empty() {
            if self.loaded_contents.as_deref().or(self.loaded.as_deref()) != Some(contents) {
                return None;
            }
            if contents.is_empty() {
                return Some(shown);
            }
            // Preserve surrounding formatting. If controls split the visible text
            // into several runs, there is no single safe range to replace.
            visible = displayed(contents);
            if visible.is_empty() {
                return None;
            }
            visible.as_str()
        } else {
            if *self.cached == *shown || !contents.contains(&*self.cached) || displayed(contents) != displayed(&self.cached) {
                return None;
            }
            &*self.cached
        };
        let want = displayed(&shown);
        // The first place may be in a formatting code (a font's name): take the one that shows.
        contents.match_indices(anchor).take(MAX_PLACES).find_map(|(at, found)| {
            let out = [contents.get(..at)?, &shown, contents.get(at + found.len()..)?].concat();
            (displayed(&out) == want).then_some(out)
        })
    }
}

/// A `\AcVar ctab [\f "format"]` field expression on `tab`.
fn ctab(expr: &str, tab: &str, strict: bool) -> Option<String> {
    let rest = expr.strip_prefix("\\AcVar")?.trim_start();
    let name_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    if !rest.get(..name_end)?.eq_ignore_ascii_case("ctab") {
        return None;
    }
    let format = rest.get(name_end..)?.trim();
    // `%tc1`: upper case, `%tc2`: lower case, `%tc3`: first capital, `%tc4`: title case (the file
    // saved from `Model` caches `MODEL` or the like). Only uncached fields fall back to the raw tab name.
    // Each `%tc` token is read whole: `%tc10` is not `%tc1`.
    let code = |n: &str| {
        format.starts_with("\\f") && format.split("%tc").skip(1).any(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric()).next() == Some(n))
    };
    Some(if code("1") {
        tab.to_uppercase()
    } else if code("2") {
        tab.to_lowercase()
    } else if code("3") {
        let mut chars = tab.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect()).unwrap_or_default()
    } else if code("4") {
        let mut out = String::with_capacity(tab.len());
        let mut start = true;
        for c in tab.chars() {
            if start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            start = c.is_whitespace();
        }
        out
    } else if strict && !format.is_empty() {
        return None;
    } else {
        tab.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::{TextField, expand_marks};

    fn field(code: &str, cached: &str) -> TextField {
        TextField { code: code.into(), cached: cached.into(), loaded: None, loaded_contents: None }
    }

    #[test]
    fn ctab_follows_the_tab_and_its_case_format() {
        assert_eq!(field("\\AcVar ctab \\f \"%tc1\"", "MODEL").text_on("Sheet-01").as_deref(), Some("SHEET-01"));
        assert_eq!(field("\\AcVar CTAB \\f \"%tc2\"", "model").text_on("Sheet-01").as_deref(), Some("sheet-01"));
        assert_eq!(field("\\AcVar ctab", "Model").text_on("A1").as_deref(), Some("A1"));
        assert_eq!(field("Sheet %<\\AcVar ctab \\f \"%tc1\">% of 2", "Sheet MODEL of 2").text_on("a").as_deref(), Some("Sheet A of 2"));
    }

    #[test]
    fn other_fields_keep_their_cached_text() {
        assert_eq!(field("\\AcVar Filename \\f \"%fn2\"", "x").text_on("A"), None);
        assert_eq!(field("%<\\AcVar ctab>% %<\\AcVar Date>%", "x").text_on("A"), None);
        assert_eq!(field("%<\\AcVar ctab", "x").text_on("A"), None);
        assert_eq!(field("", "x").text_on("A"), None);
    }

    #[test]
    fn first_capital_and_title_case_formats() {
        assert_eq!(field("\\AcVar ctab \\f \"%tc3\"", "Model").text_on("mY sHEET 01").as_deref(), Some("My sheet 01"));
        assert_eq!(field("\\AcVar ctab \\f \"%tc4\"", "Model").text_on("mY sHEET 01").as_deref(), Some("My Sheet 01"));
        assert_eq!(field("\\AcVar ctab \\f \"%tc3\"", "Model").text_on("").as_deref(), Some(""));
    }

    #[test]
    fn an_uncached_field_is_evaluated_only_while_the_text_is_as_loaded() {
        let f = TextField { code: "\\AcVar ctab \\f \"%tc1\"".into(), cached: "".into(), loaded: Some(String::new()), loaded_contents: None };
        assert_eq!(f.text_for("", "S1").as_deref(), Some("S1"));
        assert_eq!(f.text_for("HELLO", "S1"), None);
        let g = TextField { loaded: Some("old".into()), ..f };
        assert_eq!(g.text_for("old", "S1").as_deref(), Some("S1"));
        assert_eq!(g.text_for("HELLO", "S1"), None);
    }

    #[test]
    fn an_unknown_format_shows_the_tab_as_named_only_without_cached_text() {
        assert_eq!(field("\\AcVar ctab \\f \"%xx9\"", "").text_on("Sheet-01").as_deref(), Some("Sheet-01"));
        // With cached text the format is not understood: the cached text stays.
        assert_eq!(field("\\AcVar ctab \\f \"%xx9\"", "MODEL").text_on("Sheet-01"), None);
        assert_eq!(field("\\AcVar ctab", "MODEL").text_on("Sheet-01").as_deref(), Some("Sheet-01"));
    }

    #[test]
    fn a_field_without_cached_text_is_evaluated() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "");
        assert_eq!(f.text_for("anything", "S1").as_deref(), Some("S1"));
        assert_eq!(f.text_for("", "S1").as_deref(), Some("S1"));
    }

    #[test]
    fn an_edited_value_is_not_replaced() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        assert_eq!(f.text_for("MODEL", "S1").as_deref(), Some("S1"));
        assert_eq!(f.text_for("MY TITLE", "S1"), None);
    }

    #[test]
    fn mtext_keeps_its_formatting() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        assert_eq!(f.in_contents("{\\fArial|b1;MODEL}", "S1").as_deref(), Some("{\\fArial|b1;S1}"));
        assert_eq!(f.in_contents("{\\fArial|b1;other}", "S1"), None);
        assert_eq!(f.in_contents(r"{\fArial|b1;MODEL}", "A{1}").as_deref(), Some(r"{\fArial|b1;A\{1\}}"));
        assert_eq!(f.in_contents("MODEL", r"A\P").as_deref(), Some(r"A\\P"));
        assert_eq!(f.text_on("A{1}").as_deref(), Some("A{1}"));
    }

    #[test]
    fn uncached_mtext_needs_an_unchanged_baseline_and_a_safe_replacement() {
        let mut f = field("\\AcVar ctab", "");
        assert_eq!(f.in_contents("MODEL", "S1"), None);
        let contents = r"{\fMODEL;MODEL}";
        f.loaded = Some(contents.into());
        assert_eq!(f.in_contents(contents, "A{1}").as_deref(), Some(r"{\fMODEL;A\{1\}}"));
        assert_eq!(f.in_contents("MODEL-EDIT", "S1"), None);
        let split = r"MO{\C1;DEL}";
        f.loaded = Some(split.into());
        assert_eq!(f.in_contents(split, "S1"), None);
    }

    #[test]
    fn an_edited_mtext_that_still_holds_the_cached_text_is_not_replaced() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        for edited in ["MODEL-EDIT", "{\\fArial;A MODEL}", "MODEL\\Pmore"] {
            assert_eq!(f.in_contents(edited, "S1"), None, "{edited}");
        }
        // A font of the same name is not the text shown.
        assert_eq!(f.in_contents("{\\fMODEL;MODEL}", "S1").as_deref(), Some("{\\fMODEL;S1}"));
    }

    #[test]
    fn a_case_token_is_read_whole() {
        assert_eq!(field("\\AcVar ctab \\f \"%tc10\"", "MODEL").text_on("Sheet-01"), None);
        assert_eq!(field("\\AcVar ctab \\f \"%tc1x\"", "MODEL").text_on("Sheet-01"), None);
        assert_eq!(field("\\AcVar ctab \\f \"%tc1%qf1\"", "MODEL").text_on("Sheet-01").as_deref(), Some("SHEET-01"));
    }

    #[test]
    fn a_code_longer_than_the_budget_is_rejected_not_cut() {
        use super::{MAX_CODE, code_of};
        use crate::foreign::ForeignObject;
        use crate::{Handle, RawTag};
        let object = |parts: &[usize]| ForeignObject {
            handle: Handle(1),
            kind: "FIELD".into(),
            tags: parts.iter().map(|n| RawTag { code: 2, value: "x".repeat(*n) }).collect(),
        };
        assert_eq!(code_of(&object(&[MAX_CODE - 1, 1])).map(|c| c.len()), Some(MAX_CODE));
        assert!(code_of(&object(&[MAX_CODE - 1, 2])).is_none());
        assert!(code_of(&object(&[MAX_CODE + 1])).is_none());
    }

    #[test]
    fn a_cache_beyond_the_expansion_limit_still_protects_the_field() {
        use super::{MAX_CHILDREN, MAX_GONE};
        use crate::foreign::{Foreign, ForeignObject};
        use crate::{Handle, RawTag};

        let uncached = |count: usize, last: &str| {
            let mut f = Foreign::default();
            let tag = |code, value: &str| RawTag { code, value: value.into() };
            let dict = |h, key, target| ForeignObject { handle: Handle(h), kind: "DICTIONARY".into(), tags: vec![tag(3, key), tag(360, target)] };
            f.objects.push(dict(1, "ACAD_FIELD", "2"));
            f.objects.push(dict(2, "TEXT", "3"));
            let mut tags = vec![tag(90, &count.to_string())];
            for i in 1..=count {
                let h = i as u64 + 3;
                tags.push(tag(360, &format!("{h:X}")));
                let shown = if i == count { last } else { "" };
                f.objects.push(ForeignObject { handle: Handle(h), kind: "FIELD".into(), tags: vec![tag(301, shown)] });
            }
            tags.push(tag(97, "0"));
            f.objects.push(ForeignObject { handle: Handle(3), kind: "FIELD".into(), tags });
            f.uncached(Handle(1))
        };
        assert!(uncached(MAX_CHILDREN + 1, ""));
        assert!(!uncached(MAX_CHILDREN + 1, "MODEL"));
        assert!(uncached(MAX_GONE + 1, ""));
        assert!(!uncached(MAX_GONE + 1, "MODEL"));
    }

    #[test]
    fn marks_are_expanded_in_one_pass() {
        let pick = |i: usize| match i {
            0 => Some("a %<\\_FldIdx 1>% b".to_string()),
            1 => Some("one".to_string()),
            _ => None,
        };
        // Index 0's text names mark 1, which is not expanded again; mark 2 has no text.
        assert_eq!(expand_marks("%<\\_FldIdx 0>%|%<\\_FldIdx 1>%|%<\\_FldIdx 2>%", pick).as_deref(), Some("a %<\\_FldIdx 1>% b|one|%<\\_FldIdx 2>%"));
        assert_eq!(expand_marks("x %<\\_FldIdx 0", pick).as_deref(), Some("x %<\\_FldIdx 0"));
    }

    #[test]
    fn the_ctab_question_is_worked_out_once_until_the_objects_change() {
        use crate::foreign::{Foreign, ForeignObject};
        use crate::{Handle, RawTag};
        let field = |h: u64, code: &str| ForeignObject {
            handle: Handle(h),
            kind: "FIELD".into(),
            tags: vec![RawTag { code: 1, value: "AcVar".into() }, RawTag { code: 2, value: code.into() }],
        };
        let mut f = Foreign::default();
        f.objects.push(field(1, "\\AcVar Date"));
        for _ in 0..50 {
            assert!(!f.has_ctab_fields());
        }
        let after_first = f.object_index.ctab_scans();
        assert!(after_first <= 1, "the flag was worked out {after_first} times for unchanged objects");
        f.objects.push(field(2, "\\AcVar ctab"));
        assert!(f.has_ctab_fields(), "a field added later is seen");
        f.objects.pop();
        assert!(!f.has_ctab_fields(), "a field taken away is no longer seen");
    }
}
