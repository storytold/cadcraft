//! XDATA group 1003 holds a layer's name, unlike the free text of group 1000, so it is a
//! reference to that layer: what asks whether a layer is in use, renames or removes layers, or
//! copies objects between drawings has to follow it. AutoCAD 2025 refuses to open a DXF in which
//! one names a layer the file lacks (as reported in issue #4401).
//!
//! DXF Reference, group codes:
//! <https://help.autodesk.com/cloudhelp/2024/ENU/AutoCAD-DXF/files/GUID-3F0380A5-1C15-464D-BC66-2C5F094BCFB9.htm>

use std::collections::HashSet;
use std::sync::Arc;

use crate::{Drawing, EntityStore, Handle, Layout, RawTag};

/// The group that holds a layer name in XDATA.
const LAYER_GROUP: i32 = 1003;

/// The layers the XDATA groups `xdata` name, as written.
pub fn xdata_layer_names(xdata: &[RawTag]) -> impl Iterator<Item = &str> {
    xdata.iter().filter(|t| t.code == LAYER_GROUP && !t.value.is_empty()).map(|t| t.value.as_str())
}

/// The layer names of the XDATA groups `xdata`, to be changed.
pub fn xdata_layer_names_mut(xdata: &mut [RawTag]) -> impl Iterator<Item = &mut String> {
    xdata.iter_mut().filter(|t| t.code == LAYER_GROUP && !t.value.is_empty()).map(|t| &mut t.value)
}

/// The block reference an attribute's kept data belongs to: its key starts with that handle.
fn attribute_owner(key: &str) -> Option<Handle> {
    key.split_once('/').and_then(|(h, _)| Handle::parse_hex(h))
}

impl Drawing {
    /// The layers (names in lower case) XDATA names: on the objects of model space, layouts and
    /// blocks, and on what the file's table records, attributes and other kept objects carry.
    /// XDATA on an erased object, on an attribute of an erased block reference, or on a layer,
    /// linetype, style or block record the drawing no longer has doesn't count (it isn't
    /// written). Every other kept object counts, even one whose owner was erased, so a layer can
    /// be kept longer than needed. A layer record's own XDATA naming itself doesn't count.
    pub fn xdata_layers(&self) -> HashSet<String> {
        self.xdata_layer_names_with(str::to_ascii_lowercase)
    }

    /// The layers [`Drawing::xdata_layers`] finds, with each name as written (a name spelled in
    /// two ways is both).
    pub fn xdata_layer_spellings(&self) -> std::collections::BTreeSet<String> {
        self.xdata_layer_names_with(str::to_string).into_iter().collect()
    }

    /// The names [`Drawing::xdata_layers`] describes, each through `spell`.
    fn xdata_layer_names_with(&self, spell: impl Fn(&str) -> String) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut note = |xdata: &[RawTag], own: Option<&str>| {
            for name in xdata_layer_names(xdata) {
                if !own.is_some_and(|own| name.eq_ignore_ascii_case(own)) {
                    out.insert(spell(name));
                }
            }
        };
        let stores = std::iter::once(&self.model).chain(self.layouts.iter().map(|l| &l.entities)).chain(self.blocks.values().map(|b| &b.entities));
        // The objects kept data belongs to, noted only when some kept data names a layer.
        let owned = |x: &crate::foreign::ForeignExtra| xdata_layer_names(&x.xdata).next().is_some();
        let want_handles = self.foreign.entities.values().any(owned) || self.foreign.records.iter().any(|((k, _), x)| k == "ATTRIB" && owned(x));
        let mut handles: HashSet<Handle> = HashSet::new();
        // The layout records a file of this drawing would have, by the names they are written
        // under and the names their own file gave them.
        let mut layout_records: HashSet<String> = HashSet::new();
        if self.foreign.records.values().any(owned) {
            let written = Layout::block_record_names(&self.paper_space_layouts());
            let stored = self.layouts.iter().filter_map(|l| l.block_name.clone());
            layout_records.extend(written.into_iter().chain(stored).map(|n| n.to_ascii_uppercase()));
        }
        for e in stores.flat_map(|s| s.iter()) {
            note(&e.common.xdata, None);
            if want_handles {
                handles.insert(e.handle);
            }
        }
        for (h, x) in &self.foreign.entities {
            if handles.contains(h) {
                note(&x.xdata, None);
            }
        }
        for ((kind, name), x) in &self.foreign.records {
            if owned(x) && self.has_record(kind, name, &handles, &layout_records) {
                note(&x.xdata, (kind == "LAYER").then_some(name.as_str()));
            }
        }
        for o in &self.foreign.objects {
            note(&o.tags, None);
        }
        out
    }

    /// The XDATA of what a file kept for the objects `handles` besides their own: their
    /// unmodelled data and, for block references, that of their attributes.
    pub fn kept_xdata<'a>(&'a self, handles: &'a HashSet<Handle>) -> impl Iterator<Item = &'a [RawTag]> {
        let of_attributes = self
            .foreign
            .records
            .iter()
            .filter(|((kind, name), _)| kind == "ATTRIB" && attribute_owner(name).is_some_and(|h| handles.contains(&h)))
            .map(|(_, x)| x);
        handles.iter().filter_map(|h| self.foreign.entities.get(h)).chain(of_attributes).map(|x| x.xdata.as_slice())
    }

    /// Whether the drawing still has what the kept record `(kind, name)` belongs to; `handles`
    /// are its objects, `layout_records` its layouts' block records.
    fn has_record(&self, kind: &str, name: &str, handles: &HashSet<Handle>, layout_records: &HashSet<String>) -> bool {
        match kind {
            "ATTRIB" => attribute_owner(name).is_none_or(|h| handles.contains(&h)),
            "BLOCK" | "BLOCK_RECORD" | "ENDBLK" => name.starts_with("*MODEL_SPACE") || layout_records.contains(name) || self.block(name).is_some(),
            "LAYER" => self.layer(name).is_some(),
            "LTYPE" => self.linetype(name).is_some(),
            "STYLE" => self.text_style(name).is_some(),
            "DIMSTYLE" => self.dim_style(name).is_some(),
            _ => true,
        }
    }

    /// Give every XDATA layer reference for which `to` answers a name that name. Other groups,
    /// such as text (1000) that reads the same, are left as they are.
    pub fn rename_xdata_layers(&mut self, to: impl Fn(&str) -> Option<String>) {
        let uses = |xdata: &[RawTag]| xdata_layer_names(xdata).any(|n| to(n).is_some());
        let fix = |xdata: &mut [RawTag]| {
            for value in xdata_layer_names_mut(xdata) {
                if let Some(name) = to(value) {
                    *value = name;
                }
            }
        };
        let in_store = |store: &mut EntityStore| {
            store.modify_each(|e| uses(&e.common.xdata).then_some(()), |e, ()| fix(&mut e.common.xdata));
        };
        in_store(&mut self.model);
        for layout in &mut self.layouts {
            in_store(&mut layout.entities);
        }
        for block in self.blocks.values_mut() {
            if block.entities.iter().any(|e| uses(&e.common.xdata)) {
                in_store(&mut Arc::make_mut(block).entities);
            }
        }
        // The kept data is shared between undo steps: copied only when it changes.
        let f = &self.foreign;
        if f.entities.values().chain(f.records.values()).any(|x| uses(&x.xdata)) || f.objects.iter().any(|o| uses(&o.tags)) {
            let f = Arc::make_mut(&mut self.foreign);
            for x in f.entities.values_mut().chain(f.records.values_mut()) {
                fix(&mut x.xdata);
            }
            for o in &mut f.objects {
                fix(&mut o.tags);
            }
        }
    }
}
