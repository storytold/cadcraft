use super::{DocState, Drawing, EngineError, Result, Session, Space, Value, Vec2, View, cmd};

impl Session {
    /// Append a new untitled drawing (`DrawingN`, metric or imperial default view), end a running command, make it active, bump the document epoch and return its index.
    pub fn new_drawing(&mut self, metric: bool) -> usize {
        self.untitled_counter += 1;
        let d = if metric { Drawing::new_metric() } else { Drawing::new_imperial() };
        let mut st = DocState::new(d, &format!("Drawing{}", self.untitled_counter), None);
        st.set_view_quiet(if metric { View { center: Vec2::new(210.0, 148.5), height: 297.0, twist: 0.0 } } else { View::default() });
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
        if self.docs[i].open_fit_refused {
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
        st.open_fit_refused = too_large;
        self.end_running();
        self.docs.push(st);
        self.active = self.docs.len() - 1;
        self.bump_doc_epoch();
        self.active
    }

    /// Fit the view of drawing `i` to its model extents again when the file stored no view: the extents changed after it
    /// was opened (the pictures of OLE objects were loaded).
    pub(crate) fn fit_unsaved_view(&mut self, i: usize) {
        let (w, h) = self.viewport_px;
        let Some(st) = self.docs.get_mut(i) else { return };
        if crate::view::saved_view(&st.doc).is_some() {
            return;
        }
        let ext = st.doc.extents(&Space::Model);
        if ext.is_empty() {
            return;
        }
        let twist = cadcraft_geom::norm_angle(st.doc.vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map_or(0.0, |t| t.twist));
        let (center, bw, bh) = View::twisted_box(ext, twist);
        st.set_view_quiet(View { center, height: (bh.max(bw * h / w.max(1.0)) * 1.1).max(1e-6), twist });
    }

    /// Record that which drawing is open or active changed (screenshot binding).
    pub fn bump_doc_epoch(&mut self) {
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
    }

    /// A command still waiting for input belongs to the drawing it started in: end it there
    /// before another drawing becomes current, so its undo step lands in that drawing.
    fn end_running(&mut self) {
        if self.running.is_some() {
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
