//! WBLOCK (its JSON form) and -WBLOCK at the command line: objects, a block or the whole drawing
//! written to a drawing file.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadcraft_doc::foreign::ForeignKey;
use cadcraft_doc::{AssocSnap, Drawing, Entity, EntityKind, Handle};
use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde_json::{Value, json};

use super::super::curves::{KW, on_locked_layer};
use super::super::file::{
    Version, drops_unknown, dwg_notes, lost_message, lost_writing, new_folder, own_version, report_dwg_notes, report_lost, report_new_folder,
};
use super::super::machines::{SelOutcome, SelectPhase};
use super::super::modify::erase_kept;
use super::super::{CommandSpec, bad, point_param, str_param, targets};
use super::insert_file::stem;
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn wblock_spec() -> CommandSpec {
    CommandSpec::new("wblock", "Write Block", run_wblock)
        .alias(&["w"])
        .params("{path, name? (a block, or \"*\" for the whole drawing) | handles?, base?}")
}

/// -WBLOCK erases the objects it writes, whatever its mOde option says: AutoCAD 2024 does, and
/// keeps "Object conversion=Delete" as the setting. OOPS brings them back, as after ERASE.
pub(super) fn dash_wblock_spec() -> CommandSpec {
    CommandSpec::new("-wblock", "Write Block", run_dash_wblock)
        .params("{path, name? | handles?, base?} (the objects written are erased)")
        .interactive(|_| Ok(Box::new(DashWblockM::default())))
}

/// The web build has no file system: -WBLOCK would erase objects it can't save.
const NO_FILES: &str = "files can't be written in the web build";

/// What WBLOCK writes.
enum Source<'a> {
    /// These objects, `base` becoming the written drawing's origin.
    Objects(&'a [Handle], Vec2),
    /// A block's objects, from its base point or `base` (in block coordinates).
    Block(&'a str, Option<Vec2>),
    /// The whole drawing.
    Whole,
}

fn run_wblock(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("wblock", "`path` is required"))?.to_string();
    let base = point_param(p, "base");
    let folder = new_folder(&path);
    let (entities, bytes, lost, version, notes) = match str_param(p, "name") {
        Some("*") => write(s, "wblock", &path, Source::Whole)?,
        Some(name) => write(s, "wblock", &path, Source::Block(name, base))?,
        None => write(s, "wblock", &path, Source::Objects(&targets(s, p)?, base.unwrap_or(Vec2::ZERO)))?,
    };
    let mut r = json!({ "path": path, "entities": entities, "bytes": bytes });
    report_new_folder(s, &mut r, folder);
    report_lost(s, &mut r, &path, version, &lost);
    report_dwg_notes(s, &mut r, notes);
    Ok(r)
}

fn run_dash_wblock(s: &mut Session, p: &Value) -> Result<Value> {
    if cfg!(target_arch = "wasm32") {
        return Err(bad("-wblock", NO_FILES));
    }
    let path = str_param(p, "path").ok_or_else(|| bad("-wblock", "`path` is required"))?.to_string();
    let base = point_param(p, "base");
    let folder = new_folder(&path);
    let (entities, bytes, lost, version, notes) = match str_param(p, "name") {
        Some(name) => write(s, "-wblock", &path, Source::Block(name, base))?,
        None => {
            let hs = targets(s, p)?;
            // As at the command line, nothing selected writes no file.
            if !hs.iter().any(|h| s.doc().is_ok_and(|d| d.entity(*h).is_some())) {
                return Err(bad("-wblock", "no objects selected"));
            }
            refuse_locked(s, &hs)?;
            let written = write(s, "-wblock", &path, Source::Objects(&hs, base.unwrap_or(Vec2::ZERO)))?;
            erase(s, &hs)?;
            written
        }
    };
    let mut r = json!({ "path": path, "entities": entities, "bytes": bytes });
    report_new_folder(s, &mut r, folder);
    report_lost(s, &mut r, &path, version, &lost);
    report_dwg_notes(s, &mut r, notes);
    Ok(r)
}

/// Write `what` to `path` through the io hooks; the objects written, the file's size, what the
/// file left out (a DWG's unwritten types, a DXF before 2007's proxies with string streams), the
/// version it was written at and what a DWG keeps only in part, for the caller to report as a
/// save does. The written drawing keeps the source's settings and styles, as AutoCAD's -WBLOCK
/// does: its units ($INSUNITS, $MEASUREMENT), so a block from a metric drawing is not declared in
/// inches and scaled on insert, and its defaults (text size, current styles, annotation scales).
/// A block that declares units of its own (1 to 24, the codes of $INSUNITS) is written in those
/// (#4422); an unknown code keeps the source's units.
fn write(s: &Session, cmd: &str, path: &str, what: Source) -> Result<(usize, usize, BTreeMap<String, usize>, Version, Vec<String>)> {
    let src = s.doc()?;
    // The base point becomes the written drawing's origin in X and Y: by default 0,0 for objects
    // and the block's base point for a block.
    let d = match what {
        Source::Whole => {
            // The written drawing is a drawing of its own, and opens on Model: from a layout too,
            // and whatever $TILEMODE the drawing was read with.
            let mut d = src.clone();
            d.detach_floor();
            d.header.set_i64("TILEMODE", 1);
            d.blocks.remove(crate::blockedit::OUTSIDE);
            d
        }
        Source::Block(name, base) => {
            let b = src.block(name).filter(|b| b.name != crate::blockedit::OUTSIDE).ok_or_else(|| bad(cmd, format!("no block `{name}`")))?;
            let m = Mat3::translate(-base.unwrap_or(b.base.xy()));
            let mut d = with_objects(src, b.entities.iter().map(|e| moved(e, &m)));
            // `moved` works in X and Y only, and some kinds hold no Z it could shift: the objects
            // keep their heights and $INSBASE the base point's, so INSERT puts them back at the
            // same height (#4423). `base` is a 2D point and says nothing about Z.
            d.header.set("INSBASE", cadcraft_doc::HVal::Point(Vec3::new(0.0, 0.0, b.base.z)));
            // The block's coordinates are in its own units; a unitless block, or one with a code
            // outside $INSUNITS' 1 to 24 (a malformed file's), keeps the source's.
            if (1..=24).contains(&b.units) {
                d.header.set_i64("INSUNITS", i64::from(b.units));
            }
            d
        }
        Source::Objects(hs, base) => {
            let m = Mat3::translate(-base);
            // The written drawing has the dynamic blocks without the blocks they came from.
            super::roomtag::check_copy(src, cmd, hs.iter().filter_map(|h| src.entity(*h)).map(AsRef::as_ref))?;
            with_objects(src, hs.iter().filter_map(|h| src.entity(*h)).map(|e| moved(e, &m)))
        }
    };
    let mut d = std::sync::Arc::new(d);
    // The whole drawing keeps the editor's model and the definition. Other sources already get new handles.
    if matches!(what, Source::Whole)
        && let Some(name) = s.state()?.edited_key()
    {
        crate::blockedit::copies::for_export(&mut d, name);
    }
    super::roomtag::refresh(&mut d);
    // The written file is another drawing: its records get new handles.
    if d.foreign.keep_handles {
        let doc = std::sync::Arc::make_mut(&mut d);
        std::sync::Arc::make_mut(&mut doc.foreign).keep_handles = false;
    }
    let hooks = super::super::file::io().ok_or_else(|| bad(cmd, "file formats are not available in this build"))?;
    let bytes = (hooks.write)(&d, path).map_err(|e| bad(cmd, e))?;
    // Through a temporary file, as SAVE writes, so a failed write keeps the file it replaces.
    #[cfg(not(target_arch = "wasm32"))]
    crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
    #[cfg(not(target_arch = "wasm32"))]
    crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), &bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
    // The web build has no file system: hand the file to the browser as a download, as EXPORT and SAVE do.
    #[cfg(target_arch = "wasm32")]
    super::super::exchange::deliver_file(cmd, path, &bytes, super::super::file::deliver())?;
    // The written drawing's own version: the writer is given no other.
    let version = own_version(&d, path);
    let lost = lost_writing(&d, path, version);
    let notes = if drops_unknown(path) { dwg_notes(&d, version) } else { Vec::new() };
    Ok((d.model.len(), bytes.len(), lost, version, notes))
}

/// Say on the command line what the file written at `path` and `version` left out, and what a
/// DWG keeps only in part (`notes`).
fn echo_not_saved(s: &mut Session, path: &str, version: Version, lost: &BTreeMap<String, usize>, notes: Vec<String>) {
    if let Some(msg) = lost_message(path, version, lost) {
        s.echo(msg);
    }
    for note in notes {
        s.echo(note);
    }
}

/// A new drawing of `ents`, with `src`'s settings and the layers, linetypes, styles and blocks
/// they use, as AutoCAD's WBLOCK writes them (#2423): what nothing in it uses is purged, and
/// the defaults and the current ones stay. Its insertion base is 0,0.
fn with_objects(src: &Drawing, ents: impl Iterator<Item = Entity>) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.header = src.header.clone();
    // Its objects are all in model space: it opens there, whatever tab the drawing was saved on.
    d.header.set_i64("TILEMODE", 1);
    d.layers = src.layers.clone();
    d.linetypes = src.linetypes.clone();
    d.text_styles = src.text_styles.clone();
    d.dim_styles = src.dim_styles.clone();
    d.mleader_styles = src.mleader_styles.clone();
    d.table_styles = src.table_styles.clone();
    d.mline_styles = src.mline_styles.clone();
    d.scales = src.scales.clone();
    d.blocks = src.blocks.clone();
    d.blocks.remove(crate::blockedit::OUTSIDE);
    d.header.set("INSBASE", cadcraft_doc::HVal::Point(Vec3::ZERO));
    // No new handle is one of the source's: a link to an object that is not written names nothing.
    d.handseed = d.handseed.max(src.handseed);
    // The copied blocks keep their objects' handles, so the new ones start above them.
    let kept: Vec<Handle> = d.blocks.values().flat_map(|b| b.entities.iter().map(|e| e.handle)).collect();
    for h in kept {
        d.bump_handseed(h);
    }
    // Those the source's seed is not above are skipped one by one: its objects in the reserved band,
    // and the layers, styles and other records of its file. The copies' own data replaces this list.
    for e in src.model.iter().chain(src.layouts.iter().flat_map(|l| l.entities.iter())) {
        d.reserve_handle(e.handle);
    }
    let mut taken = src.foreign.handles.clone();
    taken.extend(src.foreign.targets.iter().map(|(h, k)| (*h, k.clone())));
    taken.extend(src.foreign.objects.iter().map(|o| (o.handle, Default::default())));
    std::sync::Arc::make_mut(&mut d.foreign).handles = taken;
    let mut ents: Vec<Entity> = ents.collect();
    let copies = renumber(&mut d, &mut ents);
    for mut e in ents {
        super::roomtag::cut(&mut e);
        d.model.push(e);
    }
    super::roomtag::relink(&mut d, &copies);
    // What CADCraft doesn't model goes along too: -WBLOCK erases the objects it writes. The map gains
    // the copies of their dictionaries, of the records in these and of attributes.
    let mut copies: BTreeMap<Handle, Handle> = copies.into_iter().collect();
    let kept = src.foreign.for_copies_elsewhere(&mut copies, || d.new_handle());
    d.foreign = std::sync::Arc::new(kept);
    super::purge::purge_unused(&mut d);
    // The objects in the blocks keep their handles, and can name a written object too. The objects of
    // a block written by its name can be here twice, in the block too: each names those it is with.
    let in_blocks: BTreeMap<Handle, Handle> = d.blocks.values().flat_map(|b| b.entities.iter().map(|e| (e.handle, e.handle))).collect();
    let mut links = in_blocks.clone();
    links.extend(copies);
    // A layer or another record saving writes itself is still named by its handle in the source: it
    // gives it the new one. A handle of anything else becomes 0: here it can be another object's.
    let records = records(&d, &in_blocks);
    let record = |links: &BTreeMap<Handle, Handle>, h: Handle| records.contains(&h) && !links.contains_key(&h);
    crate::cmd::xdata_links::follow(&mut d.model, &links, |h| record(&links, h));
    links.extend(in_blocks);
    let blocks: Vec<String> = d.blocks.keys().cloned().collect();
    crate::cmd::xdata_links::follow_in_blocks(&mut d, &blocks, &links, |h| record(&links, h));
    d
}

/// The handles in the source of the records that the written drawing `d` can still have: saving gives
/// each its new one, or clears it when it is a layer's or another table record's and that was purged.
/// A group, a style or a layout that `d` is without, and an attribute of a reference not `in_blocks`,
/// are not among them: saving would keep their handles as read.
fn records(d: &Drawing, in_blocks: &BTreeMap<Handle, Handle>) -> BTreeSet<Handle> {
    let mut here: HashSet<ForeignKey> = HashSet::from([("NOD/ACAD_LAYOUT".into(), "MODEL".into())]);
    let mut add = |kind: &str, name: &str| here.insert((kind.into(), name.trim().to_ascii_uppercase()));
    d.groups.iter().for_each(|g| _ = add("NOD/ACAD_GROUP", &g.name));
    d.table_styles.iter().for_each(|t| _ = add("NOD/ACAD_TABLESTYLE", &t.name));
    d.mleader_styles.iter().for_each(|t| _ = add("NOD/ACAD_MLEADERSTYLE", &t.name));
    d.mline_styles.iter().for_each(|t| _ = add("NOD/ACAD_MLINESTYLE", &t.name));
    d.layouts.iter().for_each(|l| _ = add("NOD/ACAD_LAYOUT", &l.name));
    let kept = |key: &ForeignKey| match key.0.as_str() {
        "ATTRIB" => key.1.split_once('/').and_then(|(h, _)| Handle::parse_hex(h)).is_some_and(|h| in_blocks.contains_key(&h)),
        "NOD/ACAD_GROUP" | "NOD/ACAD_TABLESTYLE" | "NOD/ACAD_MLEADERSTYLE" | "NOD/ACAD_MLINESTYLE" | "NOD/ACAD_LAYOUT" => here.contains(key),
        _ => true,
    };
    d.foreign.targets.iter().filter(|(_, key)| kept(key)).map(|(h, _)| *h).collect()
}

/// Give `ents` new handles of `d`, their links to each other following ([`relink`]). Returns the
/// old and the new handle of each.
pub(crate) fn renumber(d: &mut Drawing, ents: &mut [Entity]) -> Vec<(Handle, Handle)> {
    let copies: Vec<(Handle, Handle)> = ents.iter_mut().map(|e| (std::mem::replace(&mut e.handle, d.new_handle()), e.handle)).collect();
    // Once every object has its new handle: a link can name an object that comes later.
    relink(ents, &copies.iter().copied().collect());
    copies
}

/// Point the links of the associative dimensions and hatches among `ents` at the `copies` (old
/// handle to new) of the objects they follow. A dimension point whose object has no copy is no
/// longer attached, and a hatch that misses any of its boundary objects is no longer associative.
pub(in crate::cmd) fn relink(ents: &mut [Entity], copies: &BTreeMap<Handle, Handle>) {
    ents.iter_mut().for_each(|e| relink_kind(&mut e.kind, copies));
}

fn relink_kind(kind: &mut EntityKind, copies: &BTreeMap<Handle, Handle>) {
    match kind {
        EntityKind::Dimension(dm) => dm.assoc.retain_mut(|a| {
            let Some(&to) = copies.get(&a.handle) else { return false };
            a.handle = to;
            if let AssocSnap::Intersection { other } = &mut a.snap {
                let Some(&to) = copies.get(other) else { return false };
                *other = to;
            }
            true
        }),
        EntityKind::Hatch(h) => {
            if h.loops.iter().flat_map(|l| &l.sources).any(|src| !copies.contains_key(src)) {
                h.associative = false;
                h.loops.iter_mut().for_each(|l| l.sources.clear());
            }
            for src in h.loops.iter_mut().flat_map(|l| &mut l.sources) {
                if let Some(&to) = copies.get(src) {
                    *src = to;
                }
            }
        }
        _ => {}
    }
}

fn moved(e: &Entity, m: &Mat3) -> Entity {
    let mut e = e.clone();
    e.kind.transform(m);
    e
}

/// -WBLOCK erases the objects it writes, so it refuses, before writing, any on a locked layer.
fn refuse_locked(s: &Session, hs: &[Handle]) -> Result<()> {
    let why = match hs.iter().collect::<std::collections::HashSet<_>>().into_iter().filter(|h| on_locked_layer(s, **h)).count() {
        0 => return Ok(()),
        1 => "1 object is on a locked layer; unlock it or use WBLOCK, which keeps the objects".to_string(),
        n => format!("{n} objects are on a locked layer; unlock them or use WBLOCK, which keeps the objects"),
    };
    Err(bad("-wblock", why))
}

fn erase(s: &mut Session, hs: &[Handle]) -> Result<()> {
    erase_kept(s, hs)?;
    s.set_selection(Vec::new());
    Ok(())
}

/// The file -WBLOCK writes for a typed name: as named when it ends in .dwg or .dxf, else with
/// .dwg added, as AutoCAD names a drawing.
fn output_path(typed: &str) -> String {
    let t = typed.trim().trim_matches('"');
    let lower = t.to_ascii_lowercase();
    if lower.ends_with(".dwg") || lower.ends_with(".dxf") { t.to_string() } else { format!("{t}.dwg") }
}

/// Whether a file is there to replace; the web has no file system.
fn exists(path: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Outside the automation roots the answer would say whether a file is there; the write
        // that follows is refused anyway.
        crate::file_access::check_write(path).is_ok() && std::path::Path::new(path).exists()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        false
    }
}

/// Where -WBLOCK is in its prompts, as AutoCAD 2024 asks them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ask {
    #[default]
    File,
    /// The file exists: "… already exists, do you want to replace it? [Yes/No] <N>".
    Replace,
    /// A DXF file's decimal places of accuracy.
    Precision,
    /// An existing block, `=` (the block named as the file), `*` (the whole drawing), or Enter
    /// for objects.
    Block,
    Base,
    /// mOde at the base point prompt: asked, but the objects are erased whatever it says.
    Mode,
    Objects,
}

const SAME_NAME: &str = "= (block=output file)";
const WHOLE: &str = "* (whole drawing)";

#[derive(Default)]
struct DashWblockM {
    ask: Ask,
    path: String,
    base: Vec2,
    sel: SelectPhase,
}

impl Interactive for DashWblockM {
    fn name(&self) -> &'static str {
        "WBLOCK"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        if cfg!(target_arch = "wasm32") {
            s.echo(format!("-WBLOCK: {NO_FILES}."));
            return Ok(Step::Cancel);
        }
        s.echo("Current settings: Object conversion=Delete");
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            Ask::File => Prompt::new("Enter name of output file", Accept::TEXT).quoted_name(),
            Ask::Replace => Prompt::new(format!("{} already exists, do you want to replace it?", self.path), KW).kw(&["Yes", "No"]).default("N"),
            Ask::Precision => Prompt::new("Enter decimal places of accuracy (0 to 16)", Accept::NUMBER).kw(&["Binary", "Preview"]).default("16"),
            Ask::Block => {
                Prompt::new("Enter name of existing block", Accept::TEXT).quoted_name().kw(&[SAME_NAME, WHOLE]).default("define new drawing")
            }
            Ask::Base => Prompt::new("Specify insertion base point", Accept::POINT).kw(&["mOde"]),
            Ask::Mode => {
                Prompt::new("Choose mode for selected object conversion", KW).kw(&["Convert to block", "Retain", "Delete"]).default("Delete")
            }
            Ask::Objects => self.sel.prompt(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.ask {
            Ask::File => {
                if let Input::Text(t) = &i
                    && !t.trim().trim_matches('"').is_empty()
                {
                    self.path = output_path(t);
                    self.ask = if exists(&self.path) { Ask::Replace } else { self.after_file(s) };
                }
                Ok(Step::Continue)
            }
            Ask::Replace => match &i {
                // Yes goes on; No, the default, ends the command; anything else is asked again.
                Input::Keyword(k) if k == "Yes" => {
                    self.ask = self.after_file(s);
                    Ok(Step::Continue)
                }
                Input::Keyword(_) | Input::Enter => Ok(Step::Done),
                _ => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
            },
            Ask::Precision => {
                match &i {
                    Input::Enter => self.ask = Ask::Block,
                    // The file is written at full precision whatever is asked.
                    Input::Text(t) if t.trim().parse::<u8>().is_ok_and(|n| n <= 16) => self.ask = Ask::Block,
                    Input::Keyword(k) if k == "Binary" => s.echo("Binary DXF output is not available."),
                    Input::Keyword(_) => {}
                    _ => s.echo("Requires an integer between 0 and 16."),
                }
                Ok(Step::Continue)
            }
            Ask::Block => {
                let name = match &i {
                    Input::Enter => {
                        self.ask = Ask::Base;
                        return Ok(Step::Continue);
                    }
                    Input::Keyword(k) if k == WHOLE => return self.write(s, Source::Whole),
                    Input::Keyword(k) if k == SAME_NAME => stem(&self.path),
                    Input::Text(t) => t.trim().to_string(),
                    // A point (from a LISP list) is a name too: AutoCAD answers Block "0,0" not found.
                    Input::Point(p) => format!("{},{}", p.x, p.y),
                    _ => return Ok(Step::Continue),
                };
                if s.doc()?.block(&name).is_none() {
                    s.echo(format!("Block \"{name}\" not found."));
                    return Ok(Step::Continue);
                }
                self.write(s, Source::Block(&name, None))
            }
            Ask::Base => {
                match i {
                    Input::Keyword(_) => self.ask = Ask::Mode,
                    Input::Enter | Input::Text(_) => s.echo("Point or option keyword required."),
                    Input::Point(p) => {
                        self.base = p;
                        self.sel = SelectPhase::begin(s);
                        if self.sel.done {
                            let picked = self.sel.picked.clone();
                            return self.write_objects(s, &picked);
                        }
                        self.ask = Ask::Objects;
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            Ask::Mode => {
                // Any answer, Enter included, goes back to the base point.
                self.ask = Ask::Base;
                Ok(Step::Continue)
            }
            Ask::Objects => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                // Nothing selected: nothing is written.
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => self.write_objects(s, &hs),
            },
        }
    }
}

impl DashWblockM {
    /// The prompt after the file name: a DXF file's precision, else the block.
    fn after_file(&self, s: &mut Session) -> Ask {
        if self.path.to_ascii_lowercase().ends_with(".dxf") {
            s.echo("Current DXF settings: Precision= 16 Format= ASCII Preview= No");
            Ask::Precision
        } else {
            Ask::Block
        }
    }

    fn write(&self, s: &mut Session, what: Source) -> Result<Step> {
        match write(s, "-wblock", &self.path, what) {
            Ok((.., lost, version, notes)) => echo_not_saved(s, &self.path, version, &lost, notes),
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }

    fn write_objects(&self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        if hs.is_empty() {
            return Ok(Step::Done);
        }
        if let Err(e) = refuse_locked(s, hs) {
            s.echo(e.to_string());
            return Ok(Step::Done);
        }
        match write(s, "-wblock", &self.path, Source::Objects(hs, self.base)) {
            Ok((.., lost, version, notes)) => {
                echo_not_saved(s, &self.path, version, &lost, notes);
                erase(s, hs)?;
            }
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }
}
