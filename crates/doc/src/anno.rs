//! Annotative scaling.
//!
//! An annotation scale ("1:50") says how many drawing units one paper unit stands for. The
//! drawing keeps a list of them (SCALELISTEDIT) and a current one (`CANNOSCALE`). An annotative
//! object (text, MText, dimension, multileader, hatch, block reference) stores its size as it
//! should measure on paper and the set of scales it supports ([`Common::anno_scales`]); in a view
//! it draws at paper size × that view's annotation scale, and only in views whose scale it
//! supports unless `ANNOALLVISIBLE` is 1. Model space is seen at `CANNOSCALE`, a layout viewport
//! at its viewport scale, and paper space itself at 1:1.
//!
//! An object supporting several scales can sit somewhere else at one of them ([`AnnoMove`]): its
//! grips move it at the current scale only, and ANNORESET puts every scale back where the current
//! one is. What moves is the object's position ([`shift_position`]).

use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{Common, Drawing, Entity, EntityKind, MText};

/// A named annotation scale: `paper_units` on paper show `drawing_units` of the drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnoScale {
    pub name: String,
    pub paper_units: f64,
    pub drawing_units: f64,
}

/// The most scales a drawing's list or one object holds (hostile files and parameters).
pub const MAX_SCALES: usize = 1000;

impl AnnoScale {
    pub fn new(name: &str, paper_units: f64, drawing_units: f64) -> Self {
        AnnoScale { name: name.to_string(), paper_units, drawing_units }
    }
    /// The 1:1 scale.
    pub fn unit() -> Self {
        AnnoScale::new("1:1", 1.0, 1.0)
    }
    /// Both units finite and positive (and their ratio usable).
    pub fn is_valid(&self) -> bool {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        ok(self.paper_units) && ok(self.drawing_units) && ok(self.drawing_units / self.paper_units)
    }
    /// Drawing units per paper unit (1:50 → 50): what an annotative object's paper size is
    /// multiplied by. 1 for an invalid scale.
    pub fn factor(&self) -> f64 {
        if self.is_valid() { self.drawing_units / self.paper_units } else { 1.0 }
    }
    /// Whether this scale has the ratio `factor` (drawing units per paper unit).
    pub fn has_factor(&self, factor: f64) -> bool {
        same_factor(self.factor(), factor)
    }
}

/// Two scale factors are the same ratio (relative tolerance).
pub fn same_factor(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12)
}

/// The default metric scale list.
pub fn metric_scales() -> Vec<AnnoScale> {
    let mut v: Vec<AnnoScale> =
        [1.0, 2.0, 4.0, 5.0, 8.0, 10.0, 16.0, 20.0, 30.0, 40.0, 50.0, 100.0].iter().map(|n| AnnoScale::new(&format!("1:{n}"), 1.0, *n)).collect();
    v.extend([2.0, 4.0, 8.0, 10.0, 100.0].iter().map(|n| AnnoScale::new(&format!("{n}:1"), *n, 1.0)));
    v
}

/// The default imperial scale list: the metric ratios, then the architectural inch-to-foot
/// scales.
pub fn imperial_scales() -> Vec<AnnoScale> {
    let mut v = metric_scales();
    let arch: [(&str, f64); 15] = [
        ("1/128\" = 1'-0\"", 1.0 / 128.0),
        ("1/64\" = 1'-0\"", 1.0 / 64.0),
        ("1/32\" = 1'-0\"", 1.0 / 32.0),
        ("1/16\" = 1'-0\"", 1.0 / 16.0),
        ("3/32\" = 1'-0\"", 3.0 / 32.0),
        ("1/8\" = 1'-0\"", 1.0 / 8.0),
        ("3/16\" = 1'-0\"", 3.0 / 16.0),
        ("1/4\" = 1'-0\"", 0.25),
        ("3/8\" = 1'-0\"", 0.375),
        ("1/2\" = 1'-0\"", 0.5),
        ("3/4\" = 1'-0\"", 0.75),
        ("1\" = 1'-0\"", 1.0),
        ("1-1/2\" = 1'-0\"", 1.5),
        ("3\" = 1'-0\"", 3.0),
        ("6\" = 1'-0\"", 6.0),
    ];
    v.extend(arch.iter().map(|(n, p)| AnnoScale::new(n, *p, 12.0)));
    v.push(AnnoScale::new("1'-0\" = 1'-0\"", 12.0, 12.0));
    v
}

/// How far an annotative object sits from its shared position at the scale named `scale`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnoMove {
    pub scale: String,
    pub by: Vec2,
}

/// Kinds that can be annotative.
pub fn can_be_annotative(k: &EntityKind) -> bool {
    matches!(
        k,
        EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_) | EntityKind::MLeader(_) | EntityKind::Hatch(_) | EntityKind::Insert(_)
    )
}

/// An annotative object: a kind that can be annotative, with at least one supported scale.
pub fn is_annotative(e: &Entity) -> bool {
    !e.common.anno_scales.is_empty() && can_be_annotative(&e.kind)
}

/// The work resolving `e`'s annotation scale for a view costs before the stored list is scanned,
/// in bytes: one charge per entry. [`Drawing::anno_draw_for`] reads the list even when it answers
/// [`AnnoDraw::Hidden`], so a caller that draws or picks top-level annotative objects charges this
/// first and refuses an oversized list rather than scan it on every probe. The result is never 0
/// for an annotative object.
pub fn anno_lookup_work(e: &Entity) -> usize {
    e.common.anno_scales.len().saturating_mul(std::mem::size_of::<AnnoScale>()).max(1)
}

/// Make `e` annotative (supporting `current` when it supports no scale yet) or not. Kinds that
/// can't be annotative are left alone.
pub fn set_annotative(e: &mut Entity, on: bool, current: &AnnoScale) {
    if !on {
        e.common.anno_scales.clear();
        e.common.anno_moves.clear();
    } else if can_be_annotative(&e.kind) && e.common.anno_scales.is_empty() {
        e.common.anno_scales.push(current.clone());
    }
}

/// How an object draws in a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnnoDraw {
    /// Not annotative: as stored.
    Plain,
    /// Annotative, at `factor` (drawing units per paper unit), its position moved `by` at that
    /// scale.
    Scaled { factor: f64, by: Vec2 },
    /// Annotative and not supporting the view's scale, with `ANNOALLVISIBLE` 0.
    Hidden,
}

/// The most work one [`anno_work`] call measures, in bytes. A larger object answers at least
/// `MAX_ANNO_WORK + 1`, so a caller can refuse it without the estimator walking the whole value:
/// a hostile list stops the walk at this cap instead of being measured to its end. A list's own
/// elements are still charged exactly (`length × element size` in constant work) before it is
/// looked at, so the answer may exceed the cap by that one list's size.
pub const MAX_ANNO_WORK: usize = 1 << 20;

/// The deepest nested JSON value [`anno_work`] walks. A dimension's overrides are a JSON tree;
/// beyond this depth the object is treated as oversized rather than recursed without bound.
const MAX_WORK_JSON_DEPTH: usize = 32;

/// The work an annotation-scale copy of `e` may stand for, in bytes: every payload [`anno_scaled`]
/// copies through [`Entity::clone`] — its application data, all its strings, lists, maps and
/// nested values, and its attributes. A caller that has to clone a hostile entity to draw, measure
/// or pick it charges this against its own budget **before** the clone, so a file with a huge
/// string, list or JSON tree cannot make one probe allocate without bound.
///
/// The measurement itself is bounded: a list is charged by its length before it is looked at, and
/// every charge stops the visitor once [`MAX_ANNO_WORK`] is passed. The result is therefore at
/// least `MAX_ANNO_WORK + 1` for anything larger. An estimate, not an exact size: it only has to
/// grow with the data.
pub fn anno_work(e: &Entity) -> usize {
    let mut w = Work::new();
    w.entity(e);
    w.total
}

/// A bounded charge of the heap payloads an [`Entity`] clone owns. Every method stops as soon as
/// the cap is passed, and a list is charged before it is traversed, so the measurement never costs
/// more than the cap plus the (constant) work of one list header.
struct Work {
    total: usize,
    /// False once `total` passed [`MAX_ANNO_WORK`].
    more: bool,
}

impl Work {
    fn new() -> Work {
        Work { total: 0, more: true }
    }

    /// Add `bytes`; false once the cap is passed, so a visitor stops rather than measure on.
    fn charge(&mut self, bytes: usize) -> bool {
        if !self.more {
            return false;
        }
        self.total = self.total.saturating_add(bytes);
        if self.total > MAX_ANNO_WORK {
            self.more = false;
        }
        self.more
    }

    /// The bytes of one string and its heap header.
    fn text(&mut self, s: &str) -> bool {
        self.charge(s.len().saturating_add(16))
    }

    /// Zero or more strings.
    fn strings(&mut self, v: &[String]) -> bool {
        if !self.items::<String>(v.len()) {
            return false;
        }
        for s in v {
            if !self.text(s) {
                return false;
            }
        }
        true
    }

    /// Charge `len` elements of `T` before looking inside them: a huge vector is never walked
    /// just to measure it.
    fn items<T>(&mut self, len: usize) -> bool {
        self.charge(len.saturating_mul(std::mem::size_of::<T>()))
    }

    fn common(&mut self, c: &Common) {
        self.text(&c.layer);
        self.text(&c.linetype);
        self.text(&c.plot_style);
        if !self.items::<AnnoScale>(c.anno_scales.len()) {
            return;
        }
        for s in &c.anno_scales {
            if !self.text(&s.name) {
                return;
            }
        }
        if !self.items::<AnnoMove>(c.anno_moves.len()) {
            return;
        }
        for entry in &c.anno_moves {
            if !self.text(&entry.scale) {
                return;
            }
        }
        if !self.items::<crate::RawTag>(c.xdata.len()) {
            return;
        }
        for t in &c.xdata {
            if !self.text(&t.value) {
                return;
            }
        }
    }

    fn mtext(&mut self, m: &MText) {
        self.text(&m.contents);
        self.text(&m.style);
        if let Some(c) = &m.columns {
            self.items::<f64>(c.heights.len());
        }
    }

    fn attrib(&mut self, a: &crate::Attrib) {
        self.text(&a.tag);
        self.text(&a.text.value);
        self.text(&a.text.style);
        self.text(&a.prompt);
        if let Some(s) = &a.props.layer {
            self.text(s);
        }
        if let Some(s) = &a.props.linetype {
            self.text(s);
        }
        if let Some(ml) = &a.multiline {
            self.mtext(&ml.mtext);
            self.text(&ml.read_as);
        }
    }

    fn insert(&mut self, i: &crate::Insert) {
        self.text(&i.block);
        if !self.items::<crate::Attrib>(i.attribs.len()) {
            return;
        }
        for a in &i.attribs {
            self.attrib(a);
            if !self.more {
                return;
            }
        }
        if let Some(c) = &i.clip {
            self.items::<Vec2>(c.points.len());
        }
    }

    fn loops(&mut self, loops: &[crate::HatchLoop]) {
        if !self.items::<crate::HatchLoop>(loops.len()) {
            return;
        }
        for l in loops {
            if !self.items::<crate::geom::PolyVertex>(l.vertices.len()) || !self.items::<crate::Handle>(l.sources.len()) {
                return;
            }
        }
    }

    fn json_object(&mut self, m: &serde_json::Map<String, serde_json::Value>, depth: usize) {
        let per = std::mem::size_of::<String>().saturating_add(std::mem::size_of::<serde_json::Value>());
        if !self.charge(m.len().saturating_mul(per)) {
            return;
        }
        for (k, v) in m {
            if !self.text(k) || !self.json(v, depth) {
                return;
            }
        }
    }

    fn json(&mut self, v: &serde_json::Value, depth: usize) -> bool {
        if depth > MAX_WORK_JSON_DEPTH {
            // A deeper tree than the walk bounds: refuse rather than recurse without a limit.
            return self.charge(MAX_ANNO_WORK.saturating_add(1));
        }
        match v {
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => self.charge(16),
            serde_json::Value::String(s) => self.text(s),
            serde_json::Value::Array(a) => {
                if !self.items::<serde_json::Value>(a.len()) {
                    return false;
                }
                a.iter().all(|v| self.json(v, depth + 1))
            }
            serde_json::Value::Object(m) => {
                self.json_object(m, depth + 1);
                self.more
            }
        }
    }

    fn entity(&mut self, e: &Entity) {
        self.common(&e.common);
        if !self.more {
            return;
        }
        match &e.kind {
            EntityKind::Line(_)
            | EntityKind::Point(_)
            | EntityKind::Circle(_)
            | EntityKind::Arc(_)
            | EntityKind::Ellipse(_)
            | EntityKind::Helix(_)
            | EntityKind::Ray(_)
            | EntityKind::XLine(_)
            | EntityKind::Solid(_)
            | EntityKind::Trace(_)
            | EntityKind::Face3d(_) => {}
            EntityKind::LwPolyline(p) => {
                self.items::<crate::geom::PolyVertex>(p.vertices.len());
            }
            EntityKind::Polyline3d(p) => {
                self.items::<Vec3>(p.points.len());
            }
            EntityKind::Spline(s) => {
                if !self.items::<f64>(s.knots.len()) || !self.items::<Vec2>(s.control.len()) {
                    return;
                }
                if self.items::<f64>(s.weights.len()) {
                    self.items::<Vec2>(s.fit.len());
                }
            }
            EntityKind::Text(t) => {
                self.text(&t.value);
                self.text(&t.style);
            }
            EntityKind::MText(t) => self.mtext(t),
            EntityKind::AttDef(a) => self.attrib(a),
            EntityKind::Insert(i) => self.insert(i),
            EntityKind::Dimension(dm) => {
                self.text(&dm.text);
                self.text(&dm.style);
                if let Some(b) = &dm.block {
                    self.text(b);
                }
                if !self.more {
                    return;
                }
                self.json_object(&dm.overrides, 0);
                if !self.items::<crate::DimAssoc>(dm.assoc.len()) {
                    return;
                }
                for a in &dm.assoc {
                    if !self.text(&a.point) {
                        return;
                    }
                }
                if !self.items::<crate::DimBreak>(dm.marks.breaks.len()) {
                    return;
                }
                if let Some(i) = &dm.marks.inspect {
                    self.text(&i.label);
                    self.text(&i.rate);
                }
            }
            EntityKind::MLine(m) => {
                self.text(&m.style);
                self.text(&m.def.name);
                self.text(&m.def.description);
                if !self.items::<crate::MLineElement>(m.def.elements.len()) {
                    return;
                }
                for el in &m.def.elements {
                    if !self.text(&el.linetype) {
                        return;
                    }
                }
                if !self.items::<crate::MLineVertex>(m.vertices.len()) {
                    return;
                }
                for v in &m.vertices {
                    if !self.items::<crate::MLineCut>(v.cuts.len()) {
                        return;
                    }
                }
            }
            EntityKind::Leader(l) => {
                self.items::<Vec3>(l.vertices.len());
                self.text(&l.style);
            }
            EntityKind::MLeader(m) => {
                self.items::<Vec<Vec3>>(m.leaders.len());
                for l in &m.leaders {
                    if !self.items::<Vec3>(l.len()) {
                        return;
                    }
                }
                if let Some(t) = &m.text {
                    self.mtext(t);
                }
                self.text(&m.style);
                if let Some(b) = &m.block {
                    self.insert(b);
                }
            }
            EntityKind::Hatch(h) => {
                self.text(&h.pattern);
                self.loops(&h.loops);
                if let Some(g) = &h.gradient {
                    self.text(&g.name);
                }
                if !self.items::<crate::library::PatternLine>(h.pattern_lines.len()) {
                    return;
                }
                for pl in &h.pattern_lines {
                    if !self.items::<f64>(pl.dashes.len()) {
                        return;
                    }
                }
            }
            EntityKind::PolyfaceMesh(p) => {
                if self.items::<Vec3>(p.vertices.len()) {
                    self.items::<[i32; 4]>(p.faces.len());
                }
            }
            EntityKind::Region(r) => self.loops(&r.loops),
            EntityKind::Viewport(v) => {
                self.strings(&v.frozen_layers);
                if !self.items::<(String, crate::color::Color)>(v.layer_colors.len()) {
                    return;
                }
                for (s, _) in &v.layer_colors {
                    if !self.text(s) {
                        return;
                    }
                }
            }
            EntityKind::Image(i) => {
                self.text(&i.path);
                self.text(&i.name);
                self.items::<Vec2>(i.clip.len());
            }
            EntityKind::Wipeout(w) => {
                self.items::<Vec2>(w.boundary.len());
            }
            EntityKind::Table(t) => {
                self.text(&t.style);
                self.strings(&t.row_styles);
                if !self.items::<Vec<crate::TableCell>>(t.cells.len()) {
                    return;
                }
                for row in &t.cells {
                    if !self.items::<crate::TableCell>(row.len()) {
                        return;
                    }
                    for c in row {
                        if !self.text(&c.text) || !self.text(&c.style) {
                            return;
                        }
                        if let Some(f) = &c.formula
                            && !self.text(f)
                        {
                            return;
                        }
                    }
                }
                if let Some(b) = &t.breaks
                    && (!self.items::<f64>(b.heights.len()) || !self.items::<Vec2>(b.offsets.len()))
                {
                    return;
                }
                if let Some(l) = &t.data_link {
                    self.text(&l.path);
                }
            }
            EntityKind::Tolerance(t) => {
                self.text(&t.style);
                self.text(&t.text);
            }
            EntityKind::Unknown(u) => {
                self.text(&u.dxf_type);
                if !self.items::<crate::RawTag>(u.tags.len()) {
                    return;
                }
                for t in &u.tags {
                    if !self.text(&t.value) {
                        return;
                    }
                }
            }
        }
    }
}

impl Common {
    /// Whether these properties list a scale with the ratio `factor`.
    pub fn supports_factor(&self, factor: f64) -> bool {
        self.anno_scales.iter().any(|s| s.has_factor(factor))
    }
    /// Whether these properties list the scale named `name`.
    pub fn supports_scale(&self, name: &str) -> bool {
        self.anno_scales.iter().any(|s| s.name.eq_ignore_ascii_case(name))
    }
    /// How far the object sits from its shared position at the scale named `name`.
    pub fn moved_at(&self, name: &str) -> Vec2 {
        self.anno_moves.iter().find(|m| m.scale.eq_ignore_ascii_case(name)).map(|m| m.by).filter(|v| v.is_finite()).unwrap_or(Vec2::ZERO)
    }
    /// How far the object sits from its shared position at its scale with the ratio `factor`.
    pub fn moved_at_factor(&self, factor: f64) -> Vec2 {
        self.anno_scales.iter().find(|s| s.has_factor(factor)).map_or(Vec2::ZERO, |s| self.moved_at(&s.name))
    }
    /// Move the object `by` at the scale named `name` only (an offset that comes to nothing is
    /// dropped).
    pub fn move_at(&mut self, name: &str, by: Vec2) {
        if !by.is_finite() {
            return;
        }
        let to = self.moved_at(name) + by;
        self.anno_moves.retain(|m| !m.scale.eq_ignore_ascii_case(name));
        if to.len() > 1e-12 * (1.0 + by.len()) && self.anno_moves.len() < MAX_SCALES {
            self.anno_moves.push(AnnoMove { scale: name.to_string(), by: to });
        }
    }
    /// Turn the offsets with `m`'s linear part (MOVE leaves them, ROTATE turns them, SCALE sizes
    /// them, MIRROR mirrors them), as the shared position goes through `m`.
    pub fn transform_moves(&mut self, m: &Mat3) {
        for mv in &mut self.anno_moves {
            let v = m.apply_vec(mv.by);
            mv.by = if v.is_finite() { v } else { Vec2::ZERO };
        }
    }
}

/// Move the position of `k` by `by`: a text's, MText's or block reference's whole object, a
/// multileader's landing and content (its arrowheads stay), a dimension's text. Other kinds stay.
pub fn shift_position(k: &mut EntityKind, by: Vec2) {
    if !by.is_finite() || by == Vec2::ZERO {
        return;
    }
    let add = |p: &mut cadcraft_geom::Vec3| {
        p.x += by.x;
        p.y += by.y;
    };
    match k {
        EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Insert(_) => k.transform(&Mat3::translate(by)),
        EntityKind::MLeader(m) => {
            add(&mut m.landing);
            if let Some(t) = &mut m.text {
                add(&mut t.insert);
            }
            if let Some(b) = &mut m.block {
                add(&mut b.insert);
            }
        }
        EntityKind::Dimension(d) => {
            add(&mut d.text_mid);
            d.user_text_pos = true;
            d.block = None;
        }
        _ => {}
    }
}

/// Whether grip `index` of `k` is its position grip: moving it moves what [`shift_position`]
/// moves.
pub fn is_position_grip(k: &EntityKind, index: usize) -> bool {
    match k {
        EntityKind::Text(_) | EntityKind::MText(_) => true,
        EntityKind::Insert(_) => index == 0,
        EntityKind::Dimension(_) => index == 3,
        EntityKind::MLeader(m) => index == m.leaders.iter().map(Vec::len).sum::<usize>(),
        _ => false,
    }
}

/// How `e` draws in a view whose annotation scale is `view` (drawing units per paper unit). An
/// object that doesn't support the view's scale shows at its first scale when `all_visible`.
pub fn anno_draw(e: &Entity, view: f64, all_visible: bool) -> AnnoDraw {
    anno_draw_with(e, view, all_visible, |c, name| Some(c.moved_at(name))).unwrap_or(AnnoDraw::Hidden)
}

fn anno_draw_with(e: &Entity, view: f64, all_visible: bool, mut moved: impl FnMut(&Common, &str) -> Option<Vec2>) -> Option<AnnoDraw> {
    if !is_annotative(e) {
        return Some(AnnoDraw::Plain);
    }
    if let Some(s) = e.common.anno_scales.iter().find(|s| s.has_factor(view)) {
        let factor = if view.is_finite() && view > 0.0 { view } else { 1.0 };
        return Some(AnnoDraw::Scaled { factor, by: moved(&e.common, &s.name)? });
    }
    match e.common.anno_scales.first() {
        Some(s) if all_visible => Some(AnnoDraw::Scaled { factor: s.factor(), by: moved(&e.common, &s.name)? }),
        _ => Some(AnnoDraw::Hidden),
    }
}

/// `e` at each of its scales other than the one it shows at in a view of scale `view` (see
/// [`anno_draw`]): at that scale's size and position, no longer annotative (so it draws as it
/// is). AutoCAD shows these faded while the object is selected (SELECTIONANNODISPLAY). Empty when
/// `e` isn't annotative, supports one scale or doesn't show in that view; scales of the same
/// ratio come once. At most `budget` are made, and `budget` goes down by each one: a selection
/// shares one budget, taken before any geometry is copied.
pub fn anno_others(e: &Entity, view: f64, all_visible: bool, budget: &mut usize) -> Vec<Entity> {
    if *budget == 0 {
        return Vec::new();
    }
    let AnnoDraw::Scaled { factor, .. } = anno_draw(e, view, all_visible) else {
        return Vec::new();
    };
    let mut seen = vec![factor];
    let mut out = Vec::new();
    for s in e.common.anno_scales.iter().take(MAX_SCALES).filter(|s| s.is_valid()) {
        if *budget == 0 {
            break;
        }
        let f = s.factor();
        if seen.iter().any(|g| same_factor(*g, f)) {
            continue;
        }
        seen.push(f);
        *budget -= 1;
        let mut other = anno_placed(e, f, e.common.moved_at(&s.name));
        other.common.anno_scales.clear();
        other.common.anno_moves.clear();
        out.push(other);
    }
    out
}

/// `e` as it draws at annotation scale `f` with its position moved `by` there: [`anno_scaled`],
/// then [`shift_position`].
pub fn anno_placed(e: &Entity, f: f64, by: Vec2) -> Entity {
    let mut out = anno_scaled(e, f);
    shift_position(&mut out.kind, by);
    out
}

/// `e` as it draws at annotation scale `f`: its paper sizes (text height and width, dimension
/// overall scale, multileader arrow, landing and content, hatch pattern scale, block scale and
/// attributes) multiplied by `f`. A dimension is drawn from its definition at that scale, not
/// from a stored geometry block. Other kinds come back unchanged.
pub fn anno_scaled(e: &Entity, f: f64) -> Entity {
    let f = if f.is_finite() && f > 0.0 { f } else { 1.0 };
    let mut out = e.clone();
    match &mut out.kind {
        EntityKind::Text(t) => t.height *= f,
        EntityKind::MText(t) => {
            t.height *= f;
            t.width *= f;
            if let Some(c) = &mut t.columns {
                c.scale(f);
            }
        }
        EntityKind::Dimension(dm) => {
            dm.overrides.insert("scale".into(), serde_json::json!(f));
            dm.block = None;
        }
        EntityKind::MLeader(m) => {
            let land = m.landing;
            m.arrow_size *= f;
            m.dogleg *= f;
            if let Some(t) = &mut m.text {
                t.insert = land + (t.insert - land) * f;
                t.height *= f;
                t.width *= f;
                if let Some(c) = &mut t.columns {
                    c.scale(f);
                }
            }
            if let Some(ins) = &mut m.block {
                ins.insert = land + (ins.insert - land) * f;
                ins.scale = ins.scale * f;
            }
        }
        EntityKind::Hatch(h) if !h.solid => h.scale *= f,
        EntityKind::Insert(ins) => {
            let o = ins.insert;
            ins.scale = ins.scale * f;
            ins.col_spacing *= f;
            ins.row_spacing *= f;
            for a in &mut ins.attribs {
                a.text.insert = o + (a.text.insert - o) * f;
                a.text.align_pt = a.text.align_pt.map(|p| o + (p - o) * f);
                a.text.height *= f;
                if let Some(ml) = &mut a.multiline {
                    ml.mtext.insert = o + (ml.mtext.insert - o) * f;
                    ml.mtext.height *= f;
                    ml.mtext.width *= f;
                }
            }
        }
        _ => {}
    }
    out
}

/// The view a top-level object is drawn in, for annotative scaling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AnnoView {
    /// The drawing's own: model space at `CANNOSCALE`, paper space at 1:1 ([`Drawing::anno_draw`]).
    #[default]
    Drawing,
    /// Model space seen through a layout viewport, at this many drawing units per paper unit
    /// (`view_height / height`, the factor [`anno_draw`] takes).
    Viewport(f64),
}

impl Drawing {
    /// How top-level object `e` draws in `view`: as [`Drawing::anno_draw`] for the drawing's own
    /// scale, or as [`anno_draw`] at the viewport's factor for model space seen through one —
    /// what `render::draw::entity_parts` resolves for the viewport's contents.
    pub fn anno_draw_for(&self, e: &Entity, view: AnnoView) -> AnnoDraw {
        match view {
            AnnoView::Drawing => self.anno_draw(e),
            AnnoView::Viewport(factor) => anno_draw(e, factor, self.anno_all_visible()),
        }
    }

    /// Resolve the annotation while paying for each stored offset before comparing its name,
    /// and for scanning the drawing's scale table to resolve `CANNOSCALE` for the drawing's own
    /// view. Callers charge [`anno_lookup_work`] for the object's scale list before entering this
    /// method.
    pub fn anno_draw_for_within(&self, e: &Entity, view: AnnoView, mut charge: impl FnMut(usize) -> bool) -> Option<AnnoDraw> {
        if !is_annotative(e) {
            return Some(AnnoDraw::Plain);
        }
        let moved = |c: &Common, name: &str, charge: &mut dyn FnMut(usize) -> bool| {
            for entry in &c.anno_moves {
                let compare = if entry.scale.len() == name.len() { name.len() } else { 0 };
                if !charge(std::mem::size_of::<AnnoMove>().saturating_add(compare)) {
                    return None;
                }
                if entry.scale.eq_ignore_ascii_case(name) {
                    return Some(if entry.by.is_finite() { entry.by } else { Vec2::ZERO });
                }
            }
            Some(Vec2::ZERO)
        };
        match view {
            AnnoView::Drawing => {
                // Paper space shows every annotative object at 1:1 without looking up `CANNOSCALE`.
                if !self.model.contains(e.handle) && self.layouts.iter().any(|l| l.entities.contains(e.handle)) {
                    let by = match e.common.anno_scales.iter().find(|s| s.has_factor(1.0)) {
                        Some(scale) => moved(&e.common, &scale.name, &mut charge)?,
                        None => Vec2::ZERO,
                    };
                    return Some(AnnoDraw::Scaled { factor: 1.0, by });
                }
                let scale = self.current_anno_scale_within(&mut charge)?;
                anno_draw_with(e, scale.factor(), self.anno_all_visible(), |c, name| moved(c, name, &mut charge))
            }
            AnnoView::Viewport(factor) => anno_draw_with(e, factor, self.anno_all_visible(), |c, name| moved(c, name, &mut charge)),
        }
    }

    /// [`anno_scaled`] for drawing and measuring: a text stored without a height first takes the
    /// height it is drawn at ([`Drawing::text_height`], [`Drawing::mtext_height`]), the paper
    /// height a new text gets, and that is scaled by `f`. Scaling the stored height instead would
    /// leave 0 at paper size, or turn the reader's 1e-9 into a usable but invisible height.
    pub fn anno_scaled(&self, e: &Entity, f: f64) -> Entity {
        let mut resolved;
        let e = match &e.kind {
            EntityKind::Text(t) if self.text_height(t) != t.height => {
                resolved = e.clone();
                if let EntityKind::Text(r) = &mut resolved.kind {
                    r.height = self.text_height(t);
                }
                &resolved
            }
            EntityKind::MText(t) if self.mtext_height(t) != t.height => {
                resolved = e.clone();
                if let EntityKind::MText(r) = &mut resolved.kind {
                    r.height = self.mtext_height(t);
                }
                &resolved
            }
            EntityKind::Insert(ins)
                if ins.attribs.iter().any(|a| {
                    self.text_height(&a.text) != a.text.height || a.multiline.as_ref().is_some_and(|m| self.mtext_height(&m.mtext) != m.mtext.height)
                }) =>
            {
                resolved = e.clone();
                if let EntityKind::Insert(r) = &mut resolved.kind {
                    for a in &mut r.attribs {
                        a.text.height = self.text_height(&a.text);
                        if let Some(m) = &mut a.multiline {
                            m.mtext.height = self.mtext_height(&m.mtext);
                        }
                    }
                }
                &resolved
            }
            EntityKind::MLeader(m) if m.text.as_ref().is_some_and(|t| self.mtext_height(t) != t.height) => {
                resolved = e.clone();
                if let EntityKind::MLeader(r) = &mut resolved.kind
                    && let Some(t) = &mut r.text
                {
                    t.height = self.mtext_height(t);
                }
                &resolved
            }
            _ => e,
        };
        anno_scaled(e, f)
    }
    /// [`anno_placed`] for drawing and measuring: [`Drawing::anno_scaled`], then [`shift_position`].
    pub fn anno_placed(&self, e: &Entity, f: f64, by: Vec2) -> Entity {
        let mut out = self.anno_scaled(e, f);
        shift_position(&mut out.kind, by);
        out
    }
    /// The scale named `name` in the drawing's scale list (case-insensitive).
    pub fn anno_scale(&self, name: &str) -> Option<&AnnoScale> {
        let n = name.trim();
        self.scales.iter().find(|s| s.name.eq_ignore_ascii_case(n))
    }
    /// The current annotation scale (`CANNOSCALE`); 1:1 when it names no scale of the list.
    pub fn current_anno_scale(&self) -> AnnoScale {
        let name = self.header.str("CANNOSCALE", "1:1");
        self.anno_scale(&name).filter(|s| s.is_valid()).cloned().unwrap_or_else(AnnoScale::unit)
    }
    /// [`current_anno_scale`] on a bounded charge: each scanned entry and the copied matching
    /// scale are charged before they are read or cloned; `None` when the charge refuses the
    /// lookup. A missing or invalid match costs the unit fallback without a clone of stored data.
    fn current_anno_scale_within(&self, mut charge: impl FnMut(usize) -> bool) -> Option<AnnoScale> {
        let name = self.header.str("CANNOSCALE", "1:1");
        let wanted = name.trim();
        let mut found = None;
        for s in &self.scales {
            if !charge(std::mem::size_of::<AnnoScale>().saturating_add(s.name.len()).saturating_add(wanted.len())) {
                return None;
            }
            if s.name.eq_ignore_ascii_case(wanted) {
                found = Some(s);
                break;
            }
        }
        match found.filter(|s| s.is_valid()) {
            Some(s) => {
                if !charge(std::mem::size_of::<AnnoScale>().saturating_add(s.name.len())) {
                    return None;
                }
                Some(s.clone())
            }
            None => Some(AnnoScale::unit()),
        }
    }
    /// Whether annotative objects that don't support the view's scale show (`ANNOALLVISIBLE`).
    pub fn anno_all_visible(&self) -> bool {
        self.header.i64("ANNOALLVISIBLE", 1) != 0
    }
    /// How top-level object `e` draws outside a viewport: in a layout's paper space at 1:1
    /// (paper space shows every annotative object), elsewhere (model space, or an object not in
    /// the drawing yet) as [`anno_draw`] at the current annotation scale.
    pub fn anno_draw(&self, e: &Entity) -> AnnoDraw {
        self.anno_draw_in(e, None)
    }
    /// How top-level object `e` draws where it is edited: through an active viewport whose
    /// annotation scale is `view` (drawing units per paper unit, the viewport's scale, as the
    /// renderer draws model space there), else as [`Drawing::anno_draw`].
    pub fn anno_draw_in(&self, e: &Entity, view: Option<f64>) -> AnnoDraw {
        self.anno_draw_in_with(e, view, |c, name| Some(c.moved_at(name))).unwrap_or(AnnoDraw::Hidden)
    }

    fn anno_draw_in_with(&self, e: &Entity, view: Option<f64>, mut moved: impl FnMut(&Common, &str) -> Option<Vec2>) -> Option<AnnoDraw> {
        if !is_annotative(e) {
            return Some(AnnoDraw::Plain);
        }
        if !self.model.contains(e.handle) && self.layouts.iter().any(|l| l.entities.contains(e.handle)) {
            let by = match e.common.anno_scales.iter().find(|s| s.has_factor(1.0)) {
                Some(scale) => moved(&e.common, &scale.name)?,
                None => Vec2::ZERO,
            };
            return Some(AnnoDraw::Scaled { factor: 1.0, by });
        }
        let view = view.filter(|f| f.is_finite() && *f > 0.0).unwrap_or_else(|| self.current_anno_scale().factor());
        anno_draw_with(e, view, self.anno_all_visible(), moved)
    }
    /// The scale `e` shows at outside a viewport (see [`Drawing::anno_draw`]): its name and
    /// factor, `None` when `e` isn't annotative or doesn't show.
    pub fn anno_shown_scale(&self, e: &Entity) -> Option<AnnoScale> {
        self.anno_shown_scale_in(e, None)
    }
    /// The scale `e` shows at in view `view` (see [`Drawing::anno_draw_in`]).
    pub fn anno_shown_scale_in(&self, e: &Entity, view: Option<f64>) -> Option<AnnoScale> {
        match self.anno_draw_in(e, view) {
            AnnoDraw::Scaled { factor, .. } => e.common.anno_scales.iter().find(|s| s.has_factor(factor)).cloned(),
            _ => None,
        }
    }
    /// `e` at its other scales outside a viewport (see [`anno_others`], which takes from
    /// `budget`); none in a layout's paper space, which shows annotative objects at 1:1 only.
    pub fn anno_others(&self, e: &Entity, budget: &mut usize) -> Vec<Entity> {
        if !is_annotative(e) || (!self.model.contains(e.handle) && self.layouts.iter().any(|l| l.entities.contains(e.handle))) {
            return Vec::new();
        }
        anno_others(e, self.current_anno_scale().factor(), self.anno_all_visible(), budget)
    }
    /// `e` as it draws outside a viewport: an annotative object at its scale and position there,
    /// anything else (and a hidden annotative object) as stored.
    pub fn anno_shown(&self, e: &Entity) -> EntityKind {
        self.anno_shown_in(e, None)
    }
    /// `e` as it draws in view `view` (see [`Drawing::anno_draw_in`]).
    pub fn anno_shown_in(&self, e: &Entity, view: Option<f64>) -> EntityKind {
        match self.anno_draw_in(e, view) {
            AnnoDraw::Scaled { factor, by } => anno_placed(e, factor, by).kind,
            _ => e.kind.clone(),
        }
    }
    /// Whether new objects of this kind are annotative: text and MText with an annotative text
    /// style, dimensions with an annotative dimension style, multileaders with an annotative
    /// multileader style, hatches while `HPANNOTATIVE` is 1, references to annotative blocks.
    pub fn annotative_by_style(&self, k: &EntityKind) -> bool {
        match k {
            EntityKind::Text(t) => self.text_style(&t.style).is_some_and(|s| s.annotative),
            EntityKind::MText(t) => self.text_style(&t.style).is_some_and(|s| s.annotative),
            EntityKind::Dimension(dm) => self.dim_style(&dm.style).is_some_and(|s| s.annotative),
            EntityKind::MLeader(m) => self.mleader_styles.iter().find(|s| s.name.eq_ignore_ascii_case(&m.style)).is_some_and(|s| s.annotative),
            EntityKind::Hatch(_) => self.header.i64("HPANNOTATIVE", 0) != 0,
            EntityKind::Insert(ins) => self.block(&ins.block).is_some_and(|b| b.annotative),
            _ => false,
        }
    }
}

#[cfg(test)]
mod annotation_work_tests {
    use super::*;
    use cadcraft_geom::Vec2;

    #[test]
    fn annotation_copy_work_includes_common_strings_and_insert_clip_points() {
        let bytes = (1 << 20) + 1;
        let mut common = Entity::new(crate::Handle(1), EntityKind::Insert(crate::Insert::default()));
        common.common.layer = "L".repeat(bytes);
        let common_work = anno_work(&common);
        let count = bytes / std::mem::size_of::<Vec2>() + 1;
        let clip = Entity::new(
            crate::Handle(2),
            EntityKind::Insert(crate::Insert {
                clip: Some(crate::ClipBoundary { points: vec![Vec2::ZERO; count], enabled: true, inverted: false }),
                ..crate::Insert::default()
            }),
        );
        let clip_work = anno_work(&clip);
        assert!(
            common_work >= bytes && clip_work >= count * std::mem::size_of::<Vec2>(),
            "annotation clone payload was undercharged: common={common_work}/{bytes}, clip={clip_work}/{}",
            count * std::mem::size_of::<Vec2>()
        );
    }

    /// The charge of one fresh entity of `kind` (its common properties are the defaults).
    fn charged(kind: EntityKind) -> usize {
        anno_work(&Entity::new(crate::Handle(99), kind))
    }

    /// A dimension with nothing but the fields the struct requires.
    fn dimension() -> crate::Dimension {
        crate::Dimension {
            kind: crate::DimKind::Aligned,
            defpt: cadcraft_geom::Vec3::ZERO,
            text_mid: cadcraft_geom::Vec3::ZERO,
            p13: cadcraft_geom::Vec3::ZERO,
            p14: cadcraft_geom::Vec3::ZERO,
            p15: cadcraft_geom::Vec3::ZERO,
            p16: cadcraft_geom::Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 0.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: cadcraft_geom::Vec3::ZERO,
            overrides: serde_json::Map::new(),
            assoc: Vec::new(),
            marks: crate::DimMarks::default(),
        }
    }

    #[test]
    fn annotation_copy_work_includes_owned_maps_lists_and_strings() {
        let big = "B".repeat(4096);
        let n = big.len();

        // A dimension's style, block name, override JSON (a nested tree) and associative point.
        let mut dm = dimension();
        dm.style = big.clone();
        dm.block = Some(big.clone());
        dm.overrides.insert("note".into(), serde_json::json!({ "rows": [big.clone()], "on": true }));
        dm.assoc.push(crate::DimAssoc { point: big.clone(), handle: crate::Handle(1), snap: crate::AssocSnap::Start });
        let work = charged(EntityKind::Dimension(dm));
        assert!(work >= n * 4, "dimension strings and its override tree are charged: {work} < {}", n * 4);

        // A hatch's pattern, loop vertices and pattern-line dashes.
        let hatch = EntityKind::Hatch(crate::Hatch {
            pattern: big.clone(),
            solid: false,
            loops: vec![crate::HatchLoop {
                vertices: vec![crate::geom::PolyVertex::new(Vec2::ZERO); n / 32 + 1],
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pixel_size: None,
            pattern_lines: vec![crate::library::PatternLine { angle: 0.0, origin: (0.0, 0.0), delta: (0.0, 0.0), dashes: vec![0.0; n / 8 + 1] }],
        });
        let work = charged(hatch);
        assert!(work >= n + n / 32 * 32, "hatch pattern, loops and dashes are charged: {work}");

        // A table's cells, row styles, breaks and data link.
        let table = crate::Table {
            style: big.clone(),
            row_styles: vec![big.clone()],
            cells: vec![vec![crate::TableCell { text: big.clone(), style: big.clone(), formula: Some(big.clone()), ..Default::default() }]],
            breaks: Some(crate::TableBreak {
                enabled: true,
                heights: vec![1.0; n / 8 + 1],
                offsets: vec![Vec2::ZERO; n / 16 + 1],
                ..Default::default()
            }),
            data_link: Some(crate::DataLink { path: big.clone(), start_row: 0 }),
            ..Default::default()
        };
        let work = charged(EntityKind::Table(table));
        assert!(work >= n * 6, "table cells, styles, breaks and data link are charged: {work}");

        // A viewport's layer names.
        let vp = crate::Viewport {
            frozen_layers: vec![big.clone()],
            layer_colors: vec![(big.clone(), crate::color::Color::ByLayer)],
            ..Default::default()
        };
        let work = charged(EntityKind::Viewport(vp));
        assert!(work >= n * 2, "viewport layer names are charged: {work}");

        // A multiline's style, definition strings, element linetype and per-vertex cuts.
        let ml = EntityKind::MLine(crate::MLine {
            style: big.clone(),
            def: crate::MLineStyle {
                name: big.clone(),
                description: big.clone(),
                elements: vec![crate::MLineElement { offset: 0.0, color: crate::color::Color::ByLayer, linetype: big.clone() }],
                ..Default::default()
            },
            scale: 1.0,
            justification: Default::default(),
            closed: false,
            no_start_caps: false,
            no_end_caps: false,
            vertices: vec![crate::MLineVertex { p: cadcraft_geom::Vec3::ZERO, cuts: vec![crate::MLineCut { element: 0, start: 0.0, end: 0.0 }; 8] }],
        });
        let work = charged(ml);
        assert!(work >= n * 4, "multiline strings and nested cuts are charged: {work}");

        // A proxy's type name and raw tags, and an image's path, name and clip points.
        let unknown = crate::Unknown { dxf_type: big.clone(), tags: vec![crate::RawTag { code: 1, value: big.clone() }], graphics: Vec::new() };
        assert!(charged(EntityKind::Unknown(unknown)) >= n * 2, "proxy tags are charged");
        let image = crate::Image { path: big.clone(), name: big.clone(), clip: vec![Vec2::ZERO; n / 16 + 1], ..Default::default() };
        let work = charged(EntityKind::Image(image));
        assert!(work >= n * 2, "image path, name and clip are charged: {work}");

        // A block reference's attributes: tag, value, style, prompt and property strings.
        let ins = crate::Insert {
            block: big.clone(),
            attribs: vec![crate::Attrib {
                tag: big.clone(),
                text: crate::Text {
                    insert: cadcraft_geom::Vec3::ZERO,
                    align_pt: None,
                    height: 1.0,
                    value: big.clone(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: big.clone(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: false,
                prompt: big.clone(),
                props: crate::AttribProps { layer: Some(big.clone()), color: None, linetype: Some(big.clone()), lineweight: None },
                multiline: None,
                modes: Default::default(),
            }],
            ..crate::Insert::default()
        };
        let work = charged(EntityKind::Insert(ins));
        assert!(work >= n * 7, "attribute and reference strings are charged: {work}");
    }

    #[test]
    fn annotation_copy_work_stops_at_the_cap_and_refuses_a_deep_tree() {
        // A large vector is charged from its length in constant work, so the walk passes the cap
        // without reading every element.
        let count = MAX_ANNO_WORK / std::mem::size_of::<Vec2>() + 2;
        let clip = crate::ClipBoundary { points: vec![Vec2::ZERO; count], enabled: true, inverted: false };
        let e = Entity::new(crate::Handle(1), EntityKind::Insert(crate::Insert { clip: Some(clip), ..crate::Insert::default() }));
        let work = anno_work(&e);
        assert!(work >= count * std::mem::size_of::<Vec2>(), "a large vector is charged from its length: {work}");
        assert!(work > MAX_ANNO_WORK, "a large vector passes the cap: {work}");

        // A dimension override tree deeper than the walk bounds is refused, not recursed into
        // without a limit.
        let mut deep = serde_json::Value::Null;
        for _ in 0..MAX_WORK_JSON_DEPTH + 8 {
            deep = serde_json::Value::Array(vec![deep]);
        }
        let mut dm = dimension();
        dm.overrides.insert("deep".into(), deep);
        let work = charged(EntityKind::Dimension(dm));
        assert!(work > MAX_ANNO_WORK, "a deeper JSON tree is refused: {work}");
    }

    #[test]
    fn annotation_copy_work_aggregates_and_stops_before_the_end_of_a_large_list() {
        // Each attribute carries about 24 KiB; 64 of them are well past the cap together, and the
        // visitor must stop while there are still attributes it has not charged.
        let part = "D".repeat(8 * 1024);
        let one = crate::Attrib {
            tag: part.clone(),
            text: crate::Text {
                insert: cadcraft_geom::Vec3::ZERO,
                align_pt: None,
                height: 1.0,
                value: part.clone(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: part.clone(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        };
        let total = 64 * 3 * part.len();
        let work = charged(EntityKind::Insert(crate::Insert { attribs: vec![one; 64], ..crate::Insert::default() }));
        assert!(work > MAX_ANNO_WORK, "the aggregate passes the cap: {work}");
        assert!(work < total, "the visitor stopped before charging every attribute: {work} < {total}");
    }
}
