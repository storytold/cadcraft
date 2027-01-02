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

/// The Model view during OPEN. Both Saved and Fallback show the file's view, but a
/// reference that loads later can turn a Fallback into a fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenModelView {
    Saved,
    Fallback,
    Fit,
    Refused,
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
    /// The selection windows that picked objects of [`DocState::selection`] with no command
    /// running, with the selected objects each picked: STRETCH with this selection moves the
    /// vertices inside them, as when its own crossing window picks the objects.
    pub selection_windows: Vec<(crate::select::SelectArea, Vec<Handle>)>,
    /// The drawing the selection windows were drawn over: once it changes (a grip edit moves a
    /// vertex out of a window) the windows no longer say what to stretch.
    pub selection_windows_doc: std::sync::Weak<Drawing>,
    /// The objects of [`DocState::selection`] that a selection window picked, kept when an edit
    /// leaves the windows behind: a later window over one of them stretches it, where an object
    /// selected by a pick keeps moving whole. Forgotten with the windows when something else
    /// replaces the selection (a command, UNDO, REDO).
    pub selection_windowed: std::collections::HashSet<Handle>,
    pub previous_selection: Vec<Handle>,
    pub path: Option<String>,
    /// Pin the resolved drawing path for the lifetime of this file binding. A successful
    /// save can change the target without changing the spelling, e.g. through a symlink.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) lock_target: std::sync::OnceLock<std::path::PathBuf>,
    pub title: String,
    pub saved: Arc<Drawing>,
    pub revision: u64,
    /// How many times REGEN and REGENALL ran: the canvas builds everything it shows again after
    /// one, where after an edit it builds what changed.
    pub regens: u64,
    /// How many times the names AutoLISP gave this drawing's INSERTs' ATTRIBs and SEQENDs ended all
    /// at once (#1660): another state of the drawing was shown (Undo, Redo, opening or closing the
    /// Block Editor, a change taken back, or a command putting an earlier drawing back through
    /// [`DocState::restore_drawing`]), or attribute sets were rebuilt in place (ATTSYNC,
    /// -BLOCKREPLACE). A name given before names nothing after one of these, never another
    /// record. A LINE continued with Enter ends after one too: its saved start is of the state
    /// before.
    pub(crate) names_epoch: u64,
    /// How many times the Block Editor was opened or closed: each puts another drawing on show in
    /// this document, so a point given before it was given in another drawing.
    pub(crate) editor_epoch: u64,
    /// Which drawing this document shows: 0 for its own, another number for each opening of the
    /// Block Editor. BCLOSE brings back the number with the drawing.
    pub(crate) shown_drawing_id: u64,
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
    pub(crate) open_model_view: OpenModelView,
    /// Captured before cancelling a routine in the previous drawing. Its error
    /// handler may change the profile while OPEN is still in progress.
    pub(crate) zoom_on_open: bool,
    /// Spaces still using the provisional canvas size. A change of file tab must
    /// neither consume this drawing's fit nor apply it to a different drawing.
    pub(crate) first_frame_fits: Vec<Space>,
    /// The name of the saved layer state last restored in this drawing (`layerstate.restore`, by
    /// any route), followed through a rename and dropped with a delete. When several saved states
    /// match the layers, the Layers palette names this one. Kept with the open drawing only, never
    /// saved.
    pub restored_layer_state: Option<String>,
    /// What [`Self::pick_doc`] last made for the active viewport.
    viewport_doc: ViewportDoc,
}

/// The drawing as one viewport shows it ([`DocState::pick_doc`]), kept while the drawing and the
/// viewport's scale are the same. The weak reference makes an edit move the drawing elsewhere
/// (`Arc::make_mut`), so an edited drawing is never taken for the one this was made from.
#[derive(Debug, Default)]
struct ViewportDoc(std::sync::Mutex<Option<ShownAt>>);

#[derive(Clone, Debug)]
struct ShownAt {
    of: std::sync::Weak<Drawing>,
    /// The viewport's scale.
    view: u64,
    /// `None`: the viewport shows every object as the drawing itself does.
    shown: Option<Arc<Drawing>>,
}

/// An annotation scale that no object is expected to support.
const UNSUPPORTED: f64 = 1e-100;

impl Clone for ViewportDoc {
    fn clone(&self) -> Self {
        Self::default()
    }
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DocState {
    /// Changes when entering or leaving the block editor, even though the document UID stays
    /// the same. UI drafts tied to a drawing must also check this context.
    pub fn editor_epoch(&self) -> u64 {
        self.editor_epoch
    }

    pub fn new(mut doc: Drawing, title: &str, path: Option<String>) -> Self {
        // A document opened from a copy of another (a comparison, a recovered copy) is a drawing
        // of its own: new handles in one don't move the other's.
        doc.detach_floor();
        let doc = Arc::new(doc);
        DocState {
            saved: doc.clone(),
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_ctl: undoctl::UndoCtl::default(),
            selection: Vec::new(),
            selection_windows: Vec::new(),
            selection_windows_doc: std::sync::Weak::new(),
            selection_windowed: std::collections::HashSet::new(),
            previous_selection: Vec::new(),
            path,
            #[cfg(not(target_arch = "wasm32"))]
            lock_target: std::sync::OnceLock::new(),
            title: title.into(),
            revision: 1,
            regens: 0,
            names_epoch: 0,
            editor_epoch: 0,
            shown_drawing_id: 0,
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
            open_model_view: OpenModelView::Fit,
            zoom_on_open: false,
            first_frame_fits: Vec::new(),
            restored_layer_state: None,
            viewport_doc: ViewportDoc::default(),
        }
    }
    /// The drawing has changes not saved to its file, or the Block Editor has changes not yet
    /// saved into its block.
    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(self.drawing(), &self.saved) || self.block_unsaved()
    }
    /// Show the drawing an undo or redo step holds, with nothing selected; returns the drawing as
    /// it was, as the step back.
    pub(crate) fn swap_in(&mut self, snap: Snapshot) -> Snapshot {
        let cur = Snapshot { label: snap.label, doc: std::mem::replace(&mut self.doc, snap.doc), selection: std::mem::take(&mut self.selection) };
        self.forget_windows();
        self.follow_block_copies();
        self.follow_layout(&cur.doc);
        self.reconcile_untiled_twist();
        self.revision += 1;
        self.expire_names();
        cur
    }
    /// Forget the windows that picked the selection: STRETCH then moves its objects whole.
    pub(crate) fn forget_windows(&mut self) {
        self.selection_windows.clear();
        self.selection_windowed.clear();
    }
    /// Forget what the windows say of objects that are not selected.
    pub(crate) fn prune_windows(&mut self) {
        if self.selection_windows.is_empty() && self.selection_windowed.is_empty() {
            return;
        }
        let kept: std::collections::HashSet<Handle> = self.selection.iter().copied().collect();
        self.selection_windows.retain_mut(|(_, hs)| {
            hs.retain(|h| kept.contains(h));
            !hs.is_empty()
        });
        self.selection_windowed.retain(|h| kept.contains(h));
    }
    /// Whether the drawing is still the one the selection windows were drawn over.
    pub(crate) fn windows_apply(&self) -> bool {
        std::sync::Weak::ptr_eq(&self.selection_windows_doc, &Arc::downgrade(&self.doc))
    }
    /// Record the window `area` that picked `hits`, over a selection that was `before`. An object
    /// already selected by a pick keeps moving whole, as in STRETCH's own selection; one selected
    /// by a window takes this window too, also after an edit left its earlier windows behind.
    pub(crate) fn add_window(&mut self, area: crate::select::SelectArea, mut hits: Vec<Handle>, before: &[Handle]) {
        let before: std::collections::HashSet<Handle> = before.iter().copied().collect();
        hits.retain(|h| !before.contains(h) || self.selection_windowed.contains(h));
        if hits.is_empty() {
            return;
        }
        if !self.windows_apply() {
            self.selection_windows.clear();
            self.selection_windows_doc = Arc::downgrade(&self.doc);
        }
        self.selection_windowed.extend(hits.iter().copied());
        // The same window drawn again adds no entry.
        if let Some((_, hs)) = self.selection_windows.iter_mut().find(|(a, _)| *a == area) {
            let known: std::collections::HashSet<Handle> = hs.iter().copied().collect();
            hs.extend(hits.into_iter().filter(|h| !known.contains(h)));
        } else {
            self.selection_windows.push((area, hits));
        }
    }
    /// Names given to records without handles (an INSERT's ATTRIBs and SEQEND) stop holding: the
    /// records of the drawing they were given for may be gone or replaced. They are never given
    /// to another record, so a routine's stale name names nothing (`nil`) rather than something
    /// else.
    pub(crate) fn expire_names(&mut self) {
        self.names_epoch = self.names_epoch.wrapping_add(1);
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
        self.follow_block_copies();
        self.expire_names();
    }
    /// A first-frame fit belongs to the same tab as the view it will replace.
    pub(crate) fn rename_layout_view(&mut self, from: &Space, to: Space) {
        let cached = self.views.iter_mut().map(|(sp, _)| sp);
        for space in std::iter::once(&mut self.space).chain(&mut self.first_frame_fits).chain(cached) {
            if *space == *from {
                space.clone_from(&to);
            }
        }
    }

    /// Keep a view with its sheet through Undo and Redo. A single group can
    /// swap names, edit entities and replace a tab in the very same position.
    fn follow_layout(&mut self, before: &Drawing) {
        let same = before.layouts.iter().zip(self.doc.layouts.iter()).all(|(a, b)| a.name == b.name && Arc::ptr_eq(&a.tab_identity, &b.tab_identity));
        if same && before.layouts.len() == self.doc.layouts.len() {
            return;
        }

        let names: std::collections::HashMap<_, _> = self.doc.layouts.iter().map(|l| (Arc::as_ptr(&l.tab_identity), &l.name)).collect();
        let follow = |space: &mut Space| {
            let Space::Paper(name) = space else { return true };
            let Some(sheet) = before.layout(name) else { return false };
            let Some(&now) = names.get(&Arc::as_ptr(&sheet.tab_identity)) else { return false };
            if name != now {
                name.clone_from(now);
            }
            true
        };
        self.views.retain_mut(|(space, _)| follow(space));
        self.first_frame_fits.retain_mut(follow);
        if !follow(&mut self.space) {
            self.space = Space::Model;
            self.mspace = None;
        }
    }
    /// The space edits, picks and snaps act on: model space inside an active viewport.
    pub fn edit_space(&self) -> Space {
        if self.active_viewport().is_some() { Space::Model } else { self.space.clone() }
    }
    /// The active MSPACE viewport, if it still exists in the current layout. Never one that shows
    /// the model from below: a [`View`] can't be mirrored, so nothing is edited through it.
    pub fn active_viewport(&self) -> Option<(Handle, cadcraft_doc::Viewport)> {
        self.active_viewport_ref().map(|(h, v)| (h, v.clone()))
    }
    /// [`DocState::active_viewport`] without copying the viewport.
    fn active_viewport_ref(&self) -> Option<(Handle, &cadcraft_doc::Viewport)> {
        let h = self.mspace?;
        let e = self.doc.space(&self.space)?.get(h)?;
        match &e.kind {
            cadcraft_doc::EntityKind::Viewport(v) if v.height > 1e-12 && v.view_height > 1e-12 && !v.from_below => Some((h, v)),
            _ => None,
        }
    }
    /// The annotation scale model space is edited at in the active MSPACE viewport: the
    /// viewport's scale (drawing units per paper unit, as the renderer draws it there); `None`
    /// outside one (the current annotation scale applies).
    pub fn anno_view(&self) -> Option<f64> {
        self.active_viewport().map(|(_, v)| v.view_height / v.height).filter(|f| f.is_finite() && *f > 0.0)
    }
    /// The annotation scale `h` supports when it becomes annotative now: that of a new object
    /// ([`DocState::new_anno_scale`]), or the current one for an object on a sheet, which no
    /// viewport shows.
    pub fn anno_scale_for(&self, h: Handle) -> cadcraft_doc::AnnoScale {
        if self.doc.model.contains(h) { self.new_anno_scale() } else { self.doc.current_anno_scale() }
    }
    /// The annotation scale an object made now supports: in the active MSPACE
    /// viewport the scale of the drawing's list that has the viewport's ratio, so the viewport
    /// shows it; elsewhere, and in a viewport at a ratio the list doesn't have, the current one.
    pub fn new_anno_scale(&self) -> cadcraft_doc::AnnoScale {
        let current = self.doc.current_anno_scale();
        let Some(view) = self.anno_view().filter(|f| !current.has_factor(*f)) else { return current };
        self.doc.scales.iter().find(|s| s.is_valid() && s.has_factor(view)).cloned().unwrap_or(current)
    }
    /// The drawing to pick and select in ([`crate::select`]): the drawing itself, or, inside an
    /// MSPACE viewport that draws annotative objects otherwise than the current annotation scale
    /// does, a copy whose current annotation scale is the viewport's, so they are hit where the
    /// viewport draws them. For hit testing only: the copy's scale list holds that one scale.
    pub fn pick_doc(&self) -> Arc<Drawing> {
        let current = self.doc.current_anno_scale().factor();
        let mut kept = self.viewport_doc.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(view) = self.anno_view().filter(|f| !cadcraft_doc::same_factor(*f, current)) else {
            *kept = None;
            return self.doc.clone();
        };
        let same = kept.take().filter(|k| std::ptr::eq(k.of.as_ptr(), Arc::as_ptr(&self.doc)));
        let now = if let Some(k) = same.as_ref().filter(|k| k.view == view.to_bits()) {
            k.clone()
        } else {
            let supported = |f: f64| self.doc.model.iter().any(|e| cadcraft_doc::is_annotative(e) && e.common.supports_factor(f));
            // Every scale no object supports shows the same (`anno_draw`), so viewports at such
            // scales share one copy, and its spatial index lives on when the viewport is zoomed.
            let scale = if supported(view) {
                Some(view)
            } else if supported(current) {
                Some(if supported(UNSUPPORTED) { view } else { UNSUPPORTED })
            } else {
                None
            };
            let shown = scale.map(|scale| match same.and_then(|k| k.shown).filter(|d| d.current_anno_scale().factor() == scale) {
                Some(shown) => shown,
                None => {
                    let mut d = (*self.doc).clone();
                    let at = cadcraft_doc::AnnoScale::new("Viewport", 1.0, scale);
                    d.header.set_str("CANNOSCALE", &at.name);
                    d.scales = vec![at];
                    Arc::new(d)
                }
            });
            ShownAt { of: Arc::downgrade(&self.doc), view: view.to_bits(), shown }
        };
        let shown = now.shown.clone();
        *kept = Some(now);
        shown.unwrap_or_else(|| self.doc.clone())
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
    /// Whether the view being edited shows `e`: the drawing shows it (`crate::select::shown`),
    /// and the active MSPACE viewport, if there is one, draws it
    /// ([`DocState::hidden_in_viewport`]).
    pub fn shows(&self, e: &cadcraft_doc::Entity) -> bool {
        let frozen = if self.doc.model.contains(e.handle) { self.viewport_frozen() } else { &[] };
        !self.hidden_in_viewport(e) && crate::select::shown(&self.doc, e, frozen)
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
                // A view change moves no objects. Release the matching weak reference while writing
                // so Arc::make_mut doesn't move the drawing and invalidate canvas caches on every step.
                let windows_apply = self.windows_apply();
                if windows_apply {
                    self.selection_windows_doc = std::sync::Weak::new();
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
                if windows_apply {
                    self.selection_windows_doc = Arc::downgrade(&self.doc);
                }
                // An explicit view set before the first paint supersedes the provisional fit here too,
                // or the fit would move the sheet under the view just set.
                self.first_frame_fits.retain(|space| *space != self.space);
            }
            return Ok(());
        }
        self.put_paper_view(v);
        Ok(())
    }
    fn put_paper_view(&mut self, v: View) {
        // A pan or zoom before the first paint supersedes the provisional fit.
        self.first_frame_fits.retain(|space| *space != self.space);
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
        // The tile carries the previous tile's display aspect when there was
        // one, else the writer's own fallback (1.6) — never a 1.0 placeholder:
        // the writer fits the saved view through the aspect it writes
        // (group 41), so a placeholder would fit twisted views wrong.
        let aspect = active.and_then(|c| c.tiles.first()).filter(|t| t.aspect.is_finite() && t.aspect > 0.0).map(|t| t.aspect).unwrap_or(1.6);
        let d = Arc::make_mut(&mut self.doc);
        d.vports.retain(|c| !c.is_active());
        if twist != 0.0 {
            let tile = VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: v.center, height: v.height, aspect, twist };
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
    /// Does this drawing's current tab need its fit at the actual canvas size?
    pub fn first_frame_fit_pending(&self) -> bool {
        self.first_frame_fits.contains(&self.space)
    }

    /// Ask for one fit of this tab at the real canvas size.
    pub fn request_first_frame_fit(&mut self) {
        if !self.first_frame_fit_pending() {
            self.first_frame_fits.push(self.space.clone());
        }
    }

    /// Whether OPEN and RECOVER report a refused Model fit. A layout with no sheet
    /// view has a fit of its own at the canvas's size and is not refused.
    pub(crate) fn view_refused(&self) -> bool {
        let sheetless = matches!(&self.space, Space::Paper(n) if self.doc.layout(n).is_some_and(|l| crate::view::sheet_view(l).is_none()));
        self.open_model_view == OpenModelView::Refused && !sheetless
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
