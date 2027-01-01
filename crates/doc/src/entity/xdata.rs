//! Extended entity data (xdata): the groups 1000–1071 other applications attach to an entity,
//! kept raw in [`Common::xdata`](super::Common::xdata) as whole applications, each from its
//! `1001` group on. This module reads them per application, replaces or removes one
//! application's data, and checks data that comes from outside (a command's parameters, a LISP
//! list) before it goes onto an entity: input is hostile, so codes, values, brace nesting and
//! sizes are all checked and nothing here panics.

use super::{Mat3, RawTag, Vec2};

/// Most xdata groups one object may carry (AutoCAD allows 16 KB of xdata per object).
pub const MAX_XDATA_GROUPS: usize = 16_384;
/// Longest application name, in bytes.
pub const MAX_XDATA_APP_NAME: usize = 255;
/// Longest string value (groups 1000 and 1003), in bytes: what one DXF group holds.
pub const MAX_XDATA_STRING: usize = 255;
/// Longest binary chunk (group 1004), in bytes.
pub const MAX_XDATA_CHUNK: usize = 127;

/// Applications whose xdata CADCraft writes itself, from its own model, when a drawing is saved.
/// It is never kept as an entity's raw xdata (the reader models it) and can't be set as such:
/// a copy written beside the generated data would contradict it.
pub const RESERVED_XDATA_APPS: &[&str] = &["CADCRAFT", "ACADANNOTATIVE", "ACCMTRANSPARENCY", "ACAECLAYERSTANDARD"];

/// Whether `name` (any case) is one of [`RESERVED_XDATA_APPS`].
pub fn is_reserved_xdata_app(name: &str) -> bool {
    let up = name.trim().to_ascii_uppercase();
    RESERVED_XDATA_APPS.contains(&up.as_str())
}

/// Whether application `name`'s xdata on an entity of `kind` is written from the model rather
/// than kept raw: the [`RESERVED_XDATA_APPS`] on any entity, and `ACAD` on a dimension, whose
/// `ACAD` run (`DSTYLE`) holds its dimension-style overrides. The reader models those too, so
/// raw groups set under such a name would be dropped on save; they are refused instead.
/// [`is_model_xdata`] also knows the one list of a leader's `ACAD` run that is modelled.
pub fn is_model_xdata_app(name: &str, kind: &super::EntityKind) -> bool {
    is_reserved_xdata_app(name) || (name.trim().eq_ignore_ascii_case("ACAD") && matches!(kind, super::EntityKind::Dimension(_)))
}

/// The list in a dimension's or a leader's `ACAD` xdata that holds its dimension-style overrides.
const DSTYLE_LIST: &str = "DSTYLE";

/// Whether `groups` (one application's xdata, its `1001` left out) hold a list named `name`
/// (any case): a `1000 <name>` group followed by `1002 {`. A string that only reads `<name>`
/// starts no list.
fn has_xdata_list(groups: &[RawTag], name: &str) -> bool {
    groups.windows(2).any(
        |w| matches!(w, [n, open] if n.code == 1000 && n.value.trim().eq_ignore_ascii_case(name) && open.code == 1002 && open.value.trim() == "{"),
    )
}

/// Whether `groups`, given as raw xdata of application `name` for an entity of `kind`, hold
/// what is written from the model: all data of an application [`is_model_xdata_app`] names,
/// and on a leader an `ACAD` run with a `DSTYLE` list. A leader's `DSTYLE` list is its
/// dimension-style overrides, read into the leader and written from it; raw groups with one
/// would be dropped on save or contradict the overrides, so they are refused instead. The rest
/// of a leader's `ACAD` data is kept raw and may be set.
pub fn is_model_xdata(name: &str, groups: &[RawTag], kind: &super::EntityKind) -> bool {
    is_model_xdata_app(name, kind)
        || (name.trim().eq_ignore_ascii_case("ACAD") && matches!(kind, super::EntityKind::Leader(_)) && has_xdata_list(groups, DSTYLE_LIST))
}

/// Why an application name or a run of xdata groups was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XdataError(pub String);

impl std::fmt::Display for XdataError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for XdataError {}

fn err<T>(msg: impl Into<String>) -> Result<T, XdataError> {
    Err(XdataError(msg.into()))
}

/// Check an application name: not empty, at most [`MAX_XDATA_APP_NAME`] bytes, no control
/// characters and none of the characters a symbol table name can't hold.
pub fn check_xdata_app_name(name: &str) -> Result<(), XdataError> {
    let name = name.trim();
    if name.is_empty() {
        return err("an xdata application name must not be empty");
    }
    if name.len() > MAX_XDATA_APP_NAME {
        return err(format!("an xdata application name may have at most {MAX_XDATA_APP_NAME} bytes"));
    }
    if name.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c)) {
        return err(format!("`{name}` is not a valid xdata application name (no control characters or <>/\\\":;?*|,=`)"));
    }
    Ok(())
}

/// Whether `code` is an xdata group code an application's data may hold (`1001`, the
/// application name, is not one of them: it starts an application).
pub fn is_xdata_group(code: i32) -> bool {
    matches!(code, 1000 | 1002..=1005 | 1010..=1013 | 1020..=1023 | 1030..=1033 | 1040..=1042 | 1070 | 1071)
}

/// Check the groups of one application (after its `1001`): every code an xdata code with a
/// value of its kind, control strings `{` and `}` balanced, points complete (a `101x` group
/// followed by its `102x` and `103x`), at most [`MAX_XDATA_GROUPS`] groups.
pub fn check_xdata_groups(groups: &[RawTag]) -> Result<(), XdataError> {
    if groups.len() > MAX_XDATA_GROUPS {
        return err(format!("at most {MAX_XDATA_GROUPS} xdata groups per application"));
    }
    let mut depth: u32 = 0;
    let mut i = 0;
    while let Some(t) = groups.get(i) {
        let v = t.value.trim();
        match t.code {
            1000 | 1003 => {
                if t.value.len() > MAX_XDATA_STRING {
                    return err(format!("group {}: a string may have at most {MAX_XDATA_STRING} bytes", t.code));
                }
                if t.value.chars().any(|c| c == '\n' || c == '\r') {
                    return err(format!("group {}: a string may not hold a line break", t.code));
                }
            }
            1002 => match v {
                "{" => depth = depth.saturating_add(1),
                "}" => match depth.checked_sub(1) {
                    Some(d) => depth = d,
                    None => return err("group 1002: a `}` without its `{`"),
                },
                _ => return err("group 1002 must be `{` or `}`"),
            },
            1004 => {
                if v.len() > MAX_XDATA_CHUNK * 2 || v.len() % 2 != 0 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return err(format!("group 1004 must be hex text of an even length, at most {MAX_XDATA_CHUNK} bytes"));
                }
            }
            1005 => {
                if v.is_empty() || v.len() > 16 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return err("group 1005 must be a hex handle");
                }
            }
            1010..=1013 => {
                let (y, z) = (groups.get(i + 1), groups.get(i + 2));
                let complete = y.is_some_and(|y| y.code == t.code + 10) && z.is_some_and(|z| z.code == t.code + 20);
                if !complete {
                    return err(format!("group {}: a point needs its {} and {} groups", t.code, t.code + 10, t.code + 20));
                }
                for p in [Some(t), y, z].into_iter().flatten() {
                    real(p)?;
                }
                i += 3;
                continue;
            }
            1020..=1023 | 1030..=1033 => return err(format!("group {} may only follow its {} group", t.code, t.code - (t.code - 1010) / 10 * 10)),
            1040..=1042 => {
                real(t)?;
            }
            1070 => {
                let ok = v.parse::<i64>().is_ok_and(|n| i16::try_from(n).is_ok());
                if !ok {
                    return err("group 1070 must be a 16-bit integer");
                }
            }
            1071 => {
                let ok = v.parse::<i64>().is_ok_and(|n| i32::try_from(n).is_ok());
                if !ok {
                    return err("group 1071 must be a 32-bit integer");
                }
            }
            1001 => return err("group 1001 (an application name) can't be inside an application's data"),
            c => return err(format!("group {c} is not an xdata group code (1000–1071)")),
        }
        i += 1;
    }
    if depth != 0 {
        return err("group 1002: a `{` without its `}`");
    }
    Ok(())
}

fn real(t: &RawTag) -> Result<f64, XdataError> {
    match t.value.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => err(format!("group {} must be a finite number", t.code)),
    }
}

/// The applications of an xdata run, in order: each name as written and its groups after the
/// `1001`. Groups before the first `1001` belong to nobody and are left out.
pub fn xdata_apps(xdata: &[RawTag]) -> Vec<(&str, &[RawTag])> {
    let mut out = Vec::new();
    let mut start: Option<(usize, &str)> = None;
    for (i, t) in xdata.iter().enumerate() {
        if t.code != 1001 {
            continue;
        }
        if let Some((s, name)) = start.take() {
            out.push((name, xdata.get(s + 1..i).unwrap_or(&[])));
        }
        start = Some((i, t.value.trim()));
    }
    if let Some((s, name)) = start {
        out.push((name, xdata.get(s + 1..).unwrap_or(&[])));
    }
    out
}

/// The groups of application `app` (any case): those of its first run.
pub fn xdata_of<'a>(xdata: &'a [RawTag], app: &str) -> Option<&'a [RawTag]> {
    xdata_apps(xdata).into_iter().find(|(name, _)| name.eq_ignore_ascii_case(app.trim())).map(|(_, g)| g)
}

/// Replace the xdata of application `app` (any case) with `groups`, or remove it (`None`, or no
/// groups). Every run of that application goes; new data is appended after the other
/// applications' data, with its `1001` group. The groups are taken as given: check them with
/// [`check_xdata_groups`] first when they come from outside.
pub fn set_xdata_app(xdata: &mut Vec<RawTag>, app: &str, groups: Option<&[RawTag]>) {
    let app = app.trim();
    let mut kept: Vec<RawTag> = Vec::with_capacity(xdata.len());
    let mut skipping = false;
    for t in xdata.drain(..) {
        if t.code == 1001 {
            skipping = t.value.trim().eq_ignore_ascii_case(app);
        }
        if !skipping {
            kept.push(t);
        }
    }
    if let Some(groups) = groups.filter(|g| !g.is_empty()) {
        kept.push(RawTag { code: 1001, value: app.to_string() });
        kept.extend(groups.iter().cloned());
    }
    *xdata = kept;
}

/// Carry xdata through `m` with its object. The group code says how a value follows, whatever the
/// application: a position (`1011`) as a point of the object, a displacement (`1012`) without
/// the translation, a direction (`1013`) turned and mirrored with its length kept, a distance
/// (`1041`) and a scale factor (`1042`) by `m`'s scale (the mean one when `m` stretches
/// unevenly). Every other group stays, the plain point `1010` and real `1040` included. A value
/// that doesn't change keeps its text, and an incomplete point or unreadable number is left alone.
pub fn transform_xdata(xdata: &mut [RawTag], m: &Mat3) {
    let s = m.scale_factor();
    for i in 0..xdata.len() {
        let Some(code) = xdata.get(i).map(|t| t.code) else { continue };
        match code {
            1011..=1013 => {
                let Some((v, _)) = point_at(xdata, i, code) else { continue };
                let to = match code {
                    1011 => m.apply(v),
                    1012 => m.apply_vec(v),
                    _ => turned(v, m),
                };
                if to.is_finite() {
                    put_number(xdata, i, to.x);
                    put_number(xdata, i + 1, to.y);
                }
            }
            // A rotation's or a mirror's scale is 1 but for rounding.
            1041 | 1042 if (s - 1.0).abs() > 1e-12 => {
                if let Some(v) = number_at(xdata, i, code) {
                    put_number(xdata, i, v * s);
                }
            }
            _ => {}
        }
    }
}

/// Take `xdata` back with `back`, after an edit where [`transform_xdata`] by `to_shown` showed it.
/// `original` is the object's xdata before the edit: each value still as that shows it in the same
/// application's data gets its old text, since the way there and back would round it.
pub fn transform_xdata_back(xdata: &mut [RawTag], original: &[RawTag], to_shown: &Mat3, back: &Mat3) {
    let mut shown = original.to_vec();
    transform_xdata(&mut shown, to_shown);
    let (was, shown) = (xdata_apps(original), xdata_apps(&shown));
    let edited = xdata.to_vec();
    transform_xdata(xdata, back);
    // The original groups of the application at hand and how they were shown.
    let mut app: (&[RawTag], &[RawTag]) = (&[], &[]);
    // What follows the last value found: where it is now, and where it was.
    let mut next = (0, 0);
    for (i, t) in edited.iter().enumerate() {
        // How many of a value's groups change: a point's height doesn't.
        let len = match t.code {
            1001 => {
                let same = was.iter().zip(&shown).find(|((name, _), _)| name.eq_ignore_ascii_case(t.value.trim()));
                app = same.map_or((&[], &[]), |((_, was), (_, shown))| (*was, *shown));
                next = (i + 1, 0);
                continue;
            }
            1011..=1013 if point_at(&edited, i, t.code).is_some() => 2,
            1041 | 1042 => 1,
            _ => continue,
        };
        let (was, shown) = app;
        let now = edited.get(i..i + len);
        let unchanged = |at: &usize| shown.get(*at..*at + len) == now && (len == 1 || point_at(was, *at, t.code).is_some());
        let height = |of: &[RawTag], at: usize| point_at(of, at, t.code).map(|(_, z)| z);
        // Mostly as far from the last one as it was, else after it or anywhere, where other groups
        // put in or taken out left it.
        let places = || std::iter::once(next.1 + i.saturating_sub(next.0)).chain(next.1..was.len()).chain(0..was.len());
        // Two points can be shown at the same x and y: the one at this height first.
        let same = places().find(|at| unchanged(at) && height(shown, *at) == height(&edited, i));
        if let Some(at) = same.or_else(|| places().find(unchanged))
            && let (Some(to), Some(from)) = (xdata.get_mut(i..i + len), was.get(at..at + len))
        {
            to.clone_from_slice(from);
            next = (i + len, at + len);
        }
    }
}

/// The heights of xdata scaled by `f` with the height `base_z` landing at `at_z`, as SCALE and ALIGN
/// do their object's: a position's Z (`1031`) from `base_z`, a displacement's (`1032`) by `f` alone.
/// A direction keeps its own.
pub fn place_xdata_heights(xdata: &mut [RawTag], base_z: f64, f: f64, at_z: f64) {
    for i in 0..xdata.len() {
        if let Some((_, z)) = point_at(xdata, i, 1011) {
            put_number(xdata, i + 2, at_z + (z - base_z) * f);
        } else if let Some((_, z)) = point_at(xdata, i, 1012) {
            put_number(xdata, i + 2, z * f);
        }
    }
}

/// `v` turned and mirrored as `m` does, without its scales: an uneven scale turns no direction.
fn turned(v: Vec2, m: &Mat3) -> Vec2 {
    // The rotation, or the reflection, nearest to `m`'s linear part.
    let mirror = m.is_mirroring();
    let u = if mirror { Vec2::new(m.a - m.d, m.b + m.c) } else { Vec2::new(m.a + m.d, m.b - m.c) };
    let (cos, sin) = (u.x / u.len(), u.y / u.len());
    if mirror { Vec2::new(cos * v.x + sin * v.y, sin * v.x - cos * v.y) } else { Vec2::new(cos * v.x - sin * v.y, sin * v.x + cos * v.y) }
}

/// The complete point whose first group is at `i`, when that group's code is `code`: its x and y,
/// and its z.
fn point_at(xdata: &[RawTag], i: usize, code: i32) -> Option<(Vec2, f64)> {
    let xy = Vec2::new(number_at(xdata, i, code)?, number_at(xdata, i + 1, code + 10)?);
    Some((xy, number_at(xdata, i + 2, code + 20)?))
}

/// The finite number at `i`, when that group's code is `code`.
fn number_at(xdata: &[RawTag], i: usize, code: i32) -> Option<f64> {
    xdata.get(i).filter(|t| t.code == code).and_then(|t| real(t).ok())
}

/// Store `v` at `i`, unless it is not finite or already there.
fn put_number(xdata: &mut [RawTag], i: usize, v: f64) {
    if let Some(t) = xdata.get_mut(i)
        && v.is_finite()
        && real(t).ok() != Some(v)
    {
        t.value = craft_dxf::format_real(v);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn t(code: i32, value: &str) -> RawTag {
        RawTag { code, value: value.into() }
    }

    /// `ACAD` xdata is modelled as a DSTYLE list on a leader (a name followed by an opening
    /// brace, anywhere in the run, any case), and not on another entity or under another name.
    #[test]
    fn a_leaders_dstyle_list_is_model_data_and_its_other_acad_data_is_not() {
        use super::super::{EntityKind, Leader, Line};
        use cadcraft_geom::Vec3;
        let leader = EntityKind::Leader(Leader {
            vertices: vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)],
            arrow: true,
            spline: false,
            style: "Standard".into(),
            overrides: serde_json::Map::new(),
        });
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) });
        let list = [t(1000, "MINE"), t(1000, " dstyle "), t(1002, "{"), t(1070, "41"), t(1040, "9.0"), t(1002, "}")];
        let loose = [t(1000, "DSTYLE"), t(1070, "41"), t(1000, "OTHER"), t(1002, "{"), t(1002, "}")];
        assert!(is_model_xdata("acad", &list, &leader));
        assert!(!is_model_xdata("ACAD", &loose, &leader), "a string that only reads DSTYLE starts no list");
        assert!(!is_model_xdata("ACAD", &[], &leader));
        assert!(!is_model_xdata("ACME", &list, &leader), "another application's list is its own");
        assert!(!is_model_xdata("ACAD", &list, &line));
        assert!(is_model_xdata("CADCRAFT", &[], &leader) && is_model_xdata("CADCRAFT", &[], &line));
    }

    #[test]
    fn an_uneven_scale_does_not_turn_a_direction() {
        let uneven = Mat3 { a: 2.0, b: 0.0, c: 0.0, d: 3.0, e: 5.0, f: 0.0 };
        let mut x = vec![t(1013, "1"), t(1023, "1"), t(1033, "0")];
        let before = x.clone();
        transform_xdata(&mut x, &uneven);
        assert_eq!(x, before);
        // Mirrored in x as well, it is only mirrored.
        transform_xdata(&mut x, &Mat3 { a: -2.0, ..uneven });
        assert!((number_at(&x, 0, 1013).unwrap() + 1.0).abs() < 1e-12 && (number_at(&x, 1, 1023).unwrap() - 1.0).abs() < 1e-12, "{x:?}");
    }

    #[test]
    fn an_incomplete_point_is_left_alone() {
        let before = vec![t(1011, "1"), t(1021, "2"), t(1070, "1"), t(1031, "4"), t(1012, "1"), t(1022, "2"), t(1032, "far")];
        let mut x = before.clone();
        transform_xdata(&mut x, &Mat3::scale_about(Vec2::ZERO, 2.0));
        place_xdata_heights(&mut x, 0.0, 2.0, 1.0);
        assert_eq!(x, before);
    }

    #[test]
    fn apps_are_split_at_their_names() {
        let x = vec![t(1001, "A"), t(1000, "one"), t(1070, "1"), t(1001, "b"), t(1000, "two")];
        let apps = xdata_apps(&x);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].0, "A");
        assert_eq!(apps[0].1.len(), 2);
        assert_eq!(apps[1], ("b", &x[4..]));
        assert_eq!(xdata_of(&x, "B"), Some(&x[4..]));
        assert_eq!(xdata_of(&x, "c"), None);
        assert!(xdata_apps(&[t(1000, "stray")]).is_empty());
    }

    #[test]
    fn set_replaces_removes_and_appends() {
        let mut x = vec![t(1001, "A"), t(1000, "one"), t(1001, "B"), t(1000, "two"), t(1001, "a"), t(1000, "dup")];
        set_xdata_app(&mut x, "a", Some(&[t(1070, "7")]));
        assert_eq!(x, vec![t(1001, "B"), t(1000, "two"), t(1001, "a"), t(1070, "7")]);
        set_xdata_app(&mut x, "B", None);
        assert_eq!(x, vec![t(1001, "a"), t(1070, "7")]);
        set_xdata_app(&mut x, "C", Some(&[]));
        assert_eq!(x.len(), 2);
        set_xdata_app(&mut x, "A", None);
        assert!(x.is_empty());
    }

    #[test]
    fn checks_accept_every_kind_and_refuse_bad_data() {
        let good = vec![
            t(1000, "text"),
            t(1002, "{"),
            t(1003, "Layer"),
            t(1004, "DEADBEEF"),
            t(1005, "1A2"),
            t(1010, "1.5"),
            t(1020, "2"),
            t(1030, "0"),
            t(1040, "2.5"),
            t(1041, "1e3"),
            t(1042, "-1"),
            t(1070, "32767"),
            t(1071, "2147483647"),
            t(1002, "}"),
        ];
        assert_eq!(check_xdata_groups(&good), Ok(()));
        for bad in [
            vec![t(1002, "}")],
            vec![t(1002, "{")],
            vec![t(1002, "x")],
            vec![t(1001, "APP")],
            vec![t(999, "comment")],
            vec![t(8, "layer")],
            vec![t(1010, "1"), t(1020, "2")],
            vec![t(1020, "2")],
            vec![t(1010, "nan"), t(1020, "2"), t(1030, "3")],
            vec![t(1040, "inf")],
            vec![t(1040, "x")],
            vec![t(1070, "40000")],
            vec![t(1071, "3000000000")],
            vec![t(1004, "ABC")],
            vec![t(1004, "XY")],
            vec![t(1005, "")],
            vec![t(1005, "zz")],
            vec![t(1000, &"x".repeat(256))],
            vec![t(1000, "a\nb")],
            vec![t(1000, "x"); MAX_XDATA_GROUPS + 1],
        ] {
            assert!(check_xdata_groups(&bad).is_err(), "{:?}", bad.first());
        }
        assert_eq!(check_xdata_app_name("PE_URL"), Ok(()));
        assert_eq!(check_xdata_app_name("My App-1.0$"), Ok(()));
        for bad in ["", " ", "a*b", "a\tb", "x/y", &"n".repeat(256)] {
            assert!(check_xdata_app_name(bad).is_err(), "{bad:?}");
        }
        assert!(is_reserved_xdata_app("cadcraft") && !is_reserved_xdata_app("ACAD"));
    }

    /// Back from an edit, only the values the edit changed go through the inverse; the others get
    /// their old text, also when other groups or applications came before them.
    #[test]
    fn xdata_nobody_changed_comes_back_with_its_own_text() {
        let (there, back) = (Mat3::translate(Vec2::new(-512345.67, 0.0)), Mat3::translate(Vec2::new(512345.67, 0.0)));
        let point = |x: &str| [t(1011, x), t(1021, "0.10"), t(1031, "0.3")];
        let original = [vec![t(1001, "A")], point("0.1").to_vec(), point("0.7").to_vec()].concat();
        let mut shown = original.clone();
        transform_xdata(&mut shown, &there);
        assert_ne!(shown, original);

        let mut x = [vec![t(1001, "B"), t(1041, "2")], shown.clone(), vec![t(1001, "C")], point("5").to_vec()].concat();
        x.insert(3, t(1070, "1"));
        x[5].value = "9".into();
        transform_xdata_back(&mut x, &original, &there, &back);
        let mut want = original.clone();
        want.insert(1, t(1070, "1"));
        want[3].value = "9".into();
        // The first point was changed, so it alone went through the inverse.
        assert_ne!(x[4], want[2]);
        x[4] = want[2].clone();
        assert_eq!(x[2..2 + want.len()], want[..]);
        assert_eq!(x.last(), Some(&t(1031, "0.3")));
        assert_eq!(real(&x[x.len() - 3]).ok(), Some(5.0 + 512345.67));
    }

    /// Points shown at the same x and y each get their own text back: told apart by their height,
    /// else by their order.
    #[test]
    fn points_shown_at_the_same_place_keep_their_own_text() {
        let (there, back) = (Mat3::translate(Vec2::new(-512345.67, 0.0)), Mat3::translate(Vec2::new(512345.67, 0.0)));
        let point = |x: &str, z: &str| vec![t(1011, x), t(1021, "0"), t(1031, z)];
        let there_and_back = |original: &[RawTag], edit: &dyn Fn(&mut Vec<RawTag>)| {
            let mut x = original.to_vec();
            transform_xdata(&mut x, &there);
            assert_eq!(x[1].value, x[4].value, "shown at the same place");
            edit(&mut x);
            transform_xdata_back(&mut x, original, &there, &back);
            x
        };
        let app = vec![t(1001, "A")];
        let original = [app.clone(), point("0.1", "1"), point("0.09999999997671694", "2")].concat();
        // The first point is taken out.
        let x = there_and_back(&original, &|x| drop(x.drain(1..4)));
        assert_eq!(x, [app.clone(), point("0.09999999997671694", "2")].concat());
        // Only the height of the second is changed.
        let x = there_and_back(&original, &|x| x[6].value = "7".into());
        assert_eq!(x, [app.clone(), point("0.1", "1"), point("0.09999999997671694", "7")].concat());
        // At one height, with a group put in between them.
        let original = [app.clone(), point("0.1", "1"), point("0.100000000001", "1")].concat();
        let x = there_and_back(&original, &|x| x.insert(4, t(1070, "1")));
        assert_eq!(x, [app, point("0.1", "1"), vec![t(1070, "1")], point("0.100000000001", "1")].concat());
    }
}
