//! Approximate entity bounds (used for extents, zoom and selection pre-filtering).

use std::collections::{BTreeMap, HashMap};

use cadcraft_geom::{Arc, Bounds2, EPS, Polyline, Vec2, bulge_to_arc};

use crate::{Drawing, Entity, EntityKind, LwPolyline, Prim, TagKey};

/// Nested block references deeper than this are ignored (cyclic or hostile files).
pub const MAX_BLOCK_DEPTH: usize = 16;

/// The stroke font table's smallest and largest glyph advances, in stroke units (cap
/// height 6): the bounds a line of stroke glyphs can be measured between. Pinned
/// against the table by `stroke_bounds` in cadcraft-fonts' tests.
pub const STROKE_ADV_MIN: f64 = 1.4;
pub const STROKE_ADV_MAX: f64 = 6.0;

/// Positions in `tags` of the groups outside application-defined `102 {` .. `102 }` groups, whose
/// codes are the application's own and not the entity's.
fn outside_app(tags: &[crate::RawTag]) -> impl Iterator<Item = usize> + '_ {
    let mut in_app = false;
    tags.iter().enumerate().filter_map(move |(i, t)| {
        if t.code == 102 {
            in_app = t.value.starts_with('{');
            None
        } else {
            (!in_app).then_some(i)
        }
    })
}

/// The positions of the frame's corner groups 10, 20, 11, 21 (in that order) and their values:
/// the first of each outside application groups, found in one pass that stops at the last.
fn ole_corner_groups(tags: &[crate::RawTag]) -> Option<[(usize, f64); 4]> {
    let mut found: [Option<(usize, f64)>; 4] = [None; 4];
    for i in outside_app(tags) {
        let Some(t) = tags.get(i) else { continue };
        let slot = match t.code {
            10 => 0,
            20 => 1,
            11 => 2,
            21 => 3,
            _ => continue,
        };
        if let Some(f) = found.get_mut(slot).filter(|f| f.is_none()) {
            *f = Some((i, t.value.trim().parse::<f64>().ok().filter(|v| v.is_finite())?));
            if found.iter().all(Option::is_some) {
                break;
            }
        }
    }
    let [Some(a), Some(b), Some(c), Some(d)] = found else { return None };
    Some([a, b, c, d])
}

/// The closed outline of an OLE2FRAME from its upper-left (groups 10, 20) and lower-right
/// (groups 11, 21) corners (DXF Reference, OLE2FRAME); `None` when either is missing or not finite.
pub fn ole_frame(tags: &[crate::RawTag]) -> Option<[Vec2; 5]> {
    let [(_, x1), (_, y1), (_, x2), (_, y2)] = ole_corner_groups(tags)?;
    let (a, b) = (Vec2::new(x1, y1), Vec2::new(x2, y2));
    Some([a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y), a])
}

/// The Z of an OLE2FRAME: its first group 30 outside application groups, 0 when it has none (or an unreadable one).
pub fn ole_frame_z(tags: &[crate::RawTag]) -> f64 {
    outside_app(tags)
        .filter_map(|i| tags.get(i))
        .find(|t| t.code == 30)
        .and_then(|t| t.value.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

/// The groups 310 that hold an OLE object's data: those after the `AcDbOle2Frame` marker when the entity has one (a DXF
/// file also keeps the 310 groups of the entity's own section, which are not the object), else all outside
/// application groups.
fn data_groups(tags: &[crate::RawTag]) -> impl Iterator<Item = &crate::RawTag> {
    data_group_places(tags).filter_map(|i| tags.get(i))
}

/// Where the groups of [`data_groups`] are.
fn data_group_places(tags: &[crate::RawTag]) -> impl Iterator<Item = usize> {
    // The marker counts where the entity has it, not inside an application group (`102 {` .. `102 }`).
    let from = outside_app(tags).find(|&i| tags.get(i).is_some_and(|t| t.code == 100 && t.value.trim() == "AcDbOle2Frame")).map_or(0, |p| p + 1);
    outside_app(tags).filter(move |&i| i >= from && tags.get(i).is_some_and(|t| t.code == 310))
}

/// The value of a hexadecimal digit.
fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The OLE data of an OLE2FRAME: its 310 groups' hex, as bytes. Empty when there is none or a group is not
/// valid hex; at most `limit` bytes are read.
pub fn ole_data(tags: &[crate::RawTag], limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for t in data_groups(tags) {
        let s = t.value.trim();
        if s.len() % 2 != 0 || !s.is_ascii() || out.len() + s.len() / 2 > limit {
            return Vec::new();
        }
        for pair in s.as_bytes().as_chunks::<2>().0 {
            let (Some(hi), Some(lo)) = (hex_digit(pair[0]), hex_digit(pair[1])) else { return Vec::new() };
            out.push(hi << 4 | lo);
        }
    }
    out
}

/// Whether the drawing holds a picture for the OLE object `u`, which is then drawn in place of its proxy graphics
/// (extents, snap and TRIM take the frame only). A drawing with no OLE picture hashes nothing.
pub fn has_ole_picture(d: &Drawing, u: &crate::Unknown) -> bool {
    d.rasters.has_ole() && ole_key(&u.tags).is_some_and(|k| d.rasters.get_ole(k).is_some())
}

/// The key under which the picture of an OLE2FRAME is kept in [`crate::Drawing::rasters`]: a hash of its object data
/// after the frame corners, so a copy of the frame (another handle) and a moved or resized one (other corners) find
/// the same picture. The corners are left out only where the data has the layout that holds them (a 2-byte marker and
/// twelve doubles); data that starts with a compound file has no corners, and all of it counts. `None` for an object
/// whose data is damaged (a group that is not hex): it has no picture to share with an intact one.
pub fn ole_key(tags: &[crate::RawTag]) -> Option<crate::OleKey> {
    // Of the decoded bytes (the same data written in capitals or in small letters is one object), in one pass that keeps
    // no copy of the data: a drawing with a large picture asks for this key often.
    let mut key = KeyBytes::default();
    for t in data_groups(tags) {
        let s = t.value.trim().as_bytes();
        if s.len() % 2 != 0 {
            return None;
        }
        for pair in s.as_chunks::<2>().0 {
            key.push(hex_digit(pair[0])? << 4 | hex_digit(pair[1])?);
        }
    }
    key.finish()
}

/// The bytes of an OLE object's data on their way into its key: the first ones are held until it is known where the
/// corners end, then every byte after them is hashed.
#[derive(Default)]
struct KeyBytes {
    head: Vec<u8>,
    /// How many bytes of the data come before what is hashed; known once the head is full.
    skip: Option<usize>,
    hasher: std::hash::DefaultHasher,
    /// Bytes waiting to be hashed: the hasher takes them a block at a time.
    pending: Vec<u8>,
    length: usize,
    total: usize,
}

impl KeyBytes {
    /// The corners, and room after them for the compound file header's sector size.
    const HEAD: usize = OLE_HEADER + OLE_CORNERS * 8 + 32;

    fn push(&mut self, b: u8) {
        self.total += 1;
        if self.skip.is_none() {
            self.head.push(b);
            if self.head.len() == Self::HEAD {
                self.decide();
            }
        } else {
            self.emit(b);
        }
    }

    fn emit(&mut self, b: u8) {
        use std::hash::Hasher;
        self.pending.push(b);
        self.length += 1;
        if self.pending.len() == 4096 {
            self.hasher.write(&self.pending);
            self.pending.clear();
        }
    }

    /// The reader finds the compound file wherever its signature is in the first bytes. One that starts inside what
    /// would be the corners has none, and every byte of the data counts. A signature counts only where the header after
    /// it reads as one (the sector size, 512 or 4096, at byte 30), as the reader requires: corner doubles that merely
    /// spell the signature do not move the corners out of the key.
    fn decide(&mut self) {
        let header = OLE_HEADER + OLE_CORNERS * 8;
        let head = std::mem::take(&mut self.head);
        let starts_with_file = (0..header.min(head.len())).any(|i| {
            head.get(i..i + 8) == Some(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1][..])
                && matches!(head.get(i + 30..i + 32), Some([0x09 | 0x0C, 0]))
        });
        let skip = if starts_with_file { 0 } else { header };
        self.skip = Some(skip);
        for b in head.into_iter().skip(skip) {
            self.emit(b);
        }
    }

    fn finish(mut self) -> Option<crate::OleKey> {
        use std::hash::Hasher;
        if self.total == 0 {
            return None;
        }
        if self.skip.is_none() {
            self.decide();
        }
        self.hasher.write(&self.pending);
        Some(crate::OleKey { hash: self.hasher.finish(), length: self.length })
    }
}

/// The bytes of the OLE data before its corners: a 2-byte marker.
const OLE_HEADER: usize = 2;
/// The corners in the OLE data: four of x, y, z as little-endian doubles (upper left, upper right,
/// lower right, lower left).
const OLE_CORNERS: usize = 12;

/// Replace the four corners at the start of the OLE data (the 310 groups' hex, in order) by `new`
/// (upper left, upper right, lower right, lower left), keeping z and every group's length and
/// letter case. Only the groups that cover the header are decoded and rewritten; the rest of the
/// payload is not touched. Data that is not valid hex, too short, or whose corners are not the old
/// `frame`'s is left alone.
fn ole_data_transform(tags: &mut [crate::RawTag], new: [Vec2; 4], frame: [f64; 4]) {
    const END: usize = OLE_HEADER + OLE_CORNERS * 8;
    let mut bytes: Vec<u8> = Vec::with_capacity(END);
    // The groups read, and how many leading bytes of each belong to the header.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for i in data_group_places(tags) {
        if bytes.len() >= END {
            break;
        }
        let Some(t) = tags.get(i) else { return };
        let s = t.value.trim();
        if s.len() % 2 != 0 || !s.is_ascii() {
            return;
        }
        let take = (s.len() / 2).min(END - bytes.len());
        for k in 0..take {
            // `from_str_radix` also takes a sign, so each digit is checked first.
            let Some(h) = s.get(2 * k..2 * k + 2).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) else { return };
            let Ok(b) = u8::from_str_radix(h, 16) else { return };
            bytes.push(b);
        }
        spans.push((i, take));
    }
    if bytes.len() < END {
        return;
    }
    // Only data whose corners are this frame's corners (UL, UR, LR, LL) has the layout above; any
    // other header is not ours to rewrite.
    let [x1, y1, x2, y2] = frame;
    let want = [(x1, y1), (x2, y1), (x2, y2), (x1, y2)];
    // Two corners match within a fixed tolerance for ordinary coordinates (CORNER_EPS at most), or
    // within a few ulps of the coordinate where that is larger, which is from about 1.1e9 up.
    let near = |a: f64, b: f64| {
        let m = a.abs().max(b.abs());
        (a - b).abs() <= (1e-9 * m.max(1.0)).min(CORNER_EPS).max(4.0 * f64::EPSILON * m)
    };
    for (c, (wx, wy)) in want.iter().enumerate() {
        let at = OLE_HEADER + c * 24;
        let rd = |o: usize| bytes.get(o..o + 8).and_then(|s| <[u8; 8]>::try_from(s).ok()).map(f64::from_le_bytes);
        let (Some(x), Some(y)) = (rd(at), rd(at + 8)) else { return };
        if !(near(x, *wx) && near(y, *wy)) {
            return;
        }
    }
    for (c, p) in new.iter().enumerate() {
        let at = OLE_HEADER + c * 24;
        if let Some(s) = bytes.get_mut(at..at + 8) {
            s.copy_from_slice(&p.x.to_le_bytes());
        }
        if let Some(s) = bytes.get_mut(at + 8..at + 16) {
            s.copy_from_slice(&p.y.to_le_bytes());
        }
    }
    let mut pos = 0;
    for (i, n) in spans {
        let (Some(t), Some(chunk)) = (tags.get_mut(i), bytes.get(pos..pos + n)) else { return };
        // Leave any padding around the digits, and the digits after the header, as they were.
        let start = t.value.len() - t.value.trim_start().len();
        // Only the rewritten digits and a few after them, for the case of the nearest letter: a
        // hostile 310 line can be as long as the file (the value is checked to be ASCII above).
        let end = start.saturating_add(2 * n + 64).min(t.value.len());
        let hex = recase(chunk, t.value.get(start..end).unwrap_or_default());
        t.value.replace_range(start..start + 2 * n, &hex);
        pos += n;
    }
}

/// The hex of `chunk`, each digit in the case of the digit at the same place in `old`. A digit that
/// was a number and becomes a letter takes the case of the nearest letter in `old`, upper when there
/// is none, so bytes that did not change keep their exact text.
fn recase(chunk: &[u8], old: &str) -> String {
    let old = old.as_bytes();
    // For each place, whether the letter nearest to it (the one at it, else the closest before or
    // after; the one before on a tie) is lower case: one pass for the next letter at or after each
    // place, one for the previous, then the nearer of the two.
    let mut next: Vec<Option<(usize, bool)>> = vec![None; old.len()];
    let mut seen: Option<(usize, bool)> = None;
    for (i, c) in old.iter().enumerate().rev() {
        if c.is_ascii_alphabetic() {
            seen = Some((i, c.is_ascii_lowercase()));
        }
        if let Some(slot) = next.get_mut(i) {
            *slot = seen;
        }
    }
    let mut lower_at = vec![false; old.len()];
    let mut prev: Option<(usize, bool)> = None;
    for (i, c) in old.iter().enumerate() {
        if c.is_ascii_alphabetic() {
            prev = Some((i, c.is_ascii_lowercase()));
        }
        let after = next.get(i).copied().flatten();
        let lower = match (prev, after) {
            (Some((p, lp)), Some((q, lq))) => {
                if i - p <= q - i {
                    lp
                } else {
                    lq
                }
            }
            (Some((_, l)), None) | (None, Some((_, l))) => l,
            (None, None) => false,
        };
        if let Some(slot) = lower_at.get_mut(i) {
            *slot = lower;
        }
    }
    let mut out = String::with_capacity(chunk.len() * 2);
    for (k, b) in chunk.iter().enumerate() {
        for (j, d) in [b >> 4, b & 15].into_iter().enumerate() {
            let digit = char::from_digit(d.into(), 16).unwrap_or('0');
            out.push(if lower_at.get(2 * k + j).copied().unwrap_or(false) { digit } else { digit.to_ascii_uppercase() });
        }
    }
    out
}

/// The fixed part of the tolerance when matching the corners in the OLE data to the frame's. The
/// header holds the same f64 the frame groups print, so they agree to a few ulps. Up to about 1.1e9
/// a fixed tolerance of at most this decides, so that distinct geometry does not match; above that,
/// four ulps of the coordinate (`4 * EPSILON * |x|`) exceed it and decide instead.
const CORNER_EPS: f64 = 1e-6;

/// Transform an OLE2FRAME by `m`: its two corners are mapped through `m` (a DWG save writes the
/// frame's position from these groups), and so are the corners at the start of its OLE data (310
/// groups), which a reader of the saved file may trust instead. The frame stays axis aligned with
/// its upper-left corner first. A matrix that keeps the axes or swaps them (a move, scale, mirror or
/// quarter turn) gives the box of the two mapped corners. Any other turn would collapse that box
/// (a square turned 45° maps its two corners level), so the frame's centre is mapped and its size
/// kept, scaled by `m`'s, its sides swapped when the turn is nearer a quarter turn. Commands refuse
/// a rotation or mirror (see [`ole_frame_accepts`]), but internal callers such as EXPLODE, REFEDIT
/// and paste still apply them, and must leave a consistent frame. A frame with no usable corners is
/// left alone.
pub fn ole_frame_transform(tags: &mut [crate::RawTag], m: &cadcraft_geom::Mat3) {
    let Some([(ix1, x1), (iy1, y1), (ix2, x2), (iy2, y2)]) = ole_corner_groups(tags) else { return };
    let frame = [x1, y1, x2, y2];
    let t = 1e-12 * (m.a.abs() + m.b.abs() + m.c.abs() + m.d.abs());
    let axes_kept = (m.b.abs() <= t && m.c.abs() <= t) || (m.a.abs() <= t && m.d.abs() <= t);
    let (a, b) = if axes_kept {
        (m.apply(Vec2::new(x1, y1)), m.apply(Vec2::new(x2, y2)))
    } else {
        let center = m.apply(Vec2::new((x1 + x2) / 2.0, (y1 + y2) / 2.0));
        // A plain turn keeps the size exactly; cos² + sin² can miss 1 by an ulp or two.
        let s = (m.a * m.d - m.b * m.c).abs().sqrt();
        let scale = if (s - 1.0).abs() < 1e-12 { 1.0 } else { s };
        let (mut w, mut h) = ((x2 - x1).abs() * scale, (y2 - y1).abs() * scale);
        // Where the frame's x axis goes: nearer to y than to x is nearer a quarter turn.
        if m.b.abs() > m.a.abs() {
            std::mem::swap(&mut w, &mut h);
        }
        (center - Vec2::new(w, h) / 2.0, center + Vec2::new(w, h) / 2.0)
    };
    if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return;
    }
    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
    let (ul, lr) = (Vec2::new(lo.x, hi.y), Vec2::new(hi.x, lo.y));
    for (i, v) in [(ix1, ul.x), (iy1, ul.y), (ix2, lr.x), (iy2, lr.y)] {
        if let Some(t) = tags.get_mut(i) {
            t.value = v.to_string();
        }
    }
    ole_data_transform(tags, [ul, Vec2::new(lr.x, ul.y), lr, Vec2::new(ul.x, lr.y)], frame);
}

/// Whether `m` can move an OLE2FRAME: a translation (move, copy, stretch of the whole frame) or a
/// uniform scale with a positive factor, which keep the frame axis aligned and its upper-left corner
/// upper-left.
pub fn ole_frame_accepts(m: &cadcraft_geom::Mat3) -> bool {
    const T: f64 = 1e-12;
    // The tolerance grows with the scale: a matrix built from two angles (ALIGN) leaves rounding noise
    // in b and c of about `scale * 1e-16`.
    let t = T * m.a.abs();
    m.b.abs() < t && m.c.abs() < t && m.a > 0.0 && (m.a - m.d).abs() <= t
}

/// What a single-line text value draws, as the fonts read it.
#[derive(Clone, Copy, Default)]
struct Drawn {
    /// How many characters take room.
    chars: usize,
    /// Whether any of them is underlined, and whether any is overlined.
    underlined: bool,
    overlined: bool,
    /// How far past its advance the box lets the last drawn character's ink run, in stroke
    /// units (0 for every glyph but '\\', which has 0.2; none of the table's needs it).
    last_over: f64,
}

/// What a single-line text value draws, as the fonts read it: a `%%` code is the one character
/// it stands for (`%%d`, `%%p`, `%%c`, `%%%`, `%%nnn`) or none (`%%u` and `%%o`, which turn the
/// underline and the overline on and off for the characters after them), `\U+XXXX` is one
/// character, and invisible formatting characters (joiners, directional marks) take no room.
fn drawn_text(value: &str) -> Drawn {
    let invisible = |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}');
    let chars: Vec<char> = value.chars().collect();
    let (mut i, mut drawn) = (0usize, 0usize);
    // The toggles as they stand, and what the characters drawn so far have had.
    let (mut under, mut over) = (false, false);
    let mut last_over = 0.0f64;
    let mut note = |ch: char| {
        // Room past the advance, per glyph; `no_glyph_inks_past_its_advance` in
        // cadcraft-fonts checks that no other glyph needs any.
        last_over = match ch {
            '\\' => 0.2,
            _ => 0.0,
        };
    };
    let mut out = Drawn::default();
    while let Some(&c) = chars.get(i) {
        let before = drawn;
        let escaped = (c == '\\' && matches!(chars.get(i + 1), Some('U' | 'u')) && chars.get(i + 2) == Some(&'+'))
            .then(|| chars.get(i + 3..i + 7))
            .flatten()
            .filter(|hex| hex.iter().all(char::is_ascii_hexdigit))
            .and_then(|hex| u32::from_str_radix(&hex.iter().collect::<String>(), 16).ok())
            .and_then(char::from_u32);
        if let Some(u) = escaped {
            if !invisible(u) {
                note(u);
            }
            drawn += usize::from(!invisible(u));
            i += 7;
        } else if c == '%' && chars.get(i + 1) == Some(&'%') {
            match chars.get(i + 2).map_or(' ', char::to_ascii_lowercase) {
                'u' => (under, i) = (!under, i + 3),
                'o' => (over, i) = (!over, i + 3),
                'd' | 'p' | 'c' | '%' => {
                    note('\0');
                    (drawn, i) = (drawn + 1, i + 3)
                }
                digit if digit.is_ascii_digit() => {
                    let digits = chars.iter().skip(i + 2).take(3).take_while(|d| d.is_ascii_digit()).count();
                    // Decimal, as the fonts read the code (`%%086` is `V` there too).
                    let ch = chars[i + 2..i + 2 + digits].iter().collect::<String>().parse::<u32>().ok().and_then(char::from_u32).unwrap_or('\0');
                    note(ch);
                    (drawn, i) = (drawn + 1, i + 2 + digits);
                }
                // Not a code: the percent sign is drawn, and the next one is read again.
                _ => {
                    note(c);
                    (drawn, i) = (drawn + 1, i + 1)
                }
            }
        } else {
            if !invisible(c) {
                note(c);
            }
            drawn += usize::from(!invisible(c));
            i += 1;
        }
        if drawn > before {
            (out.underlined, out.overlined) = (out.underlined || under, out.overlined || over);
        }
    }
    Drawn { chars: drawn, last_over, ..out }
}

/// Bounds of a single-line TEXT / ATTDEF / ATTRIB that draws `drawn`, following its
/// justification the same way the renderer places it (the stroke font is about 0.88 of the height
/// per character), its underline and overline included, at the height it is drawn at
/// ([`Drawing::text_height`]). Empty when nothing is drawn.
fn text_box(d: &Drawing, t: &crate::Text, drawn: Drawn) -> Bounds2 {
    use crate::{HAlign, VAlign};
    let sized;
    let t = match d.text_height(t) {
        h if h == t.height => t,
        h => {
            sized = crate::Text { height: h, ..t.clone() };
            &sized
        }
    };
    let len = drawn.chars;
    if len == 0 {
        return Bounds2::EMPTY;
    }
    let natural = t.height * 0.9 * t.width_factor.abs().max(0.01) * len as f64;
    // Justified text (TL, ML and BL too) hangs from its alignment point (DXF group 11).
    let origin = t.justify_point();
    // Aligned and Fit text span their two points (groups 10 and 11) whatever rotation is stored:
    // the line runs from the first to the second, Fit at its own height with its width stretched,
    // Aligned at the height that keeps its proportions. With no second point, or one on the
    // first, they are placed like left-justified text, as the renderer places them.
    let second = t.align_pt.map(|p| p.xy()).filter(|_| matches!(t.halign, HAlign::Aligned | HAlign::Fit));
    let span = second.map(|p| origin.dist(p)).filter(|d| d.is_finite() && *d > 1e-12);
    // The fonts shape with the width factor as it is, not floored like the fallback width above,
    // with 1 when it is unusable, and with a height of 1 when the height is.
    let usable = t.width_factor.is_finite() && t.width_factor.abs() > 1e-6;
    let wf = if usable { t.width_factor.abs() } else { 1.0 };
    let height = if t.height.is_finite() && t.height > 0.0 { t.height } else { 1.0 };
    let shaped = height * 0.9 * wf * len as f64;
    // Fit text is stretched by scaling its width factor by span / shaped width and shaping again.
    // When the scaled factor is one the fonts cannot use (the stored one is, or the span is a tiny
    // part of the text's width), the text is not stretched: it is drawn at a factor of 1.
    // The shaped width here is an estimate, and the fonts decide by their own: it is taken to be
    // within this factor of the estimate. Where the fonts decide by a cutoff, the box is the larger
    // of the two outcomes unless the estimate is clear of the cutoff by this factor.
    const MARGIN: f64 = 4.0;
    let fits = |d: f64| {
        let fitted = wf * d / shaped;
        usable && fitted.is_finite() && fitted > 1e-6 * MARGIN
    };
    let unstretched = height * 0.9 * len as f64;
    // The fonts leave a line of next to no width as it is, neither stretched nor scaled: the same
    // cutoff as theirs, with no margin, since a box scaled for text that is left alone is
    // enormous.
    let no_width = shaped <= 1e-12;
    // The line's advance in stroke units (cap height 6, 1.6 between characters): between
    // the stroke table's smallest and largest advances a character ([`STROKE_ADV_MIN`],
    // [`STROKE_ADV_MAX`], pinned against the table in cadcraft-fonts).
    let len_u = drawn.chars as f64;
    let adv_hi = STROKE_ADV_MAX * len_u + 1.6 * (len_u - 1.0).max(0.0);
    let adv_lo = STROKE_ADV_MIN * len_u + 1.6 * (len_u - 1.0).max(0.0);
    // Aligned text is scaled by span / shaped width, so the narrower the line, the taller it is
    // drawn. The least and most width the stroke font gives this line (the table's extreme
    // advances): the heights from those hold whatever the line is made of, also shrunk into a
    // span shorter than its width.
    let narrowest = height * wf * adv_lo / 6.0;
    let widest = height * wf * adv_hi / 6.0;
    // Justification places by the advance; the box must reach the ink, which can run past
    // it (a backslash has room for 0.2 past its advance), so the placement width and the
    // box's right edge are kept apart.
    let ink_hi = adv_hi + drawn.last_over;
    // past the span: the last glyph's ink over its advance, at the span's scale (the least
    // advance gives the largest scale).
    let past_span = |d: f64| d * (1.0 + drawn.last_over / adv_lo.max(1e-12));
    // Width (placement), the ink's right edge from the line's start, the most and least
    // height the line is drawn at, and its direction.
    let (w, right, h, low, rotation) = match (span, second) {
        (Some(_), Some(p)) if no_width => (shaped, shaped.max(height * wf * ink_hi / 6.0), height, height, origin.angle_to(p)),
        // Unstretched is the larger outcome: a span this near the cutoff is far shorter than the text.
        (Some(d), Some(p)) if t.halign == HAlign::Fit && !fits(d) => {
            (unstretched, unstretched.max(height * ink_hi / 6.0), height, height, origin.angle_to(p))
        }
        (Some(d), Some(p)) if t.halign == HAlign::Fit => (d, past_span(d), height, height, origin.angle_to(p)),
        (Some(d), Some(p)) => (d, past_span(d), height * d / narrowest, height * d / widest, origin.angle_to(p)),
        // Unspanned: placement by the larger of the 0.9-per-character estimate and the
        // advance bound; the box reaches the ink's right edge. The renderer justifies by
        // the actual advance, which the placement estimate can overshoot, so the ink's
        // right edge sits further past the alignment point by that overshoot.
        _ => {
            let hi = height * wf * adv_hi / 6.0;
            let place = natural.max(hi);
            let ink = height * wf * ink_hi / 6.0;
            // Past the alignment point the ink can reach its last glyph's overhang past
            // its advance; the placement overshoot over the advance bound is added back
            // so the box ends there, not at the alignment point.
            let right = match t.halign {
                HAlign::Left | HAlign::Aligned | HAlign::Fit => place.max(ink),
                HAlign::Center | HAlign::Middle => place.max(ink + (place - hi) / 2.0),
                HAlign::Right => place.max(ink + (place - hi)),
            };
            (place, right, t.height, t.height, t.rotation)
        }
    };
    let dx = match t.halign {
        HAlign::Left | HAlign::Aligned | HAlign::Fit => 0.0,
        HAlign::Center | HAlign::Middle => -w / 2.0,
        HAlign::Right => -w,
    };
    // Where the baseline of a line drawn `drawn_h` high lies. Bottom justification lifts the line
    // by a third of the height it is drawn at.
    let baseline = |drawn_h: f64| match (t.halign, t.valign) {
        (HAlign::Middle, _) | (_, VAlign::Middle) => -drawn_h / 2.0,
        (_, VAlign::Baseline) => 0.0,
        (_, VAlign::Bottom) => drawn_h / 3.0,
        (_, VAlign::Top) => -drawn_h,
    };
    // The fonts draw an underline a fifth of the drawn height below the baseline and an overline
    // a fifth of it above the line's top.
    let below = if drawn.underlined { 0.2 } else { 0.0 };
    let above = if drawn.overlined { 1.2 } else { 1.0 };
    // The box from its bottom to its top: it starts where the lowest of the shortest and the
    // tallest possible line would and ends where the highest of the two would.
    let [(b0, t0), (b1, t1)] = [low, h].map(|drawn_h| (baseline(drawn_h) - below * drawn_h, baseline(drawn_h) + above * drawn_h));
    let (y0, y1) = (b0.min(b1), t0.max(t1));
    let local = [Vec2::new(dx, y0), Vec2::new(dx + right, y0), Vec2::new(dx + right, y1), Vec2::new(dx, y1)];
    // Backwards and upside-down text is mirrored about the point it is placed by.
    let (mx, my) = (if t.backwards { -1.0 } else { 1.0 }, if t.upside_down { -1.0 } else { 1.0 });
    Bounds2::from_points(local.map(|p| origin + Vec2::new(p.x * mx, p.y * my).rotate(rotation)))
}

/// Whether `e` is a point on the layer Defpoints (the name in any case), as the block of a
/// dimension holds the dimension's definition points. The reference app selects a dimension and a
/// block reference by such a point of its block whatever a viewport freezes, the layer Defpoints
/// too, where a line on that layer follows the viewport. So a selection through a viewport counts
/// such a part of a block ([`ViewportBounds`]); the viewport itself does not draw it.
pub fn point_on_defpoints(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Point(_)) && e.common.layer.eq_ignore_ascii_case("Defpoints")
}

/// Whether an entity inside a block definition shows: its own invisible flag and its layer count,
/// as when drawing. Dimensional constraints of dynamic blocks (layer `*ADSK_CONSTRAINTS`) and the
/// entities a visibility state hides are invisible this way, and they sit far from the block's
/// geometry in real drawings. Layer "0" takes the insert's layer, which the caller has checked.
/// `count.off_counts`: a layer turned off counts too, as in the drawing's extents ([`extent_bounds`]).
/// `frozen`: the layers frozen in the layout viewport measured through ([`ViewportBounds`]); a
/// point on the layer Defpoints counts whatever that viewport freezes ([`point_on_defpoints`]).
/// A block reference on a layer that is off counts, as it still draws what its block has on
/// layers of their own; a frozen one doesn't. What it has on layer "0" takes its layer and stays
/// hidden ([`Counting::zero_hidden`]).
fn in_block_visible(d: &Drawing, e: &Entity, count: Counting, frozen: &[String]) -> bool {
    let frozen: &[String] = if point_on_defpoints(e) { &[] } else { frozen };
    // A reference is walked whatever hides its layer 0 here: on layer "0" it takes the layer that
    // hides it, but what it has on layers of their own still draws.
    let count = if matches!(e.kind, EntityKind::Insert(_)) { Counting { off_counts: true, zero_hidden: false, ..count } } else { count };
    // Attribute definitions are not drawn in an insert (its attribs are, see below), except
    // constant ones, which the insert's bounds add on their own.
    !matches!(e.kind, EntityKind::AttDef(_)) && e.common.visible && layer_counts(d, &e.common.layer, count, frozen)
}

/// Which layers count in a measure.
#[derive(Clone, Copy)]
struct Counting {
    /// A layer turned off counts too, as in the drawing's extents ([`extent_bounds`]).
    off_counts: bool,
    /// Layer "0" does not count: the objects of a block reference on it take the layer of the
    /// reference, which is off and hides them (the renderer still draws the reference's objects
    /// on layers of their own). Never set when `off_counts` is.
    zero_hidden: bool,
    /// The measured MTEXT itself is its frame, without room for ink outside it ([`frame_bounds`]).
    frame_only: bool,
}

impl Counting {
    const DRAWN: Counting = Counting { off_counts: false, zero_hidden: false, frame_only: false };
    const EXTENTS: Counting = Counting { off_counts: true, ..Counting::DRAWN };

    /// What counts inside block reference `e`, in a measure that counts `self` where `e` is: the
    /// layer "0" of its objects is `e`'s layer, hidden when that is turned off and the measure
    /// leaves such layers out; on layer "0" itself `e` takes the hidden state of where it is.
    fn inside(self, d: &Drawing, e: &Entity) -> Counting {
        if self.off_counts {
            return self;
        }
        let zero_hidden = if e.common.layer == "0" { self.zero_hidden } else { d.layer(&e.common.layer).is_some_and(|l| !l.on) };
        Counting { zero_hidden, ..self }
    }

    /// The box of one part of a block or a proxy as it goes into the whole: in the drawing's
    /// extents a box that is not finite is left out here too ([`Drawing::extents`]). Joined and
    /// then placed, it would lose only its infinite corners and leave a box that looks finite.
    fn framed(self, part: Bounds2) -> Bounds2 {
        if self.off_counts && !(part.min.is_finite() && part.max.is_finite()) { Bounds2::EMPTY } else { part }
    }
}

/// Whether what lies on `layer` inside an insert counts: layer "0" takes the insert's layer, which
/// the caller has checked, so it counts unless `count` says the insert's layer hides it
/// ([`Counting::zero_hidden`]); a frozen layer never counts, one turned off only with
/// `off_counts`. Nor does one of the layers in `frozen`, those frozen in the layout viewport
/// measured through, which does not draw them (the names compared as the renderer compares them).
fn layer_counts(d: &Drawing, layer: &str, count: Counting, frozen: &[String]) -> bool {
    if layer == "0" {
        return !count.zero_hidden;
    }
    d.layer(layer).is_none_or(|l| !l.frozen && (l.on || count.off_counts)) && !frozen_in(frozen, layer)
}

/// Whether `layer` is one of the layers in `frozen`, those frozen in a layout viewport (the names
/// compared as the renderer compares them).
fn frozen_in(frozen: &[String], layer: &str) -> bool {
    frozen.iter().any(|f| f.eq_ignore_ascii_case(layer))
}

/// The layer an insert's attribute draws on, as the renderer takes it: its own, else its
/// definition's, from the block's definitions by tag `defs` (layer "0" being the insert's).
fn attrib_layer<'a>(defs: Option<&BTreeMap<TagKey<'a>, &'a Entity>>, a: &'a crate::Attrib) -> &'a str {
    a.props.layer.as_deref().unwrap_or_else(|| defs.and_then(|defs| defs.get(&TagKey(&a.tag))).map_or("0", |be| be.common.layer.as_str()))
}

/// The bounds of a block's contents, in block coordinates: its geometry, which every reference to
/// the block shows, and the value of each constant attribute definition ATTMODE shows, by tag, which
/// only a block reference draws (a dimension's block does not), and only when the reference
/// carries no attribute of that tag. They are kept apart so that the one cache serves every
/// reference, whichever asks first. Also the block's attribute definitions by tag, for the layer
/// of an attribute that has none of its own.
struct Contents<'a> {
    geometry: Bounds2,
    constants: Vec<(&'a str, Bounds2)>,
    defs: BTreeMap<TagKey<'a>, &'a Entity>,
}

impl Contents<'_> {
    /// What reference `ins` shows of the block: its geometry and the constant values `ins` has
    /// no attribute for (that attribute is drawn instead, and counted with the attributes).
    fn in_reference(&self, ins: &crate::Insert) -> Bounds2 {
        if self.constants.is_empty() {
            return self.geometry;
        }
        // The reference's tags are gathered once, not scanned again for each constant (#1923).
        let carried = ins.attribs_by_tag();
        self.constants.iter().filter(|(tag, _)| !carried.contains_key(&TagKey(tag))).fold(self.geometry, |b, (_, c)| b.union(c))
    }
}

/// The [`Contents`] measured so far, by block name, depth and whether layer "0" is hidden in them
/// ([`Counting::zero_hidden`]).
type Blocks<'a> = HashMap<(&'a str, usize, bool), Contents<'a>>;

/// [`Contents`] of `blk` referenced at `depth`, measured once and kept in `blocks`: the parts that
/// count there ([`in_block_visible`], and a constant value by its layer as [`layer_counts`] says),
/// so those on a layer in `frozen` are left out ([`bounds_in`] says what the maps hold and why the
/// depth and whether layer "0" is hidden are part of the key).
fn contents<'a, 'm>(
    d: &'a Drawing,
    blk: &'a crate::Block,
    depth: usize,
    blocks: &'m mut Blocks<'a>,
    in_drawing: &mut Blocks<'a>,
    scope: Scope<'_>,
    frozen: &[String],
) -> Option<&'m Contents<'a>> {
    let key = (blk.name.as_str(), depth, scope.count.zero_hidden);
    if !blocks.contains_key(&key) {
        let mut c = Contents { geometry: Bounds2::EMPTY, constants: Vec::new(), defs: blk.attdefs_by_tag() };
        // ATTMODE, as the renderer applies it to a constant value: 0 shows none, 1 the visible
        // ones, 2 all of them.
        let attmode = d.header.i64("ATTMODE", 1);
        for be in blk.entities.iter() {
            match &be.kind {
                EntityKind::AttDef(a)
                    if a.constant
                        && attmode != 0
                        && (!a.invisible || attmode == 2)
                        && be.common.visible
                        && layer_counts(d, &be.common.layer, scope.count, frozen) =>
                {
                    let field = scope.tab.and_then(|tab| Some((d.foreign.text_field(be.handle)?, tab)));
                    c.constants.push((a.tag.as_str(), constant_box(d, a, be.common.matches_layout_orientation(), field)));
                }
                _ if in_block_visible(d, be, scope.count, frozen) => {
                    let part = bounds_in(d, be, depth + 1, blocks, in_drawing, scope, frozen);
                    c.geometry = c.geometry.union(&scope.count.framed(part));
                }
                _ => {}
            }
        }
        blocks.insert(key, c);
    }
    blocks.get(&key)
}

/// [`Contents`] of the block `blk`, referenced at `depth`, as the drawing shows them: no viewport's
/// frozen layers are left out. For a clipped reference measured through a viewport ([`bounds_in`]).
/// `in_drawing` keeps them, apart from that viewport's own block bounds.
fn drawing_contents<'a, 'm>(
    d: &'a Drawing,
    blk: &'a crate::Block,
    depth: usize,
    scope: Scope<'_>,
    in_drawing: &'m mut Blocks<'a>,
) -> Option<&'m Contents<'a>> {
    // With no layer left out, the measure never asks for the drawing's boxes itself.
    contents(d, blk, depth, in_drawing, &mut HashMap::new(), scope, &[])
}

/// The box of a constant attribute definition's value, as a block reference draws it: upright
/// when the definition matches the layout's orientation, like other text (#2498), and showing
/// what its CTAB `field` shows on the tab measured.
fn constant_box(d: &Drawing, a: &crate::Attrib, upright: bool, field: Option<(crate::field::TextField, &str)>) -> Bounds2 {
    let turn = |r: f64| if upright { 0.0 } else { r };
    match a.multiline_text() {
        Some(mut m) => {
            if let Some(contents) = field.and_then(|(f, tab)| f.in_contents(&m.contents, tab)) {
                m.contents = contents;
            }
            if blank(&m.contents) {
                return Bounds2::EMPTY;
            }
            mtext_box(d, &crate::MText { rotation: turn(m.rotation), ..m })
        }
        None => {
            let shown = field.and_then(|(f, tab)| f.text_for(&a.text.value, tab));
            let value = shown.as_deref().unwrap_or(&a.text.value);
            if blank(value) {
                return Bounds2::EMPTY;
            }
            text_box(d, &crate::Text { rotation: turn(a.text.rotation), ..a.text.clone() }, drawn_text(value))
        }
    }
}

/// A text that draws no glyph (empty, or only blanks and non-breaking spaces) takes no room.
fn blank(s: &str) -> bool {
    s.replace("\\~", " ").chars().all(char::is_whitespace)
}

/// Approximate box of an MTEXT, from its attachment point, its shown runs (each at its own height,
/// width, tracking and obliquing, by its style and inline codes) and where its paragraphs are aligned
/// in the wrap width, at the height it is laid out at ([`Drawing::mtext_height`]).
fn mtext_box(d: &Drawing, t: &crate::MText) -> Bounds2 {
    mtext_box_with(d, t, true)
}

fn mtext_box_with(d: &Drawing, t: &crate::MText, ink: bool) -> Bounds2 {
    let sized;
    let t = match d.mtext_height(t) {
        h if h == t.height => t,
        h => {
            sized = crate::MText { height: h, ..t.clone() };
            &sized
        }
    };
    // Measure the text the MTEXT shows: inline codes (`{\fArial|b0;...}`, `\H0.8x;`) draw nothing, and a text
    // with nothing to show takes no room, wherever the MTEXT comes from (entity, attribute, leader).
    if cadcraft_geom::is_blank_mtext(&t.contents) {
        return Bounds2::EMPTY;
    }
    // Per shown character: the widest glyph's footprint, its advance plus the 1.6 gap, in cap
    // heights ([`STROKE_ADV_MAX`] + 1.6, over the 6.0 cap height). It covers every glyph's ink:
    // the widest stroke glyph ('m') plus its gap is over one cap-height, so anything less cuts the
    // widest glyphs out of the box, and spatial picking then rejects points on those strokes
    // before testing glyph geometry. The style's width factor and inline codes scale the runs, as the
    // layout does. East Asian wide characters take more ([`cadcraft_geom::mtext_size`]).
    let (width_factor, oblique) = d.text_style(&t.style).map_or((1.0, 0.0), |s| (s.width_factor, s.oblique));
    let setting = cadcraft_geom::MTextSetting {
        height: t.height,
        advance: (STROKE_ADV_MAX + 1.6) / 6.0,
        line_spacing: t.line_spacing,
        line_spacing_exact: t.line_spacing_exact,
        width_factor,
        oblique,
        column: t.width,
        column_heights: t.columns.as_ref().map_or(&[], |c| c.dynamic_heights()),
    };
    let cadcraft_geom::MTextSize {
        width: estimate,
        word,
        height: mut h,
        mut rise,
        mut fall,
        offset,
        lean_left,
        lean_right,
        attached,
        placed,
        columns,
    } = cadcraft_geom::mtext_size(&t.contents, &setting);
    if t.width > 0.0 {
        // A text with a wrap width is never boxed shorter than one plain-height line per paragraph,
        // whatever heights its inline codes set.
        let lines = cadcraft_geom::plain_mtext(&t.contents).split('\n').count().max(1);
        h = h.max(t.height * 1.66 * lines as f64);
    }
    // The wrap width only narrows the box: a garbage width must not stretch the drawing extents (#2465).
    // Indents and tab stops add to the text's own width. A word wider than the column is drawn past it.
    let shown = estimate + offset;
    let mut w = match t.width {
        column if column > 0.0 => column.max(word + offset).min(shown),
        _ => shown,
    }
    // Finite, so that a share of 0 of it is 0.
    .min(f64::MAX);
    // How far the attachment point is along the box, as a share of its width.
    let anchor = match t.attach {
        2 | 5 | 8 => 0.5,
        3 | 6 | 9 => 1.0,
        _ => 0.0,
    };
    let mut x0 = -anchor * w;
    let mut x1 = x0 + w;
    // A paragraph aligned to another side than the attachment is drawn there in the wrap column, so
    // the box reaches from the leftmost place a line takes to the rightmost. Measured from the
    // anchor, a line that stays on the attachment's side is free of the column's width.
    if let Some((low, high)) = placed.filter(|_| t.width > 0.0 && t.width.is_finite()) {
        let (low, high) = if attached { (low.min(anchor), high.max(anchor)) } else { (low, high) };
        // The left end of a line as wide as the box, by its share of the spare width; a line wider
        // than its column has none, and reaches past it the other way.
        let start = |share: f64| (share - anchor) * t.width - share * w;
        x0 = start(low).min(start(high));
        x1 = start(low).max(start(high)) + w;
    }
    if let Some(c) = t.columns.as_ref().filter(|_| t.width > 0.0) {
        // Columns side by side, the text flowing down each in turn; a word wider than its column is
        // drawn past the first or the last one as it is past a single one.
        let left = (-anchor * t.width - x0).max(0.0);
        let right = (x1 - (1.0 - anchor) * t.width).max(0.0);
        // A DXF can give the actual count. The JSON and interactive defaults (1 and 2) can
        // fall short, so keep the stored count as a minimum and allow the text to fill more.
        w = c.width_of(columns.max(usize::from(c.count)), t.width);
        h = if c.max_height() > 0.0 { c.max_height() } else { h };
        (rise, fall) = (0.0, 0.0);
        x0 = -anchor * w - left;
        x1 = (1.0 - anchor) * w + right;
    }
    // Oblique ink leans past the ends of its line.
    let (rise, fall, lean_left, lean_right) = if ink { (rise, fall, lean_left, lean_right) } else { (0.0, 0.0, 0.0, 0.0) };
    x0 -= lean_left;
    x1 += lean_right;
    let top = match t.attach {
        4..=6 => h / 2.0,
        7..=9 => h,
        _ => 0.0,
    };
    let o = t.insert.xy();
    // Tall glyphs and runs may rise above the block's top, and descenders and underlines fall below its bottom, without moving the attachment.
    let pts = [Vec2::new(x0, top + rise), Vec2::new(x1, top + rise), Vec2::new(x1, top - h - fall), Vec2::new(x0, top - h - fall)]
        .map(|p| o + p.rotate(t.rotation));
    Bounds2::from_points(pts)
}

/// How a box is measured: whether block contents on layers turned off count (the drawing's
/// extents), and the tab whose name a CTAB field shows ([`crate::field`]; `None`: the text the
/// field cached). The block bounds a measure keeps belong to one scope.
#[derive(Clone, Copy)]
struct Scope<'t> {
    count: Counting,
    tab: Option<&'t str>,
}

/// The box of what `e` draws (block contents on layers turned off left out).
pub fn entity_bounds(d: &Drawing, e: &Entity, depth: usize) -> Bounds2 {
    bounds_of(d, e, depth, Scope { count: Counting::DRAWN, tab: None }, &[], &mut HashMap::new(), &mut HashMap::new())
}

/// The box `e` takes in the drawing's extents: as [`entity_bounds`], but block contents on a layer
/// turned off count, as AutoCAD 2024's ZOOM Extents counts them (a frozen layer's do not).
pub fn extent_bounds(d: &Drawing, e: &Entity) -> Bounds2 {
    bounds_of(d, e, 0, Scope { count: Counting::EXTENTS, tab: None }, &[], &mut HashMap::new(), &mut HashMap::new())
}

/// The box of `e`'s frame, for placing what takes its place: [`entity_bounds`], but an MTEXT
/// without the room its box allows outside the frame for tall glyphs, descenders and slanted ink.
pub fn frame_bounds(d: &Drawing, e: &Entity) -> Bounds2 {
    let count = Counting { frame_only: true, ..Counting::DRAWN };
    bounds_of(d, e, 0, Scope { count, tab: None }, &[], &mut HashMap::new(), &mut HashMap::new())
}

/// The bounds of block contents measured so far, kept across the entities of one unchanged
/// drawing. Measuring many entities with [`entity_bounds_cached`] or [`extent_bounds_cached`]
/// and one cache measures each block definition once per depth (and per hidden state of its layer "0") for all of them; a fresh cache per
/// entity would measure a block again for every reference to it, R references to a block of B
/// entities costing R x B (CWE-407). Use a cache only while the drawing it measured is unchanged.
/// A cache made with [`BlockBoundsCache::on_tab`] measures the texts with CTAB fields as they
/// read on that tab, which the bounds it keeps are of.
#[derive(Default)]
pub struct BlockBoundsCache<'a> {
    /// By block name, depth and hidden layer "0", block contents on layers turned off left out ([`entity_bounds`]).
    drawn: Blocks<'a>,
    /// The same with those contents counted ([`extent_bounds`]).
    extents: Blocks<'a>,
    /// The tab the texts are measured on.
    tab: Option<String>,
}

impl BlockBoundsCache<'_> {
    /// A cache measuring on the tab named `tab` (`Model`, or the layout's name): a text with a
    /// CTAB field takes the room of the name it shows there.
    pub fn on_tab(tab: &str) -> Self {
        BlockBoundsCache { tab: Some(tab.to_string()), ..Self::default() }
    }
}

/// [`entity_bounds`] reusing the block bounds `cache` holds from earlier calls on drawing `d`.
pub fn entity_bounds_cached<'a>(d: &'a Drawing, e: &Entity, depth: usize, cache: &mut BlockBoundsCache<'a>) -> Bounds2 {
    let scope = Scope { count: Counting::DRAWN, tab: cache.tab.as_deref() };
    bounds_of(d, e, depth, scope, &[], &mut cache.drawn, &mut HashMap::new())
}

/// [`extent_bounds`] reusing the block bounds `cache` holds from earlier calls on drawing `d`.
pub fn extent_bounds_cached<'a>(d: &'a Drawing, e: &Entity, cache: &mut BlockBoundsCache<'a>) -> Bounds2 {
    let scope = Scope { count: Counting::EXTENTS, tab: cache.tab.as_deref() };
    bounds_of(d, e, 0, scope, &[], &mut cache.extents, &mut HashMap::new())
}

/// The boxes of what one layout viewport draws: [`entity_bounds`] with the block contents on the
/// layers frozen in that viewport left out, as the viewport leaves them out when it draws. It
/// keeps the block bounds it has measured, as a [`BlockBoundsCache`] does, so use one only while
/// the drawing it measured is unchanged. The layers belong to it, so the bounds measured through
/// one viewport never answer for another. Two things a selection counts whatever the viewport
/// draws stay in: a clipped reference (XCLIP) is selected by its boundary, so it keeps the box the
/// drawing gives it, and a dimension by its definition points, which its block holds as points on
/// the layer Defpoints, so such a point counts in any block ([`point_on_defpoints`]).
pub struct ViewportBounds<'a> {
    /// The layers frozen in the viewport.
    frozen: &'a [String],
    /// By block name, depth and hidden layer "0", the box of the block contents the viewport draws.
    blocks: Blocks<'a>,
    /// The same with no layer of the viewport left out: the box the drawing gives the contents,
    /// which a clipped reference keeps.
    in_drawing: Blocks<'a>,
    /// The tab the texts are measured on ([`BlockBoundsCache::on_tab`]).
    tab: Option<String>,
}

impl<'a> ViewportBounds<'a> {
    /// For a viewport that freezes the layers in `frozen` (none: the drawing as it shows anywhere).
    pub fn new(frozen: &'a [String]) -> Self {
        ViewportBounds { frozen, blocks: HashMap::new(), in_drawing: HashMap::new(), tab: None }
    }

    /// Measuring the texts as they read on the tab named `tab` ([`BlockBoundsCache::on_tab`]).
    #[must_use]
    pub fn on_tab(mut self, tab: &str) -> Self {
        // Block boxes are kept by name and depth: those of another tab do not answer for this one.
        if self.tab.as_deref() != Some(tab) {
            self.blocks.clear();
            self.in_drawing.clear();
        }
        self.tab = Some(tab.to_string());
        self
    }

    /// The tab the texts are measured on ([`ViewportBounds::on_tab`]).
    pub fn tab(&self) -> Option<&str> {
        self.tab.as_deref()
    }

    /// The layers frozen in the viewport.
    pub fn frozen(&self) -> &'a [String] {
        self.frozen
    }

    /// Whether the viewport leaves `part` out for its layer. `part` is an entity of the block
    /// that an object the viewport draws is drawn from (a block reference, a dimension, a
    /// multileader), and it is left out when its layer is frozen in the viewport, as in the
    /// boxes above. A part on layer 0 never is: it takes the layer of the object, which the
    /// caller has checked. What the drawing itself hides (a layer frozen for the whole drawing
    /// or turned off) is not looked at here.
    pub fn leaves_out(&self, part: &Entity) -> bool {
        part.common.layer != "0" && frozen_in(self.frozen, &part.common.layer)
    }

    /// The box of what the viewport draws of `e`. Like [`entity_bounds`] it does not look at the
    /// layer `e` itself is on: whether the viewport draws `e` at all is the caller's to check.
    pub fn entity_bounds(&mut self, d: &'a Drawing, e: &Entity) -> Bounds2 {
        let scope = Scope { count: Counting::DRAWN, tab: self.tab.as_deref() };
        bounds_of(d, e, 0, scope, self.frozen, &mut self.blocks, &mut self.in_drawing)
    }
}

/// The box of `e` at `depth` with the block bounds in `blocks` and `in_drawing`: [`bounds_in`], a
/// top-level annotative object measured as it draws.
fn bounds_of<'a>(
    d: &'a Drawing,
    e: &Entity,
    depth: usize,
    scope: Scope<'_>,
    frozen: &[String],
    blocks: &mut Blocks<'a>,
    in_drawing: &mut Blocks<'a>,
) -> Bounds2 {
    // A top-level annotative object measures as it draws at the current annotation scale.
    // The layer of `e` itself is the caller's to check. What is on layer "0" where a block
    // reference is, an attribute set on it or the contents of a reference that is on it, is hidden
    // when that layer is. A reference made up only to be measured (a multileader's block, which
    // draws on the leader's layer) is not an object of the drawing and is on no layer.
    let zero_hidden = !scope.count.off_counts
        && depth == 0
        && matches!(e.kind, EntityKind::Insert(_))
        && (d.layer("0").is_some_and(|l| !l.visible()) || frozen_in(frozen, "0"))
        && d.entity(e.handle).is_some();
    let scope = Scope { count: Counting { zero_hidden, ..scope.count }, ..scope };
    if depth == 0 {
        match d.anno_draw(e) {
            crate::AnnoDraw::Plain => {}
            crate::AnnoDraw::Hidden => return Bounds2::EMPTY,
            crate::AnnoDraw::Scaled { factor, by } => {
                return bounds_in(d, &d.anno_placed(e, factor, by), 0, blocks, in_drawing, scope, frozen);
            }
        }
    }
    bounds_in(d, e, depth, blocks, in_drawing, scope, frozen)
}

/// The bounds of a record kept as read that draws something: a proxy as its proxy graphics draw
/// (layer 0 in them is the proxy's layer), each at the next depth as a block's contents are, and an
/// OLE2FRAME as its frame. Measured through a viewport, the proxy graphics on a layer `frozen`
/// there are left out as a block's parts are ([`in_block_visible`]), and a reference among them
/// takes its boxes from `blocks` and `in_drawing` as any other does ([`bounds_in`]).
fn unknown_bounds<'a>(
    d: &'a Drawing,
    u: &crate::Unknown,
    depth: usize,
    blocks: &mut Blocks<'a>,
    in_drawing: &mut Blocks<'a>,
    scope: Scope<'_>,
    frozen: &[String],
) -> Bounds2 {
    // An OLE object whose picture the drawing holds is drawn as that picture, over its frame, and not as its proxy
    // graphics (the render crate draws it so).
    // The frame has to be a valid one (corners), as in the drawing, and the proxy has to exist: with none of it there is
    // nothing to hash.
    let frame = ole_frame(&u.tags).filter(|_| u.is_ole_frame());
    let pictured = frame.is_some() && !u.graphics.is_empty() && has_ole_picture(d, u);
    if u.graphics.is_empty() || pictured {
        return frame.map_or(Bounds2::EMPTY, Bounds2::from_points);
    }
    if depth >= MAX_BLOCK_DEPTH {
        return Bounds2::EMPTY;
    }
    u.graphics
        .iter()
        .filter(|g| in_block_visible(d, g, scope.count, frozen))
        .fold(Bounds2::EMPTY, |b, g| b.union(&scope.count.framed(bounds_in(d, g, depth + 1, blocks, in_drawing, scope, frozen))))
}

/// Bounds of a block reference (`Insert`), including any active XCLIP boundary, grid array, and
/// visible attributes ([`bounds_in`] says what the maps, `count` and `frozen` are). Anything
/// other than a block reference has none.
fn insert_bounds<'a>(
    d: &'a Drawing,
    e: &Entity,
    depth: usize,
    blocks: &mut Blocks<'a>,
    in_drawing: &mut Blocks<'a>,
    scope: Scope<'_>,
    frozen: &[String],
) -> Bounds2 {
    let EntityKind::Insert(ins) = &e.kind else {
        return Bounds2::EMPTY;
    };
    if depth >= MAX_BLOCK_DEPTH {
        return Bounds2::EMPTY;
    }
    // A reference to a missing block (an unloaded xref, a purged definition) or to an empty
    // one draws nothing, so it contributes nothing: ZOOM Extents must not fly off to its
    // insertion point. Attributes below still count, and so does an active XCLIP boundary
    // where it is selectable or drawn (see below).
    let mut b = Bounds2::EMPTY;
    let mut defs = None;
    let mut clipped = false;
    // What the reference's layer hides of its block's layer "0".
    let inside = Scope { count: scope.count.inside(d, e), ..scope };
    if let Some(blk) = d.block(&ins.block) {
        let m = ins.transform(blk.base.xy());
        let c = contents(d, blk, depth, blocks, in_drawing, inside, frozen);
        defs = c.map(|c| &c.defs);
        let mut inner = c.map_or(Bounds2::EMPTY, |c| c.in_reference(ins));
        // XCLIP: the reference app selects a clipped reference by its boundary whatever a
        // viewport draws inside it, so a clipped reference keeps the box the drawing gives it.
        if !frozen.is_empty()
            && let Some(c) = ins.clip.as_ref().filter(|c| c.active())
            && (c.inverted || inner.is_empty())
        {
            inner = drawing_contents(d, blk, depth, inside, in_drawing).map_or(Bounds2::EMPTY, |c| c.in_reference(ins));
        }
        b = if inner.is_empty() { Bounds2::EMPTY } else { Bounds2::from_points(inner.corners().map(|c| m.apply(c))) };
        // XCLIP: an active boundary is itself selectable (even when every block part is
        // hidden) and its box is part of the reference's bounds (for an inverted clip,
        // unioned with the block's). The drawing's extents count only what is drawn: with
        // XCLIPFRAME 0 the frame is not. Nor is the frame of a reference whose layer "0" is
        // hidden (a nested one that takes a layer that is off), and it is not picked either.
        // Where the frame does not count, the box only replaces drawn contents.
        if let Some(c) = ins.clip.as_ref().filter(|c| c.active()) {
            let outline: Vec<Vec2> = c.polygon().into_iter().map(|p| m.apply(p)).collect();
            let cb = Bounds2::from_points(outline.iter().copied());
            // One the reference's scale flattens cuts nothing: the renderer refuses an outline
            // with no area or a width or height of 1e-12 or less, and draws the attributes whole.
            let cuts = !c.inverted && cadcraft_geom::shoelace(&outline).abs() > 1e-18 && cb.width() > 1e-12 && cb.height() > 1e-12;
            let frame_counts = if scope.count.off_counts { d.header.i64("XCLIPFRAME", 2) != 0 } else { !inside.count.zero_hidden };
            if frame_counts {
                b = if c.inverted { b.union(&cb) } else { cb };
                clipped = cuts;
            } else if !c.inverted && !b.is_empty() {
                b = cb;
                clipped = cuts;
            }
        }
    }
    // The attributes are cut by the clip too, so its boundary holds what they show.
    let mut nth: HashMap<String, usize> = HashMap::new();
    for a in &ins.attribs {
        let n = nth.entry(a.tag.trim().to_ascii_uppercase()).or_insert(0);
        let index = *n;
        *n += 1;
        // An attribute set on layer "0" itself is on layer 0 where its reference is, not on
        // the reference's layer (as the renderer draws it).
        let at = if a.props.layer.is_some() { scope.count } else { inside.count };
        if !clipped && !a.invisible && layer_counts(d, attrib_layer(defs, a), at, frozen) {
            // A CTAB field (a title block's sheet name) takes the room of what it shows.
            let field = scope.tab.and_then(|tab| Some((d.foreign.attrib_field(e.handle, &a.tag, index)?, tab)));
            b = b.union(&match a.multiline_text() {
                Some(m) => {
                    let shown = field.and_then(|(f, tab)| f.in_contents(&m.contents, tab));
                    mtext_box(d, &crate::MText { contents: shown.unwrap_or_else(|| m.contents.clone()), ..m })
                }
                None => {
                    let shown = field.and_then(|(f, tab)| f.text_for(&a.text.value, tab));
                    text_box(d, &a.text, drawn_text(shown.as_deref().unwrap_or(&a.text.value)))
                }
            });
        }
    }
    if (ins.cols > 1 || ins.rows > 1) && !b.is_empty() {
        // The grid's four corner copies (as many as are drawn): turned, the far corner
        // alone misses the side ones.
        let (rows, cols) = ins.array_size();
        let (last_row, last_col) = (rows.saturating_sub(1), cols.saturating_sub(1));
        let one = b;
        for (r, c) in [(0, last_col), (last_row, 0), (last_row, last_col)] {
            let off = ins.copy_offset(r, c);
            b = b.union(&Bounds2::from_points(one.corners().map(|p| p + off)));
        }
    }
    b
}

/// [`entity_bounds`] with the bounds of block contents (in block coordinates) already computed,
/// by block name and depth: every further reference to a block at that depth (and hidden state) reuses them instead of
/// expanding the block again, so nested or self-referencing blocks cost at most one pass over each
/// definition per depth instead of one per reference (which grows exponentially with the nesting
/// depth). The depth is part of the key because [`MAX_BLOCK_DEPTH`] cuts a deep visit short: its
/// bounds must not stand in for a shallower reference to the same block (#706); so is whether layer
/// "0" is hidden ([`Counting::zero_hidden`]), as a reference on a layer that is off measures its
/// block without what is on layer "0", which another reference to the block counts. The bounds in
/// `blocks` depend on `off_counts` and on `frozen` (see [`layer_counts`]), so one map goes with
/// one value of each. `in_drawing` is the map that goes with the same `off_counts` and no frozen
/// layer: a measure through a viewport takes from it the box the drawing gives the block of a
/// clipped reference ([`drawing_contents`]). A measure with no frozen layer does not use it.
fn bounds_in<'a>(
    d: &'a Drawing,
    e: &Entity,
    depth: usize,
    blocks: &mut Blocks<'a>,
    in_drawing: &mut Blocks<'a>,
    scope: Scope<'_>,
    frozen: &[String],
) -> Bounds2 {
    // Only what is measured itself: block contents keep their room, so the cached boxes stay one kind.
    let ink = !(scope.count.frame_only && depth == 0);
    match &e.kind {
        EntityKind::Table(t) if t.is_broken() => t.bounds(),
        // Text that matches the layout's orientation is drawn upright (#2498).
        EntityKind::Text(t) => {
            // A CTAB field takes the room of the name it shows on the tab measured.
            let shown = scope.tab.and_then(|tab| d.foreign.text_field(e.handle)?.text_for(&t.value, tab));
            let value = shown.as_deref().unwrap_or(&t.value);
            // Blank by what it shows: an empty text with a field still draws the tab's name.
            if blank(value) {
                return Bounds2::EMPTY;
            }
            let drawn = drawn_text(value);
            let rotation = if e.common.matches_layout_orientation() { 0.0 } else { t.rotation };
            text_box(d, &crate::Text { rotation, ..t.clone() }, drawn)
        }
        EntityKind::MText(t) => {
            let shown = scope.tab.and_then(|tab| d.foreign.text_field(e.handle)?.in_contents(&t.contents, tab));
            let rotation = if e.common.matches_layout_orientation() { 0.0 } else { t.rotation };
            let contents = shown.unwrap_or_else(|| t.contents.clone());
            if cadcraft_geom::is_blank_mtext(&contents) {
                return Bounds2::EMPTY;
            }
            mtext_box_with(d, &crate::MText { rotation, contents, ..t.clone() }, ink)
        }
        EntityKind::AttDef(a) => text_box(d, &a.text, drawn_text(&a.tag)),
        EntityKind::Insert(_) => insert_bounds(d, e, depth, blocks, in_drawing, scope, frozen),
        EntityKind::Dimension(dm) => {
            let pts: Vec<Vec2> = match dm.kind {
                crate::DimKind::Linear { .. } | crate::DimKind::Aligned | crate::DimKind::ArcLength => vec![dm.defpt.xy(), dm.p13.xy(), dm.p14.xy()],
                crate::DimKind::Radius | crate::DimKind::Diameter => vec![dm.defpt.xy(), dm.p15.xy()],
                crate::DimKind::Angular3P => vec![dm.defpt.xy(), dm.p13.xy(), dm.p14.xy(), dm.p15.xy()],
                crate::DimKind::Angular => vec![dm.defpt.xy(), dm.p13.xy(), dm.p14.xy(), dm.p15.xy(), dm.p16.xy()],
                crate::DimKind::Ordinate { .. } => vec![dm.p13.xy(), dm.p14.xy()],
            };
            let mut b = Bounds2::from_points(pts);
            if dm.user_text_pos {
                b.add(dm.text_mid.xy());
            }
            // Room for text and arrows.
            // The same scale the dimension's geometry uses.
            let th = d
                .dim_style(&dm.style)
                .map(|s| {
                    let s = s.with_overrides(&dm.overrides);
                    let scale = s.effective_scale(d.header.f64("DIMSCALE", 1.0));
                    match d.text_style(&s.text_style).map_or(0.0, |t| t.height) {
                        // The text is drawn at the height its text style fixes, which DIMTXT and
                        // the scale don't change. The arrows are still scaled, and so is the reach
                        // of the extension lines past the dimension line, which has to fit in the
                        // 2.5 heights of room below.
                        fixed if fixed > 0.0 => fixed.max(s.arrow_size * scale).max(s.ext_extend * scale / 2.5),
                        _ => s.text_height * scale,
                    }
                })
                .unwrap_or(0.18 * d.header.f64("DIMSCALE", 1.0).max(1e-9));
            b = b.expand(th * 2.5);
            if let Some(blk) = dm.block.as_ref().and_then(|n| d.block(n))
                && depth < MAX_BLOCK_DEPTH
            {
                // Reuse the shared block-bounds cache (as the Insert branch does) so a dimension
                // block with branching or self-referencing children costs one pass per definition
                // per depth, not one per reference (which grows exponentially) (CWE-400).
                // Its layer 0 is the dimension's own layer, as the renderer draws it.
                let inside = Scope { count: scope.count.inside(d, e), ..scope };
                let inner = contents(d, blk, depth, blocks, in_drawing, inside, frozen).map_or(Bounds2::EMPTY, |c| c.geometry);
                // The block draws translated by the insertion point (group 12), so its bounds
                // move with it (#2634); the cache above keeps the block's own bounds.
                let off = dm.insertion_point.xy();
                let inner = if off == Vec2::ZERO { inner } else { Bounds2 { min: inner.min + off, max: inner.max + off } };
                b = b.union(&inner);
            }
            b
        }
        EntityKind::MLeader(m) => {
            let mut b = Bounds2::from_points(m.leaders.iter().flatten().map(|v| v.xy()).chain(std::iter::once(m.landing.xy())));
            if let Some(t) = &m.text {
                b.add(t.insert.xy());
                if !cadcraft_geom::is_blank_mtext(&t.contents) {
                    b = b.union(&mtext_box(d, t));
                }
            }
            if let Some(ins) = &m.block {
                let be = Entity { handle: e.handle, common: e.common.clone(), kind: EntityKind::Insert(ins.clone()) };
                b = b.union(&bounds_in(d, &be, depth, blocks, in_drawing, scope, frozen));
            }
            b
        }
        EntityKind::Table(t) => {
            let w: f64 = t.col_widths.iter().sum();
            let h: f64 = t.row_heights.iter().sum();
            Bounds2::new(t.insert.xy(), t.insert.xy() + Vec2::new(w, -h))
        }
        EntityKind::Tolerance(t) => tolerance_box(d, t),
        EntityKind::Image(i) => {
            let o = i.insert.xy();
            let u = i.u.xy() * i.size.x;
            let v = i.v.xy() * i.size.y;
            Bounds2::from_points([o, o + u, o + v, o + u + v])
        }
        EntityKind::LwPolyline(p) => lwpolyline_bounds(p),
        // A proxy measures as its proxy graphics draw. An OLE object's content is not drawn, but its
        // frame is, so the frame counts (#2422).
        EntityKind::Unknown(u) if !u.graphics.is_empty() || u.is_ole_frame() => {
            unknown_bounds(d, u, depth, blocks, in_drawing, Scope { count: scope.count.inside(d, e), ..scope }, frozen)
        }
        kind => {
            let mut b = Bounds2::EMPTY;
            for p in kind.prims() {
                let pb = match p {
                    Prim::Seg(s) => s.bounds(),
                    Prim::Circle(c) => c.bounds(),
                    Prim::Ellipse(e) => e.bounds(),
                    Prim::Spline(s) => s.bounds(),
                    Prim::Point(p) => Bounds2::from_points([p]),
                    // Infinite lines don't contribute to extents, rays included (as in ZOOM Extents;
                    // real drawings carry stray rays millions of units away).
                    Prim::Infinite { .. } => Bounds2::EMPTY,
                    Prim::Fill(pts) => Bounds2::from_points(pts),
                };
                b = b.union(&pb);
            }
            b
        }
    }
}

/// The box of a feature control frame, each character of its text given the room an MTEXT's gets
/// ([`mtext_box`]) at the width factor of the text style: the renderer measures the font.
fn tolerance_box(d: &Drawing, t: &crate::Tolerance) -> Bounds2 {
    let style = d.dim_style(&t.style).map_or("Standard", |s| s.text_style.as_str());
    let factor = d.text_style(style).map(|s| s.width_factor.abs()).filter(|w| w.is_finite() && *w > 1e-6).unwrap_or(1.0);
    let room = (STROKE_ADV_MAX + 1.6) / 6.0;
    // An East Asian wide character takes at least 1.6, as in an MTEXT ([`cadcraft_geom::mtext_size`]).
    let advance = |c: char| if cadcraft_geom::is_wide(c) { room.max(1.6) } else { room };
    t.layout(d, &|s, h| h * factor * s.chars().map(advance).sum::<f64>()).bounds
}

/// The polyline's drawn extent: its centre line, widened by the filled band of every segment,
/// with the constant width or each segment's own start/end widths tapering along it, as drawn.
fn lwpolyline_bounds(p: &LwPolyline) -> Bounds2 {
    let mut b = Polyline { vertices: p.vertices.clone(), closed: p.closed }.bounds();
    let n = p.vertices.len();
    let count = if p.closed { n } else { n.saturating_sub(1) };
    // The constant width wins, as when drawing; non-finite or negative widths count as zero.
    let half = |w: f64| if w.is_finite() && w > 0.0 { w / 2.0 } else { 0.0 };
    for i in 0..count {
        let (Some(v), Some(w)) = (p.vertices.get(i), p.vertices.get((i + 1) % n)) else { continue };
        let (h0, h1) = if p.const_width > 0.0 { (half(p.const_width), half(p.const_width)) } else { (half(v.start_width), half(v.end_width)) };
        if h0 == 0.0 && h1 == 0.0 {
            // A thin segment: the centre line already counts.
            continue;
        }
        match bulge_to_arc(v.p, w.p, v.bulge) {
            // A straight segment's band is a trapezoid: its four corners are exact.
            None if !v.p.near(w.p, EPS) => {
                let nrm = (w.p - v.p).normalized().perp();
                for q in [v.p + nrm * h0, v.p - nrm * h0, w.p + nrm * h1, w.p - nrm * h1] {
                    b.add(q);
                }
            }
            None => {}
            // An arc segment: both band edges, sampled finely along the arc with the width
            // interpolated along it, then widened by the sampling tolerance so the curve between
            // samples is inside.
            Some((arc, ccw)) => {
                let outer = arc.radius + h0.max(h1);
                let tol = outer * 1e-4;
                let mut pts = Vec::new();
                Arc { radius: outer, ..arc }.tessellate(tol, &mut pts);
                let last = pts.len().saturating_sub(1).max(1) as f64;
                let mut edges = Bounds2::EMPTY;
                for (k, q) in pts.iter().enumerate() {
                    // The fraction along the segment, which runs against the arc when not ccw.
                    let t = k as f64 / last;
                    let t = if ccw { t } else { 1.0 - t };
                    let h = h0 + (h1 - h0) * t;
                    let dir = (*q - arc.center).normalized();
                    edges.add(arc.center + dir * (arc.radius + h));
                    edges.add(arc.center + dir * (arc.radius - h));
                }
                if !edges.is_empty() {
                    b = b.union(&edges.expand(tol));
                }
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HAlign, Text, VAlign};
    use cadcraft_geom::Vec3;

    fn text(halign: HAlign, valign: VAlign) -> Text {
        Text {
            insert: Vec3::new(0.0, 0.0, 0.0),
            align_pt: Some(Vec3::new(0.0, 0.0, 0.0)),
            height: 1.0,
            value: "HELLO".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign,
            valign,
            backwards: false,
            upside_down: false,
        }
    }

    fn bounds(kind: EntityKind) -> Bounds2 {
        entity_bounds(&Drawing::default(), &Entity::new(crate::Handle(1), kind), 0)
    }

    fn mtext(contents: &str, width: f64) -> crate::MText {
        crate::MText {
            insert: Vec3::new(10.0, 10.0, 0.0),
            height: 2.5,
            width,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }
    }

    #[test]
    fn the_frame_of_mtext_has_no_room_for_ink_outside_it() {
        let e = Entity::new(crate::Handle(1), EntityKind::MText(mtext("{\\Q-20;Ay}", 0.0)));
        let frame = frame_bounds(&Drawing::default(), &e);
        assert_eq!((frame.min.x, frame.max.y), (10.0, 10.0));
        let drawn = entity_bounds(&Drawing::default(), &e, 0);
        assert!(drawn.max.y > 10.0 && drawn.min.x < 10.0);
    }

    #[test]
    fn mtext_without_width_is_measured_by_its_shown_text() {
        let plain = bounds(EntityKind::MText(mtext("AB", 0.0)));
        let coded = bounds(EntityKind::MText(mtext("{\\fArial|b0|i0|c0|p34;\\H0.8x;\\W0.9;AB}", 0.0)));
        assert!((coded.width() - plain.width() * 0.8 * 0.9).abs() < 1e-9);
        assert!((coded.height() - plain.height() * 0.8).abs() < 1e-9);
        let two_lines = bounds(EntityKind::MText(mtext("{\\fArial|b0;A}\\P{\\C1;B}", 0.0)));
        assert_eq!(two_lines.max.x, bounds(EntityKind::MText(mtext("A\\PB", 0.0))).max.x);
    }

    #[test]
    fn mtext_of_only_formatting_codes_takes_no_room() {
        assert!(bounds(EntityKind::MText(mtext("{\\fArial|b0|i0|c0|p34;}", 0.0))).is_empty());
    }

    #[test]
    fn a_formatting_only_mtext_box_is_empty() {
        assert!(mtext_box(&Drawing::default(), &mtext("{\\fArial|b0|i0|c0|p34;}", 0.0)).is_empty());
    }

    /// A garbage wrap width only narrows an MTEXT's box, never widens it: a huge group 41 must not
    /// stretch the drawing extents (#2465).
    #[test]
    fn a_huge_mtext_wrap_width_does_not_inflate_the_extents() {
        let b = bounds(EntityKind::MText(mtext("AB", 300_000_009_519_104.0)));
        // "AB" at height 2.5 is 2 chars at the widest glyph's footprint
        // ((STROKE_ADV_MAX + 1.6) / 6 heights each) wide.
        assert!(b.max.x <= 10.0 + 2.0 * 2.5 * ((STROKE_ADV_MAX + 1.6) / 6.0) + 1e-9, "box ends at x = {}", b.max.x);
        assert!(b.min.x >= 10.0 - 1e-9);
    }

    /// A paragraph aligned to the attachment's own side is drawn at the insertion point, so a huge
    /// wrap width must not stretch its box either.
    #[test]
    fn a_huge_wrap_width_does_not_inflate_a_paragraph_aligned_with_its_attachment() {
        for (contents, attach) in [(r"\pxqc;AB", 5), (r"\pxql;AB", 1), (r"\pxqr;AB", 3), (r"\pxqj;AB", 1), (r"\pxqd;AB", 1)] {
            let t = crate::MText { attach, ..mtext(contents, 300_000_009_519_104.0) };
            let b = bounds(EntityKind::MText(t));
            let plain = bounds(EntityKind::MText(crate::MText { attach, ..mtext("AB", 0.0) }));
            assert!((b.min.x - plain.min.x).abs() < 1e-9 && (b.max.x - plain.max.x).abs() < 1e-9, "{contents} at {attach}: {b:?}");
        }
    }

    /// A TrueType font draws a CJK glyph wider than the widest stroke glyph's footprint, so wide
    /// characters get more room than other characters, with or without a font code.
    #[test]
    fn mtext_extents_give_east_asian_wide_characters_more_room() {
        let width = |contents: &str| bounds(EntityKind::MText(mtext(contents, 0.0))).width();
        assert!(width("\u{6280}\u{672f}\u{8981}\u{6c42}") > width("ABCD"));
        assert!(width("{\\fSimSun|b0|i0|c134|p2;\u{6280}\u{672f}\u{8981}\u{6c42}}") > width("{\\fSimSun|b0|i0|c134|p2;ABCD}"));
    }

    /// A wrap width narrower than the text, but not than its words, still bounds the box to that width.
    #[test]
    fn a_narrow_mtext_wrap_width_still_sets_the_box_width() {
        let b = bounds(EntityKind::MText(mtext("A LONG LINE OF WRAPPING TEXT", 30.0)));
        assert!((b.max.x - b.min.x - 30.0).abs() < 1e-9, "width {}", b.max.x - b.min.x);
    }

    #[test]
    fn mirrored_text_extends_the_other_way() {
        let plain = bounds(EntityKind::Text(text(HAlign::Left, VAlign::Baseline)));
        assert!(plain.min.x >= -1e-9 && plain.min.y >= -1e-9);
        let back = bounds(EntityKind::Text(Text { backwards: true, upside_down: true, ..text(HAlign::Left, VAlign::Baseline) }));
        assert!(back.max.x <= 1e-9 && back.max.y <= 1e-9, "{back:?}");
        assert!((back.width() - plain.width()).abs() < 1e-9);
    }

    #[test]
    fn mtext_extents_compound_relative_heights_and_restore_group_formats() {
        let width = |contents: &str| bounds(EntityKind::MText(mtext(contents, 0.0))).width();
        let half = width(r"\H0.5x;ABCD");
        let quarter = width(r"\H0.5x;\H0.5x;ABCD");
        let grouped = width(r"{\H0.5x;\H0.5x;AB}CD");
        assert!(quarter < half && half < grouped && grouped < width("ABCD"));
        let absolute = width(r"\H0.5;\H2;ABCD");
        assert!(absolute > width(r"\H0.5;\H2x;ABCD") && absolute < width("ABCD"));
        // The renderer clamps only relative heights: an absolute one below a million is used as written.
        assert!(width(r"\H999999;ABCD") > width(r"\H999999x;ABCD"));
    }
    #[test]
    fn mtext_extents_compound_widths_and_bound_formats() {
        let width = |contents: &str| bounds(EntityKind::MText(mtext(contents, 0.0))).width();
        let near = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
        let plain = width("ABCD");
        near(width(r"\W0.5x;\W0.5X;ABCD"), plain * 0.25);
        near(width(r"\W0.5;\W2;ABCD"), plain * 2.0);
        near(width(r"{\W0.5;AB}CD"), plain * 0.75);
        near(width(r"\W99x;\W99x;ABCD"), plain * 100.0);
        near(width(r"\W0.02x;\W0.02x;ABCD"), plain * 0.01);
        // Absolute heights are not clamped (the mtext helper's height is 2.5): the width scales with height / 2.5.
        let relative = |actual: f64, expected: f64| assert!((actual - expected).abs() <= 1e-9 * expected, "{actual} != {expected}");
        relative(width(r"\H999999;ABCD"), plain * 999_999.0 / 2.5);
        relative(width(r"\H0.000001;ABCD"), plain * 0.000_001 / 2.5);
        near(width(r"\HNaN;\W0;ABCD"), plain);
    }

    /// With no wrap width the box follows the inline height and width codes the renderer applies.
    #[test]
    fn mtext_without_width_scales_with_inline_height_and_width_codes() {
        let sized = |contents: &str| EntityKind::MText(crate::MText { height: 1.0, ..mtext(contents, 0.0) });
        let width = |contents: &str| bounds(sized(contents)).width();
        let near = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
        let plain = width("mmmmmm");
        assert!(plain > 0.0);
        near(width(r"{\H2x;mmmmmm}"), plain * 2.0);
        near(width(r"{\H3x;mmmmmm}"), plain * 3.0);
        near(width(r"{\W2x;mmmmmm}"), plain * 2.0);
        // Formatting without a shown character still takes no room.
        assert_eq!(bounds(sized(r"{\H2x;\W2x;}")), Bounds2::EMPTY);
    }

    /// Extents of model space with a 10 x 10 line and one more entity of `kind`.
    fn extents_with(kind: EntityKind) -> Bounds2 {
        let mut d = Drawing::default();
        let line = crate::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 10.0, 0.0) };
        d.add(&crate::Space::Model, crate::Common::default(), EntityKind::Line(line)).unwrap();
        d.add(&crate::Space::Model, crate::Common::default(), kind).unwrap();
        d.extents(&crate::Space::Model)
    }

    /// Hostile but finite numbers whose box overflows (a centre plus a radius past `f64::MAX`)
    /// must not make the drawing's extents infinite: ZOOM Extents would refuse to move (#166).
    /// Far-apart finite geometry still counts, as in ZOOM Extents.
    #[test]
    fn extents_skip_boxes_that_overflow_but_keep_far_geometry() {
        let unit = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        let huge = crate::Circle { center: Vec3::new(1.5e308, 0.0, 0.0), radius: 1.5e308 };
        assert_eq!(extents_with(EntityKind::Circle(huge)), unit);
        let nan = crate::Circle { center: Vec3::new(5.0, 5.0, 0.0), radius: f64::NAN };
        assert_eq!(extents_with(EntityKind::Circle(nan)), unit);
        let far = crate::Circle { center: Vec3::new(0.0, -200_000.0, 0.0), radius: 1.0 };
        let b = extents_with(EntityKind::Circle(far));
        assert!(b.min.is_finite() && b.max.is_finite());
        assert_eq!((b.min.y, b.max.y), (-200_001.0, 10.0), "far-off geometry stays in the extents");
    }

    /// The same with the overflowing circle in a block: it is left out of the block's box, and the
    /// rest of the block still counts. Placed as it is, the box loses its infinite corners and
    /// keeps a finite one that is not the block's.
    #[test]
    fn extents_skip_an_overflowing_part_of_a_block() {
        let mut d = Drawing::default();
        let mut b = crate::Block::new("B");
        let line = crate::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 10.0, 0.0) };
        let huge = crate::Circle { center: Vec3::new(1.5e308, 0.0, 0.0), radius: 1.5e308 };
        b.entities.push(Entity::new(crate::Handle(1), EntityKind::Line(line)));
        b.entities.push(Entity::new(crate::Handle(2), EntityKind::Circle(huge)));
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        let ins = crate::Insert { block: "B".into(), ..crate::Insert::default() };
        d.add(&crate::Space::Model, crate::Common::default(), EntityKind::Insert(ins)).unwrap();
        assert_eq!(d.extents(&crate::Space::Model), Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)));
    }

    /// The same with proxy graphics: an overflowing one is left out and the finite one beside it
    /// still counts, instead of the whole proxy being dropped from the extents.
    #[test]
    fn extents_skip_an_overflowing_proxy_graphic() {
        let mut d = Drawing::default();
        let line = crate::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(5.0, 5.0, 0.0) };
        let huge = crate::Circle { center: Vec3::new(1.5e308, 0.0, 0.0), radius: 1.5e308 };
        let u = crate::Unknown {
            dxf_type: "PROXY".into(),
            tags: Vec::new(),
            graphics: vec![Entity::new(crate::Handle(1), EntityKind::Line(line)), Entity::new(crate::Handle(2), EntityKind::Circle(huge))],
        };
        d.add(&crate::Space::Model, crate::Common::default(), EntityKind::Unknown(u)).unwrap();
        assert_eq!(d.extents(&crate::Space::Model), Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(5.0, 5.0)));
    }

    #[test]
    fn right_justified_text_is_left_of_alignment_point() {
        let b = bounds(EntityKind::Text(text(HAlign::Right, VAlign::Baseline)));
        // Rendered strokes span x -4.4..0, y 0..1.
        assert!(b.min.x <= -4.4 && b.max.x >= 0.0 && b.max.x < 1.0);
        assert!(b.min.y <= 0.0 && b.max.y >= 1.0);
    }

    #[test]
    fn centered_and_top_left_text_follow_placement() {
        let c = bounds(EntityKind::Text(text(HAlign::Center, VAlign::Baseline)));
        assert!(c.min.x <= -2.2 && c.max.x >= 2.2);
        let tl = bounds(EntityKind::Text(text(HAlign::Left, VAlign::Top)));
        assert!(tl.min.x <= 0.0 && tl.max.x >= 4.4);
        assert!(tl.min.y <= -1.0 && tl.max.y >= 0.0 && tl.max.y < 1.0);
    }

    #[test]
    fn right_justified_attdef_is_left_of_alignment_point() {
        let text = text(HAlign::Right, VAlign::Baseline);
        let a = crate::Attrib {
            tag: "HELLO".into(),
            text,
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        };
        let b = bounds(EntityKind::AttDef(a));
        assert!(b.min.x <= -4.4 && b.max.x < 1.0);
    }

    #[test]
    fn multileader_text_is_inside_its_bounds() {
        let mtext = crate::MText {
            insert: Vec3::new(25.45, 0.0, 0.0),
            height: 5.0,
            width: 0.0,
            attach: 4,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "N".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        let ml = crate::MLeader {
            leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0)]],
            landing: Vec3::new(25.0, 0.0, 0.0),
            dogleg: 0.45,
            text: Some(mtext.clone()),
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            block: None,
        };
        let b = bounds(EntityKind::MLeader(ml.clone()));
        // The glyph spans x 25.45..28.78, y -2.5..2.5.
        assert!(b.min.x <= 0.0 && b.max.x >= 28.79 && b.min.y <= -2.5 && b.max.y >= 2.5);
        let mut empty = ml;
        empty.text = Some(crate::MText { contents: " ".into(), ..mtext });
        assert!(bounds(EntityKind::MLeader(empty)).max.x < 26.0);
    }

    /// An OLE2FRAME counts in the extents through its corner tags (#2422); a missing or
    /// non-finite corner counts as nothing.
    #[test]
    fn ole_frame_counts_in_extents() {
        let tag = |code: i32, value: &str| crate::RawTag { code, value: value.into() };
        let frame = |tags: Vec<crate::RawTag>| EntityKind::Unknown(crate::Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() });
        let b = bounds(frame(vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")]));
        assert_eq!((b.min, b.max), (Vec2::new(30.0, -22.0), Vec2::new(35.0, -19.0)));
        assert!(bounds(frame(vec![tag(10, "1"), tag(20, "2")])).is_empty(), "one corner is not a frame");
        assert!(bounds(frame(vec![tag(10, "NaN"), tag(20, "0"), tag(11, "1"), tag(21, "inf")])).is_empty());
        assert!(
            bounds(EntityKind::Unknown(crate::Unknown { dxf_type: "OTHER".into(), tags: vec![tag(10, "5"), tag(20, "5")], graphics: Vec::new() }))
                .is_empty()
        );
    }

    /// An OLE object that has proxy graphics and a loaded picture is measured as its frame, as it is drawn.
    #[test]
    fn a_pictured_ole_frame_with_proxy_graphics_is_measured_as_its_frame() {
        let tag = |code: i32, value: &str| crate::RawTag { code, value: value.into() };
        let line = Entity::new(crate::Handle(0), EntityKind::Line(crate::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(5.0, 5.0, 0.0) }));
        let u = crate::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, &format!("{}AABB", "00".repeat(98)))],
            graphics: vec![line],
        };
        let mut d = crate::Drawing::new_imperial();
        let measure = |d: &Drawing, u: crate::Unknown| entity_bounds(d, &Entity::new(crate::Handle(1), EntityKind::Unknown(u)), 0);
        let with_proxy = measure(&d, u.clone());
        assert_eq!(with_proxy.max, Vec2::new(5.0, 5.0), "no picture: the proxy graphics");
        d.rasters.insert_ole(ole_key(&u.tags).unwrap(), std::sync::Arc::new(crate::Raster::new(1, 1, vec![0; 4]).unwrap()));
        let u2 = u.clone();
        let pictured = measure(&d, u);
        assert_eq!(pictured.max, Vec2::new(20.0, 10.0), "a picture: the frame");
        // Without valid corners the drawing draws the proxy, so the bounds are the proxy's.
        let mut cut = u2.clone();
        cut.tags.truncate(3);
        assert_eq!(measure(&d, cut).max, Vec2::new(5.0, 5.0), "no frame: the proxy graphics");
    }

    /// Groups 10/20 inside an application-defined `102 {...}` group belong to the application, not
    /// to the frame: the real corners come after it (review on #2587).
    #[test]
    fn ole_frame_skips_application_groups() {
        let tag = |code: i32, value: &str| crate::RawTag { code, value: value.into() };
        let tags = vec![
            tag(102, "{ACAD_REACTORS"),
            tag(10, "900"),
            tag(20, "900"),
            tag(11, "901"),
            tag(21, "901"),
            tag(102, "}"),
            tag(10, "30"),
            tag(20, "-19"),
            tag(11, "35"),
            tag(21, "-22"),
        ];
        let q = ole_frame(&tags).expect("frame");
        assert_eq!((q[0], q[2]), (Vec2::new(30.0, -19.0), Vec2::new(35.0, -22.0)));
        assert!(ole_frame(&tags[..6]).is_none(), "corners only inside the group are not a frame");
    }

    #[test]
    fn a_shared_block_cache_measures_as_a_fresh_one_for_each_entity() {
        let line = |a: (f64, f64), b: (f64, f64), layer: &str| {
            let mut e = Entity::new(crate::Handle(1), EntityKind::Line(crate::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }));
            e.common.layer = layer.into();
            e
        };
        let ins = |block: &str, at: f64| {
            Entity::new(
                crate::Handle(2),
                EntityKind::Insert(crate::Insert {
                    block: block.into(),
                    insert: Vec3::new(at, at, 0.0),
                    scale: Vec3::new(1.0, 1.0, 1.0),
                    rotation: 0.0,
                    attribs: Vec::new(),
                    cols: 1,
                    rows: 1,
                    col_spacing: 0.0,
                    row_spacing: 0.0,
                    clip: None,
                }),
            )
        };
        let mut d = Drawing::new_imperial();
        d.ensure_layer("OFF");
        if let Some(l) = d.layer_mut("OFF") {
            l.on = false;
        }
        // A block with a part on a layer turned off (left out when drawn, counted in extents),
        // and a block that nests it.
        let mut b = crate::Block::new("B");
        b.entities.push(line((0.0, 0.0), (1.0, 1.0), "0"));
        b.entities.push(line((0.0, 0.0), (5.0, 5.0), "OFF"));
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        let mut n = crate::Block::new("N");
        n.entities.push(ins("B", 10.0));
        d.blocks.insert("N".into(), std::sync::Arc::new(n));
        let ents: Vec<Entity> = (0..50).map(|i| ins(if i % 2 == 0 { "B" } else { "N" }, f64::from(i))).collect();
        // One cache for both kinds of measure, interleaved: neither may answer for the other.
        let mut cache = BlockBoundsCache::default();
        for e in &ents {
            let (drawn, extents) = (entity_bounds_cached(&d, e, 0, &mut cache), extent_bounds_cached(&d, e, &mut cache));
            let (want_drawn, want_extents) = (entity_bounds(&d, e, 0), extent_bounds(&d, e));
            assert_eq!((drawn.min, drawn.max), (want_drawn.min, want_drawn.max));
            assert_eq!((extents.min, extents.max), (want_extents.min, want_extents.max));
            assert!(extents.width() > drawn.width());
        }
    }

    /// A viewport leaves a part of a block out for its layer when that layer is frozen in the
    /// viewport, its name matched whatever its case. A part on layer 0 is never left out, also
    /// where the viewport freezes layer 0: it takes the layer of the object drawn from the block.
    /// A layer the drawing itself hides (frozen for the whole drawing, or turned off) is not the
    /// viewport's to leave out, and a viewport that freezes no layer leaves nothing out.
    #[test]
    fn a_viewport_leaves_out_the_parts_on_its_frozen_layers() {
        let part = |layer: &str| {
            let kind = EntityKind::Line(crate::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) });
            let mut e = Entity::new(crate::Handle(1), kind);
            e.common.layer = layer.into();
            e
        };
        let frozen = ["hidden".to_string(), "0".to_string()];
        let (through, plain) = (ViewportBounds::new(&frozen), ViewportBounds::new(&[]));
        assert!(through.leaves_out(&part("Hidden")), "a layer frozen in the viewport, its name in another case");
        assert!(!plain.leaves_out(&part("Hidden")), "the same part where no layer is frozen");
        assert!(!through.leaves_out(&part("0")), "layer 0 takes the object's layer");
        assert!(!through.leaves_out(&part("Other")), "a layer the viewport does not freeze");
    }

    /// Through a layout viewport the block contents on a layer frozen in it take no room: a part
    /// of a reference, a part two blocks deep, a nested reference that is itself on that layer
    /// (with everything in it), an attribute, the parts of the block a dimension or a multileader
    /// draws (a reference nested in a dimension's block too), and the parts of an annotative
    /// reference. A clipped reference (XCLIP) keeps the box the drawing gives it, whatever is drawn
    /// of it. The layer's name is matched whatever its case. With no layer frozen
    /// the box is the one [`entity_bounds`] gives, and one [`ViewportBounds`] gives every entity
    /// the box a fresh one gives it.
    #[test]
    fn a_viewport_leaves_out_block_contents_on_the_layers_frozen_in_it() {
        let line = |handle: u64, y: f64, layer: &str| {
            let kind = EntityKind::Line(crate::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
            let mut e = Entity::new(crate::Handle(handle), kind);
            e.common.layer = layer.into();
            e
        };
        let reference = |block: &str| crate::Insert { block: block.into(), ..crate::Insert::default() };
        let ins = |block: &str, layer: &str| {
            let mut e = Entity::new(crate::Handle(2), EntityKind::Insert(reference(block)));
            e.common.layer = layer.into();
            e
        };
        let mut d = Drawing::new_metric();
        d.ensure_layer("Hidden");
        let mut add = |name: &str, parts: Vec<Entity>| {
            let mut b = crate::Block::new(name);
            for part in parts {
                b.entities.push(part);
            }
            d.blocks.insert(name.into(), std::sync::Arc::new(b));
        };
        // B: a line on layer 0 along y = 0 and one on "Hidden" along y = 50. N nests B. Z holds a
        // reference to B that is itself on "Hidden", and a line along y = 90. H is all on "Hidden".
        add("B", vec![line(1, 0.0, "0"), line(3, 50.0, "Hidden")]);
        add("N", vec![ins("B", "0")]);
        add("Z", vec![ins("B", "Hidden"), line(1, 90.0, "0")]);
        add("H", vec![line(1, 50.0, "Hidden")]);
        // A reference to B with an attribute on "Hidden" at y = 70.
        let mut tagged = ins("B", "0");
        if let EntityKind::Insert(i) = &mut tagged.kind {
            i.attribs.push(crate::Attrib {
                tag: "T".into(),
                text: Text { insert: Vec3::new(0.0, 70.0, 0.0), align_pt: None, ..text(HAlign::Left, VAlign::Baseline) },
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: crate::AttribProps { layer: Some("Hidden".into()), ..Default::default() },
                multiline: None,
                modes: Default::default(),
            });
        }
        // References to H clipped to a boundary around its line, and with that clip inverted: no
        // part of either is drawn where "Hidden" is frozen in the viewport. And a reference to B
        // with the inverted clip: its line along y = 0 is drawn there.
        let clip = |block: &str, inverted: bool| {
            let mut e = ins(block, "0");
            if let EntityKind::Insert(i) = &mut e.kind {
                let boundary = crate::ClipBoundary::new(vec![Vec2::new(-2.0, 40.0), Vec2::new(12.0, 60.0)]);
                i.clip = Some(crate::ClipBoundary { inverted, ..boundary });
            }
            e
        };
        let (clipped, clipped_inverted, clipped_partly) = (clip("H", false), clip("H", true), clip("B", true));
        // An annotative reference to B: measured as it draws at the annotation scale, here 1:1.
        let mut scaled = ins("B", "0");
        scaled.common.anno_scales = vec![crate::AnnoScale::unit()];
        // Dimensions that draw B and N, and a multileader that draws B.
        let dimension = |block: &str| {
            let kind = EntityKind::Dimension(crate::Dimension {
                kind: crate::DimKind::Aligned,
                defpt: Vec3::new(5.0, 1.0, 0.0),
                text_mid: Vec3::ZERO,
                p13: Vec3::ZERO,
                p14: Vec3::new(10.0, 0.0, 0.0),
                p15: Vec3::ZERO,
                p16: Vec3::ZERO,
                text: String::new(),
                style: "Standard".into(),
                measurement: 0.0,
                text_rotation: 0.0,
                user_text_pos: false,
                block: Some(block.into()),
                insertion_point: Vec3::ZERO,
                overrides: Default::default(),
                assoc: Vec::new(),
                marks: Default::default(),
            });
            Entity::new(crate::Handle(3), kind)
        };
        let (dim, dim_nested) = (dimension("B"), dimension("N"));
        let leader = Entity::new(
            crate::Handle(4),
            EntityKind::MLeader(crate::MLeader {
                leaders: vec![vec![Vec3::ZERO]],
                landing: Vec3::new(1.0, 0.0, 0.0),
                dogleg: 0.45,
                text: None,
                style: "Standard".into(),
                arrow_size: 1.0,
                spline: false,
                block: Some(reference("B")),
            }),
        );
        let frozen = ["HIDDEN".to_string()];
        let mut view = ViewportBounds::new(&frozen);
        let ys = |b: Bounds2| (b.min.y, b.max.y);
        assert_eq!(ys(entity_bounds(&d, &ins("B", "0"), 0)), (0.0, 50.0));
        assert_eq!(ys(view.entity_bounds(&d, &ins("B", "0"))), (0.0, 0.0), "a part on the frozen layer");
        assert_eq!(ys(view.entity_bounds(&d, &ins("N", "0"))), (0.0, 0.0), "a part two blocks deep");
        assert_eq!(ys(entity_bounds(&d, &ins("Z", "0"), 0)), (0.0, 90.0));
        assert_eq!(ys(view.entity_bounds(&d, &ins("Z", "0"))), (90.0, 90.0), "a nested reference on the frozen layer");
        assert!(!entity_bounds(&d, &ins("H", "0"), 0).is_empty());
        assert!(view.entity_bounds(&d, &ins("H", "0")).is_empty(), "nothing of it is drawn");
        let boundary = (Vec2::new(-2.0, 40.0), Vec2::new(12.0, 60.0));
        let (drawn, seen) = (entity_bounds(&d, &clipped, 0), view.entity_bounds(&d, &clipped));
        assert_eq!((drawn.min, drawn.max), boundary);
        assert_eq!((seen.min, seen.max), boundary, "a clipped reference no part of which is drawn keeps its boundary");
        assert_eq!(ys(entity_bounds(&d, &clipped_inverted, 0)), (40.0, 60.0));
        assert_eq!(ys(view.entity_bounds(&d, &clipped_inverted)), (40.0, 60.0), "and one clipped the other way its block's box and its boundary's");
        assert_eq!(ys(entity_bounds(&d, &clipped_partly, 0)), (0.0, 60.0));
        assert_eq!(ys(view.entity_bounds(&d, &clipped_partly)), (0.0, 60.0), "with a part drawn too");
        assert!(entity_bounds(&d, &tagged, 0).max.y >= 70.0);
        assert_eq!(ys(view.entity_bounds(&d, &tagged)), (0.0, 0.0), "an attribute on the frozen layer");
        assert_eq!(ys(entity_bounds(&d, &scaled, 0)), (0.0, 50.0));
        assert_eq!(ys(view.entity_bounds(&d, &scaled)), (0.0, 0.0), "an annotative reference");
        assert_eq!(entity_bounds(&d, &dim, 0).max.y, 50.0);
        assert!(view.entity_bounds(&d, &dim).max.y < 50.0, "the block a dimension draws");
        assert_eq!(entity_bounds(&d, &dim_nested, 0).max.y, 50.0);
        assert!(view.entity_bounds(&d, &dim_nested).max.y < 50.0, "a reference nested in the block a dimension draws");
        assert_eq!(entity_bounds(&d, &leader, 0).max.y, 50.0);
        assert!(view.entity_bounds(&d, &leader).max.y < 50.0, "the block a multileader draws");
        let clips = [clipped, clipped_inverted, clipped_partly];
        let all = [ins("B", "0"), ins("N", "0"), ins("Z", "0"), ins("H", "0"), tagged, scaled, dim, dim_nested, leader].into_iter().chain(clips);
        let all: Vec<Entity> = all.collect();
        let mut plain = ViewportBounds::new(&[]);
        for e in &all {
            let (shared, fresh) = (view.entity_bounds(&d, e), ViewportBounds::new(&frozen).entity_bounds(&d, e));
            assert_eq!((shared.min, shared.max), (fresh.min, fresh.max));
            let (unfrozen, drawn) = (plain.entity_bounds(&d, e), entity_bounds(&d, e, 0));
            assert_eq!((unfrozen.min, unfrozen.max), (drawn.min, drawn.max));
        }
    }

    /// With the layer Defpoints frozen in the viewport, a point on that layer that is a part of a
    /// block still counts: in the block of a reference, one block deeper, in the block of a
    /// dimension, as its definition points are held, and in that of a dimension that is itself a
    /// part of a block. Here the point lies far above all the rest. A line on Defpoints, a point
    /// on another frozen layer and a line on one are left out. One [`ViewportBounds`] gives each of
    /// them the box a fresh one gives it.
    #[test]
    fn a_viewport_keeps_the_points_on_defpoints_in_a_block() {
        let line = |handle: u64, y: f64, layer: &str| {
            let kind = EntityKind::Line(crate::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
            let mut e = Entity::new(crate::Handle(handle), kind);
            e.common.layer = layer.into();
            e
        };
        let point = |handle: u64, y: f64, layer: &str| {
            let mut e = Entity::new(crate::Handle(handle), EntityKind::Point(crate::Point { p: Vec3::new(5.0, y, 0.0), angle: 0.0 }));
            e.common.layer = layer.into();
            e
        };
        let ins = |block: &str| Entity::new(crate::Handle(9), EntityKind::Insert(crate::Insert { block: block.into(), ..crate::Insert::default() }));
        let dimension = |block: &str| {
            let kind = EntityKind::Dimension(crate::Dimension {
                kind: crate::DimKind::Aligned,
                defpt: Vec3::new(5.0, 1.0, 0.0),
                text_mid: Vec3::ZERO,
                p13: Vec3::ZERO,
                p14: Vec3::new(10.0, 0.0, 0.0),
                p15: Vec3::ZERO,
                p16: Vec3::ZERO,
                text: String::new(),
                style: "Standard".into(),
                measurement: 0.0,
                text_rotation: 0.0,
                user_text_pos: false,
                block: Some(block.into()),
                insertion_point: Vec3::ZERO,
                overrides: Default::default(),
                assoc: Vec::new(),
                marks: Default::default(),
            });
            Entity::new(crate::Handle(8), kind)
        };
        let mut d = Drawing::new_metric();
        d.ensure_layer("Hidden");
        d.ensure_layer("Defpoints");
        let mut add = |name: &str, parts: Vec<Entity>| {
            let mut block = crate::Block::new(name);
            for part in parts {
                block.entities.push(part);
            }
            d.blocks.insert(name.into(), std::sync::Arc::new(block));
        };
        // P: a line along y = 0 on layer 0, a point on Defpoints at y = 200, a line on Defpoints
        // along y = 250 and a line on "Hidden" along y = 300. NP holds a reference to P, DP a
        // dimension that draws P. H is P with the point on "Hidden".
        add("P", vec![line(1, 0.0, "0"), point(2, 200.0, "Defpoints"), line(3, 250.0, "Defpoints"), line(4, 300.0, "Hidden")]);
        add("NP", vec![ins("P")]);
        add("DP", vec![dimension("P")]);
        add("H", vec![line(1, 0.0, "0"), point(2, 200.0, "Hidden")]);
        let ys = |b: Bounds2| (b.min.y, b.max.y);
        assert_eq!(ys(entity_bounds(&d, &ins("P"), 0)), (0.0, 300.0));
        let frozen = ["HIDDEN".to_string(), "defpoints".to_string()];
        let mut view = ViewportBounds::new(&frozen);
        assert_eq!(ys(view.entity_bounds(&d, &ins("P"))), (0.0, 200.0), "the point on Defpoints in a reference's block, not the lines");
        assert_eq!(ys(view.entity_bounds(&d, &ins("NP"))), (0.0, 200.0), "the same one block deeper");
        assert_eq!(view.entity_bounds(&d, &dimension("P")).max.y, 200.0, "a dimension's definition point");
        assert_eq!(view.entity_bounds(&d, &ins("DP")).max.y, 200.0, "the same for a dimension in a block");
        assert_eq!(ys(view.entity_bounds(&d, &ins("H"))), (0.0, 0.0), "a point on another frozen layer");
        // Where the viewport freezes only the other layer, the line on Defpoints counts too.
        let hidden = ["Hidden".to_string()];
        assert_eq!(ys(ViewportBounds::new(&hidden).entity_bounds(&d, &ins("P"))), (0.0, 250.0));
        for e in [ins("P"), ins("NP"), dimension("P"), ins("DP"), ins("H")] {
            let (shared, fresh) = (view.entity_bounds(&d, &e), ViewportBounds::new(&frozen).entity_bounds(&d, &e));
            assert_eq!((shared.min, shared.max), (fresh.min, fresh.max));
        }
    }

    /// A turned array of references reaches its side copies, not only the first and the last;
    /// a hostile count measures only the copies that are drawn.
    #[test]
    fn a_rotated_array_counts_every_corner_copy() {
        let mut d = Drawing::new_metric();
        let mut b = crate::Block::new("B");
        b.entities.push(Entity::new(crate::Handle(1), EntityKind::Line(crate::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        d.blocks.insert("B".into(), std::sync::Arc::new(b));
        let array = |cols: u32, rows: u32, rotation: f64| {
            let ins = crate::Insert {
                block: "B".into(),
                scale: Vec3::new(1.0, 1.0, 1.0),
                rotation,
                cols,
                rows,
                col_spacing: 10.0,
                row_spacing: 10.0,
                ..crate::Insert::default()
            };
            Entity::new(crate::Handle(2), EntityKind::Insert(ins))
        };
        // Turned 45°: the copies sit at (0, 0), (7.07, 7.07), (-7.07, 7.07) and (0, 14.14).
        let b = entity_bounds(&d, &array(2, 2, std::f64::consts::FRAC_PI_4), 0);
        let side = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((b.min.x + side).abs() < 1e-9 && b.max.x >= side, "{b:?}");
        assert!((b.max.y - 2.0 * side - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9, "{b:?}");
        // The renderer draws at most 10,000 columns.
        let b = entity_bounds(&d, &array(u32::MAX, 1, 0.0), 0);
        assert!((b.max.x - (10.0 * 9_999.0 + 1.0)).abs() < 1e-6, "{b:?}");
        // Every copy shows the attributes too (#4393): the box holds those of the last copy.
        // A clip cuts them as it cuts the block, so its boundary holds what is left.
        let boxed = |cols: u32, sx: f64, clip: Option<&crate::ClipBoundary>| {
            let mut e = array(cols, 1, 0.0);
            if let EntityKind::Insert(i) = &mut e.kind {
                i.clip = clip.cloned();
                i.scale.x = sx;
                let text = Text { insert: Vec3::new(3.0, 5.0, 0.0), align_pt: None, ..text(HAlign::Left, VAlign::Baseline) };
                i.attribs.push(crate::Attrib {
                    tag: "T".into(),
                    text,
                    invisible: false,
                    constant: false,
                    prompt: String::new(),
                    props: Default::default(),
                    multiline: None,
                    modes: Default::default(),
                });
            }
            entity_bounds(&d, &e, 0)
        };
        assert!((boxed(3, 1.0, None).max.x - boxed(1, 1.0, None).max.x - 20.0).abs() < 1e-9);
        let clip = crate::ClipBoundary::new(vec![Vec2::new(0.0, -1.0), Vec2::new(1.0, 1.0)]);
        assert!(boxed(3, 1.0, None).max.y > 5.0 && boxed(3, 1.0, Some(&clip)).max.y < 1.0 + 1e-9);
        // A clip that a zero scale flattens cuts nothing, so the attributes show whole.
        assert!(boxed(3, 0.0, Some(&clip)).max.y > 5.0);
        // So does one thinner than the renderer's 1e-12, though it still has an area.
        assert!(boxed(3, 1e-13, Some(&clip)).max.y > 5.0);
    }

    /// An OLE2FRAME at large coordinates, with its OLE data header holding the frame's corners
    /// shifted by `dx` in x.
    fn big_frame(dx: f64) -> Vec<crate::RawTag> {
        let (x1, y1, x2, y2) = (1e9, 1e9, 1e9 + 10.0, 1e9 + 5.0);
        let mut blob = vec![1u8, 0];
        for (x, y) in [(x1, y1), (x2, y1), (x2, y2), (x1, y2)] {
            for v in [x + dx, y, 7.0] {
                blob.extend_from_slice(&v.to_le_bytes());
            }
        }
        let tag = |code: i32, value: String| crate::RawTag { code, value };
        vec![
            tag(10, x1.to_string()),
            tag(20, y1.to_string()),
            tag(11, x2.to_string()),
            tag(21, y2.to_string()),
            tag(310, blob.iter().map(|b| format!("{b:02X}")).collect()),
        ]
    }

    /// The x of the first corner in the OLE data of a [`big_frame`].
    fn data_x(tags: &[crate::RawTag]) -> f64 {
        let hex = tags.last().map(|t| t.value.as_str()).unwrap_or_default();
        let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect();
        bytes.get(2..10).and_then(|s| <[u8; 8]>::try_from(s).ok()).map(f64::from_le_bytes).unwrap_or(f64::NAN)
    }

    /// The match between the frame and the corners in its OLE data does not loosen with the
    /// coordinate: half a unit off at 1e9 is not the frame, so the bytes stay as they are (review
    /// on #2587).
    #[test]
    fn a_half_unit_offset_at_large_coordinates_is_not_the_frame() {
        let mut tags = big_frame(0.5);
        let before = tags.last().cloned();
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(1.0, 1.0)));
        assert_eq!(tags.first().map(|t| t.value.as_str()), Some("1000000001"), "the frame tags move");
        assert_eq!(tags.last().map(|t| &t.value), before.as_ref().map(|t| &t.value), "the 310 bytes stay identical");
    }

    #[test]
    fn exact_corners_at_large_coordinates_still_move() {
        let mut tags = big_frame(0.0);
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(1.0, 1.0)));
        assert_eq!(data_x(&tags), 1e9 + 1.0);
    }

    /// A translation, and a uniform positive scale about any point, keep a frame axis aligned and
    /// upper-left; a rotation, a mirror, a non-uniform or non-positive scale do not.
    #[test]
    fn ole_frame_accepts_translations_and_uniform_positive_scales_only() {
        use cadcraft_geom::Mat3;
        let p = Vec2::new(3.0, -4.0);
        assert!(ole_frame_accepts(&Mat3::translate(p)));
        assert!(ole_frame_accepts(&Mat3::scale_about(p, 2.5)));
        assert!(ole_frame_accepts(&Mat3::scale_about(p, 1e-3)));
        assert!(!ole_frame_accepts(&Mat3::scale(2.0, 3.0)));
        assert!(!ole_frame_accepts(&Mat3::scale_about(p, -1.0)));
        assert!(!ole_frame_accepts(&Mat3::scale_about(p, 0.0)));
        assert!(!ole_frame_accepts(&Mat3::rotate_about(p, 0.5)));
        assert!(!ole_frame_accepts(&Mat3::mirror(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0))));
    }
    /// ALIGN with a scale builds its matrix from two angles that agree only to rounding, so a large
    /// scale leaves a rotation part of about `scale * 1e-16`. That is a scale, not a turn: the
    /// tolerance for it grows with the scale, while a real turn is still refused (review on #2587).
    #[test]
    fn ole_frame_accepts_a_large_scale_with_rounding_noise_in_its_rotation() {
        use cadcraft_geom::Mat3;
        let p = Vec2::new(3.0, -4.0);
        let noisy = Mat3::scale_about(p, 1e6).then_before(Mat3::rotate_about(p, 2e-16));
        assert!(noisy.b.abs() > 1e-12, "the setup must exceed an absolute tolerance: {}", noisy.b);
        assert!(ole_frame_accepts(&noisy));
        let turned = Mat3::scale_about(p, 1e6).then_before(Mat3::rotate_about(p, 1e-6));
        assert!(!ole_frame_accepts(&turned));
    }

    /// The corners (x, y) in the OLE data header of a frame built by [`big_frame`]-style tags.
    fn header_corners(tags: &[crate::RawTag]) -> Vec<(f64, f64)> {
        let hex: String = tags.iter().filter(|t| t.code == 310).map(|t| t.value.as_str()).collect();
        let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect();
        let f = |o: usize| bytes.get(o..o + 8).and_then(|s| <[u8; 8]>::try_from(s).ok()).map(f64::from_le_bytes).unwrap_or(f64::NAN);
        (0..4).map(|c| (f(2 + c * 24), f(10 + c * 24))).collect()
    }

    fn small_frame() -> Vec<crate::RawTag> {
        let mut blob = vec![1u8, 0];
        for (x, y) in [(30.0f64, -19.0f64), (35.0, -19.0), (35.0, -22.0), (30.0, -22.0)] {
            for v in [x, y, 7.0] {
                blob.extend_from_slice(&v.to_le_bytes());
            }
        }
        let tag = |code: i32, value: &str| crate::RawTag { code, value: value.into() };
        vec![
            tag(10, "30"),
            tag(20, "-19"),
            tag(11, "35"),
            tag(21, "-22"),
            crate::RawTag { code: 310, value: blob.iter().map(|b| format!("{b:02X}")).collect() },
        ]
    }

    /// Internal callers (EXPLODE, REFEDIT, paste, array placement) transform a frame by any matrix.
    /// It stays axis aligned: groups 10/20 are the upper-left of its box, 11/21 the lower-right,
    /// and the OLE data holds the same box (review on #2587). A mirror keeps the axes, so the box
    /// is that of the mapped corners; a 30° turn keeps the frame's own 5 x 3 about its turned
    /// centre, where the corners' box would flatten it.
    #[test]
    fn a_rotated_frame_stays_axis_aligned_and_consistent() {
        use cadcraft_geom::Mat3;
        let rotate = Mat3::rotate_about(Vec2::new(1.0, 2.0), 30f64.to_radians());
        let mirror = Mat3::mirror(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0));
        for (m, turned) in [(rotate, true), (mirror, false)] {
            let mut tags = small_frame();
            let mapped = if turned {
                let c = m.apply(Vec2::new(32.5, -20.5));
                [c - Vec2::new(2.5, 1.5), c + Vec2::new(2.5, 1.5)]
            } else {
                [m.apply(Vec2::new(30.0, -19.0)), m.apply(Vec2::new(35.0, -22.0))]
            };
            let (minx, maxx) = (mapped[0].x.min(mapped[1].x), mapped[0].x.max(mapped[1].x));
            let (miny, maxy) = (mapped[0].y.min(mapped[1].y), mapped[0].y.max(mapped[1].y));
            ole_frame_transform(&mut tags, &m);
            let g = |code: i32| tags.iter().find(|t| t.code == code).and_then(|t| t.value.parse::<f64>().ok()).unwrap_or(f64::NAN);
            assert_eq!((g(10), g(20), g(11), g(21)), (minx, maxy, maxx, miny));
            assert_eq!(header_corners(&tags), vec![(minx, maxy), (maxx, maxy), (maxx, miny), (minx, miny)]);
        }
    }
    /// `from_str_radix` accepts a leading sign, so "+A" must not count as a hex byte (review on
    /// #2587): data with one is not valid and MOVE leaves its bytes alone.
    #[test]
    fn a_plus_sign_in_ole_data_is_not_hex() {
        let mut tags = small_frame();
        let hex = tags.last().map(|t| t.value.clone()).unwrap_or_default();
        // The marker's first byte is 01: "+1" would decode to the same byte.
        let signed = format!("+1{}", hex.get(2..).unwrap_or_default());
        if let Some(t) = tags.last_mut() {
            t.value = signed.clone();
        }
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(10.0, 5.0)));
        assert_eq!(tags.first().map(|t| t.value.as_str()), Some("40"), "the frame tags still move");
        assert_eq!(tags.last().map(|t| t.value.as_str()), Some(signed.as_str()));
    }

    /// A payload of 1,000 groups of 127 bytes: only the group(s) holding the 98-byte header are
    /// rewritten. Later groups stay as they were, even ones that are not valid hex or have padding
    /// (the old code re-encoded the whole payload and gave up on any bad group).
    #[test]
    fn a_large_ole_payload_only_rewrites_its_leading_groups() {
        let mut tags = small_frame();
        let first = tags.pop().map(|t| t.value).unwrap_or_default();
        let mut head = first.clone();
        // Fill the first group up to 127 bytes.
        head.push_str(&"ab".repeat(127 - first.len() / 2));
        tags.push(crate::RawTag { code: 310, value: head });
        for g in 1..1000 {
            let value = match g {
                2 => format!("  {}  ", "Ab".repeat(127)),
                500 => "ZZ".repeat(127),
                _ => "ab".repeat(127),
            };
            tags.push(crate::RawTag { code: 310, value });
        }
        let rest: Vec<String> = tags.iter().skip(5).map(|t| t.value.clone()).collect();
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(10.0, 5.0)));
        assert_eq!(header_corners(&tags[..5]), vec![(40.0, -14.0), (45.0, -14.0), (45.0, -17.0), (40.0, -17.0)]);
        let after: Vec<String> = tags.iter().skip(5).map(|t| t.value.clone()).collect();
        assert_eq!(after, rest, "every group after the first is string-identical");
        assert_eq!(tags.get(4).map(|t| t.value.len()), Some(254), "the first group keeps its length");
    }

    /// Above about 8.6e9 one ulp of an f64 is more than the fixed ceiling on the corner match, so a
    /// text corner one ulp from the header double must still count as the same corner (review on
    /// #2587).
    #[test]
    fn ole_frame_moves_at_2e10_with_a_one_ulp_text_corner() {
        let mut tags = big_frame(0.0);
        // Rebuild the frame at 2e10: the header keeps the exact corners, the text is one ulp off.
        let (x1, y1, x2, y2) = (2e10f64, 2e10f64, 2e10 + 10.0, 2e10 + 5.0);
        let mut blob = vec![1u8, 0];
        for (x, y) in [(x1, y1), (x2, y1), (x2, y2), (x1, y2)] {
            for v in [x, y, 7.0] {
                blob.extend_from_slice(&v.to_le_bytes());
            }
        }
        let text_x1 = f64::from_bits(x1.to_bits() + 1);
        tags[0].value = text_x1.to_string();
        tags[1].value = y1.to_string();
        tags[2].value = x2.to_string();
        tags[3].value = y2.to_string();
        if let Some(t) = tags.last_mut() {
            t.value = blob.iter().map(|b| format!("{b:02X}")).collect();
        }
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(1e4, 1e4)));
        assert_eq!(header_corners(&tags)[0].0, text_x1 + 1e4, "the header moved with the frame");
    }

    /// Below scale 1 the rotation bound is still relative to the scale: a small real turn at a tiny
    /// scale is refused, and so is a non-uniform scale whose two factors differ by more than a
    /// relative 1e-12 (review on #2587).
    #[test]
    fn ole_frame_refuses_a_small_turn_at_a_tiny_scale() {
        use cadcraft_geom::Mat3;
        let p = Vec2::new(3.0, -4.0);
        let turned = Mat3::scale_about(p, 1e-9).then_before(Mat3::rotate_about(p, 0.05f64.to_radians()));
        assert!(!ole_frame_accepts(&turned));
        assert!(ole_frame_accepts(&Mat3::scale_about(p, 1e-9)));
        assert!(!ole_frame_accepts(&Mat3::scale(1e-6, 1e-6 + 5e-13)));
    }

    /// Hex digits keep the case they had: bytes the transform does not change come back as the
    /// identical text, also in a group that mixes upper and lower case (review on #2587).
    #[test]
    fn moving_an_ole_frame_keeps_each_hex_digits_case() {
        let mut tags = small_frame();
        let old = tags.last().map(|t| t.value.clone()).unwrap_or_default();
        let mixed: String = old.chars().enumerate().map(|(i, c)| if i < 24 { c.to_ascii_lowercase() } else { c }).collect();
        assert_ne!(mixed, old);
        if let Some(t) = tags.last_mut() {
            t.value = mixed.clone();
        }
        ole_frame_transform(&mut tags, &cadcraft_geom::Mat3::translate(Vec2::new(10.0, 5.0)));
        let new = tags.last().map(|t| t.value.clone()).unwrap_or_default();
        assert_eq!(new.len(), mixed.len());
        let byte = |s: &str, i: usize| s.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
        let mut same = 0;
        for i in 0..mixed.len() / 2 {
            if byte(&mixed, i) == byte(&new, i) {
                same += 1;
                assert_eq!(mixed.get(2 * i..2 * i + 2), new.get(2 * i..2 * i + 2), "byte {i}");
            }
        }
        assert!(same > 40, "most of the header is unchanged: {same}");
        assert_eq!(header_corners(&tags)[0], (40.0, -14.0));
    }

    /// A frame from `(x1, y1)` (upper left) to `(x2, y2)` (lower right), its OLE header holding the
    /// same corners.
    fn frame_at(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<crate::RawTag> {
        let mut blob = vec![1u8, 0];
        for (x, y) in [(x1, y1), (x2, y1), (x2, y2), (x1, y2)] {
            for v in [x, y, 0.0] {
                blob.extend_from_slice(&v.to_le_bytes());
            }
        }
        let tag = |code: i32, value: String| crate::RawTag { code, value };
        vec![
            tag(10, x1.to_string()),
            tag(20, y1.to_string()),
            tag(11, x2.to_string()),
            tag(21, y2.to_string()),
            tag(310, blob.iter().map(|b| format!("{b:02X}")).collect()),
        ]
    }

    fn size(tags: &[crate::RawTag]) -> (f64, f64, Vec2) {
        let o = ole_frame(tags).unwrap();
        let b = Bounds2::from_points(o);
        (b.width(), b.height(), b.center())
    }

    /// A frame turned by an angle that isn't a quarter turn keeps its size about its turned
    /// centre instead of collapsing to the box of its two corners (a 10 x 10 square turned 45°
    /// became 14.14 x 0), and the OLE header follows (#2587 review).
    #[test]
    fn a_frame_turned_off_the_axes_keeps_its_size() {
        use cadcraft_geom::Mat3;
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let mut tags = frame_at(0.0, 10.0, 10.0, 0.0);
        ole_frame_transform(&mut tags, &Mat3::rotate(std::f64::consts::FRAC_PI_4));
        let (w, h, c) = size(&tags);
        assert!(close(w, 10.0) && close(h, 10.0), "{w} x {h}");
        assert!(close(c.x, 0.0) && close(c.y, 50f64.sqrt()), "{c:?}");
        let (ul, lr) = (header_corners(&tags)[0], header_corners(&tags)[2]);
        assert!(close(ul.0, -5.0) && close(lr.1, 50f64.sqrt() - 5.0), "the header follows: {ul:?} {lr:?}");
        // Nearer a quarter turn, the sides swap: a 10 wide, 4 tall frame turned 100° is 4 x 10.
        let mut tags = frame_at(0.0, 4.0, 10.0, 0.0);
        ole_frame_transform(&mut tags, &Mat3::rotate(100f64.to_radians()));
        let (w, h, _) = size(&tags);
        assert!(close(w, 4.0) && close(h, 10.0), "{w} x {h}");
        // A turn and its inverse bring the frame back.
        let mut tags = frame_at(2.0, 9.0, 7.0, 3.0);
        let m = Mat3::rotate(0.3);
        ole_frame_transform(&mut tags, &m);
        ole_frame_transform(&mut tags, &m.inverse().unwrap());
        let (w, h, c) = size(&tags);
        assert!(close(w, 5.0) && close(h, 6.0) && close(c.x, 4.5) && close(c.y, 6.0), "{w} x {h} at {c:?}");
    }

    /// A backslash (advance 2.8, with room for ink to 3) places by its advance:
    /// right-justified it overhangs past the alignment point, fitted to a span it runs
    /// past the span's end, and `%%092` is the same backslash the fonts draw.
    #[test]
    fn wide_glyph_boxes_cover_the_ink_past_the_advance() {
        // The box leaves room for ink to 3 against an advance of 2.8.
        let mut right = text(HAlign::Right, VAlign::Baseline);
        right.value = "\\".into();
        let rb = text_box(&Drawing::default(), &right, drawn_text(&right.value));
        assert!(rb.min.x < -0.4 && rb.max.x > 0.0, "right-justified backslash: {rb:?}");
        let mut centre = text(HAlign::Center, VAlign::Baseline);
        centre.value = "\\".into();
        let b = text_box(&Drawing::default(), &centre, drawn_text(&centre.value));
        assert!(b.max.x > 0.26 && b.min.x < -0.23, "centred backslash box covers ink past centre + advance/2: {b:?}");
        let coded = text_box(&Drawing::default(), &right, drawn_text("%%092"));
        assert!((coded.min.x - rb.min.x).abs() < 1e-9 && (coded.max.x - rb.max.x).abs() < 1e-9, "%%092 is backslash: {coded:?} vs {rb:?}");
        // Fitted from (0,0) to (10,0): the ink ends past 10 by the 3/2.8 overhang.
        let mut fit = text(HAlign::Fit, VAlign::Baseline);
        fit.value = "\\".into();
        fit.align_pt = Some(Vec3::new(10.0, 0.0, 0.0));
        let b = text_box(&Drawing::default(), &fit, drawn_text(&fit.value));
        assert!(b.max.x > 10.0, "fitted backslash box covers ink past the span (ink ends near 10.7): {b:?}");
    }

    /// Left-aligned boxes end past the ink of the stroke table's widest glyphs at
    /// height 1: 'H' inks to 7.67, 'm' (the table maximum) to 9.70, '@' to 9.00.
    #[test]
    fn left_aligned_boxes_cover_the_widest_glyphs_ink() {
        for (value, ink_end) in [("HHHHHHHH", 7.6), ("mmmmmmmm", 9.6), ("@@@@@@@@", 8.9)] {
            let mut t = text(HAlign::Left, VAlign::Baseline);
            t.value = value.into();
            let b = text_box(&Drawing::default(), &t, drawn_text(value));
            assert!(b.max.x > ink_end, "{value:?}: box ends at {} before ink at {ink_end}", b.max.x);
            assert!(b.min.x <= 1e-9, "{value:?}: box starts at {}", b.min.x);
        }
    }
}

#[cfg(test)]
mod ole_key_tests {
    use super::ole_key as ole_picture_key;
    use crate::RawTag;

    fn tags(hex: &str) -> Vec<RawTag> {
        hex.as_bytes().chunks(254).map(|c| RawTag { code: 310, value: String::from_utf8_lossy(c).into_owned() }).collect()
    }

    /// The data of a frame: marker, the twelve doubles of the corners (`c` fills them), then `rest`.
    fn framed(c: u8, rest: &str) -> String {
        format!("8055{}{rest}", format!("{c:02X}").repeat(96))
    }

    #[test]
    fn frames_of_one_object_share_a_key_wherever_their_corners_are_and_other_objects_do_not() {
        let a = ole_picture_key(&tags(&framed(0x00, "AABBCCDD")));
        assert_eq!(a, ole_picture_key(&tags(&framed(0x11, "AABBCCDD"))), "moved or copied: the same picture");
        assert_ne!(a, ole_picture_key(&tags(&framed(0x00, "AABBCCDE"))), "another object");
        assert!(a.is_some());
    }

    #[test]
    fn corner_bytes_that_spell_the_signature_do_not_change_the_key() {
        // The first corner starts with the eight bytes of the signature, and no header follows: the corners are left
        // out of the key as with any other value.
        let spelled = format!("8055D0CF11E0A1B11AE1{}AABBCCDD", "00".repeat(88));
        assert_eq!(ole_picture_key(&tags(&spelled)), ole_picture_key(&tags(&framed(0x00, "AABBCCDD"))));
    }

    #[test]
    fn the_case_of_the_hex_digits_does_not_change_the_key() {
        let upper = tags(&framed(0x00, "AABBCCDD"));
        let lower = tags(&framed(0x00, "aabbccdd"));
        assert_eq!(ole_picture_key(&upper), ole_picture_key(&lower));
    }

    #[test]
    fn a_marker_inside_an_application_group_does_not_start_the_data() {
        let mut t = vec![RawTag { code: 310, value: "AABB".into() }, RawTag { code: 102, value: "{APP".into() }];
        t.push(RawTag { code: 100, value: "AcDbOle2Frame".into() });
        t.push(RawTag { code: 102, value: "}".into() });
        t.extend(tags(&framed(0x00, "AABBCCDD")));
        assert_eq!(super::ole_data(&t, usize::MAX).get(..2), Some(&[0xAA, 0xBB][..]));
    }

    #[test]
    fn an_object_with_a_damaged_group_has_no_picture_key_to_share() {
        let mut damaged = tags(&framed(0x00, "AABBCCDD"));
        damaged.push(RawTag { code: 310, value: "+A".into() });
        assert_eq!(ole_picture_key(&damaged), None);
    }

    #[test]
    fn data_that_starts_with_a_compound_file_is_hashed_whole() {
        // Also when the signature is a few bytes in (the reader finds it there): the header is hashed too.
        let late = |dir: &str| format!("8055D0CF11E0A1B11AE1{}0900{}{dir}{}", "00".repeat(22), "00".repeat(16), "11".repeat(200));
        assert_ne!(ole_picture_key(&tags(&late("01000000"))), ole_picture_key(&tags(&late("02000000"))));
        // The bytes a frame's corners would take are a compound file's header here (the directory start among them).
        let file = |dir: &str| format!("D0CF11E0A1B11AE1{}0900{}{dir}{}", "00".repeat(22), "00".repeat(16), "11".repeat(200));
        assert_ne!(ole_picture_key(&tags(&file("01000000"))), ole_picture_key(&tags(&file("02000000"))));
    }
}
