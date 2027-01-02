//! The command registry. Ids are AutoCAD command names in lower case; menu paths follow
//! AutoCAD's menu bar so the catalog doubles as the parity metric.

pub(crate) mod annoscale;
mod annotate;
mod array;
mod audit;
pub(crate) mod blocks;
pub mod clipboard;
pub mod constraints;
mod dimstyle_cli;
mod dimstyles;
mod draw;
mod draw2;
mod draworder;
mod edit;
pub mod exchange;
pub mod file;
mod gripcmds;
mod griphot;
pub(crate) mod groups;
pub(crate) mod hatch;
mod hyperlink;
mod image;
pub use image::adjust::{ImageAdjust, ImageSettings};
pub(crate) mod inquiry;
pub use inquiry::hatch_area;
pub mod interface;
mod layer;
pub(crate) use layer::valid_name as valid_layer_name;
pub(crate) use layer::{
    LayerKeys, drop_xdata_respellings, ensure_kept_xdata_layers, ensure_xdata_layers, free_detached_xdata_layers, gone_xdata_layer,
    respell_xdata_layers, unusable_xdata_layer,
};
mod layout;
pub(crate) use layout::parse_scale;
mod lisp;
mod merge;
mod mleader_content;
mod mleader_edit;
mod modify;
mod vertexedit;
pub(crate) use modify::Erased;
pub use modify::applied_scale_factor;
mod modify2;
mod mtext_opts;
mod overkill;
pub(crate) mod own_undo;
mod pline_opts;
pub mod plotstyle_folder;
pub mod plotters;
pub(crate) mod props;
pub use blocks::library::{clear_library_cache, list_library, read_library_file};
pub use dimstyle_cli::usable_dim_style_name;
pub use draw2::breakline::BreaklineOptions;
pub use draw2::mline::{mline_style_in_use, usable_mline_style_name};
pub use hyperlink::{LinkTarget, go_to_place, link_target, link_target_of};
pub use image::is_image_ext;
pub use layer::state_is_applied as layer_state_is_applied;
pub use layer::walk::{LayerWalk, WalkLayer};
pub(crate) use props::UNIT_RANGES;
pub use props::{MatchProps, text_styles_in_use};
pub(crate) use props::{current_color_value, set_current_color_value};
mod paste_special;
pub use paste_special::{PasteAs, paste_formats, picture_before_text, text_lines as pasted_text_lines};
mod qselect;
mod selecttools;
mod settings;
mod spline_opts;
pub mod table;
mod text_contents;
mod text_justify;
mod textstyle_cli;
mod tolerance;
mod trimextend;
pub use trimextend::PREVIEW_MAX_PICKS as TRIM_PREVIEW_MAX_PICKS;
mod txt2mtxt;
pub use txt2mtxt::Txt2MtxtOptions;
mod ucs;
mod utility;
pub(crate) mod view;
pub use view::WHEEL_NOTCH;
mod xdata_links;

pub mod curves;
pub mod helpers;
pub mod machines;
pub mod options;

use cadcraft_doc::Handle;
use cadcraft_geom::{Vec2, Vec3};
use serde::Serialize;
use serde_json::Value;

use crate::{EngineError, Interactive, Result, Session};

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;
pub type Factory = fn(&Session) -> Result<Box<dyn Interactive>>;
/// Whether a call with these parameters only reports on objects.
pub type Reports = fn(&Value) -> bool;

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Menu placement, e.g. `["Draw", "Circle", "Center, Radius"]`. Empty = not in menus.
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    pub aliases: &'static [&'static str],
    pub params: &'static str,
    /// The top-level names `run` reads from its parameters: [`Session::execute`] refuses any
    /// other. `None` = not listed yet, so a name the command does not take is ignored.
    pub takes: Option<&'static [&'static str]>,
    pub enabled: Enabled,
    pub run: Run,
    pub undoable: bool,
    pub interactive: Option<Factory>,
    /// Can run inside another command with a leading apostrophe.
    pub transparent: bool,
    /// Whether the result of a call only describes existing objects: a caller that chains commands
    /// by the handles they return (`{last}` in `cadcraft-cli run`) passes over it.
    pub report_only: Reports,
}

impl CommandSpec {
    pub const fn new(id: &'static str, label: &'static str, run: Run) -> Self {
        CommandSpec {
            id,
            label,
            menu: &[],
            shortcut: None,
            aliases: &[],
            params: "",
            takes: None,
            enabled: has_doc,
            run,
            undoable: true,
            interactive: None,
            transparent: false,
            report_only: |_| false,
        }
    }
    pub const fn menu(mut self, m: &'static [&'static str]) -> Self {
        self.menu = m;
        self
    }
    pub const fn key(mut self, k: &'static str) -> Self {
        self.shortcut = Some(k);
        self
    }
    pub const fn alias(mut self, a: &'static [&'static str]) -> Self {
        self.aliases = a;
        self
    }
    pub const fn params(mut self, p: &'static str) -> Self {
        self.params = p;
        self
    }
    /// Lists every top-level parameter name the command reads, so that a misspelt one is refused.
    pub const fn takes(mut self, names: &'static [&'static str]) -> Self {
        self.takes = Some(names);
        self
    }
    pub const fn enabled(mut self, e: Enabled) -> Self {
        self.enabled = e;
        self
    }
    pub const fn noundo(mut self) -> Self {
        self.undoable = false;
        self
    }
    pub const fn interactive(mut self, f: Factory) -> Self {
        self.interactive = Some(f);
        self
    }
    pub const fn transparent(mut self) -> Self {
        self.transparent = true;
        self
    }
    pub const fn report_only(mut self) -> Self {
        self.report_only = |_| true;
        self
    }
    /// For a command that only reports with some parameters, such as a query option.
    pub const fn report_only_if(mut self, f: Reports) -> Self {
        self.report_only = f;
        self
    }
    /// Refuses a parameter name the command does not take, when it lists those it does.
    pub(crate) fn check_names(&self, p: &Value) -> Result<()> {
        if let (Some(takes), Some(obj)) = (self.takes, p.as_object())
            && let Some(k) = obj.keys().find(|k| !takes.contains(&k.as_str()))
        {
            return Err(bad(self.id, format!("unknown parameter `{k}`; the parameters are {}", takes.join(", "))));
        }
        Ok(())
    }
    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = (self.enabled)(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            menu: self.menu.to_vec(),
            shortcut: self.shortcut,
            aliases: self.aliases.to_vec(),
            params: self.params,
            interactive: self.interactive.is_some(),
            enabled: e.is_ok(),
            disabled_reason: e.err(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: Vec<&'static str>,
    pub shortcut: Option<&'static str>,
    pub aliases: Vec<&'static str>,
    pub params: &'static str,
    pub interactive: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

pub fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}
pub fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.state().map(|_| ()).map_err(|_| "no drawing open".into())
}
pub fn has_selection(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.selection().is_empty() { Err("nothing selected".into()) } else { Ok(()) }
}

pub fn command_specs() -> &'static [CommandSpec] {
    static SPECS: std::sync::OnceLock<Vec<CommandSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        let mut v = Vec::new();
        v.extend(file::specs());
        v.extend(file::alias_specs());
        v.extend(audit::specs());
        v.extend(edit::specs());
        v.extend(paste_special::specs());
        v.extend(qselect::specs());
        v.extend(selecttools::specs());
        v.extend(view::specs());
        v.extend(ucs::specs());
        v.extend(draw::specs());
        v.extend(draw2::specs());
        v.extend(annotate::specs());
        v.extend(dimstyles::specs());
        v.extend(dimstyle_cli::specs());
        v.extend(textstyle_cli::specs());
        v.extend(mleader_edit::specs());
        v.extend(annoscale::specs());
        v.extend(hatch::specs());
        v.extend(overkill::specs());
        v.extend(blocks::specs());
        v.extend(modify::specs());
        v.extend(vertexedit::specs());
        v.extend(draworder::specs());
        v.extend(array::specs());
        v.extend(modify2::specs());
        v.extend(groups::specs());
        v.extend(gripcmds::specs());
        v.extend(file::compare::specs());
        v.extend(layer::specs());
        v.extend(layout::specs());
        v.extend(exchange::specs());
        v.extend(image::specs());
        v.extend(props::specs());
        v.extend(hyperlink::specs());
        v.extend(inquiry::specs());
        v.extend(settings::specs());
        v.extend(options::specs());
        v.extend(interface::specs());
        v.extend(utility::specs());
        v.extend(table::specs());
        v.extend(tolerance::specs());
        v.extend(txt2mtxt::specs());
        v.extend(text_justify::specs());
        v.extend(text_contents::specs());
        v.extend(constraints::specs());
        v.extend(lisp::specs());
        v
    })
}

pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    let l = id.to_ascii_lowercase();
    command_specs().iter().find(|c| c.id == l)
}

/// Resolve a typed name or alias (AutoCAD-style short names such as `L`, `C`, `PL`) to an id.
/// Command names win; the user's aliases (ALIASEDIT, REINIT) come before the built-in ones, and a
/// built-in alias the user turned off resolves to nothing.
pub fn resolve_alias(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    if find_command(&l).is_some() {
        return l;
    }
    if let Some(id) = file::user_alias(&l) {
        return id;
    }
    if file::built_in_alias_off(&l) {
        return l;
    }
    built_in_alias(&l).map(|c| c.id.to_string()).unwrap_or(l)
}

/// The command CADCraft gives the alias `name`, in any case: the first one that lists it.
fn built_in_alias(name: &str) -> Option<&'static CommandSpec> {
    command_specs().iter().find(|c| c.aliases.iter().any(|a| a.eq_ignore_ascii_case(name)))
}

// ---------- param helpers ----------

pub(crate) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}
pub(crate) fn f64_or(p: &Value, key: &str, default: f64) -> f64 {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(default)
}
pub(crate) fn f64_req(cmd: &str, p: &Value, key: &str) -> Result<f64> {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` (number) is required")))
}
/// An optional size: `None` when absent or null, else a finite number above zero (or zero too
/// with `zero_ok`). Anything else is refused, not clamped or made absolute, so a bad value never
/// makes a degenerate object.
pub(crate) fn size_param(cmd: &str, p: &Value, key: &str, zero_ok: bool) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64().filter(|x| x.is_finite()) {
            Some(x) if x > 0.0 || (zero_ok && x == 0.0) => Ok(Some(x)),
            _ => Err(bad(cmd, format!("`{key}` must be {}", if zero_ok { "zero or positive" } else { "positive" }))),
        },
    }
}
/// `pts` without consecutive repeats (closer than `1e-12`), as the interactive LINE ignores a
/// point picked twice.
pub(crate) fn distinct_points(pts: &[Vec2]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len());
    for p in pts {
        if !out.last().is_some_and(|l| l.near(*p, 1e-12)) {
            out.push(*p);
        }
    }
    out
}
pub(crate) fn bool_or(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}
pub(crate) fn str_param<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}
pub fn point_value(v: &Value) -> Option<Vec2> {
    if let Some(a) = v.as_array() {
        let x = a.first()?.as_f64()?;
        let y = a.get(1)?.as_f64()?;
        let p = Vec2::new(x, y);
        return p.is_finite().then_some(p);
    }
    if let Some(s) = v.as_str() {
        return crate::prompt::parse_point(s, Vec2::ZERO);
    }
    let x = v.get("x")?.as_f64()?;
    let y = v.get("y")?.as_f64()?;
    let p = Vec2::new(x, y);
    p.is_finite().then_some(p)
}
pub(crate) fn point_param(p: &Value, key: &str) -> Option<Vec2> {
    p.get(key).and_then(point_value)
}
pub(crate) fn point_req(cmd: &str, p: &Value, key: &str) -> Result<Vec2> {
    point_param(p, key).ok_or_else(|| bad(cmd, format!("`{key}` ([x, y]) is required")))
}
pub(crate) fn points_param(p: &Value, key: &str) -> Option<Vec<Vec2>> {
    p.get(key)?.as_array()?.iter().map(point_value).collect()
}
/// [`point_value`] keeping the height: the third number of `[x,y,z]` or of text `x,y,z`, or the
/// `z` of `{x,y,z}`, and 0 without one. `None` when `v` is no point. A Z that is not a finite
/// number, or more than three numbers in an array or text, is refused rather than dropped.
pub(crate) fn point3_value(cmd: &str, key: &str, v: &Value) -> Result<Option<Vec3>> {
    let too_long = || bad(cmd, format!("`{key}`: a point is [x, y] or [x, y, z]"));
    let bad_z = |z: &dyn std::fmt::Display| bad(cmd, format!("`{key}`: the Z of a point must be a finite number, got {z}"));
    if let Value::String(s) = v {
        let read = |t: &str| crate::prompt::parse_point3_with(t, Vec3::ZERO, &Default::default());
        if let Some(q) = read(s) {
            return Ok(Some(q));
        }
        // Text whose x and y read, but not with what follows them, is a point with a bad Z.
        let mut parts = s.splitn(3, ',');
        return match (parts.next(), parts.next(), parts.next()) {
            (Some(x), Some(y), Some(z)) if read(&format!("{x},{y}")).is_some() => {
                Err(if z.contains(',') { too_long() } else { bad_z(&Value::from(z.trim())) })
            }
            _ => Ok(None),
        };
    }
    let Some(p) = point_value(v) else { return Ok(None) };
    let z = match v {
        Value::Array(a) if a.len() > 3 => return Err(too_long()),
        Value::Array(a) => a.get(2),
        other => other.get("z"),
    };
    let Some(z) = z else { return Ok(Some(p.to3(0.0))) };
    match z.as_f64().filter(|z| z.is_finite()) {
        Some(z) => Ok(Some(p.to3(z))),
        None => Err(bad_z(z)),
    }
}
/// [`points_param`] keeping each point's height ([`point3_value`]). `None` when `key` is no list
/// of points.
pub(crate) fn points3_param(cmd: &str, p: &Value, key: &str) -> Result<Option<Vec<Vec3>>> {
    let Some(a) = p.get(key).and_then(Value::as_array) else { return Ok(None) };
    let mut out = Vec::with_capacity(a.len());
    for (i, v) in a.iter().enumerate() {
        let Some(q) = point3_value(cmd, &format!("{key}[{i}]"), v)? else { return Ok(None) };
        out.push(q);
    }
    Ok(Some(out))
}
/// Handles from `handles` (hex strings or numbers), `handle`, or else the current selection. A
/// `handle`/`handles` that can't be read is an error, never a silent fall back to the selection.
/// A handle listed more than once in `handles` is one object (see [`distinct`]).
pub(crate) fn targets(s: &Session, p: &Value) -> Result<Vec<Handle>> {
    let handle = |v: &Value| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle));
    let not_handle = |key: &str, v: &Value| EngineError::Other(format!("`{key}`: {v} is not an object handle (a hex string such as \"1A2\")"));
    match p.get("handles") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            return a.iter().map(|v| handle(v).ok_or_else(|| not_handle("handles", v))).collect::<Result<Vec<_>>>().map(distinct);
        }
        Some(v) => return Err(EngineError::Other(format!("`handles` must be an array of object handles, got {v}"))),
    }
    match p.get("handle") {
        None | Some(Value::Null) => Ok(s.selection()),
        Some(v) => Ok(vec![handle(v).ok_or_else(|| not_handle("handle", v))?]),
    }
}
/// `hs` with each handle kept once, where it first appears. A handle listed twice in a JSON
/// handle list is one object, as in a selection set, so a command never edits or copies it twice.
pub(crate) fn distinct(hs: impl IntoIterator<Item = Handle>) -> Vec<Handle> {
    let mut seen = std::collections::HashSet::new();
    hs.into_iter().filter(|h| seen.insert(*h)).collect()
}
pub(crate) fn ok() -> Result<Value> {
    Ok(Value::Null)
}
