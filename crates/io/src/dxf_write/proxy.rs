//! Kept proxy records (ACAD_PROXY_OBJECT, ACAD_PROXY_ENTITY) in the group layout of the DXF version
//! written (#3229). Proxies are kept with the groups they were read with, and the DWG bridge
//! brings them in the DWG's own version's layout, so a 2010 drawing saved as an R2000 DXF wrote
//! 2010 groups that R2000 readers reject ("Out of range").
//!
//! The layouts, after the `AcDbProxyObject` / `AcDbProxyEntity` marker:
//! - R2000 and R2004 (DXF Reference): 92 graphics size, 93 data size in bits, 95 the drawing
//!   format (low word the DWG version, high word the maintenance release), 70 the data format.
//! - 2007: as R2000, with 96 for the size of the separate string stream. A proxy whose string
//!   stream isn't empty has no earlier form: the raw writer leaves it out of an earlier file and
//!   the save says so.
//! - 2010 and 2013: 160 graphics size, 161 data size, 162 string stream size. AutoCAD 2021
//!   refuses an object that has 161 and no 160 (#3972). A record with no graphics size gets
//!   one: the bytes of the 310 groups before its data size, which is 0 when those groups are
//!   the data stream.
//! - 2018 and later: as 2010, with the drawing format split into 71 (DWG version) and 97
//!   (maintenance release).
//!
//! A proxy whose data format (70) is DXF can hold the object's own DXF groups after the 70 instead
//! of sizes and binary data. Those groups are the object's, not the layout's: they are written as
//! they were read (#4601).

use std::collections::{BTreeMap, HashSet};

use cadcraft_doc::foreign::{ForeignObject, is_proxy, proxy_dxf_data, proxy_has_dxf_data};
use cadcraft_doc::{Drawing, EntityKind, Handle};
use craft_dxf::{Tag, Version};

use crate::dxf_raw::outside_groups;

/// What a DXF of `version` leaves out of `d` because a file earlier than 2007 has no form for a
/// proxy's separate string stream, counted by DXF type: those proxies, and the objects that go
/// with them (their extension dictionary and its records) because nothing written owns them any
/// more. Found by writing the drawing as 2007 and as `version` and comparing what each keeps, so a proxy that no version writes (its class isn't written, or no written block holds
/// it) is not counted, and nothing that stays in the file is. Empty from 2007 on (#3229).
pub fn proxies_lost(d: &Drawing, version: Version) -> BTreeMap<String, usize> {
    // Writing twice only for a drawing that holds such a proxy at all.
    if version >= Version::R2007 || cadcraft_doc::foreign::proxies_dropped_before_2007(d).is_empty() {
        return BTreeMap::new();
    }
    // Unknown entities keep their handles in the file; kept foreign objects get new ones, so
    // the writer names those by their handles in the drawing.
    let (tags_2007, objects_2007) = super::tags_kept(d, Version::R2007);
    let (tags_here, objects_here) = super::tags_kept(d, version);
    let (entities_2007, entities_here) = (written_handles(&tags_2007), written_handles(&tags_here));
    let lost = |h: Handle| entities_2007.contains(&h) && !entities_here.contains(&h);
    let lost_object = |h: Handle| objects_2007.contains(&h) && !objects_here.contains(&h);
    let mut out = BTreeMap::new();
    let mut count = |kind: &str| {
        let n: &mut usize = out.entry(kind.trim().to_ascii_uppercase()).or_default();
        *n = n.saturating_add(1);
    };
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for e in stores.flat_map(|s| s.iter()) {
        if let EntityKind::Unknown(u) = &e.kind
            && lost(e.handle)
        {
            count(&u.dxf_type);
        }
    }
    for o in d.foreign.objects.iter().filter(|o| lost_object(o.handle)) {
        count(&o.kind);
    }
    out
}

/// Whether a kept object is a proxy the DWG bridge leaves out for its DXF data ([`proxy_has_dxf_data`]).
pub(super) fn left_out_for_dxf_data(o: &ForeignObject) -> bool {
    is_proxy(&o.kind) && proxy_has_dxf_data(o.tags.iter().map(|t| (t.code, t.value.as_str())))
}

/// The objects a `dwg` version DWG leaves out only because the proxies that own them are left out
/// for their DXF data ([`left_out_for_dxf_data`]), counted by DXF type without those proxies.
/// Found like [`proxies_lost`]: by writing the bridge text with and without that rule, so an
/// object left out for another reason (a proxy whose class can't be named) is not counted (#4601).
pub(super) fn lost_with_dxf_data(d: &Drawing, dwg: Version) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let d = d.committed();
    if !d.foreign.objects.iter().any(left_out_for_dxf_data) {
        return out;
    }
    // The same drawing with those proxies' format no longer DXF: the rule keeps them.
    let mut without_rule = Drawing::clone(&d);
    for o in &mut std::sync::Arc::make_mut(&mut without_rule.foreign).objects {
        if left_out_for_dxf_data(o) {
            o.tags.iter_mut().filter(|t| t.code == 70).for_each(|t| t.value = "0".into());
        }
    }
    let kept = |d: &Drawing| super::sections::tags_kept_for(d, Version::R2000, dwg, false, true, true, None).1;
    let (all, written) = (kept(&without_rule), kept(&d));
    for o in d.foreign.objects.iter().filter(|o| all.contains(&o.handle) && !written.contains(&o.handle) && !left_out_for_dxf_data(o)) {
        let n: &mut usize = out.entry(o.kind.trim().to_ascii_uppercase()).or_default();
        *n = n.saturating_add(1);
    }
    out
}

/// The handles of the records in written `tags` (group 5, and 105 for a DIMSTYLE).
fn written_handles(tags: &[Tag]) -> HashSet<Handle> {
    outside_groups(tags).filter(|t| t.code == 5 || t.code == 105).filter_map(|t| Handle::parse_hex(t.str().trim())).collect()
}

/// What a proxy group holds, whatever version's code it was read with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    /// Size of the graphics data in bytes (92, 160).
    Graphics,
    /// Size of the object or entity data in bits (93, 161).
    Data,
    /// Size of the separate string stream (96, 162), from the 2007 format.
    Strings,
}

fn field(code: i32) -> Option<Field> {
    match code {
        92 | 160 => Some(Field::Graphics),
        93 | 161 => Some(Field::Data),
        96 | 162 => Some(Field::Strings),
        _ => None,
    }
}

/// The code `version` writes `f` with; `None` when it has none (a string stream before 2007).
fn code_for(f: Field, version: Version) -> Option<i32> {
    let late = version >= Version::R2010;
    match f {
        Field::Graphics => Some(if late { 160 } else { 92 }),
        Field::Data => Some(if late { 161 } else { 93 }),
        Field::Strings if late => Some(162),
        Field::Strings => (version >= Version::R2007).then_some(96),
    }
}

/// Rewrite every proxy record in `tags` into `version`'s layout. Other records are untouched.
pub(super) fn proxy_layout(tags: &mut Vec<Tag>, version: Version) {
    if !tags.iter().any(|t| t.code == 0 && is_proxy(&t.str())) {
        return;
    }
    let src = std::mem::take(tags);
    let mut out = Vec::with_capacity(src.len());
    let mut rest = src.as_slice();
    while let Some((first, tail)) = rest.split_first() {
        // One record: its type, and its groups up to the next record.
        let end = tail.iter().position(|t| t.code == 0).unwrap_or(tail.len());
        let (body, next) = tail.split_at(end);
        out.push(first.clone());
        if first.code == 0 && is_proxy(&first.str()) {
            convert(body, version, &mut out);
        } else {
            out.extend_from_slice(body);
        }
        rest = next;
    }
    *tags = out;
}

/// Which groups of a record are inside an application's `102 {NAME` … `102 }` group (its opening
/// `102` too): that data is the application's own, so it is neither a proxy field nor changed.
fn in_app_groups(body: &[Tag]) -> Vec<bool> {
    let mut open = false;
    body.iter()
        .map(|t| {
            if t.code == 102 {
                open = t.str().trim().starts_with('{');
            }
            open
        })
        .collect()
}

/// One proxy record's groups (after its type) in `version`'s layout. Only the groups after the
/// proxy subclass marker change: before it, an entity's common groups have a 92 and a 160 of
/// their own. The groups inside an application's `102` group stay as they are and are not read
/// as proxy fields.
fn convert(body: &[Tag], version: Version, out: &mut Vec<Tag>) {
    let grouped = in_app_groups(body);
    let marker = body.iter().zip(&grouped).position(|(t, g)| !g && t.code == 100 && t.str().trim().to_ascii_lowercase().starts_with("acdbproxy"));
    let Some(marker) = marker else {
        out.extend_from_slice(body);
        return;
    };
    let first = marker.saturating_add(1);
    let (common, own) = body.split_at(first);
    out.extend_from_slice(common);
    let own_grouped = grouped.get(first..).unwrap_or(&[]);
    let dxf_data = dxf_data_start(body).and_then(|start| start.checked_sub(first));
    let (own, data) = own.split_at(dxf_data.unwrap_or(own.len()));
    // The proxy's own groups, without the application's.
    let free: Vec<Tag> = own.iter().zip(own_grouped).filter(|(_, g)| !**g).map(|(t, _)| t.clone()).collect();
    let format = drawing_format(&free);
    let mut format_written = false;
    // R2010 and later require the graphics size (160) before the data size. A record that never
    // had one still opens when the size is the graphics stream's own length (#3972).
    let mut need_graphics = version >= Version::R2010 && !free.iter().any(|t| field(t.code) == Some(Field::Graphics));
    let graphics_bytes = graphics_stream_bytes(&free);
    for (t, &in_group) in own.iter().zip(own_grouped) {
        if in_group {
            out.push(t.clone());
            continue;
        }
        if matches!(t.code, 95 | 71 | 97) {
            // The drawing format goes where the first of its groups was, in this version's form.
            if !format_written && let Some(f) = format {
                if version >= Version::R2018 {
                    out.push(Tag::i(71, f & 0xFFFF));
                    out.push(Tag::i(97, (f >> 16) & 0xFFFF));
                } else {
                    out.push(Tag::i(95, f));
                }
            }
            format_written = true;
            continue;
        }
        if need_graphics && (t.code == 310 || field(t.code) == Some(Field::Data)) {
            out.push(Tag::i(160, graphics_bytes));
            need_graphics = false;
        }
        match field(t.code) {
            Some(f) => {
                if let Some(code) = code_for(f, version) {
                    out.push(Tag { code, value: t.value.clone() });
                }
            }
            None => out.push(t.clone()),
        }
    }
    if need_graphics && dxf_data.is_none() {
        out.push(Tag::i(160, graphics_bytes));
    }
    out.extend_from_slice(data);
}

/// Where the object's own DXF groups start in the record `body`: after the data format (70) when that
/// is DXF and no size or binary data follows it, and after an entity's graphics.
fn dxf_data_start(body: &[Tag]) -> Option<usize> {
    if !body.iter().any(|t| t.code == 70) {
        return None;
    }
    let groups: Vec<_> = body.iter().map(|t| (t.code, t.str())).collect();
    proxy_dxf_data(&groups).filter(|d| !d.sizes).map(|d| d.start)
}

/// Bytes of the 310 groups that precede the data-size field. Those are the graphics stream; the
/// groups after the data size belong to the object data, so they are not counted.
fn graphics_stream_bytes(own: &[Tag]) -> i64 {
    let mut bytes = 0i64;
    for t in own {
        if field(t.code) == Some(Field::Data) {
            break;
        }
        if t.code == 310 {
            bytes = bytes.saturating_add(i64::try_from(t.str().trim().len() / 2).unwrap_or(i64::MAX));
        }
    }
    bytes
}

/// The proxy's drawing format (DWG version in the low word, maintenance release in the high
/// word), from a 95 or from 71 and 97.
fn drawing_format(own: &[Tag]) -> Option<i64> {
    let get = |code| own.iter().find(|t| t.code == code).map(|t| t.value.as_i64());
    get(95).map(|f| f & 0xFFFF_FFFF).or_else(|| get(71).map(|lo| ((get(97).unwrap_or(0) & 0xFFFF) << 16) | (lo & 0xFFFF)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(groups: &[(i32, &str)]) -> Vec<Tag> {
        groups.iter().map(|(c, v)| Tag::s(*c, *v)).collect()
    }

    fn codes(tags: &[Tag]) -> Vec<(i32, String)> {
        tags.iter().map(|t| (t.code, t.str())).collect()
    }

    /// A proxy object as a 2010 DWG brings it (the record in the report).
    fn from_2010() -> Vec<Tag> {
        record(&[
            (0, "ACAD_PROXY_OBJECT"),
            (5, "2CBA9C"),
            (100, "AcDbProxyObject"),
            (90, "499"),
            (91, "521"),
            (95, "393245"),
            (70, "0"),
            (162, "0"),
            (161, "303"),
            (310, "00FF"),
            (340, "1F"),
            (94, "0"),
            (0, "ENDSEC"),
        ])
    }

    fn own(tags: &[Tag]) -> Vec<(i32, String)> {
        codes(tags).into_iter().skip(3).take_while(|(c, _)| *c != 0).collect()
    }

    fn s(c: i32, v: &str) -> (i32, String) {
        (c, v.to_string())
    }

    #[test]
    fn a_2010_proxy_takes_each_versions_layout() {
        // 393245 = 0x6001D: DWG version 29, maintenance release 6.
        let mut t = from_2010();
        proxy_layout(&mut t, Version::R2000);
        assert_eq!(own(&t), [s(90, "499"), s(91, "521"), s(95, "393245"), s(70, "0"), s(93, "303"), s(310, "00FF"), s(340, "1F"), s(94, "0")]);
        let mut t = from_2010();
        proxy_layout(&mut t, Version::R2007);
        assert_eq!(
            own(&t),
            [s(90, "499"), s(91, "521"), s(95, "393245"), s(70, "0"), s(96, "0"), s(93, "303"), s(310, "00FF"), s(340, "1F"), s(94, "0")]
        );
        let mut t = from_2010();
        proxy_layout(&mut t, Version::R2010);
        // No graphics size was stored. The 310 follows the data size, so the graphics stream is
        // empty and 160 is 0, placed before 161 (#3972).
        assert_eq!(
            own(&t),
            [
                s(90, "499"),
                s(91, "521"),
                s(95, "393245"),
                s(70, "0"),
                s(162, "0"),
                s(160, "0"),
                s(161, "303"),
                s(310, "00FF"),
                s(340, "1F"),
                s(94, "0")
            ]
        );
        let mut t = from_2010();
        proxy_layout(&mut t, Version::R2018);
        assert_eq!(
            own(&t),
            [
                s(90, "499"),
                s(91, "521"),
                s(71, "29"),
                s(97, "6"),
                s(70, "0"),
                s(162, "0"),
                s(160, "0"),
                s(161, "303"),
                s(310, "00FF"),
                s(340, "1F"),
                s(94, "0"),
            ]
        );
        // And back from the 2018 form. The graphics size that 2010 required stays, as 92.
        proxy_layout(&mut t, Version::R2004);
        assert_eq!(
            own(&t),
            [s(90, "499"), s(91, "521"), s(95, "393245"), s(70, "0"), s(92, "0"), s(93, "303"), s(310, "00FF"), s(340, "1F"), s(94, "0")]
        );
        // The ENDSEC after it is untouched.
        assert_eq!(t.last().map(Tag::str).as_deref(), Some("ENDSEC"));
    }

    #[test]
    fn a_missing_graphics_size_counts_the_groups_before_the_data() {
        // Two hex digits are one byte. The 310 after 161 is object data and is not counted.
        let mut t = record(&[
            (0, "ACAD_PROXY_OBJECT"),
            (100, "AcDbProxyObject"),
            (90, "499"),
            (310, "00FF"),
            (310, "ABCD"),
            (161, "4"),
            (310, "AABBCCDD"),
            (94, "0"),
        ]);
        proxy_layout(&mut t, Version::R2010);
        // `own` skips the type, the subclass marker and group 90.
        assert_eq!(own(&t), [s(160, "4"), s(310, "00FF"), s(310, "ABCD"), s(161, "4"), s(310, "AABBCCDD"), s(94, "0")]);
        // A size that is already there is kept, not written a second time.
        let mut t = record(&[(0, "ACAD_PROXY_OBJECT"), (100, "AcDbProxyObject"), (160, "8"), (161, "4"), (310, "00")]);
        proxy_layout(&mut t, Version::R2010);
        assert_eq!(codes(&t), [s(0, "ACAD_PROXY_OBJECT"), s(100, "AcDbProxyObject"), s(160, "8"), s(161, "4"), s(310, "00")]);
    }

    /// The object's own groups after `70 1` use the layout's codes for other things: a 71 was
    /// taken for the drawing format and left out, a 93 took the version's code, and a 160 was
    /// added at the end (#4601).
    #[test]
    fn an_objects_own_dxf_groups_are_written_as_read() {
        let head = [(0, "ACAD_PROXY_OBJECT"), (100, "AcDbProxyObject"), (91, "500"), (71, "33"), (97, "2"), (70, "1")];
        let data = [(100, "AcDbX"), (71, "5"), (93, "7"), (95, "8"), (97, "9"), (160, "3"), (70, "0")];
        for version in [Version::R2000, Version::R2007, Version::R2013, Version::R2018] {
            for data in [&data[..], &[]] {
                let mut t = record(&[&head[..], data].concat());
                proxy_layout(&mut t, version);
                let format = if version >= Version::R2018 { vec![s(71, "33"), s(97, "2")] } else { vec![s(95, "131105")] };
                let mut expected = vec![s(0, "ACAD_PROXY_OBJECT"), s(100, "AcDbProxyObject"), s(91, "500")];
                expected.extend(format);
                expected.push(s(70, "1"));
                expected.extend(data.iter().map(|(c, v)| s(*c, v)));
                assert_eq!(codes(&t), expected, "{version:?}");
            }
        }
        // Sizes after the 70 are the layout's, even when they are 0 and no data follows.
        let mut t = record(&[&head[..], &[(160, "0"), (161, "0"), (94, "0")]].concat());
        proxy_layout(&mut t, Version::R2000);
        assert_eq!(codes(&t).split_off(5), [s(92, "0"), s(93, "0"), s(94, "0")]);
        // Also after an application's group, which stays as it is, like the DXF data after one.
        let app = [(102, "{ACME"), (160, "1"), (102, "}")];
        let sizes = [(92, "0"), (93, "0"), (94, "0")];
        for (groups, written) in
            [(&[(160, "0"), (161, "0"), (94, "0")], &sizes), (&[(100, "AcDbX"), (93, "7"), (160, "3")], &[(100, "AcDbX"), (93, "7"), (160, "3")])]
        {
            let mut t = record(&[&head[..], &app, groups].concat());
            proxy_layout(&mut t, Version::R2000);
            let expected: Vec<_> = app.iter().chain(written).map(|(c, v)| s(*c, v)).collect();
            assert_eq!(codes(&t).split_off(5), expected);
        }
    }

    /// A proxy entity can have its graphics on either side of the 70. They take the version's layout,
    /// and its own DXF groups are written as read.
    #[test]
    fn an_entitys_own_dxf_groups_are_written_as_read_next_to_its_graphics() {
        let marker = [(0, "ACAD_PROXY_ENTITY"), (100, "AcDbProxyEntity"), (91, "500")];
        let data =
            [(100, "AcDbX"), (71, "5"), (92, "7"), (93, "7"), (95, "8"), (96, "1"), (97, "9"), (160, "3"), (161, "4"), (162, "5"), (310, "AA")];
        for (version, format, size) in [
            (Version::R2000, vec![(95, "131105")], 92),
            (Version::R2007, vec![(95, "131105")], 92),
            (Version::R2013, vec![(95, "131105")], 160),
            (Version::R2018, vec![(71, "33"), (97, "2")], 160),
        ] {
            for code in [92, 160] {
                let read = [(code, "3"), (310, "00FF"), (310, "11")];
                let written = [(size, "3"), (310, "00FF"), (310, "11")];
                for before in [true, false] {
                    let place = |format: &[(i32, &'static str)], graphics: &[(i32, &'static str)]| {
                        let kind = [(70, "1")];
                        let around = if before { [graphics, format, &kind].concat() } else { [format, &kind, graphics].concat() };
                        [&marker[..], &around, &data].concat()
                    };
                    let mut t = record(&place(&[(71, "33"), (97, "2")], &read));
                    proxy_layout(&mut t, version);
                    let expected: Vec<_> = place(&format, &written).into_iter().map(|(c, v)| s(c, v)).collect();
                    assert_eq!(codes(&t), expected, "{version:?}, {code}, before the 70: {before}");
                }
            }
        }
    }

    #[test]
    fn an_applications_102_group_is_not_read_as_proxy_fields() {
        let mut t = record(&[
            (0, "ACAD_PROXY_ENTITY"),
            (100, "AcDbProxyEntity"),
            (102, "{ACME"),
            (92, "7"),
            (95, "1"),
            (96, "5"),
            (310, "AABB"),
            (161, "9"),
            (102, "ACME}"),
            (160, "2"),
            (161, "16"),
            (310, "CC"),
            (95, "393245"),
        ]);
        proxy_layout(&mut t, Version::R2000);
        let app = [s(102, "{ACME"), s(92, "7"), s(95, "1"), s(96, "5"), s(310, "AABB"), s(161, "9"), s(102, "ACME}")];
        let got = codes(&t);
        assert_eq!(got[2..9], app, "the group is written as read");
        assert_eq!(got[9..], [s(92, "2"), s(93, "16"), s(310, "CC"), s(95, "393245")]);
        // No graphics size of its own: the one written counts only the proxy's own 310 groups.
        let mut t = record(&[(0, "ACAD_PROXY_ENTITY"), (100, "AcDbProxyEntity"), (102, "{ACME"), (310, "AABB"), (102, "}"), (161, "1"), (310, "CC")]);
        proxy_layout(&mut t, Version::R2010);
        assert_eq!(codes(&t)[2..], [s(102, "{ACME"), s(310, "AABB"), s(102, "}"), s(160, "0"), s(161, "1"), s(310, "CC")]);
    }

    #[test]
    fn an_entitys_common_groups_stay() {
        // Before the subclass marker, 92 and 160 are the entity's own proxy graphics.
        let mut t = record(&[
            (0, "ACAD_PROXY_ENTITY"),
            (100, "AcDbEntity"),
            (92, "4"),
            (310, "AA"),
            (100, "AcDbProxyEntity"),
            (90, "498"),
            (91, "500"),
            (160, "8"),
            (310, "BB"),
            (161, "16"),
            (310, "CC"),
            (94, "0"),
            (95, "393245"),
            (70, "0"),
        ]);
        proxy_layout(&mut t, Version::R2000);
        let c: Vec<i32> = t.iter().map(|x| x.code).collect();
        assert_eq!(c, [0, 100, 92, 310, 100, 90, 91, 92, 310, 93, 310, 94, 95, 70]);
    }

    #[test]
    fn other_records_and_hostile_values_are_safe() {
        let mut t = record(&[(0, "LINE"), (95, "1"), (100, "AcDbProxyObject"), (93, "1")]);
        let before = codes(&t);
        proxy_layout(&mut t, Version::R2018);
        assert_eq!(codes(&t), before, "not a proxy");
        // A huge or negative drawing format doesn't overflow.
        let mut t = record(&[(0, "ACAD_PROXY_OBJECT"), (100, "AcDbProxyObject"), (95, "-1"), (71, "99999999999")]);
        proxy_layout(&mut t, Version::R2018);
        assert_eq!(codes(&t), [s(0, "ACAD_PROXY_OBJECT"), s(100, "AcDbProxyObject"), s(71, "65535"), s(97, "65535"), s(160, "0")]);
        // No marker: left as it is.
        let mut t = record(&[(0, "ACAD_PROXY_OBJECT"), (93, "1")]);
        proxy_layout(&mut t, Version::R2018);
        assert_eq!(codes(&t), [s(0, "ACAD_PROXY_OBJECT"), s(93, "1")]);
    }
}
