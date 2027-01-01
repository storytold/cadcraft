//! IMAGE's options on the images a drawing already has: `path` points a definition at another
//! file, `reload` reads its file again and `detach` removes it with the images that show it. An
//! image is named by its definition (the name IMAGEATTACH gave it). A definition is a file and a
//! name, as the DXF writer keeps them: a drawing read from a file can show one file under two names,
//! and each name reaches only its own images.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, EntityStore, Handle, Image, Rasters};
use serde_json::{Value, json};

use super::{MAX_IMAGE_FILES, MAX_LOADED_BYTES, MAX_PATH, bytes_of, definitions, load_missing, over_limit, run_image};
use crate::cmd::qselect::wildcard;
use crate::cmd::{bad, str_param};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Snapshot, Step, doc_path};

/// Longest name pattern taken: what [`wildcard`] reads in full.
const MAX_PATTERN: usize = 1024;
/// Longest image name a pattern is compared with: [`wildcard`] reads no more of it.
const MAX_NAME: usize = 4096;
/// Most name patterns taken in one request.
const MAX_PATTERNS: usize = 256;

/// An image definition: its name and its file.
type Def = (String, String);

/// Whether image `i` shows one of the definitions `defs`.
fn shows(defs: &[Def], i: &Image) -> bool {
    defs.iter().any(|(n, f)| i.name == *n && i.path == *f)
}

/// The files of `defs`, each once, in order.
fn files_of(defs: &[Def]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for (_, f) in defs {
        if !files.contains(f) {
            files.push(f.clone());
        }
    }
    files
}

/// `{option, names?, path?}` of IMAGE and -IMAGE; `cmd` names the command in errors. `path` and
/// `detach` change the drawing and are one undo step each; the listing and `reload` only read, and
/// reading pixels again is no change to the drawing (it stays as saved, with no step to undo).
pub(super) fn run(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let st = s.state()?;
    let before = (st.doc.clone(), st.selection.clone());
    let out = dispatch(s, p, cmd)?;
    let edits =
        p.get("option").and_then(Value::as_str).is_some_and(|o| matches!(o.trim().to_ascii_lowercase().as_str(), "path" | "p" | "detach" | "d"));
    if edits {
        // -IMAGE ends outside undo, where the passes after a command don't run: the images
        // `detach` erased leave their groups here, as after any other erase.
        crate::cmd::groups::after_command(s, Some(&before.0));
        let snap = Snapshot { label: "Raster Images".into(), doc: before.0, selection: before.1 };
        if s.lisp_groups_undo() {
            s.lisp_record_step(snap);
        } else {
            s.state_mut()?.push_undo(snap);
        }
        s.state_mut()?.revision += 1;
    }
    Ok(out)
}

fn dispatch(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let option = match p.get("option") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(t)) => t.trim().to_ascii_lowercase(),
        Some(_) => return Err(bad(cmd, "`option` must be text")),
    };
    match option.as_str() {
        "" | "?" | "list" => {
            let mut list = run_image(s, &json!({}))?;
            if let Some(pats) = patterns(p, cmd)? {
                let keep = resolve(&definitions(s.doc()?), &pats, cmd)?;
                if let Some(rows) = list["images"].as_array_mut() {
                    rows.retain(|r| keep.iter().any(|(n, f)| r["name"] == json!(n) && r["path"] == json!(f)));
                }
            }
            Ok(list)
        }
        "reload" | "r" => {
            // No `names` is every image, also beside one named `*`, which `*` given names.
            let found = match patterns(p, cmd)? {
                Some(pats) => resolve(&definitions(s.doc()?), &pats, cmd)?,
                None => definitions(s.doc()?),
            };
            let (read, notes) = load(s, &files_of(&found), true)?;
            report(s, &found, Some(&read), notes)
        }
        "path" | "p" => {
            let path = str_param(p, "path").map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "`path` is required"))?.to_string();
            if path.len() > MAX_PATH {
                return Err(bad(cmd, "`path` is too long"));
            }
            let found = changed(s, p, cmd)?;
            check_editable(s.doc()?, &found, cmd)?;
            // The images keep their names: a definition is a file and a name, so one that comes to
            // share its new file with another name stays its own definition, as one read from a
            // file can.
            let d = s.doc_mut()?;
            for_images(d, &|i| shows(&found, i), &mut |store, hs| {
                for h in hs {
                    store.modify(*h, |e| {
                        if let EntityKind::Image(i) = &mut e.kind {
                            i.path.clone_from(&path);
                        }
                    });
                }
            });
            // The pixels of the old files stay: an erased image OOPS brings back, or an undo, still
            // shows them. They count against the memory limit the new file is loaded under.
            let (_, notes) = load(s, std::slice::from_ref(&path), false)?;
            // The rows of the changed definitions, now of the new file.
            let mut moved: Vec<Def> = Vec::new();
            for (n, _) in found {
                let d = (n, path.clone());
                if !moved.contains(&d) {
                    moved.push(d);
                }
            }
            report(s, &moved, None, notes)
        }
        "detach" | "d" => {
            let found = changed(s, p, cmd)?;
            check_editable(s.doc()?, &found, cmd)?;
            let d = s.doc_mut()?;
            // The pixels stay loaded, as for `path`.
            let erased = for_images(d, &|i| shows(&found, i), &mut |store, hs| {
                for h in hs {
                    store.remove(*h);
                }
            });
            s.set_selection(Vec::new());
            let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
            for n in &names {
                s.echo(format!("Image \"{n}\" detached."));
            }
            s.echo(format!("{erased} image(s) removed."));
            Ok(json!({ "detached": names, "erased": erased }))
        }
        _ => Err(bad(cmd, format!("unknown option \"{option}\""))),
    }
}

/// The definitions `path` or `detach` changes: those `names` names, which it must give, and at
/// least one.
fn changed(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Def>> {
    let pats = patterns(p, cmd)?.ok_or_else(|| bad(cmd, "`names` is required"))?;
    let found = resolve(&definitions(s.doc()?), &pats, cmd)?;
    if found.is_empty() {
        // Only `*` in a drawing with no images gets here.
        return Err(bad(cmd, "the drawing has no images"));
    }
    Ok(found)
}

/// The texts of `names` (`A,B*`, or a list of them): `None` when omitted.
fn patterns(p: &Value, cmd: &str) -> Result<Option<Vec<String>>> {
    let texts: Vec<String> = match p.get("names") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(a)) => {
            a.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`names` must be text"))).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(cmd, "`names` must be text")),
    };
    if texts.len() > MAX_PATTERNS {
        return Err(bad(cmd, format!("more than {MAX_PATTERNS} name patterns")));
    }
    Ok(Some(texts))
}

/// The definitions of `defs` that the texts `names` name, each once. A text that is a definition's
/// name, commas and all, names it; any other is split at its commas. Each part names the definitions
/// whose name it is, else those it matches as a pattern (`*` any run, `?` one character, `#` one
/// digit), so `plan#` reaches the image named so; case doesn't count. A part that names none is an
/// error, except `*`: a drawing with no images has none to list or read again. A pattern longer than
/// the matcher reads is refused, and a name longer than it reads matches no pattern.
fn resolve(defs: &[Def], names: &[String], cmd: &str) -> Result<Vec<Def>> {
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    for t in names.iter().map(|t| t.trim()) {
        if !t.is_empty() && defs.iter().any(|(n, _)| same(n, t)) {
            parts.push(t);
        } else {
            parts.extend(t.split(',').map(str::trim).filter(|p| !p.is_empty()));
        }
    }
    if parts.is_empty() {
        return Err(bad(cmd, "`names` is empty"));
    }
    if parts.len() > MAX_PATTERNS {
        return Err(bad(cmd, format!("more than {MAX_PATTERNS} name patterns")));
    }
    let mut out: Vec<Def> = Vec::new();
    for part in parts {
        let mut hits: Vec<&Def> = defs.iter().filter(|(n, _)| same(n, part)).collect();
        if hits.is_empty() {
            // The matcher reads only so many characters: a longer pattern is refused, not compared cut short.
            if part.chars().count() > MAX_PATTERN {
                return Err(bad(cmd, format!("a name pattern is longer than {MAX_PATTERN} characters")));
            }
            hits = defs.iter().filter(|(n, _)| n.chars().count() <= MAX_NAME && wildcard(part, n)).collect();
        }
        if hits.is_empty() && part != "*" {
            return Err(bad(cmd, format!("no image matches \"{part}\"")));
        }
        for d in hits {
            if !out.contains(d) {
                out.push(d.clone());
            }
        }
    }
    Ok(out)
}

/// Run `act` on the images of `d` that `hit` picks, store by store (model space, the layouts, the
/// blocks). Returns how many images that is.
fn for_images(d: &mut Drawing, hit: &dyn Fn(&Image) -> bool, act: &mut dyn FnMut(&mut EntityStore, &[Handle])) -> usize {
    let find =
        |st: &EntityStore| -> Vec<Handle> { st.iter().filter(|e| matches!(&e.kind, EntityKind::Image(i) if hit(i))).map(|e| e.handle).collect() };
    let mut n = 0;
    let hs = find(&d.model);
    if !hs.is_empty() {
        n += hs.len();
        act(&mut d.model, &hs);
    }
    for l in d.layouts.iter_mut() {
        let hs = find(&l.entities);
        if !hs.is_empty() {
            n += hs.len();
            act(&mut l.entities, &hs);
        }
    }
    for b in d.blocks.values_mut() {
        let hs = find(&b.entities);
        if !hs.is_empty() {
            n += hs.len();
            act(&mut Arc::make_mut(b).entities, &hs);
        }
    }
    n
}

/// Whether `b` is an attached xref, or a block that came in with one.
fn in_xref(b: &Block) -> bool {
    b.xref_path.is_some() || b.name.contains('|')
}

/// The files of the images in `d`'s xrefs that a drawing at `host` may not read: those on another network share, named in
/// full when the user chose an xref there. Looked for from `host` they would be taken from beside it, where a file of that
/// name is another picture.
fn out_of_reach(d: &Drawing, host: Option<&str>) -> BTreeSet<String> {
    let shown = d.blocks.values().filter(|b| in_xref(b)).flat_map(|b| b.entities.iter());
    let files: BTreeSet<&str> = shown.filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.path.as_str()) } else { None }).collect();
    let refused = |f: &&str| matches!(doc_path::resolve(f, host.map(Path::new)), Err(doc_path::Refused::Network));
    files.into_iter().filter(refused).map(str::to_string).collect()
}

/// Refuse a change to the images of the definitions `defs` that could not stand, before anything is
/// changed: while a block reference is edited in place (REFEDIT), when such an image is on a locked
/// layer (also inside a block definition), or when one belongs to an attached xref, whose images
/// are its own drawing's (the change would be lost when the drawing is saved and opened again).
fn check_editable(d: &Drawing, defs: &[Def], cmd: &str) -> Result<()> {
    if d.refedit.is_some() {
        return Err(bad(cmd, "not while a block reference is being edited (REFEDIT): close it first"));
    }
    let hit = |e: &Entity| matches!(&e.kind, EntityKind::Image(i) if shows(defs, i));
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    let locked = stores.flat_map(|st| st.iter()).filter(|e| hit(e) && d.layer(&e.common.layer).is_some_and(|l| l.locked)).count();
    if locked > 0 {
        return Err(bad(cmd, format!("{locked} matching image(s) are on locked layers: unlock them first")));
    }
    if d.blocks.values().any(|b| in_xref(b) && b.entities.iter().any(|e| hit(e))) {
        return Err(bad(cmd, "a matching image belongs to an xref: change it in the xref's own drawing"));
    }
    Ok(())
}

/// Read the files `files` into the drawing: those not loaded yet, or with `again` all of them. A
/// file read again replaces its pixels only once it is decoded: one that can't be read now (gone,
/// or attached from handed-over bytes) keeps the pixels it had. Files are looked for from this
/// drawing, as when it is opened: an xref's images are named in full. Those of an xref that this
/// drawing may not read are left as they are, with a note. Returns the files read, and what
/// could not be loaded, which is also echoed.
fn load(s: &mut Session, files: &[String], again: bool) -> Result<(BTreeSet<String>, Vec<String>)> {
    let host = s.state()?.path.clone();
    let d = s.doc()?;
    let mut rasters = d.rasters.clone();
    let refused = out_of_reach(d, host.as_deref());
    let (left, files): (Vec<String>, Vec<String>) =
        files.iter().filter(|f| again || rasters.get(f).is_none()).cloned().partition(|f| refused.contains(f));
    // Read again into a set of their own. The pixels the drawing holds count against the memory
    // limit, except those the files read again replace.
    let mut fresh = if again { Rasters::default() } else { rasters.clone() };
    let replaced = if again { files.iter().filter_map(|f| rasters.get(f)).map(|r| bytes_of(r)).fold(0, u64::saturating_add) } else { 0 };
    let mut notes: Vec<String> = left.iter().map(|f| format!("Image {f}: not opened, {}", doc_path::Refused::Network)).collect();
    let named: Vec<(&str, Option<&str>)> = files.iter().map(|f| (f.as_str(), host.as_deref())).collect();
    notes.extend(load_missing(&named, &mut fresh, rasters.bytes().saturating_sub(replaced), MAX_IMAGE_FILES));
    let read = take_read(&mut rasters, &fresh, &files, again, MAX_LOADED_BYTES, &mut notes);
    if !read.is_empty() {
        // Pixels are a cache of the files, not part of the drawing: a drawing that was as saved stays
        // so. In the Block Editor that is the editor's drawing as last saved into the block; the
        // drawing outside it, which `saved` is compared with, is not changed.
        let st = s.state_mut()?;
        let unchanged = match &st.block_edit {
            Some(be) => Arc::ptr_eq(&st.doc, &be.saved),
            None => Arc::ptr_eq(&st.doc, &st.saved),
        };
        Arc::make_mut(&mut st.doc).rasters = rasters;
        if unchanged {
            match &mut st.block_edit {
                Some(be) => be.saved = st.doc.clone(),
                None => st.saved = st.doc.clone(),
            }
        }
        st.revision += 1;
    }
    for n in &notes {
        s.echo(n.clone());
    }
    Ok((read, notes))
}

/// Put into `rasters` the pixels `fresh` holds of `files` it has not loaded (with `again`, of those
/// it has too), in order, while the pixels it then holds stay within `limit`. The files were read
/// as if each would replace its pixels; one that could not be read keeps them, and they still count,
/// so the new pixels of a later file that don't fit beside them are left out with a note and that
/// file keeps its old ones. Returns the files whose pixels were put in.
fn take_read(rasters: &mut Rasters, fresh: &Rasters, files: &[String], again: bool, limit: u64, notes: &mut Vec<String>) -> BTreeSet<String> {
    let mut held = rasters.bytes();
    let mut read = BTreeSet::new();
    for f in files {
        let Some(r) = fresh.get(f) else { continue };
        let old = rasters.get(f).map(|o| bytes_of(o));
        if old.is_some() && !again {
            continue;
        }
        let after = held.saturating_sub(old.unwrap_or(0)).saturating_add(bytes_of(r));
        if after > limit {
            notes.push(over_limit(f));
            continue;
        }
        held = after;
        rasters.insert(f, r.clone());
        read.insert(f.clone());
    }
    read
}

/// The listing rows (as IMAGE lists them) of the definitions `defs`, echoed, and the `notes` of
/// loading them. With `read` (reload), each row says whether its file was read again.
fn report(s: &mut Session, defs: &[Def], read: Option<&BTreeSet<String>>, notes: Vec<String>) -> Result<Value> {
    let all = run_image(s, &json!({}))?;
    let listed = |r: &Value| defs.iter().any(|(n, f)| r["name"] == json!(n) && r["path"] == json!(f));
    let mut rows: Vec<Value> = all["images"].as_array().map(|a| a.iter().filter(|r| listed(r)).cloned().collect()).unwrap_or_default();
    for r in &mut rows {
        if let Some(read) = read {
            r["reloaded"] = json!(r["path"].as_str().is_some_and(|f| read.contains(f)));
        }
        let f = |k: &str| r[k].as_str().unwrap_or_default().to_string();
        s.echo(format!("Image \"{}\": {} ({})", f("name"), f("status"), f("path")));
    }
    let mut out = json!({ "images": rows });
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(out)
}

/// Typed text without the quotes around it, or `None` for Enter. The command line takes the
/// quotes off a name or path in them; quotes it reads as typed (one that holds a comma) reach the
/// prompt with them.
fn text(i: &Input) -> Option<String> {
    match i {
        Input::Text(t) | Input::Keyword(t) => {
            let t = t.trim();
            Some(t.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(t).trim().to_string()).filter(|t| !t.is_empty())
        }
        _ => None,
    }
}

/// Where -IMAGE is in its prompts.
#[derive(Default)]
enum Stage {
    #[default]
    Option,
    /// Names for the option (its JSON name).
    Names(&'static str),
    /// The new file for these definitions.
    NewPath(String),
}

#[derive(Default)]
pub(super) struct DashImageM {
    stage: Stage,
}

/// Run an option chosen at the command line; a refusal is reported, not raised.
fn run_option(s: &mut Session, p: &Value) -> Result<Option<Value>> {
    match run(s, p, "-image") {
        Ok(v) => Ok(Some(v)),
        Err(EngineError::BadParams { msg, .. }) => {
            s.refuse(msg);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

impl Interactive for DashImageM {
    fn name(&self) -> &'static str {
        "-IMAGE"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // Typed at the command line, the line is the name or path, spaces and all. A script reads
        // one up to a space, as it reads any input, so `-image path logo "site plans/a.png"` fits on
        // one line and the next line is the next command. (A script hands a free-text prompt the
        // rest of its line.) There, and after the command on one line, a name or path with spaces
        // is typed in double quotes, as at the prompts that ask for layer names
        // ([`Prompt::quoted_names`]); quotes that hold a comma don't keep spaces.
        let text = if s.in_script { Accept { number: true, ..Accept::TEXT } } else { Accept::TEXT };
        match &self.stage {
            Stage::Option => Prompt::new("Enter an option", crate::cmd::curves::KW).kw(&["?", "Path", "Reload", "Detach"]).default("?"),
            // Enter lists or reloads them all, as the JSON form without `names` does.
            Stage::Names("?") => Prompt::new("Enter image name(s) to list", text).quoted_names().default("*"),
            Stage::Names("reload") => Prompt::new("Enter image name(s) to reload", text).quoted_names().default("*"),
            Stage::Names(op) => Prompt::new(format!("Enter image name(s) to {op}"), text).quoted_names(),
            Stage::NewPath(names) => Prompt::new(format!("Enter new path for \"{names}\""), text).quoted_names(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        match &self.stage {
            Stage::Option => {
                let k = match &i {
                    Input::Enter => "?".to_string(),
                    Input::Keyword(k) => k.clone(),
                    Input::Text(t) => match self.prompt(s).match_keyword(t) {
                        Some(k) => k,
                        None => {
                            s.echo("Invalid option keyword.");
                            return Ok(Step::Continue);
                        }
                    },
                    _ => return Ok(Step::Continue),
                };
                self.stage = Stage::Names(match k.as_str() {
                    "Path" => "path",
                    "Reload" => "reload",
                    "Detach" => "detach",
                    _ => "?",
                });
                Ok(Step::Continue)
            }
            Stage::Names(op) => {
                let op = *op;
                let names = match (text(&i), op) {
                    (Some(t), "path") => {
                        self.stage = Stage::NewPath(t);
                        return Ok(Step::Continue);
                    }
                    (Some(t), _) => json!(t),
                    // Enter: no `names`, so every image.
                    (None, "?" | "reload") => Value::Null,
                    (None, _) => return Ok(Step::Done),
                };
                if let Some(r) = run_option(s, &json!({ "option": op, "names": names }))?
                    && op == "?"
                {
                    let rows = r["images"].as_array().cloned().unwrap_or_default();
                    s.echo(format!("{:<24} {:<10} Path", "Image name", "Status"));
                    for x in &rows {
                        let f = |k: &str| x[k].as_str().unwrap_or_default().to_string();
                        s.echo(format!("{:<24} {:<10} {}", f("name"), f("status"), f("path")));
                    }
                    s.echo(format!("Total image(s): {}", rows.len()));
                }
                Ok(Step::Done)
            }
            Stage::NewPath(names) => {
                if let Some(t) = text(&i) {
                    run_option(s, &json!({ "option": "path", "names": names, "path": t }))?;
                }
                Ok(Step::Done)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cadcraft_doc::{Raster, Rasters};

    use super::take_read;

    /// Pixels of `w` x 1, `4 * w` bytes.
    fn px(w: usize) -> Arc<Raster> {
        Arc::new(Raster::new(u32::try_from(w).unwrap(), 1, vec![255; 4 * w]).unwrap())
    }

    /// A file that could not be read again keeps its pixels, and they count: a larger new picture
    /// of another file that does not fit beside them is left out, and is put in once it fits.
    #[test]
    fn pixels_read_again_stay_within_the_limit_beside_those_kept() {
        let files = ["a.png".to_string(), "b.png".to_string()];
        let mut held = Rasters::default();
        held.insert("a.png", px(10));
        held.insert("b.png", px(10));
        // Only b was read again.
        let mut fresh = Rasters::default();
        fresh.insert("b.png", px(20));
        let limit = held.bytes() + 20;

        let (mut rasters, mut notes) = (held.clone(), Vec::new());
        let read = take_read(&mut rasters, &fresh, &files, true, limit, &mut notes);
        assert!(rasters.bytes() <= limit, "{} of {limit}", rasters.bytes());
        assert!(read.is_empty() && !notes.is_empty(), "{read:?} {notes:?}");

        let (mut rasters, mut notes) = (held.clone(), Vec::new());
        let read = take_read(&mut rasters, &fresh, &files, true, limit * 2, &mut notes);
        assert!(read.contains("b.png") && notes.is_empty(), "{read:?} {notes:?}");
        assert!(rasters.bytes() > held.bytes(), "the new pixels are in");
    }
}
