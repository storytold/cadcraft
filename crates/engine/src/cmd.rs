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
mod image;
pub(crate) mod inquiry;
pub mod interface;
mod layer;
pub(crate) use layer::valid_name as valid_layer_name;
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
mod pline_opts;
pub mod plotstyle_folder;
pub mod plotters;
pub(crate) mod props;
pub use blocks::library::{clear_library_cache, list_library, read_library_file};
pub use dimstyle_cli::usable_dim_style_name;
pub use draw2::breakline::BreaklineOptions;
pub(crate) use props::UNIT_RANGES;
pub use props::{MatchProps, text_styles_in_use};
pub(crate) use props::{current_color_value, set_current_color_value};
mod qselect;
mod selecttools;
mod settings;
mod spline_opts;
pub mod table;
mod text_justify;
mod textstyle_cli;
mod tolerance;
mod trimextend;
pub use trimextend::PREVIEW_MAX_PICKS as TRIM_PREVIEW_MAX_PICKS;
mod txt2mtxt;
pub use txt2mtxt::Txt2MtxtOptions;
mod ucs;
mod utility;
mod view;

pub mod curves;
pub mod helpers;
pub mod machines;
pub mod options;

use cadcraft_doc::Handle;
use cadcraft_geom::Vec2;
use serde::Serialize;
use serde_json::Value;

use crate::{EngineError, Interactive, Result, Session};

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;
pub type Factory = fn(&Session) -> Result<Box<dyn Interactive>>;

/// What a command changes in the drawing when it takes no undo step of its own
/// ([`CommandSpec::noundo`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoStep {
    /// Nothing the drawing holds: the session's view, selection or settings only.
    #[default]
    Nothing,
    /// The stored view of the active layout viewport: moving the view while an unlocked one is
    /// active writes the viewport entity ([`crate::DocState::view_writes_drawing`]). Live
    /// navigation (the wheel, a drag, the space mouse) is not a command, so it writes the view
    /// inside any command; while a routine owns the drawing it does not write it
    /// ([`crate::Session::lisp_owns_view`]), and only the routine's own commands still do.
    ViewportView,
    /// The drawing itself, or the steps U takes: a persisted view twist (VIEW SET, DVIEW TWist,
    /// ZOOM Previous putting a twisted view back), REGEN's recalculated table fields, and U, UNDO,
    /// REDO and MREDO.
    Drawing,
}

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Menu placement, e.g. `["Draw", "Circle", "Center, Radius"]`. Empty = not in menus.
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    pub aliases: &'static [&'static str],
    pub params: &'static str,
    pub enabled: Enabled,
    pub run: Run,
    pub undoable: bool,
    /// Ends the running command first, as U, UNDO, REDO and MREDO do: a routine that command holds
    /// ([`crate::Session::lisp_held_by_command`]) is settled or cancelled by them, so they may run
    /// where another drawing command is refused.
    pub ends_running_command: bool,
    /// What it changes in the drawing with no undo step of its own; an `undoable` command changes
    /// the drawing and records a step. This is the ownership question, not the snapshot policy:
    /// see [`CommandSpec::changes_drawing`].
    pub no_step: NoStep,
    /// What [`CommandSpec::no_step`] says instead when the command's own parameters decide it:
    /// one command's modes can differ (ZOOM's Previous puts back a view, the others keep it).
    pub no_step_params: Option<fn(&Session, &Value) -> NoStep>,
    pub interactive: Option<Factory>,
    /// Can run inside another command with a leading apostrophe.
    pub transparent: bool,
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
            enabled: has_doc,
            run,
            undoable: true,
            ends_running_command: false,
            no_step: NoStep::Nothing,
            no_step_params: None,
            interactive: None,
            transparent: false,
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
    pub const fn enabled(mut self, e: Enabled) -> Self {
        self.enabled = e;
        self
    }
    pub const fn noundo(mut self) -> Self {
        self.undoable = false;
        self
    }
    /// Ends the running command first, as U, UNDO, REDO and MREDO do.
    pub const fn ends_running_command(mut self) -> Self {
        self.ends_running_command = true;
        self
    }
    /// Changes the drawing, or the steps U takes, without an undo step of its own.
    pub const fn no_step_drawing(mut self) -> Self {
        self.no_step = NoStep::Drawing;
        self
    }
    /// Moves the view that the active unlocked layout viewport keeps in the drawing.
    pub const fn no_step_viewport_view(mut self) -> Self {
        self.no_step = NoStep::ViewportView;
        self
    }
    /// Reads what the command changes with no undo step of its own from the parameters it is run
    /// with, for one whose modes differ ([`CommandSpec::no_step_params`]). Its answer is the one
    /// [`CommandSpec::no_step_for`] gives for every run, so it says what the parameters do not
    /// decide too; `no_step` stays the spec table's default.
    pub const fn no_step_from_params(mut self, f: fn(&Session, &Value) -> NoStep) -> Self {
        self.no_step_params = Some(f);
        self
    }
    /// What running this command with `params` changes when it takes no undo step of its own.
    pub fn no_step_for(&self, s: &Session, params: &Value) -> NoStep {
        match self.no_step_params {
            Some(f) => f(s, params),
            None => self.no_step,
        }
    }
    /// Whether running this command now, with `params`, would change what the drawing holds, or the
    /// steps U takes. `undoable` records a step for its change, so it is one; `no_step` says what a
    /// command that records none still changes, and `no_step_params` reads it from the parameters
    /// for a command whose modes differ. Reads the session, so a view command counts only while an
    /// unlocked layout viewport keeps the view in the drawing, and ZOOM Previous only while it
    /// would put back a twist the drawing keeps.
    pub fn changes_drawing(&self, s: &Session, params: &Value) -> bool {
        self.undoable || self.no_step_writes(s, self.no_step_for(s, params))
    }
    /// Whether a start whose own input decides the effect (a typed or menu start,
    /// [`crate::Session::start`]) could change the drawing, or the steps U takes. As
    /// [`CommandSpec::changes_drawing`], but a command whose parameters decide its no-step effect
    /// ([`CommandSpec::no_step_params`], ZOOM) counts whatever the session is: the input it takes
    /// can choose a mode that writes, such as ZOOM's Previous. Read before that input is known.
    pub fn may_change_drawing(&self, s: &Session) -> bool {
        self.undoable || self.no_step_params.is_some() || self.no_step_writes(s, self.no_step)
    }
    /// Whether a no-step effect writes what the drawing holds ([`NoStep`]).
    fn no_step_writes(&self, s: &Session, no_step: NoStep) -> bool {
        match no_step {
            NoStep::Nothing => false,
            NoStep::ViewportView => s.view_writes_drawing(),
            NoStep::Drawing => true,
        }
    }
    pub const fn interactive(mut self, f: Factory) -> Self {
        self.interactive = Some(f);
        self
    }
    pub const fn transparent(mut self) -> Self {
        self.transparent = true;
        self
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
        v.extend(inquiry::specs());
        v.extend(settings::specs());
        v.extend(options::specs());
        v.extend(interface::specs());
        v.extend(utility::specs());
        v.extend(table::specs());
        v.extend(tolerance::specs());
        v.extend(txt2mtxt::specs());
        v.extend(text_justify::specs());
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
/// Command names win; the user's aliases (ALIASEDIT, REINIT) come before the built-in ones.
pub fn resolve_alias(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    if find_command(&l).is_some() {
        return l;
    }
    if let Some(id) = file::user_alias(&l) {
        return id;
    }
    command_specs().iter().find(|c| c.aliases.iter().any(|a| a.eq_ignore_ascii_case(&l))).map(|c| c.id.to_string()).unwrap_or(l)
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
