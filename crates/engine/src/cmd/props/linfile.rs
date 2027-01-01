//! Linetypes from the user's own `.lin` files: LINETYPE `{load, file | text}` and the
//! command-line -LINETYPE (`?`, `Load` from the built-in library or a file, `Set`).

use std::sync::{Arc, Weak};

use cadcraft_doc::library::files::parse_lin;
use cadcraft_doc::{Drawing, Linetype};
use serde_json::{Value, json};

use super::super::helpers::support_text;
use super::super::qselect::wildcard;
use super::{Result, Session, bad, bool_or, str_param};

use crate::{Accept, Input, Interactive, Prompt, Step};

/// Names no file may define: they are not linetype definitions.
const RESERVED: &[&str] = &["bylayer", "byblock", "continuous"];

/// Whether a LINETYPE call names a file (`file`) or gives its contents (`text`).
pub(super) fn has_file(p: &Value) -> bool {
    p.get("file").is_some_and(|v| !v.is_null()) || p.get("text").is_some_and(|v| !v.is_null())
}

/// What loading from a file did.
#[derive(Default)]
struct Loaded {
    added: Vec<String>,
    reloaded: Vec<String>,
    /// Already in the drawing and not reloaded.
    kept: Vec<String>,
    warnings: Vec<String>,
}

/// Whether `name` is one of the comma-separated names or wildcards in `names`.
fn wanted(names: &str, name: &str) -> bool {
    names.split(',').map(str::trim).filter(|n| !n.is_empty()).any(|n| wildcard(n, name))
}

/// The linetypes of `text` that `names` asks for, without the reserved names.
fn read(text: &str, names: &str, out: &mut Loaded) -> Vec<Linetype> {
    let parsed = parse_lin(text);
    out.warnings.extend(parsed.warnings);
    let mut keep = Vec::new();
    for lt in parsed.items.into_iter().filter(|l| wanted(names, &l.name)) {
        if RESERVED.contains(&lt.name.to_ascii_lowercase().as_str()) {
            out.warnings.push(format!("{} is a reserved name; not loaded", lt.name));
        } else {
            keep.push(lt);
        }
    }
    keep
}

fn warn_missing_style(d: &Drawing, lt: &Linetype, out: &mut Loaded) {
    for e in &lt.pattern {
        if let Some(st) = e.style.as_deref()
            && d.text_style(st).is_none()
        {
            out.warnings.push(format!("{}: text style {st} is not in this drawing; its text uses the default style", lt.name));
            break;
        }
    }
}

/// Whether reloading a definition changes anything besides the spelling of its name, which
/// is retained. A missing definition always needs to be added.
fn needs_put(d: &Drawing, lt: &Linetype, reload: bool) -> bool {
    d.linetype(&lt.name).is_none_or(|old| reload && (old.description != lt.description || old.pattern != lt.pattern))
}

/// Put `lt` into `d`: added, or replacing the definition of the same name when `reload`.
fn put(d: &mut Drawing, lt: Linetype, reload: bool, out: &mut Loaded) {
    warn_missing_style(d, &lt, out);
    match d.linetypes.by_name_mut(&lt.name) {
        Some(old) if reload => {
            out.reloaded.push(old.name.clone());
            // The drawing keeps the name as it had it (objects refer to it).
            *old = Linetype { name: old.name.clone(), ..lt };
        }
        Some(old) => out.kept.push(old.name.clone()),
        None => {
            out.added.push(lt.name.clone());
            d.linetypes.push(lt);
        }
    }
}

/// LINETYPE `{load?: names | "*", file?: path, text?: contents, reload?, current?}`: load the
/// named linetypes (comma-separated, wildcards allowed; all by default) from a `.lin` file.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let (text, source) = support_text("linetype", p, "file", "text")?.ok_or_else(|| bad("linetype", "`file` or `text` is required"))?;
    let names = str_param(p, "load").unwrap_or("*");
    let mut out = Loaded::default();
    let found = read(&text, names, &mut out);
    if found.is_empty() {
        return Err(bad("linetype", format!("no linetype matching `{names}` in {source}")));
    }
    let reload = bool_or(p, "reload", false);
    let d = s.doc()?;
    if let Some(cur) = str_param(p, "current")
        && !["bylayer", "byblock"].contains(&cur.to_ascii_lowercase().as_str())
        && d.linetype(cur).is_none()
        && !found.iter().any(|lt| lt.name.eq_ignore_ascii_case(cur))
    {
        return Err(bad("linetype", format!("linetype `{cur}` is not loaded")));
    }
    if found.iter().any(|lt| needs_put(d, lt, reload)) {
        let d = s.doc_mut()?;
        for lt in found {
            put(d, lt, reload, &mut out);
        }
    } else {
        for lt in &found {
            warn_missing_style(d, lt, &mut out);
            if let Some(old) = d.linetype(&lt.name) {
                if reload {
                    out.reloaded.push(old.name.clone());
                } else {
                    out.kept.push(old.name.clone());
                }
            }
        }
    }
    // Setting the current linetype and the listing are LINETYPE's own.
    let mut rest = p.clone();
    if let Some(o) = rest.as_object_mut() {
        for k in ["file", "text", "load", "reload"] {
            o.remove(k);
        }
    }
    let mut r = super::run_linetype(s, &rest)?;
    if let Some(o) = r.as_object_mut() {
        o.insert("added".into(), json!(out.added));
        o.insert("reloaded".into(), json!(out.reloaded));
        o.insert("alreadyLoaded".into(), json!(out.kept));
        o.insert("warnings".into(), json!(out.warnings));
    }
    Ok(r)
}

// ---------- -LINETYPE ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Option,
    LoadNames,
    LoadFile,
    Reload,
    Set,
}

/// -LINETYPE at the command line.
pub(super) struct DashLinetype {
    ask: Ask,
    names: String,
    /// Linetypes from the file that are already loaded, asked about one at a time.
    reloads: Vec<Linetype>,
    /// The document and Block Editor context that owns the queue.
    reload_context: (u64, u64),
    /// Drawing state on which the current question was based. A weak reference catches even
    /// a deletion and identical recreation before the answer, without keeping a drawing alive.
    reload_doc: Weak<Drawing>,
}

impl DashLinetype {
    pub(super) fn new() -> Self {
        DashLinetype { ask: Ask::Option, names: String::new(), reloads: Vec::new(), reload_context: (0, 0), reload_doc: Weak::new() }
    }

    fn list(s: &mut Session) {
        let names: Vec<String> =
            s.doc().map(|d| d.linetypes.iter().map(|l| format!("{:<20} {}", l.name, l.description)).collect()).unwrap_or_default();
        s.echo("Loaded linetypes:");
        for n in names {
            s.echo(n);
        }
    }

    /// Load the asked-for names from the built-in library (`path` empty) or a file.
    fn load(&mut self, s: &mut Session, path: &str) -> Result<()> {
        if path.is_empty() {
            for name in self.names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                let before = s.doc()?.linetypes.len();
                match super::run_linetype(s, &json!({ "load": name })) {
                    Ok(_) if s.doc()?.linetypes.len() > before => s.echo(format!("Linetype(s) {name} loaded.")),
                    Ok(_) => s.echo(format!("Linetype {name} is already loaded.")),
                    Err(e) => s.echo(e.to_string()),
                }
            }
            self.ask = Ask::Option;
            return Ok(());
        }
        let text = match support_text("linetype", &json!({ "file": path }), "file", "text") {
            Ok(Some((text, _))) => text,
            Ok(None) => String::new(),
            Err(e) => {
                s.echo(e.to_string());
                self.ask = Ask::LoadFile;
                return Ok(());
            }
        };
        let mut out = Loaded::default();
        let found = read(&text, &self.names, &mut out);
        for w in out.warnings.drain(..) {
            s.echo(w);
        }
        if found.is_empty() {
            s.echo(format!("No linetype matching {} in {path}.", self.names));
        }
        for lt in found {
            if s.doc()?.linetype(&lt.name).is_some() {
                self.reloads.push(lt);
            } else {
                put(s.doc_mut()?, lt, false, &mut out);
            }
        }
        for w in out.warnings.drain(..) {
            s.echo(w);
        }
        for n in &out.added {
            s.echo(format!("Linetype {n} loaded."));
        }
        // `reloads` is asked from its end: reversed, the questions follow the file's order.
        self.reloads.reverse();
        let st = s.state()?;
        self.reload_context = (st.uid, st.editor_epoch());
        self.prompt_reload(s)
    }

    /// Ask about the next still-loaded linetype against the current drawing state.
    fn prompt_reload(&mut self, s: &mut Session) -> Result<()> {
        while let Some(lt) = self.reloads.last() {
            let st = s.state()?;
            if st.doc.linetype(&lt.name).is_some() {
                self.reload_doc = Arc::downgrade(&st.doc);
                self.ask = Ask::Reload;
                return Ok(());
            }
            s.echo(format!("Linetype {} is no longer loaded. Skipping reload.", lt.name));
            self.reloads.pop();
        }
        self.reload_doc = Weak::new();
        self.ask = Ask::Option;
        Ok(())
    }

    fn reload(&mut self, s: &mut Session, yes: bool) -> Result<()> {
        let st = s.state()?;
        if self.reload_context != (st.uid, st.editor_epoch()) {
            self.reloads.clear();
            s.echo("The active drawing changed. Load the linetypes again to confirm reloading.");
        } else if yes && !self.reload_doc.ptr_eq(&Arc::downgrade(&st.doc)) {
            // Refuse the outstanding answer, then ask again using the parsed definitions.
            s.echo("The drawing changed. Reload confirmation expired.");
        } else if let Some(lt) = self.reloads.pop()
            && yes
        {
            let name = lt.name.clone();
            if needs_put(s.doc()?, &lt, true) {
                let mut out = Loaded::default();
                put(s.doc_mut()?, lt, true, &mut out);
                s.echo(format!("Linetype {name} reloaded."));
            } else {
                s.echo(format!("Linetype {name} unchanged."));
            }
        }
        self.prompt_reload(s)
    }
}

impl Interactive for DashLinetype {
    fn name(&self) -> &'static str {
        "-LINETYPE"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let cur = s.doc()?.header.str("CELTYPE", "ByLayer");
        s.echo(format!("Current linetype: \"{cur}\""));
        Ok(Step::Continue)
    }

    fn prompt(&self, s: &Session) -> Prompt {
        match self.ask {
            Ask::Option => Prompt::new("Enter an option", Accept::TEXT).kw(&["?", "Load", "Set"]),
            Ask::LoadNames => Prompt::new("Enter linetype(s) to load", Accept::TEXT),
            Ask::LoadFile => Prompt::new("Enter name of linetype file", Accept::TEXT).quoted_name().default("built-in library"),
            Ask::Reload => {
                let name = self.reloads.last().map(|l| l.name.as_str()).unwrap_or("");
                Prompt::new(format!("Linetype {name} is already loaded. Reload it?"), Accept::TEXT).kw(&["Yes", "No"]).default("Yes")
            }
            Ask::Set => {
                let cur = s.doc().map(|d| d.header.str("CELTYPE", "ByLayer")).unwrap_or_default();
                Prompt::new("Specify linetype name", Accept::TEXT).quoted_name().kw(&["?"]).default(cur)
            }
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let t = match &i {
            Input::Cancel => return Ok(Step::Cancel),
            Input::Text(t) | Input::Keyword(t) => t.trim().to_string(),
            Input::Enter => String::new(),
            _ => return Ok(Step::Continue),
        };
        match self.ask {
            Ask::Option => match t.to_ascii_lowercase().as_str() {
                "" => return Ok(Step::Done),
                "?" => Self::list(s),
                "load" | "l" => self.ask = Ask::LoadNames,
                "set" | "s" => self.ask = Ask::Set,
                _ => s.echo("Invalid option keyword."),
            },
            Ask::LoadNames if t.is_empty() => self.ask = Ask::Option,
            Ask::LoadNames => {
                self.names = t;
                self.ask = Ask::LoadFile;
            }
            Ask::LoadFile => self.load(s, &t)?,
            Ask::Reload => self.reload(s, !t.to_ascii_lowercase().starts_with('n'))?,
            Ask::Set if t == "?" => Self::list(s),
            Ask::Set if t.is_empty() => self.ask = Ask::Option,
            Ask::Set => {
                if let Err(e) = super::run_linetype(s, &json!({ "current": t })) {
                    s.echo(e.to_string());
                }
                self.ask = Ask::Option;
            }
        }
        Ok(Step::Continue)
    }
}
