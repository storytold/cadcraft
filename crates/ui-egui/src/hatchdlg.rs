//! The Hatch and Gradient dialog (HATCH, GRADIENT) and, on existing hatches, the Hatch Edit
//! dialog (HATCHEDIT, double-click): one window in two modes. It never edits the drawing itself:
//! picks go through HATCHPICK, and OK runs one HATCH, GRADIENT or HATCHEDIT call.

use cadcraft_color::Color;
use cadcraft_doc::library::PatternLine;
use cadcraft_doc::{Drawing, EntityKind, Handle, Hatch, HatchLoop, Space};
use cadcraft_engine::{HatchPicks, PickMode};
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, NumberFit, TextField};
use egui::vec2;
use serde_json::{Value, json};

use crate::CadApp;

/// The gradient shapes the dialog offers; each can also be inverted (`INV` + name).
pub(crate) const SHAPES: [&str; 5] = ["LINEAR", "CYLINDER", "CURVED", "SPHERICAL", "HEMISPHERICAL"];

/// HPORIGINMODE 1–5, by the names HATCH's `originMode` takes.
pub(crate) const ORIGIN_MODES: [&str; 5] = ["bottomLeft", "bottomRight", "topRight", "topLeft", "center"];

/// The fill and options the dialog shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub gradient: bool,
    pub pattern: String,
    pub scale: f64,
    /// Pattern or gradient angle, degrees.
    pub angle: f64,
    /// One of [`SHAPES`].
    pub shape: String,
    pub inverted: bool,
    pub color1: Color,
    pub color2: Color,
    pub centered: bool,
    /// "Specified origin" rather than "Use current origin".
    pub specified: bool,
    /// A clicked origin; when `None` a specified origin is `origin_mode` of the extents.
    pub origin: Option<[f64; 2]>,
    /// One of [`ORIGIN_MODES`].
    pub origin_mode: String,
    pub associative: bool,
    /// Island detection: 0 normal, 1 outer, 2 ignore.
    pub style: u8,
}

/// The dialog while open (and while a pick it started runs).
#[derive(Clone, Debug, PartialEq)]
pub struct HatchDlgState {
    choices: Vec<cadcraft_engine::PatternChoice>,
    pub fill: Fill,
    custom: Option<CustomPattern>,
    saved_source: Option<String>,
    /// The fill was inherited from a picked hatch: edit mode sends all of it, to every hatch.
    inherited: bool,
    /// The hatch whose pattern was inherited, and the line definition it had when it was picked.
    pattern_from: Option<(Handle, Vec<PatternLine>)>,
    /// The fill as the dialog opened: edit mode sends only what changed.
    pub opened: Fill,
    /// The hatches being edited; empty in create mode.
    pub edit: Vec<Handle>,
    pub separate: bool,
    /// Internal points and boundary objects picked so far (create mode).
    pub points: Vec<[f64; 2]>,
    pub handles: Vec<Handle>,
    /// Object outlines shown while picking, before running the combined boundary request.
    object_loops: Vec<HatchLoop>,
    /// The loops of the first edited hatch; geometry edits require exactly one hatch.
    pub loop_outer: Vec<bool>,
    /// Zero-based loop numbers to remove on OK.
    pub remove_loops: Vec<usize>,
    /// A HATCHPICK the dialog started that hasn't ended yet.
    pub picking: Option<PickMode>,
    /// The next point pick defines a repeating tile for the custom pattern.
    capture_tile: bool,
    /// The hatch being picked gives the dialog its properties (Inherit Properties), rather than
    /// being the one to edit.
    inherit: bool,
    /// The last command error, shown in the dialog.
    pub error: Option<String>,
    /// The drawing the dialog belongs to (`DocState::uid`).
    pub uid: u64,
    /// The space its picks were made in (`DocState::edit_space`, where HATCH adds the hatch): a
    /// switch to another layout drops the dialog.
    pub space: Space,
}

#[derive(Clone, Debug, PartialEq)]
struct CustomPattern {
    name: String,
    families: Vec<PatternFamily>,
}

#[derive(Clone, Debug, PartialEq)]
struct PatternFamily {
    origin: (f64, f64),
    shift: f64,
    angle: f64,
    spacing: f64,
    dashes: String,
}

impl Default for PatternFamily {
    fn default() -> Self {
        Self { origin: (0., 0.), shift: 0., angle: 45.0, spacing: 5.0, dashes: String::new() }
    }
}

fn available_name(base: &str) -> String {
    let choices = cadcraft_engine::pattern_choices();
    let used = |name: &str| choices.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    let mut name = base.to_owned();
    let mut suffix = 2;
    while used(&name) {
        name = format!("{base}_{suffix}");
        suffix += 1;
    }
    name
}

impl Default for CustomPattern {
    fn default() -> Self {
        Self { name: available_name("MY_PATTERN"), families: vec![PatternFamily::default()] }
    }
}

impl CustomPattern {
    fn encode(&self) -> Option<(String, String)> {
        let name = self.name.trim().to_ascii_uppercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || cadcraft_doc::library::is_reserved_pattern_name(&name)
        {
            return None;
        }
        let mut text = format!("*{name}, Custom pattern\n");
        for family in &self.families {
            if !family.angle.is_finite() || !family.spacing.is_finite() || family.spacing <= 0.0 {
                return None;
            }
            text.push_str(&format!("{},{},{},{},{}", family.angle, family.origin.0, family.origin.1, family.shift, family.spacing));
            if !family.dashes.trim().is_empty() {
                let dashes: Vec<_> =
                    family.dashes.split_whitespace().map(|value| value.parse::<f64>().ok().filter(|v| v.is_finite())).collect::<Option<_>>()?;
                if dashes.iter().all(|d| *d == 0.0) {
                    return None;
                }
                for dash in dashes {
                    text.push_str(&format!(",{dash}"));
                }
            }
            text.push('\n');
        }
        let parsed = cadcraft_doc::library::files::parse_pat(&text);
        (parsed.items.len() == 1 && parsed.warnings.is_empty()).then_some((name, text))
    }
}

/// Create mode, from the drawing's HATCH settings (HPNAME, HPSCALE, HPANG, HPASSOC, HPSEPARATE,
/// HPORIGINMODE, HPISLANDDETECTION); values a file got wrong fall back to the defaults.
pub fn create_state(d: &Drawing, uid: u64, gradient: bool) -> HatchDlgState {
    cadcraft_engine::register_drawing_patterns(d);
    let h = &d.header;
    let scale = Some(h.f64("HPSCALE", 1.0)).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    let angle = Some(h.f64("HPANG", 0.0).to_degrees()).filter(|v| v.is_finite()).unwrap_or(0.0);
    let mode = h.i64("HPORIGINMODE", 0);
    let origin_mode = mode.checked_sub(1).and_then(|i| usize::try_from(i).ok()).and_then(|i| ORIGIN_MODES.get(i)).copied().unwrap_or("bottomLeft");
    let fill = Fill {
        gradient,
        pattern: h.str("HPNAME", "ANSI31"),
        scale,
        angle,
        shape: "LINEAR".into(),
        inverted: false,
        color1: Color::Index(5),
        color2: Color::Index(7),
        centered: true,
        // As HATCH reads HPORIGINMODE: 1–5 a corner or the centre, anything else the current origin.
        specified: (1..=5).contains(&mode),
        origin: None,
        origin_mode: origin_mode.into(),
        associative: h.i64("HPASSOC", 1) != 0,
        style: u8::try_from(h.i64("HPISLANDDETECTION", 0).clamp(0, 2)).unwrap_or(0),
    };
    HatchDlgState {
        choices: cadcraft_engine::pattern_choices_in(d),
        opened: fill.clone(),
        fill,
        custom: None,
        saved_source: None,
        inherited: false,
        pattern_from: None,
        edit: Vec::new(),
        separate: h.i64("HPSEPARATE", 0) != 0,
        points: Vec::new(),
        handles: Vec::new(),
        object_loops: Vec::new(),
        loop_outer: Vec::new(),
        remove_loops: Vec::new(),
        picking: None,
        capture_tile: false,
        inherit: false,
        error: None,
        uid,
        space: Space::Model,
    }
}

fn hatch_at(d: &Drawing, h: Handle) -> Option<&Hatch> {
    match &d.entity(h)?.kind {
        EntityKind::Hatch(x) => Some(x),
        _ => None,
    }
}

/// Show `h`'s pattern or gradient, scale, angle and island detection; the other options stay.
fn take_fill(f: &mut Fill, h: &Hatch) {
    f.gradient = h.gradient.is_some();
    f.scale = if h.scale.is_finite() && h.scale > 0.0 { h.scale } else { 1.0 };
    f.angle = Some(h.gradient.as_ref().map_or(h.angle, |g| g.angle).to_degrees()).filter(|a| a.is_finite()).unwrap_or(0.0);
    f.style = h.style.min(2);
    let Some(g) = &h.gradient else {
        f.pattern = h.pattern.clone();
        return;
    };
    // A gradient's own pattern is SOLID; its Pattern tab keeps the pattern it offers.
    let up = g.name.trim().to_ascii_uppercase();
    let (inverted, base) = match up.strip_prefix("INV") {
        Some(b) => (true, b.to_string()),
        None => (false, up.clone()),
    };
    f.shape = if SHAPES.contains(&base.as_str()) { base } else { "LINEAR".into() };
    f.inverted = inverted;
    f.color1 = g.color1;
    f.color2 = g.color2;
    f.centered = g.centered;
}

/// Whether the hatch whose pattern was inherited has another one than when it was picked: the
/// dialog stays open while the drawing is edited, and still shows the old one. An erased hatch is
/// refused by the command.
fn source_changed(st: &HatchDlgState, d: &Drawing) -> bool {
    st.pattern_from.as_ref().is_some_and(|(from, lines)| {
        hatch_at(d, *from).is_some_and(|h| h.gradient.is_some() || !h.pattern.eq_ignore_ascii_case(&st.fill.pattern) || h.pattern_lines != *lines)
    })
}

/// Inherit Properties: take the fill of the picked hatch `h`, whose handle is `from`. The origin stays the dialog's. A
/// pattern HATCH can't make by name (a user-defined one) changes nothing and says so.
fn inherit_from(st: &mut HatchDlgState, from: Handle, h: &Hatch) {
    if h.gradient.is_none() && !st.choices.iter().any(|c| c.name.eq_ignore_ascii_case(&h.pattern)) {
        st.error = Some(crate::tf!("The pattern {name} can't be inherited. Pick another hatch.", name = h.pattern));
        return;
    }
    take_fill(&mut st.fill, h);
    st.inherited = true;
    st.pattern_from = h.gradient.is_none().then(|| (from, h.pattern_lines.clone()));
    // Either would be used instead of the inherited pattern.
    st.custom = None;
    st.saved_source = None;
}

/// Edit mode on the hatches among `handles`, showing the first one; `None` when there are none.
pub fn edit_state(d: &Drawing, uid: u64, handles: Vec<Handle>) -> Option<HatchDlgState> {
    let hatches: Vec<Handle> = handles.into_iter().filter(|h| hatch_at(d, *h).is_some()).collect();
    let first = hatches.first().and_then(|h| hatch_at(d, *h))?;
    let mut st = create_state(d, uid, first.gradient.is_some());
    let f = &mut st.fill;
    take_fill(f, first);
    f.associative = first.associative;
    f.specified = false;
    f.origin = None;
    st.opened = st.fill.clone();
    st.edit = hatches;
    if st.edit.len() == 1 {
        st.loop_outer = first.loops.iter().map(|l| l.outer).collect();
    }
    st.separate = false;
    Some(st)
}

fn style_name(s: u8) -> &'static str {
    match s {
        1 => "outer",
        2 => "ignore",
        _ => "normal",
    }
}

fn gradient_name(f: &Fill) -> String {
    format!("{}{}", if f.inverted { "INV" } else { "" }, f.shape)
}

fn hexes(hs: &[Handle]) -> Value {
    json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>())
}

/// The command OK runs: HATCH or GRADIENT with the picks (create mode), or HATCHEDIT with what
/// changed (edit mode). `None` when there is nothing to run.
pub fn ok_call(st: &HatchDlgState) -> Option<(&'static str, Value)> {
    let f = &st.fill;
    let mut p = serde_json::Map::new();
    if st.edit.is_empty() {
        if st.points.is_empty() && st.handles.is_empty() {
            return None;
        }
        if !st.points.is_empty() {
            p.insert("points".into(), json!(st.points));
        }
        if !st.handles.is_empty() {
            p.insert("handles".into(), hexes(&st.handles));
        }
        if f.gradient {
            p.insert("name".into(), json!(gradient_name(f)));
            p.insert("color1".into(), json!(f.color1.name()));
            p.insert("color2".into(), json!(f.color2.name()));
            p.insert("centered".into(), json!(f.centered));
        } else {
            let pattern = if let Some(custom) = &st.custom {
                let (name, text) = custom.encode()?;
                p.insert("patternText".into(), json!(text));
                name
            } else {
                if let Some((from, _)) = &st.pattern_from {
                    p.insert("patternFrom".into(), json!(from.hex()));
                } else if let Some(text) = &st.saved_source {
                    p.insert("patternText".into(), json!(text));
                }
                f.pattern.clone()
            };
            p.insert("pattern".into(), json!(pattern));
            p.insert("scale".into(), json!(f.scale));
        }
        p.insert("angle".into(), json!(f.angle));
        p.insert("associative".into(), json!(f.associative));
        p.insert("separate".into(), json!(st.separate));
        p.insert("style".into(), json!(style_name(f.style)));
        match (f.specified, f.origin) {
            (true, Some(o)) => p.insert("origin".into(), json!(o)),
            (true, None) => p.insert("originMode".into(), json!(f.origin_mode)),
            (false, _) => p.insert("originMode".into(), json!("current")),
        };
        return Some((if f.gradient { "gradient" } else { "hatch" }, Value::Object(p)));
    }
    let o = &st.opened;
    if !st.points.is_empty() {
        p.insert("addPoints".into(), json!(st.points));
    }
    if !st.handles.is_empty() {
        p.insert("addBoundary".into(), hexes(&st.handles));
    }
    if !st.remove_loops.is_empty() {
        p.insert("removeLoops".into(), json!(st.remove_loops));
    }
    if f.gradient {
        let changed = st.inherited
            || !o.gradient
            || f.shape != o.shape
            || f.inverted != o.inverted
            || f.color1 != o.color1
            || f.color2 != o.color2
            || f.angle != o.angle
            || f.centered != o.centered;
        if changed {
            p.insert(
                "gradient".into(),
                json!({ "name": gradient_name(f), "color1": f.color1.name(), "color2": f.color2.name(), "angle": f.angle, "centered": f.centered }),
            );
        }
    } else {
        if let Some((from, _)) = &st.pattern_from {
            p.insert("patternFrom".into(), json!(from.hex()));
        } else if st.inherited || o.gradient || f.pattern != o.pattern {
            p.insert("pattern".into(), json!(f.pattern));
        }
        if st.inherited || f.scale != o.scale {
            p.insert("scale".into(), json!(f.scale));
        }
        if st.inherited || f.angle != o.angle {
            p.insert("angle".into(), json!(f.angle));
        }
    }
    if f.associative != o.associative {
        p.insert("associative".into(), json!(f.associative));
    }
    if st.inherited || f.style != o.style {
        p.insert("style".into(), json!(style_name(f.style)));
    }
    if f.specified {
        match f.origin {
            Some(q) => p.insert("origin".into(), json!(q)),
            None => p.insert("originMode".into(), json!(f.origin_mode)),
        };
    }
    if p.is_empty() {
        return None;
    }
    p.insert("handles".into(), hexes(&st.edit));
    Some(("hatchedit", Value::Object(p)))
}

/// Take a HATCHPICK's picks into the dialog (Hatch picks are taken by `resume`).
pub fn merge_picks(st: &mut HatchDlgState, picks: HatchPicks) {
    match picks.mode {
        PickMode::Points | PickMode::TileRect | PickMode::Objects => {
            st.points.extend(picks.points.iter().map(|q| [q.x, q.y]));
            let before = st.handles.len();
            for h in picks.handles {
                if !st.handles.contains(&h) {
                    st.handles.push(h);
                }
            }
            if st.handles.len() > before {
                st.object_loops.extend(picks.object_loops);
            }
        }
        PickMode::Origin => {
            if let Some(q) = picks.origin {
                st.fill.origin = Some([q.x, q.y]);
                st.fill.specified = true;
            }
        }
        PickMode::Hatch => {}
    }
    st.error = None;
}

fn check_staged_picks(st: &HatchDlgState, s: &cadcraft_engine::Session, p: &Value) -> Result<(), String> {
    if st.object_loops.is_empty() {
        return Ok(());
    }
    let state = s.state().map_err(|e| e.to_string())?;
    if state.uid != st.uid || state.edit_space() != st.space {
        return Err(crate::tl!("The boundary picks belong to another drawing or space.").to_owned());
    }
    cadcraft_engine::check_hatch_dialog_picks(s, p, !st.edit.is_empty(), &st.object_loops).map_err(|e| e.to_string())
}

fn stage_picks(st: &mut HatchDlgState, s: &cadcraft_engine::Session, picks: HatchPicks) {
    let check = !picks.handles.is_empty() || (!st.edit.is_empty() && !picks.points.is_empty());
    let (points, handles, loops) = (st.points.len(), st.handles.len(), st.object_loops.len());
    merge_picks(st, picks);
    if check && !st.object_loops.is_empty() {
        let params = if st.edit.is_empty() { Some(json!({ "handles": hexes(&st.handles) })) } else { ok_call(st).map(|(_, p)| p) };
        if let Some(p) = params
            && let Err(e) = check_staged_picks(st, s, &p)
        {
            st.points.truncate(points);
            st.handles.truncate(handles);
            st.object_loops.truncate(loops);
            st.error = Some(e);
        }
    }
}

/// Whether typed or menu HATCH and GRADIENT open the dialog (HPDLGMODE, default 1).
pub fn dialog_on(app: &CadApp) -> bool {
    app.session.doc().is_ok_and(|d| d.header.i64("HPDLGMODE", 1) != 0)
}

/// Create mode (HATCH, GRADIENT): the dialog from the drawing's hatch settings.
pub fn open_create(app: &mut CadApp, gradient: bool) {
    let Ok(st) = app.session.state() else { return };
    let mut dlg = create_state(&st.doc, st.uid, gradient);
    dlg.space = st.edit_space();
    app.hatch_dlg = Some(dlg);
    app.ui.dialog = Some("hatch".into());
}

/// Edit mode (HATCHEDIT, right-click, double-click) on the selected hatches; with none selected,
/// pick a hatch first.
pub fn open_edit(app: &mut CadApp) {
    let Ok(st) = app.session.state() else { return };
    let (mut edit, mut create) = (edit_state(&st.doc, st.uid, st.shown_selection()), create_state(&st.doc, st.uid, false));
    create.space = st.edit_space();
    if let Some(e) = edit.as_mut() {
        e.space = st.edit_space();
    }
    match edit {
        Some(e) => {
            app.hatch_dlg = Some(e);
            app.ui.dialog = Some("hatch".into());
        }
        None => {
            app.hatch_dlg = Some(create);
            start_pick(app, PickMode::Hatch);
        }
    }
}

/// Hide the dialog and run HATCHPICK in `mode`; [`resume`] brings the dialog back.
pub fn start_pick(app: &mut CadApp, mode: PickMode) {
    let Some(st) = app.hatch_dlg.as_mut() else { return };
    st.picking = Some(mode);
    st.error = None;
    app.session.hatch_picks = None;
    app.ui.dialog = None;
    app.start("hatchpick");
    let kw = match mode {
        PickMode::Points => "Points",
        PickMode::TileRect => "TileRect",
        PickMode::Objects => "Objects",
        PickMode::Origin => "oRigin",
        PickMode::Hatch => "Hatch",
    };
    if app.session.running.is_some()
        && let Err(e) = app.session.input(cadcraft_engine::Input::Keyword(kw.into()))
    {
        app.session.echo(e.to_string());
    }
}

/// Inherit Properties: pick the hatch whose fill the dialog takes.
fn start_inherit(app: &mut CadApp) {
    if let Some(st) = app.hatch_dlg.as_mut() {
        st.inherit = true;
    }
    start_pick(app, PickMode::Hatch);
}

/// Convert the engine's PAT result into editable fields in the dialog.
fn capture_draft(app: &mut CadApp, a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2) -> Result<CustomPattern, String> {
    let params = json!({"first":[a.x,a.y], "second":[b.x,b.y], "name":available_name("CAPTURED_TILE")});
    let result = app.run("hatch.capture", params)?;
    let text = result["patternText"].as_str().ok_or_else(|| crate::tl!("Missing captured PAT definition").to_owned())?;
    let parsed = cadcraft_doc::library::files::parse_pat(text);
    let pattern = parsed.items.into_iter().next().ok_or_else(|| crate::tl!("Invalid captured PAT definition").to_owned())?;
    let families = pattern
        .lines
        .into_iter()
        .map(|line| PatternFamily {
            origin: line.origin,
            shift: line.delta.0,
            angle: line.angle,
            spacing: line.delta.1,
            dashes: line.dashes.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "),
        })
        .collect();
    Ok(CustomPattern { name: pattern.name, families })
}

/// Every frame: once a HATCHPICK the dialog started has ended, take its picks and bring the
/// dialog back (unchanged when the pick was cancelled). A different drawing by then drops the
/// dialog and its picks; a Hatch pick that found none closes it, unless it was for Inherit
/// Properties.
pub fn resume(app: &mut CadApp) {
    let Some(mode) = app.hatch_dlg.as_ref().and_then(|s| s.picking) else { return };
    if app.session.running.is_some() {
        return;
    }
    let picks = app.session.hatch_picks.take();
    let here = app.session.state().ok().map(|s| (s.uid, s.edit_space()));
    let Some(mut st) = app.hatch_dlg.take() else { return };
    if here != Some((st.uid, st.space.clone())) {
        return;
    }
    st.picking = None;
    if std::mem::take(&mut st.inherit) {
        if let Some(p) = picks
            && let Ok(d) = app.session.doc()
            && let Some((from, h)) = p.handles.first().and_then(|h| Some((*h, hatch_at(d, *h)?)))
        {
            // The picked hatch may have brought its pattern in while the dialog was open.
            st.choices = cadcraft_engine::pattern_choices_in(d);
            inherit_from(&mut st, from, h);
        }
    } else if mode == PickMode::Hatch {
        let next = picks.and_then(|p| app.session.doc().ok().and_then(|d| edit_state(d, st.uid, p.handles)));
        let Some(mut next) = next else { return };
        next.space = st.space.clone();
        st = next;
    } else if let Some(p) = picks {
        if st.capture_tile && mode == PickMode::TileRect {
            st.capture_tile = false;
            if let [a, b] = p.points.as_slice() {
                match capture_draft(app, *a, *b) {
                    Ok(pattern) => st.custom = Some(pattern),
                    Err(message) => st.error = Some(message),
                }
            }
        } else {
            stage_picks(&mut st, &app.session, p);
        }
    }
    app.hatch_dlg = Some(st);
    app.ui.dialog = Some("hatch".into());
}

/// OK: run the dialog's command. True when the dialog closes; a failed command keeps it open
/// with the error (the drawing is unchanged).
pub fn ok(app: &mut CadApp) -> bool {
    let Some(call) = app.hatch_dlg.as_ref().map(ok_call) else { return true };
    let Some((cmd, p)) = call else {
        app.hatch_dlg = None;
        return true;
    };
    if let Some(st) = app.hatch_dlg.as_mut()
        && let Err(e) = check_staged_picks(st, &app.session, &p)
    {
        st.error = Some(e);
        return false;
    }
    if let Some(st) = app.hatch_dlg.as_mut()
        && !p["patternFrom"].is_null()
        && app.session.doc().is_ok_and(|d| source_changed(st, d))
    {
        st.error = Some(crate::tl!("The hatch whose properties were inherited has changed. Pick it again.").to_string());
        return false;
    }
    let authored = p["pattern"].as_str().zip(p["patternText"].as_str()).map(|(n, t)| (n.to_owned(), t.to_owned()));
    match app.run(cmd, p) {
        Ok(_) => {
            if let Some((name, text)) = authored {
                app.ui.hatch_patterns.insert(name, text);
            }
            app.hatch_dlg = None;
            true
        }
        Err(e) => {
            if let Some(st) = app.hatch_dlg.as_mut() {
                st.error = Some(e);
            }
            false
        }
    }
}

/// Register a finished draft even when the user has not picked a surface to fill.
fn save_pattern(app: &mut CadApp) {
    let Some((name, text)) = app.hatch_dlg.as_ref().and_then(|s| s.custom.as_ref()).and_then(CustomPattern::encode) else { return };
    let result = app.run("hatch.patterns", json!({"text": text}));
    let Some(st) = app.hatch_dlg.as_mut() else { return };
    match result {
        Ok(value) if value["added"].as_array().is_some_and(|a| a.iter().any(|n| n.as_str() == Some(&name))) => {
            st.saved_source = Some(text.clone());
            st.pattern_from = None;
            app.ui.hatch_patterns.insert(name.clone(), text);
            st.fill.pattern = name;
            if let Ok(d) = app.session.doc() {
                st.choices = cadcraft_engine::pattern_choices_in(d);
            }
            st.custom = None;
            st.error = None;
        }
        Ok(value) => {
            st.error = Some(value["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
        }
        Err(error) => st.error = Some(error),
    }
}

enum Action {
    SavePattern,
    None,
    Ok,
    Cancel,
    Pick(PickMode),
    Inherit,
}

fn shape_label(name: &str) -> &'static str {
    match name {
        "CYLINDER" => crate::tl!("Cylinder"),
        "CURVED" => crate::tl!("Curved"),
        "SPHERICAL" => crate::tl!("Spherical"),
        "HEMISPHERICAL" => crate::tl!("Hemispherical"),
        _ => crate::tl!("Linear"),
    }
}

fn origin_label(mode: &str) -> &'static str {
    match mode {
        "bottomRight" => crate::tl!("Bottom right"),
        "topRight" => crate::tl!("Top right"),
        "topLeft" => crate::tl!("Top left"),
        "center" => crate::tl!("Center"),
        _ => crate::tl!("Bottom left"),
    }
}

fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// The Hatch and Gradient / Hatch Edit window (`app.ui.dialog == "hatch"`).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let here = app.session.state().ok().map(|s| (s.uid, s.edit_space()));
    // Opened by name (control channel) with no state: create mode from the header.
    if app.hatch_dlg.is_none() {
        open_create(app, false);
    }
    // No drawing, or another drawing or layout than the one the dialog was opened on: close.
    let Some(mut st) = app.hatch_dlg.take().filter(|s| here.as_ref() == Some(&(s.uid, s.space.clone()))) else {
        *open = false;
        return;
    };
    let title = if st.edit.is_empty() { crate::tl!("Hatch and Gradient") } else { crate::tl!("Hatch Edit") };
    // Esc cancels, as the Cancel button does.
    let mut action = Action::None;
    let ready = std::cell::Cell::new(false);
    let mut picked = None;
    let dialog = Dialog::new(title.to_string()).opened(Bind::bound(open)).footer(|ui, _| {
        Row::new().fill_width().show(ui, |ui, _| {
            if Button::new(crate::tl!("OK")).enabled(ready.get()).show(ui).clicked() {
                picked = Some(Action::Ok);
            }
            if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                picked = Some(Action::Cancel);
            }
        });
    });
    let window = crate::dialogs::tool(ctx, egui::Id::unique("hatch_dialog"), dialog, |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(340.0);
                fill_ui(ui, &mut st.fill, &st.choices, (&mut st.saved_source, &mut st.pattern_from), &mut action);
                if st.edit.is_empty() && !st.fill.gradient {
                    custom_pattern_ui(ui, &mut st.custom, &mut st.capture_tile, &mut action);
                }
            });
            // Space, not a vertical separator: a separator takes the height available, and the
            // window grew by it every frame until the buttons left the screen.
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(230.0);
                options_ui(ui, &mut st, &mut action);
            });
        });
        if let Some(e) = &st.error {
            Text::new(e.to_string()).tone(Tone::Warn).show(ui);
        }
        let valid = st.fill.gradient || st.custom.as_ref().is_none_or(|draft| draft.encode().is_some());
        ready.set(valid && (!st.edit.is_empty() || !(st.points.is_empty() && st.handles.is_empty())));
        // OK is greyed until there is something to fill: say what is missing (#3512).
        if st.edit.is_empty() && st.points.is_empty() && st.handles.is_empty() {
            // The buttons are named as they are labelled, in the interface language.
            let hint = Text::new(crate::tf!(
                "Add a boundary to enable OK: use {pick} or {select}.",
                pick = crate::tl!("Add: Pick points"),
                select = crate::tl!("Add: Select objects"),
            ))
            .show(ui);
            ui.ctx().accesskit_node_builder(hint.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
    });
    let action = picked.unwrap_or(if window.escaped { Action::Cancel } else { action });
    app.hatch_dlg = Some(st);
    match action {
        Action::Ok => {
            if ok(app) {
                *open = false;
            }
        }
        Action::Cancel => {
            app.hatch_dlg = None;
            *open = false;
        }
        Action::SavePattern => save_pattern(app),
        Action::Pick(mode) => start_pick(app, mode),
        Action::Inherit => start_inherit(app),
        Action::None => {
            if !*open {
                app.hatch_dlg = None;
            }
        }
    }
}

fn custom_pattern_ui(ui: &mut egui::Ui, custom: &mut Option<CustomPattern>, capture_tile: &mut bool, action: &mut Action) {
    let mut enabled = custom.is_some();
    if Checkbox::new(Bind::bound(&mut enabled)).label(crate::tl!("Create a custom hatch pattern")).show(ui).response.changed() {
        *custom = enabled.then(CustomPattern::default);
    }
    let Some(draft) = custom else { return };
    if Button::new(crate::tl!("Capture square tile from drawing"))
        .show(ui)
        .response
        .on_hover_text(crate::tl!("Pick two opposite corners to define the repeating tile"))
        .clicked()
    {
        // The two corners become the horizontal and vertical repeat steps.
        // The normal boundary picker remains available separately.
        *capture_tile = true;
        *action = Action::Pick(PickMode::TileRect);
    }
    let name = Text::new(crate::tl!("Pattern name")).show(ui);
    TextField::new(crate::tl!("Pattern name"), Bind::bound(&mut draft.name)).limit(31).show(ui).response.labelled_by(name.id);
    Text::new(crate::tl!("Use spaces between dashes: positive draws, negative skips, zero marks a dot.")).show(ui);
    let mut remove = None;
    egui::ScrollArea::vertical().id_salt("custom-hatch-families").max_height(125.0).show(ui, |ui| {
        for (index, family) in draft.families.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let angle = Text::new(crate::tl!("Angle")).show(ui);
                    NumberField::named(crate::tl!("Angle"), Bind::bound(&mut family.angle))
                        .step_keeps_decimals()
                        .max_decimals(9)
                        .unit("°")
                        .sizing(Sizing::Content)
                        .fit(NumberFit::Value)
                        .show(ui)
                        .edit
                        .response
                        .labelled_by(angle.id);
                    let spacing = Text::new(crate::tl!("Spacing")).show(ui);
                    NumberField::named(crate::tl!("Spacing"), Bind::bound(&mut family.spacing))
                        .step_keeps_decimals()
                        .max_decimals(9)
                        .range(0.0001..=1e6)
                        .sizing(Sizing::Content)
                        .fit(NumberFit::Value)
                        .show(ui)
                        .edit
                        .response
                        .labelled_by(spacing.id);
                    let dashes = Text::new(crate::tl!("Dashes")).show(ui);
                    TextField::new(crate::tl!("Dashes"), Bind::bound(&mut family.dashes))
                        .limit(120)
                        .width_chars(7)
                        .show(ui)
                        .response
                        .labelled_by(dashes.id);
                    if Button::new("×").size(craft::theme::ControlSize::Sm).show(ui).response.on_hover_text(crate::tl!("Remove")).clicked() {
                        remove = Some(index);
                    }
                })
            });
        }
    });
    if let Some(index) = remove
        && draft.families.len() > 1
    {
        draft.families.remove(index);
    }
    if Button::new(crate::tl!("Add line family")).enabled(draft.families.len() < 16).show(ui).clicked() {
        draft.families.push(PatternFamily::default());
    }
    let valid = draft.encode().is_some();
    if Button::new(crate::tl!("Save pattern")).enabled(valid).show(ui).clicked() {
        *action = Action::SavePattern;
    }
    if !valid {
        Text::new(crate::tl!("Check the pattern name, spacing and dash values.")).tone(Tone::Warn).show(ui);
    }
}

/// Pattern/gradient fill selector and its controls; an origin pick is reported through `action`.
fn fill_ui(
    ui: &mut egui::Ui,
    f: &mut Fill,
    choices: &[cadcraft_engine::PatternChoice],
    (saved_source, pattern_from): (&mut Option<String>, &mut Option<(Handle, Vec<PatternLine>)>),
    action: &mut Action,
) {
    f.gradient = crate::dialogs::page_tabs(ui, crate::tl!("Hatch"), usize::from(f.gradient), [crate::tl!("Pattern"), crate::tl!("Gradient")]) == 1;
    crate::dialogs::rule(ui);
    if f.gradient {
        egui::Grid::new("hatch_gradient").num_columns(2).min_col_width(48.0).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            Text::new(crate::tl!("Color 1")).show(ui);
            if let Some(c) = crate::layers::color_button(ui, egui::Id::unique("hatch_color1"), f.color1, false, 160.0) {
                f.color1 = c;
            }
            ui.end_row();
            Text::new(crate::tl!("Color 2")).show(ui);
            if let Some(c) = crate::layers::color_button(ui, egui::Id::unique("hatch_color2"), f.color2, false, 160.0) {
                f.color2 = c;
            }
            ui.end_row();
            Text::new(crate::tl!("Shape")).show(ui);
            let choices = SHAPES.map(|k| Entry::new(k.to_string(), shape_label(k)));
            crate::framework::select(crate::tl!("Shape"), Bind::bound(&mut f.shape), &choices).show(ui);
            ui.end_row();
            Text::new("").show(ui);
            Checkbox::new(Bind::bound(&mut f.inverted)).label(crate::tl!("Inverted")).show(ui);
            ui.end_row();
            Text::new("").show(ui);
            Checkbox::new(Bind::bound(&mut f.centered)).label(crate::tl!("Centered")).show(ui);
            ui.end_row();
            Text::new(crate::tl!("Angle")).show(ui);
            NumberField::named(crate::tl!("Angle"), Bind::bound(&mut f.angle))
                .step_keeps_decimals()
                .max_decimals(9)
                .range(-360.0..=360.0)
                .unit("°")
                .sizing(Sizing::Content)
                .fit(NumberFit::Value)
                .show(ui);
            ui.end_row();
        });
    } else {
        if let Some(name) = crate::palettes::patterns::manager(ui, &f.pattern, choices) {
            *saved_source = None;
            *pattern_from = None;
            f.pattern = name;
        }
        egui::Grid::new("hatch_pattern").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            Text::new(crate::tl!("Angle")).show(ui);
            NumberField::named(crate::tl!("Angle"), Bind::bound(&mut f.angle))
                .step_keeps_decimals()
                .max_decimals(9)
                .range(-360.0..=360.0)
                .unit("°")
                .sizing(Sizing::Content)
                .fit(NumberFit::Value)
                .show(ui);
            ui.end_row();
            Text::new(crate::tl!("Scale")).show(ui);
            NumberField::named(crate::tl!("Scale"), Bind::bound(&mut f.scale))
                .step_keeps_decimals()
                .max_decimals(9)
                .step(0.05)
                .range(0.0001..=1e6)
                .sizing(Sizing::Content)
                .fit(NumberFit::Value)
                .show(ui);
            ui.end_row();
        });
    }
    crate::dialogs::rule(ui);
    Text::new(crate::tl!("Hatch origin")).role(TypeRole::BodyStrong).show(ui);
    RadioGroup::new(crate::tl!("Hatch origin"), Bind::bound(&mut f.specified)).show(ui, |ui, _| {
        Radio::new(false).label(crate::tl!("Use current origin")).show(ui);
        Radio::new(true).label(crate::tl!("Specified origin")).show(ui);
    });
    ui.add_enabled_ui(f.specified, |ui| {
        if Button::new(crate::tl!("Click to set new origin")).show(ui).clicked() {
            *action = Action::Pick(PickMode::Origin);
        }
        if let Some([x, y]) = f.origin {
            Text::new(crate::tf!("Origin: {x}, {y}", x = num(x), y = num(y))).show(ui);
        }
        let mut extents = f.origin.is_none();
        if Checkbox::new(Bind::bound(&mut extents))
            .label(crate::tl!("Default to boundary extents"))
            .enabled(f.origin.is_some())
            .show(ui)
            .response
            .changed()
            && extents
        {
            f.origin = None;
        }
        ui.add_enabled_ui(f.origin.is_none(), |ui| {
            let choices = ORIGIN_MODES.map(|k| Entry::new(k.to_string(), origin_label(k)));
            crate::framework::select(crate::tl!("Origin"), Bind::bound(&mut f.origin_mode), &choices).show(ui);
        });
    });
}

fn options_ui(ui: &mut egui::Ui, st: &mut HatchDlgState, action: &mut Action) {
    if st.edit.is_empty() || st.edit.len() == 1 {
        Text::new(crate::tl!("Boundaries")).role(TypeRole::BodyStrong).show(ui);
        if Button::new(crate::tl!("Add: Pick points")).show(ui).clicked() {
            *action = Action::Pick(PickMode::Points);
        }
        if Button::new(crate::tl!("Add: Select objects")).show(ui).clicked() {
            *action = Action::Pick(PickMode::Objects);
        }
        Row::new().show(ui, |ui, _| {
            Text::new(crate::tf!("Boundaries picked: {n}", n = st.points.len() + st.handles.len())).show(ui);
            let any = !(st.points.is_empty() && st.handles.is_empty());
            if Button::new(crate::tl!("Clear")).enabled(any).show(ui).clicked() {
                st.points.clear();
                st.handles.clear();
                st.object_loops.clear();
                st.error = None;
            }
        });
        if !st.edit.is_empty() {
            egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                for (i, outer) in st.loop_outer.iter().enumerate() {
                    let mut remove = st.remove_loops.contains(&i);
                    let label = format!("{} {} ({})", crate::tl!("Boundary"), i + 1, if *outer { crate::tl!("Outer") } else { crate::tl!("Island") });
                    if Checkbox::new(Bind::bound(&mut remove)).label(label.to_string()).show(ui).response.changed() {
                        if remove {
                            st.remove_loops.push(i);
                        } else {
                            st.remove_loops.retain(|n| *n != i);
                        }
                    }
                }
            });
            Text::new(crate::tl!("Select boundaries to remove")).show(ui);
        }
        crate::dialogs::rule(ui);
    }
    Text::new(crate::tl!("Options")).role(TypeRole::BodyStrong).show(ui);
    Checkbox::new(Bind::bound(&mut st.fill.associative)).label(crate::tl!("Associative")).show(ui);
    if st.edit.is_empty() {
        Checkbox::new(Bind::bound(&mut st.separate)).label(crate::tl!("Create separate hatches")).show(ui);
    }
    Text::new(crate::tl!("Island detection")).show(ui);
    RadioGroup::new(crate::tl!("Island detection"), Bind::bound(&mut st.fill.style)).show(ui, |ui, _| {
        Radio::new(0_u8).label(crate::tl!("Normal")).show(ui);
        Radio::new(1_u8).label(crate::tl!("Outer")).show(ui);
        Radio::new(2_u8).label(crate::tl!("Ignore")).show(ui);
    });
    crate::dialogs::rule(ui);
    if Button::new(crate::tl!("Inherit Properties"))
        .show(ui)
        .response
        .on_hover_text(crate::tl!("Pick a hatch to copy its pattern or gradient, scale, angle and island detection"))
        .clicked()
    {
        *action = Action::Inherit;
    }
}

#[cfg(test)]
mod tests;
