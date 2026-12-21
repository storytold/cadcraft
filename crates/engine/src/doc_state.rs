use super::view::{ModelTiles, Refused, View, usable_view};
use super::{Arc, Drawing, Handle, Space, Vec2, blockedit, undoctl};

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub label: String,
    pub doc: Arc<Drawing>,
    pub selection: Vec<Handle>,
}

/// [`DocState::drawn_in_viewport`] looks its handles up one by one while there is fewer than one
/// of them for every `LOOKUP_COST` objects of model space, and passes over model space once
/// otherwise. Timed on drawings of 40,000 and of 200,000 lines, the two cost the same at about
/// one handle for every 47 and for every 18 objects.
const LOOKUP_COST: usize = 32;

/// What a save handed to a host that answers later will mark saved once the host accepts it.
///
/// The snapshot is the drawing the file was written from. An edit made while the answer is on its
/// way is not part of the snapshot, so confirming this save leaves that edit unsaved.
#[derive(Clone, Debug)]
pub struct PendingSave {
    pub(crate) drawing: Arc<Drawing>,
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) disk: Option<crate::disk_stamp::DiskStamp>,
    pub(crate) binary_dxf: bool,
}

/// One open drawing.
#[derive(Clone, Debug)]
pub struct DocState {
    pub doc: Arc<Drawing>,
    pub undo: Vec<Snapshot>,
    pub redo: Vec<Snapshot>,
    /// UNDO marks, BEgin/End group and Control (see [`undoctl`]).
    pub undo_ctl: undoctl::UndoCtl,
    pub selection: Vec<Handle>,
    pub previous_selection: Vec<Handle>,
    pub path: Option<String>,
    pub title: String,
    pub saved: Arc<Drawing>,
    pub revision: u64,
    /// How many times the names AutoLISP gave this drawing's INSERTs' ATTRIBs and SEQENDs ended all
    /// at once (#1660): another state of the drawing was shown (Undo, Redo, opening or closing the
    /// Block Editor, a change taken back, or a command putting an earlier drawing back through
    /// [`DocState::restore_drawing`]), or attribute sets were rebuilt in place (ATTSYNC,
    /// -BLOCKREPLACE). A name given before names nothing after one of these, never another
    /// record.
    pub(crate) names_epoch: u64,
    pub space: Space,
    /// Tiled model viewports (VPORTS).
    pub tiles: ModelTiles,
    /// MSPACE: the layout viewport whose model space is being edited (None = paper space).
    pub mspace: Option<Handle>,
    pub views: Vec<(Space, View)>,
    pub view_history: Vec<View>,
    pub uid: u64,
    /// The drawing is saved as binary DXF (it was opened from one, or last saved as one).
    pub binary_dxf: bool,
    /// The Block Editor (BEDIT), when it is open: `doc` is then the editor's drawing, and the
    /// drawing itself waits in it ([`DocState::drawing`]).
    pub block_edit: Option<blockedit::BlockEdit>,
    /// What the drawing's file held when it was read or last saved here: a save over it checks
    /// that nobody else wrote it in between ([`crate::disk_stamp`]).
    pub disk: Option<crate::disk_stamp::DiskStamp>,
    /// The user was told that the current UCS is tilted ([`Session::note_tilted_ucs`]).
    pub ucs_tilted_noted: bool,
    /// What the last erase removed, for OOPS.
    pub(crate) erased: crate::cmd::Erased,
    /// The fonts missing on Windows that a save last named: the next save names them again only
    /// when they change.
    pub(crate) fonts_noted: String,
    /// The files the user linked with DATALINK since the drawing was opened, as the file system
    /// resolves them, each with when it was last chosen (a larger number is later):
    /// DATALINKUPDATE reads these also outside the drawing's folder ([`crate::doc_path`]). Kept
    /// with the open drawing only, never saved.
    pub(crate) chosen_links: std::collections::HashMap<std::path::PathBuf, u64>,
    /// The Model fit could not fit the drawing in a view (#3812), at open, after the xref pass or
    /// after RECOVER's repair. What OPEN and RECOVER report and say is [`Self::view_refused`].
    pub(crate) open_fit_refused: bool,
    /// The identities of the drawing's named table records, so a table rename is a rename for
    /// the shared session and not a delete and a create ([`crate::records`]).
    pub(crate) records: crate::records::Registry,
    /// The revision [`DocState::records`] last followed: a frame that changed nothing does not
    /// walk the drawing again.
    pub(crate) records_revision: Option<u64>,
    /// A save the host took for an answer it will give later (the cabinet commit). The drawing
    /// stays unsaved until the host accepts it ([`DocState::confirm_pending_save`]).
    pub(crate) pending_save: Option<PendingSave>,
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DocState {
    pub fn new(mut doc: Drawing, title: &str, path: Option<String>) -> Self {
        // A document opened from a copy of another (a comparison, a recovered copy) is a drawing
        // of its own: new handles in one don't move the other's.
        doc.detach_floor();
        let doc = Arc::new(doc);
        let records = crate::records::Registry::new(&doc);
        DocState {
            saved: doc.clone(),
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_ctl: undoctl::UndoCtl::default(),
            selection: Vec::new(),
            previous_selection: Vec::new(),
            path,
            title: title.into(),
            revision: 1,
            names_epoch: 0,
            space: Space::Model,
            tiles: ModelTiles::default(),
            mspace: None,
            views: Vec::new(),
            view_history: Vec::new(),
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            binary_dxf: false,
            block_edit: None,
            disk: None,
            ucs_tilted_noted: false,
            erased: Default::default(),
            fonts_noted: String::new(),
            chosen_links: Default::default(),
            open_fit_refused: false,
            records,
            records_revision: Some(1),
            pending_save: None,
        }
    }
    /// The drawing has changes not saved to its file, or the Block Editor has changes not yet
    /// saved into its block.
    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(self.drawing(), &self.saved) || self.block_unsaved()
    }

    /// Mark the snapshot a pending save captured as saved under its path and title. Later edits
    /// stay unsaved because they are a different drawing; returns whether a save was pending.
    pub fn confirm_pending_save(&mut self) -> bool {
        let Some(pending) = self.pending_save.take() else { return false };
        self.saved = pending.drawing;
        self.path = Some(pending.path);
        self.title = pending.title;
        self.disk = pending.disk;
        self.binary_dxf = pending.binary_dxf;
        self.end_undo_group();
        true
    }

    /// Drop a pending save without marking the drawing saved (the host refused the commit).
    pub fn cancel_pending_save(&mut self) -> bool {
        self.pending_save.take().is_some()
    }
    /// Show the drawing an undo or redo step holds, with nothing selected; returns the drawing as
    /// it was, as the step back.
    pub(crate) fn swap_in(&mut self, snap: Snapshot) -> Snapshot {
        let cur = Snapshot { label: snap.label, doc: std::mem::replace(&mut self.doc, snap.doc), selection: std::mem::take(&mut self.selection) };
        self.records.observe(&self.doc.clone());
        self.records_revision = None;
        self.follow_layout(&cur.doc);
        self.reconcile_untiled_twist();
        self.revision += 1;
        self.expire_names();
        cur
    }
    /// Names given to records without handles (an INSERT's ATTRIBs and SEQEND) stop holding: the
    /// records of the drawing they were given for may be gone or replaced. They are never given
    /// to another record, so a routine's stale name names nothing (`nil`) rather than something
    /// else.
    pub(crate) fn expire_names(&mut self) {
        self.names_epoch = self.names_epoch.wrapping_add(1);
    }
    /// Show the drawing a shared session's replica holds: the authoritative version replaced
    /// what this window had.
    ///
    /// The records are another drawing's, so names given by AutoLISP end; the undo history
    /// describes the copy that was on show and would take the drawing back to it, so it is
    /// dropped rather than let an undo overwrite a peer's change. A live participant's own steps
    /// are kept by the adapter as change sets (`cadcraft_collab_client::LiveHistory`) and replayed
    /// on whatever the replica shows now, so per-user undo survives this drop.
    /// A layer or layout that only
    /// the old drawing had is not followed: the drawing's own active tab decides.
    pub fn adopt_live(&mut self, doc: Drawing) {
        let before = std::mem::replace(&mut self.doc, Arc::new(doc));
        self.expire_names();
        self.undo.clear();
        self.redo.clear();
        self.undo_ctl = undoctl::UndoCtl::default();
        // A peer's change replaces the drawing, not this window's picks: the handles it did not
        // touch stay selected, so a remote edit never silently clears the selection a command is
        // about to use. The ones the change removed go.
        let doc = self.doc.clone();
        self.selection.retain(|handle| doc.entity(*handle).is_some());
        self.previous_selection.clear();
        self.follow_layout(&before);
        self.records.adopt(&self.doc.clone());
        self.revision = self.revision.wrapping_add(1);
        self.records_revision = Some(self.revision);
    }

    /// The table renames this window made since the last call, following the drawing as it is
    /// now: the shared session carries each as one change, and a replica that only saw the two
    /// names would take a layer's objects away.
    pub fn take_record_renames(&mut self) -> cadcraft_doc::TableRenames {
        if self.records_revision == Some(self.revision) {
            return cadcraft_doc::TableRenames::default();
        }
        let doc = self.doc.clone();
        self.records.observe(&doc);
        self.records_revision = Some(self.revision);
        self.records.take_renames()
    }

    /// Show `doc` again. It is a drawing this document already showed; its handle seed may be an
    /// older one, but new handles still start above the drawing's floor
    /// ([`cadcraft_doc::Drawing::handle_floor`]), so no removed object's handle is given out
    /// again. Names of INSERT records end, as they do for Undo. The same drawing already on show
    /// is left as it is.
    pub(crate) fn restore_drawing(&mut self, doc: Arc<Drawing>) {
        if Arc::ptr_eq(&self.doc, &doc) {
            return;
        }
        self.doc = doc;
        self.records.observe(&self.doc.clone());
        self.records_revision = None;
        self.expire_names();
    }
    /// After undo/redo replaced the drawing (`before` is the one shown until then): if the current
    /// layout no longer exists, follow it to its other name when it was renamed (same tab order,
    /// a name `before` did not have), else go to the Model tab.
    pub(crate) fn follow_layout(&mut self, before: &Drawing) {
        let Space::Paper(name) = &self.space else { return };
        if self.doc.layouts.iter().any(|l| l.name == *name) {
            return;
        }
        let renamed = before
            .layouts
            .iter()
            .find(|l| l.name == *name)
            .and_then(|old| self.doc.layouts.iter().find(|l| l.tab_order == old.tab_order && !before.layouts.iter().any(|b| b.name == l.name)));
        match renamed.map(|l| Space::Paper(l.name.clone())) {
            Some(to) => {
                let from = self.space.clone();
                for (sp, _) in self.views.iter_mut() {
                    if *sp == from {
                        *sp = to.clone();
                    }
                }
                self.space = to;
            }
            None => {
                self.space = Space::Model;
                self.mspace = None;
            }
        }
    }
    /// The space edits, picks and snaps act on: model space inside an active viewport.
    pub fn edit_space(&self) -> Space {
        if self.active_viewport().is_some() { Space::Model } else { self.space.clone() }
    }
    /// The active MSPACE viewport, if it still exists in the current layout.
    pub fn active_viewport(&self) -> Option<(Handle, cadcraft_doc::Viewport)> {
        self.active_viewport_ref().map(|(h, v)| (h, v.clone()))
    }
    /// [`DocState::active_viewport`] without copying the viewport.
    fn active_viewport_ref(&self) -> Option<(Handle, &cadcraft_doc::Viewport)> {
        let h = self.mspace?;
        let e = self.doc.space(&self.space)?.get(h)?;
        match &e.kind {
            cadcraft_doc::EntityKind::Viewport(v) if v.height > 1e-12 && v.view_height > 1e-12 => Some((h, v)),
            _ => None,
        }
    }
    /// The annotation scale model space is edited at in the active MSPACE viewport: the
    /// viewport's scale (drawing units per paper unit, as the renderer draws it there); `None`
    /// outside one (the current annotation scale applies).
    pub fn anno_view(&self) -> Option<f64> {
        self.active_viewport().map(|(_, v)| v.view_height / v.height).filter(|f| f.is_finite() && *f > 0.0)
    }
    /// The layers frozen in the active MSPACE viewport (VPLAYER, "VP Freeze"): that viewport does
    /// not draw their objects, so picks, selections and grips made through it leave them out.
    /// Empty in paper space and on the Model tab.
    pub fn viewport_frozen(&self) -> &[String] {
        match self.active_viewport_ref() {
            Some((_, v)) => &v.frozen_layers,
            None => &[],
        }
    }
    /// Whether `e` is a model-space object the active MSPACE viewport does not draw: it is on a
    /// layer frozen in that viewport ([`DocState::viewport_frozen`]). Objects on the sheet are not
    /// drawn through the viewport, so its frozen layers do not hide them.
    pub fn hidden_in_viewport(&self, e: &cadcraft_doc::Entity) -> bool {
        crate::select::on_frozen_layer(self.viewport_frozen(), e) && self.doc.model.contains(e.handle)
    }
    /// Whether the view being edited shows `e`: the drawing shows it ([`Drawing::is_visible`]),
    /// and the active MSPACE viewport, if there is one, draws it
    /// ([`DocState::hidden_in_viewport`]).
    pub fn shows(&self, e: &cadcraft_doc::Entity) -> bool {
        self.doc.is_visible(e) && !self.hidden_in_viewport(e)
    }
    /// `handles` without the objects the active MSPACE viewport does not draw
    /// ([`DocState::hidden_in_viewport`]): a set of objects made earlier (the selection, the
    /// Previous set) as that viewport takes it. All of them anywhere else.
    pub(crate) fn drawn_in_viewport(&self, handles: &[Handle]) -> Vec<Handle> {
        let frozen = self.viewport_frozen();
        if frozen.is_empty() || handles.is_empty() {
            return handles.to_vec();
        }
        let model = &self.doc.model;
        let hidden = |e: &Arc<cadcraft_doc::Entity>| crate::select::on_frozen_layer(frozen, e);
        // The UI asks for the selection several times a frame. A few handles are looked up one
        // by one; beyond that, one pass over model space costs less than the lookups.
        if handles.len().saturating_mul(LOOKUP_COST) < model.len() {
            return handles.iter().copied().filter(|h| !model.get(*h).is_some_and(hidden)).collect();
        }
        let mut gone: Vec<Handle> = model.iter().filter(|e| hidden(e)).map(|e| e.handle).collect();
        gone.sort_unstable();
        handles.iter().copied().filter(|h| gone.binary_search(h).is_err()).collect()
    }
    /// The selection as the view being edited has it: [`DocState::selection`] without the objects
    /// the active MSPACE viewport does not draw. Those stay in [`DocState::selection`] until the
    /// selection is replaced or cleared, and count as selected again once that viewport draws
    /// them; until then nothing that starts from the selection (a command, a grip, a palette)
    /// edits them through that viewport.
    pub fn shown_selection(&self) -> Vec<Handle> {
        self.drawn_in_viewport(&self.selection)
    }
    pub fn paper_view(&self) -> View {
        self.views.iter().find(|(s, _)| *s == self.space).map(|(_, v)| *v).unwrap_or_default()
    }
    /// The Model tab's live view (centre, height and twist), if this session has shown it. On a
    /// tiled Model tab the current tile's view lives here, not in the drawing's saved tiles.
    pub fn live_model_view(&self) -> Option<View> {
        self.views.iter().find(|(s, _)| *s == Space::Model).map(|(_, v)| *v)
    }
    /// The screen view. Inside an MSPACE viewport this is the model-space view that maps the
    /// screen consistently with the paper view, so picks, snaps and previews work in model units.
    pub fn view(&self) -> View {
        let pv = self.paper_view();
        match self.active_viewport() {
            Some((_, vp)) => {
                let k = vp.view_height / vp.height;
                // The viewport's twist turns the model view inside it.
                View { center: vp.paper_to_model(pv.center), height: pv.height * k, twist: vp.view_twist() }
            }
            None => pv,
        }
    }
    /// Map a requested screen view to the paper view, or (in MSPACE) to the viewport's model view.
    /// A finite request can still map to a view too large (or too small, as in a locked viewport at a
    /// large scale) to represent: then nothing changes and this says which.
    fn store_view(&mut self, v: View) -> Result<(), Refused> {
        if let Some((h, vp)) = self.active_viewport() {
            let pv = self.paper_view();
            let k = v.height / pv.height.max(1e-12);
            if vp.locked {
                // A locked viewport keeps its scale: pan/zoom the sheet instead.
                let k0 = vp.view_height / vp.height;
                let pc = vp.model_to_paper(v.center);
                let paper = View { center: pc, height: v.height / k0, twist: pv.twist };
                if let Some(r) = Refused::of(&paper) {
                    return Err(r);
                }
                self.put_paper_view(paper);
            } else {
                // `v`'s twist is the one the viewport shows (a non-finite one keeps its own).
                let twist = if v.twist.is_finite() { v.twist } else { vp.view_twist() };
                let center = v.center - ((pv.center - vp.center.xy()) * k).rotate(-twist);
                let height = vp.height * k;
                if let Some(r) = Refused::of(&View { center, height, twist }) {
                    return Err(r);
                }
                let doc = Arc::make_mut(&mut self.doc);
                if let Some(store) = doc.space_mut(&self.space.clone()) {
                    store.modify(h, |e| {
                        if let cadcraft_doc::EntityKind::Viewport(x) = &mut e.kind {
                            x.view_center = center;
                            x.view_height = height;
                            x.twist = twist;
                        }
                    });
                }
            }
            return Ok(());
        }
        self.put_paper_view(v);
        Ok(())
    }
    fn put_paper_view(&mut self, v: View) {
        match self.views.iter_mut().find(|(s, _)| *s == self.space) {
            Some((_, slot)) => *slot = v,
            None => self.views.push((self.space.clone(), v)),
        }
        if self.space == Space::Model {
            self.keep_untiled_twist(v);
        }
    }
    /// An untiled Model tab keeps its view twist in the drawing as a lone `*Active` VPORT tile
    /// (written as that record's group 51 and read back), so it survives save and reopen. Only a
    /// change of twist touches the drawing; an untwisted view keeps no record.
    /// After undo or redo has put back another drawing: its untiled-twist record follows the
    /// Model tab's live view again (views are not part of the drawing's undo).
    pub(crate) fn reconcile_untiled_twist(&mut self) {
        if let Some(v) = self.views.iter().find(|(s, _)| *s == Space::Model).map(|(_, v)| *v) {
            self.keep_untiled_twist(v);
        }
    }
    fn keep_untiled_twist(&mut self, v: View) {
        use cadcraft_doc::{VportConfig, VportTile};
        let twist = cadcraft_geom::norm_angle(v.twist);
        let active = self.doc.vports.iter().find(|c| c.is_active());
        if active.is_some_and(|c| c.tiles.len() > 1) {
            return;
        }
        if active.and_then(|c| c.tiles.first()).map_or(0.0, |t| t.twist) == twist {
            return;
        }
        let d = Arc::make_mut(&mut self.doc);
        d.vports.retain(|c| !c.is_active());
        if twist != 0.0 {
            let tile = VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: v.center, height: v.height, aspect: 1.0, twist };
            d.vports.insert(0, VportConfig { name: VportConfig::ACTIVE.into(), tiles: vec![tile] });
        }
    }
    /// Set the view, recording view history. Returns false, changing nothing, when the view (or,
    /// in MSPACE, the viewport view it maps to) isn't finite with a positive height.
    pub fn set_view(&mut self, v: View) -> bool {
        self.try_set_view(v).is_ok()
    }
    /// [`Self::set_view`], saying why a refused view was refused.
    pub(crate) fn try_set_view(&mut self, v: View) -> Result<(), Refused> {
        if let Some(r) = Refused::of(&v) {
            return Err(r);
        }
        let old = self.view();
        self.store_view(v)?;
        if old != v {
            self.view_history.push(old);
            if self.view_history.len() > 50 {
                self.view_history.remove(0);
            }
        }
        Ok(())
    }
    /// The active MSPACE viewport when ZOOM works on its own view, as in AutoCAD: extents and
    /// windows fit the viewport, and zooms keep its centre. A locked viewport keeps its scale, so
    /// zooming it moves the sheet instead (see `store_view`).
    pub fn zoom_viewport(&self) -> Option<cadcraft_doc::Viewport> {
        self.active_viewport().map(|(_, v)| v).filter(|v| !v.locked && v.width > 1e-12)
    }
    /// The view ZOOM starts from: the model view of the active unlocked viewport, else [`Self::view`].
    pub fn zoom_frame(&self) -> View {
        match self.zoom_viewport() {
            Some(v) => View { center: v.view_center, height: v.view_height, twist: v.view_twist() },
            None => self.view(),
        }
    }
    /// Width / height of the area ZOOM fits into: the active unlocked viewport, else `screen`.
    pub fn zoom_aspect(&self, screen: f64) -> f64 {
        self.zoom_viewport().map_or(screen, |v| v.width / v.height)
    }
    /// Set the view ZOOM works on (see [`Self::zoom_frame`]), recording view history.
    pub fn set_zoom_frame(&mut self, f: View) {
        let _ = self.try_zoom_frame(f);
    }
    /// [`Self::set_zoom_frame`], saying why a refused view was refused and nothing changed (see
    /// [`Self::set_view`]).
    pub(crate) fn try_zoom_frame(&mut self, f: View) -> Result<(), Refused> {
        let v = match self.zoom_viewport() {
            // The screen view that `store_view` maps to this model view of the viewport.
            Some(vp) => {
                let pv = self.paper_view();
                let k = f.height / vp.height;
                // The frame's twist turns the viewport (a non-finite one keeps the viewport's).
                let twist = if f.twist.is_finite() { f.twist } else { vp.view_twist() };
                View { center: f.center + ((pv.center - vp.center.xy()) * k).rotate(-twist), height: pv.height * k, twist }
            }
            None => f,
        };
        self.try_set_view(v)
    }
    /// Whether OPEN and RECOVER say the drawing is too large for a view, and their replies report
    /// it: `open_fit_refused`, except on a layout with no sheet view of its own, which shows a fit
    /// of its own (its first frame makes it at the canvas's size) and is not refused.
    pub(crate) fn view_refused(&self) -> bool {
        let sheetless = matches!(&self.space, Space::Paper(n) if self.doc.layout(n).is_some_and(|l| crate::view::sheet_view(l).is_none()));
        self.open_fit_refused && !sheetless
    }
    /// The Model tab's own view, whichever tab is shown (the default view before one is set).
    pub(crate) fn model_view(&self) -> View {
        self.views.iter().find(|(s, _)| *s == Space::Model).map(|(_, v)| *v).unwrap_or_default()
    }
    /// [`Self::set_view_quiet`] for the Model tab, whichever tab is shown: a drawing that opened
    /// on a layout fits its model space (xrefs loaded after the open) without touching the sheet's view.
    pub(crate) fn set_model_view_quiet(&mut self, v: View) {
        let shown = std::mem::replace(&mut self.space, Space::Model);
        let mspace = self.mspace.take();
        self.set_view_quiet(v);
        self.space = shown;
        self.mspace = mspace;
    }
    /// Set without recording view history (realtime pan/zoom frames).
    pub fn set_view_quiet(&mut self, v: View) {
        if !usable_view(&v) {
            return;
        }
        let _ = self.store_view(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{EntityKind, Point};

    /// A peer's change replaces the drawing, ends the names and drops the history that would
    /// take the window back over the peer's work. The picks that survived the change stay: a
    /// remote edit does not silently clear the selection.
    #[test]
    fn adopt_live_replaces_the_drawing_and_drops_the_old_history() {
        let mut state = DocState::new(Drawing::new_metric(), "plan.dxf", None);
        let old = state.doc.clone();
        state.undo.push(Snapshot { label: "LINE".into(), doc: old.clone(), selection: Vec::new() });
        state.redo.push(Snapshot { label: "MOVE".into(), doc: old.clone(), selection: Vec::new() });
        state.space = Space::Paper("Sheet".into());
        state.revision = 5;
        let names_before = state.names_epoch;

        let mut live = Drawing::new_metric();
        live.add(&Space::Model, Default::default(), EntityKind::Point(Point { p: Vec3::new(1.0, 0.0, 0.0), angle: 0.0 })).expect("a point");
        let point = live.space(&Space::Model).expect("the model space").handles()[0];
        state.selection = vec![point, Handle(1)];
        state.previous_selection = vec![Handle(2)];
        state.adopt_live(live.clone());

        assert_eq!(state.doc.space(&Space::Model), live.space(&Space::Model), "the replica's drawing is on show");
        assert_eq!(state.revision, 6, "the change is a revision");
        assert!(state.undo.is_empty() && state.redo.is_empty(), "history described the old drawing");
        assert_eq!(state.selection, vec![point], "the pick the change kept is still selected; the gone handle is not");
        assert!(state.previous_selection.is_empty(), "the previous selection named the old drawing");
        assert_eq!(state.space, Space::Model, "the old drawing's tab is gone");
        assert_ne!(state.names_epoch, names_before, "AutoLISP names ended with the old records");
    }
}
