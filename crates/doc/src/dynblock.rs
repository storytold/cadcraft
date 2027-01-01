//! Dynamic blocks made in another program, read from the data CADCraft keeps for them, and
//! authored in CADCraft (`write`: the same objects, written).
//!
//! A dynamic block's behaviour lives in objects CADCraft does not write itself and keeps as
//! [`Foreign`](crate::foreign::Foreign) data: the block's BLOCK_RECORD has an extension dictionary
//! whose `ACAD_ENHANCEDBLOCK` entry is an evaluation graph (`ACAD_EVALUATION_GRAPH`), and the
//! graph lists the block's *parameters* (a distance, a point, visibility states, a lookup…) and
//! *actions* (what changing a parameter does to the block's objects: stretch, move, look up…).
//! [`dynamic_block`](crate::dynblock::dynamic_block) reads them into the model below without changing the kept data, so a drawing
//! saved again still carries them exactly as read.
//!
//! Every count and index here comes from the file: they are capped by the data actually present
//! and unknown or damaged objects are skipped, never trusted.

use std::collections::HashMap;

use cadcraft_geom::{Vec2, Vec3};
use serde::Serialize;

use crate::foreign::ForeignObject;
use crate::{Drawing, Handle, RawTag};

mod apply;
mod copy;
mod edit;
mod grips;
mod lookup;
pub use lookup::update_visibility_lookup;
mod marks;
mod reference;
mod write;
pub use apply::{align_grip, drag_grip, grip_stops, set_property};
pub use copy::{copy_definition, remap_handles, restore_definition, transfer, transfer_for_clipboard, transfer_relinked, validate_transfer};
pub use edit::{ElementPoint, element_points, erase_elements, move_element, set_element_point};
pub use grips::{DynGrip, GripPart, GripShape, grips};
pub use lookup::{MAX_LOOKUP_ROWS, TableColumn, cell_key, column_property, input_properties, set_lookup_table};
pub use marks::{Mark, marks};
pub use reference::{CustomProperty, Reference, Value, custom_properties, reference, representation_definition, representation_definition_in};
pub use write::{
    ActionSpec, MAX_ACTION_ITEMS, MAX_VISIBILITY_STATES, ParamPoint, ParameterSpec, add_action, add_parameter, adopt_objects, parameter_objects,
    set_visibility, tag_elements,
};

/// Most objects one evaluation graph is read with.
const MAX_NODES: usize = 10_000;

/// Handles as hex strings in JSON, as commands report them.
fn hex<S: serde::Serializer>(h: &Handle, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&h.hex())
}
fn hexes<S: serde::Serializer>(hs: &[Handle], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(hs.iter().map(|h| h.hex()))
}
fn hex_vertices<S: serde::Serializer>(v: &[(Handle, Vec<i32>)], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(v.iter().map(|(h, i)| (h.hex(), i)))
}

/// A dynamic block's parameters and actions.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicBlock {
    pub parameters: Vec<Parameter>,
    pub actions: Vec<Action>,
    /// Graph members of types not modelled here (grips, constraints…), by DXF type.
    pub other: Vec<String>,
    /// The grip objects by graph id (parameters name their grips by id; visibility states list
    /// the grips shown in them by object).
    #[serde(skip)]
    pub grip_objects: Vec<(i32, Handle)>,
    /// Where each grip object is in the dynamic block, by graph id (a flip grip's place along its
    /// reflection line).
    #[serde(skip)]
    pub grip_points: Vec<(i32, Vec3)>,
    /// The block's base point (where a base point parameter is in the block).
    #[serde(skip)]
    pub base: Vec3,
}

/// One parameter: a property a reference to the block can change.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parameter {
    /// Its id in the evaluation graph (actions and lookups refer to parameters by it).
    pub node: i32,
    #[serde(serialize_with = "hex")]
    pub handle: Handle,
    /// The name the block editor shows ("Linear", "Visibility State").
    pub element: String,
    /// The parameter's properties appear in a reference's Properties palette.
    pub show_properties: bool,
    pub kind: ParameterKind,
    /// Graph ids of its grips: a two-point parameter's base and end grips (0 for none), a
    /// one-point parameter's grip. A reference's history records grip drags by these.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub grips: Vec<i32>,
}

/// What a parameter is, with its definition geometry in block coordinates.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ParameterKind {
    /// A distance between two points (Distance1).
    Linear {
        base: Vec3,
        end: Vec3,
        label: String,
        description: String,
        values: ValueSet,
        /// The value changes the end point (`false`) or both points from the midpoint (`true`).
        from_midpoint: bool,
    },
    /// A distance and an angle from a base point (Distance1, Angle1): the end point's distance
    /// from the base and its direction (counterclockwise from the X axis of the block).
    Polar {
        base: Vec3,
        end: Vec3,
        label: String,
        description: String,
        angle_label: String,
        angle_description: String,
        values: ValueSet,
        angle_values: ValueSet,
    },
    /// Horizontal and vertical distances from a base point (X Distance1, Y Distance1): how far
    /// the end point is from the base along the block's X and Y axes.
    Xy {
        base: Vec3,
        end: Vec3,
        x_label: String,
        y_label: String,
        x_description: String,
        y_description: String,
        x_values: ValueSet,
        y_values: ValueSet,
    },
    /// An angle about a base point (Angle1): the end point turns about the base. The angle is
    /// measured from the direction the dynamic block has from base to end.
    Rotation { base: Vec3, end: Vec3, label: String, description: String, values: ValueSet },
    /// Aligns the reference with nearby geometry: dragged next to an object, its base point lands
    /// on the object and the direction from base to end runs along it. `perpendicular` is the
    /// parameter's type (perpendicular, else tangent); AutoCAD aligned both types the same way in
    /// every case measured.
    Alignment { base: Vec3, end: Vec3, perpendicular: bool },
    /// Mirrors the objects about the reflection line from base to end (Flip state1); the names
    /// of its two states, not flipped and flipped.
    Flip { base: Vec3, end: Vec3, label: String, description: String, states: [String; 2] },
    /// A position (Position1).
    Point { at: Vec3, label: String, description: String },
    /// Named sets of visible objects.
    Visibility {
        at: Vec3,
        label: String,
        description: String,
        #[serde(serialize_with = "hexes")]
        controlled: Vec<Handle>,
        states: Vec<VisibilityState>,
    },
    /// A named value chosen from a lookup table.
    Lookup { at: Vec3, label: String, description: String },
    /// The block's base point: the reference's insertion point is here, and an action that moves
    /// it moves the reference's insertion point. `at` is where the block editor showed it; the
    /// block itself has it at its base point (AutoCAD moves the block's objects to put it there).
    BasePoint { at: Vec3 },
    /// A parameter type not modelled yet.
    Other { dxf_type: String },
}

impl ParameterKind {
    /// The property name a reference shows ("Distance1", "Visibility1"), when it has one.
    pub fn label(&self) -> Option<&str> {
        match self {
            ParameterKind::Linear { label, .. }
            | ParameterKind::Point { label, .. }
            | ParameterKind::Rotation { label, .. }
            | ParameterKind::Flip { label, .. }
            | ParameterKind::Visibility { label, .. }
            | ParameterKind::Lookup { label, .. } => Some(label),
            _ => None,
        }
    }

    /// Every property name a reference shows for the parameter: a polar parameter's distance
    /// and angle, an XY parameter's two distances, else its one label.
    pub fn labels(&self) -> Vec<&str> {
        match self {
            ParameterKind::Polar { label, angle_label, .. } => vec![label, angle_label],
            ParameterKind::Xy { x_label, y_label, .. } => vec![x_label, y_label],
            other => other.label().into_iter().collect(),
        }
    }
}

/// One visibility state: its name and the objects shown in it (the parameter's other controlled
/// objects are hidden).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisibilityState {
    pub name: String,
    #[serde(serialize_with = "hexes")]
    pub visible: Vec<Handle>,
    /// The parameters and actions active in this state (their objects).
    #[serde(serialize_with = "hexes")]
    pub active: Vec<Handle>,
}

/// The values a distance or angle may take.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSet {
    /// Which of the limits below apply (see the methods).
    pub flags: i32,
    pub minimum: f64,
    pub maximum: f64,
    pub increment: f64,
    /// The allowed values, for a list.
    pub list: Vec<f64>,
}

impl ValueSet {
    pub fn has_minimum(&self) -> bool {
        self.flags & 1 != 0
    }
    pub fn has_maximum(&self) -> bool {
        self.flags & 2 != 0
    }
    pub fn has_increment(&self) -> bool {
        self.flags & 4 != 0
    }
    pub fn is_list(&self) -> bool {
        self.flags & 8 != 0
    }
}

/// One action: what changing parameters does to the block's objects.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub node: i32,
    #[serde(serialize_with = "hex")]
    pub handle: Handle,
    /// Its name in the block editor ("Stretch", "Lookup1").
    pub name: String,
    /// Where the block editor shows it.
    pub at: Vec3,
    /// The objects it acts on.
    #[serde(serialize_with = "hexes")]
    pub selection: Vec<Handle>,
    /// Graph ids of the parameters it follows, with the parameter value each connection reads
    /// ("EndXDelta").
    pub connections: Vec<(i32, String)>,
    pub kind: ActionKind,
}

/// What an action does.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ActionKind {
    /// Moves the points of its objects inside `frame`: a line's or polyline's points inside it
    /// (the whole of one outside it), any other object whole. `vertices` are the point indices the
    /// file lists for each object, used only when the frame can't be tested (see `apply`).
    Stretch {
        frame: Vec<Vec2>,
        #[serde(serialize_with = "hex_vertices")]
        vertices: Vec<(Handle, Vec<i32>)>,
        multiplier: f64,
        angle_offset: f64,
    },
    /// A table: each row sets the listed parameter values together.
    Lookup { columns: Vec<LookupColumn>, rows: Vec<Vec<String>> },
    /// Moves the objects by the change of the parameter values it follows.
    Move { multiplier: f64, angle_offset: f64 },
    /// Scales the objects about its base point by how much the distance it follows grew (a linear
    /// or polar parameter's distance, an XY parameter's diagonal). Its connections name what each
    /// reads ("Scale", "XScale", "YScale").
    Scale { base: ActionBase },
    /// Turns the objects about its base point by the change of a rotation parameter's angle.
    Rotate { base: ActionBase },
    /// Mirrors the objects across a flip parameter's reflection line when its state changes.
    Flip,
    /// Repeats the objects as far as the parameter it follows reaches: along a distance (linear
    /// or polar parameter) every `column` units, or in a grid of columns and rows across an XY
    /// parameter's distances. The objects follow the parameter's base point.
    Array { column: f64, row: f64 },
    /// Follows a polar parameter: turns its objects about the parameter's base point by the change
    /// of its angle, and moves the vertices inside `frame` of the objects listed (all of an object
    /// not listed) along the parameter's new direction by the change of its distance. The
    /// `rotate_only` objects (outside the selection) only turn.
    PolarStretch {
        frame: Vec<Vec2>,
        #[serde(serialize_with = "hex_vertices")]
        vertices: Vec<(Handle, Vec<i32>)>,
        #[serde(serialize_with = "hexes")]
        rotate_only: Vec<Handle>,
        multiplier: f64,
        angle_offset: f64,
    },
    /// An action type not modelled yet.
    Other { dxf_type: String },
}

/// Where an action that turns or scales its objects has its base point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionBase {
    /// It follows the parameter's base point, at `offset` from it; else it stays at `at`.
    pub dependent: bool,
    pub offset: Vec3,
    pub at: Vec3,
}

/// A lookup table column: the parameter value it reads or sets.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupColumn {
    /// The parameter's graph id.
    pub node: i32,
    /// The value it stands for ("VisibilityState", "lookupString").
    pub property: String,
    /// A lookup property (shown on the reference) rather than an input.
    pub lookup: bool,
    /// What the reference shows when no row matches ("Custom").
    pub unmatched: String,
    /// A lookup column whose value can be set on a reference, setting the row's inputs
    /// ("Allow reverse lookup"); otherwise it is read only.
    pub reverse: bool,
}

/// The groups of an object split at its subclass markers (100): `(marker, groups after it)`.
fn sections(tags: &[RawTag]) -> Vec<(&str, &[RawTag])> {
    let mut out: Vec<(&str, &[RawTag])> = Vec::new();
    let mut start = 0;
    let mut name = "";
    for (i, t) in tags.iter().enumerate() {
        if t.code == 100 {
            out.push((name, tags.get(start..i).unwrap_or_default()));
            name = t.value.as_str();
            start = i + 1;
        }
    }
    out.push((name, tags.get(start..).unwrap_or_default()));
    out
}

/// The groups after subclass marker `marker`, empty when the object has none.
fn section<'a>(secs: &[(&str, &'a [RawTag])], marker: &str) -> &'a [RawTag] {
    secs.iter().find(|(n, _)| n.eq_ignore_ascii_case(marker)).map_or(&[], |(_, t)| t)
}

/// Reads groups in order, as an object writes them.
struct Cursor<'a> {
    tags: &'a [RawTag],
    at: usize,
    /// Groups scanned so far. A missing group neither moves the cursor nor ends the loops that
    /// ask for it, so a hostile record could make nested counts rescan it again and again; past
    /// `budget` every lookup fails at once and every count is zero.
    work: usize,
    budget: usize,
}

impl<'a> Cursor<'a> {
    fn new(tags: &'a [RawTag]) -> Self {
        Cursor { tags, at: 0, work: 0, budget: tags.len().saturating_mul(16).saturating_add(1024) }
    }
    /// The next group with `code` from here on (the cursor moves past it).
    fn next(&mut self, code: i32) -> Option<&'a str> {
        if self.work >= self.budget {
            return None;
        }
        let rest = self.tags.get(self.at..)?;
        let Some(rel) = rest.iter().position(|t| t.code == code) else {
            self.work = self.work.saturating_add(rest.len().max(1));
            return None;
        };
        self.work = self.work.saturating_add(rel + 1);
        self.at += rel + 1;
        self.tags.get(self.at - 1).map(|t| t.value.as_str())
    }
    fn string(&mut self, code: i32) -> String {
        self.next(code).unwrap_or_default().to_string()
    }
    fn int(&mut self, code: i32) -> i32 {
        self.next(code).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    }
    fn real(&mut self, code: i32) -> f64 {
        self.next(code).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
    }
    /// A count read from the file, capped by the groups left (each item needs at least one).
    fn count(&mut self, code: i32) -> usize {
        let n = usize::try_from(self.int(code)).unwrap_or(0).min(self.tags.len().saturating_sub(self.at));
        if self.work >= self.budget { 0 } else { n }
    }
    fn handle(&mut self, code: i32) -> Option<Handle> {
        self.next(code).and_then(Handle::parse_hex)
    }
    fn handles(&mut self, code: i32, n: usize) -> Vec<Handle> {
        (0..n).filter_map(|_| self.handle(code)).collect()
    }
    /// A point written with codes `x`, `x + 10`, `x + 20`.
    fn point(&mut self, x: i32) -> Vec3 {
        let px = self.real(x);
        let py = self.real(x + 10);
        let at = self.at;
        // Z is optional: only take it when it is the very next group.
        let pz = match self.tags.get(at) {
            Some(t) if t.code == x + 20 => self.real(x + 20),
            _ => 0.0,
        };
        Vec3::new(px, py, pz)
    }
}

/// `xdict`'s `ACAD_ENHANCEDBLOCK` evaluation graph object, when the dictionary has one. Only the
/// dictionary's own tags are read, so asking whether a block is dynamic never walks the graph.
fn evaluation_graph<'a>(objects: &HashMap<Handle, &'a ForeignObject>, xdict: Handle) -> Option<&'a ForeignObject> {
    let dict = objects.get(&xdict)?;
    let mut graph = None;
    let mut tags = dict.tags.iter();
    while let Some(t) = tags.next() {
        if t.code == 3 && t.value.eq_ignore_ascii_case("ACAD_ENHANCEDBLOCK") {
            graph = tags.next().filter(|t| t.code == 350 || t.code == 360).and_then(|t| Handle::parse_hex(&t.value));
            break;
        }
    }
    objects.get(&graph?).copied().filter(|o| o.kind.eq_ignore_ascii_case("ACAD_EVALUATION_GRAPH"))
}

/// The objects `xdict`'s `ACAD_ENHANCEDBLOCK` evaluation graph lists, when the dictionary has one.
fn graph_members<'a>(objects: &HashMap<Handle, &'a ForeignObject>, xdict: Handle) -> Option<Vec<&'a ForeignObject>> {
    let graph = evaluation_graph(objects, xdict)?;
    let members = section(&sections(&graph.tags), "AcDbEvalGraph").iter().filter(|t| t.code == 360).filter_map(|t| Handle::parse_hex(&t.value));
    // Deduplicate member handles before resolving them: a graph can list the same member many
    // times, and parsing each occurrence into its own owned parameter multiplies a single large
    // record into gigabytes of retained allocations (CWE-400).
    let mut seen = std::collections::HashSet::new();
    Some(members.take(MAX_NODES).filter(|h| seen.insert(*h)).filter_map(|h| objects.get(&h).copied()).collect())
}

/// The kept foreign objects of a drawing by handle. Building it walks every object, so a caller
/// that asks about many blocks (listing them) builds it once and passes it to
/// [`dynamic_block_in`] and [`is_dynamic_block_in`] instead of rebuilding it per block, which
/// multiplies the block count by the object count (CWE-407).
pub struct ObjectIndex<'a>(HashMap<Handle, &'a ForeignObject>);

impl<'a> ObjectIndex<'a> {
    pub fn new(d: &'a Drawing) -> Self {
        ObjectIndex(d.foreign.objects.iter().map(|o| (o.handle, o)).collect())
    }
}

/// The extension dictionary of block `name`'s record, if it has one.
fn block_xdict(d: &Drawing, name: &str) -> Option<Handle> {
    d.foreign.records.get(&("BLOCK_RECORD".to_string(), name.trim().to_ascii_uppercase()))?.xdict
}

/// The dynamic block data of block `name` (any case; `*Model_Space` for a drawing that is a
/// block's own drawing), or `None` when it has none.
pub fn dynamic_block(d: &Drawing, name: &str) -> Option<DynamicBlock> {
    // A block without an extension dictionary is never dynamic: answer before indexing objects.
    block_xdict(d, name)?;
    dynamic_block_in(d, &ObjectIndex::new(d), name)
}

/// Whether block `name` is a dynamic block (has an evaluation graph), without reading its
/// parameters and actions; `objects` is the drawing's [`ObjectIndex`].
pub fn is_dynamic_block_in(d: &Drawing, objects: &ObjectIndex<'_>, name: &str) -> bool {
    block_xdict(d, name).and_then(|x| evaluation_graph(&objects.0, x)).is_some()
}

/// Whether two snapshots of one drawing have the same stored evaluation graph, including tags
/// not exposed by the parsed model (for example the offset of a linear parameter's label).
pub fn same_graph_in(a: &Drawing, a_objects: &ObjectIndex<'_>, b: &Drawing, b_objects: &ObjectIndex<'_>, name: &str) -> bool {
    let (Some(ax), Some(bx)) = (block_xdict(a, name), block_xdict(b, name)) else { return false };
    let (Some(ag), Some(bg)) = (evaluation_graph(&a_objects.0, ax), evaluation_graph(&b_objects.0, bx)) else { return false };
    if ag.handle != bg.handle || ag.tags != bg.tags || ag.tags.iter().filter(|t| t.code == 360).count() > MAX_NODES {
        return false;
    }
    let (Some(am), Some(bm)) = (graph_members(&a_objects.0, ax), graph_members(&b_objects.0, bx)) else { return false };
    am.len() == bm.len() && am.iter().zip(&bm).all(|(a, b)| a.handle == b.handle && a.kind == b.kind && a.tags == b.tags)
}

/// [`dynamic_block`] with the drawing's [`ObjectIndex`] already built.
pub fn dynamic_block_in(d: &Drawing, objects: &ObjectIndex<'_>, name: &str) -> Option<DynamicBlock> {
    let xdict = block_xdict(d, name)?;
    let mut out = DynamicBlock { base: d.block(name.trim()).map(|b| b.base).unwrap_or_default(), ..Default::default() };
    for o in graph_members(&objects.0, xdict)? {
        let secs = sections(&o.tags);
        let node = Cursor::new(section(&secs, "AcDbEvalExpr")).int(90);
        let element = Cursor::new(section(&secs, "AcDbBlockElement")).string(300);
        let kind = o.kind.to_ascii_uppercase();
        if kind.ends_with("PARAMETER") {
            let show_properties = Cursor::new(section(&secs, "AcDbBlockParameter")).int(280) != 0;
            let grips = grip_ids(&secs);
            out.parameters.push(Parameter { node, handle: o.handle, element, show_properties, kind: parameter(&kind, &secs), grips });
        } else if kind.ends_with("ACTION") {
            out.actions.push(action(o.handle, node, element, &kind, &secs));
        } else {
            if kind.ends_with("GRIP") {
                out.grip_objects.push((node, o.handle));
                out.grip_points.push((node, Cursor::new(section(&secs, "AcDbBlockGrip")).point(1010)));
            }
            out.other.push(o.kind.clone());
        }
    }
    Some(out)
}

/// A parameter's grip ids: after a two-point parameter's points, the grip count (170) and the
/// base and end grips (91), then an XY parameter's corner grips (base X and end Y, base Y and end
/// X); after a one-point parameter's point, its grip (93).
fn grip_ids(secs: &[(&str, &[RawTag])]) -> Vec<i32> {
    let two = section(secs, "AcDbBlock2PtParameter");
    if !two.is_empty() {
        let mut c = Cursor::new(two);
        c.point(1010);
        c.point(1011);
        let n = c.count(170).min(4);
        let mut ids: Vec<i32> = (0..n).map(|_| c.int(91)).collect();
        // Corner grips only an XY parameter has (the others write 0 for them).
        while ids.len() > 2 && ids.last() == Some(&0) {
            ids.pop();
        }
        return ids;
    }
    let mut c = Cursor::new(section(secs, "AcDbBlock1PtParameter"));
    c.point(1010);
    c.next(93).and_then(|v| v.trim().parse().ok()).into_iter().collect()
}

fn parameter(kind: &str, secs: &[(&str, &[RawTag])]) -> ParameterKind {
    let two = || {
        let mut c = Cursor::new(section(secs, "AcDbBlock2PtParameter"));
        (c.point(1010), c.point(1011))
    };
    let one = || Cursor::new(section(secs, "AcDbBlock1PtParameter")).point(1010);
    match kind {
        "BLOCKLINEARPARAMETER" => {
            let (base, end) = two();
            let mut c = Cursor::new(section(secs, "AcDbBlockLinearParameter"));
            let label = c.string(305);
            let description = c.string(306);
            let from_midpoint = Cursor::new(section(secs, "AcDbBlock2PtParameter")).int(177) == 1;
            ParameterKind::Linear { base, end, label, description, values: value_set(&mut c), from_midpoint }
        }
        "BLOCKPOINTPARAMETER" => {
            let mut c = Cursor::new(section(secs, "AcDbBlockPointParameter"));
            ParameterKind::Point { at: one(), label: c.string(303), description: c.string(304) }
        }
        "BLOCKVISIBILITYPARAMETER" => visibility(one(), section(secs, "AcDbBlockVisibilityParameter")),
        "BLOCKLOOKUPPARAMETER" => {
            let mut c = Cursor::new(section(secs, "AcDbBlockLookupParameter"));
            ParameterKind::Lookup { at: one(), label: c.string(303), description: c.string(304) }
        }
        "BLOCKBASEPOINTPARAMETER" => ParameterKind::BasePoint { at: one() },
        // Its name and description (305, 306), the base angle point (1011) and angle (140), then
        // the value set.
        "BLOCKROTATIONPARAMETER" => {
            let (base, end) = two();
            let mut c = Cursor::new(section(secs, "AcDbBlockRotationParameter"));
            let (label, description) = (c.string(305), c.string(306));
            ParameterKind::Rotation { base, end, label, description, values: value_set(&mut c) }
        }
        // Its name and description (305, 306) and its states' names (307 not flipped, 308 flipped).
        "BLOCKFLIPPARAMETER" => {
            let (base, end) = two();
            let mut c = Cursor::new(section(secs, "AcDbBlockFlipParameter"));
            let (label, description) = (c.string(305), c.string(306));
            let states = [c.string(307), c.string(308)];
            ParameterKind::Flip { base, end, label, description, states }
        }
        // The distance's name and description (305, 306), the angle's (307, 308), the label
        // offset (140), then the distance's value set (309, 96, 141–144, 175) and the angle's
        // (410, 97, 145–148, 176).
        "BLOCKPOLARPARAMETER" => {
            let (base, end) = two();
            let mut c = Cursor::new(section(secs, "AcDbBlockPolarParameter"));
            let (label, description, angle_label, angle_description) = (c.string(305), c.string(306), c.string(307), c.string(308));
            let values = value_set_at(&mut c, [309, 96, 141, 175]);
            let angle_values = value_set_at(&mut c, [410, 97, 145, 176]);
            ParameterKind::Polar { base, end, label, description, angle_label, angle_description, values, angle_values }
        }
        // The vertical distance's name (305) before the horizontal's (306), then their
        // descriptions (307, 308), label offsets (141, 140), the vertical value set (309, 97,
        // 146–149, 176) and the horizontal one (410, 96, 142–145, 175).
        "BLOCKXYPARAMETER" => {
            let (base, end) = two();
            let mut c = Cursor::new(section(secs, "AcDbBlockXYParameter"));
            let (y_label, x_label, y_description, x_description) = (c.string(305), c.string(306), c.string(307), c.string(308));
            let y_values = value_set_at(&mut c, [309, 97, 146, 176]);
            let x_values = value_set_at(&mut c, [410, 96, 142, 175]);
            ParameterKind::Xy { base, end, x_label, y_label, x_description, y_description, x_values, y_values }
        }
        // Its type (280): 1 perpendicular, 0 tangent.
        "BLOCKALIGNMENTPARAMETER" => {
            let (base, end) = two();
            let perpendicular = Cursor::new(section(secs, "AcDbBlockAlignmentParameter")).int(280) != 0;
            ParameterKind::Alignment { base, end, perpendicular }
        }
        other => ParameterKind::Other { dxf_type: other.to_string() },
    }
}

/// A value set after a parameter's name and description: description (307), flags (96),
/// minimum, maximum and increment (141–143), then the listed values (175 count, 144 each).
fn value_set(c: &mut Cursor) -> ValueSet {
    value_set_at(c, [307, 96, 141, 175])
}

/// A value set written with codes `[description, flags, minimum, count]`: the maximum and
/// increment follow the minimum's code, each listed value is the code after the increment's.
fn value_set_at(c: &mut Cursor, [description, flags, min, count]: [i32; 4]) -> ValueSet {
    c.next(description);
    let flags = c.int(flags);
    let (minimum, maximum, increment) = (c.real(min), c.real(min + 1), c.real(min + 2));
    let n = c.count(count);
    let list = (0..n).filter_map(|_| c.next(min + 3).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())).collect();
    ValueSet { flags, minimum, maximum, increment, list }
}

/// A visibility parameter: its name and description (301, 302), the objects it controls (93
/// count, 331 each), then each state (92 count): name (303), visible objects (94, 332) and the
/// parameters and actions active in it (95, 333).
fn visibility(at: Vec3, tags: &[RawTag]) -> ParameterKind {
    let mut c = Cursor::new(tags);
    let label = c.string(301);
    let description = c.string(302);
    let n = c.count(93);
    let controlled = c.handles(331, n);
    let states = (0..c.count(92))
        .map(|_| {
            let name = c.string(303);
            let n = c.count(94);
            let visible = c.handles(332, n);
            let n = c.count(95);
            VisibilityState { name, visible, active: c.handles(333, n) }
        })
        .collect();
    ParameterKind::Visibility { at, label, description, controlled, states }
}

fn action(handle: Handle, node: i32, name: String, kind: &str, secs: &[(&str, &[RawTag])]) -> Action {
    let mut c = Cursor::new(section(secs, "AcDbBlockAction"));
    c.next(70);
    let n = c.count(71);
    let selection = c.handles(330, n);
    let at = c.point(1010);
    let (connections, kind) = match kind {
        "BLOCKSTRETCHACTION" => stretch(section(secs, "AcDbBlockStretchAction")),
        "BLOCKLOOKUPACTION" => (Vec::new(), lookup(section(secs, "AcDbBlockLookupAction"))),
        "BLOCKMOVEACTION" => {
            let tags = section(secs, "AcDbBlockMoveAction");
            let mut c = Cursor::new(tags);
            let (multiplier, angle_offset) = (c.real(140), c.real(141));
            (two_connections(tags), ActionKind::Move { multiplier, angle_offset })
        }
        // The base point's two connections (as a rotate action's), then the scale's three: the
        // parameters (94-96) and what each reads (303-305, "Scale", "XScale", "YScale").
        "BLOCKSCALEACTION" => {
            let with_base = section(secs, "AcDbBlockActionWithBasePt");
            let mut connections = two_connections(with_base);
            let tags = section(secs, "AcDbBlockScaleAction");
            let first = |code: i32| Cursor::new(tags).next(code).unwrap_or_default().to_string();
            connections.extend((0..3).map(|i| (first(94 + i).trim().parse().unwrap_or(0), first(303 + i))));
            (connections, ActionKind::Scale { base: action_base(with_base) })
        }
        "BLOCKROTATEACTION" => {
            let mut connections = two_connections(section(secs, "AcDbBlockActionWithBasePt"));
            let mut c = Cursor::new(section(secs, "AcDbBlockRotationAction"));
            connections.push((c.int(94), c.string(303)));
            (connections, ActionKind::Rotate { base: action_base(section(secs, "AcDbBlockActionWithBasePt")) })
        }
        // Its four connections: the parameter (92-95) and the values it reads (301-304).
        "BLOCKFLIPACTION" => {
            let tags = section(secs, "AcDbBlockFlipAction");
            let first = |code: i32| Cursor::new(tags).next(code).unwrap_or_default().to_string();
            let connections = (0..4).map(|i| (first(92 + i).trim().parse().unwrap_or(0), first(301 + i))).collect();
            (connections, ActionKind::Flip)
        }
        // Its four connections (92-95 with 301-304, as a flip action's), then the row (140) and
        // column (141) offsets.
        "BLOCKARRAYACTION" => {
            let tags = section(secs, "AcDbBlockArrayAction");
            let first = |code: i32| Cursor::new(tags).next(code).unwrap_or_default().to_string();
            let connections = (0..4).map(|i| (first(92 + i).trim().parse().unwrap_or(0), first(301 + i))).collect();
            let mut c = Cursor::new(tags);
            let (row, column) = (c.real(140), c.real(141));
            (connections, ActionKind::Array { column, row })
        }
        "BLOCKPOLARSTRETCHACTION" => polar_stretch(section(secs, "AcDbBlockPolarStretchAction")),
        other => (Vec::new(), ActionKind::Other { dxf_type: other.to_string() }),
    };
    Action { node, handle, name, at, selection, connections, kind }
}

/// The base point of an action that has one: after its two connections (92/93, 301/302), the
/// offset from the parameter's base point (1011), whether it follows that point (280), and the
/// point it stays at when it doesn't (1012).
fn action_base(tags: &[RawTag]) -> ActionBase {
    let mut c = Cursor::new(tags);
    c.next(302);
    let offset = c.point(1011);
    let dependent = c.int(280) != 0;
    ActionBase { dependent, offset, at: c.point(1012) }
}

/// Two connections: parameter ids (92, 93) and the values they read (301, 302). Writers order
/// these groups differently (92 93 301 302, or 92 301 93 302), so each is read on its own.
fn two_connections(tags: &[RawTag]) -> Vec<(i32, String)> {
    let first = |code: i32| Cursor::new(tags).next(code).unwrap_or_default().to_string();
    let int = |code: i32| first(code).trim().parse().unwrap_or(0);
    vec![(int(92), first(301)), (int(93), first(302))]
}

/// A stretch action: its two connections, the frame (72 count, 1011/1021 points), the objects
/// whose vertices it moves (73 count; each a 331 handle, a 74 count and 94 vertex indices), then
/// the distance multiplier (140) and angle offset (141).
fn stretch(tags: &[RawTag]) -> (Vec<(i32, String)>, ActionKind) {
    let connections = two_connections(tags);
    let mut c = Cursor::new(tags);
    let n = c.count(72);
    let frame = (0..n)
        .map(|_| {
            let x = c.real(1011);
            Vec2::new(x, c.real(1021))
        })
        .collect();
    let objects = c.count(73);
    let vertices = (0..objects)
        .filter_map(|_| {
            let h = c.handle(331)?;
            let n = c.count(74);
            Some((h, (0..n).map(|_| c.int(94)).collect()))
        })
        .collect();
    c.next(75);
    let (multiplier, angle_offset) = (c.real(140), c.real(141));
    (connections, ActionKind::Stretch { frame, vertices, multiplier, angle_offset })
}

/// A polar stretch action: its six connections (92-97 with 301-306), the frame (73 count,
/// 1011/1021 points), the objects it only turns (72 count, 331 each), the objects whose vertices it
/// moves (74 count; each a 332 handle, a 75 count and 76 vertex indices), more vertex lists (78
/// count; each a 98 code, a 79 count and 76 indices), then the distance multiplier (141) and angle
/// offset (140).
fn polar_stretch(tags: &[RawTag]) -> (Vec<(i32, String)>, ActionKind) {
    let first = |code: i32| Cursor::new(tags).next(code).unwrap_or_default().to_string();
    let connections = (0..6).map(|i| (first(92 + i).trim().parse().unwrap_or(0), first(301 + i))).collect();
    let mut c = Cursor::new(tags);
    let n = c.count(73);
    let frame = (0..n)
        .map(|_| {
            let x = c.real(1011);
            Vec2::new(x, c.real(1021))
        })
        .collect();
    let n = c.count(72);
    let rotate_only = c.handles(331, n);
    let objects = c.count(74);
    let vertices = (0..objects)
        .filter_map(|_| {
            let h = c.handle(332)?;
            let n = c.count(75);
            Some((h, (0..n).map(|_| c.int(76)).collect()))
        })
        .collect();
    for _ in 0..c.count(78) {
        c.next(98);
        for _ in 0..c.count(79) {
            c.next(76);
        }
    }
    let (multiplier, angle_offset) = (c.real(141), c.real(140));
    (connections, ActionKind::PolarStretch { frame, vertices, rotate_only, multiplier, angle_offset })
}

/// A lookup table: rows (92) and columns (93), the cells row by row (302, after a 301 header),
/// then each column: parameter id (94, after an empty 303), lookup flag (282), unmatched name
/// (305), reverse lookup (281) and the parameter value it stands for (304).
fn lookup(tags: &[RawTag]) -> ActionKind {
    let mut c = Cursor::new(tags);
    let rows = c.count(92);
    let cols = c.count(93);
    c.next(301);
    let cells = rows.saturating_mul(cols).min(tags.len());
    let flat: Vec<String> = (0..cells).map(|_| c.string(302)).collect();
    let rows = flat.chunks(cols.max(1)).map(<[String]>::to_vec).collect();
    let columns = (0..cols)
        .map(|_| {
            c.next(303);
            let node = c.int(94);
            let lookup = c.int(282) != 0;
            let unmatched = c.string(305);
            let reverse = c.int(281) != 0;
            let property = c.string(304);
            LookupColumn { node, property, lookup, unmatched, reverse }
        })
        .collect();
    ActionKind::Lookup { columns, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(code: i32, value: &str) -> RawTag {
        RawTag { code, value: value.to_string() }
    }

    /// Counts that promise groups the record doesn't have: each nested loop would rescan the
    /// record for them. The work budget keeps this linear in the record's size.
    #[test]
    fn hostile_counts_with_missing_groups_stay_linear() {
        let n = 20_000;
        let mut tags = vec![tag(93, "0"), tag(92, &n.to_string())];
        tags.extend((0..n).map(|_| tag(94, &n.to_string())));
        let ParameterKind::Visibility { states, .. } = visibility(Vec3::default(), &tags) else { panic!("a visibility parameter") };
        assert!(states.len() <= n && states.iter().all(|s| s.visible.is_empty()));

        let mut tags = vec![tag(73, &n.to_string())];
        tags.extend((0..n).flat_map(|_| [tag(331, "1F"), tag(74, &n.to_string())]));
        let (_, ActionKind::Stretch { vertices, .. }) = stretch(&tags) else { panic!("a stretch action") };
        let ints: usize = vertices.iter().map(|(_, v)| v.len()).sum();
        assert!(ints <= 16 * tags.len() + 1024, "{ints}");

        let mut tags = vec![tag(74, &n.to_string())];
        tags.extend((0..n).flat_map(|_| [tag(332, "1F"), tag(75, &n.to_string())]));
        tags.push(tag(78, &n.to_string()));
        tags.extend((0..n).map(|_| tag(79, &n.to_string())));
        let (_, ActionKind::PolarStretch { vertices, .. }) = polar_stretch(&tags) else { panic!("a polar stretch action") };
        let ints: usize = vertices.iter().map(|(_, v)| v.len()).sum();
        assert!(ints <= 16 * tags.len() + 1024, "{ints}");
    }
}
