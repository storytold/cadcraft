//! What changed inside a changed object: the `detail` of a COMPARE `changed` entry. "old" is the
//! value in the other drawing (the one compared with), "new" the value in this drawing.

use serde_json::{Map, Value, json};

use crate::doc::geom::Vec3;
use crate::doc::{Entity, EntityKind};

/// Whether two points differ by more than rounding noise.
fn apart(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() > 1e-9 || (a.y - b.y).abs() > 1e-9 || (a.z - b.z).abs() > 1e-9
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
            if apart(a.insert, b.insert) {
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
        (EntityKind::Insert(a), EntityKind::Insert(b)) => {
            if !a.block.eq_ignore_ascii_case(&b.block) {
                o.insert("block".into(), old_new(&b.block, &a.block));
            }
            let mut attribs = Vec::new();
            for x in &a.attribs {
                let y = b.attribs.iter().find(|y| y.tag.eq_ignore_ascii_case(&x.tag));
                match y {
                    Some(y) if y.text.value != x.text.value => attribs.push(json!({ "tag": x.tag, "old": y.text.value, "new": x.text.value })),
                    Some(_) => {}
                    None => attribs.push(json!({ "tag": x.tag, "old": Value::Null, "new": x.text.value })),
                }
            }
            for y in &b.attribs {
                if !a.attribs.iter().any(|x| x.tag.eq_ignore_ascii_case(&y.tag)) {
                    attribs.push(json!({ "tag": y.tag, "old": y.text.value, "new": Value::Null }));
                }
            }
            if !attribs.is_empty() {
                o.insert("attribs".into(), Value::Array(attribs));
            }
            if apart(a.insert, b.insert) {
                o.insert("moved".into(), true.into());
            }
            if apart(a.scale, b.scale) {
                o.insert("scaled".into(), true.into());
            }
            if (a.rotation - b.rotation).abs() > 1e-9 {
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
        if (c.ltscale - d.ltscale).abs() > 1e-6 {
            names.push("ltscale");
        }
        if !names.is_empty() {
            o.insert("properties".into(), json!(names));
        }
    }
    Value::Object(o)
}
