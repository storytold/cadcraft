//! One change to a drawing, and where in the draw order it belongs.

use cadcraft_doc::{Constraint, Entity, HVal, Handle, Parametric, Space};
use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::table::{RecordId, RecordKind};

/// Where an entity goes in its space's draw order.
///
/// The order is a position in the space's entity store, not a field, so it cannot be sent as a
/// number: a concurrent insert would shift every index. An anchor names another entity instead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Anchor {
    /// The bottom of the draw order.
    Bottom,
    /// The top of the draw order.
    Top,
    /// Directly above `handle` in the draw order.
    After { handle: Handle },
    /// Directly below `handle` in the draw order.
    Before { handle: Handle },
}

/// One change to a drawing, as sent from the authoritative server to a client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Change {
    /// A new entity in `space`; the server alone chooses `handle`.
    EntityCreate { space: Space, handle: Handle, order: Anchor, entity: Entity },
    /// An existing entity, replaced whole (geometry and common properties).
    EntityReplace { handle: Handle, entity: Entity },
    /// An existing entity, removed from its space.
    EntityDelete { handle: Handle },
    /// An existing entity moved in the draw order, with no other change.
    EntityOrder { handle: Handle, order: Anchor },
    /// A named record (a layer) created; entities may name it after this change.
    TableCreate {
        kind: RecordKind,
        id: RecordId,
        name: String,
        /// The record's properties, so recreating it (an undo of a deletion) keeps them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        properties: Option<Value>,
    },
    /// A named record renamed; every reference follows, on the receiving side too.
    TableRename { kind: RecordKind, id: RecordId, from: String, to: String },
    /// A named record whose properties changed; its objects and identifier are untouched.
    ///
    /// A rename carries only the two names, so a rename and a property edit of the same record are
    /// two changes: this one names the record by its new name.
    RecordUpdate {
        kind: RecordKind,
        id: RecordId,
        name: String,
        /// The record's properties, without its objects (a layout's entities are `skip`ped).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        properties: Option<Value>,
    },
    /// A named record deleted; its objects go with it.
    TableDelete { kind: RecordKind, id: RecordId, name: String },
    /// A drawing-scoped header variable set, or removed when `value` is `None`.
    ///
    /// Only the drawing's own settings travel: the saved view, the derived extents, the handle
    /// seed and the participant's current layer and object settings stay local. `name` is without
    /// the `$` and is stored uppercase, as the header stores it.
    HeaderSet {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<HVal>,
    },
    /// The layout a file marks active; `None` is model space.
    ActiveLayout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A layout (paper space) created.
    LayoutCreate {
        id: RecordId,
        name: String,
        tab_order: u32,
        /// The page setup and view, so recreating it keeps them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        properties: Option<Value>,
    },
    /// A layout renamed; the active-layout name follows.
    LayoutRename { id: RecordId, from: String, to: String },
    /// A layout deleted; its entities go with it.
    LayoutDelete { id: RecordId, name: String },
    /// A block definition created or redefined, with its objects.
    ///
    /// A block's entities live in the block, not in a space, so no entity delta carries them: a
    /// replica that only received the reference would draw nothing. The change therefore carries
    /// the whole definition — its properties (`Block` serializes without its entities) and its
    /// objects in draw order — and is applied before any change that names the block.
    BlockCreate {
        name: String,
        /// The definition's properties, as `Block` serializes them without its entities.
        properties: Value,
        /// The block's objects, in draw order (ADR-0002: the server chose their handles).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        entities: Vec<Entity>,
    },
    /// A block definition deleted; objects that still referenced it are deleted in the same set.
    ///
    /// Without this change an undo of a block creation would leave the definition on every
    /// replica, and a later insert of the same name would differ from the authoritative drawing.
    BlockDelete { name: String },
    /// A parametric constraint added, with the identifier the server gave it.
    ///
    /// Constraints name objects by handle, so this change arrives after the ones that created
    /// them. A dimensional constraint's `expr` is the parameter's expression and does not change
    /// when the solver moves the geometry: the moved objects arrive as entity replacements.
    ConstraintCreate { constraint: Constraint },
    /// A constraint whose parameter, expression or references changed; its identifier is kept.
    ConstraintUpdate { id: u32, constraint: Constraint },
    /// A constraint removed: deleted on purpose, or because an object it referenced is gone.
    ConstraintDelete { id: u32 },
    /// The drawing's user parameters and parametric settings (`PARAMETERS`,
    /// `CONSTRAINTSETTINGS`), sent whole.
    ///
    /// Parameters are drawing data (saved in the file's parametric record) and constraint
    /// expressions name them, so they travel before the constraint changes of the same set.
    ParametricSet { parametric: Parametric },
}

/// The header's spelling of a variable name: no `$`, uppercase.
pub(crate) fn canonical_header(name: &str) -> String {
    name.trim().trim_start_matches('$').to_ascii_uppercase()
}

/// Whether a header variable is the drawing's, not a participant's or a derived value.
///
/// The saved view is where this participant looks (presence carries that), the extents are
/// derived from the geometry, the handle seed belongs to the server that allocates handles, and
/// the current layer and object settings are personal: presence already reports the layer, and a
/// remote participant's colour or linetype must not move the local one.
pub(crate) fn is_shared_header(name: &str) -> bool {
    const LOCAL: [&str; 14] = [
        "HANDSEED",
        "EXTMIN",
        "EXTMAX",
        "VIEWCTR",
        "VIEWSIZE",
        "VIEWTWIST",
        "VIEWDIR",
        "TARGET",
        "VPOINT",
        "CLAYER",
        "CECOLOR",
        "CELTYPE",
        "CELWEIGHT",
        "CELTSCALE",
    ];
    let key = canonical_header(name);
    !key.is_empty() && !LOCAL.contains(&key.as_str())
}
