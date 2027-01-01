//! System variables: session settings plus drawing header variables, by name.

use serde_json::{Value, json};

use crate::{EngineError, Result, Session};
use cadcraft_doc::HVal;
use cadcraft_doc::library::{MIN_HATCH_PATTERN_SCALE, is_supported_hatch_pattern_scale};

mod table;

/// ACADVER: the program's release, as a text AutoCAD documents it and `atof` reads back as a
/// number. A drawing's `$ACADVER` header is its file version, which is what a save writes, so the
/// two are separate values: `get` gives this text, `list` too, and the header stays as read.
pub const ACADVER_TEXT: &str = "24.3s (CADCraft)";

const SESSION_VARS: &[&str] = &[
    // The release text, with or without a drawing (the header's `$ACADVER` is the file version).
    "ACADVER",
    "AUDITCTL",
    "ATTREQ",
    "OSMODE",
    "OSNAPHATCH",
    "OSNAPZ",
    "HPSPACE",
    "HPDOUBLE",
    "ANNOAUTOSCALE",
    "ORTHOMODE",
    "POLARMODE",
    "POLARANG",
    "POLARADDANG",
    "POLARDIST",
    "SNAPTYPE",
    "AUTOSNAP",
    "QNEWTEMPLATE",
    "DIMLAYER",
    "GRIDMODE",
    "SNAPMODE",
    "SNAPSTYL",
    "SNAPISOPAIR",
    "SNAPUNIT",
    "GRIDUNIT",
    "UNDOCTL",
    "UNDOMARKS",
    "GRIDMAJOR",
    "DYNDIGRIP",
    "DYNDIVIS",
    "DYNMODE",
    "DYNPIFORMAT",
    "DYNPICOORDS",
    "DYNPROMPT",
    "LWDISPLAY",
    "PLOTTRANSPARENCYOVERRIDE",
    "SELECTIONCYCLING",
    "SELECTSIMILARMODE",
    "BVMODE",
    "OBJECTISOLATIONMODE",
    // Computed from the three frame variables, so the header never holds it.
    "FRAME",
    "QPMODE",
    "HIGHLIGHT",
    "SELECTIONEFFECT",
    "SELECTIONPREVIEW",
    "SELECTIONANNODISPLAY",
    "PREVIEWEFFECT",
    "PREVIEWFILTER",
    "GRIPS",
    "GRIPOBJLIMIT",
    "SELECTIONAREA",
    "WINDOWAREACOLOR",
    "CROSSINGAREACOLOR",
    "SELECTIONAREAOPACITY",
    "PICKBOX",
    "APERTURE",
    "PICKFIRST",
    "ACADLSPASDOC",
    "CMDECHO",
    "FILEDIA",
    "PICKADD",
    "COPYMODE",
    "PROXYOBJECTSIMPORT",
    "PICKDRAG",
    "MBUTTONPAN",
    "PICKDESELECT",
    "PICKSTYLE",
    "GROUPDISPLAYMODE",
    "GRIPSIZE",
    "CURSORSIZE",
    "MAXARRAY",
    "ZOOMFACTOR",
    "ZOOMWHEEL",
    "ZOOMONOPEN",
    "MEASUREINIT",
    "LASTPOINT",
    "AREA",
    "PERIMETER",
    "DISTANCE",
    "FONTALT",
    "FONTFALLBACK",
    "SAVETIME",
    "SAVEFILEPATH",
    "ISAVEBAK",
    "DIMASO",
    "TEXTEVAL",
    "POPUPS",
];

/// The variables FRAME reads and sets together: clipped references, raster images and wipeouts.
pub(crate) const FRAME_VARS: [&str; 3] = ["XCLIPFRAME", "IMAGEFRAME", "WIPEOUTFRAME"];

/// What FRAME shows when the variables of [`FRAME_VARS`] differ.
pub(crate) const FRAME_MIXED: i64 = 3;

/// FRAME: the value the variables of [`FRAME_VARS`] share (0 hidden, 1 shown and plotted, 2 shown
/// but not plotted), else [`FRAME_MIXED`].
fn frame(s: &Session) -> Option<i64> {
    let [clip, image, wipeout] = FRAME_VARS.map(|n| table::get(s, n).and_then(|v| v.as_i64()));
    let shared = clip.filter(|v| (0..=2).contains(v) && image == clip && wipeout == clip);
    s.doc().ok().map(|_| shared.unwrap_or(FRAME_MIXED))
}

/// The DIMASSOC mode DIMASO turned off, kept in the drawing's header so undo restores it.
/// `CADCRAFT_` names are not listed by SYSVARS and no file writes this one.
const DIMASO_MODE: &str = "CADCRAFT_DIMASO_MODE";

/// The header key above, under any number of `$`: no variable of that name exists.
fn is_internal(n: &str) -> bool {
    n.trim_start_matches('$') == DIMASO_MODE
}

/// The names this session also answers with DXF's `$` in front: the header writes them that way
/// (`$DIMASO`, `$TEXTEVAL`, `$REGENMODE`, `$POPUPS`), so a routine may type either form.
const DOLLAR_VARS: &[&str] = &["DIMASO", "TEXTEVAL", "REGENMODE", "POPUPS"];

/// [`set`] takes only a number for these: a program's or a routine's text is refused. A value
/// typed at the command line arrives as text and goes through [`typed_value`] first.
const NUMBER_ONLY: &[&str] = &["DIMASO", "TEXTEVAL", "REGENMODE"];

/// Convert a typed SETVAR reply to an integer for [`NUMBER_ONLY`] and integer-mode variables
/// such as IMAGEFRAME. Other replies keep their original text.
pub(crate) fn typed_value(name: &str, text: String) -> Value {
    let n = bare_name(name);
    let number = if NUMBER_ONLY.contains(&n.as_str()) { text.trim().parse().ok() } else { table::typed_int(&n, &text) };
    match number {
        Some(number) => json!(number),
        None => Value::String(text),
    }
}

/// `name` trimmed and upper case, without the `$` those names take. Every other name keeps the
/// `$` it was typed with: `$ANGBASE` stays a name of its own (LISP converts radians only for the
/// plain name) and `$OSMODE` is not the session's OSMODE.
fn bare_name(name: &str) -> String {
    let n = name.trim().to_ascii_uppercase();
    // Every leading `$`, as the header drops them all when it stores a value.
    let rest = n.trim_start_matches('$');
    if rest.len() < n.len() && DOLLAR_VARS.contains(&rest) { rest.to_string() } else { n }
}

pub fn get(s: &Session, name: &str) -> Option<Value> {
    let n = bare_name(name);
    if is_internal(&n) {
        return None;
    }
    let st = &s.settings;
    let v = match n.as_str() {
        "OSMODE" => json!(st.osmode),
        "OSNAPHATCH" => json!(i32::from(st.osnaphatch)),
        "OSNAPZ" => json!(i32::from(st.osnapz)),
        "HPSPACE" => json!(s.last_used.hatch_spacing),
        "HPDOUBLE" => json!(i32::from(s.last_used.hatch_double)),
        // AutoCAD's values: positive on, negative off (4 = every annotative object).
        "ANNOAUTOSCALE" => json!(if st.annoautoscale { 4 } else { -4 }),
        // Paper units per drawing unit of the current annotation scale (1:50 → 0.02).
        "CANNOSCALEVALUE" => json!(1.0 / s.doc().ok()?.current_anno_scale().factor()),
        "ORTHOMODE" => json!(i32::from(st.orthomode)),
        "POLARMODE" => json!(st.polar_flags),
        "POLARADDANG" => json!(format_angle_list(&st.polaraddang)),
        "POLARDIST" => json!(st.polardist),
        "SNAPTYPE" => json!(i32::from(st.polarsnap)),
        // Marker, tooltip and tracking tooltip always on (1 + 4 + 32); polar 8, tracking 16.
        "AUTOSNAP" => json!(37 + 8 * u32::from(st.polarmode) + 16 * u32::from(st.otrack)),
        "POLARANG" => json!(st.polarang.to_degrees()),
        "GRIDMODE" => json!(i32::from(st.gridmode)),
        "SNAPMODE" => json!(i32::from(st.snapmode)),
        "SNAPSTYL" => json!(i32::from(st.isodraft)),
        "SNAPISOPAIR" => json!(st.isoplane.index()),
        "SNAPUNIT" | "GRIDUNIT" => {
            let settings = s.drafting_settings();
            let unit = if n == "SNAPUNIT" { settings.snapunit } else { settings.gridunit };
            json!([unit.x, unit.y])
        }
        "GRIDMAJOR" => json!(st.gridmajor),
        "DYNDIGRIP" => json!(st.dyndigrip),
        "DYNDIVIS" => json!(st.dyndivis),
        "DYNMODE" => json!(i32::from(st.dynmode)),
        "DYNPIFORMAT" => json!(i32::from(st.dynpi_cartesian)),
        "DYNPICOORDS" => json!(i32::from(st.dynpi_absolute)),
        "DYNPROMPT" => json!(i32::from(st.dynprompt)),
        "LWDISPLAY" => json!(i32::from(s.lwdisplay())),
        "PLOTTRANSPARENCYOVERRIDE" => json!(st.plot_transparency_override),
        // Negative while turned off, so the toggle keeps the display it turns back on.
        "SELECTIONCYCLING" => {
            let d = i32::from(st.selection_cycling_display);
            json!(if st.selection_cycling { d } else { -d })
        }
        "SELECTSIMILARMODE" => json!(st.selectsimilarmode),
        // Isolation is temporary: hidden objects show again when the drawing is reopened.
        "OBJECTISOLATIONMODE" => json!(0),
        "FRAME" => json!(frame(s)?),
        "QPMODE" => json!(i32::from(st.qpmode)),
        "HIGHLIGHT" => json!(i32::from(st.highlight)),
        "SELECTIONEFFECT" => json!(st.selectioneffect),
        "SELECTIONPREVIEW" => json!(st.selectionpreview),
        "SELECTIONANNODISPLAY" => json!(i32::from(st.selectionannodisplay)),
        "PREVIEWEFFECT" => json!(st.previeweffect),
        "PREVIEWFILTER" => json!(st.previewfilter),
        "GRIPS" => json!(st.grips),
        "GRIPOBJLIMIT" => json!(st.gripobjlimit),
        "SELECTIONAREA" => json!(i32::from(st.selectionarea)),
        "WINDOWAREACOLOR" => json!(st.windowareacolor),
        "CROSSINGAREACOLOR" => json!(st.crossingareacolor),
        "SELECTIONAREAOPACITY" => json!(st.selectionareaopacity),
        "PICKBOX" => json!(st.pickbox),
        "APERTURE" => json!(st.aperture),
        "PICKFIRST" => json!(i32::from(st.pickfirst)),
        "ACADLSPASDOC" => json!(i32::from(st.acadlspasdoc)),
        "CMDECHO" => json!(i32::from(st.cmdecho)),
        "FILEDIA" => json!(i32::from(st.filedia)),
        "PICKADD" => json!(i32::from(st.pickadd)),
        "COPYMODE" => json!(i32::from(st.copymode)),
        "BVMODE" => json!(i32::from(st.bvmode)),
        "PROXYOBJECTSIMPORT" => json!(i32::from(st.proxy_objects_import)),
        "PICKDRAG" => json!(i32::from(st.pickdrag) * 2),
        "MBUTTONPAN" => json!(i32::from(st.mbuttonpan)),
        "PICKDESELECT" => json!(i32::from(st.pickdeselect)),
        "PICKSTYLE" => json!(st.pickstyle),
        "GROUPDISPLAYMODE" => json!(st.groupdisplaymode),
        "GRIPSIZE" => json!(st.gripsize),
        "CURSORSIZE" => json!(st.cursorsize),
        "MAXARRAY" => json!(st.maxarray),
        "ZOOMFACTOR" => json!(st.zoomfactor),
        "ZOOMWHEEL" => json!(i32::from(st.zoomwheel)),
        "ZOOMONOPEN" => json!(i32::from(st.zoom_on_open)),
        "MEASUREINIT" => json!(i32::from(st.measureinit)),
        "LASTPOINT" => {
            let p = s.last_point3();
            json!([p.x, p.y, p.z])
        }
        "AREA" => json!(s.area),
        "PERIMETER" => json!(s.perimeter),
        "DISTANCE" => json!(s.distance),
        // Held in radians (`$ANGBASE` in DXF is in degrees); reported in degrees, like POLARANG.
        "ANGBASE" => json!(s.doc().ok()?.header.f64("ANGBASE", 0.0).to_degrees()),
        "CONSTRAINTINFER" => json!(i32::from(s.doc().ok()?.parametric.settings.infer)),
        // Text, as AutoCAD reads it back; the header keeps the index (and CECOLOR_RGB) for DXF.
        "CECOLOR" => json!(crate::cmd::current_color_value(s.doc().ok()?)),
        // Process-wide font substitution (profile settings, not saved in the drawing).
        "FONTALT" => json!(cadcraft_fonts::ttf::font_alt()),
        "FONTFALLBACK" => json!(cadcraft_fonts::ttf::fallback_fonts()),
        // Autosave (profile settings too).
        "SAVETIME" => json!(crate::autosave::savetime()),
        "SAVEFILEPATH" => json!(crate::autosave::savefilepath()),
        "ISAVEBAK" => json!(i32::from(crate::autosave::isavebak())),
        // DIMASO is obsolete in AutoCAD and has no value of its own: it reports DIMASSOC.
        "DIMASO" => json!(i32::from(matches!(dimassoc(s)?, 1 | 2))),
        // Whether a prompt reads typed text as LISP (routines switch it around their prompts).
        "TEXTEVAL" => json!(i32::from(st.texteval)),
        // Dialogs are available (read-only; a batch session is still told 1, as AutoCAD does).
        "POPUPS" => json!(1),
        // The command a transparent one runs inside comes first, as AutoCAD gives it ("LINE'ZOOM").
        // While a transparent command reads its input it isn't `running`, but the outer command
        // is still suspended, and still active.
        "CMDNAMES" => json!([&s.suspended, &s.running].into_iter().flatten().map(|r| r.id.to_ascii_uppercase()).collect::<Vec<_>>().join("'")),
        "DWGNAME" => json!(s.state().map(|d| d.title.clone()).unwrap_or_default()),
        "DBMOD" => json!(s.state().map(|d| i32::from(d.is_dirty())).unwrap_or(0)),
        // The next handle the drawing gives out, in hex as `$HANDSEED` (the header keeps the
        // value the file was read with, which new objects don't move): past the handles the
        // file's own objects hold, as allocation skips them.
        "HANDSEED" => json!(format!("{:X}", s.doc().ok()?.next_handle().0)),
        // The drawing's folder with a trailing separator ("" while it has no file); DWGTITLED is 1 once it has one.
        "DWGPREFIX" => json!(s.state().ok().and_then(|d| d.path.as_deref()).map(dwg_prefix).unwrap_or_default()),
        "DWGTITLED" => json!(s.state().map(|d| i32::from(d.path.is_some())).unwrap_or(0)),
        // 1: a command is active; 2: a transparent one, inside it.
        "CMDACTIVE" => json!(i32::from(s.running.is_some() || s.suspended.is_some()) + 2 * i32::from(s.suspended.is_some())),
        "TILEMODE" => json!(i32::from(s.state().is_ok_and(|d| d.space.layout().is_none()))),
        // The release number as AutoCAD reports it, so `(atof (getvar "ACADVER"))` is 24.3; the
        // drawing's own `$ACADVER` (its file version) is left alone for the save version.
        "ACADVER" => json!(ACADVER_TEXT),
        "PLATFORM" => json!(std::env::consts::OS),
        "BLOCKEDITOR" => json!(i32::from(s.state().is_ok_and(|d| d.block_edit.is_some()))),
        // The template NEW/QNEW start from (a profile setting, like FONTALT; "" = none).
        "QNEWTEMPLATE" => json!(s.settings.qnewtemplate),
        // The layer new dimensions go on (a profile setting; "" = the current layer).
        "DIMLAYER" => json!(s.settings.dimlayer),
        "CTAB" => json!(s.state().map(|d| d.space.tab_name().to_string()).unwrap_or_default()),
        // UNDO state of the drawing: Control/Auto/group bits and the number of marks.
        "UNDOCTL" => json!(s.state().ok()?.undo_ctl.bits()),
        "UNDOMARKS" => json!(s.state().ok()?.undo_marks()),
        "VIEWCTR" => {
            let v = s.state().ok()?.view();
            json!([v.center.x, v.center.y, 0.0])
        }
        "VIEWSIZE" => json!(s.state().ok()?.view().height),
        // The current UCS of the space commands act on (paper space has its own per layout),
        // set by the UCS command.
        "UCSNAME" | "UCSORG" | "UCSXDIR" | "UCSYDIR" | "WORLDUCS" => {
            let (u, name) = s.ucs_named();
            let p = |v: cadcraft_geom::Vec3| json!([v.x, v.y, v.z]);
            match n.as_str() {
                "UCSNAME" => json!(name),
                "UCSORG" => p(u.origin),
                "UCSXDIR" => p(u.x),
                "UCSYDIR" => p(u.y),
                _ => json!(i32::from(u.is_world())),
            }
        }
        // The view twist (DVIEW TWist), in degrees counterclockwise.
        "VIEWTWIST" => json!(s.state().ok()?.view().twist.to_degrees()),
        "EXTMIN" | "EXTMAX" => {
            let d = s.doc().ok()?;
            let e = d.extents(&s.space());
            let p = if n == "EXTMIN" { e.min } else { e.max };
            json!([p.x, p.y, 0.0])
        }
        _ => {
            if let Some(v) = table::get(s, &n) {
                return Some(v);
            }
            let d = s.doc().ok()?;
            match d.header.get(&n) {
                Some(h) => serde_json::to_value(h).ok()?,
                // A dimension variable the header doesn't carry reads from the current style.
                None => {
                    let field = cadcraft_doc::DIMVARS.iter().find(|(v, _)| *v == n)?.1;
                    let st = d.dim_style(&d.header.str("DIMSTYLE", "Standard"))?;
                    serde_json::to_value(st).ok()?.get(field)?.clone()
                }
            }
        }
    };
    Some(v)
}

/// DWGPREFIX: the folder of the drawing file, made absolute, with a trailing separator.
fn dwg_prefix(path: &str) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| std::path::PathBuf::from(path));
    match full.parent() {
        Some(dir) => {
            let mut text = dir.to_string_lossy().into_owned();
            if !text.ends_with(std::path::MAIN_SEPARATOR) {
                text.push(std::path::MAIN_SEPARATOR);
            }
            text
        }
        None => String::new(),
    }
}

/// DIMASSOC's value (0 off, 1 or 2 associative), read where DIMASO reports it from.
fn dimassoc(s: &Session) -> Option<i64> {
    table::get(s, "DIMASSOC")?.as_i64()
}

fn as_bool(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| v.as_i64().map(|i| i != 0)).or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()).map(|i| i != 0))
}
/// A DIMLAYER value as the setting keeps it: exactly "" or "." is the current layer, anything else
/// must be a valid layer name and is kept as typed, as LAYER keeps the names it makes.
pub(crate) fn dim_layer_name(text: &str) -> Option<String> {
    if text.is_empty() || text == "." {
        return Some(String::new());
    }
    crate::cmd::valid_layer_name(text).then(|| text.to_string())
}

/// QPMODE is -1/0 (off), 1 or 2 (on) in AutoCAD; booleans work too.
fn as_i(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_bool().map(i64::from)).or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}
/// A whole number from 0 to `max` (a mode or a small bitcode).
fn small(v: &Value, max: u8) -> Option<u8> {
    as_i(v).filter(|n| (0..=i64::from(max)).contains(n)).and_then(|n| u8::try_from(n).ok())
}
fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(crate::units::parse_distance)).filter(|f| f.is_finite())
}
fn as_pt(v: &Value) -> Option<cadcraft_geom::Vec2> {
    crate::cmd::point_value(v).or_else(|| as_f64(v).map(|f| cadcraft_geom::Vec2::new(f, f)))
}

/// Variables `get` reports from session or drawing state that `set` can't change.
const READ_ONLY: &[&str] = &[
    "ACADVER",
    "CMDNAMES",
    "DWGNAME",
    "DWGPREFIX",
    "DWGTITLED",
    "CMDACTIVE",
    "TILEMODE",
    "PLATFORM",
    "DBMOD",
    "HANDSEED",
    "BLOCKEDITOR",
    "CTAB",
    "LASTPOINT",
    "AREA",
    "PERIMETER",
    "DISTANCE",
    "VIEWCTR",
    "VIEWSIZE",
    "VIEWTWIST",
    "EXTMIN",
    "EXTMAX",
    "UNDOCTL",
    "UNDOMARKS",
    "UCSNAME",
    "UCSORG",
    "UCSXDIR",
    "UCSYDIR",
    "WORLDUCS",
    // Dialogs: a session always has them, so the variable is fixed (not saved).
    "POPUPS",
];

pub fn is_read_only(name: &str) -> bool {
    // A header name's `$` is ignored: the header drops it when it stores a value, so `$ACADVER`
    // would otherwise change ACADVER, and with it the version a save writes.
    let n = name.trim().trim_start_matches('$').trim();
    READ_ONLY.iter().any(|r| r.eq_ignore_ascii_case(n)) || table::is_read_only(&n.to_ascii_uppercase())
}

/// POLARADDANG as typed: up to ten angles in degrees separated by `;` (radians out); `None` when
/// any is not a number or there are too many.
pub fn parse_angle_list(text: &str) -> Option<Vec<f64>> {
    let angles: Option<Vec<f64>> =
        text.split(';').map(str::trim).filter(|t| !t.is_empty()).map(|t| t.parse::<f64>().ok().filter(|a| a.is_finite())).collect();
    Some(angles.filter(|a| a.len() <= 10)?.into_iter().map(f64::to_radians).collect())
}

/// POLARADDANG as shown: degrees separated by `;`.
pub fn format_angle_list(angles: &[f64]) -> String {
    angles.iter().map(|a| format!("{}", (a.to_degrees() * 1e6).round() / 1e6)).collect::<Vec<_>>().join(";")
}

/// What to tell the user about the value `name` was just given, when it is kept but can't take effect.
pub(crate) fn warning(name: &str) -> Option<String> {
    // As with style.fonts, automation under roots must not query installed fonts.
    if bare_name(name) != "FONTALT" || crate::file_access::current().is_some() {
        return None;
    }
    let missing = cadcraft_fonts::ttf::missing_font_alt();
    (!missing.is_empty()).then(|| format!("Font {} was not found in the font folders, so FONTALT can't use it.", missing.join(", ")))
}

/// Set a system variable, refusing values out of its range and folders the automation roots can't hold.
pub fn set(s: &mut Session, name: &str, v: &Value) -> Result<()> {
    let n = bare_name(name);
    if is_internal(&n) {
        return Err(EngineError::BadParams { cmd: "setvar".into(), msg: format!("unknown variable `{n}`") });
    }
    if is_read_only(&n) {
        return Err(EngineError::BadParams { cmd: "setvar".into(), msg: format!("{n} is read-only") });
    }
    let bad = || EngineError::BadParams { cmd: "setvar".into(), msg: format!("invalid value for {n}") };
    if NUMBER_ONLY.contains(&n.as_str()) && !v.is_number() {
        return Err(bad());
    }
    let st = &mut s.settings;
    match n.as_str() {
        "OSMODE" => {
            st.osmode = v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|x| *x <= 0x7fff).ok_or_else(bad)? as u32
        }
        // The `color` command's input: ByLayer, ByBlock, a name, an index or a true colour.
        "CECOLOR" => crate::cmd::set_current_color_value(s, v).ok_or_else(bad)?,
        "OSNAPHATCH" => st.osnaphatch = as_bool(v).ok_or_else(bad)?,
        "OSNAPZ" => st.osnapz = as_bool(v).ok_or_else(bad)?,
        "HPSPACE" => {
            s.last_used.hatch_spacing = as_f64(v).filter(|f| is_supported_hatch_pattern_scale(*f)).ok_or_else(|| EngineError::BadParams {
                cmd: "setvar".into(),
                msg: format!("HPSPACE must be greater than {MIN_HATCH_PATTERN_SCALE:e} drawing units"),
            })?;
        }
        "HPDOUBLE" => s.last_used.hatch_double = table::int_value(v).filter(|i| (0..=1).contains(i)).ok_or_else(bad)? == 1,
        "ANNOAUTOSCALE" => st.annoautoscale = as_i(v).filter(|i| (-4..=4).contains(i)).ok_or_else(bad)? > 0,
        // A scale of the drawing's list; ANNOAUTOSCALE adds it to the annotative objects.
        "CANNOSCALE" => crate::cmd::annoscale::set_current(s, v.as_str().ok_or_else(bad)?)?,
        "CANNOSCALEVALUE" => return Err(EngineError::BadParams { cmd: "setvar".into(), msg: format!("{n} is read-only") }),
        "ORTHOMODE" => st.orthomode = as_bool(v).ok_or_else(bad)?,
        "POLARMODE" => st.polar_flags = as_i(v).filter(|b| (0..=15).contains(b)).ok_or_else(bad)? as u32,
        "POLARADDANG" => {
            let text = v.as_str().map(str::to_string).or_else(|| as_f64(v).map(|f| f.to_string())).ok_or_else(bad)?;
            st.polaraddang = parse_angle_list(&text).ok_or_else(bad)?;
        }
        "POLARDIST" => st.polardist = as_f64(v).filter(|d| *d >= 0.0 && *d < 1e12).ok_or_else(bad)?,
        // FRAME_MIXED only reports that the three differ: given as a value, it changes nothing.
        "FRAME" => match table::int_value(v).filter(|i| !v.is_boolean() && (0..=FRAME_MIXED).contains(i)).ok_or_else(bad)? {
            FRAME_MIXED => {}
            mode => {
                for n in FRAME_VARS {
                    set(s, n, &json!(mode))?;
                }
            }
        },
        "SNAPTYPE" => st.polarsnap = as_i(v).filter(|b| (0..=1).contains(b)).ok_or_else(bad)? == 1,
        "AUTOSNAP" => {
            let bits = as_i(v).filter(|b| (0..=63).contains(b)).ok_or_else(bad)?;
            st.polarmode = bits & 8 != 0;
            st.otrack = bits & 16 != 0;
        }
        "QNEWTEMPLATE" => st.qnewtemplate = crate::cmd::file::clean_template(v.as_str().ok_or_else(bad)?),
        "DIMLAYER" => st.dimlayer = dim_layer_name(v.as_str().ok_or_else(bad)?).ok_or_else(bad)?,
        "POLARANG" => st.polarang = as_f64(v).filter(|a| *a > 0.0).ok_or_else(bad)?.to_radians(),
        "GRIDMODE" => st.gridmode = as_bool(v).ok_or_else(bad)?,
        "SNAPMODE" => st.snapmode = as_bool(v).ok_or_else(bad)?,
        "SNAPSTYL" => st.isodraft = as_i(v).filter(|b| (0..=1).contains(b)).ok_or_else(bad)? == 1,
        "SNAPISOPAIR" => st.isoplane = as_i(v).and_then(crate::snap::iso::IsoPlane::from_index).ok_or_else(bad)?,
        "SNAPUNIT" | "GRIDUNIT" => {
            let unit = as_pt(v)
                .filter(|p| p.is_finite() && if n == "GRIDUNIT" { p.x >= 0.0 && p.y >= 0.0 } else { p.x > 0.0 && p.y > 0.0 })
                .ok_or_else(bad)?;
            set_header_if_changed(s, &n, HVal::Point(unit.to3(0.0)))?;
        }
        "GRIDMAJOR" => st.gridmajor = as_f64(v).ok_or_else(bad)?.clamp(1.0, 100.0) as u32,
        "DYNDIGRIP" => st.dyndigrip = as_i(v).filter(|i| (0..=31).contains(i)).and_then(|i| u32::try_from(i).ok()).ok_or_else(bad)?,
        "DYNDIVIS" => st.dyndivis = as_i(v).filter(|i| (0..=2).contains(i)).and_then(|i| u8::try_from(i).ok()).ok_or_else(bad)?,
        "DYNMODE" => st.dynmode = as_bool(v).ok_or_else(bad)?,
        "DYNPIFORMAT" => st.dynpi_cartesian = as_bool(v).ok_or_else(bad)?,
        "DYNPICOORDS" => st.dynpi_absolute = as_bool(v).ok_or_else(bad)?,
        "DYNPROMPT" => st.dynprompt = as_bool(v).ok_or_else(bad)?,
        "LWDISPLAY" => {
            let on = as_bool(v).ok_or_else(bad)?;
            set_header_if_changed(s, &n, HVal::Int(on.into()))?;
        }
        "PLOTTRANSPARENCYOVERRIDE" => {
            st.plot_transparency_override = as_i(v).filter(|i| (0..=2).contains(i)).and_then(|i| u8::try_from(i).ok()).ok_or_else(bad)?
        }
        "SELECTIONCYCLING" => {
            let i = as_i(v).filter(|i| (-2..=2).contains(i)).ok_or_else(bad)?;
            st.selection_cycling = i > 0;
            st.selection_cycling_display = u8::try_from(i.unsigned_abs()).map_err(|_| bad())?;
        }
        "SELECTSIMILARMODE" => st.selectsimilarmode = as_i(v).filter(|b| (0..=255).contains(b)).ok_or_else(bad)? as u32,
        "OBJECTISOLATIONMODE" => match as_i(v) {
            Some(0) => {}
            Some(1) => return Err(EngineError::Other("OBJECTISOLATIONMODE 1 (isolation saved with the drawing) is not available yet".into())),
            _ => return Err(bad()),
        },
        "QPMODE" => st.qpmode = as_i(v).ok_or_else(bad)? > 0,
        "HIGHLIGHT" => st.highlight = as_bool(v).ok_or_else(bad)?,
        "SELECTIONEFFECT" => st.selectioneffect = small(v, 1).ok_or_else(bad)?,
        "SELECTIONPREVIEW" => st.selectionpreview = small(v, 3).ok_or_else(bad)?,
        "SELECTIONANNODISPLAY" => st.selectionannodisplay = small(v, 1).ok_or_else(bad)? != 0,
        "PREVIEWEFFECT" => st.previeweffect = small(v, 2).ok_or_else(bad)?,
        "PREVIEWFILTER" => st.previewfilter = small(v, 63).ok_or_else(bad)?,
        "GRIPS" => st.grips = small(v, 2).ok_or_else(bad)?,
        "GRIPOBJLIMIT" => st.gripobjlimit = as_i(v).filter(|n| (0..=32_767).contains(n)).and_then(|n| u32::try_from(n).ok()).ok_or_else(bad)?,
        "SELECTIONAREA" => st.selectionarea = as_bool(v).ok_or_else(bad)?,
        "WINDOWAREACOLOR" => st.windowareacolor = small(v, 255).filter(|c| *c >= 1).ok_or_else(bad)?,
        "CROSSINGAREACOLOR" => st.crossingareacolor = small(v, 255).filter(|c| *c >= 1).ok_or_else(bad)?,
        "SELECTIONAREAOPACITY" => st.selectionareaopacity = small(v, 100).ok_or_else(bad)?,
        "PICKBOX" => st.pickbox = as_f64(v).ok_or_else(bad)?.clamp(0.0, 50.0),
        "APERTURE" => st.aperture = as_f64(v).ok_or_else(bad)?.clamp(1.0, 50.0),
        "PICKFIRST" => st.pickfirst = as_bool(v).ok_or_else(bad)?,
        "ACADLSPASDOC" => st.acadlspasdoc = as_bool(v).ok_or_else(bad)?,
        "CMDECHO" => st.cmdecho = small(v, 1).ok_or_else(bad)? == 1,
        "FILEDIA" => st.filedia = small(v, 1).ok_or_else(bad)? == 1,
        "PICKADD" => st.pickadd = as_bool(v).ok_or_else(bad)?,
        "COPYMODE" => st.copymode = small(v, 1).ok_or_else(bad)? == 1,
        "BVMODE" => {
            st.bvmode = as_bool(v).ok_or_else(bad)?;
            let mode = st.bvmode;
            for doc in &mut s.docs {
                doc.update_block_mask(mode);
            }
        }
        "PROXYOBJECTSIMPORT" => st.proxy_objects_import = small(v, 2).ok_or_else(bad)?,
        "PICKDRAG" => st.pickdrag = as_i(v).filter(|b| matches!(b, 0 | 2)).map(|b| b == 2).ok_or_else(bad)?,
        "MBUTTONPAN" => st.mbuttonpan = small(v, 1).ok_or_else(bad)? == 1,
        "PICKDESELECT" => st.pickdeselect = small(v, 1).ok_or_else(bad)? == 1,
        "PICKSTYLE" => st.pickstyle = as_i(v).filter(|b| (0..=3).contains(b)).and_then(|b| u8::try_from(b).ok()).ok_or_else(bad)?,
        "GROUPDISPLAYMODE" => st.groupdisplaymode = small(v, 2).ok_or_else(bad)?,
        "GRIPSIZE" => st.gripsize = as_f64(v).ok_or_else(bad)?.clamp(1.0, 255.0),
        "CURSORSIZE" => st.cursorsize = as_f64(v).ok_or_else(bad)?.clamp(1.0, 100.0),
        "MAXARRAY" => st.maxarray = as_f64(v).ok_or_else(bad)?.clamp(100.0, 10_000_000.0) as u64,
        "ZOOMFACTOR" => st.zoomfactor = as_i(v).filter(|z| (3..=100).contains(z)).ok_or_else(bad)? as u32,
        "ZOOMWHEEL" => st.zoomwheel = small(v, 1).ok_or_else(bad)? == 1,
        "ZOOMONOPEN" => st.zoom_on_open = small(v, 1).ok_or_else(bad)? == 1,
        "MEASUREINIT" => st.measureinit = small(v, 1).ok_or_else(bad)? == 1,
        "FONTALT" => cadcraft_fonts::ttf::set_font_alt(v.as_str().ok_or_else(bad)?),
        "FONTFALLBACK" => cadcraft_fonts::ttf::set_fallback_fonts(v.as_str().ok_or_else(bad)?),
        "SAVETIME" => crate::autosave::set_savetime(
            as_f64(v).filter(|m| *m >= 0.0 && *m <= f64::from(crate::autosave::MAX_SAVETIME)).ok_or_else(bad)?.round() as u32,
        ),
        // A folder autosave and recovery would use without any further check.
        "SAVEFILEPATH" if crate::file_access::current().is_some() => {
            return Err(EngineError::Other("SAVEFILEPATH cannot be changed under the automation roots".into()));
        }
        "SAVEFILEPATH" => crate::autosave::set_savefilepath(v.as_str().ok_or_else(bad)?),
        "ISAVEBAK" => crate::autosave::set_isavebak(as_bool(v).ok_or_else(bad)?),
        // DIMASO has no value of its own: 0 turns DIMASSOC off (remembering the mode it had),
        // 1 restores that mode (2 when none was seen), and 1 while it is on changes nothing. The
        // mode it remembers is in the drawing's header ([`DIMASO_MODE`]), so each open drawing
        // keeps its own and undo restores it with DIMASSOC; no file writes it.
        "DIMASO" => {
            let on = as_i(v).filter(|i| matches!(i, 0 | 1)).ok_or_else(bad)? == 1;
            let mode = dimassoc(s).ok_or_else(bad)?;
            // The drawing is touched only when DIMASSOC changes, so it is not marked modified
            // and no undo step is left for a value it already has.
            match (on, mode) {
                (true, 1 | 2) | (false, 0) => {}
                // Turned back on, from off or from a file's unknown mode: the mode it had.
                (true, _) => {
                    let h = &mut s.doc_mut()?.header;
                    // Only a mode DIMASSOC takes: a file's value of anything else restores 2.
                    let restore = h.i64(DIMASO_MODE, 2);
                    h.set_i64("DIMASSOC", if matches!(restore, 1 | 2) { restore } else { 2 });
                }
                (false, _) => {
                    let h = &mut s.doc_mut()?.header;
                    if matches!(mode, 1 | 2) {
                        h.set_i64(DIMASO_MODE, mode);
                    }
                    h.set_i64("DIMASSOC", 0);
                }
            }
        }
        // Stored for routines that switch it around their prompts; no prompt reads it yet.
        "TEXTEVAL" => st.texteval = small(v, 1).ok_or_else(bad)? == 1,
        // A number is in degrees; text is an angle typed in AUNITS (SETVAR at the command line).
        "ANGBASE" => {
            let a = match v {
                Value::String(t) => s.angle_settings().amount(t),
                _ => as_f64(v).map(f64::to_radians),
            };
            let a = a.filter(|a| a.is_finite()).ok_or_else(bad)?;
            set_header_if_changed(s, &n, HVal::Real(cadcraft_geom::norm_angle(a)))?;
        }
        // Whole numbers inside the range UNITS clamps to.
        "LUNITS" | "LUPREC" | "AUNITS" | "AUPREC" => {
            let (_, lo, hi) = crate::cmd::UNIT_RANGES.iter().find(|(k, ..)| k.eq_ignore_ascii_case(&n)).copied().ok_or_else(bad)?;
            let i = as_i(v)
                .or_else(|| as_f64(v).filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map(|f| f as i64))
                .filter(|i| (lo..=hi).contains(i))
                .ok_or_else(bad)?;
            set_header_if_changed(s, &n, HVal::Int(i))?;
        }
        "CONSTRAINTINFER" => s.doc_mut()?.parametric.settings.infer = as_bool(v).ok_or_else(bad)?,
        _ => {
            if let Some(r) = table::set(s, &n, v) {
                return r;
            }
            let d = s.doc()?;
            // A dimension variable takes only the values its style field takes, as in DIMSTYLE and DIMOVERRIDE.
            if let Some((_, field)) = cadcraft_doc::DIMVARS.iter().find(|(var, _)| *var == n) {
                let mut st = d.dim_style(&d.header.str("DIMSTYLE", "Standard")).cloned().unwrap_or_default();
                if !st.apply_fields(&serde_json::Map::from_iter([((*field).to_string(), v.clone())])).is_empty() {
                    return Err(bad());
                }
                // A real style field (DIMJOGANG, DIMSCALE...) is a real variable, even set to a
                // whole number first, so a later fraction still fits. It takes the value the style
                // took.
                // A name or other text stays text, even when it reads as a number (a text style
                // `025`).
                let value = match serde_json::to_value(&st).ok().and_then(|j| j.get(*field).cloned()) {
                    Some(Value::Number(f)) if f.is_f64() => f.as_f64().map(HVal::Real),
                    Some(Value::String(t)) => Some(HVal::Str(t)),
                    _ => None,
                };
                if let Some(value) = value {
                    return set_header_if_changed(s, &n, value);
                }
            }
            let val = match v {
                Value::Number(x) if x.is_i64() => HVal::Int(x.as_i64().unwrap_or(0)),
                Value::Number(x) => HVal::Real(x.as_f64().filter(|f| f.is_finite()).ok_or_else(bad)?),
                Value::String(t) => match t.trim().parse::<i64>() {
                    Ok(i) => HVal::Int(i),
                    Err(_) => match t.trim().parse::<f64>() {
                        Ok(f) if f.is_finite() => HVal::Real(f),
                        _ => HVal::Str(t.clone()),
                    },
                },
                Value::Bool(b) => HVal::Int(i64::from(*b)),
                Value::Array(_) | Value::Object(_) => HVal::Point(as_pt(v).ok_or_else(bad)?.to3(0.0)),
                _ => return Err(bad()),
            };
            // Normalize the input to the existing header type before checking for a change. A new
            // drawing has no CMLSTYLE yet; it is a name.
            let no_name = HVal::Str(String::new());
            let value = match d.header.get(&n).or((n == "CMLSTYLE").then_some(&no_name)) {
                Some(HVal::Real(_)) => HVal::Real(val.as_f64().filter(|f| f.is_finite()).ok_or_else(bad)?),
                Some(HVal::Int(_)) => HVal::Int(match val {
                    HVal::Int(i) => i,
                    HVal::Real(f) if f.fract() == 0.0 && f.abs() < 1e15 => f as i64,
                    _ => return Err(bad()),
                }),
                // A text variable (CLAYER...) keeps what was typed, so a layer named `10` stays a string.
                Some(HVal::Str(_)) => HVal::Str(match v {
                    Value::String(t) => t.clone(),
                    Value::Number(x) => x.to_string(),
                    _ => return Err(bad()),
                }),
                // A point variable takes `x,y` typed at the command line too.
                Some(HVal::Point(_)) => HVal::Point(as_pt(v).ok_or_else(bad)?.to3(0.0)),
                None => val,
            };
            set_header_if_changed(s, &n, value)?;
        }
    }
    Ok(())
}

fn set_header_if_changed(s: &mut Session, name: &str, value: HVal) -> Result<()> {
    // Taking mutable access already counts as a drawing change for Undo.
    if s.doc()?.header.get(name) != Some(&value) {
        s.doc_mut()?.header.set(name, value);
    }
    Ok(())
}

pub fn list(s: &Session) -> Value {
    let mut m = serde_json::Map::new();
    if let Ok(d) = s.doc() {
        for (k, v) in &d.header.vars {
            if matches!(k.as_str(), "ANGBASE" | "SNAPUNIT" | "GRIDUNIT" | "CECOLOR") {
                m.insert(k.clone(), get(s, k).unwrap_or(Value::Null));
            } else if !k.starts_with("CADCRAFT_") {
                m.insert(k.clone(), serde_json::to_value(v).unwrap_or(Value::Null));
            }
        }
    }
    // The session's values last: a drawing's header can carry the same names (ORTHOMODE,
    // an AREA), and `get` reads the session's.
    for n in SESSION_VARS {
        if let Some(v) = get(s, n) {
            m.insert((*n).to_string(), v);
        }
    }
    table::list(s, &mut m);
    Value::Object(m)
}
