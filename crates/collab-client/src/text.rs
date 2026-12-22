//! The `Texts` path behind a drawing address.
//!
//! RFC-0020 keeps text lock-free: a [`TextOp`] names characters causally, so the relay sequences
//! it without a scope lock and the engine merges concurrent operations in any order and on a
//! repeat. A CADCraft text is the contents of one `MTEXT` entity, the value of one single-line
//! `TEXT` entity, the value of one `ATTDEF` entity, or the value of one attribute of a block
//! reference; the [`TextId`] is derived from the entity's file `Handle`, so two replicas name
//! the same text without a table. Everything else about the entity — its geometry, its style,
//! an attribute's placement — stays on the ordered change set: only the characters are
//! addressed.
//!
//! [`TextStore`] is one replica's end of the contract: the shared [`craft_crdt::CrdtTexts`] store
//! bound to one document, serving the engine's opaque [`TextState`]. The characters live in the
//! shared [`craft_crdt::CrdtText`] engine, not in a second, local list: a repeated operation id is
//! a no-op and a tombstone names characters, so convergence is the shared engine's property.
//! [`TextDraft`] is the authoring side: it remembers the ids this author inserted, so a later edit
//! deletes exactly those characters and a concurrent insertion inside the deleted run survives.

use cadcraft_doc::{Drawing, EntityKind, Handle};
use craft_crdt::CrdtTexts;
use craft_live::{DocumentId, ElementId, ReplicaId, TextError, TextId, TextOp, TextState, Texts};

/// The entity field a text carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextAddress {
    /// The raw contents of an `MTEXT` entity (inline codes included).
    MText { handle: Handle },
    /// The value of one single-line `TEXT` entity (`EntityKind::Text.value`).
    Text { handle: Handle },
    /// The value of one `ATTDEF` entity (`EntityKind::AttDef(Attrib).text.value`), named by the
    /// entity's handle and the attribute definition's tag.
    AttDef { handle: Handle, tag: String },
    /// The value of one attribute of a block reference, named by the reference's handle and the
    /// attribute's tag.
    Attribute { handle: Handle, tag: String },
}

impl TextAddress {
    /// The contract id this address maps to. No two kinds share an id.
    pub fn text_id(&self) -> TextId {
        match self {
            TextAddress::MText { handle } => mtext_text_id(*handle),
            TextAddress::Text { handle } => text_text_id(*handle),
            TextAddress::AttDef { handle, tag } => attdef_text_id(*handle, tag),
            TextAddress::Attribute { handle, tag } => attribute_text_id(*handle, tag),
        }
    }
}

/// The stable id of one `MTEXT` entity's contents.
pub fn mtext_text_id(handle: Handle) -> TextId {
    TextId::new(format!("cadcraft:mtext/{}", handle.hex()))
}

/// The stable id of one single-line `TEXT` entity's value.
pub fn text_text_id(handle: Handle) -> TextId {
    TextId::new(format!("cadcraft:text/{}", handle.hex()))
}

/// The stable id of one `ATTDEF` entity's value.
pub fn attdef_text_id(handle: Handle, tag: &str) -> TextId {
    TextId::new(format!("cadcraft:attdef/{}/{}", handle.hex(), tag))
}

/// The stable id of one block reference's attribute value.
pub fn attribute_text_id(handle: Handle, tag: &str) -> TextId {
    TextId::new(format!("cadcraft:attrib/{}/{}", handle.hex(), tag))
}

/// Read a text id back to the address it names. `None` for an id this adapter does not name.
pub fn parse_text_id(text: &TextId) -> Option<TextAddress> {
    let mut parts = text.as_str().splitn(3, '/');
    match parts.next()? {
        "cadcraft:mtext" => {
            let handle = Handle::parse_hex(parts.next()?)?;
            parts.next().is_none().then_some(TextAddress::MText { handle })
        }
        "cadcraft:text" => {
            let handle = Handle::parse_hex(parts.next()?)?;
            parts.next().is_none().then_some(TextAddress::Text { handle })
        }
        "cadcraft:attdef" => {
            let handle = Handle::parse_hex(parts.next()?)?;
            let tag = parts.next()?;
            (!tag.is_empty()).then(|| TextAddress::AttDef { handle, tag: tag.to_owned() })
        }
        "cadcraft:attrib" => {
            let handle = Handle::parse_hex(parts.next()?)?;
            let tag = parts.next()?;
            (!tag.is_empty()).then(|| TextAddress::Attribute { handle, tag: tag.to_owned() })
        }
        _ => None,
    }
}

/// What the drawing holds at `address` today: the mtext's contents, the text's value, the
/// attribute definition's value or the attribute's value.
pub fn read_text(drawing: &Drawing, address: &TextAddress) -> Option<String> {
    match address {
        TextAddress::MText { handle } => match &drawing.entity(*handle)?.kind {
            EntityKind::MText(mtext) => Some(mtext.contents.clone()),
            _ => None,
        },
        TextAddress::Text { handle } => match &drawing.entity(*handle)?.kind {
            EntityKind::Text(text) => Some(text.value.clone()),
            _ => None,
        },
        TextAddress::AttDef { handle, tag } => match &drawing.entity(*handle)?.kind {
            EntityKind::AttDef(attrib) if &attrib.tag == tag => Some(attrib.text.value.clone()),
            _ => None,
        },
        TextAddress::Attribute { handle, tag } => match &drawing.entity(*handle)?.kind {
            EntityKind::Insert(insert) => insert.attribs.iter().find(|attrib| &attrib.tag == tag).map(|attrib| attrib.text.value.clone()),
            _ => None,
        },
    }
}

/// Write a text the relay resolved into the drawing without moving a version.
///
/// The text surface is lock-free, so this is the local mirror of a string the relay's engine
/// resolved, not an ordered change: the entity keeps its handle, its geometry and its style. An
/// entity of another kind, a tag the attribute definition does not carry, or an entity the
/// ordered change set already deleted is [`TextError::Unknown`] and writes nothing.
pub fn write_text(drawing: &mut Drawing, address: &TextAddress, resolved: &str) -> Result<(), TextError> {
    match address {
        TextAddress::MText { handle } => {
            if !matches!(drawing.entity(*handle).map(|entity| &entity.kind), Some(EntityKind::MText(_))) {
                return Err(TextError::Unknown);
            }
            drawing
                .modify_entity(*handle, |entity| {
                    if let EntityKind::MText(mtext) = &mut entity.kind {
                        mtext.contents = resolved.to_owned();
                    }
                })
                .map_err(|_| TextError::Unknown)
        }
        TextAddress::Text { handle } => {
            if !matches!(drawing.entity(*handle).map(|entity| &entity.kind), Some(EntityKind::Text(_))) {
                return Err(TextError::Unknown);
            }
            drawing
                .modify_entity(*handle, |entity| {
                    if let EntityKind::Text(text) = &mut entity.kind {
                        text.value = resolved.to_owned();
                    }
                })
                .map_err(|_| TextError::Unknown)
        }
        TextAddress::AttDef { handle, tag } => {
            let present = matches!(
                drawing.entity(*handle).map(|entity| &entity.kind),
                Some(EntityKind::AttDef(attrib)) if &attrib.tag == tag
            );
            if !present {
                return Err(TextError::Unknown);
            }
            drawing
                .modify_entity(*handle, |entity| {
                    if let EntityKind::AttDef(attrib) = &mut entity.kind
                        && &attrib.tag == tag
                    {
                        attrib.text.value = resolved.to_owned();
                    }
                })
                .map_err(|_| TextError::Unknown)
        }
        TextAddress::Attribute { handle, tag } => {
            let present = matches!(
                drawing.entity(*handle).map(|entity| &entity.kind),
                Some(EntityKind::Insert(insert)) if insert.attribs.iter().any(|attrib| &attrib.tag == tag)
            );
            if !present {
                return Err(TextError::Unknown);
            }
            drawing
                .modify_entity(*handle, |entity| {
                    if let EntityKind::Insert(insert) = &mut entity.kind
                        && let Some(attrib) = insert.attribs.iter_mut().find(|attrib| &attrib.tag == tag)
                    {
                        attrib.text.value = resolved.to_owned();
                    }
                })
                .map_err(|_| TextError::Unknown)
        }
    }
}

/// One replica's `Texts` boundary: the shared engine behind a document binding.
///
/// The store is bound to a single document, the way a joined replica is. An operation for another
/// document is refused `Unknown`, never filed under this one. The shared engine already merges a
/// repeated operation idempotently, so the store keeps no second de-duplication set.
pub struct TextStore {
    texts: CrdtTexts,
    document: DocumentId,
}

impl TextStore {
    /// A store for `document`, with no texts yet. A caller creates a text before applying to it.
    pub fn new(document: impl Into<DocumentId>) -> TextStore {
        TextStore { texts: CrdtTexts::new(), document: document.into() }
    }

    /// The document this replica is bound to.
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// Whether `document` is the one this store answers for.
    pub fn bind(&self, document: &DocumentId) -> Result<(), TextError> {
        if document == &self.document { Ok(()) } else { Err(TextError::Unknown) }
    }

    /// Create `text` if it is absent and return its current state.
    pub fn ensure(&self, text: &TextId) -> Result<TextState, TextError> {
        self.texts.create(&self.document, text)
    }

    /// A copy of the state of `text`, if this replica has created it.
    pub fn snapshot(&self, text: &TextId) -> Option<TextState> {
        self.texts.state(&self.document, text).ok()
    }

    /// The reading of `text`, if this replica has created it.
    pub fn read(&self, text: &TextId) -> Option<String> {
        self.texts.text(&self.document, text).ok()
    }

    /// Merge one operation into a text that already exists.
    pub fn merge_op(&self, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        self.texts.apply(&self.document, text, op)
    }
}

impl Texts for TextStore {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        self.bind(document)?;
        self.ensure(text)
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        self.bind(document)?;
        self.merge_op(text, op)
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        self.bind(document)?;
        self.snapshot(text).ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        self.bind(document)?;
        self.read(text).ok_or(TextError::Unknown)
    }
}

/// The authoring side of one text: the ids this replica inserted, in the order it inserted them.
///
/// An append chains after the previous character this draft wrote, and [`TextDraft::clear`]
/// tombstones exactly those characters. A character another replica inserted inside that run is
/// not named, so the engine keeps it.
#[derive(Clone, Debug)]
pub struct TextDraft {
    text: TextId,
    replica: ReplicaId,
    next: u64,
    last: Option<ElementId>,
    visible: Vec<ElementId>,
}

impl TextDraft {
    /// A draft that authors into `text` under the relay-granted `replica`.
    pub fn new(text: TextId, replica: ReplicaId) -> TextDraft {
        TextDraft { text, replica, next: 0, last: None, visible: Vec::new() }
    }

    /// The text this draft writes.
    pub fn text(&self) -> &TextId {
        &self.text
    }

    /// The ids this draft inserted and has not cleared.
    pub fn visible(&self) -> &[ElementId] {
        &self.visible
    }

    /// Insert `text` after the last character this draft wrote, one [`TextOp`] per scalar.
    pub fn append(&mut self, text: &str) -> Vec<TextOp> {
        let mut ops = Vec::with_capacity(text.chars().count());
        for scalar in text.chars() {
            let id = ElementId { replica: self.replica, counter: self.next };
            self.next = self.next.saturating_add(1);
            ops.push(TextOp::Insert { id, after: self.last, text: scalar });
            self.last = Some(id);
            self.visible.push(id);
        }
        ops
    }

    /// Tombstone every character this draft inserted.
    pub fn clear(&mut self) -> Vec<TextOp> {
        let ops = self.visible.iter().map(|id| TextOp::Delete { id: *id }).collect();
        self.visible.clear();
        self.last = None;
        ops
    }

    /// Tombstone the draft's run and insert `text` in its place.
    pub fn replace(&mut self, text: &str) -> Vec<TextOp> {
        let mut ops = self.clear();
        ops.extend(self.append(text));
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::{
        TextAddress, TextDraft, TextStore, attdef_text_id, attribute_text_id, mtext_text_id, parse_text_id, read_text, text_text_id, write_text,
    };
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Attrib, Drawing, Entity, EntityKind, Handle, Insert, MText, Space, Text};
    use craft_live::{DocumentId, ElementId, ReplicaId, TextError, TextOp, Texts};

    fn single(value: &str) -> Text {
        Text {
            insert: Vec3::new(1.5, 2.5, 0.0),
            align_pt: None,
            height: 3.5,
            value: value.into(),
            rotation: 0.25,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Notes".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }
    }

    fn mtext(contents: &str) -> EntityKind {
        EntityKind::MText(MText {
            insert: Vec3::ZERO,
            height: 2.5,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        })
    }

    fn attrib(tag: &str, value: &str) -> Attrib {
        Attrib {
            tag: tag.into(),
            text: Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.5,
                value: value.into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        }
    }

    fn insert(handle: Handle, tag: &str, value: &str) -> Entity {
        Entity::new(handle, EntityKind::Insert(Insert { block: "TITLE".into(), attribs: vec![attrib(tag, value)], ..Insert::default() }))
    }

    #[test]
    fn an_mtext_and_an_attribute_have_stable_distinct_ids() {
        let text = mtext_text_id(Handle(0x2A));
        assert_eq!(text.as_str(), "cadcraft:mtext/2A");
        assert_eq!(parse_text_id(&text), Some(TextAddress::MText { handle: Handle(0x2A) }));

        let value = attribute_text_id(Handle(0x2A), "PART_NO");
        assert_eq!(value.as_str(), "cadcraft:attrib/2A/PART_NO");
        assert_eq!(parse_text_id(&value), Some(TextAddress::Attribute { handle: Handle(0x2A), tag: "PART_NO".into() }));
        assert_ne!(text, value);
        assert_eq!(parse_text_id(&craft_live::TextId::new("cadcraft:attrib/2A")), None, "an attribute without a tag names nothing");
        assert_eq!(parse_text_id(&craft_live::TextId::new("gridcraft:cell/0/A1")), None);
    }

    #[test]
    fn a_text_and_an_attdef_have_stable_distinct_ids() {
        let text = text_text_id(Handle(0x2A));
        assert_eq!(text.as_str(), "cadcraft:text/2A");
        assert_eq!(parse_text_id(&text), Some(TextAddress::Text { handle: Handle(0x2A) }));
        assert_eq!(parse_text_id(&craft_live::TextId::new("cadcraft:text/2A/x")), None, "a text id carries no tag");

        let def = attdef_text_id(Handle(0x2A), "PART_NO");
        assert_eq!(def.as_str(), "cadcraft:attdef/2A/PART_NO");
        assert_eq!(parse_text_id(&def), Some(TextAddress::AttDef { handle: Handle(0x2A), tag: "PART_NO".into() }));
        assert_eq!(parse_text_id(&craft_live::TextId::new("cadcraft:attdef/2A")), None, "an attdef without a tag names nothing");
        assert_ne!(text, def);
        assert_ne!(def, attribute_text_id(Handle(0x2A), "PART_NO"), "a definition and an insert's attribute never share an id");
    }

    #[test]
    fn two_stores_merge_the_same_operations_in_any_order_without_duplicates() {
        let document = DocumentId::new("plan.dxf");
        let text = mtext_text_id(Handle(1));
        let left = TextStore::new(document.clone());
        let right = TextStore::new(document.clone());
        left.create(&document, &text).expect("the left text exists");
        right.create(&document, &text).expect("the right text exists");

        let mut first = TextDraft::new(text.clone(), ReplicaId(1));
        let mut second = TextDraft::new(text.clone(), ReplicaId(2));
        let first_ops = first.append("abc");
        let second_ops = second.append("XY");

        for op in first_ops.iter().chain(second_ops.iter()) {
            left.apply(&document, &text, op).expect("the left store merges");
        }
        for op in second_ops.iter().rev().chain(first_ops.iter().rev()) {
            right.apply(&document, &text, op).expect("the right store merges");
        }
        assert_eq!(left.text(&document, &text), right.text(&document, &text), "the engine is order-independent");

        for op in first_ops.iter().chain(second_ops.iter()) {
            left.apply(&document, &text, op).expect("a replay is accepted");
        }
        assert_eq!(left.text(&document, &text), right.text(&document, &text), "a repeat is idempotent");
    }

    #[test]
    fn a_clear_tombstones_only_the_drafts_own_run() {
        let document = DocumentId::new("plan.dxf");
        let text = mtext_text_id(Handle(1));
        let store = TextStore::new(document.clone());
        store.create(&document, &text).expect("the text exists");
        let mut draft = TextDraft::new(text.clone(), ReplicaId(1));
        for op in draft.append("hello") {
            store.apply(&document, &text, &op).expect("merged");
        }
        for op in draft.replace("bye") {
            store.apply(&document, &text, &op).expect("merged");
        }
        assert_eq!(store.text(&document, &text).expect("the text reads"), "bye");

        // An unrelated insert by another replica is not named by this draft's clear.
        let other = TextOp::Insert { id: ElementId { replica: ReplicaId(9), counter: 0 }, after: None, text: '!' };
        store.apply(&document, &text, &other).expect("the other replica inserts");
        let cleared = draft.clear();
        assert_eq!(cleared.len(), 3, "only the three characters `bye` are named");
        for op in cleared {
            store.apply(&document, &text, &op).expect("merged");
        }
        assert_eq!(store.text(&document, &text).expect("the text reads"), "!");
    }

    #[test]
    fn an_insert_inside_a_deleted_run_survives_and_replicas_converge_in_any_order() {
        let document = DocumentId::new("plan.dxf");
        let foreign = DocumentId::new("other.dxf");
        let text = mtext_text_id(Handle(1));
        let left = TextStore::new(document.clone());
        let right = TextStore::new(document.clone());
        left.create(&document, &text).expect("the left text exists");
        right.create(&document, &text).expect("the right text exists");
        assert_eq!(left.create(&foreign, &text), Err(craft_live::TextError::Unknown), "another document is refused before the engine");
        assert_eq!(left.text(&foreign, &text), Err(craft_live::TextError::Unknown));

        // Ann enters `hello`; bob inserts one character inside her run before ann replaces it.
        let mut ann = TextDraft::new(text.clone(), ReplicaId(1));
        let mut ops = ann.append("hello");
        let ids: Vec<ElementId> = ops
            .iter()
            .filter_map(|op| match op {
                TextOp::Insert { id, .. } => Some(*id),
                TextOp::Delete { .. } => None,
            })
            .collect();
        ops.push(TextOp::Insert { id: ElementId { replica: ReplicaId(2), counter: 0 }, after: Some(ids[1]), text: 'X' });
        let replacement = ann.replace("bye");
        ops.extend(replacement.iter().copied());

        for op in &ops {
            left.apply(&document, &text, op).expect("the left store merges");
        }
        for op in ops.iter().rev() {
            right.apply(&document, &text, op).expect("the right store merges");
        }
        let merged = left.text(&document, &text).expect("the text reads");
        assert_eq!(right.text(&document, &text), Ok(merged.clone()), "the shared engine converges in any order");
        assert!(merged.contains("bye") && merged.contains('X'), "ann's replacement and bob's insert both stand: {merged}");
        assert!(!merged.contains("hello"), "ann's first run is tombstoned: {merged}");

        // A replay of the replacement de-duplicates by element id and duplicates no character.
        for op in &replacement {
            left.apply(&document, &text, op).expect("a replay is accepted");
        }
        assert_eq!(left.text(&document, &text), Ok(merged), "a repeat does not duplicate a character");
    }

    #[test]
    fn a_resolved_text_writes_the_mtext_and_the_attribute_without_moving_anything() {
        let mut drawing = Drawing::new_metric();
        let mtext_handle = Handle(0x2A);
        let insert_handle = Handle(0x41);
        let model = drawing.space_mut(&Space::Model).expect("model space");
        model.push(Entity::new(mtext_handle, mtext("old")));
        model.push(insert(insert_handle, "PART_NO", "A-1"));

        let text = TextAddress::MText { handle: mtext_handle };
        assert_eq!(read_text(&drawing, &text).as_deref(), Some("old"));
        write_text(&mut drawing, &text, "new").expect("the mtext takes the resolved text");
        assert_eq!(read_text(&drawing, &text).as_deref(), Some("new"));

        let value = TextAddress::Attribute { handle: insert_handle, tag: "PART_NO".into() };
        assert_eq!(read_text(&drawing, &value).as_deref(), Some("A-1"));
        write_text(&mut drawing, &value, "B-2").expect("the attribute takes the resolved text");
        assert_eq!(read_text(&drawing, &value).as_deref(), Some("B-2"));

        // A field that is not there, or is not the named kind, is `Unknown`, not a new entity.
        assert_eq!(write_text(&mut drawing, &TextAddress::MText { handle: insert_handle }, "x"), Err(craft_live::TextError::Unknown));
        assert_eq!(
            write_text(&mut drawing, &TextAddress::Attribute { handle: mtext_handle, tag: "PART_NO".into() }, "x"),
            Err(craft_live::TextError::Unknown)
        );
        assert_eq!(read_text(&drawing, &TextAddress::MText { handle: Handle(0x99) }), None);
        assert_eq!(drawing.entity_count(), 2, "a text write creates nothing");
    }

    #[test]
    fn a_resolved_text_writes_a_single_line_text_and_an_attdef_without_moving_anything() {
        let mut drawing = Drawing::new_metric();
        let text_handle = Handle(0x51);
        let def_handle = Handle(0x52);
        let model = drawing.space_mut(&Space::Model).expect("model space");
        model.push(Entity::new(text_handle, EntityKind::Text(single("old"))));
        let mut def = attrib("DESC", "draft");
        def.invisible = true;
        model.push(Entity::new(def_handle, EntityKind::AttDef(def)));

        let address = TextAddress::Text { handle: text_handle };
        assert_eq!(read_text(&drawing, &address).as_deref(), Some("old"));
        write_text(&mut drawing, &address, "new").expect("the text takes the resolved value");
        assert_eq!(read_text(&drawing, &address).as_deref(), Some("new"));
        let EntityKind::Text(t) = &drawing.entity(text_handle).expect("the text entity").kind else { panic!("still a text") };
        assert_eq!(t.value, "new");
        assert_eq!(t.insert, Vec3::new(1.5, 2.5, 0.0), "the insertion point stays");
        assert_eq!(t.height, 3.5, "the height stays");
        assert_eq!(t.rotation, 0.25, "the rotation stays");
        assert_eq!(t.style, "Notes", "the style stays");

        let address = TextAddress::AttDef { handle: def_handle, tag: "DESC".into() };
        assert_eq!(read_text(&drawing, &address).as_deref(), Some("draft"));
        write_text(&mut drawing, &address, "issued").expect("the attdef takes the resolved value");
        assert_eq!(read_text(&drawing, &address).as_deref(), Some("issued"));
        let EntityKind::AttDef(a) = &drawing.entity(def_handle).expect("the definition entity").kind else { panic!("still an attdef") };
        assert_eq!(a.tag, "DESC", "the tag stays");
        assert!(a.invisible, "the flags stay");
        assert_eq!(a.text.value, "issued");
        assert_eq!((a.text.insert, a.text.height, a.text.style.as_str()), (Vec3::ZERO, 2.5, "Standard"), "geometry and style stay");

        // Another kind or a tag the entity does not carry is `Unknown` and writes nothing.
        assert_eq!(write_text(&mut drawing, &TextAddress::Text { handle: def_handle }, "x"), Err(TextError::Unknown));
        assert_eq!(write_text(&mut drawing, &TextAddress::AttDef { handle: text_handle, tag: "DESC".into() }, "x"), Err(TextError::Unknown));
        assert_eq!(write_text(&mut drawing, &TextAddress::AttDef { handle: def_handle, tag: "OTHER".into() }, "x"), Err(TextError::Unknown));
        assert_eq!(write_text(&mut drawing, &TextAddress::Text { handle: Handle(0x99) }, "x"), Err(TextError::Unknown));
        assert_eq!(read_text(&drawing, &TextAddress::AttDef { handle: def_handle, tag: "OTHER".into() }), None);
        assert_eq!(read_text(&drawing, &TextAddress::Text { handle: def_handle }), None);
        assert_eq!(read_text(&drawing, &TextAddress::Text { handle: text_handle }).as_deref(), Some("new"), "refusals wrote nothing");
        assert_eq!(read_text(&drawing, &TextAddress::AttDef { handle: def_handle, tag: "DESC".into() }).as_deref(), Some("issued"));
        assert_eq!(drawing.entity_count(), 2, "a text write creates nothing");
    }
}
