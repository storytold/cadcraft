use std::borrow::Cow;

use super::common::{T, common, entity_groups, first_outside_app, ocs_n, outside_app};
use super::{Attrib, AttribModes, AttribProps, Common, EntityKind, HAlign, MText, MultilineAttrib, Tag, Text, VAlign, Vec2, Vec3, mtext_dxf};

/// The properties an ATTRIB carries itself: those it has groups for, its layer (group 8) among
/// them even when it is its block reference's, as its definition may be on another layer. Layer
/// and linetype are taken from anywhere in the record; colour and lineweight only from the groups
/// [`common`] reads them from, so one it does not read leaves the definition's.
pub(super) fn attrib_props(t: &T) -> AttribProps {
    let c = common(t);
    let own = |code| first_outside_app(t.0, code);
    let groups = entity_groups(t.0);
    let read = |code| first_outside_app(&groups, code).is_some();
    AttribProps {
        layer: own(8).map(Tag::str).filter(|l| !l.is_empty()),
        color: (read(62) || read(420)).then_some(c.color),
        linetype: own(6).map(Tag::str).filter(|l| !l.is_empty()),
        lineweight: read(370).then_some(c.lineweight),
    }
}

/// An attribute's modes from its own groups: flags (70) 4 verify and 8 preset, and Lock
/// position, the 280 after its tag in its subclass (a 280 before the tag is the subclass version).
/// Its field length is the 73 in its subclass (`own` ends before any embedded multiline text,
/// whose own 73 is its line spacing style), outside any application-defined group.
pub(super) fn attrib_modes(own: &[Tag]) -> AttribModes {
    let flags = own.iter().find(|t| t.code == 70).map(Tag::i64).unwrap_or(0);
    let sub = outside_app(own).find(|(_, t)| t.code == 100 && t.str().trim().starts_with("AcDbAttribute")).map_or(0, |(i, _)| i);
    let rest = own.get(sub..).unwrap_or_default();
    let lock_position = rest.iter().position(|t| t.code == 2).is_some_and(|at| rest.iter().skip(at + 1).any(|t| t.code == 280 && t.i64() != 0));
    let field_length = outside_app(rest).find(|(_, t)| t.code == 73).and_then(|(_, t)| i16::try_from(t.i64()).ok()).unwrap_or(0);
    AttribModes { verify: flags & 4 != 0, preset: flags & 8 != 0, lock_position, hidden: false, field_length }
}

/// An ATTRIB's or ATTDEF's groups split at its embedded multiline text (`101 Embedded Object`):
/// the attribute's own groups and, for a multiline attribute, the MTEXT groups after the marker.
pub(super) fn split_embedded(tags: &[Tag]) -> (&[Tag], Option<&[Tag]>) {
    match tags.iter().position(|t| t.code == 101) {
        Some(i) => (tags.get(..i).unwrap_or(tags), tags.get(i + 1..)),
        None => (tags, None),
    }
}

/// The groups of an ATTRIB's or ATTDEF's own record that describe its text. All of them, but in
/// a `multiline` one those from its `AcDbAttribute`/`AcDbAttributeDefinition` subclass on include
/// the multiline header (71, 72 and the point 11, with the field length 73): there 72 isn't the
/// justification nor 11 the alignment point, and a left-justified attribute writes no 72 of its
/// own, so the header's was read and the attribute came out centred. A single-line attribute
/// keeps every group, as some writers put its 72 and 11 in that subclass.
pub(super) fn attrib_text_groups(own: &[Tag], multiline: bool) -> Cow<'_, [Tag]> {
    if !multiline {
        return Cow::Borrowed(own);
    }
    // An application's group (102) may hold anything, the marker's text included.
    let at = outside_app(own).find(|(_, t)| t.code == 100 && t.str().trim().starts_with("AcDbAttribute")).map_or(own.len(), |(i, _)| i);
    let (text, attrib) = own.split_at(at);
    Cow::Owned(text.iter().chain(attrib.iter().filter(|t| !matches!(t.code, 71 | 72 | 73 | 11 | 21 | 31))).cloned().collect())
}

/// A multiline attribute's text, from the MTEXT groups embedded in it.
pub(super) fn multiline_attrib(embedded: Option<&[Tag]>, c: &Common) -> Option<MultilineAttrib> {
    let mtext = mtext_from(embedded.filter(|e| !e.is_empty())?, c);
    let read_as = cadcraft_fonts::plain_mtext(&mtext.contents);
    Some(MultilineAttrib { mtext, read_as, single_line: None })
}

/// The extrusion (groups 210, 220 and 230) of an attribute's own groups `tags`: not one inside an
/// application-defined group (`102 {` to `102 }`), which is the application's. The plane the text
/// is mirrored or mapped from ([`text_from`], [`flatten_tilted`]) and the one the single-line
/// fields are kept for ([`keep_single_line`]) are this one.
fn own_extrusion(tags: &[Tag]) -> Vec3 {
    let group = |code: i32, d: f64| outside_app(tags).find(|(_, t)| t.code == code).map_or(d, |(_, t)| t.f64());
    Vec3::new(group(210, 0.0), group(220, 0.0), group(230, 1.0))
}

/// Keep a multiline attribute's single-line fields as read with it (#4174): its string (group 1
/// of its own groups `own`) and the alignment point of its multiline part (the 11 after the 71 of
/// its attribute subclass), with its `text` as read. Only for one in the XY plane, whose points
/// are written as read. Groups inside application-defined groups (`102 {` to `102 }`) are not its.
pub(super) fn keep_single_line(m: &mut MultilineAttrib, own: &T, text: &Text) {
    let n = own_extrusion(own.0);
    let own: Vec<Tag> = outside_app(own.0).map(|(_, t)| t.clone()).collect();
    let own = T(&own);
    if n.x != 0.0 || n.y != 0.0 || n.z <= 0.0 {
        return;
    }
    let sub = own.0.iter().position(|t| t.code == 100 && t.str().trim().starts_with("AcDbAttribute"));
    let rest = sub.and_then(|i| own.0.get(i..)).unwrap_or_default();
    let after_flag = rest.iter().position(|t| t.code == 71).and_then(|i| rest.get(i + 1..)).map(T);
    let align = after_flag.filter(|t| t.f(11).is_some()).map(|t| t.p(11));
    m.single_line = Some(Box::new(cadcraft_doc::SingleLineAsRead {
        line: mtext_dxf::decode_line(&own.s(1).unwrap_or_default()),
        align,
        text: text.clone(),
        mtext: m.mtext.clone(),
    }));
}

/// Whether an attribute of `k` (an ATTDEF, or a block reference's ATTRIBs) keeps single-line
/// fields as read.
pub(crate) fn has_single_lines(k: &EntityKind) -> bool {
    let attribs = match k {
        EntityKind::AttDef(a) => std::slice::from_ref(a),
        EntityKind::Insert(i) => i.attribs.as_slice(),
        _ => &[],
    };
    attribs.iter().any(|a| a.multiline.as_ref().is_some_and(|m| m.single_line.is_some()))
}

/// Drop the single-line fields `k`'s attributes were read with (#4174), which are kept only as
/// read from a DXF file: a DWG's converted groups or an AutoLISP list are not as AutoCAD saved
/// them, and AutoLISP sees an attribute's whole value as its group 1.
pub(crate) fn drop_single_lines(k: &mut EntityKind) {
    let attribs = match k {
        EntityKind::AttDef(a) => std::slice::from_mut(a),
        EntityKind::Insert(i) => i.attribs.as_mut_slice(),
        _ => &mut [],
    };
    for m in attribs.iter_mut().filter_map(|a| a.multiline.as_mut()) {
        m.single_line = None;
    }
}

/// Multiline text from MTEXT groups (an MTEXT entity's, or a multiline attribute's embedded ones).
pub(super) fn mtext_from(tags: &[Tag], c: &Common) -> MText {
    // The MTEXT's own groups: an embedded object (group 101) reuses their codes (44 is its
    // column width, not the line spacing factor).
    let columns = mtext_dxf::read_columns(tags);
    let linked = mtext_dxf::linked_columns(tags);
    let tags = mtext_dxf::own(tags);
    let t = T(&tags);
    // Contents: code 3 chunks followed by code 1.
    let mut contents = String::new();
    for tg in tags.iter().filter(|x| x.code == 3) {
        contents.push_str(&tg.str());
    }
    contents.push_str(&t.s(1).unwrap_or_default());
    let contents = mtext_dxf::decode_contents(&contents);
    // The direction comes from the MTEXT's own groups only: in an R2018+ embedded object
    // (group 101), 11 is the insertion point, not the X-axis direction (#667, as in #834).
    let own = T(mtext_dxf::before_columns(&tags));
    let mut rotation = match (own.f(11), own.f(21)) {
        (Some(x), Some(y)) if x != 0.0 || y != 0.0 => Vec2::new(x, y).angle(),
        _ => own.fd(50, 0.0).to_radians(),
    };
    let mut attach = t.i(71).unwrap_or(1).clamp(1, 9) as u8;
    if c.extrusion.z < 0.0 {
        // Insertion point and direction are WCS, but the line height runs along extrusion ×
        // direction: under (0,0,-1) the glyphs are mirrored. Drawn readable (MIRRTEXT = 0) with
        // the same footprint, the text turns round and left/right attachment swap.
        rotation = cadcraft_geom::norm_angle(rotation + std::f64::consts::PI);
        attach = match attach {
            1 | 4 | 7 => attach + 2,
            3 | 6 | 9 => attach - 2,
            a => a,
        };
    }
    // Group 90: 1 and 2 are the fill, 16 is the text frame.
    let background = own.i(90).filter(|&m| (m & 0x13) != 0).map(|m| {
        let mask = (m & 0x13) as u8;
        // A frame alone has no fill colour, whatever groups 63 and 421 say.
        let color = if mask & 0x03 == 0 {
            None
        } else if let Some(tc) = own.i(421) {
            Some(cadcraft_color::Color::True(cadcraft_color::Rgb::from_u32(tc as u32)))
        } else {
            own.i(63).map(|aci| cadcraft_color::Color::from_aci(aci as i16))
        };
        let scale = own.fd(45, 1.5).clamp(1.0, 5.0);
        cadcraft_doc::MTextBackground { mask, color, scale }
    });
    MText {
        insert: t.p(10),
        height: t.fd(40, 0.2).max(1e-9),
        // An MTEXT's width is one column's: with columns, the column width (48, or 44 of the
        // embedded object) rather than 41, which ZWCAD and AutoCAD write as the total width.
        width: match (&columns, &linked) {
            (Some((_, w)), _) if *w > 0.0 => *w,
            (_, Some((w, _, _))) if *w > 0.0 => *w,
            _ => t.fd(41, 0.0).max(0.0),
        },
        attach,
        rotation,
        style: t.s(7).unwrap_or_else(|| "Standard".into()),
        contents,
        line_spacing: t.fd(44, 1.0),
        line_spacing_exact: t.i(73) == Some(2),
        columns: columns.map(|(c, _)| c),
        background,
    }
}

/// A TEXT, or (with `attribute`) an ATTRIB or ATTDEF. The vertical alignment is group 73 for
/// TEXT and group 74 for attributes, whose group 73 is the field length: a writer that emits
/// the field length (acadrust's DWG bridge always does, AutoCAD may) used to turn every
/// attribute into baseline text, which put centred and right-aligned ones half a height too
/// high and top-aligned ones a whole height (their alignment point is then taken for the
/// baseline); left-aligned ones were saved by their precomputed insertion point.
pub(super) fn text_from(t: &T, attribute: bool) -> Text {
    let h = match t.i(72).unwrap_or(0) {
        1 => HAlign::Center,
        2 => HAlign::Right,
        3 => HAlign::Aligned,
        4 => HAlign::Middle,
        5 => HAlign::Fit,
        _ => HAlign::Left,
    };
    let v = match t.i(if attribute { 74 } else { 73 }).unwrap_or(0) {
        1 => VAlign::Bottom,
        2 => VAlign::Middle,
        3 => VAlign::Top,
        _ => VAlign::Baseline,
    };
    let align = if t.f(11).is_some() { Some(t.p(11)) } else { None };
    // Text generation flags (AcDbText's 71): 2 backwards, 4 upside down. An attribute's own
    // subclass has a 71 of its own (its multiline flag), so only the groups before it count.
    let text_groups = t.0.iter().position(|g| g.code == 100 && g.str().trim().starts_with("AcDbAttribute")).and_then(|i| t.0.get(..i));
    let generation = T(text_groups.unwrap_or(t.0)).i(71).unwrap_or(0);
    let mut text = Text {
        insert: t.p(10),
        align_pt: if h == HAlign::Left && v == VAlign::Baseline { None } else { align },
        height: t.fd(40, 0.2).max(1e-9),
        value: mtext_dxf::decode_line(&t.s(1).unwrap_or_default()),
        rotation: t.fd(50, 0.0).to_radians(),
        width_factor: t.fd(41, 1.0),
        oblique: t.fd(51, 0.0).to_radians(),
        style: t.s(7).unwrap_or_else(|| "Standard".into()),
        halign: h,
        valign: v,
        backwards: generation & 2 != 0,
        upside_down: generation & 4 != 0,
    };
    let n = own_extrusion(t.0);
    if n.z < 0.0 {
        mirror_text(&mut text, align.map(|a| ocs_n(n, a)), ocs_n(n, t.p(10)));
    }
    text
}

/// TEXT / ATTRIB / ATTDEF with extrusion (0,0,-1): the points are OCS and the text runs from its
/// insertion point towards -x in the WCS, with mirrored glyphs. CADCraft draws text readable
/// (MIRRTEXT = 0), so it keeps the mirrored footprint: the direction turns to -rotation and
/// left/right justification swap ends (start ↔ end point).
fn mirror_text(t: &mut Text, align: Option<Vec3>, insert: Vec3) {
    t.rotation = cadcraft_geom::norm_angle(-t.rotation);
    let baseline_left = |t: &Text, p: Vec3| if t.valign == VAlign::Baseline { None } else { Some(p) };
    match t.halign {
        HAlign::Left => {
            // TL/ML/BL are placed by their alignment point, baseline-left text by its start point.
            t.halign = HAlign::Right;
            t.insert = insert;
            t.align_pt = Some(if t.valign == VAlign::Baseline { insert } else { align.unwrap_or(insert) });
        }
        HAlign::Right => {
            t.halign = HAlign::Left;
            t.insert = align.unwrap_or(insert);
            t.align_pt = baseline_left(t, t.insert);
        }
        HAlign::Aligned | HAlign::Fit => {
            t.insert = align.unwrap_or(insert);
            t.align_pt = Some(insert);
        }
        HAlign::Center | HAlign::Middle => {
            t.insert = insert;
            t.align_pt = align;
        }
    }
}

/// An attribute's text (ATTRIB or ATTDEF, read by [`text_from`] from its own groups `t`) in a
/// tilted plane, drawn as seen from above. Its insertion point, alignment point and rotation
/// (groups 10, 11 and 50) are in the OCS of its extrusion (210): the DXF Reference gives both
/// points as "in OCS" for ATTRIB and ATTDEF, and its "Object Coordinate Systems (OCS)" lists both
/// among the planar entities whose axes come from the arbitrary axis algorithm. Read as world
/// points they put the attribute millions of units from its place in a drawing near survey
/// coordinates (#3541). `Text` cannot hold the plane, so the points are mapped to the WCS and the
/// rotation becomes the way the plane's turned x axis runs in plan, as a tilted LWPOLYLINE or HATCH
/// is drawn flat (#1886); a direction seen edge-on keeps the file's turn. Returns whether the text
/// was mapped: its points are then plan coordinates, and the extrusion is spent.
///
/// A plane facing down (z < 0) is left to `mirror_text`, which has mapped the points already. On
/// the Z axis (within the `Mat4::ocs` tolerance) the OCS is the WCS, and an extrusion too short for
/// `Vec3::normalized` names no plane (`Mat4::ocs` takes it as the Z axis): nothing changes for those.
pub(super) fn flatten_tilted(text: &mut Text, t: &T) -> bool {
    let n = own_extrusion(t.0);
    let unit = n.normalized();
    if unit.z < 0.0 || (unit.x.abs() < 1e-12 && unit.y.abs() < 1e-12) {
        return false;
    }
    let m = cadcraft_geom::Mat4::ocs(n);
    text.insert = m.apply(text.insert);
    text.align_pt = text.align_pt.map(|a| m.apply(a));
    let along = m.apply(Vec3::new(text.rotation.cos(), text.rotation.sin(), 0.0)).xy();
    if along.len() > 1e-9 {
        text.rotation = cadcraft_geom::norm_angle(along.angle());
    }
    true
}

/// An ATTDEF, whose multiline text is embedded MTEXT after its own groups. One in a tilted plane
/// is drawn as seen from above, and its extrusion in `c` is spent ([`flatten_tilted`]).
pub(super) fn attdef(tags: &[Tag], c: &mut Common) -> Attrib {
    // A multiline definition has its text as embedded MTEXT after its own groups.
    let (own, embedded) = split_embedded(tags);
    let mut multiline = multiline_attrib(embedded, c);
    let text_groups = attrib_text_groups(own, multiline.is_some());
    let own = T(own);
    let mut text = text_from(&T(&text_groups), true);
    if flatten_tilted(&mut text, &own) {
        c.extrusion = Vec3::Z;
    }
    if let Some(m) = &mut multiline {
        text.value.clone_from(&m.read_as);
        keep_single_line(m, &own, &text);
    }
    Attrib {
        tag: own.s(2).unwrap_or_default(),
        text,
        invisible: own.i(70).unwrap_or(0) & 1 != 0,
        constant: own.i(70).unwrap_or(0) & 2 != 0,
        prompt: mtext_dxf::decode_line(&own.s(3).unwrap_or_default()),
        props: Default::default(),
        multiline,
        modes: attrib_modes(own.0),
    }
}
