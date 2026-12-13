//! What a drawing holds that CADCraft does not model, as reading a file found it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::foreign;
use crate::{Drawing, EntityKind};

/// The objects and records of a file CADCraft does not model, and what reading it left coarse.
///
/// The reader keeps an unmodeled entity as a raw record ([`EntityKind::Unknown`]) so its handle
/// round-trips and saving writes it back, but it cannot be edited, measured or snapped as a
/// modeled entity. A damaged file's records the reader could not place are counted by the section
/// they came from ([`Drawing::skipped_records`]), and [`Drawing::read_notes`] says what a read
/// left out. [`Drawing::unsupported`] gathers the three into one list: what a join and a commit
/// hand to the user (TASK.md §6), so a shared drawing never hides what CADCraft cannot edit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsupported {
    /// Entity and object types CADCraft does not model, upper-cased, with how many there are:
    /// the raw records a file keeps and the unmodeled objects of its OBJECTS section.
    pub types: BTreeMap<String, usize>,
    /// How many of those are proxies (`ACAD_PROXY_ENTITY` entities, `ACAD_PROXY_OBJECT`
    /// objects): another program's objects, drawn from their proxy graphics when they have them.
    pub proxies: usize,
    /// Records the reader could not place, by the section they came from (a damaged file).
    pub records: BTreeMap<String, usize>,
    /// What reading the file left coarse ([`Drawing::read_notes`]), one loss each.
    pub notes: Vec<String>,
}

impl Unsupported {
    /// What `drawing` holds that CADCraft does not model.
    pub fn of(drawing: &Drawing) -> Self {
        let mut types: BTreeMap<String, usize> = BTreeMap::new();
        let mut proxies = 0usize;
        let spaces = std::iter::once(&drawing.model)
            .chain(drawing.layouts.iter().map(|layout| &layout.entities))
            .chain(drawing.blocks.values().map(|block| &block.entities));
        for entity in spaces.flat_map(|entities| entities.iter()) {
            if let EntityKind::Unknown(unknown) = &entity.kind {
                if foreign::is_proxy(&unknown.dxf_type) {
                    proxies = proxies.saturating_add(1);
                }
                let count = types.entry(unknown.dxf_type.to_ascii_uppercase()).or_insert(0);
                *count = count.saturating_add(1);
            }
        }
        // Another program's proxy objects live in the OBJECTS section, not among the entities.
        for object in drawing.foreign.objects.iter().filter(|object| foreign::is_proxy(&object.kind)) {
            proxies = proxies.saturating_add(1);
            let count = types.entry(object.kind.to_ascii_uppercase()).or_insert(0);
            *count = count.saturating_add(1);
        }
        Self { types, proxies, records: drawing.skipped_records.clone(), notes: drawing.read_notes.clone() }
    }

    /// Whether the drawing holds nothing unmodeled: every object is one CADCraft models, every
    /// record was placed, and reading left nothing coarse.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.records.is_empty() && self.notes.is_empty()
    }

    /// How many objects the drawing holds whose type CADCraft does not model.
    pub fn objects(&self) -> usize {
        self.types.values().copied().fold(0usize, usize::saturating_add)
    }

    /// How many records the reader could not place (a damaged file).
    pub fn records_total(&self) -> usize {
        self.records.values().copied().fold(0usize, usize::saturating_add)
    }

    /// The one line a status bar shows for a drawing that holds something unmodeled; `None` when
    /// it holds nothing. The interface adds the notes below it as their own lines.
    pub fn message(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let objects = self.objects();
        if objects > 0 {
            let list: Vec<String> = self.types.iter().map(|(kind, count)| format!("{kind} {count}")).collect();
            parts.push(format!(
                "CADCraft does not model {objects} {} here ({}); they are shown but cannot be edited",
                plural(objects, "object", "objects"),
                list.join(", ")
            ));
        }
        let records = self.records_total();
        if records > 0 {
            let list: Vec<String> = self.records.iter().map(|(section, count)| format!("{section} {count}")).collect();
            parts.push(format!("{records} {} could not be read ({})", plural(records, "record", "records"), list.join(", ")));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    /// Every line the interface shows: [`Unsupported::message`], then one line per read note.
    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.message().into_iter().collect();
        lines.extend(self.notes.iter().cloned());
        lines
    }
}

impl Drawing {
    /// What this drawing holds that CADCraft does not model, as the reader found it: the raw
    /// records of unknown types (proxies among them), the records it could not place and what it
    /// left coarse. Empty for a drawing built in CADCraft that holds only modeled objects.
    pub fn unsupported(&self) -> Unsupported {
        Unsupported::of(self)
    }
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

#[cfg(test)]
mod tests {
    use crate::geom::Vec3;
    use crate::{Common, Drawing, EntityKind, Handle, Point, Space, Unknown};

    fn unknown(dxf_type: &str) -> EntityKind {
        EntityKind::Unknown(Unknown { dxf_type: dxf_type.into(), tags: Vec::new(), graphics: Vec::new() })
    }

    #[test]
    fn a_drawing_of_modeled_objects_has_nothing_to_warn_about() {
        let mut drawing = Drawing::new_metric();
        drawing.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(1.0, 2.0, 0.0), angle: 0.0 })).unwrap();
        let unsupported = drawing.unsupported();
        assert!(unsupported.is_empty());
        assert_eq!(unsupported.message(), None);
        assert!(unsupported.lines().is_empty());
    }

    /// The three kinds of "not modeled" — a raw record, a rejected record and a coarse read — are
    /// listed together, and a proxy is named as one.
    #[test]
    fn raw_records_rejected_records_and_notes_are_one_list() {
        let mut drawing = Drawing::new_metric();
        drawing.add(&Space::Model, Common::default(), unknown("ACAD_PROXY_ENTITY")).unwrap();
        drawing.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
        drawing.blocks.insert("B".into(), std::sync::Arc::new(crate::Block::new("B")));
        drawing.skipped_records.insert("ENTITIES".into(), 2);
        drawing.read_notes.push("DXF: 1 linetype has more than 12 dash elements; only its first 12 were read.".into());

        let unsupported = drawing.unsupported();
        assert_eq!(unsupported.objects(), 2);
        assert_eq!(unsupported.proxies, 1, "only the proxy entity is a proxy");
        assert_eq!(unsupported.types.get("ACAD_PROXY_ENTITY"), Some(&1));
        assert_eq!(unsupported.types.get("3DSOLID"), Some(&1));
        assert_eq!(unsupported.records_total(), 2);
        let message = unsupported.message().expect("a warning");
        assert!(message.contains("2 objects") && message.contains("ACAD_PROXY_ENTITY 1"), "{message}");
        assert!(message.contains("2 records") && message.contains("ENTITIES 2"), "{message}");
        let lines = unsupported.lines();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("linetype"), "the note is shown as its own line: {lines:?}");
    }

    /// An unmodeled entity in a block or a layout counts too: the warning is about the drawing,
    /// not only model space.
    #[test]
    fn a_raw_record_inside_a_block_or_a_layout_counts() {
        let mut drawing = Drawing::new_metric();
        let mut block = crate::Block::new("DOOR");
        block.entities.push(crate::Entity::new(Handle(0x100), unknown("MLEADERSTYLE")));
        drawing.blocks.insert("DOOR".into(), std::sync::Arc::new(block));
        drawing.layouts.by_name_mut("Layout1").unwrap().entities.push(crate::Entity::new(Handle(0x101), unknown("ACAD_PROXY_ENTITY")));

        let unsupported = drawing.unsupported();
        assert_eq!(unsupported.objects(), 2);
        assert_eq!(unsupported.proxies, 1);
    }
}
