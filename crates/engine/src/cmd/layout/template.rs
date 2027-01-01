//! LAYOUT Template: layouts of a drawing template (`.dwt`) or drawing (`.dwg`, `.dxf`) added to
//! this drawing.
//!
//! A layout comes with its page setup, its paper space objects (viewports, title block, notes),
//! the groups among them and the named objects they use: layers, linetypes, styles, blocks, named
//! UCSs and its plot style table. A name this drawing already has keeps this drawing's
//! definition, as for INSERT of a file. The file's model space and other layouts stay behind.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, ForeignObject, clear_unnamed_proxy_classes, is_handle_group};
use cadcraft_doc::{AssocSnap, DimAssoc, Drawing, Entity, EntityKind, Group, Handle, Layout, PageSetup, RawTag, Ucs};
use serde_json::{Value, json};

use super::super::blocks::insert_file::{adopt, blocks_shown_by, copy_blocks, merge_tables};
use super::super::blocks::purge::used_definitions;
use super::super::blocks::{roomtag, xref};
use super::super::file::{base64_decode, io};
use super::super::merge::{CopiedBlock, Renames, adopt_record_xdicts, block_renames_of, merge_named, rename_style_arrows};
use super::super::qselect::wildcard;
use super::super::{bad, bool_or, groups, image, modify, str_param};
use super::saveas::template_of;
use crate::{Result, Session};

const ID: &str = "layout.template";

/// Settings that name the current layer, linetype or style. PURGE counts what they name as used;
/// a layout that is added elsewhere doesn't need it.
const CURRENT: [&str; 7] = ["CLAYER", "CELTYPE", "TEXTSTYLE", "DIMSTYLE", "CMLEADERSTYLE", "CMLSTYLE", "CTABLESTYLE"];

/// A file whose layouts can be added.
#[derive(Clone, Debug)]
pub(super) struct Source {
    drawing: Arc<Drawing>,
    /// The file's path, which its relative image and xref paths start from; `None` for `data`.
    path: Option<String>,
    /// What messages call it.
    name: String,
}

impl Source {
    /// Read the file at `path`; one without an extension is a `.dwt`.
    pub(super) fn open(path: &str) -> Result<Source> {
        let path = path.trim();
        if path.is_empty() {
            return Err(bad(ID, "`path` is empty"));
        }
        let path = if std::path::Path::new(path).extension().is_none() { format!("{path}.dwt") } else { path.to_string() };
        let bytes = read_bytes(&path)?;
        Source::read(&bytes, &path, Some(path.clone()))
    }

    fn read(bytes: &[u8], name: &str, path: Option<String>) -> Result<Source> {
        let hooks = io().ok_or_else(|| bad(ID, "file formats are not available in this build"))?;
        let drawing = (hooks.read)(bytes, name).map_err(|e| bad(ID, format!("{name}: {e}")))?;
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
        if drawing.layouts.is_empty() {
            return Err(bad(ID, format!("{name} has no layouts")));
        }
        Ok(Source { drawing: Arc::new(drawing), path, name })
    }

    /// Its layouts in tab order.
    fn layouts(&self) -> Vec<&Layout> {
        let mut ls: Vec<&Layout> = self.drawing.layouts.iter().collect();
        ls.sort_by_key(|l| l.tab_order);
        ls
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.layouts().into_iter().map(|l| l.name.clone()).collect()
    }

    /// The layouts `text` names, in tab order: one name as it is, else a comma-separated list of
    /// names and wildcards. A part that names none is an error.
    pub(super) fn matching(&self, text: &str) -> Result<Vec<String>> {
        let all = self.names();
        if let Some(n) = self.exact_name(text.trim()) {
            return Ok(vec![n]);
        }
        let mut wanted = BTreeSet::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let found = all.iter().enumerate().filter(|(_, n)| n.eq_ignore_ascii_case(part) || wildcard(part, n)).map(|(i, _)| i);
            let found: Vec<usize> = found.collect();
            if found.is_empty() {
                return Err(self.no_layout(part));
            }
            wanted.extend(found);
        }
        if wanted.is_empty() {
            return Err(bad(ID, "name one or more layouts"));
        }
        Ok(all.into_iter().enumerate().filter(|(i, _)| wanted.contains(i)).map(|(_, n)| n).collect())
    }

    /// The name of the layout called `name`: spelled as it is, else the first that differs only in letter case. A damaged
    /// file can have layouts whose names differ only in case, and each of them is asked for by its own spelling.
    fn exact_name(&self, name: &str) -> Option<String> {
        let all = self.names();
        all.iter().find(|n| *n == name).or_else(|| all.iter().find(|n| n.eq_ignore_ascii_case(name))).cloned()
    }

    fn no_layout(&self, name: &str) -> crate::EngineError {
        bad(ID, format!("{} has no layout `{name}`", self.name))
    }

    /// What `list` reports: each layout, its sheet and the name it would get here.
    fn describe(&self, d: &Drawing) -> Value {
        let mut free = LayoutNames::of(d);
        let layouts: Vec<Value> = self
            .layouts()
            .into_iter()
            .map(|l| {
                let viewports = l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if !v.is_sheet())).count();
                let sheet = l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.is_sheet())).count();
                json!({
                    "name": l.name,
                    "as": free.free(&l.name),
                    "paper": l.page.paper,
                    "width": l.page.width_mm,
                    "height": l.page.height_mm,
                    "landscape": l.page.landscape,
                    "viewports": viewports,
                    "objects": l.entities.len().saturating_sub(viewports + sheet),
                })
            })
            .collect();
        json!({ "file": self.name, "layouts": layouts })
    }

    /// Add the layouts `names` after this drawing's own. Nothing changes when it fails.
    pub(super) fn add(&self, s: &mut Session, names: &[String]) -> Result<Value> {
        if s.doc()?.refedit.is_some() {
            return Err(bad(ID, "A block reference is being edited in place: finish with REFCLOSE (Save or Discard) first."));
        }
        let mut src = Drawing::clone(&self.drawing);
        for var in CURRENT {
            src.header.vars.remove(var);
        }
        // Room labels another program typed over keep that text. `template_of` ends their links too, but doesn't say so.
        src.layouts.retain(|l| names.contains(&l.name));
        src.model = Default::default();
        let labels = roomtag::receive(&mut src).notes();
        // What the layouts need of the file, and nothing else.
        let mut src = template_of(&src, names)?;
        let host = s.state()?.path.clone();
        let elsewhere = self.fix_paths(&mut src, host.as_deref());

        let mut d = s.doc()?.clone();
        let had = |it: &mut dyn Iterator<Item = &String>| it.map(|n| n.to_ascii_lowercase()).collect::<BTreeSet<String>>();
        let own_dim_styles = had(&mut d.dim_styles.iter().map(|t| &t.name));
        // PURGE keeps a block when another spelling of its name is used: it stays behind here.
        let used = used_definitions(&src);
        let shown: BTreeSet<String> = src.blocks.iter().filter(|(_, b)| used.contains(&std::ptr::from_ref(*b))).map(|(n, _)| n.clone()).collect();
        let folded: BTreeSet<String> = shown.iter().map(|n| n.to_ascii_uppercase()).collect();
        let need = |n: &str| shown.contains(n) || !folded.contains(&n.to_ascii_uppercase());
        let renames = Renames::new(block_renames_of(&d, &src, &[], None, None, need));
        keep_xref_layers(&mut src, &self.drawing, &renames);
        if !src.foreign.classes.is_empty() {
            clear_unnamed_proxy_classes(&mut d);
        }
        // After the renames, which the kept data this returns has to follow.
        let fields = take_attdef_fields(&mut src);
        merge_tables(&mut d, &src);
        rename_style_arrows(&mut d, &own_dim_styles, &renames);
        let copied = copy_blocks(&mut d, &src, &renames, None);

        let mut links: BTreeMap<Handle, Handle> = BTreeMap::new();
        let mut added = Vec::new();
        let mut asked = BTreeSet::new();
        let mut free = LayoutNames::of(&d);
        for name in names.iter().filter(|n| asked.insert(*n)) {
            // A damaged file can have more than one of a name.
            let mut found: Vec<&Layout> = src.layouts.iter().filter(|l| l.name == *name).collect();
            if found.is_empty() {
                return Err(self.no_layout(name));
            }
            found.sort_by_key(|l| l.tab_order);
            for l in found {
                let name = free.take(&l.name);
                copy_layout(&mut d, &src, l, &name, &renames, &mut links);
                added.push((l, name));
            }
        }
        let placed = links.clone();
        let on_sheets = added.iter().flat_map(|(from, _)| from.entities.iter()).map(AsRef::as_ref);
        roomtag::check_reused_definitions(&d, &src, ID, on_sheets, &renames)?;
        roomtag::check_transferred_blocks(&d, ID, renames.exact.values())?;
        roomtag::check_transfer(&d, ID, placed.values().filter_map(|h| d.entity(*h)).map(AsRef::as_ref))?;
        links.extend(copied.iter().flat_map(|b| b.objects.iter().map(|(from, to)| (*from, *to))));
        for (from, to) in &added {
            relink_layout(&mut d, &src, from, to, &links);
        }
        relink_blocks(&mut d, &src, &copied, &links);
        roomtag::relink(&mut d, &placed.iter().map(|(from, to)| (*from, *to)).collect::<Vec<_>>());
        let groups_left_out = copy_groups(&mut d, &self.drawing, &placed);
        let constraints = copy_constraints(&mut d, &src, &placed);
        let copies: Vec<(Handle, Handle)> = links.iter().map(|(from, to)| (*from, *to)).collect();
        modify::keep_read_records(&mut d, modify::read_records(&src.foreign, &copies));
        let cleared = adopt_record_xdicts(&mut d, &src, &copied, &placed) + copy_fields(&mut d, &fields, &links);

        let mut notes = src.read_notes.clone();
        notes.extend(labels);
        // Of the files, those the layouts show: this drawing's block of the same name was kept over the file's, and the
        // blocks that only that one used came along without being shown.
        let mut came: BTreeSet<&str> = src.layouts.iter().flat_map(|l| l.entities.iter()).filter_map(|e| image_path(e)).collect();
        let reached = blocks_shown_by(&src, src.layouts.iter().flat_map(|l| l.entities.iter()), |n| renames.copied_definition(&src, n));
        let shown = src.blocks.values().filter(|b| renames.exact.contains_key(&b.name) && reached.contains(&b.name));
        for b in shown {
            came.extend(b.xref_path.as_deref().into_iter().chain(b.entities.iter().filter_map(|e| image_path(e))));
        }
        notes.extend(elsewhere.into_iter().filter(|(path, _)| came.contains(path.as_str())).map(|(_, note)| note));
        notes.extend(renames.case_notes(&d));
        notes.extend(groups::left_out_note(groups_left_out));
        if constraints > 0 {
            notes.push(format!("Dimensional constraints left out: {constraints}."));
        }
        if cleared > 0 {
            notes.push(format!("Links to objects that were not added, removed: {cleared}."));
        }
        // The files the layouts show: xrefs first, as they can hold images.
        let xrefs: Vec<String> =
            copied.iter().filter(|b| d.block(&b.to).is_some_and(|b| b.xref_path.is_some() && !b.name.contains('|'))).map(|b| b.to.clone()).collect();
        // Loading an xref loads its images too, so the others are those the drawing names before that.
        let (own, theirs) = (image::paths(s.doc()?), image::paths(&src));
        let images: Vec<String> = image::paths(&d).into_iter().filter(|p| !own.contains(p) || theirs.contains(p)).collect();
        notes.extend(xref::load::load_each(&mut d, &xrefs, host.as_deref(), false).iter().map(xref::load::Outcome::message));
        notes.extend(image::load_added(&mut d, &images, host.as_deref()));
        let layouts: Vec<Value> = added.iter().map(|(from, to)| json!({ "name": to, "from": from.name })).collect();
        let had = std::mem::replace(s.doc_mut()?, d).groups.len();
        groups::tell_added(s, had);
        Ok(json!({ "file": self.name, "layouts": layouts, "clearedReferences": cleared, "notes": notes }))
    }

    /// The images and xrefs of `src` are named relative to its folder. Where that names another
    /// file from this drawing's folder (`host`), or none, name the file in full. Returns the path and
    /// a note for each that is missing there while this drawing's folder has a file of that name,
    /// which is then what the layout shows.
    fn fix_paths(&self, src: &mut Drawing, host: Option<&str>) -> Vec<(String, String)> {
        let mut notes = Vec::new();
        let Some(from) = self.path.as_deref() else { return notes };
        let there = std::path::absolute(from).ok().and_then(|p| p.to_str().map(str::to_string)).unwrap_or_else(|| from.to_string());
        let mut named: BTreeSet<String> = image::paths(src).into_iter().collect();
        named.extend(src.blocks.values().filter_map(|b| b.xref_path.clone()));
        let mut full: BTreeMap<String, String> = BTreeMap::new();
        let mut searches = image::MAX_IMAGE_FILES;
        for path in named {
            let there = xref::find_file_within(&path, Some(&there), &mut searches);
            let here = host.and_then(|h| xref::find_file_within(&path, Some(h), &mut searches));
            let Some(file) = there else {
                if let Some(here) = here {
                    let note = format!("{path}: not found from the folder of {}; {} is shown instead.", self.name, here.display());
                    notes.push((path, note));
                }
                continue;
            };
            let same = here.is_some_and(|h| std::fs::canonicalize(h).ok().is_some_and(|h| std::fs::canonicalize(&file).is_ok_and(|f| f == h)));
            if let Some(file) = file.to_str().filter(|f| !same && *f != path) {
                full.insert(path, file.to_string());
            }
        }
        let image = |e: &Entity| full.get(image_path(e)?).cloned();
        let put = |e: &mut Entity, path: String| {
            if let EntityKind::Image(i) = &mut e.kind {
                i.path = path;
            }
        };
        for l in src.layouts.iter_mut() {
            l.entities.modify_each(image, put);
        }
        for b in src.blocks.values_mut() {
            let path = b.xref_path.as_ref().and_then(|p| full.get(p)).cloned();
            let images = b.entities.iter().any(|e| image(e).is_some());
            if path.is_none() && !images {
                continue;
            }
            let b = Arc::make_mut(b);
            if path.is_some() {
                b.xref_path = path;
            }
            b.entities.modify_each(image, put);
        }
        notes
    }
}

/// Give `src` back the layers `file` has for the xrefs that come along, with their settings there and the linetypes they
/// name: `src` was read without loading its xrefs, so nothing is on those layers and PURGE took them. The layers of an
/// xref that gets another name here get it too, and so do the layers and linetypes that objects name, on the sheets and in
/// the copied blocks.
fn keep_xref_layers(src: &mut Drawing, file: &Drawing, renames: &Renames) {
    let xrefs = src.blocks.values().filter(|b| b.xref_path.is_some());
    let xrefs = Renames::new(xrefs.filter_map(|b| Some((b.name.clone(), renames.get(&b.name)?.clone()))).collect());
    let here = |n: &str| n.split_once('|').and_then(|(x, own)| Some(format!("{}|{own}", xrefs.get(x)?)));
    let layers: Vec<_> = file.layers.iter().filter(|l| here(&l.name).is_some()).cloned().collect();
    let used: BTreeSet<String> = layers.iter().map(|l| l.linetype.to_ascii_uppercase()).collect();
    let linetypes: Vec<_> = file.linetypes.iter().filter(|t| used.contains(&t.name.to_ascii_uppercase())).cloned().collect();
    let used: BTreeSet<String> = linetypes.iter().flat_map(|t| &t.pattern).filter_map(|e| Some(e.style.as_ref()?.to_ascii_uppercase())).collect();
    let styles: Vec<_> = file.text_styles.iter().filter(|t| used.contains(&t.name.to_ascii_uppercase())).cloned().collect();
    merge_named(&mut src.layers, &layers, |l| &l.name);
    merge_named(&mut src.linetypes, &linetypes, |t| &t.name);
    merge_named(&mut src.text_styles, &styles, |t| &t.name);
    if xrefs.exact.iter().all(|(from, to)| to.eq_ignore_ascii_case(from)) {
        return;
    }
    let rename = |n: &mut String| {
        if let Some(to) = here(n) {
            *n = to;
        }
    };
    // XDATA names those layers too.
    src.rename_xdata_layers(|n| here(n));
    for l in &mut src.layers {
        rename(&mut l.name);
        rename(&mut l.linetype);
    }
    src.linetypes.iter_mut().for_each(|t| rename(&mut t.name));
    // Objects that sit on one of those layers or use one of those linetypes, on the sheets and in the copied blocks, and the
    // layers a viewport freezes or recolors.
    let touched = |e: &Entity| {
        let named = |n: &str| here(n).is_some();
        let kind = match &e.kind {
            EntityKind::Viewport(v) => v.frozen_layers.iter().chain(v.layer_colors.iter().map(|(n, _)| n)).any(|n| named(n)),
            EntityKind::Insert(i) => {
                i.attribs.iter().any(|a| a.props.layer.as_deref().is_some_and(named) || a.props.linetype.as_deref().is_some_and(named))
            }
            _ => false,
        };
        kind || named(&e.common.layer) || named(&e.common.linetype)
    };
    let take = |e: &Entity| touched(e).then_some(());
    let put = |e: &mut Entity, ()| {
        rename(&mut e.common.layer);
        rename(&mut e.common.linetype);
        match &mut e.kind {
            EntityKind::Viewport(v) => v.frozen_layers.iter_mut().chain(v.layer_colors.iter_mut().map(|(n, _)| n)).for_each(rename),
            EntityKind::Insert(i) => {
                for a in &mut i.attribs {
                    a.props.layer.iter_mut().chain(a.props.linetype.iter_mut()).for_each(rename);
                }
            }
            _ => {}
        }
    };
    for l in &mut src.layouts {
        l.entities.modify_each(take, put);
    }
    for b in src.blocks.values_mut() {
        if b.entities.iter().any(|e| touched(e)) {
            Arc::make_mut(b).entities.modify_each(take, put);
        }
    }
}

/// The file an image names.
fn image_path(e: &Entity) -> Option<&str> {
    if let EntityKind::Image(i) = &e.kind { Some(&i.path) } else { None }
}

/// The bytes of the file at `path`, held to the automation roots.
fn read_bytes(path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(path).map_err(|e| bad(ID, e))?;
        crate::capped_read::read_capped(std::path::Path::new(path), super::super::file::MAX_DRAWING_BYTES)
            .map_err(|e| bad(ID, format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad(ID, format!("{path}: paths are not available on the web; pass `data`")))
}

/// The layout names a drawing has, without letter case, to find free ones among: a damaged file can bring thousands of
/// layouts of one name.
struct LayoutNames {
    taken: BTreeSet<String>,
    /// The first number that may be free after a name.
    next: BTreeMap<String, usize>,
}

impl LayoutNames {
    fn of(d: &Drawing) -> LayoutNames {
        LayoutNames { taken: d.layouts.iter().map(|l| l.name.to_ascii_lowercase()).collect(), next: BTreeMap::new() }
    }

    /// `name`, or `name (2)`, `name (3)`… when it is taken.
    fn free(&mut self, name: &str) -> String {
        let taken = |n: &str| self.taken.contains(&n.to_ascii_lowercase());
        if !taken(name) {
            return name.to_string();
        }
        // Room for the number within the longest layout name.
        let base: String = name.chars().take(240).collect();
        let i = self.next.entry(base.to_ascii_lowercase()).or_insert(2);
        while taken(&format!("{base} ({i})")) {
            *i += 1;
        }
        format!("{base} ({i})")
    }

    fn take(&mut self, name: &str) -> String {
        let name = self.free(name);
        self.taken.insert(name.to_ascii_lowercase());
        name
    }
}

/// Copy layout `l` of `src` into `d` as its last tab, called `name`. `links` gets each object's handle there and
/// here.
fn copy_layout(d: &mut Drawing, src: &Drawing, l: &Layout, name: &str, renames: &Renames, links: &mut BTreeMap<Handle, Handle>) {
    let mut entities = cadcraft_doc::EntityStore::new();
    for e in l.entities.iter() {
        let c = adopt(d, src, e, renames);
        d.ensure_layer(&c.common.layer);
        links.insert(e.handle, c.handle);
        entities.push(c);
    }
    let page = page_of(d, src, &l.page);
    let ucs = l.ucs.clone().map(|mut u| {
        u.name = ucs_name(d, src, &u.name).unwrap_or_default();
        u
    });
    let tab_order = d.layouts.iter().map(|l| l.tab_order).max().unwrap_or(0).saturating_add(1);
    d.layouts.push(Layout {
        name: name.to_string(),
        tab_order,
        tab_identity: Default::default(),
        page,
        entities,
        view: l.view,
        ucs,
        ucs_previous: Vec::new(),
        limits: l.limits,
        flags: l.flags,
        block_name: None,
    });
    super::forget_record_under_new_layout(d, name);
}

/// The page setup of a layout of `src` for `d`, which gets the plot style table it names if that
/// is kept with the file.
fn page_of(d: &mut Drawing, src: &Drawing, page: &PageSetup) -> PageSetup {
    let mut page = page.clone();
    // A page that leaves its unit to the drawing keeps the one it had there.
    if page.paper_mm.is_none() && cadcraft_render::paper::paper_unit_mm(src) != cadcraft_render::paper::paper_unit_mm(d) {
        page.paper_mm = Some(cadcraft_render::paper::paper_unit_mm(src) == 1.0);
    }
    // Handles of the file (a shade plot object) name other things here.
    if let Some(kept) = &mut page.file_plot_settings {
        kept.tags.retain(|t| !is_handle_group(t.code));
    }
    let named = |t: &&cadcraft_doc::PlotStyleTable| t.name.eq_ignore_ascii_case(&page.plot_style_table);
    if !d.plot_style_tables.iter().any(|t| named(&t))
        && let Some(t) = src.plot_style_tables.iter().find(named)
    {
        d.plot_style_tables.push(t.clone());
    }
    page
}

/// The named UCS `name` of `src` in `d`: added when `d` has none of that name. `None` when `src`
/// has no such UCS, or `d` has another one under the name; the axes stay with what named it.
fn ucs_name(d: &mut Drawing, src: &Drawing, name: &str) -> Option<String> {
    let find = |all: &[Ucs]| all.iter().find(|u| u.name.eq_ignore_ascii_case(name)).cloned();
    let theirs = find(&src.ucss)?;
    match find(&d.ucss) {
        Some(ours) => (ours.origin == theirs.origin && ours.x_axis == theirs.x_axis && ours.y_axis == theirs.y_axis).then_some(ours.name),
        None => {
            d.ucss.push(theirs.clone());
            Some(theirs.name)
        }
    }
}

/// Whether object `e` names other objects, which its copy must not name by their handles there.
fn linked(e: &Entity) -> bool {
    let kind = match &e.kind {
        EntityKind::Viewport(_) => true,
        EntityKind::Hatch(h) => h.loops.iter().any(|l| !l.sources.is_empty()),
        EntityKind::Dimension(dm) => !dm.assoc.is_empty(),
        _ => false,
    };
    kind || e.common.xdata.iter().any(|t| is_handle_group(t.code))
}

/// Point the objects of layout `to`, copied from `from`, at one another's copies: a viewport at
/// its clipping object, a hatch at its boundary objects, a dimension at the objects it measures,
/// extended data at the objects it names. A link to an object that was not copied goes.
fn relink_layout(d: &mut Drawing, src: &Drawing, from: &Layout, to: &str, links: &BTreeMap<Handle, Handle>) {
    let Some(at) = d.layouts.iter().position(|l| l.name == to) else { return };
    for e in from.entities.iter().filter(|e| linked(e)) {
        let Some(copy) = links.get(&e.handle) else { continue };
        let ucs = match &e.kind {
            EntityKind::Viewport(v) => v.ucs.as_ref().map(|u| {
                let mut name = |n: &Option<String>| n.as_deref().and_then(|n| ucs_name(d, src, n));
                (name(&u.named), name(&u.base))
            }),
            _ => None,
        };
        let Some(l) = d.layouts.get_mut(at) else { return };
        l.entities.modify(*copy, |c| {
            relink_one(c, e, links);
            if let (EntityKind::Viewport(v), Some((named, base))) = (&mut c.kind, ucs)
                && let Some(u) = &mut v.ucs
            {
                // An orthographic UCS without its base is only its axes.
                if u.base.is_some() && base.is_none() {
                    u.ortho = 0;
                }
                (u.named, u.base) = (named, base);
            }
        });
    }
}

/// [`relink_layout`] for the objects of the copied blocks.
fn relink_blocks(d: &mut Drawing, src: &Drawing, copied: &[CopiedBlock], links: &BTreeMap<Handle, Handle>) {
    for b in copied {
        let Some(from) = src.blocks.get(&b.from) else { continue };
        for e in from.entities.iter().filter(|e| linked(e)) {
            if let Some(copy) = b.objects.get(&e.handle)
                && let Some(to) = d.blocks.get_mut(&b.to)
            {
                Arc::make_mut(to).entities.modify(*copy, |c| relink_one(c, e, links));
            }
        }
    }
}

/// Point copy `c` of `from` at the copies of what `from` names.
fn relink_one(c: &mut Entity, from: &Entity, links: &BTreeMap<Handle, Handle>) {
    relink_tags(&mut c.common.xdata, links);
    match (&mut c.kind, &from.kind) {
        (EntityKind::Viewport(v), _) => {
            v.clip = v.clip.and_then(|h| links.get(&h).copied());
            // The visual style, sun and the like, which only the file has.
            v.extra.retain(|t| !is_handle_group(t.code));
        }
        // From the file's own links: those of a copied block's objects are moved along already.
        (EntityKind::Hatch(h), EntityKind::Hatch(from)) => {
            for (l, from) in h.loops.iter_mut().zip(&from.loops) {
                l.sources = from.sources.iter().filter_map(|h| links.get(h).copied()).collect();
            }
            h.associative = from.associative && h.loops.iter().any(|l| !l.sources.is_empty());
        }
        // A layout's dimension of model space objects stays without.
        (EntityKind::Dimension(c), EntityKind::Dimension(from)) => c.assoc = from.assoc.iter().filter_map(|a| relink_assoc(a, links)).collect(),
        _ => {}
    }
}

fn relink_assoc(a: &DimAssoc, links: &BTreeMap<Handle, Handle>) -> Option<DimAssoc> {
    let snap = match &a.snap {
        AssocSnap::Intersection { other } => AssocSnap::Intersection { other: *links.get(other)? },
        other => other.clone(),
    };
    Some(DimAssoc { point: a.point.clone(), handle: *links.get(&a.handle)?, snap })
}

/// Extended data's handles: a copied object's copy, else none. A room label's link is left to [`roomtag::relink`], which
/// reads the file's handles.
fn relink_tags(tags: &mut [RawTag], links: &BTreeMap<Handle, Handle>) {
    let mut label = false;
    for t in tags {
        if t.code == 1001 {
            label = roomtag::is_link(t.value.trim());
        }
        if label || !is_handle_group(t.code) {
            continue;
        }
        t.value = Handle::parse_hex(t.value.trim()).and_then(|h| links.get(&h)).map_or_else(|| "0".to_string(), |h| h.hex());
    }
}

/// The groups of `file` all of whose objects were copied. One whose name is taken becomes unnamed.
/// Returns how many the drawing's group limit left out.
fn copy_groups(d: &mut Drawing, file: &Drawing, placed: &BTreeMap<Handle, Handle>) -> usize {
    let mut left_out = 0;
    let mut used: BTreeSet<String> = d.groups.iter().map(|g| g.name.to_ascii_uppercase()).collect();
    let mut unnamed = 0usize;
    for g in &file.groups {
        // A file can list objects that are gone.
        let there = g.members.iter().filter(|h| file.entity(**h).is_some());
        let Some(members) = there.map(|h| placed.get(h).copied()).collect::<Option<Vec<_>>>() else { continue };
        if members.is_empty() {
            continue;
        }
        if d.groups.len() >= groups::MAX_GROUPS {
            left_out += 1;
            continue;
        }
        let mut name = g.name.clone();
        while !groups::valid_name(&name) || used.contains(&name.to_ascii_uppercase()) {
            unnamed += 1;
            name = format!("*A{unnamed}");
            if !used.contains(&name) {
                break;
            }
        }
        used.insert(name.to_ascii_uppercase());
        d.groups.push(Group { name, members, ..g.clone() });
    }
    left_out
}

/// The geometric constraints among the copied objects. Dimensional ones are left out, as their
/// parameters are the file's: returns how many.
fn copy_constraints(d: &mut Drawing, src: &Drawing, placed: &BTreeMap<Handle, Handle>) -> usize {
    let mut left_out = 0;
    let mut last = d.constraints.iter().map(|c| c.id).max().unwrap_or(0);
    for c in &src.constraints {
        let Some(refs) = c.refs.iter().map(|r| Some(cadcraft_doc::GeomRef { handle: *placed.get(&r.handle)?, ..*r })).collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if c.kind.is_dimensional() {
            left_out += 1;
            continue;
        }
        last = last.saturating_add(1);
        d.constraints.push(cadcraft_doc::Constraint { id: last, refs, ..c.clone() });
    }
    left_out
}

/// The dictionary at `root` and what it holds, when that is a field. One that holds annotation
/// scales too stays behind: they name the file's scale list.
fn field_tree(index: &BTreeMap<Handle, &ForeignObject>, root: Option<Handle>) -> Option<Vec<Handle>> {
    let tree = Foreign::tree_in(index, root?);
    let kinds = || tree.iter().filter_map(|h| index.get(h)).map(|o| o.kind.to_ascii_uppercase());
    (kinds().any(|k| k == "FIELD") && !kinds().any(|k| k.contains("CONTEXTDATA"))).then_some(tree)
}

/// Take the fields off the attribute definitions of `src`, and return what the file kept before
/// that, for [`copy_fields`]. [`adopt`] would copy them while the handles of the other objects are
/// not known yet, and a field can name one.
fn take_attdef_fields(src: &mut Drawing) -> Arc<Foreign> {
    let all = src.foreign.clone();
    let index = all.object_index();
    let stores = src.layouts.iter().map(|l| &l.entities).chain(src.blocks.values().map(|b| &b.entities));
    let definitions = stores.flat_map(|s| s.iter()).filter(|e| matches!(e.kind, EntityKind::AttDef(_))).map(|e| e.handle);
    let with_field: Vec<Handle> = definitions.filter(|h| field_tree(&index, all.entities.get(h).and_then(|x| x.xdict)).is_some()).collect();
    for h in with_field {
        if let Some(x) = Arc::make_mut(&mut src.foreign).entities.get_mut(&h) {
            x.xdict = None;
        }
    }
    all
}

/// The fields (texts another program keeps up to date: a date, a sheet name) of the copied objects
/// and of their attributes, with the extended data of the attributes. CADCraft shows their text as
/// it was last worked out and keeps the field for the program that made it. Returns how many links
/// to objects that were not copied went.
fn copy_fields(d: &mut Drawing, src: &Foreign, links: &BTreeMap<Handle, Handle>) -> usize {
    let index = src.object_index();
    let mut cleared = 0;
    let mut take = |d: &mut Drawing, tree: &[Handle], owner: Handle| -> Option<Handle> {
        let fresh: Vec<Handle> = (0..tree.len() + 2).map(|_| d.new_handle()).collect();
        cleared += Arc::make_mut(&mut d.foreign).adopt_linked_tree(src, &index, tree, &fresh, owner, links);
        fresh.first().copied()
    };
    for (from, to) in links {
        // An attribute definition has brought another dictionary of its own ([`adopt`]).
        if d.foreign.entities.get(to).is_some_and(|x| x.xdict.is_some()) {
            continue;
        }
        if let Some(tree) = field_tree(&index, src.entities.get(from).and_then(|x| x.xdict)) {
            let xdict = take(d, &tree, *to);
            let foreign = Arc::make_mut(&mut d.foreign);
            foreign.entities.entry(*to).or_default().xdict = xdict;
            // A table's fields are in its content object, which is compared with the table on save.
            if let Some(table) = src.tables.get(from) {
                foreign.tables.insert(*to, table.clone());
            }
        }
    }
    // An attribute is known by its reference's handle, its tag and its place.
    for ((kind, key), kept) in src.records.iter().filter(|((kind, _), _)| kind == "ATTRIB") {
        let Some((insert, rest)) = key.split_once('/') else { continue };
        let Some(to) = Handle::parse_hex(insert).and_then(|h| links.get(&h)) else { continue };
        let tree = field_tree(&index, kept.xdict);
        if tree.is_none() && kept.xdata.is_empty() {
            continue;
        }
        let key = (kind.clone(), format!("{}/{rest}", to.hex()));
        let xdict = tree.and_then(|tree| {
            let owner = d.new_handle();
            Arc::make_mut(&mut d.foreign).targets.insert(owner, key.clone());
            take(d, &tree, owner)
        });
        let mut xdata = kept.xdata.clone();
        relink_tags(&mut xdata, links);
        let extra = Arc::make_mut(&mut d.foreign).records.entry(key).or_default();
        (extra.xdict, extra.xdata) = (xdict, xdata);
    }
    cleared
}

/// `layout.template {path | data, layouts?, list?}`: add layouts of a file, or list them.
pub(super) fn run_template(s: &mut Session, p: &Value) -> Result<Value> {
    let source = match (str_param(p, "path"), str_param(p, "data")) {
        (Some(path), _) => Source::open(path)?,
        (None, Some(data)) => {
            let bytes = base64_decode(data).ok_or_else(|| bad(ID, "invalid base64"))?;
            Source::read(&bytes, str_param(p, "name").unwrap_or("template.dwt"), None)?
        }
        (None, None) => return Err(bad(ID, "`path` or `data` (base64) is required")),
    };
    if bool_or(p, "list", false) {
        return Ok(source.describe(s.doc()?));
    }
    let names = match p.get("layouts") {
        None | Some(Value::Null) => source.names(),
        Some(Value::String(t)) => source.matching(t)?,
        Some(Value::Array(all)) => {
            let mut names: Vec<String> = Vec::new();
            for v in all {
                let n = v.as_str().ok_or_else(|| bad(ID, "`layouts` is a list of layout names"))?;
                let n = source.exact_name(n).ok_or_else(|| source.no_layout(n))?;
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            if names.is_empty() {
                return Err(bad(ID, "name one or more layouts"));
            }
            names
        }
        Some(_) => return Err(bad(ID, "`layouts` is a list of layout names, or names and wildcards separated by commas")),
    };
    let r = source.add(s, &names)?;
    report(s, &r);
    Ok(r)
}

/// Say on the command line what [`Source::add`] did.
pub(super) fn report(s: &mut Session, r: &Value) {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let file = text(r, "file");
    for l in r.get("layouts").and_then(Value::as_array).into_iter().flatten() {
        let (name, from) = (text(l, "name"), text(l, "from"));
        s.echo(if name == from {
            format!("Layout \"{name}\" added from {file}.")
        } else {
            format!("Layout \"{from}\" added from {file} as \"{name}\".")
        });
    }
    for note in r.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        s.echo(note.to_string());
    }
}
