//! QLEADER at the command line, as AutoCAD 2024 runs it with its default settings (accoreconsole,
//! synthetic drawings): up to three points, a text width, then lines of text.
//!
//! The leader is LEADER's, with an arrow and a hook line DIMASZ long when its last segment is more
//! than 15° off horizontal and text follows. The multiline text sits DIMGAP past the leader's end,
//! as wide as the width given: with the middle of its first line level with the end when the
//! leader runs right, and of its last line when it runs left, whatever DIMTAD. Enter at the first
//! line of text leaves the leader without text.
//!
//! Settings (typed, or Enter at the first prompt) opens the Leader Settings dialog, whose tabs
//! Autodesk describes at
//! <https://help.autodesk.com/view/ACD/2024/ENU/?guid=GUID-3351DB2D-FDD5-42AD-981F-782862C524BD>:
//! the annotation (multiline text, a copy of a text, a feature control frame, a block or none,
//! the text's width prompt and justification, and reuse), the leader (straight or spline, its
//! arrowhead, how many points, and the first and second segments' angles) and where the text
//! meets it. The settings ([`crate::QLeaderSettings`]) last for the session; the dialog is the
//! UI's, `qleader.settings` is their JSON form.

use serde_json::{Map, Value, json};

use super::leader::{Annotation, BlockAsk, QuickPlace, add_leader_with, copy_pick, copy_prompt};
use super::{Accept, Input, Interactive, Prompt, Result, Session, Step, Vec2, bad, points_param, str_param};
use crate::cmd::size_param;
use crate::cmd::tolerance::ToleranceM;
use crate::{Origin, QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderReused, QLeaderSettings};

/// The most leader points Number of Points takes, as MLEADER's Maximum points.
pub(super) const MAX_POINTS: usize = 64;

#[derive(Default)]
enum Ask {
    #[default]
    Points,
    /// The Leader Settings dialog is open ([`Interactive::settings_dialog`]).
    Settings,
    Width,
    FirstLine,
    NextLine,
    Copy,
    Tolerance(Box<ToleranceM>),
    Block(BlockAsk),
}

#[derive(Default)]
pub(super) struct QLeaderM {
    ask: Ask,
    pts: Vec<Vec2>,
    width: f64,
    lines: Vec<String>,
    /// A person started the command: only then does Settings open the dialog.
    person: bool,
    /// The block kept for reuse isn't in this drawing: the block asked for in its place replaces
    /// it once drawn (a cancelled QLEADER keeps it, for the drawings that have it).
    replace_kept: bool,
}

impl QLeaderM {
    pub fn new(s: &Session) -> Self {
        QLeaderM { person: s.command_origin() == Origin::Person, ..QLeaderM::default() }
    }

    /// The points are in: ask for the annotation the settings name, or reuse the one kept.
    fn annotate(&mut self, s: &mut Session) -> Result<Step> {
        // A kept block this drawing lacks (the settings outlive the drawing, or it was purged):
        // said and asked for again, the leader's points kept; the answer replaces it once drawn.
        let missing = match (s.last_used.qleader.reuse, &s.last_used.qleader.reused) {
            (QLeaderReuse::Current, Some(QLeaderReused::Block { name, .. })) if s.doc()?.block(name).is_none() => Some(name.clone()),
            _ => None,
        };
        if let Some(name) = missing {
            s.echo(format!("Block \"{name}\" not found; enter the block to reuse."));
            self.replace_kept = true;
            self.ask = Ask::Block(BlockAsk::default());
            return Ok(Step::Continue);
        }
        let q = &s.last_used.qleader;
        if let (QLeaderReuse::Current, Some(kept)) = (q.reuse, q.reused.clone()) {
            let end = self.pts.last().copied().unwrap_or_default();
            let ann = match kept {
                QLeaderReused::MText { lines, width } => Annotation::Quick { lines, width, place: QuickPlace::of(q) },
                QLeaderReused::Copy(m) => Annotation::Copy(m),
                QLeaderReused::Tolerance(t) => Annotation::Tolerance(t),
                QLeaderReused::Block { name, offset, scale, rotation } => Annotation::Block { name, at: end + offset, scale, rotation },
            };
            return self.finish(s, ann);
        }
        match q.annotation {
            QLeaderAnnotation::MText if q.prompt_width => self.ask = Ask::Width,
            QLeaderAnnotation::MText => {
                self.width = 0.0;
                self.ask = Ask::FirstLine;
            }
            QLeaderAnnotation::Copy => self.ask = Ask::Copy,
            QLeaderAnnotation::Tolerance => self.ask = Ask::Tolerance(Box::new(ToleranceM::embedded(s))),
            QLeaderAnnotation::Block => self.ask = Ask::Block(BlockAsk::default()),
            QLeaderAnnotation::None => return self.finish(s, Annotation::None),
        }
        Ok(Step::Continue)
    }

    /// Draw the leader and `ann`, keeping `ann` when Reuse Next (or Reuse Current with nothing kept
    /// yet) asks for it and it is of the type the settings ask for. The points stay until the
    /// leader is drawn: a failed insert can be answered again.
    fn finish(&mut self, s: &mut Session, ann: Annotation) -> Result<Step> {
        let pts = self.pts.clone();
        let end = pts.last().copied().unwrap_or_default();
        let q = &mut s.last_used.qleader;
        // The type may have changed while it was asked (automation sets the settings meanwhile).
        let asked = matches!(
            (&ann, q.annotation),
            (Annotation::Quick { .. }, QLeaderAnnotation::MText)
                | (Annotation::Copy(_), QLeaderAnnotation::Copy)
                | (Annotation::Tolerance(_), QLeaderAnnotation::Tolerance)
                | (Annotation::Block { .. }, QLeaderAnnotation::Block)
        );
        let keep = asked && (q.reuse == QLeaderReuse::Next || (q.reuse == QLeaderReuse::Current && (q.reused.is_none() || self.replace_kept)));
        let kept = match &ann {
            Annotation::Quick { lines, width, .. } => Some(QLeaderReused::MText { lines: lines.clone(), width: *width }),
            Annotation::Copy(m) => Some(QLeaderReused::Copy(m.clone())),
            Annotation::Tolerance(t) => Some(QLeaderReused::Tolerance(t.clone())),
            Annotation::Block { name, at, scale, rotation } => {
                Some(QLeaderReused::Block { name: name.clone(), offset: *at - end, scale: *scale, rotation: *rotation })
            }
            Annotation::Text(_) | Annotation::None => None,
        };
        let (spline, head) = (q.spline, q.arrowhead.clone());
        add_leader_with(s, &pts, spline, head.as_deref(), ann)?;
        self.pts.clear();
        // Kept only once drawn: a block that can't be inserted keeps nothing.
        if let (true, Some(k)) = (keep, kept) {
            let q = &mut s.last_used.qleader;
            q.reused = Some(k);
            q.reuse = QLeaderReuse::Current;
        }
        Ok(Step::Done)
    }
}

/// `p` with the angle constraint of the segment it ends applied, as MLEADER applies its own: the
/// segment keeps its length and turns to the nearest multiple of the constraint.
fn constrained(pts: &[Vec2], angles: [f64; 2], p: Vec2) -> Vec2 {
    let (Some(&prev), Some(&inc)) = (pts.last(), angles.get(pts.len().wrapping_sub(1))) else { return p };
    let len = prev.dist(p);
    if inc <= 1e-9 || !inc.is_finite() || len <= 1e-12 {
        return p;
    }
    Vec2::polar(prev, len, ((p - prev).angle() / inc).round() * inc)
}

/// Make `p`, the point a command took in place of the one given (an angle constraint turned it),
/// LASTPOINT, and the segment from `base` to it the last segment.
pub(super) fn note_point(s: &mut Session, base: Option<Vec2>, p: Vec2) {
    s.last_point = p;
    // With the Z it was given (a typed `x,y,z`), as LASTPOINT keeps it.
    s.last_point_z = (p, s.point_z());
    if let Some(b) = base.filter(|b| b.dist(p) > 1e-12) {
        s.last_segment = Some((b, p));
    }
}

impl Interactive for QLeaderM {
    fn name(&self) -> &'static str {
        "QLEADER"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let last = self.pts.last().copied();
        match &self.ask {
            Ask::Points | Ask::Settings if self.pts.is_empty() => {
                Prompt::new("Specify first leader point,", Accept::POINT).kw(&["Settings"]).default("Settings")
            }
            Ask::Points | Ask::Settings => Prompt::new("Specify next point", Accept::POINT).base_opt(last),
            // The width isn't remembered: AutoCAD 2024 offers 0 again after a width of 20.
            Ask::Width => Prompt::new("Specify text width", Accept::POINT_OR_NUMBER).distance().default("0").base_opt(last),
            Ask::FirstLine => Prompt::new("Enter first line of annotation text", Accept::TEXT).default("Mtext"),
            Ask::NextLine => Prompt::new("Enter next line of annotation text", Accept::TEXT),
            Ask::Copy => copy_prompt(),
            Ask::Tolerance(t) => t.prompt(s),
            Ask::Block(b) => b.prompt(),
        }
    }
    fn settings_dialog(&self) -> Option<&'static str> {
        matches!(self.ask, Ask::Settings).then_some("qleader")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match &mut self.ask {
            // The dialog closes on Enter (its OK or Cancel) or a keyword; a point clicked or typed
            // meanwhile is the first point.
            Ask::Settings => match i {
                Input::Point(_) => {
                    self.ask = Ask::Points;
                    return self.input(s, i);
                }
                Input::Enter | Input::Keyword(_) => self.ask = Ask::Points,
                _ => {}
            },
            Ask::Points => match i {
                Input::Point(p) => {
                    let (angles, most) = (s.last_used.qleader.angles, s.last_used.qleader.max_points);
                    let p = constrained(&self.pts, angles, p);
                    // LASTPOINT is where the point went, the base of a relative next one.
                    note_point(s, self.pts.last().copied(), p);
                    self.pts.push(p);
                    if most.is_some_and(|n| self.pts.len() >= n) {
                        return self.annotate(s);
                    }
                }
                Input::Enter | Input::Keyword(_) if self.pts.is_empty() => {
                    if self.person {
                        self.ask = Ask::Settings;
                    } else {
                        // A script or LISP routine has nobody to answer a dialog.
                        s.refuse("The Leader Settings dialog can't be answered by a script; the qleader.settings command sets QLEADER's settings.");
                    }
                }
                // Enter after one point: no leader.
                Input::Enter if self.pts.len() < 2 => return Ok(Step::Done),
                Input::Enter => return self.annotate(s),
                _ => {}
            },
            Ask::Width => {
                // A point gives the width as its distance from the leader's end; a negative
                // width is none.
                let width = match i {
                    Input::Point(p) => self.pts.last().map(|e| e.dist(p)),
                    Input::Text(t) => crate::units::parse_distance(&t),
                    Input::Enter => Some(0.0),
                    _ => return Ok(Step::Continue),
                };
                let finite = width.filter(|w| w.is_finite());
                self.width = finite.ok_or_else(|| crate::EngineError::Other("Requires numeric distance or two points.".into()))?.max(0.0);
                self.ask = Ask::FirstLine;
            }
            // Only typed text and Enter: a click in the drawing is no line of text, as at TEXT's.
            Ask::FirstLine | Ask::NextLine => match i {
                Input::Text(t) if !t.is_empty() => {
                    self.lines.push(t);
                    self.ask = Ask::NextLine;
                }
                Input::Text(_) | Input::Enter => {
                    let lines = std::mem::take(&mut self.lines);
                    let ann = if lines.is_empty() {
                        Annotation::None
                    } else {
                        Annotation::Quick { lines, width: self.width, place: QuickPlace::of(&s.last_used.qleader) }
                    };
                    return self.finish(s, ann);
                }
                _ => {}
            },
            Ask::Copy => {
                if let Some(m) = copy_pick(s, &i)? {
                    return self.finish(s, Annotation::Copy(m));
                }
            }
            Ask::Tolerance(t) => match t.input(s, i)? {
                Step::Done => {
                    let text = t.frame_text();
                    return self.finish(s, Annotation::Tolerance(text));
                }
                // An empty frame (said by TOLERANCE's prompts): the leader alone, as Enter at the
                // first line of text leaves it.
                Step::Cancel => return self.finish(s, Annotation::None),
                _ => {}
            },
            Ask::Block(b) => {
                if let Some(a) = b.input(s, i)? {
                    return self.finish(s, a);
                }
            }
        }
        Ok(Step::Continue)
    }
}

/// QLEADER's JSON form: a leader through `points` (2 up to Number of Points, or any number from 2
/// with No Limit), with `text` (one line per line of it) as wide as `width`, placed as the command
/// line places them with the session's settings: straight or spline, the arrowhead, and where the
/// text meets the leader. The points are taken as given, without the angle constraints. The
/// handles of the leader and its text.
pub(super) fn run_qleader(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("points").is_none_or(Value::is_null) {
        return Err(bad("qleader", "`points` is required"));
    }
    let pts = points_param(p, "points").ok_or_else(|| bad("qleader", "`points` must be a list of [x, y] points"))?;
    let q = s.last_used.qleader.clone();
    let most = q.max_points.unwrap_or(usize::MAX);
    if pts.len() < 2 || pts.len() > most {
        return Err(bad(
            "qleader",
            match q.max_points {
                Some(n) => format!("`points` takes 2 to {n} points (Number of Points in QLEADER's settings)"),
                None => "`points` takes 2 points or more".into(),
            },
        ));
    }
    let width = size_param("qleader", p, "width", true)?.unwrap_or(0.0);
    if p.get("text").is_some_and(|t| !t.is_null() && !t.is_string()) {
        return Err(bad("qleader", "`text` must be a string"));
    }
    // Empty lines at the end are dropped, as the command line ends at one: a left-running leader
    // would otherwise sit level with a blank last line. Text with nothing left is no text.
    let mut lines: Vec<String> = str_param(p, "text").map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let ann = if lines.is_empty() { Annotation::None } else { Annotation::Quick { lines, width, place: QuickPlace::of(&q) } };
    let hs = add_leader_with(s, &pts, q.spline, q.arrowhead.as_deref(), ann)?;
    Ok(json!({ "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

/// The keys `qleader.settings` takes.
const KEYS: &[&str] = &[
    "annotation",
    "promptWidth",
    "leftJustify",
    "reuse",
    "leader",
    "arrowhead",
    "maxPoints",
    "firstAngle",
    "secondAngle",
    "attachLeft",
    "attachRight",
    "underline",
    "reused",
];

const ANNOTATIONS: &[(&str, QLeaderAnnotation)] = &[
    ("mtext", QLeaderAnnotation::MText),
    ("copy", QLeaderAnnotation::Copy),
    ("tolerance", QLeaderAnnotation::Tolerance),
    ("block", QLeaderAnnotation::Block),
    ("none", QLeaderAnnotation::None),
];

const REUSES: &[(&str, QLeaderReuse)] = &[("none", QLeaderReuse::None), ("next", QLeaderReuse::Next), ("current", QLeaderReuse::Current)];

const ATTACHMENTS: &[(&str, QLeaderAttach)] = &[
    ("topOfTopLine", QLeaderAttach::TopOfTopLine),
    ("middleOfTopLine", QLeaderAttach::MiddleOfTopLine),
    ("middleOfText", QLeaderAttach::MiddleOfText),
    ("middleOfBottomLine", QLeaderAttach::MiddleOfBottomLine),
    ("bottomOfBottomLine", QLeaderAttach::BottomOfBottomLine),
];

fn name_of<T: PartialEq + Copy>(list: &[(&'static str, T)], v: T) -> &'static str {
    list.iter().find(|(_, x)| *x == v).map_or("", |(n, _)| n)
}

/// One of `list`'s names at `key`, matched exactly.
fn choice<T: Copy>(p: &Map<String, Value>, key: &str, list: &[(&str, T)]) -> Result<Option<T>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let names = || list.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let found = v.as_str().and_then(|t| list.iter().find(|(n, _)| *n == t));
    found.map(|(_, x)| Some(*x)).ok_or_else(|| bad("qleader.settings", format!("`{key}` must be one of {}", names())))
}

fn flag(p: &Map<String, Value>, key: &str) -> Result<Option<bool>> {
    p.get(key).map(|v| v.as_bool().ok_or_else(|| bad("qleader.settings", format!("`{key}` must be true or false")))).transpose()
}

/// An angle constraint in degrees, 0 (any angle) to 360.
fn angle(p: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    match v.as_f64() {
        Some(a) if (0.0..=360.0).contains(&a) => Ok(Some(a.to_radians())),
        _ => Err(bad("qleader.settings", format!("`{key}` must be an angle in degrees from 0 (any angle) to 360"))),
    }
}

/// The settings as `qleader.settings` takes them, and whether an annotation is kept for reuse.
fn settings_json(q: &QLeaderSettings) -> Value {
    let degrees = |a: f64| (a.to_degrees() * 1e9).round() / 1e9;
    json!({
        "annotation": name_of(ANNOTATIONS, q.annotation),
        "promptWidth": q.prompt_width,
        "leftJustify": q.left_justify,
        "reuse": name_of(REUSES, q.reuse),
        "leader": if q.spline { "spline" } else { "straight" },
        "arrowhead": q.arrowhead,
        "maxPoints": q.max_points.map_or(json!("noLimit"), |n| json!(n)),
        "firstAngle": degrees(q.angles[0]),
        "secondAngle": degrees(q.angles[1]),
        "attachLeft": name_of(ATTACHMENTS, q.attach_left),
        "attachRight": name_of(ATTACHMENTS, q.attach_right),
        "underline": q.underline,
        "reused": q.reused.is_some(),
    })
}

/// `qleader.settings`: change QLEADER's settings (any of [`KEYS`]; nothing changes unless every
/// one given is valid) and return them all. `arrowhead` is null for the dimension style's leader
/// arrowhead, an arrowhead name (`"_NONE"` for none) or a block in the drawing; `maxPoints` is
/// 2 to 64 or `"noLimit"`; the angles are degrees, 0 for any angle. Reuse None or Next, another
/// annotation type, or `reused` false forgets the annotation kept for reuse.
pub(super) fn run_qleader_settings(s: &mut Session, p: &Value) -> Result<Value> {
    let empty = Map::new();
    let p = match p {
        Value::Object(m) => m,
        Value::Null => &empty,
        _ => return Err(bad("qleader.settings", "the parameters must be an object")),
    };
    if let Some(k) = p.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(bad("qleader.settings", format!("unknown key `{k}`; the keys are {}", KEYS.join(", "))));
    }
    let mut q = s.last_used.qleader.clone();
    if let Some(a) = choice(p, "annotation", ANNOTATIONS)? {
        // An annotation kept for reuse is of the type it was made as: another type forgets it.
        if a != q.annotation {
            q.reused = None;
        }
        q.annotation = a;
    }
    if let Some(r) = choice(p, "reuse", REUSES)? {
        if r != QLeaderReuse::Current {
            q.reused = None;
        }
        q.reuse = r;
    }
    if let Some(spline) = choice(p, "leader", &[("straight", false), ("spline", true)])? {
        q.spline = spline;
    }
    if let Some(v) = p.get("arrowhead") {
        q.arrowhead = match v {
            Value::Null => None,
            Value::String(name) => {
                let known = crate::properties::ARROWHEADS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, _)| n.to_string());
                let block = s.doc().ok().and_then(|d| d.block(name)).filter(|b| !b.anonymous).map(|b| b.name.clone());
                Some(
                    known
                        .or(block)
                        .ok_or_else(|| bad("qleader.settings", format!("`arrowhead` `{name}` is neither an arrowhead nor a block in the drawing")))?,
                )
            }
            _ => return Err(bad("qleader.settings", "`arrowhead` must be an arrowhead or block name, or null for the dimension style's")),
        };
    }
    if let Some(v) = p.get("maxPoints") {
        let n = v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| (2..=MAX_POINTS).contains(n));
        q.max_points = match (v.as_str(), n) {
            (Some("noLimit"), _) => None,
            (_, Some(n)) => Some(n),
            _ => return Err(bad("qleader.settings", format!("`maxPoints` must be 2 to {MAX_POINTS} or \"noLimit\""))),
        };
    }
    if let Some(a) = angle(p, "firstAngle")? {
        q.angles[0] = a;
    }
    if let Some(a) = angle(p, "secondAngle")? {
        q.angles[1] = a;
    }
    if let Some(a) = choice(p, "attachLeft", ATTACHMENTS)? {
        q.attach_left = a;
    }
    if let Some(a) = choice(p, "attachRight", ATTACHMENTS)? {
        q.attach_right = a;
    }
    // What the command returns goes back in: `reused` true keeps what is kept, false forgets it.
    if !flag(p, "reused")?.unwrap_or(true) {
        q.reused = None;
    }
    for (key, field) in [("promptWidth", &mut q.prompt_width), ("leftJustify", &mut q.left_justify), ("underline", &mut q.underline)] {
        if let Some(b) = flag(p, key)? {
            *field = b;
        }
    }
    s.last_used.qleader = q;
    Ok(settings_json(&s.last_used.qleader))
}
