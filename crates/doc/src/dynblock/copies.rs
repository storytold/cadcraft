//! What keeps a copy of a dynamic block reference dynamic.
//!
//! Which dynamic block a reference shows, and with which values, is not in the reference: it is in
//! the kept objects of its extension dictionary (see [`super::reference`]). Whoever copies the
//! reference copies those too. These functions find them on the original and attach them to the
//! copy; [`crate::foreign::Foreign::adopt_linked_tree`] copies them.

use super::apply::{dictionary, dictionary_entry, tag};
use super::reference::shown_record;
use super::{DynamicBlock, ParameterKind};
use crate::foreign::{Foreign, ForeignExtra, ForeignObject};
use crate::{Handle, RawTag};

/// Xdata application naming an anonymous block's dynamic block.
const BTAG: &str = "AcDbBlockRepBTag";

/// What makes a block reference a dynamic block's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Representation {
    /// Its `AcDbBlockRepresentation` dictionary: the root of the kept objects a copy needs.
    pub root: Handle,
    /// The file handle of the dynamic block's BLOCK_RECORD (see [`Foreign::targets`]).
    pub definition: Handle,
}

/// The representation block reference `insert` has in `f`, whose kept objects `object` looks up;
/// `None` for a plain reference, or one that shows the dynamic block with its own values.
pub fn representation<'a>(f: &Foreign, object: impl Fn(Handle) -> Option<&'a ForeignObject>, insert: Handle) -> Option<Representation> {
    let xdict = f.entities.get(&insert)?.xdict?;
    let root = dictionary_entry(object(xdict)?, "AcDbBlockRepresentation")?;
    let definition = shown_record(object(dictionary_entry(object(root)?, "AcDbRepData")?)?)?;
    Some(Representation { root, definition })
}

/// Make the dictionary `root`, whose owner is `xdict`, the representation of block reference
/// `insert`, in a new extension dictionary `xdict`. For a new copy, which has no dictionary yet.
pub fn set_representation(f: &mut Foreign, insert: Handle, xdict: Handle, root: Handle) {
    f.objects.push(dictionary(xdict, insert, &[("AcDbBlockRepresentation", root)]));
    f.entities.entry(insert).or_default().xdict = Some(xdict);
}

/// Whether a reference's values for dynamic block `a` mean the same in dynamic block `b` (the block
/// of that name in another drawing): both have the same parameters, by the graph ids the values are
/// kept under, with the same names and the same named states. Where things are may differ, and so
/// may the order of the visibility states after the first: a reference keeps the name of its state,
/// and one that keeps none is in the first.
pub fn same_parameters(a: &DynamicBlock, b: &DynamicBlock) -> bool {
    let of = |m: &DynamicBlock| {
        let mut all: Vec<_> = m
            .parameters
            .iter()
            .map(|p| {
                let mut states: Vec<String> = match &p.kind {
                    ParameterKind::Visibility { states, .. } => states.iter().map(|s| s.name.clone()).collect(),
                    ParameterKind::Other { dxf_type } => vec![dxf_type.clone()],
                    ParameterKind::Flip { states, .. } => states.to_vec(),
                    _ => Vec::new(),
                };
                if let (ParameterKind::Visibility { .. }, Some(rest)) = (&p.kind, states.get_mut(1..)) {
                    rest.sort();
                }
                let labels: Vec<String> = p.kind.labels().into_iter().map(str::to_string).collect();
                (p.node, format!("{:?}", std::mem::discriminant(&p.kind)), labels, states)
            })
            .collect();
        all.sort();
        all
    };
    of(a) == of(b)
}

/// The file handle of the dynamic block's BLOCK_RECORD that the record of an anonymous block names
/// in its extended data `record`, when it is one a changed reference shows.
pub fn made_from(record: &ForeignExtra) -> Option<Handle> {
    let at = record.xdata.iter().position(|t| t.code == 1001 && t.value.eq_ignore_ascii_case(BTAG))?;
    let mut own = record.xdata.iter().skip(at + 1).take_while(|t| t.code != 1001);
    own.find(|t| t.code == 1005).and_then(|t| Handle::parse_hex(t.value.trim()))
}

/// The extended data that says so ([`made_from`]), for the dynamic block's record `definition`.
pub fn made_from_xdata(definition: Handle) -> Vec<RawTag> {
    vec![tag(1001, BTAG), tag(1070, "1"), tag(1005, definition.hex())]
}
