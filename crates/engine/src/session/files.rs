use super::{DocState, Drawing, EngineError, Result, Session, Space, Value, View, cmd};

impl Session {
    /// Append a new untitled drawing (`DrawingN`, metric or imperial default view), end a running command, make it active, bump the document epoch and return its index.
    pub fn new_drawing(&mut self, metric: bool) -> usize {
        self.untitled_counter += 1;
        let mut d = if metric { Drawing::new_metric() } else { Drawing::new_imperial() };
        crate::apply_dim_defaults(&self.dim_defaults, &mut d);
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
        // Another program may have changed an outline without its room label.
        let labels = cmd::blocks::roomtag::refresh_opened(&mut self.docs[i].doc).opening_notes();
        labels.into_iter().for_each(|n| self.echo(n));
        i
    }

    /// [`Self::open_drawing`] without the command line's `OPEN_TOO_LARGE`, for a caller that
    /// changes the drawing next (RECOVER) and says it, if still true, afterwards.
    pub(crate) fn open_drawing_unsaid(&mut self, d: Drawing, title: &str, path: Option<String>) -> usize {
        let mut st = DocState::new(d, title, path);
        // The first pick or snap in a large drawing found no spatial index and built it then,
        // freezing the window for a second or more: start it now, beside the rest of opening
        // (measuring the extents below) and the first frames (#1087).
        #[cfg(not(target_arch = "wasm32"))]
        let _ = crate::spatial::warm(&st.doc);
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

    /// Fit the Model tab's view of drawing `i` to its model extents again when the file stored no view: the extents
    /// changed after it was opened (the pictures of OLE objects were loaded). The Model tab is fitted whichever tab is
    /// shown; a layout keeps its own view.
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
        // The fit belongs to the Model tab, whichever tab is shown: a drawing opened on a layout
        // keeps that layout's sheet view. The refusal is said unless the shown tab is a layout with
        // no sheet view of its own, which shows a fit of its own.
        match fit {
            Some(v) => st.set_model_view_quiet(v),
            None if !was_refused && st.view_refused() => self.echo(crate::view::OPEN_TOO_LARGE),
            None => {}
        }
    }

    /// Record that which drawing is open or active changed (screenshot binding).
    pub fn bump_doc_epoch(&mut self) {
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
        self.sync_camera();
    }

    /// The 3D camera is per drawing: put `view3d` away under the drawing it belonged to and take
    /// the active drawing's own (a drawing never shown in 3D has none). Every change of the open
    /// or active drawing bumps the epoch, so this runs at all of them.
    fn sync_camera(&mut self) {
        let now = self.docs.get(self.active).map(|d| d.uid);
        if now == self.camera_owner {
            return;
        }
        if let (Some(old), Some(v)) = (self.camera_owner, self.view3d) {
            self.cameras.insert(old, v);
        }
        let live: std::collections::HashSet<u64> = self.docs.iter().map(|d| d.uid).collect();
        self.cameras.retain(|uid, _| live.contains(uid));
        self.view3d = now.and_then(|uid| self.cameras.remove(&uid));
        self.camera_owner = now;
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
                // The dropped drawing's index may have been built in the background already.
                crate::spatial::forget_closed(self.docs.iter().flat_map(|doc| [&*doc.doc, &**doc.drawing()]));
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
    use cadcraft_geom::Vec2;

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

    /// The picture adds to the extents (the proxy graphics are smaller than the frame): with a layout shown, the Model
    /// tab's view becomes the fit of the extents with the picture, not the one OPEN made, and the layout's is untouched.
    #[test]
    fn the_model_tab_is_fitted_to_the_extents_with_the_picture_while_a_layout_is_shown() {
        let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
        let line = cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(0),
            EntityKind::Line(Line { a: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(5.0, 5.0, 0.0) }),
        );
        let u = Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, &"AB".repeat(8))],
            graphics: vec![line],
        };
        let mut d = Drawing::new_imperial();
        d.layouts = vec![cadcraft_doc::Layout::new("A", 1)].into();
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(u.clone())).unwrap();
        let wide = Line { a: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(100.0, 50.0, 0.0) };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Line(wide)).unwrap();
        let mut s = Session::new();
        let i = s.open_drawing(d, "t", None);
        s.execute("layout.set", &serde_json::json!({ "name": "A" })).unwrap();
        let (model_before, layout_before) = (s.docs[i].model_view(), s.docs[i].view());
        assert_eq!(s.docs[i].space, Space::Paper("A".into()));
        let key = ole_key(&u.tags).unwrap();
        let raster = std::sync::Arc::new(cadcraft_doc::Raster::new(2, 1, vec![0; 8]).unwrap());
        std::sync::Arc::make_mut(&mut s.docs[i].doc).rasters.insert_ole(key, raster);
        s.fit_unsaved_view(i);
        let ext = s.docs[i].doc.extents(&Space::Model);
        assert_eq!(ext.max, Vec2::new(20.0, 10.0), "the picture makes the frame the extents");
        let fit = crate::view::open_fit(ext, 0.0, s.viewport_px).expect("an ordinary size fits");
        assert_ne!(fit, model_before, "the picture changes the fit");
        assert_eq!(s.docs[i].model_view(), fit, "the Model tab holds the fit with the picture");
        assert_eq!(s.docs[i].view(), layout_before, "the layout keeps its view");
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
