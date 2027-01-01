//! UCS an UCSICON: the current user coordinate system ([`crate::ucs`]) and its icon.
//!
//! UCS sets the current UCS of the space commands act on: by an origin and points on the new X
//! axis and XY plane (the default option), World, Previous, NAmed (Restore, Save, Delete, `?`),
//! OBject (lined up with an object), View and Z (a turn about Z). X, Y, ZAxis and Face tilt the
//! UCS out of the XY plane, which CADCraft doesn't draw in yet; they say so. A UCS change is part
//! of the command's undo step, as an edit is.

use cadcraft_doc::{Drawing, EntityKind, Space, Ucs};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::utility::num_text;
use super::{CommandSpec, bad, str_param};
use crate::prompt::{Accept, Input, Interactive, Prompt, Step};
use crate::ucs::{UcsFrame, named};
use crate::{EngineError, Result, Session};

/// The UCS command's options, as typed.
const OPTIONS: &[&str] = &["Face", "NAmed", "OBject", "Previous", "View", "World", "X", "Y", "Z", "ZAxis"];

/// Characters a UCS name can't hold.
const BAD_NAME_CHARS: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'];

/// Longest UCS name.
const MAX_NAME: usize = 255;

/// Most UCS table records a drawing keeps (a hostile script can't grow it without bound).
const MAX_NAMED: usize = 10_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("ucs", "UCS", run_ucs)
            .params(
                "{option?: origin|world|previous|named|object|view|z|x|y|zaxis|face (default origin), origin?: [x,y(,z)], xPoint?, xyPoint? \
                 (origin: the new origin, and points on its positive X axis and on the positive-Y side of its XY plane; without them \
                 the axes stay), angle? (z: degrees counterclockwise about Z, default UCSAXISANG), action?: restore|save|delete|list \
                 (named), name? (named; delete and list take wildcards and commas), replace?: bool (save over an existing name), \
                 handle?, at? (object: the object and the point it is picked at)} → {ucs: {name, origin, xAxis, yAxis}}. Points \
                 are world coordinates. x, y, zaxis and face tilt the UCS out of the XY plane and are not available yet.",
            )
            .interactive(|_| Ok(Box::new(UcsM::default()))),
        CommandSpec::new("ucs.world", "World", |s, p| run_ucs(s, &with_option(p, "world")))
            .menu(&["Tools", "New UCS", "World"])
            .params("{} (the World UCS)"),
        CommandSpec::new("ucs.origin", "Origin", |s, p| run_ucs(s, &with_option(p, "origin")))
            .menu(&["Tools", "New UCS", "Origin"])
            .params("{origin: [x,y(,z)]} (moves the UCS, keeping its axes)")
            .interactive(|_| Ok(Box::new(UcsM::starting(Stage::OriginOnly)))),
        CommandSpec::new("ucs.3point", "3 Point", |s, p| run_ucs(s, &with_option(p, "origin")))
            .menu(&["Tools", "New UCS", "3 Point"])
            .params("{origin, xPoint?, xyPoint?} (as `ucs` origin)")
            .interactive(|_| Ok(Box::new(UcsM::starting(Stage::ThreePoint)))),
        CommandSpec::new("ucs.view", "View", |s, p| run_ucs(s, &with_option(p, "view")))
            .menu(&["Tools", "New UCS", "View"])
            .params("{} (XY plane square to the view, X along the screen's horizontal so it follows the view twist, origin kept)"),
        CommandSpec::new("ucs.z", "Z", |s, p| run_ucs(s, &with_option(p, "z")))
            .menu(&["Tools", "New UCS", "Z"])
            .params("{angle?} (degrees counterclockwise about Z, default UCSAXISANG)")
            .interactive(|_| Ok(Box::new(UcsM::starting(Stage::ZAngle)))),
        CommandSpec::new("ucsicon", "UCS Icon", run_ucsicon)
            .params("{on?: bool, origin?: bool} (UCSICON: the icon shown, and at the UCS origin when that is on screen) → {on, origin}")
            // Undoable like SETVAR: UCSICON lives in the drawing, so without a step of its own an
            // undo of the edit before it would put the old value back.
            .interactive(|_| Ok(Box::new(UcsIconM))),
    ]
}

fn with_option(p: &Value, option: &str) -> Value {
    let mut p = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(o) = p.as_object_mut() {
        o.insert("option".into(), json!(option));
    }
    p
}

/// A JSON point with an optional Z: `[x, y]`, `[x, y, z]` or `{x, y, z?}`. A Z that is given
/// must be a number (only a missing or null one is 0).
fn point3(v: &Value) -> Option<Vec3> {
    let z = |z: Option<&Value>| match z {
        None | Some(Value::Null) => Some(0.0),
        Some(z) => z.as_f64(),
    };
    let p = if let Some(a) = v.as_array() {
        Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, z(a.get(2))?)
    } else {
        Vec3::new(v.get("x")?.as_f64()?, v.get("y")?.as_f64()?, z(v.get("z"))?)
    };
    p.is_finite().then_some(p)
}

fn point3_param(cmd: &str, p: &Value, key: &str) -> Result<Option<Vec3>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => point3(v).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite point [x, y] or [x, y, z]"))),
    }
}

/// `UCS` as JSON: the result is the new current UCS.
fn run_ucs(s: &mut Session, p: &Value) -> Result<Value> {
    let option = str_param(p, "option").unwrap_or("origin").trim().to_ascii_lowercase();
    match option.as_str() {
        "origin" | "3point" => {
            let origin = point3_param("ucs", p, "origin")?.ok_or_else(|| bad("ucs", "`origin` ([x, y] or [x, y, z]) is required"))?;
            let x = point3_param("ucs", p, "xPoint")?;
            let xy = point3_param("ucs", p, "xyPoint")?;
            if xy.is_some() && x.is_none() {
                return Err(bad("ucs", "`xyPoint` needs `xPoint`"));
            }
            set_by_points(s, origin, x, xy)?;
        }
        "world" | "w" => s.set_ucs(UcsFrame::WORLD, "")?,
        "previous" | "p" => {
            if !s.ucs_previous()? {
                return Err(bad("ucs", "there is no previous UCS"));
            }
        }
        "view" | "v" => s.set_ucs(view_ucs(s), "")?,
        "z" => {
            let deg = match p.get("angle") {
                None | Some(Value::Null) => axis_angle(s),
                Some(v) => v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad("ucs", "`angle` must be a finite number of degrees"))?,
            };
            rotate_z(s, deg.to_radians())?;
        }
        "object" | "ob" => {
            let h = super::targets(s, p)?.first().copied().ok_or_else(|| bad("ucs", "`handle` (the object) is required"))?;
            let at = p.get("at").and_then(super::point_value);
            set_by_object(s, h, at)?;
        }
        "named" | "na" => {
            let action = str_param(p, "action").unwrap_or("restore").trim().to_ascii_lowercase();
            let name = str_param(p, "name").map(str::trim).unwrap_or_default().to_string();
            match action.as_str() {
                "restore" | "r" => restore(s, &name).map_err(|e| bad("ucs", e))?,
                "save" | "s" => save(s, &name, p.get("replace").and_then(Value::as_bool).unwrap_or(false)).map_err(|e| bad("ucs", e))?,
                "delete" | "d" => {
                    let n = delete(s, if name.is_empty() { "" } else { &name })?;
                    return Ok(json!({ "deleted": n, "ucs": ucs_json(s) }));
                }
                "list" | "?" => return Ok(json!({ "list": list(s, if name.is_empty() { "*" } else { &name }), "ucs": ucs_json(s) })),
                other => return Err(bad("ucs", format!("unknown named action `{other}` (restore, save, delete or list)"))),
            }
        }
        "x" | "y" | "zaxis" | "za" | "face" | "f" => return Err(bad("ucs", tilted_message(&option))),
        other => return Err(bad("ucs", format!("unknown option `{other}`"))),
    }
    Ok(json!({ "ucs": ucs_json(s) }))
}

fn ucs_json(s: &Session) -> Value {
    let (u, name) = s.ucs_named();
    let p = |v: Vec3| json!([v.x, v.y, v.z]);
    json!({ "name": name, "origin": p(u.origin), "xAxis": p(u.x), "yAxis": p(u.y), "world": u.is_world() })
}

fn tilted_message(option: &str) -> String {
    let label = match option {
        "x" => "UCS X",
        "y" => "UCS Y",
        "zaxis" | "za" => "UCS ZAxis",
        _ => "UCS Face",
    };
    format!("{label} tilts the UCS out of the XY plane, which is not available yet.")
}

/// The UCSAXISANG default for Z, in degrees.
fn axis_angle(s: &Session) -> f64 {
    s.doc().map(|d| d.header.i64("UCSAXISANG", 90)).unwrap_or(90) as f64
}

/// A 2D point of the current UCS's XY plane as a 3D world point.
fn on_plane(s: &Session, p: Vec2) -> Vec3 {
    p.to3(s.ucs().origin.z)
}

/// The UCS through `origin`, with points on its X axis and in its XY plane (world points).
fn set_by_points(s: &mut Session, origin: Vec3, x: Option<Vec3>, xy: Option<Vec3>) -> Result<()> {
    let f = s.ucs().from_points(origin, x, xy).ok_or_else(|| EngineError::Other("Those points don't define a UCS: they lie on one line.".into()))?;
    // Only new axes are refused out of the XY plane: a new origin alone keeps the axes the UCS
    // has, tilted or not, as the interactive Origin option does.
    if x.is_some() && !f.is_planar() {
        return Err(EngineError::Other("That UCS is tilted out of the XY plane (or turned over), which is not available yet.".into()));
    }
    s.set_ucs(f, "")
}

/// UCS View: the XY plane square to the view (a plan view), at the current origin, with X
/// along the screen's horizontal. The drawing appears turned by the view twist (the Model tab's,
/// or the active layout viewport's), so the screen's X is the world direction at -twist.
fn view_ucs(s: &Session) -> UcsFrame {
    let twist = cadcraft_geom::norm_angle(s.state().map_or(0.0, |st| st.view().twist));
    UcsFrame::WORLD.rotated_z(-twist).with_origin(s.ucs().origin)
}

fn rotate_z(s: &mut Session, angle: f64) -> Result<()> {
    let f = s.ucs().rotated_z(angle);
    s.set_ucs(f, "")
}

/// UCS OBject: the UCS lined up with object `h`, picked at `at` (world) when known.
fn set_by_object(s: &mut Session, h: cadcraft_doc::Handle, at: Option<Vec2>) -> Result<()> {
    let d = s.doc()?;
    let e = d.entity(h).ok_or_else(|| EngineError::Other("No such object.".into()))?;
    let ext = e.common.extrusion;
    if ext.is_finite() && (ext.x.abs() > 1e-9 || ext.y.abs() > 1e-9 || ext.z < 0.0) {
        return Err(EngineError::Other("That object lies in a tilted plane; a UCS out of the XY plane is not available yet.".into()));
    }
    let f = object_frame(d, &e.common, &s.ucs(), &e.kind, at)?;
    s.set_ucs(f, "")
}

/// A frame at `o` whose X axis points along `dir` in the XY plane.
fn along(o: Vec3, dir: Vec2) -> Result<UcsFrame> {
    UcsFrame::new(o, dir.to3(0.0), dir.perp().to3(0.0))
        .ok_or_else(|| EngineError::Other("That object has no direction to line the UCS up with.".into()))
}

/// The insertion point a TEXT or ATTDEF puts the UCS origin at: its stored baseline start,
/// or — when a value edit spent it to the alignment point (the writer's signal to recompute
/// the baseline on save) — the baseline start recomputed for the text as it now stands.
pub(crate) fn text_origin(d: &Drawing, t: &cadcraft_doc::Text, rotation: f64) -> Vec3 {
    use cadcraft_doc::{HAlign, VAlign};
    let justified = !matches!((t.halign, t.valign), (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _));
    let Some(a) = t.align_pt.filter(|_| justified) else { return t.insert };
    // Spent within the writer's tolerance (at_alignment), not only exactly on
    // the alignment point: the writer recomputes in both cases.
    if t.insert.xy().dist(a.xy()) > 1e-6 * t.height.abs() {
        return t.insert;
    }
    let ts = d.text_style(&t.style).cloned().unwrap_or_default();
    let (h, v) = cadcraft_render::text_align(t.halign, t.valign);
    let p = cadcraft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: Some(a.xy()),
        height: d.text_height(t),
        rotation,
        width_factor: t.width_factor,
        oblique: t.oblique,
        h,
        v,
        backwards: t.backwards,
        upside_down: t.upside_down,
    };
    let q = cadcraft_fonts::baseline_start(&cadcraft_render::style_font(&ts), &t.value, &p);
    if q.is_finite() { Vec3::new(q.x, q.y, t.insert.z) } else { t.insert }
}

/// The UCS OBject rules: where each kind of object puts the origin and the X axis.
fn object_frame(d: &Drawing, common: &cadcraft_doc::Common, cur: &UcsFrame, kind: &EntityKind, at: Option<Vec2>) -> Result<UcsFrame> {
    let near = |a: Vec2, b: Vec2| at.is_none_or(|p| p.dist(a) <= p.dist(b));
    match kind {
        // The endpoint nearer the pick; X along the line.
        EntityKind::Line(l) => {
            let (o, other) = if near(l.a.xy(), l.b.xy()) { (l.a, l.b) } else { (l.b, l.a) };
            along(o, other.xy() - o.xy())
        }
        // The centre; X through the endpoint nearer the pick.
        EntityKind::Arc(a) => {
            let (e0, e1) = (Vec2::polar(a.center.xy(), a.radius, a.start), Vec2::polar(a.center.xy(), a.radius, a.end));
            let e = if near(e0, e1) { e0 } else { e1 };
            along(a.center, e - a.center.xy())
        }
        // The centre; X through the pick.
        EntityKind::Circle(c) => {
            let d = at.map(|p| p - c.center.xy()).filter(|d| d.len() > 1e-12).unwrap_or(cur.x.xy());
            along(c.center, d)
        }
        // The first vertex; X toward the next one.
        EntityKind::LwPolyline(p) => {
            let first = p.vertices.first().map(|v| v.p).ok_or_else(|| EngineError::Other("That polyline has no vertices.".into()))?;
            let next = p.vertices.iter().map(|v| v.p).find(|q| q.dist(first) > 1e-12).ok_or_else(|| EngineError::Other("That polyline has no length.".into()))?;
            along(first.to3(p.elevation), next - first)
        }
        // The point; the X axis stays as it is.
        EntityKind::Point(p) => along(p.p, cur.x.xy()),
        // The insertion point; X along the object's rotation. Text the layout
        //orientation turns (AcadAnnoPO) is drawn unrotated, so both the baseline
        // and the X axis follow the effective rotation.
        EntityKind::Text(t) => {
            let rotation = if common.matches_layout_orientation() { 0.0 } else { t.rotation };
            along(text_origin(d, t, rotation), Vec2::from_angle(rotation))
        }
        // An ATTDEF with no default value displays its tag; with one, its value —
        // the same rule the writer's baseline uses, so origin and saved group 10
        // agree either way.
        EntityKind::AttDef(a) => {
            let mut t = a.text.clone();
            if t.value.is_empty() {
                t.value = a.tag.clone();
            }
            along(text_origin(d, &t, a.text.rotation), Vec2::from_angle(a.text.rotation))
        }
        EntityKind::Insert(i) => along(i.insert, Vec2::from_angle(i.rotation)),
        // The first corner; X toward the second.
        EntityKind::Solid(so) | EntityKind::Trace(so) => {
            let [a, b, ..] = so.corners;
            along(a, b.xy() - a.xy())
        }
        // The first corner; X toward the second, Y toward the fourth.
        EntityKind::Face3d(f) => {
            let [a, b, _, d] = f.corners;
            let frame = UcsFrame::new(a, b - a, d - a).ok_or_else(|| EngineError::Other("That face has no area to line the UCS up with.".into()))?;
            if frame.is_planar() {
                Ok(frame)
            } else {
                Err(EngineError::Other("That face lies out of the XY plane; a UCS out of it is not available yet.".into()))
            }
        }
        // The middle of the text; the X axis stays as it is.
        EntityKind::Dimension(dm) => along(dm.text_mid, cur.x.xy()),
        _ => Err(EngineError::Other("The UCS can't be lined up with that kind of object (lines, arcs, circles, polylines, points, text, blocks, 2D solids, 3D faces and dimensions can).".into())),
    }
}

/// A usable UCS name, or why not.
fn check_name(name: &str) -> std::result::Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("A UCS name is required.".into());
    }
    if n.chars().count() > MAX_NAME {
        return Err(format!("A UCS name has at most {MAX_NAME} characters."));
    }
    if n.contains(BAD_NAME_CHARS) || n.chars().any(char::is_control) {
        return Err(format!("\"{n}\" is not a valid UCS name."));
    }
    if n.eq_ignore_ascii_case("*WORLD*") || n.eq_ignore_ascii_case("WORLD") {
        return Err("\"World\" is the World UCS; save under another name.".into());
    }
    Ok(n.to_string())
}

fn restore(s: &mut Session, name: &str) -> std::result::Result<(), String> {
    let d = s.doc().map_err(|e| e.to_string())?;
    let (f, n) = named(d, name).ok_or_else(|| format!("Cannot find UCS \"{}\".", name.trim()))?;
    if !f.is_planar() {
        // Kept and saved as read, but not current until tilted UCSs are available.
        return Err(format!("UCS \"{n}\" is tilted out of the XY plane, which is not available yet."));
    }
    s.set_ucs(f, &n).map_err(|e| e.to_string())
}

fn exists(d: &Drawing, name: &str) -> bool {
    d.ucss.iter().any(|u| u.name.eq_ignore_ascii_case(name))
}

/// Save the current UCS as `name` (replacing a UCS of that name only with `replace`); it is then
/// the current UCS's name.
fn save(s: &mut Session, name: &str, replace: bool) -> std::result::Result<(), String> {
    let n = check_name(name)?;
    let frame = s.ucs();
    // Refused before the drawing is touched, so a refused save leaves it unmodified.
    let d = s.doc().map_err(|e| e.to_string())?;
    let replaced = exists(d, &n);
    if replaced && !replace {
        return Err(format!("UCS \"{n}\" already exists."));
    }
    if !replaced && d.ucss.len() >= MAX_NAMED {
        return Err(format!("A drawing keeps at most {MAX_NAMED} named UCSs."));
    }
    let d = s.doc_mut().map_err(|e| e.to_string())?;
    match d.ucss.iter_mut().find(|u| u.name.eq_ignore_ascii_case(&n)) {
        Some(u) => *u = frame.record(&u.name.clone()),
        None => d.ucss.push(frame.record(&n)),
    }
    let kept = d.ucss.iter().find(|u| u.name.eq_ignore_ascii_case(&n)).map(|u| u.name.clone()).unwrap_or(n);
    if replaced {
        // A UCS that still carries the name but not the new frame (another space's current UCS, a
        // UCS Previous entry) is no longer that named UCS: it keeps its axes and loses the name.
        unname_where(d, |u| u.name.trim().eq_ignore_ascii_case(&kept) && UcsFrame::of(u).is_none_or(|f| !same_frame(&f, &frame)));
    }
    s.set_ucs(frame, &kept).map_err(|e| e.to_string())
}

/// Whether two frames are the same UCS to rounding (the rule the DXF reader and writer use to
/// keep a current UCS's name).
fn same_frame(a: &UcsFrame, b: &UcsFrame) -> bool {
    (a.origin - b.origin).len() <= 1e-9 + 1e-14 * a.origin.len() && (a.x - b.x).len() <= 1e-9 && (a.y - b.y).len() <= 1e-9
}

/// Wherever a UCS is `stale` (model space's current UCS, every layout's, the UCS Previous
/// histories) it keeps its axes and loses its name.
fn unname_where(d: &mut Drawing, stale: impl Fn(&Ucs) -> bool) {
    let model = crate::ucs::current_frame(d, &Space::Model).record(&d.header.str("UCSNAME", ""));
    if stale(&model) {
        d.header.set_str("UCSNAME", "");
    }
    let unname = |u: &mut Ucs| {
        if stale(&*u) {
            u.name.clear();
        }
    };
    d.ucs_previous.iter_mut().for_each(unname);
    for l in &mut d.layouts {
        l.ucs.iter_mut().for_each(unname);
        // A layout whose UCS is the World UCS again holds none, as `set_current` leaves it.
        if l.ucs.as_ref().is_some_and(|u| u.name.is_empty() && UcsFrame::of(u).is_some_and(|f| f.is_world())) {
            l.ucs = None;
        }
        l.ucs_previous.iter_mut().for_each(unname);
    }
}

/// A named UCS renamed from `old` to `new` keeps being the one in use: model space's current UCS,
/// every layout's and the UCS Previous histories take the new name. `old` is the record's name as it
/// is, as [`crate::ucs::named`] looks a UCS up: `SITE ` read from a file is another UCS than `SITE`.
pub(super) fn follow_rename(d: &mut Drawing, old: &str, new: &str) {
    // An unnamed UCS holds the empty name: a record without a name isn't it.
    if old.is_empty() {
        return;
    }
    if d.header.str("UCSNAME", "").trim().eq_ignore_ascii_case(old) {
        d.header.set_str("UCSNAME", new);
    }
    let layouts = d.layouts.iter_mut().flat_map(|l| l.ucs.iter_mut().chain(&mut l.ucs_previous));
    for u in d.ucs_previous.iter_mut().chain(layouts).filter(|u| u.name.trim().eq_ignore_ascii_case(old)) {
        u.name = new.to_string();
    }
}

/// Whether `name` matches one of the comma-separated wildcard patterns.
fn matches(patterns: &str, name: &str) -> bool {
    patterns
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| super::qselect::wildcard(&p.to_ascii_uppercase(), &name.to_ascii_uppercase()))
}

/// Delete the named UCSs matching `patterns`; the current UCS keeps its axes but loses a deleted
/// name. Returns how many went.
fn delete(s: &mut Session, patterns: &str) -> Result<usize> {
    let gone: Vec<String> = s.doc()?.ucss.iter().filter(|u| matches(patterns, &u.name)).map(|u| u.name.clone()).collect();
    if gone.is_empty() {
        return Ok(0);
    }
    s.doc_mut()?.ucss.retain(|u| !gone.iter().any(|g| g == &u.name));
    // Wherever a deleted name is current (model space's UCSNAME, every layout's UCS) the UCS keeps
    // its axes and loses the name; the UCS Previous histories keep their frames the same way.
    unname_where(s.doc_mut()?, |u| gone.iter().any(|g| g.eq_ignore_ascii_case(u.name.trim())));
    Ok(gone.len())
}

/// How the current UCS is named in messages.
fn shown_name(s: &Session) -> String {
    let (u, name) = s.ucs_named();
    if !name.is_empty() {
        name
    } else if u.is_world() {
        "*WORLD*".into()
    } else {
        "*NO NAME*".into()
    }
}

/// `?`: the named UCSs matching `patterns`, their origins and axes relative to the current UCS.
fn list(s: &Session, patterns: &str) -> String {
    let Ok(d) = s.doc() else { return String::new() };
    let cur = s.input_ucs();
    let (lu, lp) = (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
    let f = |v: f64| crate::units::format_distance(v, lu, lp);
    let pt = |v: Vec3| format!("<{},{},{}>", f(v.x), f(v.y), f(v.z));
    // Axes are directions: turned onto the current axes, never added to a (possibly far) origin.
    let axis = |a: Vec3| Vec3::new(a.dot(cur.x), a.dot(cur.y), a.dot(cur.z()));
    let mut out = format!("Current ucs name:  {}\nSaved coordinate systems:", shown_name(s));
    let mut any = false;
    for u in d.ucss.iter().filter(|u| matches(patterns, &u.name)) {
        any = true;
        let Some(fr) = UcsFrame::of(u) else {
            // Still listed, so it can be found and deleted.
            out.push_str(&format!("\n\n{}\n    Its axes are unusable.", u.name));
            continue;
        };
        out.push_str(&format!(
            "\n\n{}\n    Origin = {}, X Axis = {}\n    Y Axis = {}, Z Axis = {}",
            u.name,
            pt(cur.to_ucs3(fr.origin)),
            pt(axis(fr.x)),
            pt(axis(fr.y)),
            pt(axis(fr.z()))
        ));
    }
    if !any {
        out.push_str("\n\n(none)");
    }
    out
}

/// Where the interactive UCS is.
#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Main,
    /// Tools > New UCS > Origin: only the origin.
    OriginOnly,
    /// Tools > New UCS > 3 Point: the origin first, then the axes.
    ThreePoint,
    XPoint(Vec3),
    XyPoint(Vec3, Vec3),
    Named,
    Restore,
    Save,
    Replace(String),
    Delete,
    List,
    Object,
    ZAngle,
}

#[derive(Default)]
struct UcsM {
    stage: Stage,
}

impl UcsM {
    fn starting(stage: Stage) -> Self {
        UcsM { stage }
    }
}

fn other(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

impl Interactive for UcsM {
    fn name(&self) -> &'static str {
        "UCS"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.echo(format!("Current ucs name:  {}", shown_name(s)));
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match &self.stage {
            Stage::Main => Prompt::new("Specify origin of UCS", Accept::POINT).kw(OPTIONS).default("World"),
            Stage::OriginOnly | Stage::ThreePoint => {
                // The origin as input is read: in the UCS where that is the current one (so 0,0,0),
                // in the world while the current UCS is tilted out of the XY plane.
                let o = s.ucs().origin;
                let (p, z) = if s.ucs().is_planar() { (s.input_ucs().to_ucs(o.xy()), 0.0) } else { (o.xy(), o.z) };
                Prompt::new("Specify new origin point", Accept::POINT).default(format!("{},{},{}", num_text(p.x), num_text(p.y), num_text(z)))
            }
            Stage::XPoint(o) => Prompt::new("Specify point on X-axis", Accept::POINT).default("Accept").base(o.xy()),
            Stage::XyPoint(o, _) => Prompt::new("Specify point on the XY plane", Accept::POINT).default("Accept").base(o.xy()),
            Stage::Named => Prompt::new("Enter an option", Accept::TEXT).kw(&["Restore", "Save", "Delete", "?"]),
            Stage::Restore => Prompt::new("Enter name of UCS to restore", Accept::TEXT).quoted_name().kw(&["?"]),
            Stage::Save => Prompt::new("Enter name to save current UCS", Accept::TEXT).quoted_name().kw(&["?"]),
            Stage::Replace(n) => Prompt::new(format!("UCS \"{n}\" already exists. Replace it?"), Accept::TEXT).kw(&["Yes", "No"]).default("No"),
            Stage::Delete => Prompt::new("Enter UCS name(s) to delete", Accept::TEXT).default("none"),
            Stage::List => Prompt::new("Enter UCS name(s) to list", Accept::TEXT).default("*"),
            Stage::Object => Prompt::new("Select object to align UCS", Accept::POINT),
            Stage::ZAngle => Prompt::new("Specify rotation angle about Z axis", Accept::NUMBER).default(format!("{}", axis_angle(s))),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        match (self.stage.clone(), i) {
            (Stage::Main, Input::Enter) => {
                s.set_ucs(UcsFrame::WORLD, "")?;
                Ok(Step::Done)
            }
            (Stage::Main, Input::Keyword(k)) => match k.as_str() {
                "World" => {
                    s.set_ucs(UcsFrame::WORLD, "")?;
                    Ok(Step::Done)
                }
                "Previous" => {
                    if !s.ucs_previous()? {
                        s.echo("There is no previous UCS.");
                    }
                    Ok(Step::Done)
                }
                "View" => {
                    let f = view_ucs(s);
                    s.set_ucs(f, "")?;
                    Ok(Step::Done)
                }
                "NAmed" => {
                    self.stage = Stage::Named;
                    Ok(Step::Continue)
                }
                "OBject" => {
                    self.stage = Stage::Object;
                    Ok(Step::Continue)
                }
                "Z" => {
                    self.stage = Stage::ZAngle;
                    Ok(Step::Continue)
                }
                "X" | "Y" | "ZAxis" | "Face" => {
                    s.echo(tilted_message(&k.to_ascii_lowercase()));
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            (Stage::Main | Stage::ThreePoint, Input::Point(p)) => {
                self.stage = Stage::XPoint(on_plane(s, p));
                Ok(Step::Continue)
            }
            (Stage::OriginOnly, Input::Point(p)) => {
                let f = s.ucs().with_origin(on_plane(s, p));
                s.set_ucs(f, "")?;
                Ok(Step::Done)
            }
            (Stage::OriginOnly, Input::Enter) => Ok(Step::Done),
            // Enter keeps the origin and goes on to the axes, as a typed point would.
            (Stage::ThreePoint, Input::Enter) => {
                self.stage = Stage::XPoint(s.ucs().origin);
                Ok(Step::Continue)
            }
            (Stage::XPoint(o), Input::Enter) => {
                set_by_points(s, o, None, None)?;
                Ok(Step::Done)
            }
            (Stage::XPoint(o), Input::Point(p)) => {
                let x = on_plane(s, p);
                if x.xy().dist(o.xy()) <= 1e-12 {
                    return Err(other("The point on the X axis must differ from the origin."));
                }
                self.stage = Stage::XyPoint(o, x);
                Ok(Step::Continue)
            }
            (Stage::XyPoint(o, x), Input::Enter) => {
                set_by_points(s, o, Some(x), None)?;
                Ok(Step::Done)
            }
            (Stage::XyPoint(o, x), Input::Point(p)) => {
                set_by_points(s, o, Some(x), Some(on_plane(s, p)))?;
                Ok(Step::Done)
            }
            (Stage::Named, Input::Keyword(k)) => {
                self.stage = match k.as_str() {
                    "Restore" => Stage::Restore,
                    "Save" => Stage::Save,
                    "Delete" => Stage::Delete,
                    _ => Stage::List,
                };
                Ok(Step::Continue)
            }
            (Stage::Named, Input::Enter) => Ok(Step::Done),
            (Stage::Restore | Stage::Save, Input::Keyword(_)) => {
                let l = list(s, "*");
                s.echo(l);
                Ok(Step::Continue)
            }
            (Stage::Restore, Input::Text(t)) => {
                restore(s, &t).map_err(other)?;
                Ok(Step::Done)
            }
            (Stage::Save, Input::Text(t)) => {
                let n = check_name(&t).map_err(other)?;
                if s.doc().is_ok_and(|d| exists(d, &n)) {
                    self.stage = Stage::Replace(n);
                    return Ok(Step::Continue);
                }
                save(s, &n, false).map_err(other)?;
                Ok(Step::Done)
            }
            (Stage::Replace(n), Input::Keyword(k)) => {
                if k == "Yes" {
                    save(s, &n, true).map_err(other)?;
                }
                Ok(Step::Done)
            }
            (Stage::Replace(_), Input::Enter) | (Stage::Restore | Stage::Save | Stage::Delete, Input::Enter) => Ok(Step::Done),
            (Stage::Delete, Input::Text(t)) => {
                let n = delete(s, &t)?;
                s.echo(format!("{n} UCS name(s) deleted."));
                Ok(Step::Done)
            }
            (Stage::List, Input::Enter) => {
                let l = list(s, "*");
                s.echo(l);
                Ok(Step::Done)
            }
            (Stage::List, Input::Text(t)) => {
                let l = list(s, &t);
                s.echo(l);
                Ok(Step::Done)
            }
            (Stage::Object, Input::Point(p)) => {
                let h = super::curves::pick_at(s, p).ok_or_else(|| other("No object found there; select an object."))?;
                set_by_object(s, h, Some(p))?;
                Ok(Step::Done)
            }
            (Stage::Object, Input::Enter) => Ok(Step::Done),
            (Stage::ZAngle, Input::Enter) => {
                let a = axis_angle(s).to_radians();
                rotate_z(s, a)?;
                Ok(Step::Done)
            }
            (Stage::ZAngle, Input::Text(t)) => {
                let a = s.angle_settings().amount(&t).filter(|a| a.is_finite()).ok_or_else(|| other("Requires a valid angle."))?;
                rotate_z(s, a)?;
                Ok(Step::Done)
            }
            (Stage::Main, Input::Text(_)) => Err(other("Requires a point or an option keyword.")),
            _ => Err(other("Invalid input.")),
        }
    }
}

fn set_ucsicon(s: &mut Session, on: Option<bool>, origin: Option<bool>) -> Result<Value> {
    let before = s.ucsicon_bits();
    let mut bits = before;
    if let Some(on) = on {
        bits = if on { bits | 1 } else { bits & !1 };
    }
    if let Some(o) = origin {
        bits = if o { bits | 2 } else { bits & !2 };
    }
    // Asking (or setting what is already set) leaves the drawing unmodified.
    if bits != before {
        s.doc_mut()?.header.set_i64("UCSICON", bits);
    }
    Ok(json!({ "on": bits & 1 != 0, "origin": bits & 2 != 0 }))
}

fn run_ucsicon(s: &mut Session, p: &Value) -> Result<Value> {
    let flag = |k: &str| -> Result<Option<bool>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(v) => Err(bad("ucsicon", format!("`{k}` must be true or false, got {v}"))),
        }
    };
    let (on, origin) = (flag("on")?, flag("origin")?);
    set_ucsicon(s, on, origin)
}

struct UcsIconM;

impl Interactive for UcsIconM {
    fn name(&self) -> &'static str {
        "UCSICON"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let on = s.ucsicon_bits() & 1 != 0;
        Prompt::new("Enter an option", Accept::TEXT).kw(&["ON", "OFF", "All", "Noorigin", "ORigin", "Selectable", "Properties"]).default(if on {
            "ON"
        } else {
            "OFF"
        })
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Keyword(k) => {
                match k.as_str() {
                    "ON" => set_ucsicon(s, Some(true), None).map(|_| ())?,
                    "OFF" => set_ucsicon(s, Some(false), None).map(|_| ())?,
                    "Noorigin" => set_ucsicon(s, None, Some(false)).map(|_| ())?,
                    "ORigin" => set_ucsicon(s, None, Some(true)).map(|_| ())?,
                    other => {
                        s.echo(format!("UCSICON {other} is not available yet."));
                        return Ok(Step::Continue);
                    }
                }
                Ok(Step::Done)
            }
            Input::Enter | Input::Cancel => Ok(Step::Done),
            _ => Err(other("Requires an option keyword.")),
        }
    }
}
