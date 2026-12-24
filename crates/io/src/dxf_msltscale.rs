//! `MSLTSCALE`, the switch that scales model-space linetypes by the annotation scale. It is no
//! header variable of a DXF: a file has it in the named object dictionary's
//! `AcDbVariableDictionary`, a DICTIONARYVAR object with the value in group 1, next to
//! `CANNOSCALE` (seen in ACadSharp's `sample_AC1018_ascii.dxf`). CADCraft reads it into its header
//! ([`said`]), where SETVAR changes it, and puts a changed value back into the dictionary when the
//! drawing is saved ([`prepare`]).

use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, ForeignObject};
use cadcraft_doc::{Drawing, HVal, Handle, RawTag};

const NAME: &str = "MSLTSCALE";
const DICTIONARY: &str = "AcDbVariableDictionary";

/// Whether a file switches it on, by its entry's `value` and whether it has a `CANNOSCALE` entry.
/// `None` when it says nothing of either.
///
/// Autodesk's help gives 1 as the initial value, and 0 for drawings of Release 2007 and earlier
/// (<https://help.autodesk.com/view/ACD/2023/ENU/?guid=GUID-023B046C-56EA-463C-A867-DF713666A69E>).
/// A file can leave an initial value out: Autodesk's sample `civil_example-imperial.dwg` has
/// `CANNOSCALE` 1:50 and no `MSLTSCALE`, and the preview AutoCAD stored in it draws its linetypes
/// scaled. A release that writes `CANNOSCALE` is a later one than 2007, so there 1 is meant.
pub(crate) fn said(value: Option<&str>, has_scale: bool) -> Option<bool> {
    match value.and_then(|v| v.trim().parse::<i64>().ok()) {
        Some(n) => Some(n != 0),
        None => has_scale.then_some(true),
    }
}

fn tag(code: i32, value: impl Into<String>) -> RawTag {
    RawTag { code, value: value.into() }
}

/// The variable dictionary among the kept objects.
fn dictionary(f: &Foreign) -> Option<&ForeignObject> {
    let at = f.dictionary.iter().find(|(k, _)| k.trim().eq_ignore_ascii_case(DICTIONARY))?.1;
    f.objects.iter().find(|o| o.handle == at)
}

/// The object `dict` names `name`.
fn entry(dict: &ForeignObject, name: &str) -> Option<Handle> {
    let at = dict.tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(name))?;
    dict.tags.get(at + 1).filter(|t| matches!(t.code, 350 | 360)).and_then(|t| Handle::parse_hex(&t.value))
}

/// `d` with its `MSLTSCALE` in the variable dictionary, which is made when there is none; `None`
/// when what is there says the same.
pub(crate) fn prepare(d: &Drawing) -> Option<Drawing> {
    let on = d.header.get(NAME).and_then(HVal::as_i64)? != 0;
    let dict = dictionary(&d.foreign);
    let held = dict.and_then(|o| entry(o, NAME)).filter(|h| d.foreign.objects.iter().any(|o| o.handle == *h));
    let value = held.and_then(|h| d.foreign.objects.iter().find(|o| o.handle == h)?.tags.iter().find(|t| t.code == 1)).map(|t| t.value.as_str());
    if said(value, dict.and_then(|o| entry(o, "CANNOSCALE")).is_some()).unwrap_or(false) == on {
        return None;
    }
    let dict = dict.map(|o| o.handle);
    let mut out = d.clone();
    // The handles are for this file only: the drawing goes on giving out its own.
    out.detach_floor();
    if let Some(top) = d.foreign.objects.iter().map(|o| o.handle).chain(d.foreign.targets.keys().copied()).max() {
        out.bump_handseed(top);
    }
    let owner = dict.unwrap_or_else(|| out.new_handle());
    let root = dict.is_none().then(|| out.new_handle());
    let object = held.unwrap_or_else(|| out.new_handle());
    let f = Arc::make_mut(&mut out.foreign);
    if let Some(root) = root {
        if f.is_empty() {
            // Nothing kept before: the groups below are in the newest form.
            f.version = Some(craft_dxf::Version::default().code().into());
        }
        f.targets.insert(root, ("NOD".into(), String::new()));
        f.dictionary.retain(|(k, _)| !k.trim().eq_ignore_ascii_case(DICTIONARY));
        f.dictionary.push((DICTIONARY.into(), owner));
        let tags = vec![tag(5, owner.hex()), tag(330, root.hex()), tag(100, "AcDbDictionary"), tag(281, "1")];
        f.objects.push(ForeignObject { handle: owner, kind: "DICTIONARY".into(), tags });
    }
    let value = i64::from(on).to_string();
    if held.is_some() {
        if let Some(o) = f.objects.iter_mut().find(|o| o.handle == object) {
            match o.tags.iter_mut().find(|t| t.code == 1) {
                Some(t) => t.value = value,
                None => o.tags.push(tag(1, value)),
            }
        }
        return Some(out);
    }
    if let Some(o) = f.objects.iter_mut().find(|o| o.handle == owner) {
        // An entry whose object is missing is replaced.
        if let Some(at) = o.tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(NAME)) {
            let end = if o.tags.get(at + 1).is_some_and(|t| matches!(t.code, 350 | 360)) { at + 2 } else { at + 1 };
            o.tags.drain(at..end);
        }
        let end = o.tags.iter().position(|t| t.code >= 1000).unwrap_or(o.tags.len());
        o.tags.splice(end..end, [tag(3, NAME), tag(350, object.hex())]);
    }
    if !f.classes.iter().any(|c| c.iter().any(|t| t.code == 1 && t.value.trim().eq_ignore_ascii_case("DICTIONARYVAR"))) {
        let class = [(1, "DICTIONARYVAR"), (2, "AcDbDictionaryVar"), (3, "ObjectDBX Classes"), (90, "0"), (91, "1"), (280, "0"), (281, "0")];
        f.classes.push(class.map(|(c, v)| tag(c, v)).to_vec());
    }
    let tags = vec![tag(5, object.hex()), tag(330, owner.hex()), tag(100, "DictionaryVariables"), tag(280, "0"), tag(1, value)];
    f.objects.push(ForeignObject { handle: object, kind: "DICTIONARYVAR".into(), tags });
    Some(out)
}
