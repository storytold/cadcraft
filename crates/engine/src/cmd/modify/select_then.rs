use super::break_join::{join, join_makes_circle};
use super::explode::explode;
use super::transform::{at_elevation, erase, say_skipped, scale_entities, transform_entities, transform_entities_quiet};
use super::{
    Accept, EngineError, EntityKind, Handle, Input, Interactive, Mat3, Prompt, Result, SelOutcome, SelectPhase, Session, Step, Vec2, line,
    mirror_entities, mirror_kind, mirror_size, number, previewed_kind,
};

// ---------------- interactive ----------------

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Op {
    Erase,
    Move,
    Copy,
    Rotate,
    Scale,
    Mirror,
    Explode,
    Join,
}

/// COPY's Array option: asking how many items, then where the second one goes (or, with Fit, the
/// last one).
#[derive(Clone, Copy, PartialEq)]
enum CopyArray {
    Off,
    Count,
    Items { n: u16, fit: bool },
}

/// The most items COPY's Array option makes, the original included, as in AutoCAD.
const MAX_COPY_ITEMS: u16 = 32767;

/// Select objects, then collect the points/values the operation needs.
pub(super) struct SelectThen {
    op: Op,
    sel: SelectPhase,
    objs: Vec<Handle>,
    /// Graph ids accepted alongside the geometry when the command started.
    elements: Vec<i32>,
    pts: Vec<Vec2>,
    /// The base point taken as a displacement (Enter at the second point prompt), worked out when
    /// the base point was entered: typed text is a vector, anything else the point itself. Kept
    /// here because a later point, or an Undo of a placement, changes what the session remembers.
    base_displacement: Option<Vec2>,
    reference: bool,
    /// ROTATE Reference: the reference angle (radians), once known.
    ref_angle: Option<f64>,
    /// ROTATE/SCALE Reference: the new angle/length is given by two points (the `Points` option).
    ref_points: bool,
    /// ROTATE/SCALE Reference: first point of a reference or `Points` pair given by two points.
    ref_from: Option<Vec2>,
    /// SCALE Reference: the reference length, once known.
    ref_len: Option<f64>,
    xy: bool,
    x_factor: Option<f64>,
    copy_mode: bool,
    /// COPY: one copy and done (COPYMODE 1, until the Multiple option), else copies until Exit.
    copy_single: bool,
    /// COPY: the objects each placement made, so Undo takes back the last one.
    copies: Vec<Vec<Handle>>,
    copy_array: CopyArray,
    ask_erase: bool,
    /// JOIN of a single arc or elliptical arc: the prompt asks for arcs to join to it, or cLose.
    join_source: Option<Handle>,
    /// JOIN of arcs that make a circle: asking whether to.
    ask_circle: bool,
    /// SCALE: the extents of what the scale changes ([`Self::measure`]), measured when the selection
    /// is done and again when Copy is chosen, for the size Dynamic Input shows beside the factor and
    /// for reLative's unit.
    extents: Option<cadcraft_geom::Bounds2>,
    /// SCALE reLative, for this run only: a point's factor is measured against the selection
    /// ([`Self::point_unit`]) instead of being its distance from the base point.
    relative: bool,
}

impl SelectThen {
    pub(super) fn new(op: Op) -> Self {
        SelectThen {
            op,
            sel: SelectPhase::default(),
            objs: Vec::new(),
            elements: Vec::new(),
            pts: Vec::new(),
            base_displacement: None,
            reference: false,
            ref_angle: None,
            ref_points: false,
            ref_from: None,
            ref_len: None,
            xy: false,
            x_factor: None,
            copy_mode: false,
            copy_single: false,
            copies: Vec::new(),
            copy_array: CopyArray::Off,
            ask_erase: false,
            join_source: None,
            ask_circle: false,
            extents: None,
            relative: false,
        }
    }
    fn apply(&mut self, s: &mut Session) -> Result<Step> {
        // Immediate operations once selection is done.
        match self.op {
            Op::Erase => {
                erase(s, &self.objs, &self.elements)?;
                Ok(Step::Done)
            }
            Op::Explode => {
                explode(s, &self.objs)?;
                Ok(Step::Done)
            }
            Op::Scale => {
                self.measure(s);
                Ok(Step::Continue)
            }
            Op::Join => {
                if super::break_join::retain_current_space(s, &mut self.objs)? {
                    // After a refusal the next command must not get the objects left out either.
                    s.set_selection(self.objs.clone());
                    // A mixed set reduced to one arc must not turn into a request to close it.
                    if self.objs.len() < 2 {
                        s.echo("Select at least two objects to join.");
                        return Ok(Step::Done);
                    }
                }
                if let [h] = self.objs[..]
                    && s.doc()?.entity(h).is_some_and(|e| crate::cmd::modify2::closed_kind(&e.kind).is_some())
                {
                    self.join_source = Some(h);
                    return Ok(Step::Continue);
                }
                self.join_now(s)
            }
            _ => Ok(Step::Continue),
        }
    }

    /// The preview with the cursor at `c` and the base point at `base`.
    fn preview_from(&self, s: &Session, base: Vec2, c: Vec2) -> Vec<EntityKind> {
        if self.xy {
            return Vec::new();
        }
        let (m, rubber_from) = match self.op {
            Op::Move | Op::Copy => (Mat3::translate(c - base), base),
            Op::Rotate => (Mat3::rotate_about(base, base.angle_to(c)), base),
            Op::Scale if !self.reference => (Mat3::scale_about(base, self.preview_factor(base, c)), base),
            Op::Scale => match self.scale_reference_factor(base, c) {
                Some((f, from)) => (Mat3::scale_about(base, f), from),
                None => return self.ref_from.map(|a| vec![line(a, c)]).unwrap_or_default(),
            },
            Op::Mirror => match self.mirror_end(c) {
                Some(end) => (Mat3::mirror(base, end), base),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        let Ok(d) = s.doc() else { return Vec::new() };
        let mut out: Vec<EntityKind> = self
            .objs
            .iter()
            .take(500)
            .filter_map(|h| d.entity(*h))
            .map(|e| {
                if self.op == Op::Mirror {
                    // A degenerate line (Mat3::mirror's identity) reflects nothing, so it lays nothing out.
                    let mut k = previewed_kind(d, e, s.anno_view());
                    mirror_kind(&mut k, &m, mirror_size(d, e, &m).as_ref());
                    k
                } else {
                    let mut k = e.kind.clone();
                    k.transform(&m);
                    k
                }
            })
            .collect();
        if !self.ask_erase {
            out.push(line(rubber_from, c));
        }
        out
    }
    /// The drag with the cursor at `c` and the base point at `base`.
    fn drag_from(&self, s: &Session, base: Vec2, c: Vec2) -> Option<crate::prompt::Drag> {
        if self.xy {
            return None;
        }
        let (matrix, rubber_from) = match self.op {
            Op::Move | Op::Copy => (Mat3::translate(c - base), base),
            Op::Rotate => (Mat3::rotate_about(base, base.angle_to(c)), base),
            Op::Scale if !self.reference => (Mat3::scale_about(base, self.preview_factor(base, c)), base),
            Op::Scale => {
                let (f, from) = self.scale_reference_factor(base, c)?;
                (Mat3::scale_about(base, f), from)
            }
            Op::Mirror => (Mat3::mirror(base, self.mirror_end(c)?), base),
            _ => return None,
        };
        let mut extra = if self.ask_erase { Vec::new() } else { vec![line(rubber_from, c)] };
        if self.op != Op::Mirror {
            return Some(crate::prompt::Drag { handles: self.objs.clone(), matrix, extra, clipboard: false });
        }
        // Readable text and unchanged hatch directions cannot be drawn by reflecting their
        // already-rendered primitives: preview those objects individually, the rest on the GPU.
        let d = s.try_doc()?;
        let mut handles = Vec::with_capacity(self.objs.len());
        let mut individual = 0;
        for h in &self.objs {
            let Some(e) = d.entity(*h) else { continue };
            if !needs_mirror_preview(&e.kind) {
                handles.push(*h);
            } else if individual < MAX_MIRROR_OBJECT_PREVIEW {
                individual += 1;
                let mut k = previewed_kind(d, e, s.anno_view());
                // A degenerate line (Mat3::mirror's identity) reflects nothing, so it lays nothing out.
                mirror_kind(&mut k, &matrix, mirror_size(d, e, &matrix).as_ref());
                extra.push(k);
            }
        }
        Some(crate::prompt::Drag { handles, matrix, extra, clipboard: false })
    }

    /// SCALE: the factor a point `c` gives with the base point at `base`, dragged, picked or typed:
    /// its distance from the base, or after reLative that distance over [`Self::point_unit`].
    fn drag_factor(&self, base: Vec2, c: Vec2) -> f64 {
        scale_drag_factor(self.point_unit(base), base, c)
    }

    /// SCALE: the distance from `base` that gives a point a factor of 1, after reLative only
    /// ([`scale_point_unit`]).
    fn point_unit(&self, base: Vec2) -> Option<f64> {
        scale_point_unit(self.relative, self.extents, base)
    }

    /// SCALE: the factor the preview and the drag are drawn at with the cursor at `c`
    /// ([`scale_preview_factor`]).
    fn preview_factor(&self, base: Vec2, c: Vec2) -> f64 {
        scale_preview_factor(self.point_unit(base), base, c)
    }

    /// SCALE: measure the extents of what the scale changes ([`selection_extents`]): the objects not
    /// on a locked layer, or all of them once Copy makes copies.
    fn measure(&mut self, s: &Session) {
        self.extents = s.try_doc().and_then(|d| selection_extents(d, &self.objs, self.copy_mode));
    }

    /// SCALE: the width and height of the selection's extents, for Dynamic Input.
    fn extents_size(&self) -> Option<[f64; 2]> {
        extents_size(self.extents)
    }

    /// COPY's prompt once the base point is known, as AutoCAD 2024 asks it.
    fn copy_prompt(&self, base: Option<Vec2>) -> Prompt {
        match self.copy_array {
            CopyArray::Count => Prompt::new("Enter number of items to array", Accept::NUMBER),
            CopyArray::Items { fit: false, .. } => Prompt::new("Specify second point", Accept::POINT).kw(&["Fit"]).base_opt(base),
            CopyArray::Items { fit: true, .. } => Prompt::new("Specify second point", Accept::POINT).kw(&["Array"]).base_opt(base),
            CopyArray::Off if self.copies.is_empty() => {
                Prompt::new("Specify second point", Accept::POINT).kw(&["Array"]).default("use first point as displacement").base_opt(base)
            }
            CopyArray::Off => Prompt::new("Specify second point", Accept::POINT).kw(&["Array", "Exit", "Undo"]).default("Exit").base_opt(base),
        }
    }

    /// COPY once the base point is known (AutoCAD 2024, measured): a point places a copy; Enter
    /// at the first prompt copies by the base point taken as a displacement, and after a copy
    /// ends the command; Array asks for a number of items, the original included, then puts
    /// them a second point apart (or, with Fit, spread up to it, Enter keeping them at the
    /// base); Undo takes back the last placement. One placement ends a single-copy COPY.
    fn copy_input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(base) = self.pts.first().copied() else { return Ok(Step::Continue) };
        let placed = match (self.copy_array, i) {
            (CopyArray::Count, Input::Enter) => return self.copy_done(s),
            (CopyArray::Count, i) => {
                // A whole number as typed, from 2 to 32767 whatever the selection: AutoCAD 2024 takes
                // +3 and 03 here, refuses 4.0, 1e1, 8/2, 1', 3", 50002 and a point, and doesn't
                // apply MAXARRAY (with MAXARRAY 100000, four lines and 26000 items made 104000
                // lines; measured).
                let n = match i {
                    Input::Text(t) => t.trim().parse::<u16>().ok().filter(|v| (2..=MAX_COPY_ITEMS).contains(v)),
                    _ => None,
                }
                .ok_or_else(|| EngineError::Other(format!("Requires an integer between 2 and {MAX_COPY_ITEMS}.")))?;
                // Not AutoCAD's: the copies (items after the first, times the objects) stay within
                // ARRAY's own limit, whatever MAXARRAY says, so a large selection can't run out of
                // memory.
                let copies = u64::from(n - 1).saturating_mul(u64::try_from(self.objs.len()).unwrap_or(u64::MAX));
                if copies > cadcraft_doc::MAX_ARRAY_ITEMS {
                    return Err(EngineError::Other(format!(
                        "The array would create {copies} objects; the limit is {}. Use fewer items or select fewer objects.",
                        cadcraft_doc::MAX_ARRAY_ITEMS
                    )));
                }
                self.copy_array = CopyArray::Items { n, fit: false };
                return Ok(Step::Continue);
            }
            (CopyArray::Items { n, fit }, Input::Keyword(kw)) if kw == if fit { "Array" } else { "Fit" } => {
                self.copy_array = CopyArray::Items { n, fit: !fit };
                return Ok(Step::Continue);
            }
            (CopyArray::Items { n, fit }, i @ (Input::Point(_) | Input::Enter)) => {
                let p = if let Input::Point(p) = i { p } else { base };
                let step = if fit { (p - base) * (1.0 / f64::from(n - 1)) } else { p - base };
                self.copy_array = CopyArray::Off;
                say_skipped(s, &self.objs);
                let mut made = Vec::new();
                for k in 1..n {
                    match transform_entities_quiet(s, &self.objs, &Mat3::translate(step * f64::from(k)), true) {
                        Ok(hs) => made.extend(hs),
                        Err(e) => {
                            // The items made so far are a placement Undo takes back.
                            self.copies.push(made);
                            return Err(e);
                        }
                    }
                }
                made
            }
            (CopyArray::Off, Input::Keyword(kw)) if kw == "Array" => {
                self.copy_array = CopyArray::Count;
                return Ok(Step::Continue);
            }
            (CopyArray::Off, Input::Keyword(kw)) if kw == "Undo" => {
                if let Some(last) = self.copies.pop() {
                    let d = s.doc_mut()?;
                    for h in last {
                        d.remove_entity(h);
                    }
                    if self.copies.is_empty() {
                        s.echo("Command has been completely undone.");
                    }
                }
                return Ok(Step::Continue);
            }
            (CopyArray::Off, Input::Keyword(kw)) if kw == "Exit" => return self.copy_done(s),
            (CopyArray::Off, Input::Enter) if !self.copies.is_empty() => return self.copy_done(s),
            (CopyArray::Off, Input::Enter) => {
                let d = self.base_displacement.unwrap_or(base);
                transform_entities(s, &self.objs, &Mat3::translate(d), true)?;
                return self.copy_done(s);
            }
            (CopyArray::Off, Input::Point(p)) => transform_entities(s, &self.objs, &Mat3::translate(p - base), true)?,
            _ => return Ok(Step::Continue),
        };
        self.copies.push(placed);
        if self.copy_single {
            return self.copy_done(s);
        }
        Ok(Step::Continue)
    }

    fn copy_done(&mut self, s: &mut Session) -> Result<Step> {
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// JOIN the selected objects and report what they became. Arcs that make a circle ask first,
    /// as AutoCAD 2024 does.
    fn join_now(&mut self, s: &mut Session) -> Result<Step> {
        if join_makes_circle(s, &self.objs) {
            self.ask_circle = true;
            return Ok(Step::Continue);
        }
        self.join_apply(s)
    }

    fn join_apply(&mut self, s: &mut Session) -> Result<Step> {
        match join(s, &self.objs) {
            Ok(h) => {
                // Objects outside the joined chain are kept, so count only the ones JOIN consumed
                // (and the source object an ellipse or spline join keeps).
                let d = s.doc()?;
                let n = self.objs.iter().filter(|o| d.entity(**o).is_none() || h == Some(**o)).count();
                let what = match h.and_then(|h| d.entity(h)).map(|e| &e.kind) {
                    Some(EntityKind::Spline(_)) => "spline",
                    Some(EntityKind::Ellipse(_)) => "ellipse",
                    Some(EntityKind::Line(_)) => "line",
                    Some(EntityKind::Arc(_)) => "arc",
                    Some(EntityKind::Circle(_)) => "circle",
                    _ => "polyline",
                };
                s.echo(format!("{n} objects joined into 1 {what}"))
            }
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }

    /// JOIN of a single arc or elliptical arc: more arcs picked join to it on Enter, cLose makes
    /// it its circle or full ellipse.
    fn join_source_input(&mut self, s: &mut Session, src: Handle, i: Input) -> Result<Step> {
        match i {
            Input::Keyword(k) if k == "cLose" => {
                let ellipse = matches!(s.doc()?.entity(src).map(|e| &e.kind), Some(EntityKind::Ellipse(_)));
                crate::cmd::modify2::join_close(s, &[src])?;
                s.echo(if ellipse { "The elliptical arc is now an ellipse." } else { "The arc is now a circle." });
                Ok(Step::Done)
            }
            Input::Point(p) => {
                if let Some(h) = crate::cmd::curves::pick_at(s, p)
                    && !self.objs.contains(&h)
                {
                    self.objs.push(h);
                }
                Ok(Step::Continue)
            }
            Input::Enter => self.join_now(s),
            _ => Ok(Step::Continue),
        }
    }

    /// SCALE Reference: reference length (typed, or two points), then new length (typed, a point
    /// measured from the base point, or two points after `Points`). The scale factor is new length /
    /// reference length.
    fn scale_reference(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(base) = self.pts.first().copied() else { return Ok(Step::Done) };
        if matches!(&i, Input::Keyword(k) if k == "Copy") {
            self.copy_mode = true;
            s.echo("Scaling a copy of the selected objects.");
            return Ok(Step::Continue);
        }
        let Some(r) = self.ref_len else {
            match (self.ref_from, i) {
                (None, Input::Point(p)) => self.ref_from = Some(p),
                (None, Input::Text(t)) => self.ref_len = Some(require_length(number(&t))?),
                (None, Input::Enter) => self.ref_len = Some(1.0),
                (Some(a), Input::Point(p)) => {
                    self.ref_len = Some(require_length(Some(a.dist(p)))?);
                    self.ref_from = None;
                }
                (_, Input::Enter) => return Ok(Step::Done),
                _ => {}
            }
            return Ok(Step::Continue);
        };
        match (self.ref_points, self.ref_from, i) {
            (false, _, Input::Keyword(k)) if k == "Points" => {
                self.ref_points = true;
                self.ref_from = None;
                Ok(Step::Continue)
            }
            (false, _, Input::Point(p)) => self.scale_by(s, base, base.dist(p) / r),
            (false, _, Input::Text(t)) => {
                let n = require_length(number(&t))?;
                self.scale_by(s, base, n / r)
            }
            (true, None, Input::Point(p)) => {
                self.ref_from = Some(p);
                Ok(Step::Continue)
            }
            (true, Some(a), Input::Point(p)) => {
                let n = require_length(Some(a.dist(p)))?;
                self.scale_by(s, base, n / r)
            }
            (_, _, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }

    /// The prompt while SCALE Reference collects its lengths.
    fn scale_reference_prompt(&self) -> Prompt {
        let base = self.pts.first().copied();
        match (self.ref_len, self.ref_points, self.ref_from) {
            (None, _, None) => Prompt::new("Specify reference length", Accept::POINT_OR_NUMBER).kw(&["Copy"]).default("1"),
            (None, _, Some(p)) | (Some(_), true, Some(p)) => Prompt::new("Specify second point", Accept::POINT).base(p),
            (Some(_), false, _) => Prompt::new("Specify new length", Accept::POINT_OR_NUMBER).kw(&["Points", "Copy"]).base_opt(base).distance(),
            (Some(_), true, None) => Prompt::new("Specify first point", Accept::POINT),
        }
    }

    /// Live factor and rubber-band anchor while SCALE Reference previews with the cursor at `c`.
    fn scale_reference_factor(&self, base: Vec2, c: Vec2) -> Option<(f64, Vec2)> {
        match (self.ref_len, self.ref_points, self.ref_from) {
            (Some(r), false, _) => positive_length(Some(base.dist(c) / r)).map(|f| (f, base)),
            (Some(r), true, Some(a)) => positive_length(Some(a.dist(c) / r)).map(|f| (f, a)),
            _ => None,
        }
    }

    /// ROTATE Reference: reference angle (typed, or two points), then the new angle (typed, a
    /// point measured from the base point, or two points after `Points`). The objects turn by the
    /// new angle minus the reference angle.
    fn rotate_reference(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(base) = self.pts.first().copied() else { return Ok(Step::Done) };
        let au = s.angle_settings();
        let angle = |t: &str| au.direction(t).filter(|a| a.is_finite()).ok_or_else(|| EngineError::Other("Requires an angle or point.".into()));
        let two_points = |a: Vec2, p: Vec2| {
            if a.near(p, 1e-12) { Err(EngineError::Other("The two points must differ.".into())) } else { Ok(a.angle_to(p)) }
        };
        let Some(r) = self.ref_angle else {
            match (self.ref_from, i) {
                (None, Input::Point(p)) => self.ref_from = Some(p),
                (None, Input::Text(t)) => self.ref_angle = Some(angle(&t)?),
                (None, Input::Enter) => self.ref_angle = Some(0.0),
                (Some(a), Input::Point(p)) => {
                    self.ref_angle = Some(two_points(a, p)?);
                    self.ref_from = None;
                }
                _ => {}
            }
            return Ok(Step::Continue);
        };
        let new = match (self.ref_points, self.ref_from, i) {
            (false, _, Input::Keyword(k)) if k == "Points" => {
                self.ref_points = true;
                return Ok(Step::Continue);
            }
            (false, _, Input::Point(p)) => base.angle_to(p),
            (false, _, Input::Text(t)) => angle(&t)?,
            (false, _, Input::Enter) => 0.0,
            (true, None, Input::Point(p)) => {
                self.ref_from = Some(p);
                return Ok(Step::Continue);
            }
            (true, Some(a), Input::Point(p)) => two_points(a, p)?,
            _ => return Ok(Step::Continue),
        };
        transform_entities(s, &self.objs, &Mat3::rotate_about(base, new - r), self.copy_mode)?;
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// The prompt while ROTATE Reference collects its angles.
    fn rotate_reference_prompt(&self) -> Prompt {
        match (self.ref_angle, self.ref_points, self.ref_from) {
            (None, _, None) => Prompt::new("Specify the reference angle", Accept::POINT_OR_NUMBER).default("0"),
            (None, _, Some(p)) | (Some(_), true, Some(p)) => Prompt::new("Specify second point", Accept::POINT).base(p),
            (Some(_), false, _) => {
                Prompt::new("Specify the new angle", Accept::POINT_OR_NUMBER).kw(&["Points"]).default("0").base_opt(self.pts.first().copied())
            }
            (Some(_), true, None) => Prompt::new("Specify first point", Accept::POINT),
        }
    }

    /// Rubber band while ROTATE Reference collects its angles: the objects turned to the cursor
    /// once the reference angle is known, else the line from the first point.
    fn rotate_reference_preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let (Some(base), Ok(d)) = (self.pts.first().copied(), s.doc()) else { return Vec::new() };
        match (self.ref_angle, self.ref_points, self.ref_from) {
            (Some(r), false, _) => {
                let m = Mat3::rotate_about(base, base.angle_to(c) - r);
                let mut out: Vec<EntityKind> = self
                    .objs
                    .iter()
                    .take(500)
                    .filter_map(|h| d.entity(*h))
                    .map(|e| {
                        let mut k = e.kind.clone();
                        k.transform(&m);
                        k
                    })
                    .collect();
                out.push(line(base, c));
                out
            }
            (_, _, Some(a)) => vec![line(a, c)],
            _ => Vec::new(),
        }
    }

    fn scale_by(&mut self, s: &mut Session, base: Vec2, f: f64) -> Result<Step> {
        let f = require_length(Some(f))?;
        // The next SCALE offers this factor.
        s.last_used.scale_factor = f;
        scale_entities(s, &self.objs, at_elevation(s, base), f, self.copy_mode)?;
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// The second point of MIRROR's line: the cursor while it is picked, then the picked point,
    /// so the mirrored copy stays on screen at "Erase source objects?" (#2667).
    fn mirror_end(&self, cursor: Vec2) -> Option<Vec2> {
        if self.ask_erase { self.pts.get(1).copied() } else { Some(cursor) }
    }
}

/// Objects MIRROR must preview individually: readable text and hatches retaining fill direction.
fn needs_mirror_preview(k: &EntityKind) -> bool {
    match k {
        EntityKind::Insert(i) => !i.attribs.is_empty(),
        EntityKind::Hatch(h) => !h.solid || h.gradient.is_some(),
        k => matches!(
            k,
            EntityKind::Text(_)
                | EntityKind::AttDef(_)
                | EntityKind::MText(_)
                | EntityKind::Dimension(_)
                | EntityKind::MLeader(_)
                | EntityKind::Table(_)
                | EntityKind::Tolerance(_)
        ),
    }
}

/// Objects transformed for each frame of a MIRROR preview (on the CPU); more are not drawn.
const MAX_MIRROR_OBJECT_PREVIEW: usize = 1000;

/// The factor SCALE's preview is drawn at where a picked point would be refused
/// ([`SelectThen::preview_factor`]): the selection shrunk almost to the base point.
const REFUSED_PICK_PREVIEW_FACTOR: f64 = 1e-9;

/// A unit radius ([`scale_unit_radius`]) up to this many machine epsilons of the base point's
/// largest coordinate (at least 1), 64 to 128 units in its last place, is rounding, not a size: a
/// point object a rounding error away from a base point computed or snapped to it. That is about
/// 1.4e-14 near the origin and 0.014 a million million units out.
const UNIT_RADIUS_ROUNDING_EPSILONS: f64 = 64.0;

/// A scale factor given by a point (SCALE, the `** SCALE **` grip mode, MOCORO's Scale): the
/// factor the point `c` gives with the base point at `base`, dragged, picked or typed: its
/// distance from the base, or that distance over `unit` when there is one ([`scale_point_unit`]).
pub(crate) fn scale_drag_factor(unit: Option<f64>, base: Vec2, c: Vec2) -> f64 {
    let d = base.dist(c);
    unit.map_or(d, |r| d / r)
}

/// The factor a scale preview and drag are drawn at with the cursor at `c`: the factor a pick
/// there applies, unchanged (any [`scale_drag_factor`] that [`positive_length`] accepts), or
/// [`REFUSED_PICK_PREVIEW_FACTOR`] where a pick would be refused (the cursor on the base point, a
/// factor too small for [`positive_length`], or one not finite), so that the preview is still
/// drawn. That fallback is larger than the smallest factors a pick accepts, so the preview jumps
/// up in size as the cursor enters the refused zone around the base point.
pub(crate) fn scale_preview_factor(unit: Option<f64>, base: Vec2, c: Vec2) -> f64 {
    positive_length(Some(scale_drag_factor(unit, base, c))).unwrap_or(REFUSED_PICK_PREVIEW_FACTOR)
}

/// The distance from `base` that gives a point a scale factor of 1: after the reLative option
/// (`relative`), the unit radius ([`scale_unit_radius`]) of the selection's `extents`, so its
/// farthest corner gives 1 whatever the drawing's units and size. Otherwise, or with no unit
/// radius, there is none, and a point's factor is its distance from the base.
pub(crate) fn scale_point_unit(relative: bool, extents: Option<cadcraft_geom::Bounds2>, base: Vec2) -> Option<f64> {
    if relative { scale_unit_radius(extents, base) } else { None }
}

/// The reLative option's unit ([`scale_point_unit`]): the distance from `base` to the farthest
/// corner of the selection's `extents`, unless there are none, or it is not finite or no more
/// than rounding (the selection is a point at the base point, or a rounding error away from it).
/// The extents run along the world axes (and text boxes are estimated), so for a selection turned
/// off those axes that corner can lie outside the objects.
pub(crate) fn scale_unit_radius(extents: Option<cadcraft_geom::Bounds2>, base: Vec2) -> Option<f64> {
    let r = extents?.corners().iter().map(|c| base.dist(*c)).fold(0.0, f64::max);
    let rounding = UNIT_RADIUS_ROUNDING_EPSILONS * f64::EPSILON * base.x.abs().max(base.y.abs()).max(1.0);
    (r.is_finite() && r > rounding).then_some(r)
}

/// The width and height of a selection's `extents`, for Dynamic Input at a scale factor prompt.
pub(crate) fn extents_size(extents: Option<cadcraft_geom::Bounds2>) -> Option<[f64; 2]> {
    extents.map(|b| [b.width(), b.height()])
}

/// The extents of the objects `hs` that a scale changes and that are still in the drawing, when not
/// empty (a selection of nothing but construction lines has none). An edit in place leaves an
/// object on a locked layer alone, so it is left out here too, unless the edit makes `copy`ies
/// (a copy of a locked object is scaled). One block-bounds cache serves the whole selection.
pub(crate) fn selection_extents(d: &cadcraft_doc::Drawing, hs: &[Handle], copy: bool) -> Option<cadcraft_geom::Bounds2> {
    let mut cache = cadcraft_doc::BlockBoundsCache::default();
    let b = hs
        .iter()
        .filter_map(|h| d.entity(*h))
        .filter(|e| copy || !d.layer(&e.common.layer).is_some_and(|l| l.locked))
        .fold(cadcraft_geom::Bounds2::EMPTY, |b, e| b.union(&cadcraft_doc::entity_bounds_cached(d, e, 0, &mut cache)));
    (!b.is_empty()).then_some(b)
}

/// A finite length greater than zero (rejects 0, negatives, NaN and infinity).
fn positive_length(v: Option<f64>) -> Option<f64> {
    v.filter(|f| f.is_finite() && *f > 1e-12)
}

/// The factor SCALE applies for a typed factor `f` (or the last one, on Enter): `f` when it is
/// finite and above 1e-12 ([`positive_length`], the rule a picked factor must meet too). A typed
/// factor above zero but not above 1e-12 ends SCALE and leaves the objects as they are.
pub fn applied_scale_factor(f: f64) -> Option<f64> {
    positive_length(Some(f))
}

/// [`positive_length`], or the error that makes the prompt ask again.
fn require_length(v: Option<f64>) -> Result<f64> {
    positive_length(v).ok_or_else(|| EngineError::Other("Requires a positive number.".into()))
}

impl Interactive for SelectThen {
    fn name(&self) -> &'static str {
        match self.op {
            Op::Erase => "ERASE",
            Op::Move => "MOVE",
            Op::Copy => "COPY",
            Op::Rotate => "ROTATE",
            Op::Scale => "SCALE",
            Op::Mirror => "MIRROR",
            Op::Explode => "EXPLODE",
            Op::Join => "JOIN",
        }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        // Parameters or actions picked in the Block Editor are a selection for MOVE and ERASE.
        if matches!(self.op, Op::Move | Op::Erase) {
            if s.settings.pickfirst {
                self.elements = s.picked_elements();
                if !self.elements.is_empty() && !self.sel.done {
                    self.sel.picked = s.selection();
                    self.sel.done = true;
                }
            } else if !s.picked_elements().is_empty() {
                s.pick_elements(&[], false)?;
            }
        }
        if self.sel.done {
            self.objs = self.sel.picked.clone();
            return self.apply(s);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if !self.sel.done {
            // EXPLODE can take every proxy of the drawing at once.
            return if self.op == Op::Explode { self.sel.prompt().kw(&["PRoxies"]) } else { self.sel.prompt() };
        }
        if self.ask_erase {
            return Prompt::new("Erase source objects?", Accept::TEXT).kw(&["Yes", "No"]).default("No");
        }
        if self.ask_circle {
            return Prompt::new("Combined arc segments form a circle.  Convert to circle?", crate::cmd::curves::KW).kw(&["Yes", "No"]).default("Yes");
        }
        if let Some(src) = self.join_source {
            let ellipse = s.doc().is_ok_and(|d| matches!(d.entity(src).map(|e| &e.kind), Some(EntityKind::Ellipse(_))));
            let msg = if ellipse { "Select elliptical arcs to join to source" } else { "Select arcs to join to source" };
            return Prompt::new(msg, Accept::POINT).kw(&["cLose"]);
        }
        let k = self.pts.len();
        if self.xy {
            return Prompt::new(if self.x_factor.is_none() { "Enter X scale factor" } else { "Enter Y scale factor" }, Accept::NUMBER);
        }
        let base = self.pts.first().copied();
        if self.op == Op::Scale && self.reference {
            return self.scale_reference_prompt();
        }
        if self.op == Op::Rotate && self.reference {
            return self.rotate_reference_prompt();
        }
        match (self.op, k) {
            (Op::Move | Op::Copy, 0) => Prompt::new("Specify base point", Accept::POINT).kw(&["Displacement"]),
            (Op::Move, _) => Prompt::new("Specify second point or <use first point as displacement>", Accept::POINT).base_opt(base),
            (Op::Copy, _) => self.copy_prompt(base),
            (Op::Rotate | Op::Scale, 0) => Prompt::new("Specify base point", Accept::POINT),
            // ROTATE and SCALE offer the angle/factor used last time.
            (Op::Rotate, _) => {
                let (au, ap) = s.try_doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
                // Offered as it would be typed: clockwise is positive when ANGDIR is 1.
                let a = if s.angle_settings().clockwise { -s.last_used.rotate_angle } else { s.last_used.rotate_angle };
                Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER)
                    .kw(&["Copy", "Reference"])
                    .default(crate::units::format_angle(a, au, ap))
                    .base_opt(base)
            }
            (Op::Scale, _) => Prompt::new("Specify scale factor", Accept::POINT_OR_NUMBER)
                .kw(&["Copy", "Reference", "reLative", "Xy"])
                .default(format!("{:.4}", s.last_used.scale_factor))
                .base_opt(base)
                .factor(self.extents_size())
                .factor_unit(base.and_then(|b| self.point_unit(b))),
            (Op::Mirror, 0) => Prompt::new("Specify first point of mirror line", Accept::POINT),
            (Op::Mirror, _) => Prompt::new("Specify second point of mirror line", Accept::POINT).base_opt(base),
            _ => Prompt::new("", Accept::POINT),
        }
    }
    /// Advance the selected transform command, applying MIRROR fill policy at commit.
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if !self.sel.done {
            if self.op == Op::Explode && matches!(&i, Input::Keyword(k) if k == "PRoxies") {
                let n = super::explode::explode_proxies(s, super::explode::ProxyAs::Objects)?;
                s.set_selection(Vec::new());
                s.echo(format!("{n} proxy objects exploded."));
                return Ok(Step::Done);
            }
            match self.sel.feed(s, &i)? {
                SelOutcome::More => return Ok(Step::Continue),
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => {
                    self.objs = hs;
                    return self.apply(s);
                }
            }
        }
        // No leaves every arc as it is (AutoCAD 2024, measured).
        if self.ask_circle {
            return match &i {
                Input::Keyword(k) if k == "No" => Ok(Step::Done),
                Input::Keyword(_) | Input::Enter => self.join_apply(s),
                _ => Err(EngineError::Other("Invalid option keyword.".into())),
            };
        }
        if let Some(src) = self.join_source {
            return self.join_source_input(s, src, i);
        }
        if self.ask_erase {
            let yes = matches!(&i, Input::Keyword(k) if k == "Yes") || matches!(&i, Input::Text(t) if t.trim().to_ascii_lowercase().starts_with('y'));
            let (a, b) = (self.pts[0], self.pts[1]);
            mirror_entities(s, &self.objs, &Mat3::mirror(a, b), !yes)?;
            s.set_selection(Vec::new());
            return Ok(Step::Done);
        }
        let k = self.pts.len();
        if self.op == Op::Scale && self.reference {
            return self.scale_reference(s, i);
        }
        if self.op == Op::Rotate && self.reference {
            return self.rotate_reference(s, i);
        }
        if self.xy {
            let Input::Text(t) = i else { return Err(EngineError::Other("Requires a positive number.".into())) };
            let v = super::scale_xy::factor(number(&t).unwrap_or_default())?;
            if let Some(x) = self.x_factor {
                super::scale_xy::apply(s, &self.objs, self.pts[0], x, v, self.copy_mode)?;
                s.set_selection(Vec::new());
                return Ok(Step::Done);
            }
            self.x_factor = Some(v);
            return Ok(Step::Continue);
        }
        match (self.op, k, i) {
            (Op::Scale, 1, Input::Keyword(kw)) if kw.eq_ignore_ascii_case("xy") => {
                self.xy = true;
                Ok(Step::Continue)
            }
            (_, _, Input::Keyword(kw)) if kw == "Copy" => {
                self.copy_mode = true;
                if self.op == Op::Scale {
                    self.measure(s);
                }
                s.echo("Rotating/scaling a copy of the selected objects.");
                Ok(Step::Continue)
            }
            (Op::Scale | Op::Rotate, 1, Input::Keyword(kw)) if kw == "Reference" => {
                self.reference = true;
                Ok(Step::Continue)
            }
            (Op::Scale, 1, Input::Keyword(kw)) if kw == "reLative" => {
                self.relative = true;
                if self.point_unit(self.pts[0]).is_some() {
                    s.echo("A point's factor is now measured against the selection: the farthest corner of its extents gives 1.");
                } else {
                    s.echo("The selection has no size to measure against: a point's factor stays its distance from the base point.");
                }
                Ok(Step::Continue)
            }
            (_, 0, Input::Point(p)) => {
                self.base_displacement = Some(s.first_point_as_displacement(p));
                self.pts.push(p);
                Ok(Step::Continue)
            }
            (Op::Move, 1, Input::Point(p)) => {
                let d = p - self.pts[0];
                transform_entities(s, &self.objs, &Mat3::translate(d), false)?;
                s.move_block_elements(&self.elements, d)?;
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (Op::Move, 1, Input::Enter) => {
                let d = self.base_displacement.unwrap_or(self.pts[0]);
                transform_entities(s, &self.objs, &Mat3::translate(d), false)?;
                s.move_block_elements(&self.elements, d)?;
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (Op::Copy, _, i) => self.copy_input(s, i),
            (Op::Rotate, 1, inp @ (Input::Point(_) | Input::Text(_) | Input::Enter)) => {
                let a = match inp {
                    Input::Point(p) => self.pts[0].angle_to(p),
                    Input::Text(t) => s
                        .angle_settings()
                        .rotation(&t)
                        .filter(|a| a.is_finite())
                        .ok_or_else(|| EngineError::Other("Requires an angle or point.".into()))?,
                    _ => s.last_used.rotate_angle,
                };
                s.last_used.rotate_angle = a;
                transform_entities(s, &self.objs, &Mat3::rotate_about(self.pts[0], a), self.copy_mode)?;
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (Op::Scale, 1, inp @ (Input::Point(_) | Input::Text(_) | Input::Enter)) => {
                let f = match inp {
                    Input::Point(p) => require_length(Some(self.drag_factor(self.pts[0], p)))?,
                    Input::Text(t) => {
                        number(&t).filter(|f| f.is_finite() && *f > 0.0).ok_or_else(|| EngineError::Other("Requires a positive number.".into()))?
                    }
                    _ => s.last_used.scale_factor,
                };
                if let Some(f) = applied_scale_factor(f) {
                    s.last_used.scale_factor = f;
                    scale_entities(s, &self.objs, at_elevation(s, self.pts[0]), f, self.copy_mode)?;
                }
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (Op::Mirror, 1, Input::Point(p)) => {
                if p.near(self.pts[0], cadcraft_geom::EPS) {
                    return Err(EngineError::Other("Mirror line points must differ.".into()));
                }
                self.pts.push(p);
                self.ask_erase = true;
                Ok(Step::Continue)
            }
            (_, _, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    /// Build bounded transform previews, retaining readable text and hatch fill directions.
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.op == Op::Rotate && self.reference {
            return self.rotate_reference_preview(s, c);
        }
        if !self.sel.done {
            return Vec::new();
        }
        let Some(base) = self.pts.first().copied() else { return Vec::new() };
        self.preview_from(s, base, c)
    }
    /// Separate shared GPU transforms from objects that need an individual MIRROR preview.
    fn drag(&self, s: &Session, c: Vec2) -> Option<crate::prompt::Drag> {
        if (self.op == Op::Rotate && self.reference) || !self.sel.done {
            return None;
        }
        let base = self.pts.first().copied()?;
        self.drag_from(s, base, c)
    }
    /// SCALE at "Specify scale factor": the factor a pick at the cursor would apply, which is the
    /// factor the preview is drawn at. Where a pick would be refused there is none, and the preview
    /// is drawn at [`scale_preview_factor`]'s fallback.
    fn live_factor(&self, _s: &Session, c: Vec2) -> Option<f64> {
        if self.op != Op::Scale || self.xy || self.reference || !self.sel.done || self.pts.len() != 1 {
            return None;
        }
        positive_length(Some(self.drag_factor(self.pts[0], c)))
    }
}

/// MOVE and COPY: [`SelectThen`], plus the Displacement option at the base point prompt
/// (the keyword, or Enter): the typed point is the displacement itself.
pub(super) struct DisplaceM {
    inner: SelectThen,
    displacement: bool,
    /// COPY's mOde option: asking Single or Multiple.
    ask_mode: bool,
    /// A perpendicular or tangent picked at the base point prompt, waiting for the second point
    /// it is measured from (#3481), as LINE's first point does.
    deferred_base: Option<crate::snap::Deferred>,
    /// The last second point gave the deferred base no perpendicular foot or tangent point: the
    /// prompt says so and asks for another.
    no_base_from_second: bool,
}

impl DisplaceM {
    pub(super) fn new(op: Op) -> Self {
        DisplaceM { inner: SelectThen::new(op), displacement: false, ask_mode: false, deferred_base: None, no_base_from_second: false }
    }
    /// At "Specify base point": objects selected, no point yet.
    fn at_base(&self) -> bool {
        self.inner.sel.done && self.inner.pts.is_empty() && !self.displacement && self.deferred_base.is_none()
    }
    /// The base a deferred perpendicular or tangent `d` resolves to from the second point `p`:
    /// the foot of the perpendicular from `p`, or the tangent point seen from it.
    fn resolve_base(d: crate::snap::Deferred, p: Vec2) -> Option<Vec2> {
        crate::snap::resolve_deferred(crate::snap::LineEnd::Deferred(d), crate::snap::LineEnd::Point(p)).map(|(base, _)| base)
    }
    /// The second point after a deferred base: the base is resolved from it, then the point
    /// moves or copies the objects as if the base had been picked (COPY keeps the base).
    /// Enter ends the command with nothing moved or copied: without a base there is no first
    /// point to use as the displacement (#3693). Anything else, or a point the base cannot be
    /// resolved from, asks again; the prompt then says why ([`Self::second_point_prompt`]), so the
    /// text reaches the user translated.
    fn second_point_after_deferred(&mut self, s: &mut Session, d: crate::snap::Deferred, i: Input) -> Result<Step> {
        let p = match i {
            Input::Point(p) => p,
            Input::Enter => return self.inner.copy_done(s),
            Input::Keyword(k) if k == "Exit" => return self.inner.copy_done(s),
            _ => return Ok(Step::Continue),
        };
        let Some(base) = Self::resolve_base(d, p) else {
            self.no_base_from_second = true;
            return Ok(Step::Continue);
        };
        self.no_base_from_second = false;
        self.deferred_base = None;
        self.inner.pts.push(base);
        self.inner.input(s, Input::Point(p))
    }
    /// The second point prompt after the deferred base `d`. Each message is a whole English
    /// sentence, the key the interface translates the prompt by.
    fn second_point_prompt(&self, d: crate::snap::Deferred) -> Prompt {
        let message = match (self.no_base_from_second, d.mode == crate::snap::mode::TAN) {
            (false, _) => "Specify second point",
            (true, true) => "No tangent from that point. Specify another second point",
            (true, false) => "No perpendicular from that point. Specify another second point",
        };
        Prompt::new(message, Accept::POINT).kw(&["Exit"]).default("Exit")
    }
    /// The deferred base resolved from the cursor `c`, for the preview.
    fn preview_base(&self, c: Vec2) -> Option<Vec2> {
        Self::resolve_base(self.deferred_base?, c)
    }
}

impl Interactive for DisplaceM {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.inner.copy_single = self.inner.op == Op::Copy && s.settings.copymode;
        self.inner.begin(s)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.displacement {
            return Prompt::new("Specify displacement", Accept::POINT).default("0,0").displacement();
        }
        if self.ask_mode {
            let current = if s.settings.copymode { "Single" } else { "Multiple" };
            return Prompt::new("Enter a copy mode option", crate::cmd::curves::KW).kw(&["Single", "Multiple"]).default(current);
        }
        if self.at_base() {
            // COPY: mOde sets COPYMODE; Multiple, offered while it is single, copies until Exit
            // this once.
            let kw: &[&str] = match self.inner.op {
                Op::Copy if self.inner.copy_single => &["Displacement", "mOde", "Multiple"],
                Op::Copy => &["Displacement", "mOde"],
                _ => &["Displacement"],
            };
            return Prompt::new("Specify base point", Accept::POINT).kw(kw).default("Displacement").deferred();
        }
        if let Some(d) = self.deferred_base {
            return self.second_point_prompt(d);
        }
        self.inner.prompt(s)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.displacement {
            let d = match i {
                Input::Point(p) => p,
                Input::Enter => Vec2::ZERO,
                _ => return Ok(Step::Continue),
            };
            if d != Vec2::ZERO {
                transform_entities(s, &self.inner.objs, &Mat3::translate(d), self.inner.op == Op::Copy)?;
                if self.inner.op == Op::Move {
                    s.move_block_elements(&self.inner.elements, d)?;
                }
            }
            s.set_selection(Vec::new());
            return Ok(Step::Done);
        }
        if self.ask_mode {
            match &i {
                Input::Keyword(k) if k == "Single" || k == "Multiple" => s.settings.copymode = k == "Single",
                Input::Enter => {}
                _ => return Ok(Step::Continue),
            }
            // The mode shown is the mode this COPY runs in, Enter keeping it.
            self.inner.copy_single = s.settings.copymode;
            self.ask_mode = false;
            return Ok(Step::Continue);
        }
        if let Some(d) = self.deferred_base {
            return self.second_point_after_deferred(s, d, i);
        }
        if self.at_base()
            && let Input::Deferred(d) = i
        {
            self.deferred_base = Some(d);
            return Ok(Step::Continue);
        }
        if self.at_base() && (matches!(&i, Input::Enter) || matches!(&i, Input::Keyword(k) if k == "Displacement")) {
            self.displacement = true;
            return Ok(Step::Continue);
        }
        if self.at_base() && self.inner.op == Op::Copy {
            match &i {
                Input::Keyword(k) if k == "mOde" => {
                    self.ask_mode = true;
                    return Ok(Step::Continue);
                }
                Input::Keyword(k) if k == "Multiple" => {
                    self.inner.copy_single = false;
                    return Ok(Step::Continue);
                }
                _ => {}
            }
        }
        self.inner.input(s, i)
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.displacement {
            return Vec::new();
        }
        if self.deferred_base.is_some() {
            return self.preview_base(c).map(|base| self.inner.preview_from(s, base, c)).unwrap_or_default();
        }
        self.inner.preview(s, c)
    }
    fn drag(&self, s: &Session, c: Vec2) -> Option<crate::prompt::Drag> {
        if self.displacement {
            return None;
        }
        if self.deferred_base.is_some() {
            return self.inner.drag_from(s, self.preview_base(c)?, c);
        }
        self.inner.drag(s, c)
    }
}
