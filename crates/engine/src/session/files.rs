use super::{DocState, Drawing, EngineError, Result, Session, Space, Value, View, cmd};

impl Session {
    /// Append a new untitled drawing (`DrawingN`, metric or imperial default view), end a running command, make it active, bump the document epoch and return its index.
    pub fn new_drawing(&mut self, metric: bool) -> usize {
        self.untitled_counter += 1;
        let d = if metric { Drawing::new_metric() } else { Drawing::new_imperial() };
        let mut st = DocState::new(d, &format!("Drawing{}", self.untitled_counter), None);
        st.set_view_quiet(crate::view::start_view(metric));
        self.end_running();
        self.docs.push(st);
        self.active = self.docs.len() - 1;
        self.bump_doc_epoch();
        self.active
    }

    /// Append a loaded drawing, end a running command, make it active, bump the epoch and return
    /// its index. The view is the one the drawing was saved at; without one, its model extents
    /// fitted (`view::open_fit`: aspect-corrected, 10% to spare, minimum height 1e-6),
    /// keeping the current tile's twist. Extents too large for a view keep the default view (centre (6, 4.5), height 10),
    /// turned by that twist, and the command line says so (#3812).
    pub fn open_drawing(&mut self, d: Drawing, title: &str, path: Option<String>) -> usize {
        let i = self.open_drawing_unsaid(d, title, path);
        if self.docs[i].view_refused() {
            self.echo(crate::view::OPEN_TOO_LARGE);
        }
        i
    }

    /// [`Self::open_drawing`] without the command line's `OPEN_TOO_LARGE`, for a caller that
    /// changes the drawing next (RECOVER) and says it, if still true, afterwards.
    pub(crate) fn open_drawing_unsaid(&mut self, d: Drawing, title: &str, path: Option<String>) -> usize {
        let mut st = DocState::new(d, title, path);
        // The view the file was saved at is the one every other reader opens on. Fitting the
        // extents instead showed a drawing whose extents are dominated by far-off geometry at a
        // view hundreds of times its content, with the drawing sub-pixel and no way to zoom in
        // (#1602). The extents remain the fallback for a drawing that stores no view.
        let saved = crate::view::saved_view(&st.doc);
        let ext = st.doc.extents(&Space::Model);
        // The current tile (the first), or the lone untiled view, keeps its saved twist.
        let twist = cadcraft_geom::norm_angle(st.doc.vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map_or(0.0, |t| t.twist));
        let mut too_large = false;
        if let Some(v) = saved {
            st.set_view_quiet(View { twist, ..v });
        } else if let Some(v) = crate::view::open_fit(ext, twist, self.viewport_px) {
            st.set_view_quiet(v);
        } else {
            // Nothing to fit, or too large for a view: the default view, keeping the twist.
            too_large = !ext.is_empty();
            st.set_view_quiet(View { twist, ..st.view() });
        }
        // Each layout opens on the part of its sheet it was saved showing (its own paper-space
        // viewport); without one, its first switch fits it as before.
        let sheets: Vec<(Space, View)> =
            st.doc.layouts.iter().filter_map(|l| Some((Space::Paper(l.name.clone()), crate::view::sheet_view(l)?))).collect();
        st.views.extend(sheets);
        // A drawing saved on a layout tab (`$TILEMODE` 0) opens on it: the current one is the
        // layout of `*Paper_Space`, the first tab when none is marked.
        let current_layout = (st.doc.header.i64("TILEMODE", 1) == 0).then(|| st.doc.paper_space_layouts().first().map(|l| l.name.clone())).flatten();
        st.open_fit_refused = too_large;
        self.end_running();
        self.docs.push(st);
        self.active = self.docs.len() - 1;
        self.bump_doc_epoch();
        if let Some(name) = current_layout
            && let Some(set) = cmd::find_command("layout.set")
        {
            // The command fits a layout that has no view yet. It can only fail for a missing
            // layout, and the name is one of the drawing's.
            let _ = (set.run)(self, &serde_json::json!({ "name": name }));
        }
        self.active
    }

    /// Fit the view of drawing `i` to its model extents again when the file stored no view: the extents changed after it
    /// was opened (the pictures of OLE objects were loaded).
    pub(crate) fn fit_unsaved_view(&mut self, i: usize) {
        let px = self.viewport_px;
        let Some(st) = self.docs.get_mut(i) else { return };
        if crate::view::saved_view(&st.doc).is_some() {
            return;
        }
        let ext = st.doc.extents(&Space::Model);
        if ext.is_empty() {
            return;
        }
        let twist = cadcraft_geom::norm_angle(st.doc.vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map_or(0.0, |t| t.twist));
        // As OPEN fits it: a view that can't hold the extents keeps the current one, and the command line says so
        // (once: not again when OPEN had already refused).
        let fit = crate::view::open_fit(ext, twist, px);
        let was_refused = st.open_fit_refused;
        st.open_fit_refused = fit.is_none();
        match fit {
            Some(v) => st.set_view_quiet(v),
            None if !was_refused => self.echo(crate::view::OPEN_TOO_LARGE),
            None => {}
        }
    }

    /// Record that which drawing is open or active changed (screenshot binding).
    pub fn bump_doc_epoch(&mut self) {
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
        let uid = self.docs.get(self.active).map(|st| st.uid);
        if uid != self.active_doc_uid {
            self.active_doc_uid = uid;
            self.active_doc_epoch = self.doc_epoch;
        }
    }

    /// The document epoch at the last change of active drawing.
    pub fn active_doc_epoch(&self) -> u64 {
        self.active_doc_epoch
    }

    /// A command or routine still waiting for input belongs to the drawing it started in: end
    /// both there before another drawing becomes current, so no edit lands in the wrong drawing
    /// and an active routine does not keep blocking the next drawing. `cancel` keeps a routine
    /// waiting when a person's command holds its keyword prompt; end that routine too, and end a
    /// waiting `*error*` handler and its command. An idle selection window belongs to the drawing
    /// it started in too.
    pub(crate) fn end_running(&mut self) {
        self.end_running_with(false);
    }

    /// [`Self::end_running`] for close and switch, which also clear an idle selection as
    /// [`Session::cancel`] does when it has no command to cancel.
    pub(crate) fn end_running_for_close(&mut self) {
        self.end_running_with(true);
    }

    fn end_running_with(&mut self, clear_idle_selection: bool) {
        let held_prompt = self.lisp_holds_prompt();
        if self.running.is_some() || (self.lisp_waiting() && !held_prompt) {
            self.cancel();
        } else if clear_idle_selection {
            self.set_selection(Vec::new());
        }
        self.pending_window = None;
        if held_prompt && self.lisp_running() {
            self.lisp_abort("Function cancelled");
        }
        // An `*error*` handler runs at most once and can wait again or start a command of its
        // own. End the handler and its command in the drawing they belong to before switching.
        for _ in 0..2 {
            if self.running.is_none() && (!self.lisp_running() || !self.lisp_waiting()) {
                break;
            }
            self.cancel();
        }
    }

    /// Add a file read off-thread with [`cmd::file::read_file`] as the active drawing (OPEN's fast
    /// half). A panic while adding it is reported as an error, never propagated.
    pub fn finish_open(&mut self, f: cmd::file::ReadFile) -> Result<Value> {
        let n = self.docs.len();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cmd::file::finish_open(self, f))) {
            Ok(r) => r,
            Err(_) => {
                self.docs.truncate(n);
                self.lisp_forget_closed();
                self.active = self.active.min(self.docs.len().saturating_sub(1));
                self.bump_doc_epoch();
                Err(EngineError::Internal("open".into(), "panic".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, EntityKind, Line, RawTag, Unknown, ole_key};

    /// An OLE frame with small proxy graphics and a frame far too large for a view: before its picture is known the
    /// drawing fits (the proxy), after it the extents are the frame's.
    fn pictured_huge_frame() -> Drawing {
        let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
        let line = cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(0),
            EntityKind::Line(Line { a: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(5.0, 5.0, 0.0) }),
        );
        let u = Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![tag(10, "-1.7e308"), tag(20, "0"), tag(11, "1.7e308"), tag(21, "10"), tag(310, &"AB".repeat(8))],
            graphics: vec![line],
        };
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(u)).unwrap();
        d
    }

    /// The picture loaded after OPEN makes the extents too large for a view: the view OPEN made is kept, as OPEN keeps
    /// it, and the command line says why (once); a frame of ordinary size is fitted again instead.
    #[test]
    fn extents_that_grow_past_a_view_when_the_pictures_load_keep_the_view_and_say_so() {
        let mut s = Session::new();
        let i = s.open_drawing(pictured_huge_frame(), "t", None);
        let before = s.docs[i].view();
        assert!(!s.docs[i].open_fit_refused && s.log.is_empty(), "the proxy alone fits");
        let key = {
            let EntityKind::Unknown(u) = &s.docs[i].doc.model.iter().next().unwrap().kind else { panic!("an object") };
            ole_key(&u.tags).unwrap()
        };
        let raster = std::sync::Arc::new(cadcraft_doc::Raster::new(1, 1, vec![0; 4]).unwrap());
        std::sync::Arc::make_mut(&mut s.docs[i].doc).rasters.insert_ole(key, raster);
        s.fit_unsaved_view(i);
        assert_eq!(s.docs[i].view(), before, "the view is kept, not a box that overflowed");
        assert!(s.docs[i].open_fit_refused, "and the refusal is flagged, as OPEN flags it");
        assert_eq!(s.log.iter().filter(|m| m.as_str() == crate::view::OPEN_TOO_LARGE).count(), 1);
        s.fit_unsaved_view(i);
        assert_eq!(s.log.iter().filter(|m| m.as_str() == crate::view::OPEN_TOO_LARGE).count(), 1, "said once");
    }
}
