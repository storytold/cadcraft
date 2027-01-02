//! `properties.set`: change properties of the selected objects, the way the Properties palette
//! edits them. Keys that no selected object takes come back in `ignored`.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadcraft_color::Color;
use cadcraft_doc::{
    AnnoScale, Arc, ArcText, Attrib, Circle, DimStyle, Dimension, Drawing, Entity, EntityKind, HAlign, Handle, Hatch, Image, Insert, Leader, Line,
    Lineweight, MText, Polyline3d, Text, Transparency, VAlign, Viewport,
};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::{parse_color, parse_transparency};
use crate::cmd::hyperlink::{LinkEdit, Took};
use crate::cmd::layout::{MIN_VIEW, parse_scale, view_height_at};
use crate::cmd::{bad, point_value, str_param, targets};
use crate::properties::{LINE_PITCH, is_dim_linetype, join_post, split_post};
use crate::{Result, Session};

/// Set the X and Y of `p` from `v`; `false`, with `p` as it was, when `v` is no point.
fn set_xy(p: &mut Vec3, v: &Value) -> bool {
    let q = point_value(v);
    if let Some(q) = q {
        p.x = q.x;
        p.y = q.y;
    }
    q.is_some()
}

/// Keys `properties.set` handles itself; the rest that name a dimension style variable (a field
/// such as `textHeight` or a DIM* name such as `DIMTXT`) set per-dimension overrides.
const SET_KEYS: &[&str] = &[
    "handles",
    "handle",
    "layer",
    "color",
    "linetype",
    "lineweight",
    "ltscale",
    "thickness",
    "transparency",
    "visible",
    "annotative",
    "dimStyle",
    "textOverride",
    "textRotation",
    "textPositionX",
    "textPositionY",
    "clearOverrides",
    "clear",
    "prefix",
    "suffix",
    "altPrefix",
    "altSuffix",
    "xdata",
    "hyperlink",
    // An insert's, hatch's or layout viewport's scale; a dimension's overall scale is `dimScale`
    // (or DIMSCALE).
    "scale",
    "locked",
];

/// The dimension style variables of a call, checked once: canonical field names with their
/// values, and the keys they were given as. Unusable values are left out (and so `ignored`).
struct DimVars {
    fields: Vec<(&'static str, Value)>,
    keys: Vec<String>,
}

impl DimVars {
    fn new(d: &Drawing, p: &Value) -> Result<Self> {
        // Text height, arrow size, overall scale (`dimScale`) and precision are refused, not
        // ignored, when unusable, and the last two have names of their own (#1473).
        let checked = super::dim_overrides(p)?;
        let mut given = serde_json::Map::new();
        for (k, v) in p.as_object().into_iter().flatten() {
            if SET_KEYS.contains(&k.as_str()) {
                continue;
            }
            let Some(field) = DimStyle::field_name(k).filter(|f| !matches!(*f, "name" | "annotative")) else { continue };
            let v = match (field, v.as_str()) {
                // A text style or linetype that doesn't exist would fall back without a word.
                ("textStyle", Some(n)) => {
                    json!(d.text_style(n).map(|st| st.name.clone()).ok_or_else(|| bad("properties.set", format!("text style `{n}` not found")))?)
                }
                (f, Some(n)) if is_dim_linetype(f) => {
                    if n.is_empty() || n.eq_ignore_ascii_case("ByBlock") {
                        json!("")
                    } else {
                        json!(d.linetype(n).map(|t| t.name.clone()).ok_or_else(|| bad("properties.set", format!("linetype `{n}` is not loaded")))?)
                    }
                }
                // Closed filled is `""` among the arrowheads, but an empty per-end arrowhead draws
                // DIMBLK's: chosen for one end, it's named.
                ("arrowBlock1" | "arrowBlock2", Some("")) => json!("_CLOSEDFILLED"),
                _ => v.clone(),
            };
            given.insert(k.clone(), v);
        }
        // Looked up once per key: one variable may come in many spellings, all refused together.
        let rejected: HashSet<String> = DimStyle::default().apply_fields(&given).into_iter().collect();
        let mut out = DimVars { fields: Vec::new(), keys: Vec::new() };
        for (k, v) in given {
            if rejected.contains(&k) {
                continue;
            }
            if let Some(f) = DimStyle::field_name(&k) {
                out.fields.push((f, v));
                out.keys.push(k);
            }
        }
        for (key, field) in [("dimScale", "scale"), ("precision", "decimals")] {
            if let Some(v) = checked.get(field) {
                out.fields.push((field, v.clone()));
                out.keys.push(key.to_string());
            }
        }
        Ok(out)
    }
}

/// What some edits need to know about objects before they change.
#[derive(Default)]
struct Prepared {
    /// TEXT made aligned or fit: where its baseline ends (its width along its rotation).
    ends: HashMap<Handle, Vec2>,
    /// Dimensions: where their text is drawn now.
    text_pos: HashMap<Handle, Vec2>,
    /// The DIMPOST and DIMAPOST templates of each dimension style (by lowercase name), when a
    /// prefix or suffix is edited: a dimension's are worked out after its other edits.
    posts: Option<HashMap<String, (String, String)>>,
    /// Multileaders with block content: the block's attachment anchor X (its extents centre or
    /// its insertion point, whichever is nearer a landing end), used to pick the dogleg side.
    mleader_block_x: HashMap<Handle, f64>,
    /// References with a negative scale or different X and Y scales: how each attribute stands to
    /// its definition.
    attdef_poses: HashMap<Handle, Vec<Definition>>,
}

impl Prepared {
    fn new(d: &Drawing, p: &Value, hs: &[Handle]) -> Self {
        let mut out = Prepared::default();
        let two_points = str_param(p, "justify").and_then(crate::cmd::draw::justify).is_some_and(|(h, _)| matches!(h, HAlign::Aligned | HAlign::Fit));
        let moves_text = p.get("textPositionX").is_some() || p.get("textPositionY").is_some();
        let sets_dogleg = p.get("dogleg").and_then(Value::as_f64).is_some_and(|x| x.is_finite() && x >= 0.0);
        let posts = ["prefix", "suffix", "altPrefix", "altSuffix"].iter().any(|k| p.get(*k).is_some());
        let scales = p.get("scale").is_some();
        if !(two_points || moves_text || sets_dogleg || posts || scales) {
            return out;
        }
        for h in hs {
            let Some(e) = d.entity(*h) else { continue };
            match &e.kind {
                EntityKind::Text(_) | EntityKind::AttDef(_) if two_points => {
                    // What is drawn: a text's contents, an attribute definition's tag as it is stored
                    // (trimmed and upper-cased, below).
                    let (t, value) = match &e.kind {
                        EntityKind::AttDef(a) => (&a.text, str_param(p, "tag").map_or_else(|| a.tag.clone(), |t| t.trim().to_ascii_uppercase())),
                        EntityKind::Text(t) => (t, str_param(p, "text").unwrap_or(&t.value).to_string()),
                        _ => continue,
                    };
                    // The text as this call leaves it: its contents, style, height, width factor,
                    // obliquing angle and rotation, where the call sets them too.
                    let num = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
                    let style = str_param(p, "style").and_then(|n| d.text_style(n)).map_or(t.style.as_str(), |s| s.name.as_str());
                    let height = num("height").filter(|x| *x > 0.0).unwrap_or(t.height);
                    let width_factor = num("widthFactor").filter(|x| *x > 0.0).unwrap_or(t.width_factor);
                    let oblique = num("oblique").filter(|x| x.abs() <= 85.0).map_or(t.oblique, f64::to_radians);
                    let rotation = num("rotation").map_or(t.rotation, f64::to_radians);
                    let w = crate::cmd::draw::styled_width(d.text_style(style), &value, height, width_factor, oblique);
                    let w = if w.is_finite() && w > 1e-9 { w } else { height.max(1e-9) };
                    out.ends.insert(*h, Vec2::polar(t.justify_point(), w, rotation));
                }
                EntityKind::Dimension(dm) if moves_text => {
                    // Where Properties shows the text: in paper space a negative DIMLFAC scales it.
                    let paper = d.space_of(*h).is_some_and(|s| s.is_paper());
                    out.text_pos.insert(*h, cadcraft_render::dimension_in_space(d, dm, paper).text_pos);
                }
                EntityKind::MLeader(m) if sets_dogleg && !m.leaders.is_empty() => {
                    if let Some(b) = &m.block {
                        out.mleader_block_x.insert(*h, mleader_block_anchor_x(d, m, b));
                    }
                }
                EntityKind::Insert(i) if scales && (i.scale.y < 0.0 || i.scale.x < 0.0 || i.scale.x != i.scale.y) && !i.attribs.is_empty() => {
                    out.attdef_poses.insert(*h, attdef_poses(d, i));
                }
                _ => {}
            }
        }
        if posts {
            out.posts = Some(d.dim_styles.iter().map(|st| (st.name.to_ascii_lowercase(), (st.post.clone(), st.alt_post.clone()))).collect());
        }
        out
    }
}

#[derive(Clone, Copy)]
struct AttributePose {
    rotation: f64,
    multiline: Option<(f64, u8)>,
}

/// How an attribute stands to its definition.
#[derive(Clone, Copy)]
enum Definition {
    /// The block has no definition for it.
    Missing,
    /// MIRROR swapped its left and right or shifted its baseline across the letters: it no longer
    /// is where the definition puts it, and keeps that placement.
    Moved,
    /// It is placed as the definition places it.
    Placed(AttributePose),
}

/// How each of `i`'s attributes stands to its definition: of attributes with one tag, the first
/// is of the block's first definition with it, and so on.
fn attdef_poses(d: &Drawing, i: &Insert) -> Vec<Definition> {
    let mut defs: HashMap<String, std::collections::VecDeque<&Attrib>> = HashMap::new();
    let Some(block) = d.block(&i.block) else { return Vec::new() };
    let placement = i.transform(block.base.xy());
    for e in block.entities.iter() {
        if let EntityKind::AttDef(a) = &e.kind
            && !a.constant
        {
            defs.entry(a.tag.to_ascii_uppercase()).or_default().push_back(a);
        }
    }
    i.attribs
        .iter()
        .map(|a| {
            let Some(def) = defs.get_mut(&a.tag.to_ascii_uppercase()).and_then(|q| q.pop_front()) else { return Definition::Missing };
            let placed = placement.apply(def.text.justify_point());
            if def.text.halign != a.text.halign || crate::cmd::modify::has_mirror_shift(d, a, placed) {
                return Definition::Moved;
            }
            // With two positive scales the reference turns its attributes' text the way it turns the
            // definition's, and no turn of the reference changes that. MIRROR may have left the
            // text of a reference that ends with them reversed, which for centred, middle, aligned
            // and fit text moves no point and changes no justification: its angle tells.
            if i.scale.x > 0.0 && i.scale.y > 0.0 {
                let mut fresh = EntityKind::Text(def.text.clone());
                fresh.transform(&placement);
                if let EntityKind::Text(fresh) = fresh
                    && !Vec2::from_angle(fresh.rotation).near(Vec2::from_angle(a.text.rotation), 1e-7)
                {
                    return Definition::Moved;
                }
            }
            Definition::Placed(AttributePose {
                rotation: def.text.rotation,
                multiline: def.multiline.as_ref().map(|ml| (ml.mtext.rotation, ml.mtext.attach)),
            })
        })
        .collect()
}

/// Give TEXT a justification. It keeps the point it is placed by, so the text moves (as
/// AutoCAD's Properties Justify does); aligned and fit text then ends at `end`.
fn set_justify(t: &mut Text, h: HAlign, v: VAlign, end: Option<Vec2>) {
    let at = t.justify_point();
    let z = t.insert.z;
    let was_two_points = matches!(t.halign, HAlign::Aligned | HAlign::Fit) && t.align_pt.is_some();
    let two_points = matches!(h, HAlign::Aligned | HAlign::Fit);
    t.halign = h;
    t.valign = if two_points { VAlign::Baseline } else { v };
    if two_points {
        // Between aligned and fit the two points stay.
        if !was_two_points {
            t.insert = at.to3(z);
            t.align_pt = Some(end.unwrap_or_else(|| Vec2::polar(at, t.height.max(1e-9), t.rotation)).to3(z));
        }
    } else if (h, v) == (HAlign::Left, VAlign::Baseline) {
        t.insert = at.to3(z);
        t.align_pt = None;
    } else {
        t.insert = at.to3(z);
        t.align_pt = Some(at.to3(z));
    }
}

/// Move TEXT by `d` (both of its points).
fn shift(t: &mut Text, d: Vec2) {
    for q in std::iter::once(&mut t.insert).chain(t.align_pt.as_mut()) {
        q.x += d.x;
        q.y += d.y;
    }
}

/// Set a per-dimension override, replacing the same variable under another spelling (a DIM*
/// name read from a file).
fn set_override(dm: &mut cadcraft_doc::Dimension, field: &'static str, v: Value) {
    if field == "textInside" {
        crate::cmd::annotate::forget_text_inside(dm);
    }
    replace_override(&mut dm.overrides, field, v);
}

/// Set style field `field` in a dimension's or leader's own overrides `o`, in place of the same
/// variable under any spelling.
pub(super) fn replace_override(o: &mut serde_json::Map<String, Value>, field: &str, v: Value) {
    o.retain(|k, _| DimStyle::field_name(k) != Some(field));
    o.insert(field.to_string(), v);
}

/// A `properties.set` call, checked before any object changes: the values every object takes,
/// and what the edits need to know beforehand.
struct Call<'a> {
    hatch_lines: Option<Vec<cadcraft_doc::library::PatternLine>>,
    p: &'a Value,
    color: Option<Color>,
    transparency: Option<Transparency>,
    thickness: Option<f64>,
    lineweight: Option<Lineweight>,
    linetype: Option<String>,
    dim_style: Option<String>,
    text_style: Option<String>,
    /// An attribute definition's new tag: a word, in capitals.
    tag: Option<String>,
    dim_vars: DimVars,
    prep: Prepared,
    anno_scale: AnnoScale,
    /// The scale the call's viewports take, when it is theirs to take.
    viewport_scale: Option<f64>,
}

/// The keys some object took.
type Used<'c> = BTreeSet<&'c str>;

impl Call<'_> {
    /// A finite number under `k`.
    fn num(&self, k: &str) -> Option<f64> {
        finite(self.p, k)
    }
}

/// A finite number of `p` under `k`.
fn finite(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite())
}

/// The objects `properties.set` leaves alone, as CHPROP, MATCHPROP and MOVE do: those on locked
/// layers and, while a reference is edited in place, those outside the working set. LAYMCH, LAYCUR
/// and FIND's replacing leave the same objects alone, DIMOVERRIDE the same dimensions and leaders
/// ([`LeftOut::split_dimensions_and_leaders`]).
#[derive(Default)]
pub(in crate::cmd) struct LeftOut {
    locked: usize,
    outside: usize,
}

impl LeftOut {
    /// `hs` without the objects that can't be edited, each object once, and how many those were. A
    /// handle that names no object is an error, before anything changes.
    pub(in crate::cmd) fn split(s: &Session, hs: Vec<Handle>) -> Result<(Vec<Handle>, LeftOut)> {
        let d = s.doc()?;
        let working = working_set(d);
        let mut seen = std::collections::HashSet::new();
        let mut out = LeftOut::default();
        let mut free = Vec::new();
        for h in hs {
            let Some(e) = d.entity(h) else {
                return Err(cadcraft_doc::DocError::NoEntity(h).into());
            };
            if !seen.insert(h) {
                continue;
            }
            if !out.leaves(d, working.as_ref(), h, e) {
                free.push(h);
            }
        }
        Ok((free, out))
    }

    /// [`LeftOut::split`] for a command that changes dimensions only (DIMTEDIT): the dimensions
    /// of `hs` that can be edited, and how many could not. Whatever else `hs` names is passed over
    /// and not counted, so an empty answer means the command has nothing to change.
    pub(in crate::cmd) fn split_dimensions(s: &Session, hs: Vec<Handle>) -> Result<(Vec<Handle>, LeftOut)> {
        Self::split_kind(s, hs, |k| matches!(k, EntityKind::Dimension(_)))
    }

    /// [`LeftOut::split_dimensions`] for a command that changes leaders too: they have a dimension
    /// style and overrides of their own, as dimensions do.
    pub(in crate::cmd) fn split_dimensions_and_leaders(s: &Session, hs: Vec<Handle>) -> Result<(Vec<Handle>, LeftOut)> {
        Self::split_kind(s, hs, |k| matches!(k, EntityKind::Dimension(_) | EntityKind::Leader(_)))
    }

    /// [`LeftOut::split_dimensions`] for a command that changes images only (IMAGEADJUST).
    pub(in crate::cmd) fn split_images(s: &Session, hs: Vec<Handle>) -> Result<(Vec<Handle>, LeftOut)> {
        Self::split_kind(s, hs, |k| matches!(k, EntityKind::Image(_)))
    }

    fn split_kind(s: &Session, hs: Vec<Handle>, takes: impl Fn(&EntityKind) -> bool) -> Result<(Vec<Handle>, LeftOut)> {
        let d = s.doc()?;
        let working = working_set(d);
        let mut out = LeftOut::default();
        let free = hs.into_iter().filter(|h| d.entity(*h).is_some_and(|e| takes(&e.kind) && !out.leaves(d, working.as_ref(), *h, e))).collect();
        Ok((free, out))
    }

    /// For a command that edits the one object `h`: the refusal when it can't be edited, saying
    /// which of the two reasons holds.
    pub(in crate::cmd) fn refuse(s: &Session, h: Handle) -> Result<()> {
        let d = s.doc()?;
        let mut out = LeftOut::default();
        if !d.entity(h).is_some_and(|e| out.leaves(d, working_set(d).as_ref(), h, e)) {
            return Ok(());
        }
        let why = if out.outside > 0 { "The object is not in the working set." } else { "The object is on a locked layer." };
        Err(crate::EngineError::Other(why.into()))
    }

    /// Counts `e` when it can't be edited; whether it was counted.
    fn leaves(&mut self, d: &Drawing, working: Option<&std::collections::HashSet<Handle>>, h: Handle, e: &Entity) -> bool {
        if working.is_some_and(|w| !w.contains(&h)) {
            self.outside += 1;
        } else if d.layer(&e.common.layer).is_some_and(|l| l.locked) {
            self.locked += 1;
        } else {
            return false;
        }
        true
    }

    /// `{changed, locked, ignored}`, and a message saying how many were left out when any were.
    fn result(&self, changed: usize, ignored: &[&str]) -> Value {
        let mut r = json!({ "changed": changed, "ignored": ignored });
        self.add_to(&mut r, changed);
        r
    }

    /// Adds `locked` (how many objects were left out) to the result `r` of a command that changed
    /// `changed` objects, and a `message` saying so when any were: after the command's own
    /// message, when `r` has one.
    pub(in crate::cmd) fn add_to(&self, r: &mut Value, changed: usize) {
        let note = self.note(changed);
        let Some(o) = r.as_object_mut() else { return };
        o.insert("locked".into(), json!(self.locked + self.outside));
        if let Some(note) = note {
            let said = o.get("message").and_then(Value::as_str).map(str::to_string);
            o.insert("message".into(), json!(said.into_iter().chain([note]).collect::<Vec<_>>().join(" ")));
        }
    }

    /// What to say about the objects left out by a command that changed `changed` objects; nothing
    /// when none were.
    pub(in crate::cmd) fn note(&self, changed: usize) -> Option<String> {
        let mut notes = Vec::new();
        match self.locked {
            0 => {}
            1 => notes.push("1 object was on a locked layer.".to_string()),
            n => notes.push(format!("{n} objects were on a locked layer.")),
        }
        match self.outside {
            0 => {}
            1 => notes.push("1 object was not in the working set.".to_string()),
            n => notes.push(format!("{n} objects were not in the working set.")),
        }
        if changed == 0 && !notes.is_empty() {
            notes.push("Nothing was changed.".to_string());
        }
        (!notes.is_empty()).then(|| notes.join(" "))
    }
}

/// The working set while a reference is edited in place, once: `RefEdit::is_working` searches a
/// list.
fn working_set(d: &Drawing) -> Option<std::collections::HashSet<Handle>> {
    d.refedit.as_ref().map(|r| r.items.iter().map(|i| i.copy).collect())
}

pub(super) fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    if hs.is_empty() {
        return Err(bad("properties.set", "nothing selected"));
    }
    // Every check reads the drawing first: a refused call leaves no empty undo step.
    let d = s.doc()?;
    // `scale` is a viewport's only when the call names viewports alone, the selection
    // `properties.describe` gives the row: beside any other object, even one left out below,
    // it keeps the meaning it has for an insert or a hatch.
    let viewports_only = hs.iter().all(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Viewport(_))));
    let (hs, left_out) = LeftOut::split(s, hs)?;
    let color = p.get("color").map(|c| parse_color(c).ok_or_else(|| bad("properties.set", "bad colour"))).transpose()?;
    let transparency = p
        .get("transparency")
        .map(|v| parse_transparency(v).ok_or_else(|| bad("properties.set", "transparency must be ByLayer, ByBlock or a percentage from 0 to 90")))
        .transpose()?;
    let thickness = p
        .get("thickness")
        .map(|v| v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad("properties.set", "thickness must be a finite number")))
        .transpose()?;
    let lineweight =
        p.get("lineweight").map(|v| crate::cmd::layer::parse_lw(v).ok_or_else(|| bad("properties.set", "bad lineweight"))).transpose()?;
    // An explicit object linetype must be ByLayer, ByBlock or a loaded definition (as `linetype current` requires).
    let linetype = str_param(p, "linetype")
        .map(|n| {
            if n.eq_ignore_ascii_case("ByLayer") || n.eq_ignore_ascii_case("ByBlock") {
                Ok(n.to_string())
            } else {
                d.linetype(n).map(|t| t.name.clone()).ok_or_else(|| bad("properties.set", format!("linetype `{n}` is not loaded")))
            }
        })
        .transpose()?;
    let dim_style = str_param(p, "dimStyle")
        .map(|n| d.dim_style(n).map(|st| st.name.clone()).ok_or_else(|| bad("properties.set", format!("dimension style `{n}` not found"))))
        .transpose()?;
    let text_style = str_param(p, "style")
        .map(|n| d.text_style(n).map(|st| st.name.clone()).ok_or_else(|| bad("properties.set", format!("text style `{n}` not found"))))
        .transpose()?;
    let tag = str_param(p, "tag")
        .map(|t| {
            let t = t.trim();
            if !crate::cmd::blocks::valid_tag(t) {
                Err(bad("properties.set", "an attribute tag must not be empty or contain spaces (or tabs)"))
            } else {
                Ok(t.to_ascii_uppercase())
            }
        })
        .transpose()?;
    let dim_vars = DimVars::new(d, p)?;
    // xdata is checked before anything changes (`ensure_layer` below adds a layer the drawing
    // keeps even when the command then fails): no object may end up with more xdata than a
    // file holds for one.
    let xd = p.get("xdata").filter(|v| !v.is_null()).map(super::xdata::xdata_from_json).transpose().map_err(|m| bad("properties.set", m))?;
    let link = p.get("hyperlink").filter(|v| !v.is_null()).map(LinkEdit::from_json).transpose().map_err(|m| bad("properties.set", m))?;
    if let Some(changes) = &xd {
        // One lookup of the layers' names for every object: none is made until all are checked.
        let mut keys = crate::cmd::layer::LayerKeys::default();
        for h in &hs {
            let Some(e) = d.entity(*h) else { continue };
            // A dimension's `ACAD` run is written from its overrides (textHeight, arrowSize…) and
            // read back into them: raw groups under that name would be lost on save.
            if let Some((app, _)) = changes.iter().find(|(app, _)| cadcraft_doc::is_model_xdata_app(app, &e.kind)) {
                return Err(bad(
                    "properties.set",
                    format!(
                        "{}: xdata application {app} of a {} is written from its own properties and can't be set as raw data",
                        h.hex(),
                        e.kind.dxf_name()
                    ),
                ));
            }
            // The position lock is a picture's own xdata; only the lock command changes it.
            // A call that gives the same lock data back is an ordinary rewrite and stays allowed.
            if crate::image_lock::xdata_changes_lock(e, changes.iter().map(|(app, groups)| (app.as_str(), groups.as_deref()))) {
                return Err(bad(
                    "properties.set",
                    format!("{}: the image position is locked; change it only with IMAGEPOSITIONLOCK, not through xdata", h.hex()),
                ));
            }
            // On a leader that holds for the DSTYLE list of its `ACAD` run (its overrides); the
            // rest of the run is kept raw and may be set.
            if let Some((app, _)) =
                changes.iter().find(|(app, groups)| cadcraft_doc::is_model_xdata(app, groups.as_deref().unwrap_or_default(), &e.kind))
            {
                return Err(bad(
                    "properties.set",
                    format!(
                        "{}: the DSTYLE list in xdata application {app} of a {} holds its dimension-style overrides, written from its own properties, and can't be set as raw data",
                        h.hex(),
                        e.kind.dxf_name()
                    ),
                ));
            }
            let mut after = e.common.xdata.clone();
            super::xdata::apply(&mut after, changes);
            if crate::cmd::hatch::changes_record(e, &after) {
                return Err(bad(
                    "properties.set",
                    format!("{}: the frozen layers a hatch is traced without are kept by CADCraft and can't be set as raw data", h.hex()),
                ));
            }
            // The link is in the xdata too: what counts is the size with both changes made.
            if let Some(link) = &link {
                link.apply(&mut after).map_err(|m| bad("properties.set", format!("{}: {m}", h.hex())))?;
            }
            if after.len() > cadcraft_doc::MAX_XDATA_GROUPS {
                return Err(bad("properties.set", format!("{}: xdata would exceed {} groups", h.hex(), cadcraft_doc::MAX_XDATA_GROUPS)));
            }
            if let Some(name) = crate::cmd::unusable_xdata_layer(d, &mut keys, &after, &e.common.xdata) {
                let why = match d.layers.colliding(name) {
                    Some(other) => format!("but layer \"{}\" already exists", other.name),
                    None => "which is not a layer name".to_string(),
                };
                return Err(bad("properties.set", format!("{}: xdata group 1003 names \"{name}\", {why}", h.hex())));
            }
        }
    } else if let Some(link) = &link {
        for h in &hs {
            let Some(e) = d.entity(*h) else { continue };
            link.apply(&mut e.common.xdata.clone()).map_err(|m| bad("properties.set", format!("{}: {m}", h.hex())))?;
        }
    }
    // A multileader's landing length; zero is no landing (#3134).
    if let Some(v) = p.get("dogleg").filter(|v| !v.is_null())
        && !v.as_f64().is_some_and(|x| x.is_finite() && x >= 0.0)
    {
        return Err(bad("properties.set", "`dogleg` must be zero or a positive number"));
    }
    // A viewport scale goes to every viewport of the call or to none: a locked one keeps its
    // scale, as `viewport.set` has it, unless the call unlocks it, and one that `mspace` can't
    // enter, or whose view at that scale it can't enter or whose scale would then be none to
    // show, can't take it. A call that asks only for a scale that is none is refused: it would
    // change nothing and still take an undo step. With another key, the key is reported as
    // ignored.
    let viewports: Vec<(Handle, &Viewport)> = hs
        .iter()
        .filter_map(|h| match d.entity(*h).map(|e| &e.kind) {
            Some(EntityKind::Viewport(v)) if viewports_only && !v.is_sheet() => Some((*h, v)),
            _ => None,
        })
        .collect();
    let only_scale = p.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "handles" | "handle" | "scale")));
    let viewport_scale = match p.get("scale").filter(|v| !v.is_null() && !viewports.is_empty()) {
        Some(v) => match parse_scale(v) {
            None if only_scale => return Err(bad("properties.set", "a viewport scale is a positive number or a ratio such as 1:50")),
            scale => scale,
        },
        None => None,
    };
    if let Some(scale) = viewport_scale {
        let unlocks = p.get("locked").and_then(Value::as_bool) == Some(false);
        for (h, v) in &viewports {
            if v.locked && !unlocks {
                return Err(bad("properties.set", format!("viewport {} is locked", h.hex())));
            }
            let taken = |vh: f64| vh > MIN_VIEW && (v.height / vh).is_normal();
            if v.height <= MIN_VIEW || !view_height_at(v, scale).is_some_and(taken) {
                return Err(bad("properties.set", format!("viewport {} can't show the model at that scale", h.hex())));
            }
        }
    }
    let hatch_lines = str_param(p, "pattern").and_then(|n| crate::cmd::hatch::drawing_lines(d, n.trim()));
    // A pattern must be one each hatch can take, as HATCHEDIT refuses others.
    if let Some(v) = str_param(p, "pattern").filter(|v| !v.trim().is_empty())
        && hatch_lines.is_none()
        && hs.iter().any(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(x)) if !crate::cmd::hatch::takes_pattern(x, v)))
    {
        return Err(bad("properties.set", format!("unknown pattern {}", v.trim().to_ascii_uppercase())));
    }
    if hs.is_empty() {
        // Every object was left out: the drawing stays as it was, with no undo step.
        return Ok(left_out.result(0, &[]));
    }
    let prep = Prepared::new(d, p, &hs);
    let anno_scale = d.current_anno_scale();
    let c = Call {
        hatch_lines,
        p,
        color,
        transparency,
        thickness,
        lineweight,
        linetype,
        dim_style,
        text_style,
        tag,
        dim_vars,
        prep,
        anno_scale,
        viewport_scale,
    };
    // A failed call changes nothing (a command's error doesn't undo what it did), so the drawing
    // is taken for writing, and the layer made, only after every check.
    if let Some(l) = str_param(p, "layer") {
        let d = s.doc()?;
        if let Some(other) = d.layers.colliding(l).filter(|_| d.layer(l).is_none()) {
            return Err(bad("properties.set", format!("layer `{}` already exists", other.name)));
        }
    }
    let before = s.state()?.doc.clone();
    let d = s.doc_mut()?;
    if let Some(l) = str_param(p, "layer") {
        d.ensure_layer(l);
    }
    // What the objects carried before, which keeps its spelling.
    let had: Vec<cadcraft_doc::RawTag> = match &xd {
        Some(_) => hs.iter().filter_map(|h| d.entity(*h)).flat_map(|e| e.common.xdata.iter().filter(|t| t.code == 1003).cloned()).collect(),
        None => Vec::new(),
    };
    let mut used = Used::new();
    // An object counts as changed when it took one of the keys: one that took none (a key no
    // object of its kind has, or an unusable value) is not reported as changed (#3729).
    let mut changed = 0;
    // Whether anything but the link an object has already was given to it.
    let mut wrote = false;
    for h in &hs {
        let h = *h;
        let mut taken = Used::new();
        let took = &mut taken;
        d.modify_entity(h, |e| {
            common(e, &c, took);
            match &mut e.kind {
                EntityKind::Line(l) => line(l, &c, took),
                EntityKind::Circle(ci) => circle(ci, &c, took),
                EntityKind::Arc(a) => arc(a, &c, took),
                EntityKind::Text(t) => {
                    text(t, &c, h, took);
                    text_position(t, &c, took);
                }
                EntityKind::AttDef(a) => attdef(a, &c, h, took),
                EntityKind::MText(t) => mtext(t, &c, took),
                EntityKind::ArcText(t) => took.extend(set_arc_text(t, p, c.text_style.as_deref())),
                EntityKind::MLeader(m) => mleader(m, &c, h, took),
                EntityKind::LwPolyline(pl) => {
                    if let Some(x) = c.num("width").filter(|x| *x >= 0.0) {
                        pl.const_width = x;
                        took.insert("width");
                    }
                    if let Some(closed) = p.get("closed").and_then(Value::as_bool) {
                        pl.closed = closed;
                        took.insert("closed");
                    }
                }
                EntityKind::Polyline3d(pl) => polyline3d(pl, &c, took),
                EntityKind::Insert(i) => insert(i, &c, h, took),
                EntityKind::Dimension(dm) => dimension(dm, &c, h, took),
                EntityKind::Leader(l) => leader(l, &c, took),
                EntityKind::Hatch(ha) => hatch(ha, &c, took),
                EntityKind::Viewport(v) => viewport(v, &c, took),
                EntityKind::Image(i) => image(i, &c, took),
                _ => {}
            }
            if took.contains("pattern") {
                crate::cmd::hatch::end_left_mark(e);
            }
            if let Some(changes) = &xd {
                super::xdata::apply(&mut e.common.xdata, changes);
                took.insert("xdata");
            }
            wrote |= !took.is_empty();
            // Checked above: it doesn't fail here.
            let linked = link.as_ref().and_then(|link| link.apply(&mut e.common.xdata).ok()).unwrap_or(Took::Nothing);
            if linked != Took::Nothing {
                took.insert("hyperlink");
            }
            wrote |= linked == Took::Changed;
        })?;
        changed += usize::from(!taken.is_empty());
        used.extend(taken);
    }
    if !wrote {
        // No object took a key (nor `layer`, so none was made), or only the link it has already: the
        // drawing is as it was, and stays the same one, or the call would leave an empty undo step
        // and empty Redo (#4991).
        s.state_mut()?.doc = before;
    } else {
        // What the call leaves on the objects (an application given twice, or given and removed,
        // in other letters leaves only the last), not every group it listed.
        let mut given = Vec::new();
        if let Some(changes) = &xd {
            super::xdata::apply(&mut given, changes);
        }
        crate::cmd::ensure_xdata_layers(d, &given, &had);
    }
    let ignored: Vec<&str> = p
        .as_object()
        .map(|o| o.keys().map(String::as_str).filter(|k| !matches!(*k, "handles" | "handle") && !used.contains(k)).collect())
        .unwrap_or_default();
    Ok(left_out.result(changed, &ignored))
}

/// A layout viewport's lock and scale (paper units per model unit, or a ratio such as "1:50").
/// The sheet's own viewport has neither.
fn viewport(v: &mut Viewport, c: &Call<'_>, used: &mut Used<'_>) {
    if v.is_sheet() {
        return;
    }
    if let Some(locked) = c.p.get("locked").and_then(Value::as_bool) {
        v.locked = locked;
        used.insert("locked");
    }
    if let Some(vh) = c.viewport_scale.and_then(|scale| view_height_at(v, scale)) {
        v.view_height = vh;
        used.insert("scale");
    }
}

/// A 3D polyline's closing side, and the coordinates of its vertex number `vertex`, counted from 0
/// as `vertexedit` counts them (#4005). A coordinate not given stays exactly as it is stored.
fn polyline3d(pl: &mut Polyline3d, c: &Call<'_>, used: &mut Used<'_>) {
    if let Some(closed) = c.p.get("closed").and_then(Value::as_bool) {
        pl.closed = closed;
        used.insert("closed");
    }
    let index = c.p.get("vertex").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let Some(v) = index.and_then(|i| pl.points.get_mut(i)) else { return };
    for (key, at) in [("vertexX", &mut v.x), ("vertexY", &mut v.y), ("vertexZ", &mut v.z)] {
        if let Some(x) = c.num(key) {
            *at = x;
            used.insert(key);
            used.insert("vertex");
        }
    }
}

/// Extents centre of a multileader's block reference, preferring its block geometry alone (as
/// `mleader_content::apply` centres it) and falling back to the full bounds when geometry is empty.
fn mleader_block_center(d: &Drawing, b: &Insert) -> Option<Vec2> {
    let center_of = |ins: Insert| {
        let probe = Entity { handle: Handle(0), common: Default::default(), kind: EntityKind::Insert(ins) };
        let bounds = cadcraft_doc::entity_bounds(d, &probe, 0);
        (!bounds.is_empty()).then(|| bounds.center()).filter(|c| c.is_finite())
    };
    if !b.attribs.is_empty() { center_of(Insert { attribs: Vec::new(), ..b.clone() }).or_else(|| center_of(b.clone())) } else { center_of(b.clone()) }
}

/// X coordinate of the block's attachment anchor: its extents centre or its insertion point,
/// whichever sits closer to a landing end (the attachment mode is not stored on the multileader).
fn mleader_block_anchor_x(d: &Drawing, m: &cadcraft_doc::MLeader, b: &Insert) -> f64 {
    let ins = b.insert.xy();
    let Some(ctr) = mleader_block_center(d, b) else {
        return ins.x;
    };
    let land = m.landing.xy();
    let pos = land + Vec2::new(m.dogleg, 0.0);
    let neg = land + Vec2::new(-m.dogleg, 0.0);
    let end_dist = |pt: Vec2| pt.dist(pos).min(pt.dist(neg));
    let d_ins = end_dist(ins);
    let d_ctr = end_dist(ctr);
    if d_ctr + 1e-9 < d_ins {
        return ctr.x;
    }
    if d_ins + 1e-9 < d_ctr {
        return ins.x;
    }
    // Tie (e.g. a symmetric block, or one whose insertion point and centre land on opposite
    // dogleg ends): prefer whichever sits closer to the leader-inferred landing end.
    let leader_end = if m.leaders.first().and_then(|l| l.first()).is_some_and(|a| a.x > land.x) { neg } else { pos };
    if ctr.dist(leader_end) + 1e-9 < ins.dist(leader_end) { ctr.x } else { ins.x }
}

/// Side the multileader's landing runs toward (`+1.0` or `-1.0`): the side of the landing that
/// `content_x` lies on, falling back to the leader direction when it sits on the landing. For text
/// this is the side `draw_mleader` draws; for a block the caller passes its attachment anchor X,
/// which can differ from the insertion X `draw_mleader` uses.
fn dogleg_dir(m: &cadcraft_doc::MLeader, content_x: f64) -> f64 {
    let dx = content_x - m.landing.x;
    let left = dx < -1e-12 || (dx <= 1e-12 && m.leaders.first().and_then(|l| l.first()).is_some_and(|a| a.x > m.landing.x));
    if left { -1.0 } else { 1.0 }
}

/// A multileader's landing (dogleg) length and arrowhead size (#3134), zero for none, and its
/// text: its contents (#1081), style and height.
fn mleader<'c>(m: &mut cadcraft_doc::MLeader, c: &'c Call<'_>, h: Handle, used: &mut Used<'c>) {
    // The attached text and block move with the landing's end. A length whose move would overflow
    // is not applied, so it is reported as ignored rather than leaving the content behind.
    // A stored length that is not finite gives no delta to move by: the content stays put.
    if let Some(x) = c.num("dogleg").filter(|x| *x >= 0.0) {
        let delta = x - m.dogleg;
        let moves = delta.is_finite() && delta != 0.0;
        let text_x = m.text.as_ref().filter(|_| moves).map(|t| t.insert.x + delta * dogleg_dir(m, t.insert.x));
        let block_shift = m.block.as_ref().filter(|_| moves && !m.leaders.is_empty()).map(|b| {
            let anchor_x = c.prep.mleader_block_x.get(&h).copied().unwrap_or(b.insert.x);
            (b.insert.x, delta * dogleg_dir(m, anchor_x))
        });
        if text_x.is_none_or(f64::is_finite) && block_shift.is_none_or(|(bx, shift)| (bx + shift).is_finite()) {
            if let (Some(t), Some(tx)) = (&mut m.text, text_x) {
                t.insert.x = tx;
            }
            if let (Some(b), Some((_, shift))) = (&mut m.block, block_shift) {
                let mut k = EntityKind::Insert(b.clone());
                k.transform(&cadcraft_geom::Mat3::translate(Vec2::new(shift, 0.0)));
                if let EntityKind::Insert(nb) = k {
                    *b = nb;
                }
            }
            m.dogleg = x;
            used.insert("dogleg");
        }
    }
    if let Some(x) = c.num("arrowSize").filter(|x| *x >= 0.0) {
        m.arrow_size = x;
        used.insert("arrowSize");
    }
    let Some(t) = &mut m.text else { return };
    if let Some(v) = str_param(c.p, "text") {
        t.contents = v.replace('\n', "\\P");
        used.insert("text");
    }
    if let Some(st) = &c.text_style {
        t.style.clone_from(st);
        used.insert("style");
    }
    if let Some(x) = c.num("height").filter(|x| *x > 0.0) {
        t.height = x;
        used.insert("height");
    }
}

/// The properties every object has: annotative, layer, color, linetype, lineweight, linetype
/// scale, transparency, thickness and visibility.
fn common<'c>(e: &mut Entity, c: &'c Call<'_>, used: &mut Used<'c>) {
    let p = c.p;
    // Annotative: Yes supports the current annotation scale; No drops every scale.
    if let Some(a) = p.get("annotative").and_then(Value::as_bool)
        && cadcraft_doc::can_be_annotative(&e.kind)
    {
        cadcraft_doc::set_annotative(e, a, &c.anno_scale);
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = None;
        }
        used.insert("annotative");
    }
    if let Some(l) = str_param(p, "layer") {
        e.common.layer = l.to_string();
        used.insert("layer");
    }
    if let Some(color) = c.color {
        e.common.color = color;
        used.insert("color");
    }
    if let Some(lt) = &c.linetype {
        e.common.linetype.clone_from(lt);
        used.insert("linetype");
    }
    if let Some(w) = c.lineweight {
        e.common.lineweight = w;
        used.insert("lineweight");
    }
    if let Some(x) = p.get("ltscale").and_then(Value::as_f64).filter(|x| *x > 0.0 && x.is_finite()) {
        e.common.ltscale = x;
        used.insert("ltscale");
    }
    if let Some(t) = c.transparency {
        e.common.transparency = t;
        used.insert("transparency");
    }
    if let Some(th) = c.thickness {
        e.common.thickness = th;
        used.insert("thickness");
    }
    if let Some(v) = p.get("visible").and_then(Value::as_bool) {
        e.common.visible = v;
        used.insert("visible");
    }
}

fn line(l: &mut Line, c: &Call<'_>, used: &mut Used<'_>) {
    if let Some(v) = c.p.get("start")
        && set_xy(&mut l.a, v)
    {
        used.insert("start");
    }
    if let Some(v) = c.p.get("end")
        && set_xy(&mut l.b, v)
    {
        used.insert("end");
    }
    // Length / angle keep the start point and move the end point. The length is the 3D one and
    // keeps the line's slope (#4505); the angle turns the line in plan.
    let (a, b) = (l.a.xy(), l.b.xy());
    let (run, rise, full) = (a.dist(b), l.b.z - l.a.z, (l.b - l.a).len());
    // A slope can't be scaled when its length is past the largest number, or so small that it is
    // stored rounded.
    let length = c.num("length").filter(|x| *x > 0.0 && *x < 1e15 && (rise == 0.0 || full.is_normal()));
    // `d * x / full`, in the order that neither overflows nor drops a tiny `d` on the way.
    let scaled = |d: f64, x: f64| if x >= 1.0 && (d * x).is_finite() { d * x / full } else { d / full * x };
    let (len, z) = match length {
        Some(x) if rise != 0.0 => (scaled(run, x), l.a.z + scaled(rise, x)),
        _ => (length.unwrap_or(run), l.b.z),
    };
    let ang = c.num("angle").map(f64::to_radians).unwrap_or_else(|| a.angle_to(b));
    if length.is_some() || c.num("angle").is_some() {
        let e = Vec2::polar(a, len, ang).to3(z);
        if e.is_finite() {
            l.b = e;
            if length.is_some() {
                used.insert("length");
            }
            if c.num("angle").is_some() {
                used.insert("angle");
            }
        }
    }
}

fn circle(ci: &mut Circle, c: &Call<'_>, used: &mut Used<'_>) {
    if let Some(v) = c.p.get("center")
        && set_xy(&mut ci.center, v)
    {
        used.insert("center");
    }
    if let Some(r) = c.num("radius").filter(|r| *r > 0.0) {
        ci.radius = r;
        used.insert("radius");
    }
    if let Some(dm) = c.num("diameter").filter(|r| *r > 0.0) {
        ci.radius = dm / 2.0;
        used.insert("diameter");
    }
    if let Some(cf) = c.num("circumference").filter(|x| *x > 0.0) {
        ci.radius = cf / cadcraft_geom::TAU;
        used.insert("circumference");
    }
    if let Some(a) = c.num("area").filter(|x| *x > 0.0) {
        ci.radius = (a / cadcraft_geom::PI).sqrt();
        used.insert("area");
    }
}

fn arc(a: &mut Arc, c: &Call<'_>, used: &mut Used<'_>) {
    if let Some(v) = c.p.get("center")
        && set_xy(&mut a.center, v)
    {
        used.insert("center");
    }
    if let Some(r) = c.num("radius").filter(|r| *r > 0.0) {
        a.radius = r;
        used.insert("radius");
    }
    if let Some(x) = c.num("startAngle") {
        a.start = cadcraft_geom::norm_angle(x.to_radians());
        used.insert("startAngle");
    }
    if let Some(x) = c.num("endAngle") {
        a.end = cadcraft_geom::norm_angle(x.to_radians());
        used.insert("endAngle");
    }
}

/// What a text along an arc says, how it looks, how it runs along its arc, and the arc.
/// The settings are those of `p`; `style` is its text style as the drawing spells it. The keys taken.
pub(in crate::cmd) fn set_arc_text(t: &mut ArcText, p: &Value, style: Option<&str>) -> Vec<&'static str> {
    let num = |k: &str| finite(p, k);
    let mut used = Vec::new();
    if let Some(v) = str_param(p, "text") {
        t.value = v.to_string();
        used.push("text");
    }
    if let Some(style) = style {
        t.set_style(style);
        used.push("style");
    }
    // After the style, so a call can give both.
    if let Some(font) = str_param(p, "font") {
        t.set_font(font);
        used.push("font");
    }
    if str_param(p, "bigFont").is_some_and(|font| t.set_big_font(font)) {
        used.push("bigFont");
    }
    if let Some(align) = str_param(p, "justify").and_then(|v| serde_json::from_value(json!(v.to_ascii_lowercase())).ok()) {
        t.align = align;
        used.push("justify");
    }
    for (key, on, first, second) in [("side", &mut t.concave, "convex", "concave"), ("direction", &mut t.inward, "outward", "inward")] {
        if let Some(v) = str_param(p, key).filter(|v| v.eq_ignore_ascii_case(first) || v.eq_ignore_ascii_case(second)) {
            *on = v.eq_ignore_ascii_case(second);
            used.push(key);
        }
    }
    for (key, on) in [("reversed", &mut t.reversed), ("bold", &mut t.bold), ("italic", &mut t.italic), ("underline", &mut t.underline)] {
        if let Some(v) = p.get(key).and_then(Value::as_bool) {
            *on = v;
            used.push(key);
        }
    }
    for (key, size) in [("height", &mut t.height), ("widthFactor", &mut t.width_factor), ("radius", &mut t.radius)] {
        if let Some(x) = num(key).filter(|x| *x > 0.0) {
            *size = x;
            used.push(key);
        }
    }
    for (key, to) in [
        ("letterSpacing", &mut t.spacing),
        ("arcOffset", &mut t.offset),
        ("leftOffset", &mut t.left_offset),
        ("rightOffset", &mut t.right_offset),
        ("centerX", &mut t.center.x),
        ("centerY", &mut t.center.y),
        ("centerZ", &mut t.center.z),
    ] {
        if let Some(x) = num(key) {
            *to = x;
            used.push(key);
        }
    }
    if let Some(v) = p.get("center")
        && set_xy(&mut t.center, v)
    {
        used.push("center");
    }
    for (key, angle) in [("startAngle", &mut t.start), ("endAngle", &mut t.end)] {
        if let Some(x) = num(key) {
            *angle = cadcraft_geom::norm_angle(x.to_radians());
            used.push(key);
        }
    }
    used
}

/// TEXT's contents, style, size, angles and justification.
fn text(t: &mut Text, c: &Call<'_>, h: Handle, used: &mut Used<'_>) {
    let p = c.p;
    if let Some(v) = str_param(p, "text") {
        // set_value spends a justified text's insertion point to its alignment
        // point, the writer's signal to recompute the baseline on save. UCS
        // Object reads that spent state back as the computed baseline (in
        // cmd::ucs), so the spent point is left as it is.
        crate::cmd::blocks::attedit::set_value(t, v.to_string());
        used.insert("text");
    }
    if let Some(st) = &c.text_style {
        // Only an actual change spends the baseline (as set_value does): a
        // no-op edit keeps the stored point the writer would otherwise
        // recompute with a substituted font. Style names compare
        // case-insensitively (the table's "Standard" is an imported
        // text's "standard"); on a match the stored spelling stays.
        if !st.eq_ignore_ascii_case(&t.style) {
            t.style.clone_from(st);
            crate::cmd::blocks::attedit::spend_baseline(t);
        }
        used.insert("style");
    }
    if let Some(x) = c.num("height").filter(|x| *x > 0.0) {
        if x != t.height {
            t.height = x;
            crate::cmd::blocks::attedit::spend_baseline(t);
        }
        used.insert("height");
    }
    if let Some(x) = c.num("rotation") {
        t.rotation = x.to_radians();
        // Aligned and fit text run along their baseline's two ends: it turns too.
        if matches!(t.halign, HAlign::Aligned | HAlign::Fit)
            && let Some(end) = t.align_pt
        {
            let e = Vec2::polar(t.insert.xy(), t.insert.xy().dist(end.xy()), t.rotation);
            t.align_pt = Some(Vec3::new(e.x, e.y, end.z));
        }
        used.insert("rotation");
    }
    if let Some(x) = c.num("widthFactor").filter(|x| *x > 0.0) {
        if x != t.width_factor {
            t.width_factor = x;
            crate::cmd::blocks::attedit::spend_baseline(t);
        }
        used.insert("widthFactor");
    }
    if let Some(x) = c.num("oblique").filter(|x| x.abs() <= 85.0) {
        t.oblique = x.to_radians();
        used.insert("oblique");
    }
    if let Some(b) = p.get("backwards").and_then(Value::as_bool) {
        t.backwards = b;
        used.insert("backwards");
    }
    if let Some(b) = p.get("upsideDown").and_then(Value::as_bool) {
        t.upside_down = b;
        used.insert("upsideDown");
    }
    if let Some((ha, va)) = str_param(p, "justify").and_then(crate::cmd::draw::justify) {
        set_justify(t, ha, va, c.prep.ends.get(&h).copied());
        used.insert("justify");
    }
}

/// An attribute definition: its tag, prompt and modes, and its text as TEXT's (`text` is the
/// default value; aligned or fit, it spans the tag, which is what is drawn).
fn attdef(a: &mut Attrib, c: &Call<'_>, h: Handle, used: &mut Used<'_>) {
    if let Some(t) = &c.tag {
        a.tag.clone_from(t);
        used.insert("tag");
    }
    if let Some(v) = str_param(c.p, "prompt") {
        a.prompt = v.to_string();
        used.insert("prompt");
    }
    for (key, flag) in [
        ("invisible", &mut a.invisible),
        ("constant", &mut a.constant),
        ("verify", &mut a.modes.verify),
        ("preset", &mut a.modes.preset),
        ("lockPosition", &mut a.modes.lock_position),
    ] {
        if let Some(b) = c.p.get(key).and_then(Value::as_bool) {
            *flag = b;
            used.insert(key);
        }
    }
    text(&mut a.text, c, h, used);
    text_position(&mut a.text, c, used);
}

/// Where TEXT is: its position (the point it's placed by), and an aligned or fit text's second
/// point.
fn text_position(t: &mut Text, c: &Call<'_>, used: &mut Used<'_>) {
    // The position is the point the text is placed by: moving it moves the text.
    if let Some(to) = c.p.get("position").and_then(point_value) {
        shift(t, to - t.justify_point());
        used.insert("position");
    }
    let (x, y) = (c.num("positionX"), c.num("positionY"));
    if x.is_some() || y.is_some() {
        let at = t.justify_point();
        shift(t, Vec2::new(x.unwrap_or(at.x), y.unwrap_or(at.y)) - at);
        used.extend(["positionX", "positionY"].into_iter().filter(|k| c.num(k).is_some()));
    }
    if let Some(z) = c.num("positionZ") {
        t.insert.z = z;
        if let Some(a) = &mut t.align_pt {
            a.z = z;
        }
        used.insert("positionZ");
    }
    // Aligned and fit text: the second point alone (the text refits between them).
    if matches!(t.halign, HAlign::Aligned | HAlign::Fit)
        && let Some(a) = &mut t.align_pt
    {
        if let Some(x) = c.num("alignmentX") {
            a.x = x;
            used.insert("alignmentX");
        }
        if let Some(y) = c.num("alignmentY") {
            a.y = y;
            used.insert("alignmentY");
        }
    }
}

fn mtext(t: &mut MText, c: &Call<'_>, used: &mut Used<'_>) {
    let p = c.p;
    if let Some(v) = str_param(p, "text") {
        t.contents = v.replace('\n', "\\P");
        used.insert("text");
    }
    if let Some(st) = &c.text_style {
        t.style.clone_from(st);
        used.insert("style");
    }
    if let Some(x) = c.num("height").filter(|x| *x > 0.0) {
        t.height = x;
        used.insert("height");
    }
    if let Some(x) = c.num("width").filter(|x| *x >= 0.0) {
        t.width = x;
        used.insert("width");
    }
    if let Some(x) = c.num("rotation") {
        t.rotation = x.to_radians();
        used.insert("rotation");
    }
    // The attachment point stays where it is; the text moves around it.
    if let Some(n) = str_param(p, "justify").and_then(crate::cmd::mtext_opts::attach_code) {
        t.attach = n;
        used.insert("justify");
    }
    mtext_spacing(t, c, used);
    if let Some(to) = p.get("position").and_then(point_value) {
        t.insert.x = to.x;
        t.insert.y = to.y;
        used.insert("position");
    }
    for (k, slot) in [("positionX", &mut t.insert.x), ("positionY", &mut t.insert.y), ("positionZ", &mut t.insert.z)] {
        if let Some(v) = c.num(k) {
            *slot = v;
            used.insert(k);
        }
    }
}

/// MTEXT's line spacing: a factor, a distance, or its style.
fn mtext_spacing(t: &mut MText, c: &Call<'_>, used: &mut Used<'_>) {
    // MTEXT's Line spacing option takes factors from 0.25 to 4.
    let factor = |f: f64| f.is_finite() && (0.25 - 1e-9..=4.0 + 1e-9).contains(&f);
    if let Some(x) = c.num("lineSpacing").filter(|x| factor(*x)) {
        t.line_spacing = x;
        used.insert("lineSpacing");
    }
    if let Some(f) = c.num("lineSpacingDistance").map(|x| x / (t.height * LINE_PITCH)).filter(|f| factor(*f)) {
        t.line_spacing = f;
        used.insert("lineSpacingDistance");
    }
    // "atLeast", "At least", "exactly"…
    let spacing = str_param(c.p, "lineSpacingStyle").map(|v| v.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_ascii_lowercase());
    if let Some(exact) = match spacing.as_deref() {
        Some("atleast") => Some(false),
        Some("exactly") => Some(true),
        _ => None,
    } {
        t.line_spacing_exact = exact;
        used.insert("lineSpacingStyle");
    }
}

fn insert(i: &mut Insert, c: &Call<'_>, h: Handle, used: &mut Used<'_>) {
    if let Some(x) = c.num("rotation") {
        let turn = x.to_radians() - i.rotation;
        i.rotation = x.to_radians();
        // The attached text turns with the reference, around its insertion point (as ROTATE does).
        let base = i.insert.xy();
        for a in &mut i.attribs {
            let t = &mut a.text;
            for q in std::iter::once(&mut t.insert).chain(t.align_pt.as_mut()) {
                let r = q.xy().rotate_about(base, turn);
                q.x = r.x;
                q.y = r.y;
            }
            t.rotation = cadcraft_geom::norm_angle(t.rotation + turn);
            if let Some(ml) = &mut a.multiline {
                let r = ml.mtext.insert.xy().rotate_about(base, turn);
                ml.mtext.insert.x = r.x;
                ml.mtext.insert.y = r.y;
                ml.mtext.rotation = cadcraft_geom::norm_angle(ml.mtext.rotation + turn);
            }
        }
        used.insert("rotation");
    }
    if let Some(x) = c.num("scale").filter(|x| *x != 0.0) {
        // A new scale carries the attached attribute text with it, each axis by its own change. A
        // negative one turns the reference half way, as two negative axes do.
        if i.scale.x != 0.0 && i.scale.y != 0.0 {
            use cadcraft_geom::Mat3;
            let (at, even) = (i.insert.xy(), i.scale.x == i.scale.y && i.scale.x > 0.0);
            let placed = |sx, sy| Mat3::translate(at).then_before(Mat3::rotate(i.rotation)).then_before(Mat3::scale(sx, sy));
            let (old, new) = (placed(i.scale.x, i.scale.y), placed(x, x));
            // Where an attribute keeps its side of the insertion point: the X ratio. A reference
            // with two positive scales set negative turns half way with the rest of the block, and
            // so does the attribute; with a negative scale already it keeps its side, turned by nothing.
            let half_turn = x < 0.0 && i.scale.x > 0.0 && i.scale.y > 0.0;
            let by_x = Mat3::scale_about(at, if half_turn { x / i.scale.x } else { x.abs() / i.scale.x.abs() });
            let m = match old.inverse() {
                Some(back) if !even => new.then_before(back),
                // An even positive scale: the ratio, a half turn when the new one is negative.
                _ => Mat3::scale_about(at, x / i.scale.x),
            };
            let negative = i.scale.x < 0.0 || i.scale.y < 0.0;
            let defined = c.prep.attdef_poses.get(&h);
            for (n, a) in i.attribs.iter_mut().enumerate() {
                let mut k = EntityKind::Text(a.text.clone());
                let definition = defined.and_then(|r| r.get(n).copied()).unwrap_or(Definition::Missing);
                // Only a negative scale leaves an attribute turned as its definition is.
                let pose = match definition {
                    Definition::Placed(pose) if negative => Some(pose),
                    _ => None,
                };
                if let (EntityKind::Text(t), Some(pose)) = (&mut k, pose) {
                    // INSERT leaves the text of a mirrored reference facing as its definition does,
                    // and turning the reference later turns it. The reference has one angle for both,
                    // so the definition says how the text faced before it was turned.
                    let mut placed = EntityKind::Text(Text { rotation: pose.rotation, ..t.clone() });
                    placed.transform(&old);
                    if let EntityKind::Text(placed) = placed {
                        t.rotation = placed.rotation;
                    }
                }
                // Out of the old scales and into the new ones: the text of a mirrored reference
                // keeps reading forward, so its stretch isn't undone by one matrix for both.
                // Without the definition's say, or when MIRROR moved the attribute off it, the text
                // stays on its side of the point (with two positive scales, only then).
                let keep_side = match definition {
                    Definition::Moved => true,
                    Definition::Missing => negative,
                    Definition::Placed(_) => false,
                };
                let change = if keep_side { &by_x } else { &m };
                if !even && !keep_side && k.transform_back(&old) {
                    k.transform(&new);
                } else {
                    k.transform(change);
                }
                if let EntityKind::Text(t) = k {
                    a.text = t;
                }
                // A multiline attribute keeps its mean size. When the mirror is
                // removed, its direction and attachment follow the definition too.
                let turned = a.multiline.as_ref().map(|ml| ml.mtext.rotation);
                a.transform_multiline(change);
                if let (Some(ml), Some(rotation)) = (&mut a.multiline, turned) {
                    if let Some((angle, attach)) = pose.and_then(|p| p.multiline) {
                        ml.mtext.rotation = cadcraft_geom::norm_angle(angle + new.rotation());
                        ml.mtext.attach = attach;
                    } else {
                        // It keeps its direction, and turns half way as the reference does.
                        let turn = if half_turn { std::f64::consts::PI } else { 0.0 };
                        ml.mtext.rotation = cadcraft_geom::norm_angle(rotation + turn);
                    }
                }
            }
        }
        i.scale = Vec3::new(x, x, x);
        used.insert("scale");
    }
}

fn dimension<'c>(dm: &mut Dimension, c: &'c Call<'_>, h: Handle, used: &mut Used<'c>) {
    let p = c.p;
    let before = dm.clone();
    if let Some(v) = str_param(p, "textOverride") {
        dm.text = v.to_string();
        used.insert("textOverride");
    }
    if let Some(st) = &c.dim_style {
        dm.style.clone_from(st);
        used.insert("dimStyle");
    }
    // Overrides: clear first, then set (as DIMOVERRIDE does).
    if p.get("clearOverrides").and_then(Value::as_bool) == Some(true) {
        dm.overrides.clear();
        used.insert("clearOverrides");
    }
    if let Some(names) = p.get("clear").and_then(Value::as_array) {
        // Prefix and suffix rows reset DIMPOST (DIMAPOST), the variable they're halves of.
        let field = |n: &str| match n {
            "prefix" | "suffix" => Some("post"),
            "altPrefix" | "altSuffix" => Some("altPost"),
            n => DimStyle::field_name(n),
        };
        for f in names.iter().filter_map(Value::as_str).filter_map(field) {
            dm.overrides.retain(|k, _| DimStyle::field_name(k) != Some(f));
            if f == "textInside" {
                crate::cmd::annotate::forget_text_inside(dm);
            }
            // Taken only when it names a variable, or the call would be an empty undo step (#5502).
            used.insert("clear");
        }
    }
    for (f, v) in &c.dim_vars.fields {
        set_override(dm, f, v.clone());
    }
    used.extend(c.dim_vars.keys.iter().map(String::as_str));
    if let Some(x) = c.num("textRotation") {
        dm.text_rotation = x.to_radians();
        used.insert("textRotation");
    }
    let (x, y) = (c.num("textPositionX"), c.num("textPositionY"));
    if x.is_some() || y.is_some() {
        let at = c.prep.text_pos.get(&h).copied().unwrap_or_else(|| dm.text_mid.xy());
        dm.text_mid.x = x.unwrap_or(at.x);
        dm.text_mid.y = y.unwrap_or(at.y);
        dm.user_text_pos = true;
        used.extend(["textPositionX", "textPositionY"].into_iter().filter(|k| c.num(k).is_some()));
    }
    dimension_posts(dm, c, used);
    // The geometry block read from a file no longer matches: draw and save it anew.
    if *dm != before {
        dm.block = None;
    }
}

/// A leader's arrowhead, on or off, and its size as an override of the leader's dimension style.
fn leader<'c>(l: &mut Leader, c: &'c Call<'_>, used: &mut Used<'c>) {
    if let Some(arrow) = c.p.get("arrow").and_then(Value::as_bool) {
        l.arrow = arrow;
        used.insert("arrow");
    }
    // Overrides: clear first, then set, as on a dimension.
    if c.p.get("clearOverrides").and_then(Value::as_bool) == Some(true) {
        l.overrides.clear();
        used.insert("clearOverrides");
    }
    // Taken only when it names a variable: an empty or unknown list leaves the leader as it was,
    // so the call makes no undo step and keeps Redo.
    if let Some(names) = c.p.get("clear").and_then(Value::as_array) {
        for f in names.iter().filter_map(Value::as_str).filter_map(DimStyle::field_name) {
            l.overrides.retain(|k, _| DimStyle::field_name(k) != Some(f));
            used.insert("clear");
        }
    }
    for ((field, v), key) in c.dim_vars.fields.iter().zip(&c.dim_vars.keys) {
        if *field == "arrowSize" {
            replace_override(&mut l.overrides, field, v.clone());
            used.insert(key);
        }
    }
}

/// A dimension's prefix and suffix edits, which go into the DIMPOST and DIMAPOST templates it
/// draws with after the call's other edits (its style, cleared and new overrides).
fn dimension_posts(dm: &mut Dimension, c: &Call<'_>, used: &mut Used<'_>) {
    let Some(styles) = &c.prep.posts else { return };
    let (post, alt) = styles.get(&dm.style.to_ascii_lowercase()).cloned().unwrap_or_default();
    let st = DimStyle { post, alt_post: alt, ..DimStyle::default() }.with_overrides(&dm.overrides);
    for (field, template, keys) in [("post", &st.post, ["prefix", "suffix"]), ("altPost", &st.alt_post, ["altPrefix", "altSuffix"])] {
        let (pre, suf) = (str_param(c.p, keys[0]), str_param(c.p, keys[1]));
        if pre.is_some() || suf.is_some() {
            let (pre0, suf0) = split_post(template);
            set_override(dm, field, json!(join_post(pre.unwrap_or(&pre0), suf.unwrap_or(&suf0))));
            used.extend(keys.into_iter().filter(|k| str_param(c.p, k).is_some()));
        }
    }
}

/// An image's brightness, contrast and fade, as IMAGEADJUST sets them.
fn image(i: &mut Image, c: &Call<'_>, used: &mut Used<'_>) {
    for (key, to) in [("brightness", &mut i.brightness), ("contrast", &mut i.contrast), ("fade", &mut i.fade)] {
        if let Some(v) = c.p.get(key).and_then(crate::cmd::image::adjust::percent) {
            *to = v;
            used.insert(key);
        }
    }
}

fn hatch(ha: &mut Hatch, c: &Call<'_>, used: &mut Used<'_>) {
    // HATCHEDIT's pattern edit (a blank name changes nothing, so it's ignored).
    if let Some(v) = str_param(c.p, "pattern")
        && crate::cmd::hatch::set_pattern(ha, v, c.hatch_lines.as_deref())
    {
        used.insert("pattern");
    }
    if let Some(x) = c.num("scale").filter(|x| *x > 0.0) {
        ha.scale = x;
        used.insert("scale");
    }
    if let Some(x) = c.num("angle") {
        ha.angle = x.to_radians();
        used.insert("angle");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hatch of a drawing, by handle.
    fn hatch_of(s: &Session, h: Handle) -> Hatch {
        match &s.doc().unwrap().entity(h).unwrap().kind {
            EntityKind::Hatch(ha) => ha.clone(),
            other => panic!("{h:?} is a {}", other.type_name()),
        }
    }

    #[test]
    fn a_sloped_lines_length_is_its_3d_length() {
        // From (1, 2, 3), `d` to the end; the values set; the end and the length after (#4505).
        let v = |p: [f64; 3]| cadcraft_geom::Vec3::new(p[0], p[1], p[2]);
        for (d, set, end, length) in [
            ([3.0, 0.0, 4.0], json!({}), [3.0, 0.0, 4.0], 5.0),
            ([3.0, 0.0, 4.0], json!({ "length": 10 }), [6.0, 0.0, 8.0], 10.0),
            ([2.0, 3.0, 6.0], json!({ "length": 3.5 }), [1.0, 1.5, 3.0], 3.5),
            ([3.0, 0.0, -4.0], json!({ "length": 10 }), [6.0, 0.0, -8.0], 10.0),
            // The angle turns the line in plan and leaves its length and slope.
            ([3.0, 0.0, 4.0], json!({ "angle": 90 }), [0.0, 3.0, 4.0], 5.0),
            ([3.0, 0.0, 4.0], json!({ "length": 10, "angle": 90 }), [0.0, 6.0, 8.0], 10.0),
            // A vertical line stays vertical.
            ([0.0, 0.0, 4.0], json!({ "length": 10 }), [0.0, 0.0, 10.0], 10.0),
            // A level line as before.
            ([3.0, 4.0, 0.0], json!({ "length": 10 }), [6.0, 8.0, 0.0], 10.0),
        ] {
            let mut s = Session::new();
            let start = v([1.0, 2.0, 3.0]);
            let h = s.add_entity(EntityKind::Line(Line { a: start, b: start + v(d) })).unwrap();
            let mut p = set.clone();
            p["handles"] = json!([h.hex()]);
            if set != json!({}) {
                s.execute("properties.set", &p).unwrap();
            }
            let got = s.execute("properties", &json!({ "handles": [h.hex()] })).unwrap()["objects"][0]["length"].as_f64().unwrap();
            assert!((got - length).abs() < 1e-9, "{d:?} {set}: length {got}");
            let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a line") };
            assert_eq!(l.a, start);
            assert!((l.b - start - v(end)).len() < 1e-9, "{d:?} {set}: {l:?}");
        }
    }

    #[test]
    fn a_slope_too_long_or_too_short_to_scale_keeps_its_ends() {
        for d in [1.5e308, 5e-324] {
            let mut s = Session::new();
            let (a, b) = (cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), cadcraft_geom::Vec3::new(d, 0.0, d));
            let h = s.add_entity(EntityKind::Line(Line { a, b })).unwrap();
            let r = s.execute("properties.set", &json!({ "handles": [h.hex()], "length": 10 })).unwrap();
            assert_eq!((&r["changed"], &r["ignored"]), (&json!(0), &json!(["length"])));
            let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a line") };
            assert_eq!((l.a, l.b), (a, b));
        }
    }

    #[test]
    fn an_extreme_slope_is_kept_when_its_length_is_set() {
        // The run and rise from the origin, the length set, and the run and rise after.
        for (d, length, end) in
            [([1e10, 5e-324], 1e14, [1e14, 4.9407e-320]), ([3e-300, 4e-300], 5e-10, [3e-10, 4e-10]), ([3e300, 4e300], 5e14, [3e14, 4e14])]
        {
            let mut s = Session::new();
            let (a, b) = (cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), cadcraft_geom::Vec3::new(d[0], 0.0, d[1]));
            let h = s.add_entity(EntityKind::Line(Line { a, b })).unwrap();
            s.execute("properties.set", &json!({ "handles": [h.hex()], "length": length })).unwrap();
            let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a line") };
            // 5e-324 is stored as 4.9407e-324, and what comes of it to about four digits.
            let near = |got: f64, want: f64| (got / want - 1.0).abs() < 1e-4;
            assert!(near(l.b.x, end[0]) && near(l.b.z, end[1]), "{d:?} to {length}: {l:?}");
        }
    }

    #[test]
    fn a_level_lines_length_and_angle_are_set_exactly() {
        let at = |x: f64, y: f64, z: f64| cadcraft_geom::Vec3::new(x, y, z);
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Line(Line { a: at(0.0, 0.0, 0.9), b: at(11.0, 0.0, 0.9) })).unwrap();
        s.execute("properties.set", &json!({ "handles": [h.hex()], "length": 15 })).unwrap();
        let end = |s: &Session| match &s.doc().unwrap().entity(h).unwrap().kind {
            EntityKind::Line(l) => l.b,
            k => panic!("not a line: {k:?}"),
        };
        assert_eq!(end(&s), at(15.0, 0.0, 0.9));
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Line(l) = &mut e.kind {
                    l.a.z = 0.2;
                }
            })
            .unwrap();
        // 0.2 + (0.9 - 0.2) is not 0.9: the angle leaves the end's Z alone.
        s.execute("properties.set", &json!({ "handles": [h.hex()], "angle": 0 })).unwrap();
        assert_eq!(end(&s), at(15.0, 0.0, 0.9));
    }

    #[test]
    fn setting_the_same_pattern_keeps_the_lines_the_hatch_carries() {
        // The loaded patterns are session-wide: HATCH.PATTERNS can clear them, and a drawing
        // reopened without its .pat file leaves the hatch's own families as the only copy.
        // Setting the name the hatch already carries must keep them (#1232).
        let mut s = Session::new();
        let kind = EntityKind::Hatch(
            serde_json::from_value(json!({
                "pattern": "MYGRID",
                "solid": false,
                "loops": [],
                "patternLines": [{"angle": 0.0, "origin": [0.0, 0.0], "delta": [0.0, 0.5], "dashes": []}],
            }))
            .unwrap(),
        );
        let h = s.add_entity(kind).unwrap();
        s.execute("properties.set", &json!({ "handles": [h.hex()], "pattern": "mygrid" })).unwrap();
        let ha = hatch_of(&s, h);
        assert_eq!(ha.pattern, "MYGRID");
        assert_eq!(ha.pattern_lines.len(), 1, "the definition the hatch carries was dropped");
        // A library pattern is drawn from the library: it has no lines of its own.
        s.execute("properties.set", &json!({ "handles": [h.hex()], "pattern": "ANSI31" })).unwrap();
        assert!(hatch_of(&s, h).pattern_lines.is_empty());
    }
}
