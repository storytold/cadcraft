use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::common::{Common, Lineweight};
use super::text::{MText, Text};
use super::{Color, Deserialize, EntityKind, Mat3, Serialize, Vec2, Vec3};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attrib {
    pub tag: String,
    pub text: Text,
    #[serde(default)]
    pub invisible: bool,
    #[serde(default)]
    pub constant: bool,
    #[serde(default)]
    pub prompt: String,
    /// An attribute's own properties; each one left unset follows the attribute definition.
    #[serde(default, skip_serializing_if = "AttribProps::is_empty")]
    pub props: AttribProps,
    /// A multiline attribute (DXF attribute type 2, or 4 for a definition): its text as
    /// multiline text. `text.value` holds the plain text, which value edits change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiline: Option<MultilineAttrib>,
    /// Its other modes: Verify, Preset and Lock position.
    #[serde(default, skip_serializing_if = "AttribModes::is_default")]
    pub modes: AttribModes,
}

/// An attribute's modes beyond invisible and constant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttribModes {
    /// Verify: the value is asked for twice when the block is inserted (DXF flag 4).
    #[serde(default)]
    pub verify: bool,
    /// Preset: the default value is used without asking (DXF flag 8).
    #[serde(default)]
    pub preset: bool,
    /// Lock position: the attribute can't be moved on its own within a reference (DXF group
    /// 280 after the flags). A reference's attributes take it from their definitions.
    #[serde(default)]
    pub lock_position: bool,
    /// Hidden with its definition: a dynamic block's visibility state that leaves the
    /// definition out hides the reference's attribute too (the attribute's own visibility, DXF
    /// group 60). Not a mode a definition has; Invisible is another thing (ATTDISP shows those).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Field length (DXF group 73 in the attribute's own subclass): not drawn, but kept for other
    /// programs that read it. 0 when not given. A definition passes it to its references' attributes.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub field_length: i16,
}

fn is_zero(n: &i16) -> bool {
    *n == 0
}

impl AttribModes {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    /// The modes of a reference's attribute made from a definition with these: AutoCAD keeps
    /// only Lock position there, and the field length is passed on as stored data.
    pub fn for_reference(self) -> Self {
        AttribModes { lock_position: self.lock_position, field_length: self.field_length, ..Self::default() }
    }
}

/// The multiline text of a multiline attribute.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultilineAttrib {
    pub mtext: MText,
    /// The plain text `mtext`'s contents read as: an attribute whose value differs was edited
    /// since, and its value replaces the contents.
    pub read_as: String,
    /// The attribute's single-line fields as read from a DXF file, kept to be written back while
    /// it is unchanged (#4174). Not part of the entity's JSON nor of its equality: they are how it
    /// was read, not what it is.
    #[serde(skip)]
    pub single_line: Option<Box<SingleLineAsRead>>,
}

impl PartialEq for MultilineAttrib {
    fn eq(&self, other: &Self) -> bool {
        self.mtext == other.mtext && self.read_as == other.read_as
    }
}

/// A multiline attribute's single-line fields as read: its string (group 1), which AutoCAD fills
/// with the first line as the text wraps, and the alignment point of its multiline part (the 11
/// after `71 2`), with the attribute's text and multiline text they were read with. They hold
/// while those are as read; after an edit or a move they are made again from the attribute.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleLineAsRead {
    pub line: String,
    pub align: Option<Vec3>,
    pub text: Text,
    pub mtext: MText,
}

impl MultilineAttrib {
    /// This text placed by `m` (a block reference's transform, for its attribute made from a
    /// definition).
    pub fn transformed(&self, m: &Mat3) -> MultilineAttrib {
        let mut k = EntityKind::MText(self.mtext.clone());
        k.transform(m);
        let mtext = if let EntityKind::MText(t) = k { t } else { self.mtext.clone() };
        // The point as read moves too: the text can be as it was read after a transform (a mirror
        // about the line it stands on), and the point is then still written.
        let mut single_line = self.single_line.clone();
        if let Some(p) = single_line.as_mut().and_then(|s| s.align.as_mut()) {
            let to = m.apply(Vec2::new(p.x, p.y));
            (p.x, p.y) = (to.x, to.y);
        }
        MultilineAttrib { mtext, read_as: self.read_as.clone(), single_line }
    }
}

impl Attrib {
    /// The layer the attribute is on: its own, else its definition's `def`; a layer 0 taken from
    /// the definition (or no definition) is the reference's layer `owner` (an attribute set on
    /// layer 0 itself stays there). Reports what the DXF writer and BURST draw, without storing it.
    pub fn effective_layer(&self, owner: &Common, def: Option<&Common>) -> String {
        match (&self.props.layer, def) {
            (Some(l), _) => l.clone(),
            (None, Some(d)) if d.layer != "0" => d.layer.clone(),
            _ => owner.layer.clone(),
        }
    }

    /// Whether a reference's attribute is shown: not Invisible, nor hidden with its definition
    /// by a visibility state.
    pub fn shown(&self) -> bool {
        !self.invisible && !self.modes.hidden
    }

    /// Move a multiline attribute's text by `m` along with the attribute (nothing for others).
    pub fn transform_multiline(&mut self, m: &Mat3) {
        if let Some(ml) = &mut self.multiline {
            *ml = ml.transformed(m);
        }
    }

    /// A multiline attribute's text as drawn and saved: its multiline text, with the contents
    /// replaced by the value when the value was edited since it was read.
    pub fn multiline_text(&self) -> Option<MText> {
        let m = self.multiline.as_ref()?;
        let mut t = m.mtext.clone();
        if self.text.value != m.read_as {
            t.contents = mtext_literal(&self.text.value);
        }
        Some(t)
    }

    /// A multiline attribute's single-line fields as read, while its text and multiline text are
    /// as they were read with them.
    pub fn single_line_as_read(&self) -> Option<&SingleLineAsRead> {
        let m = self.multiline.as_ref()?;
        m.single_line.as_deref().filter(|s| s.text == self.text && s.mtext == m.mtext)
    }
}

/// `s` as MTEXT contents that read back as `s`: backslashes and braces escaped, line breaks as
/// paragraph breaks.
pub fn mtext_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\P"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Properties set on one attribute of a block reference (an ATTRIB's layer, colour, linetype and
/// lineweight), overriding those of its definition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AttribProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linetype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lineweight: Option<Lineweight>,
}

impl AttribProps {
    /// Nothing set: the attribute is drawn with its definition's properties.
    pub fn is_empty(&self) -> bool {
        *self == AttribProps::default()
    }
    /// `base` (the definition's properties) with the ones set here in place.
    pub fn over(&self, base: &Common) -> Common {
        Common {
            layer: self.layer.clone().unwrap_or_else(|| base.layer.clone()),
            color: self.color.unwrap_or(base.color),
            linetype: self.linetype.clone().unwrap_or_else(|| base.linetype.clone()),
            lineweight: self.lineweight.unwrap_or(base.lineweight),
            ..base.clone()
        }
    }
}

/// An attribute tag as attributes are matched to their definitions and to each other: ASCII
/// letters in either case are the same tag, other characters must be equal. As an ordered map key
/// it finds the match in a logarithmic number of comparisons, where comparing each attribute with
/// each definition costs their product on a block with many of both (#1923). It orders, rather
/// than hashes, so the cost doesn't depend on hash keys a crafted file could predict (the web
/// build's `RandomState`), as in the layer and block name index.
#[derive(Clone, Copy, Debug)]
pub struct TagKey<'a>(pub &'a str);

#[cfg(any(test, feature = "tag-probe"))]
std::thread_local! {
    static TAG_CROSS_PROBE: std::cell::Cell<Option<(usize, [usize; 3])>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(test, feature = "tag-probe"))]
fn record_tag_cross_probe(left: &str, right: &str) {
    TAG_CROSS_PROBE.with(|probe| {
        let Some((position, mut counts)) = probe.get() else { return };
        match (left.as_bytes().get(position), right.as_bytes().get(position)) {
            (Some(b'A'), Some(b'D')) => counts[0] += 1,
            (Some(b'D'), Some(b'A')) => counts[1] += 1,
            (Some(b'A'), Some(b'A')) | (Some(b'D'), Some(b'D')) => counts[2] += 1,
            _ => return,
        }
        probe.set(Some((position, counts)));
    });
}

impl TagKey<'_> {
    /// Count comparisons between the A and D fixture tag sets: tags whose byte at `position` is `A`
    /// against `D` (index 0), `D` against `A` (index 1), and within one set, `A` against `A` or `D`
    /// against `D` (index 2, the work of building an index). For tests that check a lookup does not
    /// compare every pair, nor rebuild its index per item; the counts are per thread, so only the
    /// calling thread's work is counted.
    #[doc(hidden)]
    #[cfg(any(test, feature = "tag-probe"))]
    pub fn with_cross_probes<T>(position: usize, f: impl FnOnce() -> T) -> (T, [usize; 3]) {
        struct Restore(Option<(usize, [usize; 3])>);

        impl Drop for Restore {
            fn drop(&mut self) {
                TAG_CROSS_PROBE.with(|probe| probe.set(self.0));
            }
        }

        TAG_CROSS_PROBE.with(|probe| {
            let _restore = Restore(probe.replace(Some((position, [0; 3]))));
            let value = f();
            (value, probe.get().map_or([0; 3], |(_, counts)| counts))
        })
    }

    /// The tag's bytes with ASCII letters in lower case: equal for the tags `eq_ignore_ascii_case`
    /// finds equal.
    fn folded(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.bytes().map(|b| b.to_ascii_lowercase())
    }
}

impl PartialEq for TagKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(any(test, feature = "tag-probe"))]
        record_tag_cross_probe(self.0, other.0);
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for TagKey<'_> {}

impl Ord for TagKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        #[cfg(any(test, feature = "tag-probe"))]
        record_tag_cross_probe(self.0, other.0);
        self.folded().cmp(other.folded())
    }
}

impl PartialOrd for TagKey<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The most rows, and the most columns, of a block array (MINSERT) that are drawn, measured,
/// picked and snapped to ([`Insert::array_size`]).
pub const MAX_ARRAY_LINES: u32 = 10_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Insert {
    pub block: String,
    pub insert: Vec3,
    #[serde(default = "unit_scale")]
    pub scale: Vec3,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub attribs: Vec<Attrib>,
    #[serde(default = "one_u")]
    pub cols: u32,
    #[serde(default = "one_u")]
    pub rows: u32,
    #[serde(default)]
    pub col_spacing: f64,
    #[serde(default)]
    pub row_spacing: f64,
    /// XCLIP boundary of this reference (other references to the block are not clipped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<crate::ClipBoundary>,
}
impl Default for Insert {
    fn default() -> Self {
        Insert {
            block: String::new(),
            insert: Vec3::ZERO,
            scale: unit_scale(),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }
    }
}

fn unit_scale() -> Vec3 {
    Vec3::new(1.0, 1.0, 1.0)
}

fn one_u() -> u32 {
    1
}

impl Insert {
    /// The attributes that have a grip of their own (grips 1, 2… after the insertion point), with
    /// their index in `attribs`: those shown and not locked in position, as AutoCAD offers them.
    pub fn grip_attribs(&self) -> impl Iterator<Item = (usize, &Attrib)> {
        self.attribs.iter().enumerate().filter(|(_, a)| a.shown() && !a.modes.lock_position)
    }

    /// Block-to-world transform (2D part).
    pub fn transform(&self, base: Vec2) -> Mat3 {
        self.transform_with_rotation(base, Mat3::rotate(self.rotation))
    }

    /// Block-to-world transform with the given rotation matrix.
    pub fn transform_with_rotation(&self, base: Vec2, rotation: Mat3) -> Mat3 {
        Mat3::translate(self.insert.xy())
            .then_before(rotation)
            .then_before(Mat3::scale(self.scale.x, self.scale.y))
            .then_before(Mat3::translate(-base))
    }

    /// What `m`, a transform that scales unevenly, does to this reference: the factors along its
    /// own X and Y axes (X negative when it mirrors) and the angle it then has. `None` when `m`
    /// scales evenly, and when it skews the reference, its axes no longer at a right angle: no
    /// block reference draws that.
    pub fn stretched(&self, m: &Mat3) -> Option<(Vec2, f64)> {
        if m.similarity_scale().is_some() {
            return None;
        }
        let x = m.apply_vec(Vec2::from_angle(self.rotation));
        let y = m.apply_vec(Vec2::from_angle(self.rotation + std::f64::consts::FRAC_PI_2));
        let (along, across) = (x.len(), y.len());
        let square = along > 0.0 && across > 0.0 && x.dot(y).abs() <= 1e-6 * along * across;
        square.then(|| {
            let (along, angle) = if m.is_mirroring() { (-along, x.angle() + std::f64::consts::PI) } else { (along, x.angle()) };
            (Vec2::new(along, across), cadcraft_geom::norm_angle(angle))
        })
    }

    /// The rows and columns of this reference's array (MINSERT) that are drawn, measured, picked
    /// and snapped to: each 1 to [`MAX_ARRAY_LINES`].
    pub fn array_size(&self) -> (u32, u32) {
        (self.rows.clamp(1, MAX_ARRAY_LINES), self.cols.clamp(1, MAX_ARRAY_LINES))
    }

    /// How far the copy in `row` and `col` of this reference's array sits from the first: the
    /// spacing along the reference's own axes (not scaled with it), turned with it.
    pub fn copy_offset(&self, row: u32, col: u32) -> Vec2 {
        Vec2::new(self.col_spacing * f64::from(col), self.row_spacing * f64::from(row)).rotate(self.rotation)
    }

    /// The block-to-world transform of every copy of this reference's array, row by row (one for
    /// a reference that is no array): [`Self::transform`] moved by [`Self::copy_offset`]. Drawing,
    /// picking and snapping all place the copies through this, so they can't drift apart.
    pub fn copy_transforms(&self, base: Vec2) -> impl Iterator<Item = Mat3> + '_ {
        self.copy_transforms_turned(base, None)
    }

    /// [`Self::copy_transforms`], turned by `rotation` in place of the reference's own angle when
    /// one is given (the exact axes of a quarter turn, for picking straight edges): the copies'
    /// offsets turn with it too.
    pub fn copy_transforms_turned(&self, base: Vec2, rotation: Option<Mat3>) -> impl Iterator<Item = Mat3> + '_ {
        let (rows, cols) = self.array_size();
        let place = rotation.map_or_else(|| self.transform(base), |m| self.transform_with_rotation(base, m));
        (0..rows).flat_map(move |r| {
            (0..cols).map(move |c| {
                let off = match rotation {
                    Some(m) => m.apply_vec(Vec2::new(self.col_spacing * f64::from(c), self.row_spacing * f64::from(r))),
                    None => self.copy_offset(r, c),
                };
                Mat3::translate(off).then_before(place)
            })
        })
    }

    /// The reference's attributes by tag: of several with one tag (in any ASCII case), the first.
    /// Built once, it tells whether the reference carries a definition's tag, and its value, in
    /// one lookup instead of a pass over the attributes per definition (#1923).
    pub fn attribs_by_tag(&self) -> BTreeMap<TagKey<'_>, &Attrib> {
        let mut by_tag = BTreeMap::new();
        for a in &self.attribs {
            by_tag.entry(TagKey(a.tag.as_str())).or_insert(a);
        }
        by_tag
    }
}

impl crate::Block {
    /// The block's attribute definitions by tag: of several with one tag (in any ASCII case), the
    /// first in the block's order, the one an attribute of that tag takes its properties from.
    /// Built once for all of a reference's attributes, it matches each in one lookup instead of a
    /// pass over the block per attribute (#1923).
    pub fn attdefs_by_tag(&self) -> BTreeMap<TagKey<'_>, &crate::Entity> {
        let mut by_tag = BTreeMap::new();
        for e in self.entities.iter() {
            if let EntityKind::AttDef(a) = &e.kind {
                by_tag.entry(TagKey(a.tag.as_str())).or_insert(e.as_ref());
            }
        }
        by_tag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn common(layer: &str) -> Common {
        Common { layer: layer.into(), ..Common::default() }
    }

    fn attrib(layer: Option<&str>) -> Attrib {
        let props = AttribProps { layer: layer.map(String::from), ..AttribProps::default() };
        let at = serde_json::to_value(Vec3::new(0.0, 0.0, 0.0)).unwrap();
        let base: Attrib = serde_json::from_value(serde_json::json!({"tag": "T", "text": {"insert": at, "height": 1.0, "value": "v"}})).unwrap();
        Attrib { props, ..base }
    }

    #[test]
    fn effective_layer_follows_own_then_definition_then_reference() {
        let (owner, def, def0) = (common("Ref"), common("Def"), common("0"));
        assert_eq!(attrib(Some("Own")).effective_layer(&owner, Some(&def)), "Own");
        assert_eq!(attrib(Some("0")).effective_layer(&owner, Some(&def)), "0");
        assert_eq!(attrib(None).effective_layer(&owner, Some(&def)), "Def");
        assert_eq!(attrib(None).effective_layer(&owner, Some(&def0)), "Ref");
        assert_eq!(attrib(None).effective_layer(&owner, None), "Ref");
    }
}
