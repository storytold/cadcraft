//! AutoCAD's layer properties set for one viewport (VP Color, VP Lineweight, VP Linetype, VP
//! Transparency). A layer's extension dictionary holds one XRECORD per property, and that record
//! one `102 {` group per viewport: the viewport (335), then the value. CADCraft keeps these
//! records unmodelled ([`crate::foreign`]) and only reads them to draw.

use std::collections::BTreeMap;

use cadcraft_color::{Color, Rgb};

use crate::{Drawing, Handle, Layer, Lineweight, RawTag};

/// Most percent of transparency a layer has.
const MAX_TRANSPARENCY: i64 = 90;

/// The drawing as seen through viewport `viewport`: a copy whose layers have the properties that
/// viewport sets for them, or `None` when it sets none.
pub fn seen_through(d: &Drawing, viewport: Handle) -> Option<Drawing> {
    // By place in the table, so that each lookup by name uses the drawing's index: changing a
    // layer drops the index of its table.
    let mut changed: BTreeMap<usize, Layer> = BTreeMap::new();
    for (layer, code, value) in overrides(d, viewport) {
        let Some(at) = d.layers.position_by_name(layer) else { continue };
        // A layer can have several properties set: start from what the earlier ones made.
        let Some(mut l) = changed.get(&at).or_else(|| d.layers.get(at)).cloned() else { continue };
        if apply(d, &mut l, code, value).is_some() {
            changed.insert(at, l);
        }
    }
    if changed.is_empty() {
        return None;
    }
    let mut out = d.clone();
    for (at, l) in changed {
        if let Some(slot) = out.layers.get_mut(at) {
            *slot = l;
        }
    }
    Some(out)
}

/// The group that holds the value in the record under extension dictionary entry `key`.
fn value_group(key: &str) -> Option<i32> {
    match key.trim().to_ascii_uppercase().as_str() {
        "ADSK_XREC_LAYER_COLOR_OVR" => Some(420),
        "ADSK_XREC_LAYER_LINEWT_OVR" => Some(91),
        "ADSK_XREC_LAYER_LINETYPE_OVR" => Some(343),
        "ADSK_XREC_LAYER_ALPHA_OVR" => Some(440),
        _ => None,
    }
}

/// The records of the layers' extension dictionaries that hold a viewport override: for each
/// record, its layer and the group code that holds the value.
fn override_records(d: &Drawing) -> BTreeMap<Handle, (&str, i32)> {
    let f = &d.foreign;
    let dictionaries: BTreeMap<Handle, &str> =
        f.records.iter().filter(|(k, _)| k.0 == "LAYER").filter_map(|(k, x)| Some((x.xdict?, k.1.as_str()))).collect();
    let mut records: BTreeMap<Handle, (&str, i32)> = BTreeMap::new();
    if dictionaries.is_empty() {
        return records;
    }
    for o in &f.objects {
        let Some(&layer) = dictionaries.get(&o.handle) else { continue };
        for pair in o.tags.windows(2) {
            if let [key, record] = pair
                && key.code == 3
                && matches!(record.code, 350 | 360)
                && let (Some(code), Some(h)) = (value_group(&key.value), Handle::parse_hex(record.value.trim()))
            {
                records.insert(h, (layer, code));
            }
        }
    }
    records
}

/// The values `viewport` sets: (layer, group code, value).
fn overrides(d: &Drawing, viewport: Handle) -> Vec<(&str, i32, &str)> {
    let mut out = Vec::new();
    let records = override_records(d);
    if records.is_empty() {
        return out;
    }
    for o in d.foreign.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("XRECORD")) {
        let Some((layer, code)) = records.get(&o.handle) else { continue };
        out.extend(values_for(&o.tags, *code, viewport).map(|v| (*layer, *code, v)));
    }
    out
}

/// The widest lineweight, in hundredths of a millimetre, that any viewport sets for a layer
/// ([`seen_through`] gives a layer that width), or `None` when no viewport sets one. It counts
/// the lineweight values of every viewport's override records, so it is never narrower than what
/// one viewport shows.
pub fn widest_lineweight_override(d: &Drawing) -> Option<u16> {
    let records = override_records(d);
    let mut widest: Option<u16> = None;
    for o in d.foreign.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("XRECORD")) {
        if !matches!(records.get(&o.handle), Some((_, 91))) {
            continue;
        }
        for t in o.tags.iter().filter(|t| t.code == 91) {
            let lw = t.value.trim().parse::<i64>().ok().and_then(|v| i16::try_from(v).ok()).map(Lineweight::from_dxf);
            if let Some(Lineweight::Mm100(w)) = lw {
                widest = Some(widest.map_or(w, |m| m.max(w)));
            }
        }
    }
    widest
}

/// The `code` values of the `102` groups in `tags` that name `viewport`.
fn values_for(tags: &[RawTag], code: i32, viewport: Handle) -> impl Iterator<Item = &str> {
    let mut ours = false;
    tags.iter().filter_map(move |t| {
        match t.code {
            102 => ours = false,
            335 => ours = Handle::parse_hex(t.value.trim()) == Some(viewport),
            c if c == code && ours => return Some(t.value.trim()),
            _ => {}
        }
        None
    })
}

/// Set on `l` the property group `code` holds; `None` when the value isn't one a layer can have.
fn apply(d: &Drawing, l: &mut Layer, code: i32, value: &str) -> Option<()> {
    if code == 343 {
        let (kind, name) = d.foreign.targets.get(&Handle::parse_hex(value)?)?;
        l.linetype = d.linetype(name).filter(|_| kind == "LTYPE")?.name.clone();
        return Some(());
    }
    let v: i64 = value.parse().ok()?;
    match code {
        // The top byte is the kind: 0xC2 a true colour, 0xC3 a colour index.
        420 => {
            l.color = match (v >> 24) & 0xff {
                0xc2 => Color::True(Rgb::from_u32(u32::try_from(v & 0x00ff_ffff).ok()?)),
                0xc3 => Color::Index(u8::try_from(v & 0x00ff_ffff).ok().filter(|i| *i > 0)?),
                _ => return None,
            }
        }
        91 => match Lineweight::from_dxf(i16::try_from(v).ok()?) {
            Lineweight::ByLayer | Lineweight::ByBlock => return None,
            lw => l.lineweight = lw,
        },
        // 0 is opaque; otherwise the top byte 2 and the alpha.
        440 => {
            let opaque = match (v >> 24) & 0xff {
                2 => ((v & 0xff) * 100 + 127) / 255,
                _ if v == 0 => 100,
                _ => return None,
            };
            l.transparency = u8::try_from((100 - opaque).min(MAX_TRANSPARENCY)).ok()?;
        }
        _ => return None,
    }
    Some(())
}
