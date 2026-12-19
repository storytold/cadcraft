use std::rc::Rc;

use super::{Bounds2, Drawing, Entity, Handle, Input, PendingWindow, Result, Session, Space, Vec2, cmd, select};

impl Session {
    // ---------------- picking without a command ----------------

    /// Open a selection window with one corner at `corner`, for press-and-drag selection
    /// (AutoCAD's PICKDRAG = 2: a drag opens the window wherever it starts, even over an object;
    /// the next point, where the drag ends, closes it). Only while objects are being selected: no
    /// command running, or a command asking for objects. Returns whether a window was opened.
    pub fn begin_window(&mut self, corner: Vec2) -> bool {
        // The drag comes after the value the frames are working out: that value answers its
        // prompt first, and may be the corner of a window of its own or end the command.
        self.lisp_settle_answer();
        let during_command = self.running.is_some();
        if !self.settings.pickdrag || !corner.is_finite() || (during_command && !self.current_prompt().is_some_and(|p| p.accept.select)) {
            return false;
        }
        self.pending_window = Some(PendingWindow { corner, during_command });
        true
    }

    /// Whether a selection window from `corner` to `p` is a crossing window: it was dragged
    /// leftwards on screen (in a twisted view, not along the drawing's X axis).
    pub fn window_is_crossing(&self, corner: Vec2, p: Vec2) -> bool {
        let twist = self.state().map_or(0.0, |st| st.view().twist);
        (p - corner).rotate(twist).x < 0.0
    }

    /// A click with no command running: pick/toggle objects or start a selection window.
    ///
    /// PICKADD on (the default): picks add to the selection and Shift removes. PICKADD off: each pick
    /// replaces the selection and Shift adds (Shift+pick on a selected object removes it).
    pub fn idle_click(&mut self, p: Vec2, shift: bool) -> Result<()> {
        // A click comes after the value the frames are working out, as every input does.
        self.lisp_settle_answer();
        let space = self.space();
        let pickadd = self.settings.pickadd;
        if let Some(pw) = self.pending_window.take() {
            let crossing = self.window_is_crossing(pw.corner, p);
            let hs = select::select_window_in(self.doc()?, &space, self.pick_view(), Bounds2::new(pw.corner, p), crossing);
            let hs = cmd::groups::expand(self, hs);
            let mut sel = if pickadd || shift { self.stored_selection() } else { Vec::new() };
            if shift && pickadd {
                sel.retain(|h| !hs.contains(h));
            } else {
                sel.extend(hs);
            }
            self.set_selection(sel);
            return Ok(());
        }
        let ap = self.pixel_size() * self.settings.pickbox.max(1.0) * 1.5;
        match select::pick_in(self.doc()?, &space, self.pick_view(), p, ap) {
            Some(h) => self.idle_pick(h, shift),
            None => self.pending_window = Some(PendingWindow { corner: p, during_command: false }),
        }
        Ok(())
    }

    /// An idle click that picked `h`, with [`Self::idle_click`]'s PICKADD and Shift rules.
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
        self.set_selection(sel);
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
        self.doc().map(|d| select::pick_all_in(d, &self.space(), self.pick_view(), p, ap)).unwrap_or_default()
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
    /// command at "Select objects", else into the selection (Shift as for [`Self::idle_click`]).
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
        if let Some((h, q)) = self.pick_hint
            && q == p
        {
            return Ok((d.space_of(h).as_ref() == Some(space)).then_some(h));
        }
        // The viewport shows model space only: its frozen layers and annotation scale act on
        // nothing on the sheet.
        let view = if *space == Space::Model { self.pick_view() } else { crate::PickView::drawing() };
        Ok(select::pick_in(d, space, view, p, aperture))
    }

    // ---------------- image edges ----------------

    /// The deliberate image-edge target under `p` in the space being edited (see
    /// [`select::image_edge_target`]): what the image controls act on, whether or not the frame is
    /// shown. `None` when the pick is not on an image edge.
    pub fn image_edge_at(&self, p: Vec2) -> Option<select::ImageTarget> {
        self.image_edge_at_with(p, self.pixel_size() * self.settings.pickbox.max(1.0) * 1.5)
    }

    /// [`Session::image_edge_at`] with the canvas's own aperture (the world size its hover and
    /// clicks use). The active layout viewport's clip region restricts the result to what the
    /// viewport shows, through its centre, scale and twist.
    pub fn image_edge_at_with(&self, p: Vec2, aperture: f64) -> Option<select::ImageTarget> {
        self.image_edge_query(p, aperture, None)
    }

    /// The image control reached at `p`, within the single selected object when there is one.
    /// A cycled lower reference keeps its own edge identity even under another reference. With
    /// no single selected object this is the normal topmost query; a selected object's edge miss
    /// never falls through to a different object. The canvas uses this for hover and menu capture.
    pub fn image_control_at_with(&self, p: Vec2, aperture: f64) -> Option<select::ImageTarget> {
        self.image_edge_query(p, aperture, self.image_control_parent()?)
    }

    /// The one parent the view's current selection names, without copying the selection on each
    /// hover. Match shown_selection's viewport-frozen policy, stopping after the second shown
    /// handle. The outer option is empty when the shown selection cannot be determined.
    pub fn image_control_parent(&self) -> Option<Option<Handle>> {
        let st = self.state().ok()?;
        if st.viewport_frozen().is_empty() {
            return Some(match st.selection.as_slice() {
                [top] => Some(*top),
                _ => None,
            });
        }
        if st.selection.len() > cadcraft_render::MAX_ATTRIBUTE_BOXES {
            return None;
        }
        let mut shown = st.selection.iter().copied().filter(|h| !st.doc.model.get(*h).is_some_and(|e| st.hidden_in_viewport(e)));
        let top = shown.next();
        Some(top.filter(|_| shown.next().is_none()))
    }

    /// Shared displayed viewport region for global and selected-parent image edges.
    fn image_edge_query(&self, p: Vec2, aperture: f64, top: Option<Handle>) -> Option<select::ImageTarget> {
        let st = self.state().ok()?;
        let work = Rc::new(crate::image_lock::ProbeWork::new());
        let viewport = match work.with_remaining(|left| viewport_model_region(st, left)) {
            ViewportRegion::None => None,
            ViewportRegion::Hidden => return None,
            ViewportRegion::Clipped(region) => Some(region),
        };
        let query = crate::image_lock::EdgeHit { p, aperture, view: st.pick_view(), viewport: viewport.as_ref() };
        select::image_edge_target_with_work(&st.doc, &st.edit_space(), top, query, &work)
    }

    /// Whether image `leaf` kept in `owner` (a block definition; `None`: the drawing's own stores)
    /// reports a locked position. `None` when no such image exists.
    pub fn image_position_locked(&self, owner: Option<&str>, leaf: Handle) -> Option<bool> {
        let d = self.doc().ok()?;
        let store = match owner {
            Some(name) => crate::image_lock::ImageStore::Block(name.to_string()),
            None => crate::image_lock::image_entry(d, leaf)?.0,
        };
        crate::image_lock::entity_in(d, &store, leaf)
            .filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Image(_)))
            .map(|e| e.common.image_position_locked())
    }
}

/// What the active layout viewport shows of model space, in model coordinates.
enum ViewportRegion {
    /// No active viewport: access is not restricted (the model tab and paper space).
    None,
    /// The viewport shows no model space (MVIEW off, id 1, or an unusable position or size).
    Hidden,
    /// The region the viewport shows, after its centre, scale and twist.
    Clipped(cadcraft_render::clip::PolyClip),
}

/// [`ViewportRegion`] of `st`'s active MSPACE viewport: its clip boundary when it has a usable
/// one, else its rectangle, as the renderer draws it. A clip boundary that cannot be drawn falls
/// back to the rectangle, as `render::viewports` does.
fn viewport_model_region(st: &crate::DocState, left: &mut usize) -> ViewportRegion {
    let Some((handle, vp)) = st.active_viewport() else { return ViewportRegion::None };
    // As `render::viewports::viewport_shown`: viewport id 1 is the sheet itself, and a hidden,
    // isolated or frozen-layer viewport draws no model space.
    // An off viewport layer hides its border, but its model contents still render.
    let shown = st
        .doc
        .space(&st.space)
        .and_then(|s| s.get(handle))
        .is_some_and(|e| e.common.visible && !st.doc.layer(&e.common.layer).is_some_and(|l| l.frozen));
    let usable = |size: f64| size.is_finite() && size > 0.0;
    if !vp.on || vp.id == 1 || !shown || st.doc.is_hidden_object(handle) || !usable(vp.width) || !usable(vp.height) || !usable(vp.view_height) {
        return ViewportRegion::Hidden;
    }
    let rect = || {
        let c = vp.center.xy();
        let (hw, hh) = (vp.width / 2.0, vp.height / 2.0);
        (c.is_finite() && hw.is_finite() && hh.is_finite() && hw > 0.0 && hh > 0.0)
            .then(|| vec![Vec2::new(c.x - hw, c.y - hh), Vec2::new(c.x + hw, c.y - hh), Vec2::new(c.x + hw, c.y + hh), Vec2::new(c.x - hw, c.y + hh)])
    };
    let mut budget = cadcraft_render::WorkBudget::new((*left).min(crate::image_lock::MAX_CLIP_WORK), cadcraft_render::MAX_DISPLAY_POINTS);
    let outlined = vp.clip.filter(|c| *c != handle).and_then(|ch| st.doc.space(&st.space).and_then(|s| s.get(ch)));
    let mut paper = None;
    if let Some(boundary) = outlined {
        let bytes = cadcraft_doc::anno_work(boundary);
        if bytes > cadcraft_doc::MAX_ANNO_WORK || !budget.spend(bytes) {
            return ViewportRegion::Hidden;
        }
        paper = cadcraft_render::clip::boundary_polygon(&boundary.kind);
    }
    if paper.is_none() {
        paper = rect();
    }
    let Some(paper) = paper else { return ViewportRegion::Hidden };
    if !budget.spend(paper.len()) {
        return ViewportRegion::Hidden;
    }
    let model: Vec<Vec2> = paper.iter().map(|q| vp.paper_to_model(*q)).collect();
    let region = cadcraft_render::clip::PolyClip::new_bounded(&model, &mut budget);
    *left = left.saturating_sub(budget.spent());
    match region {
        Some(Some(region)) => ViewportRegion::Clipped(region),
        _ => ViewportRegion::Hidden,
    }
}

/// An object's DXF group 10 point: the first point of its entity list, or its first grip where
/// entity lists are not built in.
pub(crate) fn group_10(d: &Drawing, e: &Entity) -> Option<Vec2> {
    let Some(codec) = cmd::file::entity_codec() else { return e.kind.grips().first().copied() };
    let (_, tags) = (codec.groups)(d, e);
    let i = tags.iter().position(|t| t.code == 10)?;
    let y = tags.get(i + 1).filter(|t| t.code == 20)?;
    Some(Vec2::new(tags[i].value.as_f64(), y.value.as_f64()))
}
