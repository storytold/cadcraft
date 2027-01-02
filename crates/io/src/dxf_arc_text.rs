//! ARCALIGNEDTEXT, text along an arc: its `AcDbArcAlignedText` groups to and from an [`ArcText`].
//! The class is an AutoCAD add-on's and its groups are not in the DXF Reference; the codes are those
//! `acadrust`, which reads and writes the DWG form too, gives them. See [`cadcraft_doc::ArcText`]
//! for where the meaning of the values is published.

use crate::dxf_read::mtext_dxf::{decode_line, encode_line};
use cadcraft_color::Color;
use cadcraft_doc::{ArcText, ArcTextAlign, ArcTextKept, Common, Drawing, Entity, EntityKind, EntityStore, Handle};
use cadcraft_geom::{Mat3, Vec3};
use craft_dxf::{SectionRef, Tag};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) const KIND: &str = "ARCALIGNEDTEXT";
pub(crate) const SUBCLASS: &str = "AcDbArcAlignedText";

/// The record's groups after its own subclass marker, up to the next one or the extended data.
fn own_groups(tags: &[Tag]) -> Option<&[Tag]> {
    let start = tags.iter().position(|t| t.code == 100 && t.str().trim() == SUBCLASS)? + 1;
    let rest = tags.get(start..)?;
    rest.get(..rest.iter().position(|t| t.code == 100 || t.code >= 1000).unwrap_or(rest.len()))
}

/// The text of an ARCALIGNEDTEXT record, and `c` in the plane it is drawn in. `None` for one this
/// cannot draw as it is — no subclass, a plane that is not flat, a size that is none, a value with
/// no known meaning — which is kept as it was read instead.
pub(crate) fn read(tags: &[Tag], c: &mut Common) -> Option<ArcText> {
    let g = own_groups(tags)?;
    let find = |code: i32| g.iter().find(|t| t.code == code);
    let f = |code: i32, default: f64| find(code).map_or(default, Tag::f64);
    let i = |code: i32| find(code).map_or(0, Tag::i64);
    let s = |code: i32| find(code).map(Tag::str).unwrap_or_default();
    // Of two meanings, which: 1 (or nothing said) the first, 2 the second.
    let second = |code: i32| match i(code) {
        0 | 1 => Some(false),
        2 => Some(true),
        _ => None,
    };
    let normal = Vec3::new(f(210, 0.0), f(220, 0.0), f(230, 1.0));
    if !normal.is_finite() || normal.x.hypot(normal.y) > 1e-9 * normal.z.abs() || normal.z == 0.0 {
        return None;
    }
    let mut t = ArcText {
        center: Vec3::new(f(10, 0.0), f(20, 0.0), f(30, 0.0)),
        radius: f(40, 0.0),
        start: f(50, 0.0).to_radians(),
        end: f(51, 0.0).to_radians(),
        value: decode_line(&s(1)),
        height: f(42, 0.0),
        width_factor: f(41, 1.0),
        spacing: f(43, 0.0),
        offset: f(44, 0.0),
        right_offset: f(45, 0.0),
        left_offset: f(46, 0.0),
        align: match i(72) {
            0 | 1 => ArcTextAlign::Fit,
            2 => ArcTextAlign::Left,
            3 => ArcTextAlign::Right,
            4 => ArcTextAlign::Center,
            _ => return None,
        },
        concave: second(73)?,
        inward: second(71)?,
        reversed: i(70) != 0,
        style: Some(s(7)).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Standard".into()),
        font: s(2),
        big_font: s(3),
        bold: i(74) != 0,
        italic: i(75) != 0,
        underline: i(76) != 0,
        arc: Handle::parse_hex(s(330).trim()).filter(|h| h.0 != 0),
        kept: ArcTextKept { charset: i(77), pitch: i(78), color: find(90).map(Tag::i64).filter(|n| *n != own_color(c)), wizard: i(280) != 0 },
    };
    if !t.is_valid() {
        return None;
    }
    // Seen from behind, its letters would be mirrored. They are drawn to be read where the mirrored
    // ones stand, as a TEXT in such a plane is.
    if normal.z < 0.0 {
        let mut kind = EntityKind::ArcText(t);
        kind.transform(&Mat3::scale(-1.0, 1.0));
        let EntityKind::ArcText(turned) = kind else { return None };
        t = turned;
        t.center.z = -t.center.z;
    }
    c.extrusion = Vec3::Z;
    Some(t)
}

/// The object's colour as group 90 numbers it.
fn own_color(c: &Common) -> i64 {
    match c.color {
        Color::True(rgb) => i64::from(cadcraft_color::nearest_aci(rgb)),
        color => i64::from(color.to_aci()),
    }
}

/// The texts whose arc is still beside them (in their space or block) and where they are: only
/// these name it in a file. A program that follows the link would move any other to its arc.
pub(crate) fn linked(d: &Drawing) -> HashSet<Handle> {
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    let texts = stores.flat_map(|st| st.iter().map(move |e| (st, e)));
    let linked = texts.filter(|(st, e)| matches!(&e.kind, EntityKind::ArcText(t) if t.arc.is_some_and(|arc| follows(st, t, arc))));
    linked.map(|(_, e)| e.handle).collect()
}

fn follows(st: &EntityStore, t: &ArcText, arc: Handle) -> bool {
    let Some(EntityKind::Arc(a)) = st.get(arc).map(|e| &e.kind) else { return false };
    let near = |gap: f64| gap.abs() <= 1e-9 * t.radius.max(1.0);
    let end = |angle: f64| cadcraft_geom::Vec2::polar(a.center.xy(), a.radius, angle);
    let own = |angle: f64| cadcraft_geom::Vec2::polar(t.center.xy(), t.radius, angle);
    // Both ends in one place are those of next to nothing and of a whole circle.
    let turn = (cadcraft_geom::ccw_sweep(a.start, a.end) - t.sweep()) * t.radius;
    near(turn)
        && near(a.radius - t.radius)
        && near((a.center - t.center).len())
        && near(end(a.start).dist(own(t.start)))
        && near(end(a.end).dist(own(t.end)))
}

/// A text whose fonts are those of its style is one that follows the style: a file always names
/// both, so the two are told apart by that. The style's font is also the one its record in `secs`
/// names: CADCraft's own name for it is beside that ([`crate::dxf_write::style_font_file`]).
pub(crate) fn follow_styles(secs: &[SectionRef<'_>], d: &mut Drawing) {
    let key = |s: &str| s.trim().to_ascii_lowercase();
    let mut files: HashMap<String, String> = HashMap::new();
    for s in secs.iter().filter(|s| s.name == "TABLES") {
        crate::dxf_mline::each_record(s.tags, |kind, tags| {
            let find = |code: i32| tags.iter().find(|t| t.code == code).map(Tag::str);
            if kind == "STYLE"
                && let (Some(name), Some(file)) = (find(2), find(3))
            {
                files.insert(name.to_ascii_lowercase(), key(&file));
            }
        });
    }
    // Names are matched as `Drawing::text_style` does: `Ä` and `ä` are two styles.
    let styles: HashMap<String, (String, String)> =
        d.text_styles.iter().rev().map(|s| (s.name.to_ascii_lowercase(), (key(&s.font), key(&s.big_font)))).collect();
    let follows = |t: &ArcText| {
        let (style, font) = (t.style.to_ascii_lowercase(), key(&t.font));
        styles.get(&style).is_some_and(|(own, big)| *big == key(&t.big_font) && (*own == font || files.get(&style) == Some(&font)))
    };
    let of_style = |e: &Entity| match &e.kind {
        EntityKind::ArcText(t) if follows(t) => Some(()),
        _ => None,
    };
    let follow = |e: &mut Entity, (): ()| {
        if let EntityKind::ArcText(t) = &mut e.kind {
            t.font.clear();
            t.big_font.clear();
        }
    };
    d.model.modify_each(of_style, follow);
    for l in &mut d.layouts {
        l.entities.modify_each(of_style, follow);
    }
    for b in d.blocks.values_mut() {
        // A block without any stays the one it is.
        if b.entities.iter().any(|e| of_style(e).is_some()) {
            Arc::make_mut(b).entities.modify_each(of_style, follow);
        }
    }
}

/// Another name of the font file `name`: without its extension, or as an SHX file when it has none
/// (`txt` and `txt.shx`, `verdana.ttf` and `verdana`).
fn other_spelling(name: &str) -> String {
    let name = name.trim();
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => format!("{name}.shx"),
    }
}

/// The groups after the subclass marker, for a text with these common properties. `linked`: it names
/// its arc.
pub(crate) fn groups(d: &Drawing, c: &Common, t: &ArcText, linked: bool) -> Vec<Tag> {
    let (mut font, big) = cadcraft_render::arc_text_fonts(d, t);
    // The style's font, by the name its record gives other programs.
    if t.font.trim().is_empty() {
        font = crate::dxf_write::style_font_file(d, &font).to_string();
    }
    let shx = cadcraft_fonts::is_shx_name(&font);
    // A font of its own that is the name the style's font goes out under, while the style's is
    // another one, would be read back as the style's ([`follow_styles`]): it goes out under
    // another name of the same file.
    let key = |s: &str| s.trim().to_ascii_lowercase();
    if !t.font.trim().is_empty()
        && let Some(style) = d.text_style(&t.style)
        && key(&big) == key(&style.big_font)
        && key(&font) != key(&style.font)
        && key(&font) == key(crate::dxf_write::style_font_file(d, &style.font))
    {
        font = other_spelling(&font);
    }
    let flag = |on: bool| i64::from(on);
    let which = |second: bool| if second { 2 } else { 1 };
    vec![
        Tag::s(1, encode_line(&t.value)),
        Tag::s(2, font),
        Tag::s(3, big),
        Tag::s(7, t.style.as_str()),
        Tag::f(10, t.center.x),
        Tag::f(20, t.center.y),
        Tag::f(30, t.center.z),
        Tag::f(40, t.radius),
        Tag::f(41, t.width_factor),
        Tag::f(42, t.height),
        Tag::f(43, t.spacing),
        Tag::f(44, t.offset),
        Tag::f(45, t.right_offset),
        Tag::f(46, t.left_offset),
        Tag::f(50, cadcraft_geom::norm_angle(t.start).to_degrees()),
        Tag::f(51, cadcraft_geom::norm_angle(t.end).to_degrees()),
        Tag::i(70, flag(t.reversed)),
        Tag::i(71, which(t.inward)),
        Tag::i(
            72,
            match t.align {
                ArcTextAlign::Fit => 1,
                ArcTextAlign::Left => 2,
                ArcTextAlign::Right => 3,
                ArcTextAlign::Center => 4,
            },
        ),
        Tag::i(73, which(t.concave)),
        Tag::i(74, flag(t.bold)),
        Tag::i(75, flag(t.italic)),
        Tag::i(76, flag(t.underline)),
        Tag::i(77, t.kept.charset),
        Tag::i(78, t.kept.pitch),
        Tag::i(79, flag(shx)),
        Tag::i(90, t.kept.color.unwrap_or_else(|| own_color(c))),
        Tag::f(210, 0.0),
        Tag::f(220, 0.0),
        Tag::f(230, 1.0),
        Tag::i(280, flag(t.kept.wizard)),
        Tag::s(330, t.arc.filter(|_| linked).unwrap_or(Handle(0)).hex()),
    ]
}
