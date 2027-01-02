//! Point modifiers typed at a point prompt, as in AutoCAD: `FROM` (a base point and an offset),
//! `M2P`/`MTP` (the midpoint between two points), the point filters `.x`, `.y`, `.z`, `.xy`,
//! `.xz`, `.yz`, the angle override `<a`, the object snap overrides (`END`, `MID` … `NON`), the
//! temporary tracking point `TT` and tracking `TK`.
//!
//! A modifier pushes a [`Frame`] onto [`Session::point_mods`]. While frames are pending the
//! session shows their prompt ("Base point:", "<Offset>:", "First point of mid:", ".X of",
//! "(need YZ):") instead of the command's, collects the points they need and finally hands one
//! point to the command. Every point prompt of every command gets them this way, from the command
//! line and in scripts alike, and they nest (`FROM` then `M2P`).

use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::Vec2;

use crate::prompt::{Accept, Input, Prompt};
use crate::snap::{SnapHit, mode};
use crate::{EnteredZ, PointHeight, Result, Session};

/// The most modifiers pending at once (bounds hostile scripts such as `FROM FROM FROM …`).
const MAX_FRAMES: usize = 32;

/// The coordinates a point filter takes from its first point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axes {
    pub x: bool,
    pub y: bool,
    pub z: bool,
}

impl Axes {
    /// `.x`, `.y`, `.z`, `.xy`, `.xz` or `.yz` (case-insensitive).
    pub fn parse(t: &str) -> Option<Axes> {
        let a = match t.to_ascii_lowercase().as_str() {
            ".x" => (true, false, false),
            ".y" => (false, true, false),
            ".z" => (false, false, true),
            ".xy" => (true, true, false),
            ".xz" => (true, false, true),
            ".yz" => (false, true, true),
            _ => return None,
        };
        Some(Axes { x: a.0, y: a.1, z: a.2 })
    }

    fn letters(self, keep: bool) -> String {
        [(self.x, 'X'), (self.y, 'Y'), (self.z, 'Z')].iter().filter(|(on, _)| *on == keep).map(|(_, c)| *c).collect()
    }

    /// The filter as typed: ".XY".
    pub fn name(self) -> String {
        format!(".{}", self.letters(true))
    }

    /// The coordinates still needed: "YZ".
    pub fn need(self) -> String {
        self.letters(false)
    }

    /// The filtered coordinates of `first` with the rest from `second` (Z is not stored: there
    /// is no 3D yet, so a Z taken from either point is dropped).
    pub fn combine(self, first: Vec2, second: Vec2) -> Vec2 {
        Vec2::new(if self.x { first.x } else { second.x }, if self.y { first.y } else { second.y })
    }

    /// [`Axes::combine`] with the coordinates read in the UCS `ucs`, where the user typed and saw
    /// the points: `.X` takes the first point's X along the UCS X axis, not the world's.
    pub fn combine_in(self, ucs: &crate::ucs::UcsFrame, first: Vec2, second: Vec2) -> Vec2 {
        let r = ucs.to_wcs(self.combine(ucs.to_ucs(first), ucs.to_ucs(second)));
        if r.is_finite() { r } else { self.combine(first, second) }
    }
}

/// A pending point modifier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    /// `FROM`: the base point once given, then the offset point.
    From { base: Option<Vec2> },
    /// `M2P`/`MTP`: the first point once given (with its Z), then the second.
    Mid { first: Option<Vec2>, z: EnteredZ },
    /// A point filter: the point to take `keep` from once given, then the rest.
    Filter { keep: Axes, first: Option<Vec2> },
    /// `<a`: the next point lies on the line through `base` in direction `dir` (a unit vector).
    Angle { base: Vec2, dir: Vec2 },
    /// An object snap override for the next point only: one [`mode`] bit, or 0 for `NON` (no
    /// object snap).
    Snap { mode: u32 },
    /// `TT`: the point given is acquired for object snap tracking (it sends alignment paths) and
    /// the prompt below asks again.
    TempTrack,
    /// `TK` (tracking): a run of points, each straight across or up from the one before; Enter
    /// ends it and hands down the last (with its Z).
    Track { last: Option<Vec2>, z: EnteredZ },
}

impl Frame {
    fn holds_height(self) -> bool {
        matches!(self, Self::Mid { first: Some(_), .. } | Self::Track { last: Some(_), .. })
    }

    /// Whether it was given its first point, which `@` is measured from next.
    pub(crate) fn has_point(self) -> bool {
        match self {
            Frame::From { base: p } | Frame::Mid { first: p, .. } | Frame::Filter { first: p, .. } | Frame::Track { last: p, .. } => p.is_some(),
            Frame::Angle { .. } => true,
            Frame::Snap { .. } | Frame::TempTrack => false,
        }
    }
}

/// The object snap overrides and the words they are typed as: any start of a word of three
/// letters or more (`END`, `ENDP`, `endpoint`).
const SNAP_WORDS: [(u32, &[&str]); 15] = [
    (mode::END, &["endpoint"]),
    (mode::MID, &["midpoint"]),
    (mode::CEN, &["center", "centre"]),
    (mode::GCEN, &["gcenter", "gcentre"]),
    (mode::NOD, &["node"]),
    (mode::QUA, &["quadrant"]),
    (mode::INT, &["intersection"]),
    (mode::APP, &["apparent", "appint"]),
    (mode::EXT, &["extension"]),
    (mode::INS, &["insertion"]),
    (mode::PER, &["perpendicular"]),
    (mode::TAN, &["tangent"]),
    (mode::NEA, &["nearest"]),
    (mode::PAR, &["parallel"]),
    (0, &["none"]),
];

/// The object snap override `t` names (`_endp`, `MID`, `non` …): its mode bit, 0 for `NON`.
pub fn parse_snap(t: &str) -> Option<u32> {
    let b = bare(t).to_ascii_lowercase();
    if b.len() < 3 {
        return None;
    }
    SNAP_WORDS.iter().find(|(_, words)| words.iter().any(|w| w.starts_with(&b))).map(|(m, _)| *m)
}

/// The name of a snap mode ("Endpoint"), "None" for 0.
pub fn snap_name(m: u32) -> &'static str {
    mode::ALL.iter().find(|(b, _)| *b == m).map_or("None", |(_, n)| *n)
}

/// The candidate snaps near `cursor` for Tab cycling: the snap [`crate::snap::osnap`] picks
/// first, then every other snap of the modes in `osmode` under the aperture (each endpoint of
/// each object, each intersection …; [`crate::snap::osnap_all`]), best first, without repeats.
pub fn snap_candidates(d: &Drawing, space: &Space, cursor: Vec2, aperture: f64, osmode: u32, base: Option<Vec2>, deferred: bool) -> Vec<SnapHit> {
    snap_candidates_with_frozen(d, space, cursor, aperture, osmode, base, deferred, &[])
}

/// [`snap_candidates`] skipping entities (and block leaves) on `frozen` layers in `space`.
#[allow(clippy::too_many_arguments)]
pub fn snap_candidates_with_frozen(
    d: &Drawing,
    space: &Space,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    frozen: &[String],
) -> Vec<SnapHit> {
    // A base that is not a number would give meaningless perpendiculars and tangents.
    if osmode & !mode::HATCH == 0 || osmode & mode::OFF != 0 || base.is_some_and(|b| !b.is_finite()) {
        return Vec::new();
    }
    let mut out: Vec<SnapHit> = crate::snap::osnap_with_frozen(d, space, cursor, aperture, osmode, base, deferred, frozen).into_iter().collect();
    for h in crate::snap::osnap_all_with_frozen(d, space, cursor, aperture, osmode, base, deferred, frozen) {
        if !out.iter().any(|o| o.same(&h, aperture)) {
            out.push(h);
        }
    }
    out
}

/// Strip the international (`_`) and transparent (`'`) prefixes a modifier may be typed with.
fn bare(t: &str) -> &str {
    t.trim().trim_start_matches(['\'', '_'])
}

/// Whether point modifiers apply at this prompt: it asks for a point that is not an object pick.
pub fn accepts(prompt: &Prompt) -> bool {
    prompt.accept.point && !prompt.picks_objects()
}

/// What became of a point handed to the pending modifiers.
enum Took {
    /// They are done: the command's point.
    Command(Vec2),
    /// The modifier at this place kept it, counted from 1 at the bottom ([`Session::pending_mods`]).
    Modifier(usize),
    /// It was refused, or went on as an input of its own.
    Nothing,
}

impl Session {
    /// The prompt shown while modifiers are pending, built over the command's own prompt.
    pub(crate) fn overlay_prompt(&self, cmd: Prompt) -> Prompt {
        let point = Accept::POINT;
        let off_screen = cmd.off_screen;
        let shown = self.point_mods.iter().fold(cmd, |p, f| match *f {
            Frame::From { base: None } => Prompt::new("Base point", point),
            Frame::From { base: Some(b) } => Prompt::new("<Offset>", point).base(b),
            Frame::Mid { first: None, .. } => Prompt::new("First point of mid", point),
            Frame::Mid { first: Some(f), .. } => Prompt::new("Second point of mid", point).base(f),
            Frame::Filter { keep, first: None } => Prompt::new(format!("{} of", keep.name()), point).base_opt(p.base),
            Frame::Filter { keep, first: Some(_) } => Prompt::new(format!("(need {})", keep.need()), point).base_opt(p.base),
            Frame::TempTrack => Prompt::new("Specify temporary OTRACK point", point),
            Frame::Track { last: None, .. } => Prompt::new("First tracking point", point),
            Frame::Track { last: Some(l), .. } => Prompt::new("Next point (Press ENTER to end tracking)", point).base(l),
            Frame::Angle { .. } | Frame::Snap { mode: 0 } => p,
            // "Endpoint of:", keeping the base and deferral PER/TAN need.
            Frame::Snap { mode } => Prompt { message: format!("{} of", snap_name(mode)), keywords: Vec::new(), default: None, ..p },
        });
        // The modifiers' own points are on the sheet the command's point is for.
        shown.off_screen(off_screen)
    }

    /// The angle of the X axis a point typed now is read along ([`Session::typing_ucs`]).
    fn typing_axis(&self) -> f64 {
        let a = self.typing_ucs().0.rotation();
        if a.is_finite() { a } else { 0.0 }
    }

    /// The object snap override for the next pick ([`Frame::Snap`]): `Some(0)` after `NON`,
    /// `None` when the running object snaps apply. The UI snaps the cursor with it.
    pub fn snap_override(&self) -> Option<u32> {
        match self.point_mods.last() {
            Some(Frame::Snap { mode }) if self.running.is_some() => Some(*mode),
            _ => None,
        }
    }

    /// The last point of the TK run that asks for its next one, also while an object snap override
    /// (`END`) waits for that point. `None` while a LISP routine asks for input: the answer goes to
    /// the routine, and the run waits.
    pub(crate) fn tracking_run_from(&self) -> Option<Vec2> {
        self.running.as_ref()?;
        if self.lisp_prompt().is_some() {
            return None;
        }
        match self.point_mods.iter().rev().find(|f| !matches!(f, Frame::Snap { .. }))? {
            Frame::Track { last, .. } => *last,
            _ => None,
        }
    }

    /// The step a click at `cursor` adds to the TK run, from its last point to the next one.
    pub fn tracking_run(&self, cursor: Vec2) -> Option<(Vec2, Vec2)> {
        let from = self.tracking_run_from()?;
        Some((from, crate::snap::ortho_at(from, cursor, self.typing_axis())))
    }

    /// The modifier `t` names at `prompt`, if any.
    fn parse_modifier(&self, prompt: &Prompt, t: &str) -> Option<Frame> {
        // The command's keywords come first (`cen` is ZOOM's or ARC's Center, `ext` ZOOM's
        // Extents); the `_` and `'` forms (`_cen`) always name the modifier.
        if prompt.match_keyword(t).is_some() && !(prompt.tt_tracks && t.trim().eq_ignore_ascii_case("tt")) {
            return None;
        }
        let b = bare(t);
        if let Some(a) = b.strip_prefix('<') {
            // `<a`, `<<a`, `<<<a`, read like the angle of `@d<a`.
            let (_, angles) = self.typing_ucs();
            let ang = if a.starts_with('<') { angles.direction(&format!("<{a}"))? } else { angles.direction(a)? };
            let dir = Vec2::from_angle(ang);
            let base = prompt.base.unwrap_or(self.last_point);
            return (dir.is_finite() && base.is_finite()).then_some(Frame::Angle { base, dir });
        }
        if let Some(keep) = Axes::parse(b) {
            return Some(Frame::Filter { keep, first: None });
        }
        if let Some(mode) = parse_snap(b) {
            return Some(Frame::Snap { mode });
        }
        let b = b.to_ascii_lowercase();
        match b.as_str() {
            "from" | "fro" => Some(Frame::From { base: None }),
            "m2p" | "mtp" => Some(Frame::Mid { first: None, z: EnteredZ::default() }),
            "tt" => Some(Frame::TempTrack),
            // TK, or TRACKING from three letters (TRA, TRACK).
            "tk" => Some(Frame::Track { last: None, z: EnteredZ::default() }),
            _ if b.len() >= 3 && "tracking".starts_with(&b) => Some(Frame::Track { last: None, z: EnteredZ::default() }),
            _ => None,
        }
    }

    /// A token typed at a point prompt that a modifier handles: a modifier name, or a distance
    /// along an angle override. `None` leaves the token to the usual parsing.
    pub(crate) fn typed_modifier(&mut self, prompt: &Prompt, t: &str) -> Option<Result<()>> {
        if !accepts(prompt) {
            return None;
        }
        if let Some(f) = self.parse_modifier(prompt, t) {
            if self.point_mods.len() >= MAX_FRAMES {
                self.echo("Too many point modifiers.");
                return Some(Ok(()));
            }
            match f {
                Frame::Angle { .. } => self.echo(format!("Angle Override: {}", bare(t).trim_start_matches('<'))),
                // A second snap override replaces the first.
                Frame::Snap { .. } if matches!(self.point_mods.last(), Some(Frame::Snap { .. })) => {
                    self.point_mods.pop();
                }
                _ => {}
            }
            self.point_mods.push(f);
            // An angle override is measured from a point it already has.
            if f.has_point() && !self.points_left_behind() {
                self.note_modifier_space();
            }
            return Some(Ok(()));
        }
        // A distance at "Next point" of TK: straight across or up from the last tracking point,
        // the way the cursor lies from it, at its height.
        if let Some(Frame::Track { last: Some(l), .. }) = self.point_mods.last().copied()
            && self.parse_typed_point(t, self.last_point).is_none()
            && let Some(d) = crate::units::parse_distance(t)
        {
            let ucs = self.typing_axis();
            let dir = (crate::snap::ortho_at(l, self.cursor, ucs) - l).normalized();
            // With the cursor on the tracking point itself: along the UCS X axis, which the point
            // tracking then keeps (world X would be cut short in a turned UCS).
            let dir = if dir == Vec2::ZERO || !dir.is_finite() { Vec2::from_angle(ucs) } else { dir };
            let to = self.input_target();
            let (r, taken) = self.with_tracking_distance_height(|s| s.give_modifier_point(l + dir * d));
            // As for a typed point, which goes through `Session::input`, a routine paused for it carries on, also
            // when the distance is a value of CAL's.
            self.lisp_after_command_input(to, taken);
            return Some(r);
        }
        if let Some(Frame::Angle { base, dir }) = self.point_mods.last().copied() {
            // Typed coordinates are explicit: they win over the override.
            if self.parse_typed_point(t, self.last_point).is_some() {
                self.point_mods.pop();
                return None;
            }
            if let Some(d) = crate::units::parse_distance(t) {
                let to = self.input_target();
                // The override counts as a point of its space only while it waits, so this comes before it is taken.
                let (r, taken) = if self.points_left_behind() {
                    (self.end_left_behind(), Some(0))
                } else {
                    self.point_mods.pop();
                    self.with_tracking_distance_height(|s| s.give_modifier_point(base + dir * d))
                };
                // This is no `Session::input`, which lets a routine paused for the point carry on.
                self.lisp_after_command_input(to, taken);
                return Some(r);
            }
        }
        None
    }

    /// An input while modifiers are pending, and what took it: 0 for the command, or how many modifiers were pending
    /// up to the one that kept it. `None` when nothing did, or when it went on as an input of its own.
    pub(crate) fn modifier_input(&mut self, input: Input) -> (Result<()>, Option<usize>) {
        // The points the modifiers wait with lie in another space: the command ends (#5072).
        if input != Input::Cancel && self.points_left_behind() {
            return (self.end_left_behind(), Some(0));
        }
        // An angle override only constrains a point: anything else goes to the prompt below it.
        if let Some(Frame::Angle { .. }) = self.point_mods.last()
            && !matches!(input, Input::Point(_) | Input::Deferred(_))
        {
            self.point_mods.pop();
            return (self.input(input), None);
        }
        match input {
            Input::Point(p) => self.give_modifier_point(p),
            // A deferred tangent/perpendicular picked under a TAN/PER override.
            Input::Deferred(d) if matches!(self.point_mods.as_slice(), [Frame::Snap { .. }]) => {
                self.clear_point_modifiers();
                (self.input(Input::Deferred(d)), None)
            }
            Input::Deferred(d) => self.give_modifier_point(d.at),
            // Enter ends tracking with its last point; otherwise it drops the modifiers and
            // returns to the command's prompt.
            Input::Enter => match self.point_mods.last().copied() {
                Some(frame @ Frame::Track { last: Some(l), z }) => {
                    self.point_mods.pop();
                    // Enter comes without a Z: the point keeps its own.
                    let height = self.take_modifier_height(frame, z);
                    let before = self.point_z.replace(height);
                    let result = self.give_modifier_point(l);
                    self.point_z = before;
                    result
                }
                _ => {
                    self.clear_point_modifiers();
                    (Ok(()), Some(self.pending_mods() + 1))
                }
            },
            Input::Cancel => {
                self.clear_point_modifiers();
                (self.input(Input::Cancel), None)
            }
            Input::Keyword(_) | Input::Text(_) | Input::Pick(_) => {
                self.echo("Invalid point.");
                (Ok(()), None)
            }
        }
    }

    /// A point given while modifiers are pending: complete the top frame, and when it has its
    /// point, hand that to the frame (or command) below. Also says what took the point, as
    /// [`Self::modifier_input`] counts it.
    fn give_modifier_point(&mut self, p: Vec2) -> (Result<()>, Option<usize>) {
        // The points the modifiers wait with lie in another space: the command ends (#5072).
        if self.points_left_behind() {
            return (self.end_left_behind(), Some(0));
        }
        // The frames below may give the point another Z (a snap's, a midpoint's); the next
        // point starts from the Z it comes with.
        let z = self.point_z;
        let result = match self.modifier_point_frames(p) {
            Ok(Took::Command(p)) => {
                let empty = self.empty_pick;
                self.empty_pick |= self.modified_point_is_undrawn(p);
                let result = self.feed(Some(Input::Point(p)));
                self.empty_pick = empty;
                (result, Some(0))
            }
            Ok(Took::Modifier(depth)) => {
                self.note_modifier_space();
                (Ok(()), Some(depth))
            }
            Ok(Took::Nothing) => (Ok(()), None),
            Err(e) => (Err(e), None),
        };
        self.point_z = z;
        result
    }

    pub(crate) fn clear_point_modifiers(&mut self) {
        self.point_mods.clear();
        self.point_mod_fallbacks.clear();
    }

    fn modifier_height_count(&self) -> usize {
        self.point_mods.iter().filter(|f| f.holds_height()).count()
    }

    fn push_modifier_height(&mut self, frame: Frame) {
        // Count only frames with heights so dropping a snap override cannot shift these entries.
        let slot = self.modifier_height_count();
        self.point_mod_fallbacks.truncate(slot);
        if self.entered_height().snap_fallback {
            self.point_mod_fallbacks.resize(slot, None);
            self.point_mod_fallbacks.push(Some(frame));
        }
        self.point_mods.push(frame);
    }

    fn take_modifier_height(&mut self, frame: Frame, entered: EnteredZ) -> PointHeight {
        let slot = self.modifier_height_count();
        // Public frame values can be replaced. Only the frame that saved a fallback gets it back.
        let snap_fallback = self.point_mod_fallbacks.get(slot) == Some(&Some(frame));
        self.point_mod_fallbacks.truncate(slot);
        PointHeight { entered, snap_fallback }
    }

    /// A distance at TK's "Next point" keeps the saved tracking height. Angle and snap overrides
    /// share that prompt's base. A snap can still supply its own height when it takes the point.
    pub(crate) fn with_tracking_distance_height<R>(&mut self, give: impl FnOnce(&mut Self) -> R) -> R {
        let frame = self.point_mods.iter().rev().copied().find(|f| !matches!(f, Frame::Angle { .. } | Frame::Snap { .. }));
        let Some(frame @ Frame::Track { last: Some(_), z }) = frame else { return give(self) };
        let slot = self.modifier_height_count() - 1;
        let height = PointHeight { entered: z, snap_fallback: self.point_mod_fallbacks.get(slot) == Some(&Some(frame)) };
        let before = self.point_z.replace(height);
        let result = give(self);
        self.point_z = before;
        result
    }

    /// Hands `p` down the pending frames, until one keeps it or the command's point is done.
    fn modifier_point_frames(&mut self, mut p: Vec2) -> Result<Took> {
        if !p.is_finite() {
            self.echo("Invalid point.");
            return Ok(Took::Nothing);
        }
        while let Some(top) = self.point_mods.pop() {
            let depth = self.pending_mods() + 1;
            match top {
                Frame::From { base: None } => {
                    self.point_mods.push(Frame::From { base: Some(p) });
                    // `@dx,dy` at "<Offset>:" is measured from the base point.
                    self.set_last_point_with_height(p, self.entered_height());
                    return Ok(Took::Modifier(depth));
                }
                Frame::Mid { first: None, .. } => {
                    let height = self.entered_height();
                    self.push_modifier_height(Frame::Mid { first: Some(p), z: height.entered });
                    self.set_last_point_with_height(p, height);
                    return Ok(Took::Modifier(depth));
                }
                Frame::Filter { keep, first: None } => {
                    self.point_mods.push(Frame::Filter { keep, first: Some(p) });
                    return Ok(Took::Modifier(depth));
                }
                Frame::TempTrack => {
                    self.tracking.acquire_temporary(p);
                    self.set_last_point_with_height(p, self.entered_height());
                    return Ok(Took::Modifier(depth));
                }
                Frame::Track { last, .. } => {
                    // Each point after the first goes straight across or up from the last one.
                    let q = last.map_or(p, |l| crate::snap::ortho_at(l, p, self.typing_axis()));
                    self.push_modifier_height(Frame::Track { last: Some(q), z: self.entered_height().entered });
                    self.set_last_point_with_height(q, self.entered_height());
                    return Ok(Took::Modifier(depth));
                }
                // The offset point is already measured from the base (`@` reads the last point).
                Frame::From { base: Some(_) } => {}
                Frame::Mid { first: Some(f), z } => {
                    p = (f + p) * 0.5;
                    // Midway in Z too: between two snapped levels, or typed `x,y,z` points.
                    let first = self.take_modifier_height(top, z);
                    let second = self.entered_height();
                    self.point_z = Some(PointHeight {
                        entered: EnteredZ { z: (first.entered.z + second.entered.z) * 0.5, given: first.entered.given && second.entered.given },
                        snap_fallback: first.snap_fallback || second.snap_fallback,
                    });
                }
                Frame::Filter { keep, first: Some(f) } => p = keep.combine_in(&self.typing_ucs().0, f, p),
                Frame::Angle { base, dir } => p = base + dir * (p - base).dot(dir),
                // Nothing is drawn under an uncovered press: no object snap can be found in
                // live geometry; the point keeps the grid snap and ortho the cursor showed.
                Frame::Snap { .. } if self.click_is_empty() || self.modified_point_is_undrawn(p) => {}
                Frame::Snap { mode: 0 } => {}
                Frame::Snap { mode } => {
                    // Snap the point with this mode alone, within the aperture.
                    let prompt = self.current_prompt();
                    let (doc, space, frozen) = {
                        let st = self.state()?;
                        (st.doc.clone(), st.edit_space(), st.viewport_frozen().to_vec())
                    };
                    let aperture = self.pixel_size() * self.settings.aperture.max(1.0);
                    let hatch = if self.settings.osnaphatch { mode::HATCH } else { 0 };
                    let base = prompt.as_ref().and_then(|q| q.base);
                    let deferred = prompt.as_ref().is_some_and(|q| q.deferred);
                    let hit = crate::snap::osnap_with_frozen(&doc, &space, p, aperture, mode | hatch, base, deferred, &frozen);
                    match hit {
                        Some(h) if self.point_mods.is_empty() => return self.input_snapped(h).map(|()| Took::Nothing),
                        Some(h) => {
                            // The Z of what it snapped to, as for a snapped pick (OSNAPZ-aware).
                            self.point_z = self.hit_z(&h);
                            p = h.point;
                        }
                        None => {
                            self.echo(format!("No {} found for specified point.", snap_name(mode)));
                            return Ok(Took::Nothing);
                        }
                    }
                }
            }
        }
        self.clear_point_modifiers();
        Ok(Took::Command(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        let a = Axes::parse(".X").unwrap();
        assert_eq!((a.name().as_str(), a.need().as_str()), (".X", "YZ"));
        assert_eq!(a.combine(Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)), Vec2::new(1.0, 4.0));
        let a = Axes::parse(".yz").unwrap();
        assert_eq!((a.name().as_str(), a.need().as_str()), (".YZ", "X"));
        assert_eq!(a.combine(Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)), Vec2::new(3.0, 2.0));
        assert!(Axes::parse(".5").is_none() && Axes::parse(".w").is_none());
    }

    #[test]
    fn snap_words() {
        for (t, m) in [("END", mode::END), ("_endp", mode::END), ("'_mid", mode::MID), ("cen", mode::CEN), ("gcen", mode::GCEN)] {
            assert_eq!(parse_snap(t), Some(m), "{t}");
        }
        for (t, m) in [("perp", mode::PER), ("Insert", mode::INS), ("appint", mode::APP), ("NON", 0), ("none", 0)] {
            assert_eq!(parse_snap(t), Some(m), "{t}");
        }
        for t in ["en", "endx", "line", "x", "no"] {
            assert_eq!(parse_snap(t), None, "{t}");
        }
    }
}
