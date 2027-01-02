//! BURST (Express Tools): explode block references as EXPLODE does, but their visible attributes
//! become text with the values they show instead of the block's attribute definitions.

use std::collections::BTreeMap;

use cadcraft_color::Color;
use cadcraft_doc::{Attrib, Common, Drawing, Entity, EntityKind, Handle, TagKey};
use serde_json::{Value, json};

use crate::cmd::machines::SelectRun;
use crate::cmd::modify::{explode_kind, explode_with};
use crate::cmd::{CommandSpec, targets};
use crate::{Result, Session};

pub(super) fn burst_spec() -> CommandSpec {
    CommandSpec::new("burst", "Explode Attributes to Text", run_burst)
        .menu(&["Tools", "Additional Tools", "Explode Attributes to Text"])
        .params("{handles?} (block references; other objects are left alone) → {handles}")
        .interactive(|_| Ok(Box::new(SelectRun::new("burst", "BURST"))))
}

fn run_burst(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    crate::cmd::file::update_room_labels(s)?;
    let r = explode_with(s, &hs, burst_pieces)?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

/// What a block reference bursts into: EXPLODE's pieces without the attribute definitions, then
/// a text (multiline text for a multiline attribute) for each visible attribute. A constant
/// definition's value, which the reference draws from the definition, becomes text as well.
fn burst_pieces(d: &Drawing, e: &Entity) -> Option<Vec<Entity>> {
    let EntityKind::Insert(ins) = &e.kind else { return None };
    // The reference's attributes by tag, gathered once for all the definitions (#1923).
    let carried = ins.attribs_by_tag();
    let mut out: Vec<Entity> = explode_kind(d, e)?
        .into_iter()
        .filter_map(|p| match &p.kind {
            EntityKind::AttDef(a) => constant_value(a, &carried).map(|kind| Entity { kind, ..p }),
            _ => Some(p),
        })
        .collect();
    // The block's definitions by tag, gathered once for all the attributes (#1923).
    let defs = d.block(&ins.block).map(|b| b.attdefs_by_tag()).unwrap_or_default();
    // An attribute a visibility state hides isn't shown either (`Attrib::shown`).
    for a in ins.attribs.iter().filter(|a| a.shown()) {
        let kind = match a.multiline_text() {
            Some(m) => EntityKind::MText(m),
            None => EntityKind::Text(a.text.clone()),
        };
        out.push(Entity { handle: Handle(0), common: attrib_common(e, defs.get(&TagKey(&a.tag)).copied(), &a.props), kind });
    }
    Some(out)
}

/// The text a visible constant definition `a` is drawn as on a reference: its value where EXPLODE
/// put the definition, with the properties EXPLODE gave it. A constant value is not copied into
/// the reference's attributes, so without this it would be lost with the definition. `None` for a
/// variable definition (its attribute becomes the text), an invisible one, and one the reference
/// carries an attribute for (`carried`): that attribute is drawn, not both.
fn constant_value(a: &Attrib, carried: &BTreeMap<TagKey<'_>, &Attrib>) -> Option<EntityKind> {
    if !a.constant || !a.shown() || carried.contains_key(&TagKey(&a.tag)) {
        return None;
    }
    Some(match a.multiline_text() {
        Some(m) => EntityKind::MText(m),
        None => EntityKind::Text(a.text.clone()),
    })
}

/// The properties an attribute is drawn with: its own, else those of its definition `def`; layer
/// 0 from the definition is the reference's layer (an attribute set on layer 0 itself stays there)
/// and ByBlock colour the reference's colour, as EXPLODE gives the block's objects.
fn attrib_common(e: &Entity, def: Option<&Entity>, props: &cadcraft_doc::AttribProps) -> Common {
    // An attribute without a definition follows the reference.
    let base = def.map(|de| de.common.clone()).unwrap_or_else(|| Common { color: Color::ByBlock, ..Common::default() });
    let mut c = props.over(&base);
    if props.layer.is_none() && c.layer == "0" {
        c.layer.clone_from(&e.common.layer);
    }
    if c.color == Color::ByBlock {
        c.color = e.common.color;
    }
    c
}
