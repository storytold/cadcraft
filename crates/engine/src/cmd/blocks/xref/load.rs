//! Loading external references: finding the referenced drawing, reading it through the host's io
//! hooks, and bringing its model space into the xref's block definition with its symbols renamed
//! `xref|name`.
//!
//! A path is looked for as given (relative paths against the host drawing's folder), then by its
//! file name in the host drawing's folder. A path stored in a drawing is followed only to this
//! computer or the host drawing's network share ([`crate::doc_path`]); one that isn't followed and
//! has no file of its name beside the host leaves the xref unresolved. A referenced drawing's own
//! attached xrefs load with it (overlays don't), at most [`MAX_BLOCK_DEPTH`] levels deep; a drawing that is already being
//! loaded further up (a circular reference) is not loaded again. Every failure leaves the xref's
//! block empty with a status saying why; nothing here stops the host drawing from opening.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::foreign::Foreign;
use cadcraft_doc::{Attrib, CellStyle, Drawing, Entity, EntityKind, EntityStore, Handle, MAX_BLOCK_DEPTH, XrefStatus};

use crate::cmd::blocks::purge::{is_linetype_override, override_name};
use crate::doc_path::{self, Refused};

/// Why a file already being loaded further up is not loaded again.
const CIRCULAR: &str = "circular reference";
/// Most objects the xrefs of one drawing load in one go (nested xrefs included).
pub(crate) const MAX_XREF_OBJECTS: usize = 4_000_000;
/// Most referenced files read in one go (nested xrefs included).
const MAX_XREF_FILES: usize = 1000;
/// Largest referenced file read.
#[cfg(not(target_arch = "wasm32"))]
const MAX_XREF_BYTES: u64 = 512 << 20;
/// Most bytes read from referenced files in one go (nested xrefs included).
#[cfg(not(target_arch = "wasm32"))]
const MAX_XREF_TOTAL_BYTES: u64 = 1 << 30;

/// The kinds of named symbols an object can refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Sym {
    Layer,
    Linetype,
    Style,
    DimStyle,
    Block,
    MLeaderStyle,
    TableStyle,
}

/// Names no xref brings: layer 0 and the built-in linetypes stay the host's.
fn shared(sym: Sym, name: &str) -> bool {
    name.is_empty()
        || match sym {
            Sym::Layer => name == "0",
            Sym::Linetype => ["ByLayer", "ByBlock", "Continuous"].iter().any(|n| n.eq_ignore_ascii_case(name)),
            _ => false,
        }
}

/// Whether `name` starts with `prefix`, ignoring ASCII case.
pub(crate) fn has_prefix(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// Rename the symbols entity `e` refers to (`f` returns the new name, or `None` to keep it).
pub(crate) fn rename_refs(e: &mut Entity, f: &dyn Fn(Sym, &str) -> Option<String>) {
    let fix = |sym: Sym, n: &mut String| {
        if let Some(to) = f(sym, n) {
            *n = to;
        }
    };
    fix(Sym::Layer, &mut e.common.layer);
    fix(Sym::Linetype, &mut e.common.linetype);
    for layer in cadcraft_doc::xdata_layer_names_mut(&mut e.common.xdata) {
        fix(Sym::Layer, layer);
    }
    let attrib = |a: &mut Attrib| {
        fix(Sym::Style, &mut a.text.style);
        if let Some(m) = &mut a.multiline {
            fix(Sym::Style, &mut m.mtext.style);
        }
        if let Some(l) = &mut a.props.layer {
            fix(Sym::Layer, l);
        }
        if let Some(l) = &mut a.props.linetype {
            fix(Sym::Linetype, l);
        }
    };
    let overrides = |o: &mut serde_json::Map<String, serde_json::Value>| {
        for (_, v) in o.iter_mut().filter(|(k, _)| is_linetype_override(k)) {
            if let Some(to) = override_name(v).and_then(|n| f(Sym::Linetype, &n)) {
                *v = to.into();
            }
        }
    };
    match &mut e.kind {
        EntityKind::Text(t) => fix(Sym::Style, &mut t.style),
        EntityKind::MText(m) => fix(Sym::Style, &mut m.style),
        EntityKind::AttDef(a) => attrib(a),
        EntityKind::Insert(i) => {
            fix(Sym::Block, &mut i.block);
            i.attribs.iter_mut().for_each(attrib);
        }
        EntityKind::Dimension(dm) => {
            fix(Sym::DimStyle, &mut dm.style);
            if let Some(b) = &mut dm.block {
                fix(Sym::Block, b);
            }
            overrides(&mut dm.overrides);
        }
        EntityKind::Leader(l) => {
            fix(Sym::DimStyle, &mut l.style);
            overrides(&mut l.overrides);
        }
        EntityKind::MLine(m) => m.def.elements.iter_mut().for_each(|e| fix(Sym::Linetype, &mut e.linetype)),
        EntityKind::Tolerance(t) => fix(Sym::DimStyle, &mut t.style),
        EntityKind::MLeader(m) => {
            fix(Sym::MLeaderStyle, &mut m.style);
            if let Some(t) = &mut m.text {
                fix(Sym::Style, &mut t.style);
            }
            if let Some(b) = &mut m.block {
                fix(Sym::Block, &mut b.block);
                b.attribs.iter_mut().for_each(attrib);
            }
        }
        EntityKind::Table(t) => fix(Sym::TableStyle, &mut t.style),
        _ => {}
    }
}

/// The linetypes a dimension style names.
pub(crate) fn dim_style_linetypes(t: &mut cadcraft_doc::DimStyle) -> [&mut String; 3] {
    [&mut t.dim_linetype, &mut t.ext_linetype1, &mut t.ext_linetype2]
}

/// The outcome of loading one xref, for the command line.
#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    pub name: String,
    pub status: XrefStatus,
    /// Why it isn't loaded, or the file it was loaded from.
    pub detail: String,
}

impl Outcome {
    pub fn message(&self) -> String {
        match self.status {
            XrefStatus::Loaded if self.name.is_empty() => self.detail.clone(),
            XrefStatus::Loaded => format!("\"{}\" loaded from {}.", self.name, self.detail),
            _ => format!("Xref \"{}\" not loaded: {}.", self.name, self.detail),
        }
    }

    /// A message about an image of the xrefs.
    fn image(note: String) -> Self {
        Self { name: String::new(), status: XrefStatus::Loaded, detail: note }
    }
}

/// What one load (with its nested xrefs) has used so far.
#[derive(Default)]
struct Ctx {
    #[cfg(not(target_arch = "wasm32"))]
    sources: Sources,
    /// The files being loaded, outermost first (a file already here is a circular reference).
    chain: Vec<PathBuf>,
    objects: usize,
    files: usize,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    bytes: u64,
    /// Messages about nested xrefs.
    notes: Vec<String>,
    /// The image files the referenced drawings name.
    images: crate::cmd::image::XrefImages,
}

/// Decoded sources for one traversal. Only keep the drawing *before* loading children:
/// cycles, relative paths and the remaining depth depend on the branch that reached it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Sources {
    entries: std::collections::HashMap<PathBuf, (Vec<u8>, Drawing)>,
    bytes: usize,
    objects: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Sources {
    fn decode(
        &mut self,
        path: &Path,
        depth: usize,
        bytes: Vec<u8>,
        decode: impl FnOnce(&[u8]) -> Result<Drawing, String>,
    ) -> Result<Drawing, String> {
        // Compare the actual input, even for a replacement of the same size and timestamp.
        if let Some((previous, drawing)) = self.entries.get(path)
            && *previous == bytes
        {
            return Ok(drawing.clone());
        }
        let drawing = decode(&bytes)?;
        // Sibling drawings can share children. A flat set of attachments should retain
        // nothing, though a top-level attachment can reuse an earlier nested source.
        if depth == 0 {
            return Ok(drawing);
        }
        // Bound retained inputs and decoded objects independently. Once full, fall back to
        // ordinary decoding. These limits never change which attachments can be imported.
        let total = self.bytes.saturating_add(bytes.len());
        if self.entries.len() < 32 && total <= 64 << 20 && !self.entries.contains_key(path) {
            let objects = self.objects.saturating_add(object_count(&drawing));
            if objects <= MAX_XREF_OBJECTS / 8 {
                self.entries.insert(path.to_owned(), (bytes, drawing.clone()));
                self.bytes = total;
                self.objects = objects;
            }
        }
        Ok(drawing)
    }
}

/// The folder of the host drawing at `host` (a file path).
pub(crate) fn folder(host: Option<&Path>) -> Option<PathBuf> {
    let p = host?.parent()?;
    Some(if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() })
}

/// Why a referenced drawing wasn't found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    NotFound,
    /// The saved path isn't followed, and there is no file of its name beside the host.
    Refused(Refused),
    /// The automation roots don't reach the file ([`crate::file_access`]).
    OutsideRoots,
}

impl Missing {
    /// The status and message a reference gets when its file can't be loaded.
    fn outcome(self, path: &str) -> (XrefStatus, String) {
        match self {
            Self::NotFound => {
                let why = if cfg!(target_arch = "wasm32") { "files are not available on the web" } else { "file not found" };
                (XrefStatus::NotFound, format!("{path}: {why}"))
            }
            Self::Refused(r) => (XrefStatus::Unresolved, format!("{path}: not opened, {r}")),
            Self::OutsideRoots => {
                (XrefStatus::Unresolved, format!("{path}: not opened, automation path rejected: outside the read root (or the write root)"))
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}
#[cfg(target_arch = "wasm32")]
fn canonical(p: &Path) -> PathBuf {
    p.to_path_buf()
}

/// Where to look for a referenced drawing at `path` in the drawing at `host`: the path itself (a
/// relative one against the host's folder), then its file name in the host's folder. Both
/// separators work everywhere. A path stored in a drawing goes through [`doc_path::resolve`]
/// (the refusal is returned); a path the user just `chosen` is used as given.
pub(super) fn candidates(path: &str, host: Option<&Path>, chosen: bool) -> (Vec<PathBuf>, Option<Refused>) {
    let path = path.trim();
    let mut out = Vec::new();
    let mut refused = None;
    if chosen {
        out.push(chosen_path(path, host));
    } else {
        match doc_path::resolve(path, host) {
            Ok(p) => out.push(p),
            Err(Refused::Invalid) => {}
            Err(r) => refused = Some(r),
        }
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if host.is_some()
        && !name.is_empty()
        && let Ok(p) = doc_path::resolve(name, host)
        && !out.contains(&p)
    {
        out.push(p);
    }
    (out, refused)
}

/// The file a path the user just chose names: as given, a relative one against the folder of
/// the drawing at `host`. Backslashes are separators everywhere, as they are when the drawing
/// opens again ([`doc_path::resolve`]): the file chosen is the file the saved path reloads. (A
/// file whose name holds a backslash, possible outside Windows, can't be kept by such a path.)
pub(crate) fn chosen_path(path: &str, host: Option<&Path>) -> PathBuf {
    let path = path.trim();
    let norm = if cfg!(windows) { path.to_string() } else { path.replace('\\', "/") };
    let p = PathBuf::from(norm);
    match folder(host) {
        Some(d) if !p.is_absolute() => d.join(&p),
        _ => p,
    }
}

/// The file a referenced drawing at `path` (saved in the drawing at `host`, or just `chosen` by
/// the user) is loaded from.
pub(crate) fn find(path: &str, host: Option<&Path>, chosen: bool) -> Result<PathBuf, Missing> {
    if path.trim().is_empty() {
        return Err(Missing::NotFound);
    }
    let (files, refused) = candidates(path, host, chosen);
    // Outside the automation roots a place isn't even looked at, so the answer can't tell whether a
    // file is there. A match found by ignoring case is checked again: it can be a link leading out.
    let allowed = |p: &PathBuf| crate::file_access::check_read(p).is_ok();
    let looked_for = files.len();
    let files: Vec<PathBuf> = files.into_iter().filter(allowed).collect();
    let outside = files.len() < looked_for;
    // A match found by ignoring case that the roots refuse counts as outside them too.
    #[cfg(not(target_arch = "wasm32"))]
    let mut refused_match = false;
    #[cfg(not(target_arch = "wasm32"))]
    let found = files.iter().find(|p| p.is_file()).cloned().or_else(|| {
        files.iter().find_map(|p| {
            let c = match case_insensitive(p) {
                Ok(Some(c)) => c,
                Ok(None) => return None,
                Err(()) => {
                    refused_match = true;
                    return None;
                }
            };
            let ok = allowed(&c);
            refused_match |= !ok;
            ok.then_some(c)
        })
    });
    #[cfg(not(target_arch = "wasm32"))]
    let outside = outside || refused_match;
    #[cfg(target_arch = "wasm32")]
    let found: Option<PathBuf> = None;
    found.ok_or(if outside { Missing::OutsideRoots } else { refused.map_or(Missing::NotFound, Missing::Refused) })
}

/// Upper bound on directory entries scanned per path component by [`case_insensitive`].
#[cfg(not(target_arch = "wasm32"))]
const MAX_CASE_SCAN: usize = 10_000;

/// The existing file `p` names when its letters' case is ignored, on file systems that don't
/// ignore it themselves. Drawings made on Windows often store a reference as `PLAN.DWG` for
/// `Plan.dwg`; Windows finds it, and so should Linux. Each missing component is matched against
/// its folder's entries; an exact match always wins, and an ambiguous one finds nothing. `Err` when
/// the automation roots refuse a place it would have to look in.
#[cfg(not(target_arch = "wasm32"))]
fn case_insensitive(p: &Path) -> Result<Option<PathBuf>, ()> {
    use std::path::Component;
    // Under the automation roots a place is probed only when the roots allow it, or when it lies on
    // the way to `p` as it was spelled (which was checked): a name corrected to another case could be
    // a link leading out, and looking inside it would look outside the roots.
    let mut corrected = false;
    let probe = |q: &Path, corrected: bool| (!corrected && p.starts_with(q)) || crate::file_access::check_read(q).is_ok();
    let mut out = PathBuf::new();
    for c in p.components() {
        let Component::Normal(name) = c else {
            out.push(c.as_os_str());
            continue;
        };
        let exact = out.join(name);
        if !probe(&exact, corrected) {
            return Err(());
        }
        if exact.exists() {
            out = exact;
            continue;
        }
        let Some(want) = name.to_str().map(str::to_lowercase) else { return Ok(None) };
        let Ok(entries) = std::fs::read_dir(if out.as_os_str().is_empty() { Path::new(".") } else { &out }) else { return Ok(None) };
        let mut hits = entries.take(MAX_CASE_SCAN).flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.to_lowercase() == want));
        let Some(hit) = hits.next() else { return Ok(None) };
        if hits.next().is_some() {
            return Ok(None);
        }
        out.push(hit.file_name());
        corrected = true;
        if !probe(&out, corrected) {
            return Err(());
        }
    }
    Ok(out.is_file().then_some(out))
}

/// The first bytes of a file [`read`] keeps with the drawing (enough for a DWG's version and the
/// binary DXF sentinel).
const HEAD_BYTES: usize = 4096;

/// Read a drawing file through the host's io hooks, counting its bytes against the load's total.
/// Also returns the [`Stamp`] of the bytes read: taken from the opened file, so it describes them
/// even when the path is pointed at another file meanwhile; `None` when the file changed while it
/// was read (or the system can't tell its time), so an edit in place refuses until it is reloaded.
/// And the first [`HEAD_BYTES`] of those bytes, so what is told from them (a DWG's version, a
/// binary DXF) describes the same read.
fn read(file: &Path, source: Option<(&Path, usize)>, cx: &mut Ctx) -> Result<(Drawing, Option<Stamp>, Vec<u8>), String> {
    let hooks = super::super::super::file::io().ok_or("file formats are not available in this build")?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Read;
        crate::file_access::check_read(file)?;
        let left = MAX_XREF_TOTAL_BYTES.saturating_sub(cx.bytes);
        let limit = MAX_XREF_BYTES.min(left);
        let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let meta = f.metadata().map_err(|e| e.to_string())?;
        let len = meta.len();
        let before = stamp_of(&meta);
        let too_big = || {
            if limit < MAX_XREF_BYTES {
                format!("the referenced files are larger than {} MB together", MAX_XREF_TOTAL_BYTES >> 20)
            } else {
                format!("the file is larger than {} MB", MAX_XREF_BYTES >> 20)
            }
        };
        if len > limit {
            return Err(too_big());
        }
        let mut bytes = Vec::new();
        f.by_ref().take(limit.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let n = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if n > limit {
            return Err(too_big());
        }
        cx.bytes = cx.bytes.saturating_add(n);
        let after = f.metadata().ok().as_ref().and_then(stamp_of);
        let read_as = before.filter(|b| Some(*b) == after);
        let head = bytes.get(..HEAD_BYTES).unwrap_or(&bytes).to_vec();
        let decode = |input: &[u8]| (hooks.read)(input, &file.to_string_lossy());
        // The reader selects the format by extension for some inputs. A link with another
        // extension must still go through that selection.
        let drawing = match source.filter(|(p, _)| p.extension() == file.extension()) {
            Some((path, depth)) => cx.sources.decode(path, depth, bytes, decode)?,
            None => decode(&bytes)?,
        };
        Ok((drawing, read_as, head))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (hooks, file, source, cx);
        Err("files are not available on the web".into())
    }
}

/// A file's size and modification time: how an edit in place (REFEDIT) tells whether an xref's
/// file changed since it was read ([`cadcraft_doc::Block::xref_stamp`]). The time is kept as the
/// system gives it: counted from 1970, a file dated before then would have none and always look
/// changed.
pub(crate) type Stamp = (u64, std::time::SystemTime);

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn stamp_of(m: &std::fs::Metadata) -> Option<Stamp> {
    Some((m.len(), m.modified().ok()?))
}

/// The [`Stamp`] of the file at `file` now.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stamp(file: &Path) -> Option<Stamp> {
    stamp_of(&std::fs::metadata(file).ok()?)
}
#[cfg(target_arch = "wasm32")]
pub(crate) fn stamp(_file: &Path) -> Option<Stamp> {
    None
}

/// Read the drawing file `file` (with the size limits of xref loading), with the [`Stamp`] and the
/// first bytes of the bytes read (see [`read`]).
pub(crate) fn read_file(file: &Path) -> Result<(Drawing, Option<Stamp>, Vec<u8>), String> {
    read(file, None, &mut Ctx::new(None))
}

/// Load every xref of `d` that isn't unloaded from the paths saved in it; `host` is the drawing's
/// own path.
pub(crate) fn load_all(d: &mut Drawing, host: Option<&str>) -> Vec<Outcome> {
    let names: Vec<String> = d
        .blocks
        .values()
        .filter(|b| b.xref_path.is_some() && b.xref_status != XrefStatus::Unloaded && !b.name.contains('|'))
        .map(|b| b.name.clone())
        .collect();
    // Opening goes on to load the images of the whole drawing.
    import_each(d, &names, host, false, &mut Ctx::new(host))
}

/// Load (or reload) xref `name` of `d` from its file; `host` is the drawing's own path, and
/// `chosen` says the xref's path was just given by the user (not read from a drawing). Returns the
/// outcome, then notes about its nested xrefs.
pub(crate) fn load(d: &mut Drawing, name: &str, host: Option<&str>, chosen: bool) -> Vec<Outcome> {
    load_each(d, std::slice::from_ref(&name.to_string()), host, chosen)
}

/// [`load`] the xrefs `names`, with their pictures, within one set of limits.
pub(crate) fn load_each(d: &mut Drawing, names: &[String], host: Option<&str>, chosen: bool) -> Vec<Outcome> {
    let mut cx = Ctx::new(host);
    let mut out = import_each(d, names, host, chosen, &mut cx);
    let notes = crate::cmd::image::load_xref_pictures(d, &out, host, cx.images);
    out.extend(notes.into_iter().map(Outcome::image));
    out
}

/// Another xref whose name differs from `key` only by case and that shows its objects: the blocks
/// under the name they share are the ones it brought.
fn shown_alike(d: &Drawing, key: &str) -> Option<String> {
    let key = d.block(key).map_or(key, |b| b.name.as_str());
    let mut alike = d.blocks.values().filter(|b| b.xref_path.is_some() && b.name != key && b.name.eq_ignore_ascii_case(key));
    alike.find(|b| !b.entities.is_empty()).map(|b| b.name.clone())
}

fn import_each(d: &mut Drawing, names: &[String], host: Option<&str>, chosen: bool, cx: &mut Ctx) -> Vec<Outcome> {
    // Names are case-insensitive, so a name that differs only by case from an earlier one is the same xref.
    let mut seen = std::collections::HashMap::new();
    let pictures = crate::cmd::image::loaded_in(d, names);
    let out = names
        .iter()
        .flat_map(|n| {
            let earlier = seen.get(&n.to_ascii_lowercase()).cloned().or_else(|| shown_alike(d, n));
            if let Some(o) = earlier {
                // Reported, not silent: the skipped xref keeps its status and is not loaded here.
                let detail = format!("xref \"{n}\" not loaded: it differs only by case from \"{o}\"");
                return vec![Outcome { name: String::new(), status: XrefStatus::Unresolved, detail }];
            }
            seen.insert(n.to_ascii_lowercase(), n.clone());
            load_with(d, n, host, chosen, cx)
        })
        .collect();
    crate::cmd::image::let_go(d, pictures);
    out
}

impl Ctx {
    fn new(host: Option<&str>) -> Self {
        let host_file = host.map(Path::new).filter(|p| p.file_name().is_some());
        Ctx { chain: host_file.map(canonical).into_iter().collect(), ..Self::default() }
    }
}

fn load_with(d: &mut Drawing, name: &str, host: Option<&str>, chosen: bool, cx: &mut Ctx) -> Vec<Outcome> {
    let host = host.map(Path::new).filter(|p| p.file_name().is_some());
    let (status, detail) = load_in(d, name, host, chosen, cx, 0);
    let key = d.block(name).map(|b| b.name.clone()).unwrap_or_else(|| name.to_string());
    let mut out = vec![Outcome { name: key, status, detail }];
    out.extend(cx.notes.drain(..).map(|n| Outcome { name: String::new(), status: XrefStatus::Unresolved, detail: n }));
    out
}

fn load_in(d: &mut Drawing, name: &str, host: Option<&Path>, chosen: bool, cx: &mut Ctx, depth: usize) -> (XrefStatus, String) {
    let Some(b) = d.block(name) else { return (XrefStatus::NotFound, "no such xref".into()) };
    let key = b.name.clone();
    let Some(path) = b.xref_path.clone() else { return (XrefStatus::Unresolved, "not an xref".into()) };
    clear(d, &key);
    let (status, detail) = match fetch(&path, host, chosen, cx, depth) {
        Ok((x, file, read_as)) => match import(d, &key, &x, cx) {
            Ok(()) => {
                // This drawing's own baseline: another drawing loading the file later doesn't move it.
                if let Some(b) = d.blocks.get_mut(&key) {
                    Arc::make_mut(b).xref_stamp = read_as;
                }
                (XrefStatus::Loaded, file.to_string_lossy().into_owned())
            }
            Err(e) => {
                // Whatever made it in before the failure goes again. A fetch that failed imported
                // nothing, so it doesn't pay for a second scan of the block table.
                clear(d, &key);
                (XrefStatus::Unresolved, e)
            }
        },
        Err(e) => e,
    };
    set_status(d, &key, status);
    (status, detail)
}

/// Read the drawing referenced as `path` and load its own attached xrefs into it.
fn fetch(
    path: &str,
    host: Option<&Path>,
    chosen: bool,
    cx: &mut Ctx,
    depth: usize,
) -> Result<(Drawing, PathBuf, Option<Stamp>), (XrefStatus, String)> {
    let unresolved = |m: &str| (XrefStatus::Unresolved, m.to_string());
    if depth >= MAX_BLOCK_DEPTH {
        return Err(unresolved("xrefs are nested too deeply"));
    }
    let file = find(path, host, chosen).map_err(|m| m.outcome(path))?;
    let canon = canonical(&file);
    if cx.chain.contains(&canon) {
        return Err(unresolved(CIRCULAR));
    }
    if cx.files >= MAX_XREF_FILES {
        return Err(unresolved("too many referenced files"));
    }
    cx.files += 1;
    let (mut x, read_as, _) =
        read(&file, Some((&canon, depth)), cx).map_err(|e| (XrefStatus::Unresolved, format!("{}: {e}", file.to_string_lossy())))?;
    // Its labels keep what they show here, written back by REFEDIT and once bound.
    crate::cmd::blocks::roomtag::receive(&mut x);
    cx.chain.push(canon);
    // Before the nested xrefs come in: theirs are named from their own folders.
    if let Some(file) = file.to_str() {
        crate::cmd::image::name_in_full(&mut x, file, &mut cx.images);
    }
    let nested: Vec<String> =
        x.blocks.values().filter(|b| b.xref_path.is_some() && !b.xref_overlay && !b.name.contains('|')).map(|b| b.name.clone()).collect();
    // As in the host ([`import_each`]): the second of two such names would clear what the first brought.
    let mut seen = std::collections::HashMap::new();
    for n in nested {
        if let Some(first) = seen.get(&n.to_ascii_lowercase()) {
            cx.notes.push(format!("nested xref \"{n}\" not loaded: it differs only by case from \"{first}\""));
            set_status(&mut x, &n, XrefStatus::Unresolved);
            continue;
        }
        seen.insert(n.to_ascii_lowercase(), n.clone());
        let (status, detail) = load_in(&mut x, &n, Some(&file), false, cx, depth + 1);
        if status != XrefStatus::Loaded {
            cx.notes.push(format!("nested xref \"{n}\" not loaded: {detail}"));
        }
        // A cycle stops here by design: no file is missing, so PUBLISH must not report one.
        if detail == CIRCULAR {
            set_status(&mut x, &n, XrefStatus::NotLoaded);
        }
    }
    cx.chain.pop();
    Ok((x, file, read_as))
}

/// The objects loading drawing `x` as an xref counts against [`MAX_XREF_OBJECTS`]: its model
/// space and every block's.
pub(crate) fn object_count(x: &Drawing) -> usize {
    x.blocks.values().fold(x.model.len(), |n, b| n.saturating_add(b.entities.len()))
}

/// Bring referenced drawing `x` into xref `key`: its model space becomes the block's objects, its
/// symbols and blocks are added as `key|name` (dependent symbols the host already has keep the
/// host's settings, so layer changes survive a reload; a linetype's pattern is always the xref's).
fn import(d: &mut Drawing, key: &str, x: &Drawing, cx: &mut Ctx) -> Result<(), String> {
    cx.objects = cx.objects.saturating_add(object_count(x));
    if cx.objects > MAX_XREF_OBJECTS {
        return Err(format!("more than {MAX_XREF_OBJECTS} objects"));
    }
    let dep = |sym: Sym, n: &str| (!shared(sym, n)).then(|| format!("{key}|{n}"));
    // The host's names per table, looked up in a set built once: both drawings are hostile input,
    // so a scan per imported record would be quadratic.
    fn names<T>(all: &[T], name: fn(&T) -> &str) -> HashSet<String> {
        all.iter().map(|t| name(t).to_ascii_uppercase()).collect()
    }
    let mut have = names(&d.layers, |l| &l.name);
    for l in &x.layers {
        if let Some(n) = dep(Sym::Layer, &l.name)
            && have.insert(n.to_ascii_uppercase())
        {
            let mut l = l.clone();
            l.name = n;
            l.linetype = dep(Sym::Linetype, &l.linetype).unwrap_or(l.linetype);
            d.layers.push(l);
        }
    }
    // The host already has the linetypes of the xref's layers, which are saved with them but
    // without the text styles they use: those take their pattern from the xref again.
    let mut have = names(&d.linetypes, |t| &t.name);
    let mut kept: HashMap<String, usize> = d.linetypes.iter().enumerate().rev().map(|(i, t)| (t.name.to_ascii_uppercase(), i)).collect();
    for t in &x.linetypes {
        let Some(n) = dep(Sym::Linetype, &t.name) else { continue };
        let mut pattern = t.pattern.clone();
        for el in &mut pattern {
            if el.text.is_some() && el.style.is_none() {
                // What a text without a style is drawn in.
                el.style = Some("Standard".into());
            }
            // A shape can name its shape file instead of a text style: that stays.
            if let Some(s) = &mut el.style
                && x.text_style(s).is_some()
                && let Some(to) = dep(Sym::Style, s)
            {
                *s = to;
            }
        }
        let up = n.to_ascii_uppercase();
        if let Some(old) = kept.remove(&up).and_then(|i| d.linetypes.get_mut(i)) {
            old.pattern = pattern;
        } else if have.insert(up) {
            d.linetypes.push(cadcraft_doc::Linetype { name: n, description: t.description.clone(), pattern });
        }
    }
    let mut have = names(&d.text_styles, |t| &t.name);
    for t in &x.text_styles {
        if let Some(n) = dep(Sym::Style, &t.name)
            && have.insert(n.to_ascii_uppercase())
        {
            d.text_styles.push(cadcraft_doc::TextStyle { name: n, ..t.clone() });
        }
    }
    let mut have = names(&d.dim_styles, |t| &t.name);
    for t in &x.dim_styles {
        if let Some(n) = dep(Sym::DimStyle, &t.name)
            && have.insert(n.to_ascii_uppercase())
        {
            let text_style = dep(Sym::Style, &t.text_style).unwrap_or_else(|| t.text_style.clone());
            let mut t = cadcraft_doc::DimStyle { name: n, text_style, ..t.clone() };
            for l in dim_style_linetypes(&mut t) {
                *l = dep(Sym::Linetype, l).unwrap_or_else(|| l.clone());
            }
            d.dim_styles.push(t);
        }
    }
    let mut have = names(&d.mleader_styles, |t| &t.name);
    for t in &x.mleader_styles {
        if let Some(n) = dep(Sym::MLeaderStyle, &t.name)
            && have.insert(n.to_ascii_uppercase())
        {
            let text_style = dep(Sym::Style, &t.text_style).unwrap_or_else(|| t.text_style.clone());
            d.mleader_styles.push(cadcraft_doc::MLeaderStyle { name: n, text_style, ..t.clone() });
        }
    }
    let mut have = names(&d.table_styles, |t| &t.name);
    for t in &x.table_styles {
        if let Some(n) = dep(Sym::TableStyle, &t.name)
            && have.insert(n.to_ascii_uppercase())
        {
            let mut t = cadcraft_doc::TableStyle { name: n, ..t.clone() };
            let own = |s: &str| x.text_style(s).and_then(|_| dep(Sym::Style, s));
            // In place: a table is saved as its file had it only while its style, order included, is the same.
            for cs in &mut t.cell_styles {
                if let Some(to) = own(&cs.text_style) {
                    cs.text_style = to;
                }
            }
            // The implied Title, Header and Data styles too: their Standard is the xref's. Bind takes them out again.
            for c in [CellStyle::TITLE, CellStyle::HEADER, CellStyle::DATA] {
                if !t.cell_styles.iter().any(|cs| cs.name.eq_ignore_ascii_case(c))
                    && let Some(cs) = t.base_cell_style(c)
                    && let Some(text_style) = own(&cs.text_style)
                {
                    t.cell_styles.push(CellStyle { text_style, ..cs });
                }
            }
            d.table_styles.push(t);
        }
    }
    let adopt = |d: &mut Drawing, e: &Entity| {
        let mut e = e.clone();
        e.handle = d.new_handle();
        rename_refs(&mut e, &dep);
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.assoc.clear();
        }
        e
    };
    // The objects of one space or block, their hatches tied to the boundary objects' handles here.
    // A boundary object the file doesn't have there is left out, as it is when the file is written.
    let adopt_all = |d: &mut Drawing, from: &EntityStore| {
        let ents: Vec<Entity> = from.iter().map(|e| adopt(d, e)).collect();
        let now: HashMap<Handle, Handle> = from.iter().zip(&ents).map(|(was, e)| (was.handle, e.handle)).collect();
        let mut store = EntityStore::new();
        for mut e in ents {
            if let EntityKind::Hatch(h) = &mut e.kind {
                for l in &mut h.loops {
                    l.sources = l.sources.iter().filter_map(|s| now.get(s).copied()).collect();
                }
            }
            store.push(e);
        }
        store
    };
    for (name, b) in &x.blocks {
        let up = name.to_ascii_uppercase();
        if up.starts_with("*MODEL_SPACE") || up.starts_with("*PAPER_SPACE") {
            continue;
        }
        let mut nb = cadcraft_doc::Block::new(&format!("{key}|{name}"));
        nb.base = b.base;
        nb.description = b.description.clone();
        nb.anonymous = b.anonymous;
        nb.explodable = b.explodable;
        nb.units = b.units;
        // A nested xref keeps why it has no objects, so PUBLISH can report it.
        nb.xref_status = b.xref_status;
        // Array parameters keep their kind and spacing; block names follow the block renaming, and
        // a source edit in progress in the referenced file is not carried over.
        nb.array = b.array.as_ref().map(|a| {
            let mut a = a.clone();
            a.source = dep(Sym::Block, &a.source).unwrap_or(a.source);
            for r in &mut a.replaced {
                r.block = dep(Sym::Block, &r.block).unwrap_or_else(|| r.block.clone());
            }
            a.editing = None;
            a
        });
        nb.entities = adopt_all(d, &b.entities);
        d.blocks.insert(nb.name.clone(), Arc::new(nb));
    }
    let store = adopt_all(d, &x.model);
    let base = x.header.point("INSBASE").filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).unwrap_or_default();
    let units = u8::try_from(x.header.i64("INSUNITS", 0)).unwrap_or(0);
    if let Some(b) = d.blocks.get_mut(key) {
        let b = Arc::make_mut(b);
        b.entities = store;
        b.base = base;
        b.units = units;
    }
    Ok(())
}

fn set_status(d: &mut Drawing, key: &str, status: XrefStatus) {
    if let Some(b) = d.blocks.get_mut(key) {
        Arc::make_mut(b).xref_status = status;
    }
}

/// Empty xref `key`: its objects and the blocks it brought go (its other symbols stay, with any
/// changes made to them, until it is detached). Blocks that an xref named alike shows stay.
pub(crate) fn clear(d: &mut Drawing, key: &str) {
    if shown_alike(d, key).is_none() {
        let prefix = format!("{key}|");
        d.blocks.retain(|n, _| !has_prefix(n, &prefix));
    }
    if let Some(b) = d.blocks.get_mut(key)
        && !b.entities.is_empty()
    {
        Arc::make_mut(b).entities = EntityStore::new();
    }
}

/// Unload xref `key`: it stays attached but shows nothing until it is reloaded.
pub(crate) fn unload(d: &mut Drawing, key: &str) {
    let pictures = crate::cmd::image::loaded_in(d, std::slice::from_ref(&key.to_string()));
    clear(d, key);
    set_status(d, key, XrefStatus::Unloaded);
    crate::cmd::image::let_go(d, pictures);
}

/// Detach xref `key`: its definition, every reference to it and every symbol it brought go, with
/// what the host's file keeps for those symbols: a file attached later under this name must not get it.
/// Returns how many references were erased.
pub(crate) fn detach(d: &mut Drawing, key: &str) -> usize {
    let pictures = crate::cmd::image::loaded_in(d, std::slice::from_ref(&key.to_string()));
    clear(d, key);
    // Found while the definition is there: a block of its name in another case has its own references.
    let refs = |st: &EntityStore| -> Vec<cadcraft_doc::Handle> {
        st.iter().filter(|e| matches!(&e.kind, EntityKind::Insert(i) if super::refers_to(d, &i.block, key))).map(|e| e.handle).collect()
    };
    let mut hs = refs(&d.model);
    hs.extend(d.layouts.iter().flat_map(|l| refs(&l.entities)));
    let nested: Vec<(String, Vec<cadcraft_doc::Handle>)> =
        d.blocks.iter().map(|(name, b)| (name.clone(), refs(&b.entities))).filter(|(name, hs)| name != key && !hs.is_empty()).collect();
    d.blocks.remove(key);
    crate::cmd::image::let_go(d, pictures);
    let prefix = format!("{key}|");
    let mine = |n: &str| has_prefix(n, &prefix);
    d.layers.retain(|t| !mine(&t.name));
    d.rename_xdata_layers(|n| mine(n).then(|| "0".to_string()));
    crate::cmd::layer::forget_in_copies(d, mine);
    d.linetypes.retain(|t| !mine(&t.name));
    d.text_styles.retain(|t| !mine(&t.name));
    d.dim_styles.retain(|t| !mine(&t.name));
    d.mleader_styles.retain(|t| !mine(&t.name));
    d.table_styles.retain(|t| !mine(&t.name));
    Foreign::forget_shared(&mut d.foreign, &["LAYER", "LTYPE", "STYLE", "DIMSTYLE"], mine);
    let mut n = hs.len();
    for h in hs {
        d.remove_entity(h);
    }
    for (name, hs) in nested {
        let Some(b) = d.blocks.get_mut(&name) else { continue };
        n += hs.len();
        let b = Arc::make_mut(b);
        for h in hs {
            b.entities.remove(h);
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_nested_reads_populate_the_cache() {
        let mut sources = Sources::default();
        let path = Path::new("site.dxf");
        let mut calls = 0;
        for depth in [0, 1, 0] {
            sources
                .decode(path, depth, vec![1], |_| {
                    calls += 1;
                    Ok(Drawing::default())
                })
                .unwrap();
        }
        // The first top-level read retains nothing. The nested read serves the last one.
        assert_eq!(calls, 2);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn replaced_source_of_the_same_length_is_decoded_again() {
        let mut sources = Sources::default();
        let path = Path::new("site.dxf");
        sources.decode(path, 1, vec![1], |_| Ok(Drawing::default())).unwrap();
        // A changed file can now fail to decode. Never substitute the old drawing or
        // remember a failed read when a later attachment retries it.
        assert!(sources.decode(path, 1, vec![2], |_| Err("invalid".into())).is_err());
        assert!(sources.decode(path, 1, vec![2], |_| Ok(Drawing::default())).is_ok());
    }

    #[test]
    fn paths_resolve_against_the_host_folder_then_by_name() {
        let dir = std::env::temp_dir().join("proj").join("plans");
        let host = dir.join("host.dxf");
        let c = |path: &str, chosen| candidates(path, Some(&host), chosen);
        assert_eq!(c("parts/a.dxf", false), (vec![dir.join("parts").join("a.dxf"), dir.join("a.dxf")], None));
        let abs = std::env::temp_dir().join("abs").join("b.dwg");
        assert_eq!(c(&abs.to_string_lossy(), false), (vec![abs.clone(), dir.join("b.dwg")], None));
        if !cfg!(windows) {
            // A Windows path saved elsewhere still finds the file next to the host.
            assert_eq!(c("C:\\jobs\\site.dwg", false), (vec![dir.join("site.dwg")], None));
        }
        // Paths to other computers are only looked for beside the host.
        assert_eq!(c(r"\\192.0.2.1\share\x.dxf", false), (vec![dir.join("x.dxf")], Some(Refused::Network)));
        assert_eq!(c("file://192.0.2.1/s/x.dxf", false), (vec![dir.join("x.dxf")], Some(Refused::Network)));
        // Without a host drawing a relative path names no file.
        assert_eq!(candidates("a.dxf", None, false), (vec![], None));
        assert_eq!(candidates("a.dxf", None, true), (vec![PathBuf::from("a.dxf")], None));
        assert_eq!(find("", Some(&host), false), Err(Missing::NotFound));
    }

    /// A name corrected to another case is checked against the roots before it is looked inside, and a
    /// match they refuse leaves the other candidates to be tried.
    #[cfg(unix)]
    #[test]
    fn a_name_corrected_to_a_link_out_of_the_roots_is_not_looked_inside() {
        use crate::file_access::{AutomationRoots, confine};
        let base = std::env::temp_dir().join(format!("cc-xref-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for d in ["in/sub", "outside"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("outside/target.dxf"), "x").unwrap();
        std::fs::write(base.join("in/Mixed.dxf"), "x").unwrap();
        std::os::unix::fs::symlink(base.join("outside"), base.join("in/Alias")).unwrap();
        std::os::unix::fs::symlink(base.join("outside/target.dxf"), base.join("in/sub/Mixed.dxf")).unwrap();
        if base.join("in/alias").exists() {
            // A case-insensitive file system never needs a name corrected: nothing to test.
            eprintln!("skipped: this file system ignores case");
            std::fs::remove_dir_all(&base).unwrap();
            return;
        }
        let roots = AutomationRoots::new(Some(&base.join("in")), None).unwrap().unwrap();
        confine(Some(&roots), || {
            // `alias` isn't there but `Alias` is, a link out: the probe stops before looking in it.
            assert_eq!(case_insensitive(&base.join("in/alias/target.dxf")), Err(()));
            // A match that leaves the roots doesn't end the search: the next candidate is tried.
            let host = base.join("in/host.dxf");
            let found = find("sub/mixed.dxf", Some(&host), true).unwrap();
            assert_eq!(found, base.join("in/Mixed.dxf"));
            // With no other candidate it is still a refusal by the roots, not a missing file.
            std::fs::create_dir_all(base.join("in/lone")).unwrap();
            std::os::unix::fs::symlink(base.join("outside/target.dxf"), base.join("in/lone/Only.dxf")).unwrap();
            assert_eq!(find("lone/only.dxf", Some(&host), true), Err(Missing::OutsideRoots));
        });
        assert_eq!(
            case_insensitive(&base.join("in/alias/target.dxf")),
            Ok(Some(base.join("in/Alias/target.dxf"))),
            "without roots the link is followed"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn prefixes_ignore_case() {
        assert!(has_prefix("SITE|Walls", "site|"));
        assert!(!has_prefix("SITE", "site|"));
        assert!(!has_prefix("é", "ab"));
    }

    #[test]
    fn imported_array_blocks_keep_their_parameters() {
        use cadcraft_doc::{ArrayKind, ArrayParams, Block, RectArray, ReplacedItem};
        let rect = RectArray { cols: 3, rows: 2, col_spacing: 5.0, row_spacing: 4.0, axis_angle: 0.0, row_elevation: 0.0 };
        let params = ArrayParams {
            source: "*U1".into(),
            kind: ArrayKind::Rect(rect),
            levels: 1,
            level_spacing: 0.0,
            replaced: vec![ReplacedItem { i: 1, j: 0, level: 0, block: "ALT".into() }],
            editing: Some(Default::default()),
        };
        let mut arr = Block::new("*U2");
        arr.array = Some(params);
        let mut x = Drawing::default();
        x.blocks.insert("*U2".into(), Arc::new(arr));

        let mut d = Drawing::default();
        d.blocks.insert("SITE".into(), Arc::new(Block::new("SITE")));
        let mut cx = Ctx::default();
        assert!(import(&mut d, "SITE", &x, &mut cx).is_ok());

        let got = d.blocks.get("SITE|*U2").and_then(|b| b.array.clone());
        let Some(got) = got else { panic!("array parameters were dropped") };
        assert_eq!(got.source, "SITE|*U1");
        assert_eq!(got.replaced[0].block, "SITE|ALT");
        assert!(got.editing.is_none());
        let ArrayKind::Rect(r) = got.kind else { panic!("not a rectangular array") };
        assert_eq!((r.cols, r.rows), (3, 2));
    }

    /// A drawing whose text style Notes and dimension style Arch are used by a linetype, a table
    /// style, a multiline attribute definition, a multileader's block attribute and a tolerance.
    fn styled() -> Drawing {
        use cadcraft_doc::{DashElement, DimStyle, Insert, Linetype, MLeader, MText, MultilineAttrib, TableStyle, Text, TextStyle, Tolerance};
        use cadcraft_geom::Vec3;
        let mut x = Drawing::new_imperial();
        x.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
        x.dim_styles.push(DimStyle { name: "Arch".into(), ..DimStyle::default() });
        let el = |text: Option<&str>, shape: Option<u16>, style: Option<&str>| DashElement {
            text: text.map(str::to_string),
            shape,
            style: style.map(str::to_string),
            ..DashElement::dash(-1.0)
        };
        let pattern =
            vec![el(Some("HTA"), None, Some("Notes")), el(Some("B"), None, None), el(None, Some(132), Some("shapes.shx")), el(None, None, None)];
        x.linetypes.push(Linetype { name: "HTA".into(), description: String::new(), pattern });
        let mut grid = TableStyle { name: "Grid".into(), ..TableStyle::default() };
        grid.set_cell_style(CellStyle { name: "Note".into(), text_style: "Notes".into(), ..CellStyle::default() });
        x.table_styles.push(grid);
        let mtext = MText {
            insert: Vec3::ZERO,
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Notes".into(),
            contents: "A".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        let text = Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "A".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Notes".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        let attrib = Attrib {
            tag: "T".into(),
            text,
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: Some(MultilineAttrib { mtext, read_as: "A".into() }),
            modes: Default::default(),
        };
        let leader = MLeader {
            leaders: Vec::new(),
            landing: Vec3::ZERO,
            dogleg: 0.0,
            text: None,
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            block: Some(Insert { block: "Tag".into(), attribs: vec![attrib.clone()], ..Insert::default() }),
        };
        let tolerance = Tolerance { insert: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0), style: "Arch".into(), text: "A".into() };
        for kind in [EntityKind::AttDef(attrib), EntityKind::MLeader(leader), EntityKind::Tolerance(tolerance)] {
            let h = x.new_handle();
            x.model.push(Entity::new(h, kind));
        }
        x
    }

    /// `x` loaded as xref SITE of a drawing with a text style Notes of its own.
    fn host_of(x: &Drawing) -> Drawing {
        let mut d = Drawing::new_imperial();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "Notes".into(), ..Default::default() });
        let mut b = cadcraft_doc::Block::new("SITE");
        b.xref_path = Some("site.dxf".into());
        b.xref_status = XrefStatus::Loaded;
        d.blocks.insert("SITE".into(), Arc::new(b));
        assert!(import(&mut d, "SITE", x, &mut Ctx::default()).is_ok());
        d
    }

    /// Every use of the styles of `styled` in `d` names them `prefix` + their name.
    fn assert_styles(d: &Drawing, prefix: &str) {
        let n = |s: &str| format!("{prefix}{s}");
        let elements: Vec<Option<String>> = d.linetype(&n("HTA")).unwrap().pattern.iter().map(|e| e.style.clone()).collect();
        assert_eq!(elements, [Some(n("Notes")), Some(n("Standard")), Some("shapes.shx".into()), None]);
        let grid = d.table_styles.by_name(&n("Grid")).unwrap();
        for (cell, style) in [("Note", "Notes"), ("Title", "Standard"), ("Header", "Standard"), ("Data", "Standard")] {
            assert_eq!(grid.cell_style(cell).text_style, n(style), "{cell}");
        }
        let attrib = |a: &Attrib| assert_eq!([&a.text.style, &a.multiline.as_ref().unwrap().mtext.style], [&n("Notes"), &n("Notes")]);
        let site = d.block("SITE").unwrap();
        assert_eq!(site.entities.len(), 3);
        for e in site.entities.iter() {
            match &e.kind {
                EntityKind::AttDef(a) => attrib(a),
                EntityKind::MLeader(m) => attrib(&m.block.as_ref().unwrap().attribs[0]),
                EntityKind::Tolerance(t) => assert_eq!(t.style, n("Arch")),
                k => panic!("{k:?}"),
            }
        }
    }

    #[test]
    fn every_use_of_an_xrefs_style_follows_its_name_through_load_and_bind() {
        use super::super::bind::bind;
        let host = host_of(&styled());
        assert_styles(&host, "SITE|");
        let mut bound = host.clone();
        bind(&mut bound, &["SITE".into()], false).unwrap();
        assert_styles(&bound, "SITE$0$");
        let mut inserted = host;
        bind(&mut inserted, &["SITE".into()], true).unwrap();
        assert_styles(&inserted, "");
    }

    #[test]
    fn xbind_of_a_linetype_brings_the_text_styles_it_uses() {
        let mut d = host_of(&styled());
        super::super::bind::xbind(&mut d, Sym::Linetype, &["SITE|HTA".into()]).unwrap();
        let styles: Vec<&str> = d.linetype("SITE$0$HTA").unwrap().pattern.iter().filter_map(|e| e.style.as_deref()).collect();
        assert_eq!(styles, ["SITE$0$Notes", "SITE$0$Standard", "shapes.shx"]);
        assert!(d.text_style("SITE$0$Notes").is_some() && d.text_style("SITE$0$Standard").is_some());
    }

    #[test]
    fn xbind_of_a_table_style_brings_the_text_styles_of_its_cells() {
        let mut d = host_of(&styled());
        for _ in 0..2 {
            let bound = super::super::bind::xbind(&mut d, Sym::TableStyle, &["SITE|Grid".into()]).unwrap();
            assert_eq!(bound, ["SITE$0$Grid"], "bound again, the copy is used again");
        }
        let grid = d.table_styles.by_name("SITE$0$Grid").unwrap();
        for (cell, style) in [("Note", "SITE$0$Notes"), ("Title", "SITE$0$Standard"), ("Data", "SITE$0$Standard")] {
            assert_eq!(grid.cell_style(cell).text_style, style, "{cell}");
            assert!(d.text_style(style).is_some(), "{style}");
        }
    }

    #[test]
    fn xbind_of_the_deepest_block_brings_the_text_style_of_its_linetype() {
        use cadcraft_doc::{Block, Insert, Line};
        use cadcraft_geom::Vec3;
        let mut x = styled();
        for i in 0..MAX_BLOCK_DEPTH {
            let last = i + 1 == MAX_BLOCK_DEPTH;
            let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) });
            let kind = if last { line } else { EntityKind::Insert(Insert { block: format!("B{}", i + 1), ..Insert::default() }) };
            let mut e = Entity::new(x.new_handle(), kind);
            if last {
                e.common.linetype = "HTA".into();
            }
            let mut b = Block::new(&format!("B{i}"));
            b.entities.push(e);
            x.blocks.insert(b.name.clone(), Arc::new(b));
        }
        let mut d = host_of(&x);
        super::super::bind::xbind(&mut d, Sym::Block, &["SITE|B0".into()]).unwrap();
        assert!(d.linetype("SITE$0$HTA").is_some() && d.text_style("SITE$0$Notes").is_some());
    }

    #[test]
    fn a_table_style_bound_as_insert_is_the_one_of_its_file() {
        // As the DXF reader stores them: Data before Header, no Title since it is as implied.
        let mut x = styled();
        let grid = x.table_styles.by_name_mut("Grid").unwrap();
        let data = CellStyle { text_style: "Notes".into(), ..grid.base_cell_style(CellStyle::DATA).unwrap() };
        let header = CellStyle { align: 1, ..grid.base_cell_style(CellStyle::HEADER).unwrap() };
        grid.cell_styles.splice(0..0, [data, header]);
        let mut d = host_of(&x);
        super::super::bind::bind(&mut d, &["SITE".into()], true).unwrap();
        assert_eq!(d.table_styles.by_name("Grid"), x.table_styles.by_name("Grid"));
    }

    #[test]
    fn xbind_of_a_block_passes_over_styles_its_file_lacks() {
        use cadcraft_doc::{DimStyle, Tolerance};
        use cadcraft_geom::Vec3;
        let mut x = styled();
        x.dim_styles.push(DimStyle { name: "Loose".into(), text_style: "Gone".into(), ..DimStyle::default() });
        let mut b = cadcraft_doc::Block::new("Flag");
        for style in ["Gone", "Loose"] {
            let t = Tolerance { insert: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0), style: style.into(), text: "A".into() };
            b.entities.push(Entity::new(x.new_handle(), EntityKind::Tolerance(t)));
        }
        x.blocks.insert("Flag".into(), Arc::new(b));
        let mut d = host_of(&x);
        let bound = super::super::bind::xbind(&mut d, Sym::Block, &["SITE|Flag".into()]).unwrap();
        assert_eq!(d.block(&bound[0]).unwrap().entities.len(), 2);
        assert!(d.dim_style("SITE$0$Loose").is_some());
    }

    /// A name found as it is spelled costs no search of its folder, and one that is not there costs one while any are left.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_folder_is_searched_only_while_searches_last() {
        let dir = std::env::temp_dir().join(format!("cadcraft-find-within-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Seal.png"), "").unwrap();
        let host = dir.join("job.dxf").to_string_lossy().into_owned();
        let mut searches = 1;
        let mut found = |name: &str| (super::super::find_file_within(name, Some(&host), &mut searches).is_some(), searches);
        assert_eq!(found("Seal.png"), (true, 1));
        assert_eq!(found("gone.png"), (false, 0));
        assert_eq!(found("gone.png"), (false, 0));
        assert_eq!(found("Seal.png"), (true, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
