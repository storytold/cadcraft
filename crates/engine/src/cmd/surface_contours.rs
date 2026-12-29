//! SURFACECONTOURS: contour polylines of a surface drawn as polyface meshes or 3D faces.

use std::collections::HashMap;

use cadcraft_color::Color;
use cadcraft_doc::{EntityKind, Face3d, HAlign, Handle, LwPolyline, VAlign};
use cadcraft_geom::contour::{Contour, contours};
use cadcraft_geom::{PolyVertex, Vec3};
use serde_json::{Value, json};

use super::draw::{make_text, styled_width};
use super::machines::{SelOutcome, SelectPhase, number};
use super::{CommandSpec, bad, f64_req, size_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const ID: &str = "surfacecontours";
const MINOR: &str = "CONTOUR-MINOR";
const MAJOR: &str = "CONTOUR-MAJOR";
/// Every how many levels a contour is a major one, unless given.
const MAJOR_EVERY: u64 = 5;
/// Most contour lines one run draws.
const MAX_LINES: usize = 200_000;
/// A contour shorter than this many times its label is left without one, so that labels don't pile
/// up where the surface has many small loops.
const LABEL_ROOM: f64 = 3.0;
const NOT_A_SURFACE: &str = "select polyface meshes or 3D faces";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new(ID, "Contours from Surface", run)
            .menu(&["Draw", "Contours from Surface"])
            .params(
                "{handles? (default the selection; polyface meshes and 3D faces, taken together as one surface), interval, \
                 majorEvery? (5: every fifth level is a major contour), labelHeight? (writes the elevation on the major contours long enough for it)} \
                 → {contours, levels, labels, ignored}. Lines go on the layers CONTOUR-MINOR and CONTOUR-MAJOR, at their elevation",
            )
            .interactive(|_| Ok(Box::new(ContoursM::default()))),
    ]
}

/// The triangles of the selected faces. Faces drawn one by one share a vertex where their corners
/// are at the same point, so a contour runs on from one to the next.
#[derive(Default)]
struct Surface {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    index: HashMap<[u64; 3], u32>,
}

impl Surface {
    fn vertex(&mut self, v: Vec3) -> u32 {
        // Adding 0.0 makes -0.0 and 0.0 the same point.
        let key = [v.x, v.y, v.z].map(|c| (c + 0.0).to_bits());
        *self.index.entry(key).or_insert_with(|| {
            self.vertices.push(v);
            u32::try_from(self.vertices.len() - 1).unwrap_or(u32::MAX)
        })
    }
    fn add(&mut self, f: &Face3d) {
        let [a, b, c, d] = f.corners.map(|v| self.vertex(v));
        self.triangles.push([a, b, c]);
        if d != c && d != a {
            self.triangles.push([a, c, d]);
        }
    }
}

/// `level` with the decimals the interval has, or for one like 1/3, whose digits fill an `f64`, the
/// first few that tell levels apart.
fn elevation_text(level: f64, interval: f64) -> String {
    let shown = interval.to_string();
    let decimals = shown.split_once('.').map_or("", |(_, d)| d);
    let zeros = if interval < 1.0 { decimals.len() - decimals.trim_start_matches('0').len() } else { 0 };
    let digits = shown.trim_start_matches(['0', '.']).chars().filter(char::is_ascii_digit).count();
    let ends = digits <= f64::DIGITS as usize;
    format!("{level:.*}", if ends { decimals.len() } else { decimals.len().min(zeros + 6) })
}

/// Adds `kind` on `layer` in that layer's colour, whatever the current colour is.
fn add_by_layer(s: &mut Session, kind: EntityKind, layer: &str) -> Result<()> {
    let h = s.add_entity_on(kind, Some(layer))?;
    s.doc_mut()?.modify_entity(h, |e| e.common.color = Color::ByLayer)?;
    Ok(())
}

/// The elevation of a major contour, along the middle of its line and never upside down. `None`
/// when the line is too short for it.
fn label(s: &Session, c: &Contour, height: f64, interval: f64) -> Option<EntityKind> {
    let i = (c.points.len() / 2).checked_sub(1)?;
    let (a, b) = (*c.points.get(i)?, *c.points.get(i + 1)?);
    let (a, b) = if (b.x, b.y) < (a.x, a.y) { (b, a) } else { (a, b) };
    let style = s.try_doc()?.header.str("TEXTSTYLE", "Standard");
    let text = elevation_text(c.level, interval);
    let made = make_text(s, &style, a.lerp(b, 0.5), &text, height, a.angle_to(b), (HAlign::Center, VAlign::Middle));
    let EntityKind::Text(t) = &made else { return None };
    let width = styled_width(s.try_doc()?.text_style(&style), &text, height, t.width_factor, t.oblique);
    let closing = c.points.first().zip(c.points.last()).filter(|_| c.closed).map_or(0.0, |(a, b)| a.dist(*b));
    let length = closing + c.points.iter().zip(c.points.iter().skip(1)).map(|(a, b)| a.dist(*b)).sum::<f64>();
    (length >= LABEL_ROOM * width).then(|| super::helpers::raised(made, c.level))
}

fn is_surface(kind: &EntityKind) -> bool {
    matches!(kind, EntityKind::Face3d(_) | EntityKind::PolyfaceMesh(_))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let interval = f64_req(ID, p, "interval")?;
    let major_every = match p.get("majorEvery") {
        None | Some(Value::Null) => MAJOR_EVERY,
        Some(v) => v.as_u64().filter(|n| (1..=1000).contains(n)).ok_or_else(|| bad(ID, "`majorEvery` must be a whole number from 1 to 1000"))?,
    };
    let label_height = size_param(ID, p, "labelHeight", false)?;
    let hs = targets(s, p)?;
    let d = s.doc()?;
    let mut surface = Surface::default();
    let mut ignored = 0usize;
    for h in &hs {
        match d.entity(*h).map(|e| &e.kind) {
            Some(EntityKind::Face3d(f)) => surface.add(f),
            Some(EntityKind::PolyfaceMesh(m)) => m.faces3d().iter().for_each(|f| surface.add(f)),
            _ => ignored += 1,
        }
    }
    if surface.triangles.is_empty() {
        return Err(bad(ID, NOT_A_SURFACE));
    }
    let lines = contours(&surface.vertices, &surface.triangles, interval).map_err(|e| bad(ID, e))?;
    if lines.len() > MAX_LINES {
        return Err(bad(ID, "too many contour lines; use a larger interval"));
    }
    let (mut levels, mut labels) = (0usize, 0usize);
    let mut last = None;
    for c in &lines {
        if last.replace(c.step) != Some(c.step) {
            levels += 1;
        }
        let major = c.step.unsigned_abs() % major_every == 0;
        let (layer, color) = if major { (MAJOR, Color::Index(30)) } else { (MINOR, Color::Index(9)) };
        let made = s.doc()?.layer(layer).is_none();
        let line = EntityKind::LwPolyline(LwPolyline {
            vertices: c.points.iter().map(|p| PolyVertex::new(*p)).collect(),
            closed: c.closed,
            const_width: 0.0,
            elevation: c.level,
            plinegen: false,
        });
        add_by_layer(s, line, layer)?;
        if made && let Some(l) = s.doc_mut()?.layers.iter_mut().find(|l| l.name == layer) {
            l.color = color;
        }
        if major
            && let Some(height) = label_height
            && let Some(text) = label(s, c, height, interval)
        {
            add_by_layer(s, text, layer)?;
            labels += 1;
        }
    }
    Ok(json!({ "contours": lines.len(), "levels": levels, "labels": labels, "ignored": ignored }))
}

/// Select the surface, then its interval, how often a contour is a major one, and the label height.
#[derive(Default)]
struct ContoursM {
    sel: SelectPhase,
    picked: Option<Vec<Handle>>,
    interval: Option<f64>,
    major_every: Option<u64>,
}

impl ContoursM {
    /// Goes on to the interval with the selection, or asks for another when it has no surface in it.
    fn take(&mut self, s: &mut Session, hs: Vec<Handle>) -> Result<()> {
        let d = s.doc()?;
        if hs.iter().any(|h| d.entity(*h).is_some_and(|e| is_surface(&e.kind))) {
            self.picked = Some(hs);
            return Ok(());
        }
        self.sel = SelectPhase::default();
        s.set_selection(Vec::new());
        Err(bad(ID, NOT_A_SURFACE))
    }
}

impl Interactive for ContoursM {
    fn name(&self) -> &'static str {
        "SURFACECONTOURS"
    }
    fn holds_object(&self) -> bool {
        // While selecting too: the Enter that ends the selection does not count as giving objects.
        self.picked.is_some() || !self.sel.picked.is_empty()
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            let hs = self.sel.picked.clone();
            if let Err(e) = self.take(s, hs) {
                s.echo(e.to_string());
            }
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.picked.is_none() {
            self.sel.prompt()
        } else if self.interval.is_none() {
            Prompt::new("Enter contour interval", Accept::NUMBER)
        } else if self.major_every.is_none() {
            Prompt::new("Enter number of intervals between major contours", Accept::NUMBER).default(MAJOR_EVERY.to_string())
        } else {
            Prompt::new("Enter height of elevation labels, or 0 for none", Accept::NUMBER).default("0")
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(hs) = &self.picked else {
            match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => self.take(s, hs)?,
            }
            return Ok(Step::Continue);
        };
        let typed = match &i {
            Input::Text(t) => Some(number(t).filter(|n| n.is_finite()).ok_or_else(|| bad(ID, "Requires a number."))?),
            Input::Enter => None,
            Input::Cancel => return Ok(Step::Cancel),
            _ => return Ok(Step::Continue),
        };
        let Some(interval) = self.interval else {
            self.interval = Some(typed.filter(|n| *n > 0.0).ok_or_else(|| bad(ID, "Requires a positive number."))?);
            return Ok(Step::Continue);
        };
        let Some(major_every) = self.major_every else {
            let n = typed.unwrap_or(MAJOR_EVERY as f64);
            if n.fract() != 0.0 || !(1.0..=1000.0).contains(&n) {
                return Err(bad(ID, "Requires a whole number from 1 to 1000."));
            }
            self.major_every = Some(n as u64);
            return Ok(Step::Continue);
        };
        let height = typed.unwrap_or(0.0);
        if height < 0.0 {
            return Err(bad(ID, "Requires 0 or a positive number."));
        }
        let handles: Vec<String> = hs.iter().map(|h| h.hex()).collect();
        let p = json!({ "handles": handles, "interval": interval, "majorEvery": major_every, "labelHeight": (height > 0.0).then_some(height) });
        // What can still be wrong is an interval too small for the surface: ask for it again.
        let r = run(s, &p).inspect_err(|_| (self.interval, self.major_every) = (None, None))?;
        let left_out = match r["ignored"].as_u64() {
            None | Some(0) => String::new(),
            Some(n) => format!(" {n} selected {} left out: not a polyface mesh or 3D face.", if n == 1 { "object" } else { "objects" }),
        };
        s.echo(format!("{} contours at {} levels, {} labels.{left_out}", r["contours"], r["levels"], r["labels"]));
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}
