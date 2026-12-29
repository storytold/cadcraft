//! What changed inside a changed object: the `detail` of a COMPARE `changed` entry. "old" is the
//! value in the other drawing (the one compared with), "new" the value in this drawing.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::doc::geom::{Mat3, Vec2, Vec3};
use crate::doc::{Attrib, Entity, EntityKind, HAlign, Insert, Text, VAlign};

use super::rounded;

/// Whether two points differ at the precision the matcher compares at (1e-6).
fn apart(a: Vec3, b: Vec3) -> bool {
    differ(a.x, b.x) || differ(a.y, b.y) || differ(a.z, b.z)
}

fn differ(a: f64, b: f64) -> bool {
    rounded(a) != rounded(b)
}

/// The point a TEXT is placed by (`Text::justify_point`, with its elevation): a value edit of
/// justified text moves the stored insertion point to the alignment point for the writer to
/// recompute the baseline, which leaves the text where it was.
fn placed(t: &Text) -> Vec3 {
    match (t.halign, t.valign) {
        (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _) => t.insert,
        _ => t.align_pt.unwrap_or(t.insert),
    }
}

fn old_new(old: &str, new: &str) -> Value {
    json!({ "old": old, "new": new })
}

/// The detail of one changed object: `here` is the object in this drawing, `there` its match in
/// the other drawing. `props` is whether its common properties differ. An empty object means the
/// change is in geometry the detail doesn't describe.
pub(super) fn detail(here: &Entity, there: &Entity, props: bool) -> Value {
    let mut o = Map::new();
    match (&here.kind, &there.kind) {
        (EntityKind::Text(a), EntityKind::Text(b)) => {
            if a.value != b.value {
                o.insert("text".into(), old_new(&b.value, &a.value));
            }
            if apart(placed(a), placed(b)) {
                o.insert("moved".into(), true.into());
            }
        }
        (EntityKind::MText(a), EntityKind::MText(b)) => {
            if a.contents != b.contents {
                o.insert("text".into(), old_new(&b.contents, &a.contents));
            }
            if apart(a.insert, b.insert) {
                o.insert("moved".into(), true.into());
            }
        }
        (EntityKind::ArcText(a), EntityKind::ArcText(b)) => {
            if a.value != b.value {
                o.insert("text".into(), old_new(&b.value, &a.value));
            }
            if apart(a.center, b.center) {
                o.insert("moved".into(), true.into());
            }
        }
        (EntityKind::Insert(a), EntityKind::Insert(b)) => {
            // The matcher hashes the name as written, so a change of case alone is a change.
            if a.block != b.block {
                o.insert("block".into(), old_new(&b.block, &a.block));
            }
            let attribs = attrib_changes(a, b);
            if !attribs.is_empty() {
                o.insert("attribs".into(), Value::Array(attribs));
            }
            if apart(a.insert, b.insert) {
                o.insert("moved".into(), true.into());
            }
            if apart(a.scale, b.scale) {
                o.insert("scaled".into(), true.into());
            }
            if differ(a.rotation, b.rotation) {
                o.insert("rotated".into(), true.into());
            }
        }
        _ => {}
    }
    if props {
        let (c, d) = (&here.common, &there.common);
        let mut names = Vec::new();
        if !c.layer.eq_ignore_ascii_case(&d.layer) {
            names.push("layer");
        }
        if c.color != d.color {
            names.push("color");
        }
        if !c.linetype.eq_ignore_ascii_case(&d.linetype) {
            names.push("linetype");
        }
        if c.lineweight != d.lineweight {
            names.push("lineweight");
        }
        if differ(c.ltscale, d.ltscale) {
            names.push("ltscale");
        }
        if !names.is_empty() {
            o.insert("properties".into(), json!(names));
        }
    }
    Value::Object(o)
}

/// Whether an attribute was moved by itself: it is placed at another point of the drawing, and
/// that point is not where the change of its reference (move, rotation, scale, mirror) carries the
/// old one. So an attribute that follows its reference, or stays while only the reference changes,
/// is not one that moved.
fn attrib_moved(x: &Text, y: &Text, here: &Insert, there: &Insert) -> bool {
    let (now, was) = (placed(x), placed(y));
    if !apart(now, was) {
        return false;
    }
    // From the other drawing's reference to this one's; a reference scaled to nothing has no
    // inverse, and then only its displacement is followed.
    let carried = there
        .transform(Vec2::ZERO)
        .inverse()
        .map_or_else(|| Mat3::translate(here.insert.xy() - there.insert.xy()), |back| here.transform(Vec2::ZERO).then_before(back));
    let xy = carried.apply(was.xy());
    let z = was.z + (here.insert.z - there.insert.z);
    (now.x - xy.x).abs() > 1e-6 || (now.y - xy.y).abs() > 1e-6 || (now.z - z).abs() > 1e-6
}

/// The attributes that differ: the nth attribute of a tag is compared with the nth of that tag in
/// the other reference (a tag can repeat), `null` for one with no counterpart. One that was moved by
/// itself has `moved`, and "old" and "new" only if its value changed too.
fn attrib_changes(reference: &Insert, other: &Insert) -> Vec<Value> {
    let (here, there) = (&reference.attribs, &other.attribs);
    let mut theirs: HashMap<String, Vec<&Attrib>> = HashMap::new();
    for y in there {
        theirs.entry(y.tag.to_ascii_lowercase()).or_default().push(y);
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for x in here {
        let key = x.tag.to_ascii_lowercase();
        let n = seen.entry(key.clone()).or_insert(0);
        let y = theirs.get(&key).and_then(|v| v.get(*n));
        *n += 1;
        match y {
            Some(y) => {
                let edited = y.text.value != x.text.value;
                let moved = attrib_moved(&x.text, &y.text, reference, other);
                if edited || moved {
                    let mut a = Map::new();
                    a.insert("tag".into(), x.tag.clone().into());
                    if edited {
                        a.insert("old".into(), y.text.value.clone().into());
                        a.insert("new".into(), x.text.value.clone().into());
                    }
                    if moved {
                        a.insert("moved".into(), true.into());
                    }
                    out.push(Value::Object(a));
                }
            }
            None => out.push(json!({ "tag": x.tag, "old": Value::Null, "new": x.text.value })),
        }
    }
    let mut left: HashMap<String, usize> = HashMap::new();
    for y in there {
        let key = y.tag.to_ascii_lowercase();
        let n = left.entry(key.clone()).or_insert(0);
        if *n >= seen.get(&key).copied().unwrap_or(0) {
            out.push(json!({ "tag": y.tag, "old": y.text.value, "new": Value::Null }));
        }
        *n += 1;
    }
    out
}
