//! The engine's own record of its named table identities, kept across edits.
//!
//! A layer is referenced by name everywhere an object lives, so a rename is one command that
//! rewrites every reference. A replica that only sees the drawing before and after cannot tell
//! that rewrite from a delete and a create — and a layer's delete cascades its objects away.
//! The engine does not have that problem: it saw the edit and keeps, per record, the identity it
//! had before the name changed. A session diff then carries a rename as one change.
//!
//! [`Registry::observe`] compares the drawing with the last one it saw. A record that changed its
//! name while keeping its identity is paired by what does not follow the name: a layer by the
//! objects that stayed on it, a layout by the objects it kept, a style by the objects and records
//! that name it, a group by its members. A rename that also edits the record's properties is
//! still one identity, because the properties are not what is compared. Two edits then cancel: a
//! name that goes back earns no rename, and a chain `a → b → c` is reported once as `a → c`.
//! [`Registry::adopt`] follows a drawing the session replaced (a peer's change, a join's history)
//! without claiming a rename of this window's: the relay already has it.
//!
//! Pairing is by identity, not by table slot: a slot only shifts a rename that lost or gained a
//! referrer in the same step, and a delete and a create of another record in that slot must not
//! be read as one — a layer's objects would be cascaded away by a rename that never happened.
//!
//! Only records that are renamed by a command are tracked: annotation scales and plot style
//! tables are created and deleted under a new name, never renamed (`RECORDKIND` in the diff).
//! Views, viewport configurations, UCSs and layer states rename without editing their contents;
//! their own fields (the name set aside) are the identity evidence.

use std::collections::{BTreeMap, BTreeSet};

use cadcraft_doc::{Drawing, EntityKind, TableRenames};

/// The named tables whose renames the engine follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Layers; objects and the header name it.
    Layer,
    /// Layouts (paper space); their objects live in them.
    Layout,
    /// Linetypes; layers, objects and styles name one.
    Linetype,
    /// Text styles; text, dimensions and complex linetypes name one.
    TextStyle,
    /// Dimension styles.
    DimStyle,
    /// Multileader styles.
    MLeaderStyle,
    /// Table styles.
    TableStyle,
    /// Named views.
    View,
    /// Saved viewport configurations.
    Vport,
    /// Named UCSs.
    Ucs,
    /// Saved layer states.
    LayerState,
    /// Named groups.
    Group,
}

/// Every kind, in the order a rename list is built.
const KINDS: [Kind; 12] = [
    Kind::Layer,
    Kind::Layout,
    Kind::Linetype,
    Kind::TextStyle,
    Kind::DimStyle,
    Kind::MLeaderStyle,
    Kind::TableStyle,
    Kind::View,
    Kind::Vport,
    Kind::Ucs,
    Kind::LayerState,
    Kind::Group,
];

/// One record as the last observation saw it: its name and what its identity is compared by.
#[derive(Clone, Debug)]
struct Seen {
    name: String,
    /// Objects that stayed with the record (layers, layouts), or the properties without the name.
    mark: String,
}

/// The engine's identity registry for one drawing.
#[derive(Clone, Debug)]
pub struct Registry {
    next: u64,
    ids: BTreeMap<(Kind, String), u64>,
    /// Names whose records are gone: a later change that still names one is stale.
    tombstones: BTreeMap<(Kind, String), u64>,
    seen: BTreeMap<Kind, Vec<Seen>>,
    /// Renames observed since the last [`Registry::take_renames`], in observation order.
    pending: TableRenames,
}

impl Registry {
    /// Start from `drawing`: every record it holds gets an identity, and nothing is renamed.
    pub fn new(drawing: &Drawing) -> Self {
        let mut registry =
            Registry { next: 1, ids: BTreeMap::new(), tombstones: BTreeMap::new(), seen: BTreeMap::new(), pending: TableRenames::default() };
        registry.step(drawing, true);
        registry
    }

    /// Follow `drawing` and remember the renames the edit made.
    pub fn observe(&mut self, drawing: &Drawing) {
        self.step(drawing, false);
    }

    /// Follow a drawing the session handed this window, and drop what was pending: the relay
    /// already knows those renames, and this window has not renamed anything since.
    pub fn adopt(&mut self, drawing: &Drawing) {
        self.step(drawing, true);
        self.pending = TableRenames::default();
    }

    /// The renames since the last call, as one entry per record (a chain collapses to its net).
    pub fn take_renames(&mut self) -> TableRenames {
        let mut renames = std::mem::take(&mut self.pending);
        renames.collapse();
        renames
    }

    /// The identity of `name`, when the registry has seen it.
    pub fn id(&self, kind: Kind, name: &str) -> Option<u64> {
        self.ids.get(&(kind, name.to_ascii_lowercase())).copied()
    }

    /// The identity of a deleted record's name, when there is one.
    pub fn tombstone(&self, kind: Kind, name: &str) -> Option<u64> {
        self.tombstones.get(&(kind, name.to_ascii_lowercase())).copied()
    }

    fn step(&mut self, drawing: &Drawing, silent: bool) {
        for kind in KINDS {
            let current = snapshot(kind, drawing);
            let previous = self.seen.remove(&kind).unwrap_or_default();
            let current_names: BTreeSet<String> = current.iter().map(|record| record.name.to_ascii_lowercase()).collect();
            let previous_names: BTreeSet<String> = previous.iter().map(|record| record.name.to_ascii_lowercase()).collect();
            let removed: Vec<usize> = previous
                .iter()
                .enumerate()
                .filter(|(_, record)| !current_names.contains(&record.name.to_ascii_lowercase()))
                .map(|(i, _)| i)
                .collect();
            let added: Vec<usize> = current
                .iter()
                .enumerate()
                .filter(|(_, record)| !previous_names.contains(&record.name.to_ascii_lowercase()))
                .map(|(i, _)| i)
                .collect();
            let mut paired_removed: BTreeSet<usize> = BTreeSet::new();
            let mut paired_added: BTreeSet<usize> = BTreeSet::new();
            // A rename keeps the record's identity, so what does not follow the name is what the
            // marks compare. A unique record whose mark is exactly the added one is the rename
            // even when another removed record happens to occupy its table slot: a deleted row
            // shifts the table, and the slot alone is an index, not an identity.
            for &i in &added {
                let equal: Vec<usize> =
                    removed.iter().copied().filter(|&j| !paired_removed.contains(&j) && previous[j].mark == current[i].mark).collect();
                // A record renamed in place keeps its slot; a style that gained or lost one
                // referrer in the same step (a user of a renamed style deleted) still pairs, so
                // a rename is not mistaken for a cascade. A layer or a layout is paired only by
                // an equal set: its objects going away may be the record's delete, and guessing
                // a rename there would keep the objects the delete should have cascaded.
                let candidate = if equal.len() == 1 {
                    Some(equal[0])
                } else if removed.contains(&i) && !paired_removed.contains(&i) {
                    let related = match kind {
                        // A layout keeps its objects through a rename, and a sheet that gained
                        // one in the same step did not become a different record.
                        Kind::Layout | Kind::Linetype | Kind::TextStyle | Kind::DimStyle | Kind::MLeaderStyle | Kind::TableStyle => {
                            marks_share(&previous[i].mark, &current[i].mark)
                        }
                        _ => previous[i].mark == current[i].mark,
                    };
                    related.then_some(i)
                } else {
                    None
                };
                if let Some(j) = candidate {
                    paired_removed.insert(j);
                    paired_added.insert(i);
                    let from = previous[j].name.clone();
                    let to = current[i].name.clone();
                    if !silent {
                        push_rename(&mut self.pending, kind, from.clone(), to.clone());
                    }
                    let id = self.ids.remove(&(kind, from.to_ascii_lowercase())).unwrap_or_else(|| self.allocate(kind, &from));
                    self.ids.insert((kind, to.to_ascii_lowercase()), id);
                }
            }
            for (i, record) in previous.iter().enumerate() {
                if paired_removed.contains(&i) || current_names.contains(&record.name.to_ascii_lowercase()) {
                    continue;
                }
                let key = (kind, record.name.to_ascii_lowercase());
                if let Some(id) = self.ids.remove(&key) {
                    self.tombstones.insert(key, id);
                }
            }
            for &i in &added {
                if paired_added.contains(&i) {
                    continue;
                }
                let name = current[i].name.clone();
                if self.ids.contains_key(&(kind, name.to_ascii_lowercase())) {
                    continue;
                }
                let id = self.allocate(kind, &name);
                self.ids.insert((kind, name.to_ascii_lowercase()), id);
            }
            self.seen.insert(kind, current);
        }
    }

    fn allocate(&mut self, kind: Kind, name: &str) -> u64 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        self.ids.insert((kind, name.to_ascii_lowercase()), id);
        id
    }
}

/// Record a rename in the list of its kind.
fn push_rename(renames: &mut TableRenames, kind: Kind, from: String, to: String) {
    let list = match kind {
        Kind::Layer => &mut renames.layers,
        Kind::Layout => &mut renames.layouts,
        Kind::Linetype => &mut renames.linetypes,
        Kind::TextStyle => &mut renames.text_styles,
        Kind::DimStyle => &mut renames.dim_styles,
        Kind::MLeaderStyle => &mut renames.mleader_styles,
        Kind::TableStyle => &mut renames.table_styles,
        Kind::View => &mut renames.views,
        Kind::Vport => &mut renames.vports,
        Kind::Ucs => &mut renames.ucss,
        Kind::LayerState => &mut renames.layer_states,
        Kind::Group => &mut renames.groups,
    };
    if !list.iter().any(|(a, b)| a.eq_ignore_ascii_case(&from) && b.eq_ignore_ascii_case(&to)) {
        list.push((from, to));
    }
}

/// The records of `kind`, in table order, with what their identity is compared by.
fn snapshot(kind: Kind, drawing: &Drawing) -> Vec<Seen> {
    let mut records = Vec::new();
    match kind {
        Kind::Layer => {
            let objects = objects_by_layer(drawing);
            for layer in &drawing.layers {
                let mark = objects.get(&layer.name.to_ascii_lowercase()).cloned().unwrap_or_default();
                records.push(Seen { name: layer.name.clone(), mark });
            }
        }
        Kind::Layout => {
            for layout in &drawing.layouts {
                let mark = layout.entities.iter().map(|entity| u64::to_string(&entity.handle.0)).collect::<Vec<_>>().join(",");
                records.push(Seen { name: layout.name.clone(), mark });
            }
        }
        Kind::Linetype | Kind::TextStyle | Kind::DimStyle | Kind::MLeaderStyle | Kind::TableStyle => {
            // A style keeps its identity through the objects that name it: a rename repoints them,
            // while their handles stay. A delete and a create at one table slot change them.
            records.extend(referenced(kind, drawing));
        }
        Kind::View => records.extend(drawing.views.iter().map(|record| properties(&record.name, record))),
        Kind::Vport => records.extend(drawing.vports.iter().map(|record| properties(&record.name, record))),
        Kind::Ucs => records.extend(drawing.ucss.iter().map(|record| properties(&record.name, record))),
        Kind::LayerState => records.extend(drawing.layer_states.iter().map(|record| properties(&record.name, record))),
        Kind::Group => {
            // Members are handles and follow no name, so they are what tells a rename from a
            // delete and a create of another group in the same slot.
            for group in &drawing.groups {
                let members = group.members.iter().map(|h| format!("{:x}", h.0)).collect::<Vec<_>>().join(",");
                records.push(Seen { name: group.name.clone(), mark: members });
            }
        }
    }
    records
}

/// The records of a style-like table, marked by the objects and records that name them.
fn referenced(kind: Kind, drawing: &Drawing) -> Vec<Seen> {
    let marks = reference_marks(kind, drawing);
    let names = match kind {
        Kind::Linetype => drawing.linetypes.iter().map(|record| record.name.clone()).collect(),
        Kind::TextStyle => drawing.text_styles.iter().map(|record| record.name.clone()).collect(),
        Kind::DimStyle => drawing.dim_styles.iter().map(|record| record.name.clone()).collect(),
        Kind::MLeaderStyle => drawing.mleader_styles.iter().map(|record| record.name.clone()).collect(),
        Kind::TableStyle => drawing.table_styles.iter().map(|record| record.name.clone()).collect(),
        _ => Vec::new(),
    }
    .into_iter()
    .collect::<Vec<String>>();
    names
        .into_iter()
        .map(|name| {
            let mark = marks.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default();
            Seen { name, mark }
        })
        .collect()
}

/// What names each record of a style-like table, as stable tokens: an object's handle, a layer's
/// name, or a style record's name. A rename rewrites the name a token carries in the drawing but
/// not the token itself.
fn reference_marks(kind: Kind, drawing: &Drawing) -> BTreeMap<String, String> {
    let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    fn add(refs: &mut BTreeMap<String, Vec<String>>, name: &str, token: String) {
        if !name.is_empty() {
            refs.entry(name.to_ascii_lowercase()).or_default().push(token);
        }
    }
    match kind {
        Kind::Linetype => {
            for layer in &drawing.layers {
                add(&mut refs, &layer.linetype, format!("layer:{}", layer.name.to_ascii_lowercase()));
            }
            for entity in all_entities(drawing) {
                add(&mut refs, &entity.common.linetype, format!("entity:{:x}", entity.handle.0));
            }
        }
        Kind::TextStyle => {
            for style in &drawing.dim_styles {
                add(&mut refs, &style.text_style, format!("dimstyle:{}", style.name.to_ascii_lowercase()));
            }
            for style in &drawing.mleader_styles {
                add(&mut refs, &style.text_style, format!("mleaderstyle:{}", style.name.to_ascii_lowercase()));
            }
            for entity in all_entities(drawing) {
                let token = format!("entity:{:x}", entity.handle.0);
                match &entity.kind {
                    EntityKind::Text(text) => add(&mut refs, &text.style, token),
                    EntityKind::MText(text) => add(&mut refs, &text.style, token),
                    EntityKind::AttDef(attrib) => add(&mut refs, &attrib.text.style, token),
                    EntityKind::Insert(insert) => {
                        for attrib in &insert.attribs {
                            add(&mut refs, &attrib.text.style, token.clone());
                        }
                    }
                    EntityKind::MLeader(mleader) => {
                        if let Some(text) = &mleader.text {
                            add(&mut refs, &text.style, token);
                        }
                    }
                    _ => {}
                }
            }
        }
        Kind::DimStyle => {
            for entity in all_entities(drawing) {
                let token = format!("entity:{:x}", entity.handle.0);
                let style = match &entity.kind {
                    EntityKind::Dimension(dim) => Some(&dim.style),
                    EntityKind::Leader(leader) => Some(&leader.style),
                    EntityKind::Tolerance(tolerance) => Some(&tolerance.style),
                    _ => None,
                };
                if let Some(style) = style {
                    add(&mut refs, style, token);
                }
            }
        }
        Kind::MLeaderStyle => {
            for entity in all_entities(drawing) {
                if let EntityKind::MLeader(mleader) = &entity.kind {
                    add(&mut refs, &mleader.style, format!("entity:{:x}", entity.handle.0));
                }
            }
        }
        Kind::TableStyle => {
            for entity in all_entities(drawing) {
                if let EntityKind::Table(table) = &entity.kind {
                    add(&mut refs, &table.style, format!("entity:{:x}", entity.handle.0));
                }
            }
        }
        _ => {}
    }
    refs.into_iter()
        .map(|(name, mut tokens)| {
            tokens.sort_unstable();
            tokens.dedup();
            (name, tokens.join(","))
        })
        .collect()
}

/// Every object of the drawing: model space, every layout and every block definition.
fn all_entities(drawing: &Drawing) -> impl Iterator<Item = &cadcraft_doc::Entity> {
    drawing
        .model
        .iter()
        .map(|entity| &**entity)
        .chain(drawing.layouts.iter().flat_map(|layout| layout.entities.iter().map(|entity| &**entity)))
        .chain(drawing.blocks.values().flat_map(|block| block.entities.iter().map(|entity| &**entity)))
}

/// Whether one mark is the other, or one changed only by records added to or removed from it.
fn marks_share(one: &str, other: &str) -> bool {
    if one == other {
        return true;
    }
    let left: BTreeSet<&str> = one.split(',').filter(|token| !token.is_empty()).collect();
    let right: BTreeSet<&str> = other.split(',').filter(|token| !token.is_empty()).collect();
    left.is_subset(&right) || right.is_subset(&left)
}

/// The properties of a record without its name, as a comparable mark.
fn properties<T: serde::Serialize>(name: &str, record: &T) -> Seen {
    // Every tracked record kind serializes its name as the first field of the same shape, so a
    // probe with the name blanked is what identity compares. A style renamed while its
    // properties changed still matches: the name is the only field this clears.
    let mark = match serde_json::to_value(record) {
        Ok(serde_json::Value::Object(mut fields)) => {
            fields.insert("name".into(), serde_json::Value::String(String::new()));
            serde_json::to_string(&fields).unwrap_or_default()
        }
        _ => String::new(),
    };
    Seen { name: name.to_owned(), mark }
}

/// The handles of every object on each layer, as sorted lists keyed by the lower-case name.
fn objects_by_layer(drawing: &Drawing) -> BTreeMap<String, String> {
    let mut objects: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let stores = std::iter::once(&drawing.model)
        .chain(drawing.layouts.iter().map(|layout| &layout.entities))
        .chain(drawing.blocks.values().map(|block| &block.entities));
    for store in stores {
        for entity in store.iter() {
            objects.entry(entity.common.layer.to_ascii_lowercase()).or_default().push(entity.handle.0);
        }
    }
    objects
        .into_iter()
        .map(|(name, mut handles)| {
            handles.sort_unstable();
            (name, handles.iter().map(u64::to_string).collect::<Vec<_>>().join(","))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Common, EntityKind, Point, Space};

    fn point(x: f64) -> EntityKind {
        EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
    }

    fn drawing() -> Drawing {
        let mut drawing = Drawing::new_metric();
        drawing.layers.push(cadcraft_doc::Layer::new("Walls"));
        drawing.add(&Space::Model, Common { layer: "Walls".into(), ..Common::default() }, point(1.0)).expect("a point");
        drawing
    }

    #[test]
    fn a_rename_with_its_objects_is_one_rename() {
        let before = drawing();
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").name = "WALLS-2".into();
        let handle = after.model.iter().next().expect("the point").handle;
        after.modify_entity(handle, |entity| entity.common.layer = "WALLS-2".into()).expect("a point");
        registry.observe(&after);
        let renames = registry.take_renames();
        assert_eq!(renames.layers, vec![("Walls".to_string(), "WALLS-2".to_string())]);
        assert!(renames.layouts.is_empty() && renames.groups.is_empty());
        assert_eq!(registry.id(Kind::Layer, "walls-2"), registry.id(Kind::Layer, "WALLS-2"));
        assert!(registry.take_renames().is_empty(), "a rename is reported once");
    }

    #[test]
    fn a_rename_with_a_property_edit_is_still_the_same_record() {
        let before = drawing();
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").name = "WALLS-2".into();
        after.layers.iter_mut().find(|layer| layer.name == "WALLS-2").expect("the layer").frozen = true;
        let handle = after.model.iter().next().expect("the point").handle;
        after.modify_entity(handle, |entity| entity.common.layer = "WALLS-2".into()).expect("a point");
        registry.observe(&after);
        let renames = registry.take_renames();
        assert_eq!(renames.layers, vec![("Walls".to_string(), "WALLS-2".to_string())]);
    }

    #[test]
    fn a_delete_and_a_create_are_not_a_rename() {
        let before = drawing();
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.layers.retain(|layer| layer.name != "Walls");
        after.layers.push(cadcraft_doc::Layer::new("New"));
        registry.observe(&after);
        let renames = registry.take_renames();
        assert!(renames.layers.is_empty(), "{renames:?}");
        assert!(registry.id(Kind::Layer, "Walls").is_none());
        assert!(registry.tombstone(Kind::Layer, "Walls").is_some());
        assert!(registry.id(Kind::Layer, "New").is_some());
    }

    #[test]
    fn a_chain_collapses_to_its_net_rename() {
        let before = drawing();
        let mut registry = Registry::new(&before);
        let mut current = before.clone();
        for (from, to) in [("Walls", "A"), ("A", "B"), ("B", "Walls")] {
            let handle = current.model.iter().next().expect("the point").handle;
            for layer in &mut current.layers {
                if layer.name.eq_ignore_ascii_case(from) {
                    layer.name = to.into();
                }
            }
            current.modify_entity(handle, |entity| entity.common.layer = to.into()).expect("a point");
            registry.observe(&current);
        }
        assert!(registry.take_renames().layers.is_empty(), "the name came back");
    }

    #[test]
    fn a_layout_rename_keeps_its_objects() {
        let mut before = Drawing::new_metric();
        let mut layout = cadcraft_doc::Layout::new("Plan", 0);
        layout.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(9), point(2.0)));
        before.layouts.push(layout);
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.layouts.iter_mut().find(|layout| layout.name == "Plan").expect("the layout").name = "Sheet".into();
        registry.observe(&after);
        assert_eq!(registry.take_renames().layouts, vec![("Plan".to_string(), "Sheet".to_string())]);
    }

    #[test]
    fn a_layout_rename_with_a_new_object_is_still_a_rename() {
        let mut before = Drawing::new_metric();
        let mut layout = cadcraft_doc::Layout::new("Plan", 0);
        layout.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(9), point(2.0)));
        before.layouts.push(layout);
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        let layout = after.layouts.iter_mut().find(|layout| layout.name == "Plan").expect("the layout");
        layout.name = "Sheet".into();
        layout.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(10), point(3.0)));
        registry.observe(&after);
        assert_eq!(registry.take_renames().layouts, vec![("Plan".to_string(), "Sheet".to_string())]);
    }

    /// A text naming a style; only the fields a reader needs are set explicitly.
    fn text(style: &str, x: f64) -> EntityKind {
        EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::new(x, 0.0, 0.0),
            align_pt: None,
            height: 1.0,
            value: "note".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: style.into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        })
    }

    #[test]
    fn a_style_rename_pairs_by_its_referrers_not_by_the_shifted_slot() {
        let mut before = Drawing::new_metric();
        before.linetypes.push(cadcraft_doc::Linetype { name: "Dashed".into(), ..cadcraft_doc::Linetype::continuous() });
        before.layers.push(cadcraft_doc::Layer::new("Walls"));
        before.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").linetype = "Dashed".into();
        let mut registry = Registry::new(&before);
        let identity = registry.id(Kind::Linetype, "Dashed").expect("the linetype has an identity");
        let mut after = before.clone();
        // Deleting the row above shifts Dashed into Continuous's slot; the rename is still the
        // same record because the layer naming it did not change.
        after.linetypes.retain(|linetype| linetype.name != "Continuous");
        after.linetypes.iter_mut().find(|linetype| linetype.name == "Dashed").expect("the linetype").name = "DashDot".into();
        after.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").linetype = "DashDot".into();
        registry.observe(&after);
        let renames = registry.take_renames();
        assert_eq!(renames.linetypes, vec![("Dashed".to_string(), "DashDot".to_string())], "{renames:?}");
        assert!(registry.tombstone(Kind::Linetype, "Continuous").is_some(), "the row above is gone");
        assert_eq!(registry.id(Kind::Linetype, "DashDot"), Some(identity), "the same identity followed the name");
    }

    #[test]
    fn a_style_replaced_at_its_slot_is_not_a_rename() {
        let mut before = Drawing::new_metric();
        before.text_styles.push(cadcraft_doc::TextStyle { name: "Notes".into(), ..cadcraft_doc::TextStyle::default() });
        let handle = before.add(&Space::Model, Common::default(), text("Notes", 1.0)).expect("a text");
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.remove_entity(handle).expect("the text");
        after.text_styles.retain(|style| style.name != "Notes");
        // A different style takes the slot the deleted one held, and new text names it: the
        // referrers differ, so this is a delete and a create, not a rename.
        after.text_styles.push(cadcraft_doc::TextStyle { name: "Draft".into(), ..cadcraft_doc::TextStyle::default() });
        after.add(&Space::Model, Common::default(), text("Draft", 2.0)).expect("a text");
        registry.observe(&after);
        let renames = registry.take_renames();
        assert!(renames.text_styles.is_empty(), "{renames:?}");
        assert!(registry.tombstone(Kind::TextStyle, "Notes").is_some());
        assert!(registry.id(Kind::TextStyle, "Draft").is_some());
    }

    #[test]
    fn a_group_rename_keeps_its_members() {
        let mut before = drawing();
        let handle = before.model.iter().next().expect("the point").handle;
        before.groups.push(cadcraft_doc::Group { name: "Parts".into(), description: String::new(), selectable: true, members: vec![handle] });
        let mut registry = Registry::new(&before);
        let mut after = before.clone();
        after.groups[0].name = "Set".into();
        registry.observe(&after);
        assert_eq!(registry.take_renames().groups, vec![("Parts".to_string(), "Set".to_string())]);
    }

    #[test]
    fn adopt_follows_a_session_replacement_without_claiming_a_rename() {
        let before = drawing();
        let mut registry = Registry::new(&before);
        let id = registry.id(Kind::Layer, "Walls").expect("the layer has an identity");
        let mut replaced = before.clone();
        replaced.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").name = "Peer".into();
        let handle = replaced.model.iter().next().expect("the point").handle;
        replaced.modify_entity(handle, |entity| entity.common.layer = "Peer".into()).expect("a point");
        registry.adopt(&replaced);
        assert!(registry.take_renames().is_empty(), "the relay already carried it");
        assert_eq!(registry.id(Kind::Layer, "Peer"), Some(id), "the identity followed the name");
    }
}
