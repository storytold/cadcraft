//! Data from a drawing file that CADCraft does not model, kept so that saving the drawing writes
//! it back: other programs' objects, extension dictionaries, xdata and properties (#528).
//!
//! It is kept as the file's own DXF groups, with the file's handles. The file reader fills it and
//! the writer puts it back, pointing references at whatever now has the referenced role (the
//! named object dictionary, a table record, a block, an entity); references to objects that are
//! gone are dropped. Commands don't edit it, apart from RENAME re-keying what a renamed record
//! carries ([`Foreign::rename`]) and renaming a kept material ([`Foreign::rename_material`]).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::{Handle, RawTag};

mod copies;
pub use copies::follow_handles;

/// What a file handle stood for when the object it named is one CADCraft writes itself (under a
/// new handle on save): a kind and an upper-case name, e.g. `("LAYER", "WALLS")`,
/// `("TABLE", "LAYER")`, `("BLOCK", "DOOR")`, `("NOD", "")` for the named object dictionary and
/// `("NOD", "ACAD_GROUP")` for one of its entries.
pub type ForeignKey = (String, String);

/// A non-graphical object of a type or role CADCraft does not model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignObject {
    /// Its handle in the file it came from (kept on save).
    pub handle: Handle,
    /// Its DXF type (group 0), e.g. `XRECORD`.
    pub kind: String,
    /// Its groups after the type, as read.
    pub tags: Vec<RawTag>,
}

/// Where a visual style that came in with a block is from ([`Foreign::style_sources`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleSource {
    /// The `$ACADVER` of its file ([`Foreign::version`]), if known.
    pub version: Option<String>,
    /// It came from a file before 2013, whatever `version` says ([`Foreign::older_styles`]).
    pub older: bool,
}

/// What an entity, table record or block carries beyond what CADCraft models.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignExtra {
    /// Its extension dictionary (one of [`Foreign::objects`]).
    pub xdict: Option<Handle>,
    /// Objects of [`Foreign::objects`] that react to it (persistent reactors).
    pub reactors: Vec<Handle>,
    /// Other applications' extended data of a table record or block: groups from `1001` on. An
    /// entity's is part of the entity ([`crate::Common::xdata`]), so it follows the entity's copies.
    pub xdata: Vec<RawTag>,
    /// The colour book colour (group 430) and the true colour (group 420) it was read with: it is
    /// written back while the colour is unchanged.
    pub color_book: Option<(String, String)>,
    /// Other unmodelled property groups (material 347, shadow mode 284).
    pub props: Vec<RawTag>,
    /// Unmodelled groups of the record's own last subclass, written just before its xdata. Filled
    /// on save from the entity itself ([`crate::Viewport::extra`]), so that copies keep them.
    pub tail: Vec<RawTag>,
    /// A lightweight polyline's vertex identifiers (group 91, DXF 2010 and later) as read: one per
    /// vertex in the polyline's order; empty when the file gave none. Geometric constraints name the
    /// polyline's segments by them, so they are written back while the polyline's vertices are
    /// where they were read ([`vertex_ids_for`]).
    pub vertex_ids: Vec<VertexId>,
}

/// A vertex of a lightweight polyline as it was read: its identifier and its point as the
/// polyline has it once read (a polyline whose normal points down is read mirrored in x).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexId {
    /// The identifier (group 91); 0 for a vertex without one.
    pub id: i32,
    pub x: f64,
    pub y: f64,
}

/// The identifiers `kept` gives the vertices at `points`, in their order, while every vertex is
/// where it was read. `None` once a vertex was added, removed, moved or the order changed: the
/// identifiers no longer say which vertex is which.
pub fn vertex_ids_for(kept: &[VertexId], points: impl ExactSizeIterator<Item = (f64, f64)> + Clone) -> Option<Vec<i32>> {
    if kept.is_empty() || kept.len() != points.len() {
        return None;
    }
    kept.iter().zip(points).all(|(k, (x, y))| k.x == x && k.y == y).then(|| kept.iter().map(|k| k.id).collect())
}

impl ForeignExtra {
    pub fn is_empty(&self) -> bool {
        self.xdict.is_none()
            && self.reactors.is_empty()
            && self.xdata.is_empty()
            && self.color_book.is_none()
            && self.props.is_empty()
            && self.tail.is_empty()
            && self.vertex_ids.is_empty()
    }
}

/// The [`Foreign::handles`] kind of an extension dictionary and what it lists, named by its owner
/// and the keys down to it.
pub const XDICT_ROLE: &str = "XDICT";

/// The kind of an image definition's role ([`Foreign::handles`]).
pub const IMAGE_ROLE: &str = "NOD/ACAD_IMAGE_DICT";

/// The role of the image definition of `path` under `name`. A definition holds one file, so two
/// files under one name are two roles: a definition keeps its handle only while its name still
/// stands for its own file.
pub fn image_role(name: &str, path: &str) -> ForeignKey {
    (IMAGE_ROLE.to_string(), format!("{}\0{path}", up_name(name)))
}

/// The roles a change from `before` to `after` removed ([`Foreign::release_handles`]).
pub fn removed_roles(before: &crate::Drawing, after: &crate::Drawing) -> HashSet<ForeignKey> {
    let mut gone = record_roles(before);
    for kept in record_roles(after) {
        gone.remove(&kept);
    }
    // An image definition holds one file: when a name loses a file, the definition of that file
    // under that name is gone, though another file's under the same name stays.
    let lost: Vec<ForeignKey> =
        gone.iter().filter(|k| k.0 == IMAGE_FILE).filter_map(|k| k.1.split_once('\0')).map(|(n, p)| image_role(n, p)).collect();
    gone.extend(lost);
    gone
}

/// An image's definition name and file, as [`record_roles`] compares them.
const IMAGE_FILE: &str = "IMAGE_FILE";

/// A name as a [`ForeignKey`] holds it.
fn up_name(name: &str) -> String {
    name.trim().to_ascii_uppercase()
}

/// The roles of the records `d` itself holds by name, of its references' attributes, of its
/// linetypes' shape files and of its images' files: what a change is compared by to find the
/// records it removed.
fn record_roles(d: &crate::Drawing) -> HashSet<ForeignKey> {
    let mut out: HashSet<ForeignKey> = HashSet::new();
    let mut put = |kind: &str, name: &str| {
        out.insert((kind.to_string(), up_name(name)));
    };
    d.layers.iter().for_each(|x| put("LAYER", &x.name));
    d.linetypes.iter().for_each(|x| put("LTYPE", &x.name));
    d.text_styles.iter().for_each(|x| put("STYLE", &x.name));
    d.dim_styles.iter().for_each(|x| put("DIMSTYLE", &x.name));
    d.views.iter().for_each(|x| put("VIEW", &x.name));
    d.ucss.iter().for_each(|x| put("UCS", &x.name));
    d.vports.iter().for_each(|x| put("VPORT", &x.name));
    d.foreign.appids.iter().for_each(|x| put("APPID", x));
    let blocks = d.blocks.values().map(|b| b.name.as_str());
    for name in blocks.chain(d.layouts.iter().filter_map(|l| l.block_name.as_deref())) {
        ["BLOCK_RECORD", "BLOCK", "ENDBLK"].iter().for_each(|kind| put(kind, name));
    }
    d.layouts.iter().for_each(|x| put("NOD/ACAD_LAYOUT", &x.name));
    d.groups.iter().for_each(|x| put("NOD/ACAD_GROUP", &x.name));
    d.mline_styles.iter().for_each(|x| put("NOD/ACAD_MLINESTYLE", &x.name));
    d.mleader_styles.iter().for_each(|x| put("NOD/ACAD_MLEADERSTYLE", &x.name));
    d.table_styles.iter().for_each(|x| put("NOD/ACAD_TABLESTYLE", &x.name));
    d.page_setups.iter().for_each(|x| put("NOD/ACAD_PLOTSETTINGS", &x.name));
    d.scales.iter().for_each(|x| put("SCALE", &x.name));
    // A layer state: an entry under the LAYER table's extension dictionary.
    d.layer_states.iter().for_each(|x| put(XDICT_ROLE, &format!("TABLE:LAYER/ACAD_LAYERSTATES/{}", up_name(&x.name))));
    // The unnamed style of a shape file that no named text style stands for, one per file however
    // many linetypes use it: the writer makes it from the linetypes' shape elements.
    let shapes = d.linetypes.iter().flat_map(|l| &l.pattern).filter(|el| el.text.is_none() && el.shape.is_some());
    for file in shapes.filter_map(|el| el.style.as_deref()).map(str::trim).filter(|f| !f.is_empty() && d.text_style(f).is_none()) {
        put("SHAPE_STYLE", file);
    }
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    // Each once, however many images share it.
    let mut images: HashSet<(&str, &str)> = HashSet::new();
    for e in spaces.flat_map(|s| s.iter()) {
        let ins = match &e.kind {
            crate::EntityKind::Insert(ins) => ins,
            crate::EntityKind::Image(image) => {
                images.insert((&image.name, &image.path));
                continue;
            }
            _ => continue,
        };
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for a in &ins.attribs {
            let tag = up_name(&a.tag);
            let n = seen.entry(tag.clone()).or_insert(0);
            put("ATTRIB", &format!("{}/{tag}/{n}", e.handle.hex()));
            *n += 1;
        }
        // The sequence end goes with the attributes.
        if !ins.attribs.is_empty() {
            put("SEQEND", &e.handle.hex());
        }
        // The filter dictionary and the filter go with the clip; a changed boundary keeps them.
        if ins.clip.is_some() {
            let owner = e.handle.hex();
            put(XDICT_ROLE, &format!("{owner}/ACAD_FILTER"));
            put(XDICT_ROLE, &format!("{owner}/ACAD_FILTER/SPATIAL"));
        }
    }
    out.extend(images.into_iter().map(|(name, path)| (IMAGE_FILE.to_string(), format!("{name}\0{path}"))));
    out
}

/// Everything of a file CADCraft keeps without modelling it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Foreign {
    /// Original two-point text (justified, aligned or fit) and style, by entity handle and
    /// attribute position.
    /// Kept with imported metadata so new entities never inherit another entity's fitting. A
    /// copy (COPY and other copying transforms, a paste from the clipboard into this drawing or
    /// another) is given its original's on purpose: it is as its original was read until it
    /// differs from it.
    /// The style is the one the text named when it was read: one copy for each style, shared.
    pub text_fits: BTreeMap<Handle, Vec<(crate::Text, std::sync::Arc<crate::TextStyle>)>>,
    /// The tag, as read, of each justified attribute definition with no default value. Such a
    /// definition draws its tag, so the tag is part of what places its baseline start, and the
    /// copy in [`Foreign::text_fits`] does not hold it. By entity handle.
    pub text_fit_tags: BTreeMap<Handle, String>,

    /// CLASS records (groups after `0 CLASS`) of the kept objects' and entities' types.
    pub classes: Vec<Vec<RawTag>>,
    /// Classes retain every source position, including duplicate names.
    pub complete_class_table: bool,
    /// Kept objects, in file order.
    pub objects: Vec<ForeignObject>,
    /// Entries of the named object dictionary that CADCraft doesn't write itself: (key, object).
    pub dictionary: Vec<(String, Handle)>,
    /// Extras of entities, by handle.
    pub entities: BTreeMap<Handle, ForeignExtra>,
    /// Extras of table records (`("LAYER", "WALLS")`), tables (`("TABLE", "LAYER")`) and blocks
    /// (`("BLOCK", "DOOR")`), by [`ForeignKey`].
    pub records: BTreeMap<ForeignKey, ForeignExtra>,
    /// Blocks whose names differ only in case share a [`ForeignKey`]. Where only one of them came
    /// with data for a key of [`Foreign::records`], its name as read: saving writes that data on
    /// it alone, and RENAME moves it with it alone ([`Foreign::rename_block`]).
    pub record_spellings: BTreeMap<ForeignKey, String>,
    /// For a file handle in [`Foreign::targets`] under a key that such blocks shared in the file: the
    /// name of the block whose record it was, followed through RENAME, so that saving and RENAME keep
    /// a reference to it on that block.
    pub target_spellings: BTreeMap<Handle, String>,
    /// The roles of the file handles the kept data refers to, for objects CADCraft rewrites.
    pub targets: BTreeMap<Handle, ForeignKey>,
    /// The upper-case names of the file's classes in its CLASSES order, kept when the file has
    /// proxy objects or entities: a proxy's class number (group 91) is 500 plus its class's place
    /// here, and saving renumbers it to the written CLASSES (#1812).
    pub class_order: Vec<String>,
    /// The roles of every file handle of an object CADCraft writes itself (table records, tables,
    /// blocks, the named object dictionary and its entries, attributes, vertices, sequence ends,
    /// shape-file styles, image reactors and extension dictionaries), so that AutoLISP names those objects as the file did
    /// (`handent`) and saving gives each the handle it had ([`Foreign::keep_handles`]). A removed
    /// record's handle stays here with no role. Not part of [`Foreign::is_empty`].
    pub handles: BTreeMap<Handle, ForeignKey>,
    /// Saving gives records and kept objects the handles the file had. Set by reading a file; a
    /// drawing written from this one as another drawing (WBLOCK) gets new handles.
    pub keep_handles: bool,
    /// The file's data store section (ACDSDATA, AutoCAD 2013 and later), as read: its groups
    /// after the section name. It holds the ACIS geometry of 3D solids, regions, bodies and
    /// surfaces, which from 2013 on those entities don't carry themselves: each `ACDSRECORD`
    /// names its entity with a 320 handle (see [`Foreign::data_store_entities`]).
    pub data_store: Vec<RawTag>,
    /// The `$ACADVER` of the file all this was read from: its groups are in that version's form.
    /// The drawing's own `$ACADVER` is the version it is saved as, which SAVEAS changes, so a
    /// later save must not take it for this one (#2471).
    pub version: Option<String>,
    /// The visual styles in the older layout ([`old_visual_style`]) came from a file before 2013,
    /// though `version` is a later one: the drawing was opened from an autosave, which says so
    /// (#4870).
    pub older_styles: bool,
    /// The visual styles in the older layout whose source is not this drawing's file (`version`,
    /// `older_styles`), by handle: those that came in with a block (#4966).
    pub style_sources: BTreeMap<Handle, StyleSource>,
    /// Block references with kept annotation scale contexts, as they were read: what a context
    /// is brought up to date from (see [`KeptPlacement`]), by handle.
    pub placements: BTreeMap<Handle, KeptPlacement>,
    /// Tables with a kept content object (TABLECONTENT, a second copy of their cells), as they
    /// were read: a table that differs from it now is saved with its content brought up to date.
    /// By handle.
    pub tables: BTreeMap<Handle, std::sync::Arc<KeptTable>>,
    /// The file's registered applications (APPID names as read, in file order). Saving writes
    /// them all back, whether or not any xdata still names them.
    pub appids: Vec<String>,
    /// Groups of MULTILEADER, HATCH and MTEXT entities that the model does not hold, by entity
    /// handle (see [`KeptGroups`]). Not part of [`Foreign::is_empty`]: it is written only for
    /// an entity that is still as read, and holds nothing for one that is not.
    pub kept: BTreeMap<Handle, KeptGroups>,
    /// The `$ACADVER` of the file whose groups are in [`Foreign::kept`]: hatch and multileader
    /// ones, and an MTEXT's defined height, are written only to a version not older than it.
    /// Separate from [`Foreign::version`], which the DWG writer reads as the version of every
    /// kept object and is left as it was.
    pub kept_version: Option<String>,
}

/// The groups of one entity that the model does not hold, as the file gave them. They are
/// written back only while the entity is as it was read (`fingerprint` is a hash of the model
/// fields they depend on, taken when the file was read); an edited entity is written from the
/// model, as any other.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptGroups {
    /// Hash of the model fields the groups in `parts` describe.
    pub fingerprint: u64,
    /// Groups that stay valid whatever is edited (an MTEXT's drawing direction).
    pub always: Vec<RawTag>,
    /// Groups of the parts of the entity that the fingerprint guards, each with its place (a
    /// multileader's one part holds all its own groups; a hatch's parts are its boundary
    /// loops, by index; an MTEXT's holds its defined height and extents).
    pub parts: Vec<(usize, Vec<RawTag>)>,
}

/// A table with a kept content object as read, and the form of the values in that object, which
/// what is written into it later keeps, in whichever drawing the table is by then.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptTable {
    pub table: crate::Table,
    /// The values are in the form of DXF 2007 and later (with flags, a unit and a format).
    pub modern_values: bool,
}

/// A block reference as read: its insertion point, rotation (radians) and scale, and each of its
/// attributes as read, in order. Its kept contexts were written for it then; what it did since
/// moves them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptPlacement {
    pub insert: crate::geom::Vec3,
    pub rotation: f64,
    pub scale: crate::geom::Vec3,
    pub attribs: Vec<KeptAttrib>,
}

/// An attribute of a block reference as read: its tag, insertion and alignment points and
/// rotation (radians). Found again by tag and place among the reference's attributes with that
/// tag, since the attributes can be reordered or replaced (ATTSYNC) after the file is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptAttrib {
    pub tag: String,
    pub insert: crate::geom::Vec3,
    pub align: crate::geom::Vec3,
    pub rotation: f64,
}

impl Foreign {
    /// The class of the file's CLASSES a proxy's group 91 names (see [`class_number`]), if any.
    /// Saving as DWG keeps a proxy with that class and leaves out one whose class it can't name.
    pub fn proxy_class(&self, tags: &[RawTag]) -> Option<&str> {
        class_index(class_number(tags.iter().map(|r| (r.code, r.value.as_str())))).and_then(|i| self.class_order.get(i)).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
            && self.dictionary.is_empty()
            && self.entities.is_empty()
            && self.records.is_empty()
            && self.classes.is_empty()
            && self.targets.is_empty()
            && self.class_order.is_empty()
            && self.data_store.is_empty()
            && self.placements.is_empty()
            && self.appids.is_empty()
    }

    /// Re-key what is kept for the record named `from` under each of `kinds` (e.g. `["LAYER"]`, or
    /// `["BLOCK_RECORD", "BLOCK", "ENDBLK"]` for a block) to the name `to`, after a rename: its
    /// extras ([`Foreign::records`]) and the roles of its file handles ([`Foreign::targets`]), so
    /// saving writes its xdata, extension dictionary and reactors on the renamed record. Names
    /// compare trimmed and upper-case, as the reader keys them, so a rename that only changes case
    /// changes nothing.
    pub fn rename(&mut self, kinds: &[&str], from: &str, to: &str) {
        let (from, to) = (from.trim().to_ascii_uppercase(), to.trim().to_ascii_uppercase());
        if from == to {
            return;
        }
        for kind in kinds {
            let old: ForeignKey = ((*kind).to_string(), from.clone());
            let new: ForeignKey = ((*kind).to_string(), to.clone());
            if let Some(extra) = self.records.remove(&old) {
                self.records.insert(new.clone(), extra);
            }
            self.targets.values_mut().filter(|k| **k == old).for_each(|k| *k = new.clone());
            self.handles.values_mut().filter(|k| **k == old).for_each(|k| *k = new.clone());
        }
    }

    /// Whether anything is kept for the record named `from` under one of `kinds`: what
    /// [`Foreign::rename`] would re-key.
    pub fn names(&self, kinds: &[&str], from: &str) -> bool {
        let from = from.trim().to_ascii_uppercase();
        let hit = |k: &ForeignKey| k.1 == from && kinds.contains(&k.0.as_str());
        self.records.keys().any(hit) || self.targets.values().any(hit)
    }

    /// The materials a file holds, which CADCraft keeps without modelling them: the entries of
    /// the named object dictionary's `ACAD_MATERIAL` dictionary, as (name as kept, handle of the
    /// MATERIAL object), in the dictionary's order. Objects and layers name a material by its
    /// handle (group 347), so a material's name is only in the dictionary key and the MATERIAL's
    /// group 1.
    pub fn materials(&self) -> Vec<(String, Handle)> {
        let Some(dict) = self.material_dictionary() else { return Vec::new() };
        let tags = &self.objects[dict].tags;
        material_entries(tags).into_iter().map(|(i, h)| (tags[i].value.clone(), h)).collect()
    }

    /// Rename the kept material `from` (any case) to `to`: its `ACAD_MATERIAL` dictionary key and
    /// its MATERIAL object's name (group 1 of `AcDbMaterial`). Returns whether it was renamed:
    /// only when [`Foreign::can_rename_material`] holds, and otherwise nothing changes. The caller
    /// checks the new name. A dictionary that holds the name twice (a malformed file) has its
    /// first entry renamed.
    pub fn rename_material(&mut self, from: &str, to: &str) -> bool {
        let Some(at) = self.material_name_places(from) else { return false };
        self.objects[at.dictionary].tags[at.key].value = to.to_string();
        self.objects[at.material].tags[at.name].value = to.to_string();
        true
    }

    /// Whether [`Foreign::rename_material`] can rename the kept material `from` (any case): the
    /// `ACAD_MATERIAL` dictionary has an entry of that name, its handle names one kept object, a
    /// MATERIAL, and that object has one `AcDbMaterial` subclass holding one name (group 1). A
    /// group 1 before that subclass or in a later one is not the material's name.
    pub fn can_rename_material(&self, from: &str) -> bool {
        self.material_name_places(from).is_some()
    }

    /// Where the kept material `from` (any case) has its names, when
    /// [`Foreign::can_rename_material`] holds.
    fn material_name_places(&self, from: &str) -> Option<MaterialNamePlaces> {
        let dictionary = self.material_dictionary()?;
        let tags = &self.objects[dictionary].tags;
        let (key, handle) = material_entries(tags).into_iter().find(|(i, _)| tags[*i].value.trim().eq_ignore_ascii_case(from.trim()))?;
        let mut objects = self.objects.iter().enumerate().filter(|(_, o)| o.handle == handle);
        let (material, object) = objects.next().filter(|(_, o)| o.kind.trim().eq_ignore_ascii_case("MATERIAL"))?;
        if objects.next().is_some() {
            return None;
        }
        let name = material_name_group(&object.tags)?;
        Some(MaterialNamePlaces { dictionary, key, material, name })
    }

    /// The place in [`Foreign::objects`] of the `ACAD_MATERIAL` dictionary.
    fn material_dictionary(&self) -> Option<usize> {
        let h = self.dictionary.iter().find(|(k, _)| k.trim().eq_ignore_ascii_case("ACAD_MATERIAL"))?.1;
        self.objects.iter().position(|o| o.handle == h && o.kind.trim().eq_ignore_ascii_case("DICTIONARY"))
    }

    /// [`Foreign::rename`] on a drawing's shared copy, which is cloned only when it keeps
    /// something for the renamed record and the name really changes (not only its case).
    pub fn rename_shared(this: &mut std::sync::Arc<Foreign>, kinds: &[&str], from: &str, to: &str) {
        let old = up_name(from);
        let numbered = || this.handles.values().any(|k| k.1 == old && kinds.contains(&k.0.as_str()));
        if !from.trim().eq_ignore_ascii_case(to.trim()) && (this.names(kinds, from) || numbered()) {
            std::sync::Arc::make_mut(this).rename(kinds, from, to);
        }
    }

    /// [`Foreign::rename_shared`] for a block renamed from `from` to `to`. With `twin`, another
    /// block's name differs from `from` only in case and goes on using the shared keys: only the
    /// data that came with `from` ([`Foreign::record_spellings`]) and the file handles that named
    /// it ([`Foreign::target_spellings`]) move.
    pub fn rename_block(this: &mut std::sync::Arc<Foreign>, from: &str, to: &str, twin: bool) {
        if from == to {
            return;
        }
        const KINDS: [&str; 3] = ["BLOCK_RECORD", "BLOCK", "ENDBLK"];
        let key = |kind: &str, name: &str| (kind.to_string(), name.trim().to_ascii_uppercase());
        if !twin {
            let old = KINDS.map(|kind| key(kind, from));
            let named = |h: &Handle| this.targets.get(h).is_some_and(|k| old.contains(k));
            let handles: Vec<Handle> = this.target_spellings.keys().copied().filter(named).collect();
            Foreign::rename_shared(this, &KINDS, from, to);
            let keys: Vec<ForeignKey> = KINDS.iter().flat_map(|kind| [key(kind, from), key(kind, to)]).collect();
            if !handles.is_empty() || keys.iter().any(|k| this.record_spellings.contains_key(k)) {
                let f = std::sync::Arc::make_mut(this);
                keys.iter().for_each(|k| {
                    f.record_spellings.remove(k);
                });
                f.target_spellings.extend(handles.into_iter().map(|h| (h, to.to_string())));
            }
            return;
        }
        let record = this.record_spellings.get(&key("BLOCK_RECORD", from)).cloned();
        for kind in KINDS {
            let (old, new) = (key(kind, from), key(kind, to));
            // A kind without data of its own goes with the block record.
            let owner = this.record_spellings.get(&old).or_else(|| record.as_ref().filter(|_| !this.records.contains_key(&old))).cloned();
            let data = owner.as_deref() == Some(from);
            // A handle whose block is not known goes with the data.
            let named = |h: &Handle| this.target_spellings.get(h).or(owner.as_ref()).is_some_and(|name| name == from);
            let handles: Vec<Handle> = this.targets.iter().filter(|(h, k)| **k == old && named(h)).map(|(h, _)| *h).collect();
            if !data && handles.is_empty() {
                continue;
            }
            let f = std::sync::Arc::make_mut(this);
            if data {
                if let Some(extra) = f.records.remove(&old) {
                    f.records.insert(new.clone(), extra);
                }
                f.record_spellings.remove(&old);
            }
            for h in handles {
                f.targets.insert(h, new.clone());
                if let Some(name) = f.target_spellings.get_mut(&h) {
                    to.clone_into(name);
                }
            }
        }
    }

    /// Forget what is kept under each of `kinds` for the records whose name (upper-case) `gone`
    /// holds for, after they were deleted: a record that takes such a name later starts without it.
    /// A kept reference to one names no record from then on, so saving clears it. The shared copy
    /// is cloned only when it keeps something for one of them.
    pub fn forget_shared(this: &mut std::sync::Arc<Foreign>, kinds: &[&str], gone: impl Fn(&str) -> bool) {
        let hit = |k: &ForeignKey| kinds.contains(&k.0.as_str()) && gone(&k.1);
        Self::release_handles(this, hit);
        if this.records.keys().any(hit) || this.targets.values().any(hit) {
            let f = std::sync::Arc::make_mut(this);
            f.records.retain(|k, _| !hit(k));
            // The role stays, with the empty name no written record has: without a role the handle
            // would read as one that never named a record, and some of those are saved as they were.
            f.targets.values_mut().filter(|k| hit(k)).for_each(|k| k.1.clear());
        }
    }

    /// The records with these roles were removed: their handles stay taken, so that nothing new
    /// is given one, and a record made later under such a name is not saved with it.
    pub fn release_handles(this: &mut std::sync::Arc<Foreign>, gone: impl Fn(&ForeignKey) -> bool) {
        if this.handles.values().any(&gone) {
            std::sync::Arc::make_mut(this).handles.values_mut().filter(|k| gone(k)).for_each(|k| *k = ForeignKey::default());
        }
    }

    /// The entities with a geometry record in the data store: an `ACDSRECORD` naming the entity
    /// (320) that holds its `ASM_Data`. A 320 without one doesn't keep an entity's geometry.
    pub fn data_store_entities(&self) -> std::collections::BTreeSet<Handle> {
        let mut out = std::collections::BTreeSet::new();
        for rec in data_store_records(&self.data_store) {
            let is_record = rec.first().is_some_and(|t| t.value.trim().eq_ignore_ascii_case("ACDSRECORD"));
            if is_record && rec.iter().any(|t| t.code == 2 && t.value.trim().eq_ignore_ascii_case("ASM_Data")) {
                out.extend(data_store_owner(rec).and_then(|t| Handle::parse_hex(t.value.trim())));
            }
        }
        out
    }
}

/// Whether a solid modeler entity (3DSOLID, REGION, BODY) holds its ACIS geometry as SAT text
/// (groups 1 and 3), which DXF 2013 and later no longer has: those files keep it in the data
/// store section, so an entity with SAT text and no record there can't be written to one (#2334).
pub fn sat_text_acis(u: &crate::Unknown, handle: Handle, stored: &std::collections::BTreeSet<Handle>) -> bool {
    ["3DSOLID", "REGION", "BODY"].iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t)) && !stored.contains(&handle) && has_sat_text(&u.tags)
}

/// Whether a solid modeler entity can't be written to a DXF of 2013 and later (`modern`: SAT text
/// with no data store record, [`sat_text_acis`]) or of 2010 and earlier (geometry only in the data
/// store, which those files don't have, and no SAT text to write instead) (#2334).
pub fn acis_left_out(u: &crate::Unknown, handle: Handle, stored: &std::collections::BTreeSet<Handle>, modern: bool) -> bool {
    if modern {
        return sat_text_acis(u, handle, stored);
    }
    ["3DSOLID", "REGION", "BODY"].iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t)) && stored.contains(&handle) && !has_sat_text(&u.tags)
}

/// The entities a DXF of 2013 or later leaves out because they hold SAT-text ACIS data
/// ([`sat_text_acis`]), counted by DXF type, across model space, layouts and block definitions.
pub fn sat_text_dropped(d: &crate::Drawing) -> BTreeMap<String, usize> {
    acis_dropped(d, true)
}

/// The entities a DXF leaves out by [`acis_left_out`], counted like [`sat_text_dropped`].
pub fn acis_dropped(d: &crate::Drawing, modern: bool) -> BTreeMap<String, usize> {
    let stored = d.foreign.data_store_entities();
    let mut out = BTreeMap::new();
    for e in saved_entities(d) {
        if let crate::EntityKind::Unknown(u) = &e.kind
            && acis_left_out(u, e.handle, &stored, modern)
        {
            count(&mut out, &u.dxf_type);
        }
    }
    out
}

/// The entities a DXF file holds: model space, layouts and block definitions. The writer saves
/// xrefs as references: their blocks (and `xref|` ones) hold nothing in the file.
fn saved_entities(d: &crate::Drawing) -> impl Iterator<Item = &std::sync::Arc<crate::Entity>> {
    let own_blocks = d.blocks.values().filter(|b| b.xref_path.is_none() && !xref_dependent(&b.name));
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(own_blocks.map(|b| &b.entities));
    stores.flat_map(|s| s.iter())
}

/// Add one record of DXF type `kind` to `out`.
fn count(out: &mut BTreeMap<String, usize>, kind: &str) {
    let n: &mut usize = out.entry(kind.to_ascii_uppercase()).or_default();
    *n = n.saturating_add(1);
}

/// Whether a DXF type is a proxy (ACAD_PROXY_OBJECT, ACAD_PROXY_ENTITY).
pub fn is_proxy(kind: &str) -> bool {
    let k = kind.trim();
    k.eq_ignore_ascii_case("ACAD_PROXY_OBJECT") || k.eq_ignore_ascii_case("ACAD_PROXY_ENTITY")
}

/// Whether a proxy's groups (after its type) give it a separate string stream: a size above 0 in
/// group 96 (2007) or 162 (2010 and later) after the `AcDbProxy…` marker and outside the `102 {NAME` …
/// `102 }` groups. Before 2007 a proxy's
/// strings are part of its data, so a file of an earlier version has no form for one that keeps
/// them apart (#3229).
pub fn proxy_has_string_stream<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)>) -> bool {
    let mut own = false;
    let mut in_group = false;
    for (code, value) in groups {
        let v = value.as_ref().trim();
        match code {
            102 => in_group = v.starts_with('{'),
            _ if in_group => {}
            100 => own = own || v.to_ascii_lowercase().starts_with("acdbproxy"),
            96 | 162 if own && v.parse::<i64>().is_ok_and(|n| n > 0) => return true,
            _ => {}
        }
    }
    false
}

/// The proxies a DXF earlier than 2007 leaves out because they have a separate string stream
/// ([`proxy_has_string_stream`]), counted by DXF type.
pub fn proxies_dropped_before_2007(d: &crate::Drawing) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let has_strings = |tags: &[RawTag]| proxy_has_string_stream(tags.iter().map(|t| (t.code, t.value.as_str())));
    for e in saved_entities(d) {
        if let crate::EntityKind::Unknown(u) = &e.kind
            && is_proxy(&u.dxf_type)
            && has_strings(&u.tags)
        {
            count(&mut out, &u.dxf_type);
        }
    }
    for o in d.foreign.objects.iter().filter(|o| is_proxy(&o.kind) && has_strings(&o.tags)) {
        count(&mut out, &o.kind);
    }
    out
}

/// Whether a kept object is a VISUALSTYLE in the older of its two layouts, where each property has
/// a group code of its own (71 for the face lighting model, 72 for its quality…). In the newer one
/// group 177 is 3 and the properties are a counted list of values with codes 90, 40, 62, 290 and 1.
///
/// The older groups are in Autodesk's DXF Reference (2010, pp. 208-210:
/// <https://images.autodesk.com/adsk/files/acad_dxf1.pdf>), which lists the same ones in its later
/// editions and has neither 176 nor 177. The newer layout is only known from files others published:
/// `examples_dxf`, `exploration/acis` and `integration_tests/data` of
/// <https://github.com/mozman/ezdxf> at 694b8d5a and `samples` of
/// <https://github.com/DomCR/ACadSharp> at 7a10fa35 (both MIT). In those, 2007 and earlier files
/// have the older layout without 177, 2010 files have it with 177 = 2, and 2013 and 2018 files have
/// the newer one. As the reference allows the older layout in any version, this alone is no reason
/// to leave a style out of a file.
pub fn old_visual_style(o: &ForeignObject) -> bool {
    if !o.kind.trim().eq_ignore_ascii_case("VISUALSTYLE") {
        return false;
    }
    let own = o.tags.iter().skip_while(|t| t.code != 100 || t.value.trim() != "AcDbVisualStyle").skip(1);
    let mut fixed = false;
    for t in own.take_while(|t| t.code != 100 && t.code < 1000) {
        match t.code {
            177 if t.value.trim().parse::<i64>().is_ok_and(|n| n >= 3) => return false,
            // Codes the counted list never uses.
            41..=44 | 63..=67 | 71..=79 | 91..=93 | 170 | 171 | 173..=175 => fixed = true,
            _ => {}
        }
    }
    fixed
}

/// The entries of a kept dictionary's groups: the place of each key (group 3) that a handle
/// (group 350 or 360 that reads as one) follows, with that handle. [`Foreign::materials`] lists
/// them and [`Foreign::rename_material`] renames one of them, so the two agree on what is a
/// material.
fn material_entries(tags: &[RawTag]) -> Vec<(usize, Handle)> {
    let mut out = Vec::new();
    for (i, t) in tags.iter().enumerate() {
        if t.code == 3
            && let Some(next) = tags.get(i + 1)
            && matches!(next.code, 350 | 360)
            && let Some(h) = Handle::parse_hex(next.value.trim())
        {
            out.push((i, h));
        }
    }
    out
}

/// The places in [`Foreign::objects`] of a material's names: the `ACAD_MATERIAL` dictionary and
/// its key (group 3), and the MATERIAL object and its name (group 1).
struct MaterialNamePlaces {
    dictionary: usize,
    key: usize,
    material: usize,
    name: usize,
}

/// The place of a MATERIAL object's name among its groups: the one group 1 of its one
/// `AcDbMaterial` subclass, which runs from that marker (group 100) to the next marker. `None`
/// when there is no such subclass, more than one, or not exactly one group 1 in it.
fn material_name_group(tags: &[RawTag]) -> Option<usize> {
    let is_marker = |t: &RawTag| t.code == 100 && t.value.trim().eq_ignore_ascii_case("AcDbMaterial");
    let mut markers = tags.iter().enumerate().filter(|(_, t)| is_marker(t));
    let (marker, _) = markers.next()?;
    if markers.next().is_some() {
        return None;
    }
    let start = marker + 1;
    let end = tags.iter().skip(start).position(|t| t.code == 100).map_or(tags.len(), |k| start + k);
    let mut names = (start..end).filter(|&i| tags[i].code == 1);
    let name = names.next()?;
    names.next().is_none().then_some(name)
}

/// Whether a symbol name belongs to an attached xref (`xref|name`): the DXF writer leaves such
/// symbols out, and the contents of xref blocks too ([`Block::xref_path`](crate::Block::xref_path)).
pub fn xref_dependent(name: &str) -> bool {
    name.contains('|')
}

/// The records of a data store section's groups: each starts at a `0` group and runs to the next
/// (the section's own groups before the first record are not part of one).
pub fn data_store_records(tags: &[RawTag]) -> Vec<&[RawTag]> {
    let mut out = Vec::new();
    let mut start = tags.iter().position(|t| t.code == 0).unwrap_or(tags.len());
    while start < tags.len() {
        let end = tags.iter().skip(start + 1).position(|t| t.code == 0).map_or(tags.len(), |k| start + 1 + k);
        out.push(tags.get(start..end).unwrap_or(&[]));
        start = end;
    }
    out
}

/// The ACIS version a modeler entity's SAT text declares (the first number of its first line:
/// 400, 700, 21800…), if it has SAT text.
pub fn sat_version(tags: &[RawTag]) -> Option<u32> {
    let marked = tags.iter().take_while(|r| r.code < 1000).any(|r| r.code == 100);
    let mut in_modeler = !marked;
    for r in tags.iter().take_while(|r| r.code < 1000) {
        if r.code == 100 {
            in_modeler = r.value.trim().eq_ignore_ascii_case("AcDbModelerGeometry");
        } else if in_modeler && r.code == 1 {
            let first = r.value.split_whitespace().next()?;
            // DXF before 2013 encodes SAT text: each character but a space is 159 minus it ("hoo" is 700).
            return first.parse().ok().or_else(|| first.bytes().map(|b| char::from(159u8.wrapping_sub(b))).collect::<String>().parse().ok());
        }
    }
    None
}

/// Whether an entity's groups hold SAT text: groups 1 and 3 inside its `AcDbModelerGeometry`
/// subclass. A file of a version before the subclass markers has no `100` groups: all of its
/// groups (before the extended data) are the entity's.
pub fn has_sat_text(tags: &[RawTag]) -> bool {
    let own = tags.iter().take_while(|r| r.code < 1000);
    let marked = tags.iter().take_while(|r| r.code < 1000).any(|r| r.code == 100);
    let mut in_modeler = !marked;
    for r in own {
        if r.code == 100 {
            in_modeler = r.value.trim().eq_ignore_ascii_case("AcDbModelerGeometry");
        } else if in_modeler && (r.code == 1 || r.code == 3) {
            return true;
        }
    }
    false
}

/// Whether a group of kept data holds the handle of another object (DXF Reference, group code
/// ranges): arbitrary object handles (320-329), soft and hard pointers and owners (330-369),
/// handle strings (390-399), hard pointers (480-481) and xdata database handles (1005). The
/// reader, the writer and any copy of kept data use this one list, so a handle none of them sees
/// is never left pointing at whatever has that number elsewhere.
///
/// The DXF Reference says 320-329 are taken as is, not translated when a drawing is inserted or
/// attached. They are in the list on purpose: a value kept verbatim would name whatever has that
/// number in the drawing it lands in, so a copy points it at the copied object or clears it.
/// Saving a drawing is no such move: there a value that names nothing in it stays as read.
pub fn is_handle_group(code: i32) -> bool {
    matches!(code, 320..=369 | 390..=399 | 480..=481 | 1005)
}

/// The group naming the entity a data store record belongs to: its first `320`. A record is kept
/// or dropped by this handle alone, in the writer and wherever the store is read.
pub fn data_store_owner(record: &[RawTag]) -> Option<&RawTag> {
    record.iter().find(|t| t.code == 320)
}

impl Foreign {
    /// Where the kept visual style `style` is from: its own source, else this drawing's file.
    pub fn style_source(&self, style: Handle) -> StyleSource {
        let drawing = || StyleSource { version: self.version.clone(), older: self.older_styles };
        self.style_sources.get(&style).cloned().unwrap_or_else(drawing)
    }

    /// The kept objects by handle (the first of any that share one). A caller that copies several
    /// trees from one drawing builds it once and passes it to [`Foreign::tree_in`] and
    /// [`Foreign::adopt_linked_tree`].
    pub fn object_index(&self) -> BTreeMap<Handle, &ForeignObject> {
        let mut m = BTreeMap::new();
        for o in &self.objects {
            m.entry(o.handle).or_insert(o);
        }
        m
    }

    /// The kept object `root` and the kept objects it owns, directly or not (dictionary entries
    /// and child pointers, groups 350 and 360), `root` first.
    pub fn tree(&self, root: Handle) -> Vec<Handle> {
        // Indexed once: a file can keep many objects, and a lookup per pointer would grow with
        // their product.
        Self::tree_in(&self.object_index(), root)
    }

    /// [`Foreign::tree`] with the drawing's [`Foreign::object_index`] already built.
    pub fn tree_in(by_handle: &BTreeMap<Handle, &ForeignObject>, root: Handle) -> Vec<Handle> {
        let mut out = vec![root];
        let mut seen = BTreeSet::from([root]);
        let mut i = 0;
        while let Some(&h) = out.get(i) {
            i += 1;
            let Some(o) = by_handle.get(&h) else { continue };
            for c in o.tags.iter().filter(|t| matches!(t.code, 350 | 360)).filter_map(|t| Handle::parse_hex(t.value.trim())) {
                if out.len() < 4096 && by_handle.contains_key(&c) && seen.insert(c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Copy the objects of `tree` (see [`Foreign::tree`]) of `src` into this one under the handles
    /// `fresh` (the same order; two more follow for a field list), `owner` taking the place of the
    /// root's owner. References ([`is_handle_group`]) to objects outside the tree become null.
    /// Fields keep a field list: when the tree holds a field, this one gets a copy of the source's
    /// if it has none. Proxy objects keep their class ([`Foreign::adopt_proxy_class`]).
    pub fn adopt_tree(&mut self, src: &Foreign, tree: &[Handle], fresh: &[Handle], owner: Handle) {
        self.adopt_linked_tree(src, &src.object_index(), tree, fresh, owner, &BTreeMap::new());
    }

    /// [`Foreign::adopt_tree`] with `src`'s [`Foreign::object_index`] already built, where a
    /// reference to something outside the tree that `links` names (an object of the source copied
    /// along with the tree, such as an entity of the block whose dictionary it is) points at the
    /// handle `links` gives it instead of becoming null. Returns how many references became null.
    pub fn adopt_linked_tree(
        &mut self,
        src: &Foreign,
        by_handle: &BTreeMap<Handle, &ForeignObject>,
        tree: &[Handle],
        fresh: &[Handle],
        owner: Handle,
        links: &BTreeMap<Handle, Handle>,
    ) -> usize {
        if fresh.len() < tree.len() + 2 {
            return 0;
        }
        let map: BTreeMap<Handle, Handle> = tree.iter().copied().zip(fresh.iter().copied()).collect();
        let mut kinds = Vec::new();
        let mut cleared = 0;
        // What owns the root in the source: its group 330 outside the `102 {NAME` … `102 }` groups.
        // A reactor in such a group is another object's handle, and takes `owner` only when it
        // names that same owner.
        let root_owner = tree.first().and_then(|r| by_handle.get(r)).and_then(|o| owner_of(&o.tags));
        for (n, h) in tree.iter().enumerate() {
            let Some(o) = by_handle.get(h) else { continue };
            let mut c = (*o).clone();
            let Some(&new) = fresh.get(n) else { continue };
            c.handle = new;
            let mut in_group = false;
            for t in &mut c.tags {
                if t.code == 102 {
                    in_group = t.value.trim().starts_with('{');
                } else if t.code == 5 {
                    t.value = new.hex();
                } else if is_handle_group(t.code) {
                    let old = Handle::parse_hex(t.value.trim()).filter(|h| h.0 != 0);
                    let owns = n == 0 && t.code == 330 && (!in_group || (old.is_some() && old == root_owner));
                    let to = old.and_then(|h| map.get(&h).or_else(|| links.get(&h)).copied()).or(owns.then_some(owner));
                    if to.is_none() && old.is_some() {
                        cleared += 1;
                    }
                    t.value = to.map_or_else(|| "0".to_string(), Handle::hex);
                }
            }
            if is_proxy(&c.kind) {
                self.adopt_proxy_class(src, &mut c.tags);
            }
            kinds.push(c.kind.clone());
            if old_visual_style(o) {
                self.style_sources.insert(new, src.style_source(*h));
            }
            self.objects.push(c);
        }
        // Only a tree that holds a field needs the field list (a block record's dictionary usually
        // holds none). Asked first: finding the list walks every kept object of both drawings.
        if kinds.iter().any(|k| k.eq_ignore_ascii_case("FIELD"))
            && let (Some(&h), Some(&nod)) = (fresh.get(tree.len()), fresh.get(tree.len() + 1))
        {
            kinds.extend(self.adopt_field_list(src, h, nod));
        }
        for k in kinds {
            let named = |c: &Vec<RawTag>| c.iter().any(|t| t.code == 1 && t.value.eq_ignore_ascii_case(&k));
            if !self.classes.iter().any(named) {
                src.classes.iter().filter(|c| named(c)).for_each(|c| self.push_class(c));
            }
        }
        cleared
    }

    /// Copy the field list of `src`, without its fields, when this one has none: under the handle
    /// `h`, with `nod` for the named object dictionary. Returns its type when it was copied.
    fn adopt_field_list(&mut self, src: &Foreign, h: Handle, nod: Handle) -> Option<String> {
        let list = src.objects.iter().find(|o| o.kind == "FIELDLIST").filter(|_| !self.objects.iter().any(|o| o.kind == "FIELDLIST"))?;
        let mut c = list.clone();
        c.handle = h;
        for t in &mut c.tags {
            match t.code {
                5 => t.value = h.hex(),
                330 => t.value = "0".to_string(),
                _ => {}
            }
        }
        if let Some(t) = c.tags.iter_mut().find(|t| t.code == 330) {
            t.value = nod.hex();
        }
        self.targets.insert(nod, ("NOD".to_string(), String::new()));
        self.dictionary.push(("ACAD_FIELDLIST".to_string(), h));
        self.objects.push(c);
        Some(list.kind.clone())
    }

    /// Point the class number (group 91) in the `tags` of a proxy copied from `src` at the same
    /// class here, adding the class when this drawing lacks it: the number is a place in the
    /// source's CLASSES, which names another class or none here (#4295). A number that names no
    /// class in `src` becomes 0, which names none here either.
    pub fn adopt_proxy_class(&mut self, src: &Foreign, tags: &mut [RawTag]) {
        let Some(at) = class_group(tags.iter().map(|t| (t.code, t.value.as_str()))) else { return };
        let old = class_index(class_number(tags.iter().map(|t| (t.code, t.value.as_str()))));
        let new = old.and_then(|i| self.adopt_class(src, i)).and_then(|i| i64::try_from(i).ok()).map_or(0, |i| i.saturating_add(500));
        if let Some(t) = tags.get_mut(at) {
            t.value = new.to_string();
        }
    }

    /// The place here of the class at `index` in `src`'s CLASSES, added at the end if missing.
    fn adopt_class(&mut self, src: &Foreign, index: usize) -> Option<usize> {
        let name = src.class_order.get(index)?;
        let named = |c: &&Vec<RawTag>| class_text(c, 1).eq_ignore_ascii_case(name);
        let class = if src.complete_class_table { src.classes.get(index) } else { src.classes.iter().find(named) }?;
        if !self.complete_class_table && self.class_order.is_empty() {
            // No proxy here yet, so no number depends on the order of the few classes kept: they
            // become the table that the numbers count in.
            self.class_order = self.classes.iter().map(|c| class_value(c, 1)).collect();
            self.complete_class_table = true;
        }
        if !self.complete_class_table {
            // Numbers go by name: `classes` holds only some of the classes `class_order` names.
            if let Some(i) = self.class_order.iter().position(|n| n == name) {
                return Some(i);
            }
            if !self.classes.iter().any(|c| class_text(c, 1).eq_ignore_ascii_case(name)) {
                self.push_class(class);
            }
            self.class_order.push(name.clone());
            return self.class_order.len().checked_sub(1);
        }
        // Two applications can use one DXF name: the C++ class name (group 2) tells them apart.
        // Compared in place, as every copied proxy looks its class up here.
        let (name, cpp) = (class_text(class, 1), class_text(class, 2));
        let same = |c: &Vec<RawTag>| class_text(c, 1).eq_ignore_ascii_case(name) && class_text(c, 2).eq_ignore_ascii_case(cpp);
        if let Some(i) = self.classes.iter().position(same) {
            return Some(i);
        }
        self.push_class(class);
        self.classes.len().checked_sub(1)
    }

    /// Add a class at the end of the kept ones, and of the order they are numbered in when that is
    /// the same list.
    fn push_class(&mut self, class: &[RawTag]) {
        if self.complete_class_table {
            self.class_order.push(class_value(class, 1));
        }
        self.classes.push(class.to_vec());
    }

    /// Give the `tags` of a proxy of `src` the class number `ours`, the groups of a proxy here, have
    /// when the two name the same class. The number alone can't tell: it is a place in each drawing's
    /// own CLASSES. Returns whether they do, or both name none.
    #[must_use]
    pub fn match_class_number(&self, src: &Foreign, tags: &mut [RawTag], ours: &[RawTag]) -> bool {
        let same = match (src.class_names(tags), self.class_names(ours)) {
            (Some((name, cpp)), Some((our_name, our_cpp))) => {
                name.eq_ignore_ascii_case(our_name) && cpp.zip(our_cpp).is_none_or(|(a, b)| a.eq_ignore_ascii_case(b))
            }
            (None, None) => true,
            _ => false,
        };
        let place = |tags: &[RawTag]| class_group(tags.iter().map(|t| (t.code, t.value.as_str())));
        if same
            && let Some(number) = place(ours).and_then(|i| ours.get(i))
            && let Some(t) = place(tags).and_then(|i| tags.get_mut(i))
        {
            t.value.clone_from(&number.value);
        }
        same
    }

    /// The DXF name of the class a proxy with these `tags` names, and its C++ name when the table is
    /// complete.
    fn class_names(&self, tags: &[RawTag]) -> Option<(&str, Option<&str>)> {
        let i = class_index(class_number(tags.iter().map(|t| (t.code, t.value.as_str()))))?;
        let class = if self.complete_class_table { self.classes.get(i) } else { None };
        Some((self.class_order.get(i)?, class.map(|c| class_text(c, 2))))
    }

    /// Set the class number in a proxy's `tags` to 0 when it names no class here, as
    /// [`clear_unnamed_proxy_classes`] does.
    pub fn clear_unnamed_class(&self, tags: &mut [RawTag]) {
        if let Some(at) = self.unnamed_class(tags)
            && let Some(t) = tags.get_mut(at)
        {
            t.value = "0".to_string();
        }
    }

    /// Where the class number of a proxy with these `tags` is, when it names no class here.
    fn unnamed_class(&self, tags: &[RawTag]) -> Option<usize> {
        let at = class_group(tags.iter().map(|t| (t.code, t.value.as_str())))?;
        (tags.get(at)?.value.trim() != "0" && self.proxy_class(tags).is_none()).then_some(at)
    }
}

/// Set the class number of each proxy of `d` that names no class to 0, which never names one.
/// Called before classes are added to `d` ([`Foreign::adopt_proxy_class`]): a class added at the
/// end would otherwise become the class of a proxy whose number happens to be that place.
/// The proxies of an xref keep their numbers, which are places in the CLASSES of its own file: those
/// in its blocks, and the copies REFEDIT of an xref has of them, in the drawing or in a block made
/// from them, which REFCLOSE writes back to that file. Those copies are noted in
/// [`RefEdit::file_numbered`](crate::RefEdit::file_numbered).
pub fn clear_unnamed_proxy_classes(d: &mut crate::Drawing) {
    let foreign = d.foreign.clone();
    let of_xref = xref_proxies(d);
    let (mut left, mut groups) = (HashSet::new(), HashSet::new());
    clear_proxies(d, |e, tags| {
        let at = foreign.unnamed_class(tags)?;
        if !of_xref.is_empty() {
            let own = groups_of(tags);
            if of_xref.contains(&own) {
                left.insert(e);
                groups.insert(own);
                return None;
            }
        }
        Some(at)
    });
    if let Some(r) = &mut d.refedit {
        r.file_numbered.extend(left);
        r.file_groups.extend(groups);
    }
    let proxies = foreign.objects.iter().enumerate().filter(|(_, o)| is_proxy(&o.kind));
    let objects: Vec<(usize, usize)> = proxies.filter_map(|(i, o)| Some((i, foreign.unnamed_class(&o.tags)?))).collect();
    drop(foreign);
    if objects.is_empty() {
        return;
    }
    let foreign = std::sync::Arc::make_mut(&mut d.foreign);
    for (i, at) in objects {
        if let Some(o) = foreign.objects.get_mut(i) {
            clear_group(&mut o.tags, at);
        }
    }
}

/// Set the class numbers of the proxies `of_file`, and of their later copies, which have the groups
/// `copied`, to 0: they are places in an xref's own file, its REFEDIT is over, and here they name no
/// class or another one.
pub(crate) fn clear_file_numbers(d: &mut crate::Drawing, of_file: &HashSet<Handle>, copied: &HashSet<Vec<(i32, String)>>) {
    if of_file.is_empty() && copied.is_empty() {
        return;
    }
    clear_proxies(d, |h, tags| {
        let of_file = of_file.contains(&h) || (!copied.is_empty() && copied.contains(&groups_of(tags)));
        of_file.then(|| class_group(tags.iter().map(|t| (t.code, t.value.as_str())))).flatten()
    });
}

/// [`Foreign::adopt_proxy_class`] for a proxy entity that `d` gets from another drawing. When it
/// comes to have the groups of a proxy of the xref edited in place, later copies of the two can't
/// be told apart, so REFCLOSE leaves them their number.
pub fn adopt_proxy(d: &mut crate::Drawing, src: &Foreign, tags: &mut [RawTag]) {
    std::sync::Arc::make_mut(&mut d.foreign).adopt_proxy_class(src, tags);
    if let Some(r) = d.refedit.as_mut().filter(|r| !r.file_groups.is_empty()) {
        r.file_groups.remove(&groups_of(tags));
    }
}

/// Set to 0 the group `at` gives for each proxy entity of `d` (its handle and groups), but for the
/// contents of an xref's blocks.
fn clear_proxies(d: &mut crate::Drawing, mut at: impl FnMut(Handle, &[RawTag]) -> Option<usize>) {
    let mut find = |e: &crate::Entity| match &e.kind {
        crate::EntityKind::Unknown(u) if is_proxy(&u.dxf_type) => at(e.handle, &u.tags),
        _ => None,
    };
    let clear = |e: &mut crate::Entity, at: usize| {
        if let crate::EntityKind::Unknown(u) = &mut e.kind {
            clear_group(&mut u.tags, at);
        }
    };
    d.model.modify_each(&mut find, clear);
    for l in d.layouts.iter_mut() {
        l.entities.modify_each(&mut find, clear);
    }
    for b in d.blocks.values_mut().filter(|b| b.xref_path.is_none() && !xref_dependent(&b.name)) {
        if b.entities.iter().any(|e| find(e).is_some()) {
            std::sync::Arc::make_mut(b).entities.modify_each(&mut find, clear);
        }
    }
}

fn clear_group(tags: &mut [RawTag], at: usize) {
    if let Some(t) = tags.get_mut(at) {
        t.value = "0".to_string();
    }
}

/// The groups of the proxies in the blocks of `d`'s xrefs while one is edited in place (empty
/// otherwise): a copy of one keeps them.
fn xref_proxies(d: &crate::Drawing) -> HashSet<Vec<(i32, String)>> {
    if d.refedit.as_ref().is_none_or(|r| r.xref.is_none()) {
        return HashSet::new();
    }
    let blocks = d.blocks.values().filter(|b| b.xref_path.is_some() || xref_dependent(&b.name));
    let tags = blocks.flat_map(|b| b.entities.iter()).filter_map(|e| match &e.kind {
        crate::EntityKind::Unknown(u) if is_proxy(&u.dxf_type) => Some(groups_of(&u.tags)),
        _ => None,
    });
    tags.collect()
}

/// The groups of `tags`, to look a proxy up by.
pub fn groups_of(tags: &[RawTag]) -> Vec<(i32, String)> {
    tags.iter().map(|t| (t.code, t.value.clone())).collect()
}

/// The handle of the object that owns the one with these `tags`: its first group 330 outside the
/// `102 {NAME` … `102 }` groups, which hold its reactors.
pub fn owner_of(tags: &[RawTag]) -> Option<Handle> {
    let mut in_group = false;
    for t in tags {
        match t.code {
            102 => in_group = t.value.trim().starts_with('{'),
            330 if !in_group => return Handle::parse_hex(t.value.trim()).filter(|h| h.0 != 0),
            _ => {}
        }
    }
    None
}

/// A CLASS record's group `code` (1 the DXF name, 2 the C++ class name), trimmed. Empty when the
/// record has none. Names compare without letter case.
fn class_text(class: &[RawTag], code: i32) -> &str {
    class.iter().find(|t| t.code == code).map(|t| t.value.trim()).unwrap_or_default()
}

/// [`class_text`] in upper case, like [`Foreign::class_order`].
fn class_value(class: &[RawTag], code: i32) -> String {
    class_text(class, code).to_ascii_uppercase()
}

/// Where a proxy's class number is: its first group 91 outside the `102 {NAME` … `102 }` groups
/// (an application's can hold a 91 of its own) and before any xdata.
pub fn class_group<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)>) -> Option<usize> {
    let mut in_group = false;
    for (i, (code, value)) in groups.into_iter().enumerate() {
        match code {
            1000.. => return None,
            102 => in_group = value.as_ref().trim().starts_with('{'),
            91 if !in_group => return Some(i),
            _ => {}
        }
    }
    None
}

/// A proxy's class number (see [`class_group`]).
pub fn class_number<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)> + Clone) -> Option<i64> {
    let i = class_group(groups.clone())?;
    groups.into_iter().nth(i).and_then(|(_, v)| v.as_ref().trim().parse().ok())
}

/// The place in CLASSES a class number names (500 is the first class).
pub fn class_index(number: Option<i64>) -> Option<usize> {
    usize::try_from(number?.checked_sub(500)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str, n: &str) -> ForeignKey {
        (k.to_string(), n.to_string())
    }

    /// A style keeps the version of the file it was read from through every copy, in a drawing of
    /// another version or of none, and each copy has its own.
    #[test]
    fn a_copied_visual_style_keeps_the_version_of_its_file() {
        let tag = |code, value: &str| RawTag { code, value: value.into() };
        let file = |version: Option<&str>| Foreign {
            objects: vec![ForeignObject {
                handle: Handle(0x40),
                kind: "VISUALSTYLE".into(),
                tags: vec![tag(5, "40"), tag(330, "20"), tag(100, "AcDbVisualStyle"), tag(71, "1")],
            }],
            version: version.map(str::to_string),
            ..Default::default()
        };
        let copy = |to: &mut Foreign, src: &Foreign, from: u64, at: u64| {
            to.adopt_tree(src, &[Handle(from)], &[Handle(at), Handle(at + 1), Handle(at + 2)], Handle(0x20));
        };
        let mut between = Foreign::default();
        for (n, version) in [Some("AC1024"), Some("AC1032"), None].into_iter().enumerate() {
            let at = 0x100 * (n as u64 + 1);
            copy(&mut between, &file(version), 0x40, at);
            let mut last = file(Some("AC1027"));
            copy(&mut last, &between, at, 0x90);
            assert_eq!(last.style_source(Handle(0x90)).version.as_deref(), version);
            assert_eq!(last.style_source(Handle(0x40)).version.as_deref(), Some("AC1027"), "the drawing's own style");
        }
    }

    #[test]
    fn an_applications_group_gives_a_proxy_no_string_stream() {
        assert!(proxy_has_string_stream([(100, "AcDbProxyEntity"), (162, "8")]));
        assert!(!proxy_has_string_stream([(100, "AcDbProxyEntity"), (102, "{ACME"), (162, "8"), (102, "}")]));
    }

    #[test]
    fn rename_rekeys_records_and_targets_of_the_given_kinds_only() {
        let mut f = Foreign::default();
        let xdict = ForeignExtra { xdict: Some(Handle(0x40)), ..ForeignExtra::default() };
        f.records.insert(key("BLOCK_RECORD", "DOOR"), xdict.clone());
        f.records.insert(key("LAYER", "DOOR"), ForeignExtra { reactors: vec![Handle(0x41)], ..ForeignExtra::default() });
        f.targets.insert(Handle(0x10), key("BLOCK_RECORD", "DOOR"));
        f.targets.insert(Handle(0x11), key("BLOCK", "DOOR"));
        f.targets.insert(Handle(0x12), key("LAYER", "DOOR"));
        f.rename(&["BLOCK_RECORD", "BLOCK", "ENDBLK"], "Door", "Gate");
        assert_eq!(f.records.get(&key("BLOCK_RECORD", "GATE")), Some(&xdict));
        assert!(!f.records.contains_key(&key("BLOCK_RECORD", "DOOR")));
        assert!(f.records.contains_key(&key("LAYER", "DOOR")), "another kind with the same name stays");
        assert_eq!(f.targets.get(&Handle(0x10)), Some(&key("BLOCK_RECORD", "GATE")));
        assert_eq!(f.targets.get(&Handle(0x11)), Some(&key("BLOCK", "GATE")));
        assert_eq!(f.targets.get(&Handle(0x12)), Some(&key("LAYER", "DOOR")));
    }

    fn tag(code: i32, value: &str) -> RawTag {
        RawTag { code, value: value.to_string() }
    }

    /// An `ACAD_MATERIAL` dictionary (handle 0x20) with Global (0x21) and Steel (0x22), and an
    /// unrelated MATERIAL object (0x23) the dictionary doesn't name.
    fn with_materials() -> Foreign {
        let material = |h: u64, name: &str| ForeignObject {
            handle: Handle(h),
            kind: "MATERIAL".into(),
            tags: vec![tag(5, &format!("{h:X}")), tag(330, "20"), tag(100, "AcDbMaterial"), tag(1, name), tag(2, "desc 1")],
        };
        let dict = ForeignObject {
            handle: Handle(0x20),
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, "20"), tag(100, "AcDbDictionary"), tag(281, "1"), tag(3, "Global"), tag(350, "21"), tag(3, "Steel"), tag(350, "22")],
        };
        Foreign {
            objects: vec![dict, material(0x21, "Global"), material(0x22, "Steel"), material(0x23, "Steel")],
            dictionary: vec![("ACAD_MATERIAL".into(), Handle(0x20))],
            ..Default::default()
        }
    }

    #[test]
    fn materials_are_the_acad_material_entries() {
        let f = with_materials();
        assert_eq!(f.materials(), [("Global".to_string(), Handle(0x21)), ("Steel".to_string(), Handle(0x22))]);
        assert!(Foreign::default().materials().is_empty());
        // A 3 not followed by a handle group is not an entry.
        let mut odd = with_materials();
        odd.objects[0].tags.extend([tag(3, "Loose"), tag(281, "1"), tag(3, "End")]);
        // Only a key (group 3) names an entry, not another group before a handle.
        odd.objects[0].tags.extend([tag(2, "NotAKey"), tag(350, "21")]);
        assert_eq!(odd.materials().len(), 2);
        // Another named object dictionary entry before it is not the material dictionary.
        let mut other = with_materials();
        other.objects.insert(0, ForeignObject { handle: Handle(0x30), kind: "DICTIONARY".into(), tags: vec![tag(3, "Thing"), tag(350, "31")] });
        other.dictionary.insert(0, ("ACME_THINGS".into(), Handle(0x30)));
        assert_eq!(other.materials().len(), 2);
        assert!(!other.rename_material("Thing", "X"));
        // A key whose handle doesn't read as one is not an entry: neither listed nor renamed.
        let mut bad = with_materials();
        bad.objects[0].tags.splice(3..3, [tag(3, "Steel"), tag(350, "ZZ")]);
        assert_eq!(bad.materials().len(), 2);
        assert!(bad.rename_material("Steel", "Iron"));
        assert_eq!(bad.objects[0].tags[3].value, "Steel", "the unreadable entry stays");
        assert_eq!(bad.materials()[1].0, "Iron");
    }

    #[test]
    fn rename_material_changes_the_key_and_the_material_name_only() {
        let mut f = with_materials();
        assert!(f.rename_material("steel", "Iron"));
        assert_eq!(f.materials(), [("Global".to_string(), Handle(0x21)), ("Iron".to_string(), Handle(0x22))]);
        let name = |f: &Foreign, i: usize| f.objects[i].tags.iter().find(|t| t.code == 1).unwrap().value.clone();
        assert_eq!(name(&f, 2), "Iron");
        assert_eq!(name(&f, 1), "Global");
        assert_eq!(name(&f, 3), "Steel", "a MATERIAL the dictionary doesn't name for it stays");
        assert_eq!(f.objects[2].tags.last().unwrap().value, "desc 1");
        assert!(!f.rename_material("Nope", "X"));
        assert!(!Foreign::default().rename_material("Iron", "X"));
        // The name is group 1 after the AcDbMaterial marker, not an earlier group 1.
        let mut g = with_materials();
        g.objects[2].tags.insert(1, tag(1, "not the name"));
        assert!(g.rename_material("Steel", "Iron"));
        assert_eq!(g.objects[2].tags[1].value, "not the name");
        assert_eq!(g.objects[2].tags[4].value, "Iron");
    }

    #[test]
    fn a_material_without_one_name_of_its_own_is_not_renamed() {
        let unchanged = |f: &mut Foreign, why: &str| {
            let before = f.clone();
            assert!(!f.can_rename_material("Steel"), "{why}");
            assert!(!f.rename_material("Steel", "Iron"), "{why}");
            assert_eq!(*f, before, "{why}: neither the dictionary key nor any group 1 changes");
        };
        let steel = |f: &mut Foreign, tags: Vec<RawTag>| f.objects[2].tags = tags;
        let mut f = with_materials();
        assert!(f.can_rename_material("STEEL"));
        // The dictionary names a handle no kept object has.
        f.objects.remove(2);
        unchanged(&mut f, "an unresolved material reference");
        let mut f = with_materials();
        f.objects[2].kind = "XRECORD".into();
        unchanged(&mut f, "the handle names another kind of object");
        let mut f = with_materials();
        f.objects.push(ForeignObject { handle: Handle(0x22), kind: "XRECORD".into(), tags: vec![tag(1, "Other")] });
        unchanged(&mut f, "two objects with the material's handle");
        let mut f = with_materials();
        steel(&mut f, vec![tag(5, "22"), tag(1, "Steel"), tag(2, "desc")]);
        unchanged(&mut f, "no AcDbMaterial subclass: a group 1 before it is not the name");
        let mut f = with_materials();
        steel(&mut f, vec![tag(5, "22"), tag(1, "Steel"), tag(100, "AcDbMaterial"), tag(2, "desc")]);
        unchanged(&mut f, "the subclass has no group 1");
        let mut f = with_materials();
        steel(&mut f, vec![tag(100, "AcDbMaterial"), tag(2, "desc"), tag(100, "AcDbLater"), tag(1, "Steel")]);
        unchanged(&mut f, "a group 1 in a later subclass is not the name");
        let mut f = with_materials();
        steel(&mut f, vec![tag(100, "AcDbMaterial"), tag(1, "Steel"), tag(1, "Steel")]);
        unchanged(&mut f, "two names in the subclass");
        let mut f = with_materials();
        steel(&mut f, vec![tag(100, "AcDbMaterial"), tag(1, "Steel"), tag(100, "AcDbMaterial"), tag(1, "Steel")]);
        unchanged(&mut f, "two AcDbMaterial subclasses");
        // With a later subclass that holds a group 1 too, the subclass's own name is the one renamed.
        let mut f = with_materials();
        steel(&mut f, vec![tag(1, "Before"), tag(100, "AcDbMaterial"), tag(1, "Steel"), tag(100, "AcDbLater"), tag(1, "After")]);
        assert!(f.rename_material("Steel", "Iron"));
        let values: Vec<&str> = f.objects[2].tags.iter().map(|t| t.value.as_str()).collect();
        assert_eq!(values, ["Before", "AcDbMaterial", "Iron", "AcDbLater", "After"]);
        assert_eq!(f.materials()[1].0, "Iron");
    }

    fn kept(handle: u64, kind: &str, tags: &[(i32, &str)]) -> ForeignObject {
        ForeignObject { handle: Handle(handle), kind: kind.into(), tags: tags.iter().map(|(c, v)| RawTag { code: *c, value: (*v).into() }).collect() }
    }

    /// Every kind of handle group in a copied tree follows to the copy or becomes null: none keeps
    /// a handle of the drawing it came from, which would name whatever has that number here.
    #[test]
    fn a_copied_tree_keeps_no_handle_of_its_source() {
        let mut src = Foreign::default();
        src.objects.push(kept(0x40, "DICTIONARY", &[(5, "40"), (330, "10"), (3, "A"), (360, "41")]));
        let refs = [(340, "40"), (340, "77"), (480, "40"), (481, "77"), (1001, "APP"), (1005, "40"), (1005, "77")];
        src.objects.push(kept(0x41, "XRECORD", &[&[(5, "41"), (330, "40")][..], &refs[..]].concat()));
        let tree = src.tree(Handle(0x40));
        assert_eq!(tree.len(), 2);
        let mut ours = Foreign::default();
        ours.adopt_tree(&src, &tree, &[Handle(0x90), Handle(0x91), Handle(0x92), Handle(0x93)], Handle(0x20));
        let copy = ours.objects.iter().find(|o| o.handle == Handle(0x91)).expect("the XRECORD is copied");
        let got: Vec<(i32, &str)> =
            copy.tags.iter().filter(|t| is_handle_group(t.code) && t.code != 330).map(|t| (t.code, t.value.as_str())).collect();
        assert_eq!(got, [(340, "90"), (340, "0"), (480, "90"), (481, "0"), (1005, "90"), (1005, "0")]);
    }

    /// A root's reactor is another object's handle: one that names nothing copied is cleared and
    /// counted, and only one that names the root's own owner becomes the copy's owner.
    #[test]
    fn a_copied_roots_reactors_do_not_become_its_owner() {
        let mut src = Foreign::default();
        let reactors = [(102, "{ACAD_REACTORS"), (330, "10"), (330, "77"), (102, "}")];
        src.objects.push(kept(0x40, "DICTIONARY", &[&[(5, "40")][..], &reactors[..], &[(330, "10"), (3, "A")][..]].concat()));
        let mut ours = Foreign::default();
        let fresh = [Handle(0x90), Handle(0x91), Handle(0x92)];
        let cleared = ours.adopt_linked_tree(&src, &src.object_index(), &[Handle(0x40)], &fresh, Handle(0x20), &BTreeMap::new());
        let got: Vec<&str> = ours.objects.iter().flat_map(|o| &o.tags).filter(|t| t.code == 330).map(|t| t.value.as_str()).collect();
        assert_eq!((got, cleared), (vec!["20", "0", "20"], 1));
    }

    /// A tree past the cap on its size is cut short, and each link to a part left out is cleared
    /// and counted, so the loss shows in the count.
    #[test]
    fn a_tree_over_the_cap_counts_what_it_leaves_out() {
        let children: Vec<String> = (0..5000u64).map(|i| format!("{:X}", 0x1000 + i)).collect();
        let mut root = vec![(5, "40"), (330, "10")];
        root.extend(children.iter().map(|h| (360, h.as_str())));
        let mut src = Foreign::default();
        src.objects.push(kept(0x40, "DICTIONARY", &root));
        for (h, hex) in (0x1000u64..).zip(&children) {
            src.objects.push(kept(h, "XRECORD", &[(5, hex), (330, "40")]));
        }
        let tree = src.tree(Handle(0x40));
        assert_eq!(tree.len(), 4096);
        let fresh: Vec<Handle> = (0..tree.len() as u64 + 2).map(|i| Handle(0x9000 + i)).collect();
        let mut ours = Foreign::default();
        let cleared = ours.adopt_linked_tree(&src, &src.object_index(), &tree, &fresh, Handle(0x20), &BTreeMap::new());
        assert_eq!((ours.objects.len(), cleared), (4096, 5001 - 4096));
    }

    /// The source's field list comes along with a tree that holds a field, and not with one that
    /// holds none (a block record's dictionary): a stray list would name fields that aren't here.
    #[test]
    fn only_a_tree_with_a_field_brings_the_field_list() {
        let mut src = Foreign::default();
        src.objects.push(kept(0x40, "DICTIONARY", &[(5, "40"), (330, "10"), (3, "A"), (360, "41")]));
        src.objects.push(kept(0x41, "XRECORD", &[(5, "41"), (330, "40"), (1, "data")]));
        src.objects.push(kept(0x50, "DICTIONARY", &[(5, "50"), (330, "11"), (3, "TEXT"), (360, "51")]));
        src.objects.push(kept(0x51, "FIELD", &[(5, "51"), (330, "50"), (1, "_text")]));
        src.objects.push(kept(0x60, "FIELDLIST", &[(5, "60"), (330, "C"), (330, "51")]));
        let lists = |f: &Foreign| f.objects.iter().filter(|o| o.kind == "FIELDLIST").count();
        let mut ours = Foreign::default();
        let fresh: Vec<Handle> = (0x90..0x94).map(Handle).collect();
        ours.adopt_tree(&src, &src.tree(Handle(0x40)), &fresh, Handle(0x20));
        assert_eq!((lists(&ours), ours.dictionary.len()), (0, 0), "no field, no field list");
        let fresh: Vec<Handle> = (0xA0..0xA4).map(Handle).collect();
        ours.adopt_tree(&src, &src.tree(Handle(0x50)), &fresh, Handle(0x21));
        assert_eq!(lists(&ours), 1, "a field brings the list");
        assert!(ours.dictionary.iter().any(|(k, _)| k == "ACAD_FIELDLIST"));
    }

    /// Classes as (DXF name, C++ class name), numbered from 500, with one proxy object for each
    /// number in `proxies`, owned by the dictionary 0x40.
    fn with_proxies(classes: &[(&str, &str)], proxies: &[&str]) -> Foreign {
        let mut f = Foreign {
            classes: classes.iter().map(|(name, cpp)| vec![tag(1, name), tag(2, cpp)]).collect(),
            class_order: classes.iter().map(|(name, _)| (*name).to_string()).collect(),
            complete_class_table: true,
            ..Foreign::default()
        };
        let handles: Vec<String> = (0x41..).take(proxies.len()).map(|h: u64| format!("{h:X}")).collect();
        let mut root = vec![(5, "40"), (330, "10")];
        root.extend(handles.iter().map(|h| (360, h.as_str())));
        f.objects.push(kept(0x40, "DICTIONARY", &root));
        for ((h, hex), number) in (0x41..).zip(&handles).zip(proxies) {
            // An application's group before the proxy's own holds a 91 that is not the class number.
            let common = [(5, hex.as_str()), (102, "{MYAPP"), (91, "501"), (102, "}"), (330, "40")];
            let own = [(100, "AcDbProxyObject"), (90, "499"), (91, *number)];
            f.objects.push(kept(h, "ACAD_PROXY_OBJECT", &[&common[..], &own[..]].concat()));
        }
        f
    }

    /// The C++ class each proxy of `f` names, in order, checked to be the same by name and by place.
    fn proxy_cpp(f: &Foreign) -> Vec<Option<String>> {
        assert_eq!(f.class_order, f.classes.iter().map(|c| class_value(c, 1)).collect::<Vec<_>>(), "one order");
        let proxies = f.objects.iter().filter(|o| is_proxy(&o.kind));
        let place = |o: &ForeignObject| class_index(class_number(o.tags.iter().map(|t| (t.code, t.value.as_str()))));
        proxies.map(|o| f.classes.get(place(o)?)?.iter().find(|t| t.code == 2).map(|t| t.value.clone())).collect()
    }

    fn adopt_all(ours: &mut Foreign, src: &Foreign) {
        let tree = src.tree(Handle(0x40));
        let fresh: Vec<Handle> = (0x90..).take(tree.len() + 2).map(Handle).collect();
        ours.adopt_tree(src, &tree, &fresh, Handle(0x20));
    }

    /// The same number names different classes in two drawings: a copied proxy names its own class
    /// here, added only if missing, and this drawing's proxies keep theirs (#4295).
    #[test]
    fn a_copied_proxy_keeps_its_class_where_its_number_names_another() {
        let src = with_proxies(&[("GAMMA", "AcGamma"), ("BETA", "AcBeta"), ("SHARED", "AcTheirs")], &["500", "501", "502", "500", "503", "x"]);
        let mut ours = with_proxies(&[("ALPHA", "AcAlpha"), ("SHARED", "AcOurs"), ("BETA", "AcBeta")], &["500", "501"]);
        adopt_all(&mut ours, &src);
        let named = |cpp: &str| Some(cpp.to_string());
        let theirs = [named("AcGamma"), named("AcBeta"), named("AcTheirs"), named("AcGamma"), None, None];
        assert_eq!(proxy_cpp(&ours), [&[named("AcAlpha"), named("AcOurs")][..], &theirs[..]].concat());
        assert_eq!(ours.classes.len(), 5, "GAMMA and the other SHARED once each, BETA not again");
        let app = ours.objects.iter().filter(|o| is_proxy(&o.kind)).all(|o| o.tags.iter().find(|t| t.code == 91).is_some_and(|t| t.value == "501"));
        assert!(app, "an application's own 91 stays");
    }

    /// A drawing with no proxies has no class order: a copied proxy starts one from the classes it
    /// kept. A class copied later for an object's type keeps the order and the classes in step.
    #[test]
    fn a_copied_proxy_keeps_its_class_in_a_drawing_without_proxies() {
        let mut src = with_proxies(&[("GAMMA", "AcGamma"), ("BETA", "AcBeta"), ("WIDGET", "AcWidget")], &["501"]);
        let mut ours = Foreign { classes: vec![vec![tag(1, "FIELD"), tag(2, "AcDbField")]], ..Foreign::default() };
        adopt_all(&mut ours, &src);
        assert_eq!(proxy_cpp(&ours), [Some("AcBeta".to_string())]);
        src.objects.insert(1, kept(0x41, "WIDGET", &[(5, "41"), (330, "40")]));
        src.objects.truncate(2);
        adopt_all(&mut ours, &src);
        assert_eq!(ours.class_order, ["FIELD", "BETA", "WIDGET"]);
        assert_eq!(proxy_cpp(&ours), [Some("AcBeta".to_string())]);
    }

    #[test]
    fn rename_shared_leaves_an_unrelated_drawing_shared() {
        let mut f = Foreign::default();
        f.records.insert(key("LAYER", "A"), ForeignExtra { xdict: Some(Handle(0x40)), ..ForeignExtra::default() });
        let mut a = std::sync::Arc::new(f);
        let snapshot = a.clone();
        Foreign::rename_shared(&mut a, &["LAYER"], "B", "C");
        assert!(std::sync::Arc::ptr_eq(&a, &snapshot));
        Foreign::rename_shared(&mut a, &["LAYER"], "a", "c");
        assert!(a.records.contains_key(&key("LAYER", "C")) && snapshot.records.contains_key(&key("LAYER", "A")));
    }
}
