use super::{Bounds2, Drawing, Entity, Handle, Input, Result, Session, Space, Vec2, Vec3, cmd, select};
use cadcraft_doc::EntityKind;
use cadcraft_geom::Mat4;

impl Session {
    // ---------------- picking without a command ----------------

    /// Drop an open selection window and the state of the press that opened it, without
    /// selecting anything. Used when the presented view no longer covers its corner.
    pub fn cancel_window(&mut self) {
        self.pending_window = None;
        self.idle_press_state = None;
    }

    /// Open a selection window with one corner at `corner`, for press-and-drag selection
    /// (AutoCAD's PICKDRAG = 2: a drag opens the window wherever it starts, even over an object;
    /// the next point, where the drag ends, closes it). Only while objects are being selected: no
    /// command running, or a command asking for objects. Returns whether a window was opened.
    pub fn begin_window(&mut self, corner: Vec2) -> bool {
        // The drag comes after the value the frames are working out: that value answers its
        // prompt first, and may be the corner of a window of its own or end the command.
        self.lisp_settle_answer();
        let during_command = self.running.is_some();
        // A release still to come from an earlier press is not for this window.
        self.idle_press_state = None;
        if !self.settings.pickdrag || !corner.is_finite() || (during_command && !self.current_prompt().is_some_and(|p| p.accept.select)) {
            return false;
        }
        let window = self.fresh_window(corner, during_command);
        self.pending_window = Some(window);
        true
    }

    /// Whether a selection window from `corner` to `p` is a crossing window: it was dragged
    /// leftwards on screen (in a twisted view, not along the drawing's X axis).
    pub fn window_is_crossing(&self, corner: Vec2, p: Vec2) -> bool {
        let twist = self.state().map_or(0.0, |st| st.view().twist);
        (p - corner).rotate(twist).x < 0.0
    }

    /// The corners, in drawing coordinates, of the selection window dragged from `corner` to `p`:
    /// a rectangle aligned with the screen, so in a twisted view it is turned in the drawing.
    pub fn window_corners(&self, corner: Vec2, p: Vec2) -> [Vec2; 4] {
        let twist = self.state().map_or(0.0, |st| st.view().twist);
        let d = (p - corner).rotate(twist);
        [Vec2::new(0.0, 0.0), Vec2::new(d.x, 0.0), d, Vec2::new(0.0, d.y)].map(|v| corner + v.rotate(-twist))
    }

    /// The area of a selection window dragged from `corner` to `p`. At a twist that is a whole
    /// number of quarter turns the window on screen is exactly the box between the two corners;
    /// at any other twist it is a turned rectangle.
    fn drag_window_area(&self, corner: Vec2, p: Vec2) -> select::SelectArea {
        let twist = self.state().map_or(0.0, |st| st.view().twist);
        // The rounding a twist set as an angle in degrees carries.
        let quarter_turns = twist / std::f64::consts::FRAC_PI_2;
        if !twist.is_finite() || (quarter_turns - quarter_turns.round()).abs() < 1e-9 {
            select::SelectArea::Box(Bounds2::new(corner, p))
        } else {
            select::SelectArea::Polygon(self.window_corners(corner, p).to_vec())
        }
    }

    /// The objects a selection window dragged from `corner` to `p` takes: what its area
    /// ([`Self::drag_window_area`]) takes.
    pub(super) fn drag_window_hits(&self, corner: Vec2, p: Vec2) -> Result<Vec<Handle>> {
        let crossing = self.window_is_crossing(corner, p);
        let (space, frozen) = (self.space(), self.viewport_frozen());
        Ok(match self.drag_window_area(corner, p) {
            select::SelectArea::Box(bx) => select::select_window_in(&*self.pick_doc()?, &space, frozen, bx, crossing),
            select::SelectArea::Polygon(_) => {
                select::select_turned_window_in(&*self.pick_doc()?, &space, frozen, &self.window_corners(corner, p), crossing)
            }
        })
    }

    /// A click with no command running: [`Self::idle_press`], then [`Self::idle_release`].
    pub fn idle_click(&mut self, p: Vec2, shift: bool) -> Result<()> {
        self.idle_press(p, shift)?;
        self.idle_release();
        Ok(())
    }

    /// The press that opened a selection window with no command running came up as a click and not
    /// as a drag. The window waits for its other corner; with PICKDESELECT on, no Shift at the press
    /// and objects selected, the click clears the selection instead. Nothing is cleared when input
    /// since the press changed the selection or the active document, or another press or drag came.
    pub fn idle_release(&mut self) {
        let Some((uid, selected)) = self.idle_press_state.take() else { return };
        if self.settings.pickdeselect
            && self.state().is_ok_and(|st| st.uid == uid && st.selection == selected)
            && self.running.is_none()
            && self.pending_window.as_ref().is_some_and(|w| !w.during_command)
            && !self.selection().is_empty()
        {
            self.pending_window = None;
            self.set_selection(Vec::new());
        }
    }

    /// A press with no command running: pick/toggle objects or start a selection window.
    ///
    /// PICKADD on (the default): picks add to the selection and Shift removes. PICKADD off: each pick
    /// replaces the selection and Shift adds (Shift+pick on a selected object removes it).
    pub fn idle_press(&mut self, p: Vec2, shift: bool) -> Result<()> {
        // A click comes after the value the frames are working out, as every input does.
        self.lisp_settle_answer();
        self.idle_press_state = None;
        let space = self.space();
        let pickadd = self.settings.pickadd;
        if let Some(pw) = self.pending_window.take() {
            let hits = self.drag_window_hits(pw.corner, p)?;
            let hs = cmd::groups::expand(self, hits.clone());
            let before = if pickadd || shift { self.stored_selection() } else { Vec::new() };
            let mut sel = before.clone();
            let removing = shift && pickadd;
            if removing {
                sel.retain(|h| !hs.contains(h));
            } else {
                sel.extend(hs);
            }
            if pickadd || shift {
                self.select_keeping_windows(sel);
            } else {
                self.set_selection(sel);
            }
            // STRETCH stretches only the objects the window hit; the rest of their groups come
            // into the selection and move whole.
            if !removing {
                let area = self.drag_window_area(pw.corner, p);
                self.state_mut()?.add_window(area, hits, &before);
            }
            return Ok(());
        }
        let ap = self.pixel_size() * self.settings.pickbox.max(1.0) * 1.5;
        match self.pick_here(&space, p, ap)? {
            Some(h) => self.idle_pick(h, shift),
            None => {
                let window = self.fresh_window(p, false);
                self.pending_window = Some(window);
                if !shift {
                    self.idle_press_state = self.state().ok().map(|st| (st.uid, st.selection.clone()));
                }
            }
        }
        Ok(())
    }

    /// A press with no command running where nothing is presented to pick, as on an unrendered
    /// part of the active viewport: a coverage miss, so it does nothing (it must not open an
    /// implied window from a hit that was never confirmed), and an open window is cancelled
    /// instead of completed against geometry the viewport has not drawn.
    pub fn idle_press_empty(&mut self, _p: Vec2, _shift: bool) -> Result<()> {
        self.lisp_settle_answer();
        self.idle_press_state = None;
        self.pending_window = None;
        Ok(())
    }

    /// A click with no command running where nothing is presented to pick: [`Self::idle_press_empty`],
    /// then [`Self::idle_release`].
    pub fn idle_click_empty(&mut self, p: Vec2, shift: bool) -> Result<()> {
        self.idle_press_empty(p, shift)?;
        self.idle_release();
        Ok(())
    }

    /// A press at `p` that must not pick an object there (an unrendered part of the active
    /// viewport): with nothing waiting it is [`Self::idle_click_empty`]; at a command or Lisp
    /// prompt its pick is empty, so a Lisp routine answers or reports a missed pick and a
    /// single-object command sees no hit without testing live geometry. At a selection prompt it
    /// starts no implied window and cancels any open one instead of completing it against live
    /// geometry.
    pub fn click_empty(&mut self, p: Vec2, shift: bool) -> Result<()> {
        if self.running.is_none() && self.lisp_prompt().is_none() {
            return self.idle_click_empty(p, shift);
        }
        self.lisp_settle_answer();
        if self.lisp_prompt().is_none() && self.select_mode.is_none() && self.current_prompt().is_some_and(|q| q.accept.select) {
            // A coverage miss is not a confirmed empty hit: it starts no implied window (which a
            // drag would complete against live geometry the viewport has not drawn), and it
            // cancels an open window instead of completing it against that geometry.
            self.pending_window = None;
            self.idle_press_state = None;
            return Ok(());
        }
        self.empty_pick = true;
        let r = self.input(Input::Point(p));
        self.empty_pick = false;
        r
    }

    /// A point clicked where the viewport has not drawn the model around it: point modifiers
    /// that snap (`END`, `MID`…) skip live geometry, as the cursor preview did, and the point
    /// keeps the grid snap and ortho the cursor showed. Explicit typed points never come here.
    pub fn input_point_empty(&mut self, p: Vec2) -> Result<()> {
        // Resolve a value the frames are working out before marking the press, so its nested
        // input cannot clear the mark before this point reaches the command.
        self.lisp_settle_answer();
        self.empty_pick = true;
        let r = self.input(Input::Point(p));
        self.empty_pick = false;
        r
    }

    /// Whether this input is the press [`Session::click_empty`] or [`Session::input_point_empty`]
    /// sent for an area the active viewport has not drawn yet.
    pub(crate) fn click_is_empty(&self) -> bool {
        self.empty_pick
    }

    /// An idle click that picked `h`, with [`Self::idle_press`]'s PICKADD and Shift rules.
    fn idle_pick(&mut self, h: Handle, shift: bool) {
        let pickadd = self.settings.pickadd;
        // With group selection the object's selectable groups come (or go) with it.
        let hs = cmd::groups::expand(self, vec![h]);
        let mut sel = if pickadd || shift { self.stored_selection() } else { Vec::new() };
        let had = sel.contains(&h);
        if shift && (pickadd || had) {
            sel.retain(|x| !hs.contains(x));
        } else if !had {
            sel.extend(hs);
        }
        if pickadd || shift {
            self.select_keeping_windows(sel);
        } else {
            self.set_selection(sel);
        }
    }

    /// Whether a click at `p` selects objects by picking: no command running, or a command at
    /// "Select objects" with no selection window or typed mode under way.
    pub fn click_picks(&self) -> bool {
        self.pending_window.is_none()
            && match self.running.as_ref() {
                None => self.lisp_prompt().is_none(),
                Some(r) => self.select_mode.is_none() && r.machine.prompt(self).accept.select,
            }
    }

    /// The objects under the pick box at `p` when selection cycling is on and more than one is
    /// there: what a click at `p` would choose between.
    fn cycling_hits(&self, p: Vec2) -> Vec<Handle> {
        if !self.settings.selection_cycling {
            return Vec::new();
        }
        let hs = self.pick_candidates(p);
        if hs.len() > 1 { hs } else { Vec::new() }
    }

    /// Every object under the pick box at `p`, nearest first, when a click there picks objects
    /// (empty otherwise): what Shift+Space steps the highlight through.
    pub fn pick_candidates(&self, p: Vec2) -> Vec<Handle> {
        if !self.click_picks() {
            return Vec::new();
        }
        let ap = self.pixel_size() * self.settings.pickbox.max(1.0) * 1.5;
        let Some(d) = self.pick_doc_for_screen(true).ok() else { return Vec::new() };
        select::pick_all_in_filter(&d, &self.space(), self.viewport_frozen(), p, ap, self.view_pick_filter.as_deref())
    }

    /// Whether selection cycling marks `p` with its badge (SELECTIONCYCLING 1 or 2): overlapping
    /// objects a click there would choose between.
    pub fn cycling_badge(&self, p: Vec2) -> bool {
        self.settings.selection_cycling_display >= 1 && !self.cycling_hits(p).is_empty()
    }

    /// The objects a click at `p` lists to choose from (SELECTIONCYCLING 2), nearest first; empty
    /// when the click should pick as usual.
    pub fn cycling_candidates(&self, p: Vec2) -> Vec<Handle> {
        if self.settings.selection_cycling_display < 2 {
            return Vec::new();
        }
        self.cycling_hits(p)
    }

    /// Pick `h` from the selection cycling list, as a click on it alone would have: into the
    /// command at "Select objects", else into the selection (Shift as for [`Self::idle_press`]).
    pub fn pick_cycled(&mut self, h: Handle, shift: bool) -> Result<()> {
        // Whether a command takes the pick is known once the value the frames are working out
        // has answered its prompt: that value can end the command.
        self.lisp_settle_answer();
        // The list may be older than an undo or an erase.
        if self.doc()?.entity(h).is_none() {
            return Ok(());
        }
        if self.running.is_some() {
            let hs = cmd::groups::expand(self, vec![h]);
            return self.input(Input::Pick(hs));
        }
        self.idle_pick(h, shift);
        Ok(())
    }

    /// Remember the selection used by a command as "Previous".
    pub fn remember_selection(&mut self, sel: &[Handle]) {
        if let Ok(st) = self.state_mut() {
            st.previous_selection = sel.to_vec();
        }
    }

    // ---------------- one object by name ----------------

    /// Give the running command an object by name, as AutoLISP's `command` does with an entity
    /// name or an `entsel` list (name and point). A prompt picking one object with a point
    /// (BREAK's "Select object", MEASURE's "Select object to measure"…) takes the point, and a
    /// pick there finds that object ([`Session::pick_object`]) wherever it lies. A bare name
    /// stands at the object's DXF group 10 point (a line's start, a circle's centre, a
    /// polyline's first vertex), the point AutoCAD picks it at. The name holds for that input
    /// only: a later pick at the same point finds what lies there. Other prompts take the object
    /// as a pick.
    pub fn input_object(&mut self, h: Handle, at: Option<Vec2>) -> Result<()> {
        // What the prompt takes is read once the value the frames are working out has answered
        // its own prompt: the object is for the prompt after it.
        self.lisp_settle_answer();
        let one = self.current_prompt().is_some_and(|p| p.accept.point && !p.accept.select && p.picks_objects());
        let p = if one { at.or_else(|| self.doc().ok().and_then(|d| group_10(d, d.entity(h)?))) } else { None };
        let Some(p) = p.filter(|p| p.is_finite()) else { return self.input(Input::Pick(vec![h])) };
        self.pick_hint = Some((h, p));
        let r = self.input(Input::Point(p));
        self.pick_hint = None;
        r
    }

    /// The object a prompt picking one object finds at `p` in `space`: the one named for that
    /// point ([`Session::input_object`]), which is none when it lies in another space, else the
    /// object under `p` within `aperture`. Inside an MSPACE viewport a pick in model space finds
    /// what that viewport draws: not the objects on the layers frozen in it.
    pub fn pick_object(&self, space: &Space, p: Vec2, aperture: f64) -> Result<Option<Handle>> {
        let d = self.doc()?;
        if self.click_is_empty() {
            return Ok(None);
        }
        if let Some((h, q)) = self.pick_hint
            && q == p
        {
            return Ok((d.space_of(h).as_ref() == Some(space)).then_some(h));
        }
        self.pick_here(space, p, aperture)
    }
}

/// An object's DXF group 10 point: the first point of its entity list, or its first grip where
/// entity lists are not built in. An arc's is its centre as the drawing holds it: the writer gives
/// one facing down as seen from below, which is not where the arc lies.
pub(crate) fn group_10(d: &Drawing, e: &Entity) -> Option<Vec2> {
    if let cadcraft_doc::EntityKind::Arc(a) = &e.kind {
        return Some(a.center.xy());
    }
    let Some(codec) = cmd::file::entity_codec() else { return e.kind.grips().first().copied() };
    let (_, tags) = (codec.groups)(d, e);
    let i = tags.iter().position(|t| t.code == 10)?;
    let y = tags.get(i + 1).filter(|t| t.code == 20)?;
    let p = Vec2::new(tags[i].value.as_f64(), y.value.as_f64());
    // A circle, arc, solid or trace in a tilted plane is listed in that plane's own coordinates, with
    // its normal (210): the point the pick stands at is the world one.
    if !matches!(e.kind, EntityKind::Circle(_) | EntityKind::Arc(_) | EntityKind::Solid(_) | EntityKind::Trace(_)) {
        return Some(p);
    }
    let get = |code: i32| tags.iter().find(|t| t.code == code).map(|t| t.value.as_f64());
    let (Some(nx), Some(ny), Some(nz)) = (get(210), get(220), get(230)) else { return Some(p) };
    let z = tags.get(i + 2).filter(|t| t.code == 30).map_or(0.0, |t| t.value.as_f64());
    let w = Mat4::ocs(Vec3::new(nx, ny, nz)).apply(Vec3::new(p.x, p.y, z));
    Some(Vec2::new(w.x, w.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::file::{EntityCodec, set_entity_codec};
    use serde_json::json;

    #[test]
    fn a_tilted_circle_is_named_at_its_world_centre() {
        set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(3.0, -5.0, 4.0), radius: 2.0 })).unwrap();
        let d = s.doc().unwrap();
        let mut e = (**d.entity(h).unwrap()).clone();
        // Plane normal (0,-1,0): object (3,4,5) is world (3,-5,4).
        e.common.extrusion = Vec3::new(0.0, -1.0, 0.0);
        let p = group_10(d, &e).unwrap();
        assert!((p.x - 3.0).abs() < 1e-9 && (p.y + 5.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn an_empty_click_answers_prompts_as_a_miss_without_a_window() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.cmdline("(setq picked (entsel))").unwrap();
        assert!(s.prompting());
        s.click_empty(Vec2::new(5.0, 0.0), false).unwrap();
        assert!(s.prompting(), "the routine still waits for a pick");
        assert!(s.pending_window.is_none(), "a Lisp pick does not open a selection window");
        assert!(s.log.iter().any(|l| l.contains("Missed, try again.")), "{:?}", s.log);

        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.start("break").unwrap();
        s.click_empty(Vec2::new(5.0, 0.0), false).unwrap();
        assert!(s.prompting(), "BREAK asks for its object again after a miss");
        assert!(s.pending_window.is_none());
        assert!(s.selection().is_empty(), "the uncovered point did not pick the line");
        assert!(s.log.iter().any(|l| l.contains("*Invalid selection*")), "{:?}", s.log);

        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.start("select").unwrap();
        s.click_empty(Vec2::new(5.0, 0.0), false).unwrap();
        assert!(s.pending_window.is_none(), "an uncovered press at Select objects does not open an implied window");
        assert!(s.running.is_some(), "the selection command still waits");

        let mut s = Session::new();
        s.click_empty(Vec2::new(5.0, 0.0), false).unwrap();
        assert!(s.pending_window.is_none(), "an uncovered idle click does not open an implied window");
    }

    /// A coverage miss while a selection window or typed selection mode is collecting cancels the
    /// window or drops the point instead of completing against live geometry.
    #[test]
    fn an_uncovered_press_cancels_an_open_window_instead_of_selecting_unseen_geometry() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.idle_press(Vec2::new(-1.0, -1.0), false).unwrap();
        assert!(s.pending_window.is_some());
        s.idle_press_empty(Vec2::new(11.0, 1.0), false).unwrap();
        assert!(s.pending_window.is_none(), "the coverage miss cancelled the window");
        assert!(s.selection().is_empty(), "the coverage miss selected live geometry: {:?}", s.selection());

        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.start("select").unwrap();
        s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
        assert!(s.pending_window.is_some());
        s.input_point_empty(Vec2::new(11.0, 1.0)).unwrap();
        assert!(s.pending_window.is_none(), "the coverage miss cancelled the command's window");
        assert!(s.selection().is_empty(), "the coverage miss selected live geometry: {:?}", s.selection());
        assert!(s.running.is_some(), "the selection command still waits");

        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.start("select").unwrap();
        s.input(Input::Keyword("Window".into())).unwrap();
        s.input(Input::Point(Vec2::new(-1.0, -1.0))).unwrap();
        s.input_point_empty(Vec2::new(11.0, 1.0)).unwrap();
        assert!(s.selection().is_empty(), "the coverage miss selected live geometry: {:?}", s.selection());
        assert_eq!(s.select_mode.as_ref().map(|m| m.pts.len()), Some(1), "the coverage miss dropped the point, keeping the typed mode waiting");
        assert!(s.running.is_some(), "the selection command still waits for a drawn point");
    }

    /// A coverage miss at TRIM/EXTEND's object prompt does not start a fence or crossing stage
    /// against live geometry: the command stays at the same pick prompt.
    #[test]
    fn an_uncovered_press_does_not_start_a_trim_or_extend_fence_or_crossing() {
        for command in ["trim", "extend"] {
            for mode in [0, 1] {
                let mut s = Session::new();
                s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
                s.doc_mut().unwrap().header.set_i64("TRIMEXTENDMODE", mode);
                s.cmdline(command).unwrap();
                if mode == 0 {
                    // Standard mode starts by choosing cutting/boundary edges; Enter takes all.
                    s.input(Input::Enter).unwrap();
                }
                let before = s.current_prompt().map(|p| p.message);
                assert!(before.as_deref().is_some_and(|m| m.starts_with("Select object to")), "{command} {mode}: {before:?}");
                s.input_point_empty(Vec2::new(-50.0, -50.0)).unwrap();
                let after = s.current_prompt().map(|p| p.message);
                assert_eq!(after, before, "{command} {mode}: the uncovered press started a fence or crossing");
                assert!(s.running.is_some(), "{command} {mode}: the command ended");
            }
        }
    }

    #[test]
    fn an_empty_point_only_marks_the_press_not_the_routine_it_resumes() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.cmdline(r#"(progn (getpoint) (command "_.BREAK" '(5 0) '(6 0)))"#).unwrap();
        assert!(s.prompting(), "the routine waits for its point");
        s.input_point_empty(Vec2::new(1.0, -1.0)).unwrap();
        assert!(s.running.is_none(), "the resumed routine's command finished: {:?}", s.log);
        assert!(!s.log.iter().any(|l| l.contains("*Invalid selection*")), "{:?}", s.log);
    }

    /// A routine resumed by a real screen point uses its own coordinates for subsequent picks.
    #[test]
    fn a_resumed_lisp_routine_does_not_inherit_screen_pick_coverage() {
        let mut s = Session::new();
        s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        s.cmdline(r#"(progn (getpoint) (command "_.BREAK" '(5 0) '(6 0)))"#).unwrap();
        s.set_view_pick_filter(Some(std::sync::Arc::new(crate::ViewPickFilter { handles: Default::default(), coverage: None })));
        s.set_screen_pointer(true);
        s.input(Input::Point(Vec2::new(1.0, -1.0))).unwrap();
        assert!(s.screen_pointer_input(), "the routine returned to the caller's pointer scope");
        assert!(s.running.is_none(), "{:?}", s.log);
        assert_eq!(s.doc().unwrap().model.iter().count(), 2, "the explicit pick split the line");
    }

    /// Even when the raw click was covered, the point filter can produce a point out of coverage.
    #[test]
    fn a_screen_point_filter_cannot_start_a_trim_fence_in_an_undrawn_area() {
        let mut s = Session::new();
        s.doc_mut().unwrap().header.set_i64("TRIMEXTENDMODE", 1);
        s.start("trim").unwrap();
        let pick_prompt = s.prompt_text();
        s.cmdline(".x 20,0").unwrap();
        s.set_view_pick_filter(Some(std::sync::Arc::new(crate::ViewPickFilter {
            handles: Default::default(),
            coverage: Some([Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]),
        })));
        s.set_screen_pointer(true);
        s.input(Input::Point(Vec2::ZERO)).unwrap();
        assert_eq!(s.prompt_text(), pick_prompt, "the filtered point outside coverage must not start a fence");
    }

    /// A blank click must not add to or complete any TRIM/EXTEND area selection.
    #[test]
    fn an_undrawn_point_does_not_advance_trim_area_selection() {
        for (mode, option) in [(1, Some("Crossing")), (1, Some("Fence")), (1, None), (0, None)] {
            let mut s = Session::new();
            s.doc_mut().unwrap().header.set_i64("TRIMEXTENDMODE", mode);
            s.start("trim").unwrap();
            if mode == 0 {
                s.input(Input::Enter).unwrap();
            }
            if let Some(option) = option {
                s.input(Input::Keyword(option.into())).unwrap();
            }
            let a = Vec2::new(-1.0, -1.0);
            s.input(Input::Point(a)).unwrap();
            let prompt = s.current_prompt().unwrap();
            let b = Vec2::new(1.0, 1.0);
            s.input_point_empty(b).unwrap();
            let after = s.current_prompt().unwrap();
            assert_eq!(after.message, prompt.message, "{mode} {option:?}");
            assert_eq!(after.base, prompt.base, "{mode} {option:?}");
        }
    }

    /// Crossing and fence only act on installed objects when one of their points came from the
    /// screen. An explicit selection with the same points still acts on live geometry.
    #[test]
    fn trim_area_selections_use_installed_handles_for_screen_input() {
        for (option, screen) in [("Crossing", true), ("Fence", true), ("Crossing", false), ("Fence", false)] {
            let mut s = Session::new();
            s.execute("line", &json!({"points": [[0, -1], [0, 1]]})).unwrap();
            s.doc_mut().unwrap().header.set_i64("TRIMEXTENDMODE", 1);
            s.set_view_pick_filter(Some(std::sync::Arc::new(crate::ViewPickFilter { handles: Default::default(), coverage: None })));
            s.start("trim").unwrap();
            s.input(Input::Keyword(option.into())).unwrap();
            s.set_screen_pointer(screen);
            s.input(Input::Point(Vec2::new(-1.0, -0.5))).unwrap();
            s.input(Input::Point(Vec2::new(1.0, 0.5))).unwrap();
            s.set_screen_pointer(false);
            if option == "Fence" {
                s.input(Input::Enter).unwrap();
            }
            assert_eq!(s.doc().unwrap().model.iter().count(), usize::from(screen), "{option} {screen}: {:?}", s.log);
        }
    }

    /// A blank click cannot open an implied window or add a vertex to a typed fence.
    #[test]
    fn an_undrawn_point_does_not_advance_stretch_selection() {
        for mode in [None, Some("f")] {
            let mut s = Session::new();
            s.start("stretch").unwrap();
            if let Some(mode) = mode {
                s.cmdline(mode).unwrap();
            }
            let before = s.prompt_text();
            s.input_point_empty(Vec2::new(10.0, 10.0)).unwrap();
            assert_eq!(s.prompt_text(), before);
        }
    }

    /// A screen fence may neither select new objects missing from the installed handles nor
    /// complete after panning leaves its footprint undrawn. Explicit coordinates stay free.
    #[test]
    fn a_stretch_fence_respects_installed_geometry_only_for_screen_input() {
        for (screen, handle_drawn) in [(true, true), (true, false), (false, false)] {
            let mut s = Session::new();
            s.execute("line", &json!({"points": [[0, -1], [0, 1]]})).unwrap();
            let line = s.doc().unwrap().model.iter().next().unwrap().handle;
            s.start("stretch").unwrap();
            s.cmdline("f").unwrap();
            s.set_screen_pointer(screen);
            s.input(Input::Point(Vec2::new(-2.0, 0.0))).unwrap();
            s.input(Input::Point(Vec2::new(2.0, 0.0))).unwrap();
            s.set_screen_pointer(false);
            let coverage = handle_drawn.then(|| Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(3.0, 1.0)).corners());
            let handles = std::sync::Arc::new(handle_drawn.then_some(line).into_iter().collect());
            s.set_view_pick_filter(Some(std::sync::Arc::new(crate::ViewPickFilter { handles, coverage })));
            s.input(Input::Enter).unwrap();
            assert_eq!(s.selection().contains(&line), !screen, "{screen} {handle_drawn}: {:?}", s.log);
        }
    }
}
