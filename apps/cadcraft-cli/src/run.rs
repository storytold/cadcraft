use super::args::{Background, CmdStep, Drawing, RunArgs, Step};
use super::error::{CliError, Result};
use super::open;
use super::output::{
    Streams, empty_model_layouts_message, export, export_framed, export_window, model_views, report_new_folder, undrawn_message, write_atomic,
};
use super::template::{
    self, BindingSpec, Budget, BudgetExceeded, FileCmd, LAST_HANDLE, LoadError, MAX_RESOLVED_BYTES, ResolvedValue, handle_group_json_len,
    handle_json_len, string_len, value_len,
};
use cadcraft_engine::Session;
use cadcraft_engine::doc::Handle;
use cadcraft_io::Format;
use cadcraft_mcp::Backend;
use serde_json::{Value, json};
use std::collections::{BTreeMap, btree_map::Entry};
use std::path::{Path, PathBuf};

// A `--cmd` parameter value of exactly `{last}` is filled in with the last object handle an
// earlier `--cmd` in the same run returned: `mview` answers `{"viewports":["100"]}`, so
// `viewport.set {"handle":"{last}","scale":1}` changes viewport 100. Any other string is passed
// through unchanged, and `--script` text is never rewritten. A command that only reports on
// objects ([`cadcraft_engine::CommandSpec::report_only`]) leaves it as it was.

/// Why a `run` step fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RunError {
    #[error("{}: {source}", .path.display())]
    ReadScript { path: std::path::PathBuf, source: std::io::Error },
    #[error("--cmd {id}: {source}")]
    CmdLast { id: String, source: NoLastHandle },
    #[error("--commands {}: {source}", .path.display())]
    ReadCommands { path: PathBuf, source: std::io::Error },
    #[error("--commands {}: {message}", .path.display())]
    Commands { path: PathBuf, message: String },
    #[error("--commands {}: entry [{}]: {source}", .path.display(), .index)]
    CommandsEntry { path: PathBuf, index: usize, source: EntryError },
    #[error("--params-file {}: {source}", .path.display())]
    ReadParams { path: PathBuf, source: std::io::Error },
    #[error("--params-file {}: {message}", .path.display())]
    Params { path: PathBuf, message: String },
    /// Nothing answered at the address: usually CADCraft isn't open, or was started without the port.
    #[error("cannot reach CADCraft at {addr} ({source}): open it with `--control PORT` (or set CADCRAFT_CONTROL_PORT for the app) and try again")]
    NotReachable { addr: String, source: std::io::Error },
    /// A rooted path with no drive, given from a folder on a drive (see [`driveless_root`]).
    #[error(
        "{}: a path with no drive would be taken on the current folder's drive; from WSL, give a relative path, run from a WSL folder, or convert it with `wslpath -w`",
        .0.display()
    )]
    DrivelessPath(PathBuf),
    /// A drawing `run --connect` would ask the app to open, which this process can't read.
    #[error("{}: {source}", .path.display())]
    ReadDrawing { path: PathBuf, source: std::io::Error },
    /// A remembered handle came from a drawing that is no longer the app's open one.
    #[error("{step}: `{placeholder}` is not filled in: {why}")]
    Stale { step: String, placeholder: String, why: &'static str },
    /// The running app refused a step, or the connection failed during it.
    #[error("{step}: {message}")]
    Remote { step: String, message: String },
    /// A request was answered on another connection than the run's (see [`App`]).
    #[error(
        "{step}: the connection to CADCraft at {addr} was opened again during the run (the app may have restarted), so the run stopped here and sent nothing more. This step and the ones before it may have run in different app sessions: inspect the drawing before running the rest{}",
        .failed.as_ref().map(|e| format!(" (the new connection answered: {e})")).unwrap_or_default()
    )]
    Reconnected { step: String, addr: String, failed: Option<String> },
}

/// A `{last}` placeholder with no handle to fill in.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{{last}}` needs an earlier --cmd in this run to have returned a handle")]
pub(crate) struct NoLastHandle;

/// Why a `--commands` entry fails while running (after static validation passed).
#[derive(Debug, PartialEq, thiserror::Error)]
pub(crate) enum EntryError {
    #[error("`{{last}}` needs an earlier step in this run to have returned a handle")]
    Last,
    #[error("`{{ref:{0}}}` has no live handle binding (bindings are cleared when the active drawing changes)")]
    Ref(String),
    #[error("binding `{0}` needs the command to return a handle, but it returned none")]
    NoHandle(String),
    #[error("binding `{0}` mixes single and group handles")]
    BindingKind(String),
    #[error(transparent)]
    Budget(#[from] BudgetExceeded),
    #[error("command handle bindings exceed the {MAX_RESOLVED_BYTES}-byte limit")]
    BindingBudget,
}

/// How deep [`result_handles`] walks a command result (results are the engine's own JSON).
const RESULT_DEPTH: usize = 16;

/// Result keys whose values are object references: the engine's result convention for handles.
/// A handle can be a string (`handle`, `viewport`, `insert`…) or a list of them (`handles`,
/// `viewports`, `members`…). Every other field may hold a user-defined name, a message or a
/// count, and is never read as a handle — a group named `100` is a name, not object `100`.
fn handle_field(key: &str) -> bool {
    matches!(
        key,
        "handle"
            | "handles"
            | "viewport"
            | "viewports"
            | "boundary"
            | "clip"
            | "insert"
            | "members"
            | "source"
            | "objects"
            | "entities"
            | "selection"
            | "parts"
            | "refs"
            | "matches"
            | "line"
            | "arc"
            | "blocks"
            | "polylines"
    )
}

/// Collect the handles of `v`, a value under a handle field: a handle string, an array of them,
/// or objects that carry handle fields of their own (`entities`, `parts`).
fn collect_result_handles(exists: &dyn Fn(Handle) -> bool, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    if depth > RESULT_DEPTH {
        return;
    }
    match v {
        Value::String(t) => {
            if let Some(h) = Handle::parse_hex(t)
                && exists(h)
            {
                out.push(h);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_result_handles(exists, x, depth + 1, out)),
        Value::Object(m) => {
            for (k, x) in m {
                if handle_field(k) {
                    collect_result_handles(exists, x, depth + 1, out);
                } else {
                    find_result_handles(exists, x, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// Find handle fields nested in containers that are not handles themselves (`groups` in
/// `groups.list`, whose members are handles): strings here are names, never references.
fn find_result_handles(exists: &dyn Fn(Handle) -> bool, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    if depth > RESULT_DEPTH {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|x| find_result_handles(exists, x, depth + 1, out)),
        Value::Object(m) => {
            for (k, x) in m {
                if handle_field(k) {
                    collect_result_handles(exists, x, depth + 1, out);
                } else {
                    find_result_handles(exists, x, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// The object handles a command result mentions, in the order it lists them. A handle-only result
/// (a handle string or an array of them) counts as it is; otherwise only handle fields do.
fn result_handles(exists: &dyn Fn(Handle) -> bool, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    match v {
        Value::String(_) => collect_result_handles(exists, v, depth, out),
        Value::Array(a) if a.iter().all(Value::is_string) => collect_result_handles(exists, v, depth, out),
        Value::Array(_) | Value::Object(_) => find_result_handles(exists, v, depth, out),
        _ => {}
    }
}

/// Every handle `r` returned that `exists` accepts, in the order it lists them.
fn returned_handles(exists: &dyn Fn(Handle) -> bool, r: &Value) -> Vec<Handle> {
    let mut hs = Vec::new();
    result_handles(exists, r, 0, &mut hs);
    hs
}

/// Whether a handle is an object of the session's active drawing.
fn in_drawing(s: &Session) -> impl Fn(Handle) -> bool + '_ {
    |h| s.doc().is_ok_and(|d| d.entity(h).is_some())
}

/// The last handle `r` returned: what a later `{last}` stands for.
pub(crate) fn returned_handle(s: &Session, r: &Value) -> Option<Handle> {
    returned_handles(&in_drawing(s), r).pop()
}

/// The active drawing's identity ([`cadcraft_engine::DocState::uid`]): a handle is only meaningful
/// in the drawing it came from.
fn active_drawing(s: &Session) -> Option<u64> {
    s.docs.get(s.active).map(|st| st.uid)
}

/// Whether a command run with `params` only reports on objects, so the handles in its result don't
/// become `{last}`.
/// An `as` or `append_to` of a `--commands` entry still takes them: it asks for that entry's.
fn only_reports(id: &str, params: &Value) -> bool {
    cadcraft_engine::find_command(id).is_some_and(|c| (c.report_only)(params))
}

/// Commands that can mutate the open-document list (`doc_epoch`) without making a different
/// drawing active: closing a non-active drawing or switching to the already-active drawing.
fn uses_active_drawing_identity(id: &str) -> bool {
    let id = id.trim();
    id.eq_ignore_ascii_case("close") || id.eq_ignore_ascii_case("document.switch")
}

/// Every `{last}` in `p`, at any depth, replaced by `h`. With no handle to fill in it is an
/// error, never a token reaching the command as a (bad) handle.
pub(crate) fn fill_last(p: &Value, h: Option<Handle>) -> Result<Value, NoLastHandle> {
    match p {
        Value::String(t) if t.as_str() == LAST_HANDLE => match h {
            Some(h) => Ok(Value::String(h.hex())),
            None => Err(NoLastHandle),
        },
        Value::Array(a) => a.iter().map(|x| fill_last(x, h)).collect::<Result<Vec<_>, _>>().map(Value::Array),
        Value::Object(m) => {
            m.iter().map(|(k, x)| Ok((k.clone(), fill_last(x, h)?))).collect::<Result<serde_json::Map<String, Value>, _>>().map(Value::Object)
        }
        other => Ok(other.clone()),
    }
}

/// A runtime handle binding: a single handle from `as`, or a list from `append_to`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BindingValue {
    Single(Handle),
    Group(Vec<Handle>),
}

/// Named handle bindings of the current drawing.
pub(crate) type Bindings = BTreeMap<String, BindingValue>;

/// Fill the run-time handle placeholders of a resolved command's parameters. Only
/// [`ResolvedValue::Last`] and [`ResolvedValue::Ref`] placeholders written directly in the
/// template are replaced; [`ResolvedValue::Literal`] values (including everything supplied through
/// `--param` / `--params-file`) are emitted unchanged. With no handle (or a binding cleared by a
/// drawing switch) a placeholder is an error, never a token reaching the command as a bad handle.
/// Every materialized byte is charged to `budget` before its allocation.
pub(crate) fn fill_refs(p: &ResolvedValue, h: Option<Handle>, bindings: &Bindings, budget: &mut Budget) -> Result<Value, EntryError> {
    match p {
        ResolvedValue::Literal(v) => {
            budget.charge(value_len(v))?;
            Ok(v.clone())
        }
        ResolvedValue::Last => match h {
            Some(h) => {
                budget.charge(handle_json_len(h))?;
                Ok(Value::String(h.hex()))
            }
            None => Err(EntryError::Last),
        },
        ResolvedValue::Ref(name) => match bindings.get(name) {
            Some(BindingValue::Single(h)) => {
                budget.charge(handle_json_len(*h))?;
                Ok(Value::String(h.hex()))
            }
            Some(BindingValue::Group(hs)) => {
                budget.charge(handle_group_json_len(hs))?;
                Ok(Value::Array(hs.iter().map(|h| Value::String(h.hex())).collect()))
            }
            None => Err(EntryError::Ref(name.clone())),
        },
        ResolvedValue::Array(a) => {
            budget.charge(2usize.saturating_add(a.len().saturating_sub(1)))?;
            let mut out = Vec::with_capacity(a.len());
            for x in a {
                out.push(fill_refs(x, h, bindings, budget)?);
            }
            Ok(Value::Array(out))
        }
        ResolvedValue::Object(m) => {
            budget.charge(2usize.saturating_add(m.len().saturating_sub(1)))?;
            let mut out = serde_json::Map::new();
            for (k, x) in m {
                budget.charge(string_len(k).saturating_add(1))?;
                out.insert(k.clone(), fill_refs(x, h, bindings, budget)?);
            }
            Ok(Value::Object(out))
        }
    }
}

/// Remember the handles an entry's command returned under the name its `as` or `append_to` gives.
fn bind(spec: BindingSpec, returned: &[Handle], bindings: &mut Bindings, budget: &mut Budget) -> Result<(), EntryError> {
    let handles = returned.len().saturating_mul(std::mem::size_of::<Handle>());
    match spec {
        BindingSpec::Single(name) => {
            let Some(h) = returned.last() else { return Err(EntryError::NoHandle(name)) };
            budget.charge(name.len().saturating_add(std::mem::size_of::<Handle>())).map_err(|_| EntryError::BindingBudget)?;
            bindings.insert(name, BindingValue::Single(*h));
        }
        BindingSpec::Append(name) => {
            if returned.is_empty() {
                return Err(EntryError::NoHandle(name));
            }
            match bindings.entry(name) {
                Entry::Occupied(mut e) => match e.get_mut() {
                    BindingValue::Group(v) => {
                        budget.charge(handles).map_err(|_| EntryError::BindingBudget)?;
                        v.extend_from_slice(returned);
                    }
                    BindingValue::Single(_) => return Err(EntryError::BindingKind(e.key().clone())),
                },
                Entry::Vacant(e) => {
                    budget.charge(e.key().len().saturating_add(handles)).map_err(|_| EntryError::BindingBudget)?;
                    e.insert(BindingValue::Group(returned.to_vec()));
                }
            }
        }
    }
    Ok(())
}

/// A step ready to run: script text, an inline `--cmd`, or a validated `--commands` entry.
enum Ready {
    Script(String),
    Cmd(CmdStep),
    FileCmd(FileCmd),
}

/// Map a load failure of `--commands`: an I/O read error (except the size limit, which the reader
/// reports as `InvalidData`) is exit 1; over-limit and malformed content are exit 2.
fn commands_load_error(path: &Path, e: LoadError) -> CliError {
    match e {
        LoadError::Read(source) if source.kind() != std::io::ErrorKind::InvalidData => {
            CliError::Run(RunError::ReadCommands { path: path.to_path_buf(), source })
        }
        LoadError::Content(message) => CliError::Usage(RunError::Commands { path: path.to_path_buf(), message }.to_string()),
        LoadError::Read(source) => CliError::Usage(RunError::ReadCommands { path: path.to_path_buf(), source }.to_string()),
    }
}

/// Map a load failure of `--params-file` with the same I/O/content rules as `--commands`.
fn params_load_error(path: &Path, e: LoadError) -> CliError {
    match e {
        LoadError::Read(source) if source.kind() != std::io::ErrorKind::InvalidData => {
            CliError::Run(RunError::ReadParams { path: path.to_path_buf(), source })
        }
        LoadError::Content(message) => CliError::Usage(RunError::Params { path: path.to_path_buf(), message }.to_string()),
        LoadError::Read(source) => CliError::Usage(RunError::ReadParams { path: path.to_path_buf(), source }.to_string()),
    }
}

pub(crate) fn run_cmds(a: &RunArgs, io: &mut Streams) -> Result {
    // Parse and validate --params-file and --commands before opening any drawing or running any
    // step, so a bad file never leaves a half-run drawing or a written output (RFC-0018). A file
    // that cannot be read is an I/O failure like a missing --script-file (exit 1); malformed
    // content and content over the limits are usage errors (exit 2).
    let mut params = match &a.params_file {
        Some(path) => template::load_params_file(path).map_err(|e| params_load_error(path, e))?,
        None => template::Params::default(),
    };
    for p in &a.param {
        params.insert(p.name.clone(), p.value.clone());
    }
    let file_steps = match &a.commands {
        Some(path) => Some(template::load_commands(path, &params).map_err(|e| commands_load_error(path, e))?),
        None => None,
    };
    let commands_path = a.commands.clone().unwrap_or_default();
    if let Some(addr) = &a.connect {
        return run_connected(a, addr, file_steps.unwrap_or_default(), io);
    }
    let framing = a.framing.framing();
    let background = a.background.map(Background::svg).unwrap_or_default();
    let (save, export_to) = (a.save.as_deref(), a.export.as_deref());
    let mut s = Session::empty();
    for d in &a.drawings {
        match d {
            Drawing::File(f) => open(&mut s, f)?,
            Drawing::Sample => {
                s.open_drawing(cadcraft_engine::sample::default_sample(), "Bracket", None);
            }
            Drawing::Metric => {
                s.new_drawing(true);
            }
        }
    }
    let mut steps: Vec<Ready> = Vec::new();
    for step in &a.steps {
        steps.push(match step {
            Step::Script(text) => Ready::Script(text.replace("\\n", "\n")),
            Step::ScriptFile(p) => {
                let bytes = std::fs::read(p).map_err(|source| RunError::ReadScript { path: p.clone(), source })?;
                Ready::Script(cadcraft_engine::cmd::file::decode_script(&bytes).into_owned())
            }
            Step::Cmd(c) => Ready::Cmd(c.clone()),
        });
    }
    if let Some(commands) = file_steps {
        steps.extend(commands.into_iter().map(Ready::FileCmd));
    }
    if s.docs.is_empty() {
        s.new_drawing(false);
    }
    let before = model_views(&s);
    let mut last_handle: Option<Handle> = None;
    let mut bindings: Bindings = Bindings::new();
    let mut binding_budget = Budget::default();
    let mut runtime_budget = Budget::default();
    for step in steps {
        // A handle belongs to the drawing that returned it: if this step makes another drawing
        // current (`new`, `open`, `document.switch`, `close`, or a script running one of them),
        // the remembered handle and bindings are stale. `close` and `document.switch` compare the
        // active drawing UID so closing a non-active drawing or switching to the already-active
        // drawing preserves `{last}` and bindings; other steps (including scripts/LISP) compare
        // `doc_epoch` so intermediate switches (A -> B -> A) still clear them. Handles the step
        // itself returns are taken afterwards, so they are handles of the drawing it made current.
        let epoch = s.doc_epoch;
        let drawing = active_drawing(&s);
        match step {
            Ready::Script(body) => {
                s.script(&body)?;
                if s.doc_epoch != epoch {
                    last_handle = None;
                    bindings.clear();
                    binding_budget = Budget::default();
                }
            }
            Ready::Cmd(cmd) => {
                let CmdStep { id, params } = cmd;
                let params = fill_last(&params, last_handle).map_err(|source| RunError::CmdLast { id: id.clone(), source })?;
                let r = s.execute(&id, &params)?;
                let changed = if uses_active_drawing_identity(&id) { active_drawing(&s) != drawing } else { s.doc_epoch != epoch };
                if changed {
                    last_handle = None;
                    bindings.clear();
                    binding_budget = Budget::default();
                }
                if !only_reports(&id, &params)
                    && let Some(h) = returned_handle(&s, &r)
                {
                    last_handle = Some(h);
                }
                if !r.is_null() {
                    io.outln(format_args!("{r}"));
                }
            }
            Ready::FileCmd(cmd) => {
                let FileCmd { index, id, params, binding } = cmd;
                let entry_error = |source: EntryError| RunError::CommandsEntry { path: commands_path.clone(), index, source };
                let params = fill_refs(&params, last_handle, &bindings, &mut runtime_budget).map_err(entry_error)?;
                let r = s.execute(&id, &params)?;
                let changed = if uses_active_drawing_identity(&id) { active_drawing(&s) != drawing } else { s.doc_epoch != epoch };
                if changed {
                    last_handle = None;
                    bindings.clear();
                    binding_budget = Budget::default();
                }
                // Publish a successful engine result before any binding failure: a command such
                // as SAVEAS may already have committed, and the caller needs its JSON line even
                // when the requested binding fails (exit 1) afterwards.
                if !r.is_null() {
                    io.outln(format_args!("{r}"));
                }
                let returned = returned_handles(&in_drawing(&s), &r);
                let last = returned.last().copied();
                if let Some(spec) = binding {
                    bind(spec, &returned, &mut bindings, &mut binding_budget).map_err(entry_error)?;
                }
                if !only_reports(&id, &params)
                    && let Some(h) = last
                {
                    last_handle = Some(h);
                }
            }
        }
    }
    for l in &s.log {
        io.errln(format_args!("{l}"));
    }
    if let Some(p) = save {
        export(&s, p, background, io)?;
    }
    if let Some(p) = export_to {
        let window = if cadcraft_io::is_image(p) {
            let window = export_window(&s, framing, Some(&before))?;
            if let Some(message) = undrawn_message(s.doc()?, &p.to_string_lossy()) {
                io.errln(format_args!("{message}"));
            }
            if let Some(message) = empty_model_layouts_message(s.doc()?, &p.to_string_lossy()) {
                io.errln(format_args!("{message}"));
            }
            window
        } else {
            None
        };
        export_framed(&s, p, window, background, io)?;
    }
    Ok(())
}

/// `path` as the app should see it: absolute, since the app does not share this process's folder.
fn app_path(path: &std::path::Path) -> Result<String> {
    // The folder only matters for the drive-less check: off Windows an absolute path needs none.
    if cfg!(windows)
        && let Some(e) = driveless_root(path, &std::env::current_dir()?, true)
    {
        return Err(e.into());
    }
    let abs = std::path::absolute(path)?;
    abs.to_str().map(str::to_string).ok_or(CliError::NotUnicode(abs))
}

/// On Windows a path such as `/home/me/plan.dxf` has no drive, so it is taken on the current
/// folder's drive. Run from WSL in a WSL folder (`\\wsl.localhost\<distro>\…`) that is the
/// Linux path meant; from a drive folder it would silently be `C:\home\me\plan.dxf`, so refuse it.
fn driveless_root(path: &std::path::Path, cwd: &std::path::Path, windows: bool) -> Option<RunError> {
    let text = path.to_str()?;
    let rooted = (text.starts_with('/') || text.starts_with('\\')) && !text.starts_with("//") && !text.starts_with("\\\\");
    if !windows || !rooted || in_wsl_share(cwd) {
        return None;
    }
    Some(RunError::DrivelessPath(path.to_path_buf()))
}

/// Whether `dir` is inside a WSL distribution's share (`\\wsl.localhost\…` or `\\wsl$\…`).
fn in_wsl_share(dir: &std::path::Path) -> bool {
    let t = dir.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let t = t.strip_prefix("\\\\?\\unc\\").map(|r| format!("\\\\{r}")).unwrap_or(t);
    t.starts_with("\\\\wsl.localhost\\") || t.starts_with("\\\\wsl$\\")
}

/// The running app for one `run --connect`, held to one connection.
///
/// [`cadcraft_mcp::Remote`] opens a new connection by itself to resend a read-only request
/// (`ui.inspect`) after a transport error, or a request the app refused unrun over its token. In
/// the middle of a run, that connection can be to another app process (a restart): its drawing ids
/// start at 1 again, and its open drawing is not the one the earlier steps changed. So the run
/// keeps the connection that answered its first request, before which it has learned and changed
/// nothing, and stops at the first request answered on another. A request that fails stops the run
/// too, so none is ever sent after a connection was lost.
struct App<'a> {
    remote: cadcraft_mcp::Remote,
    addr: &'a str,
    /// [`cadcraft_mcp::Remote::connections`] when the first request was answered.
    connection: Option<u64>,
}

impl App<'_> {
    /// One control request for `step`; a refusal, a lost connection or a new one names the step.
    fn call(&mut self, step: &str, method: &str, params: Value) -> Result<Value> {
        let r = self.remote.call(method, params);
        let now = self.remote.connections();
        match self.connection {
            Some(first) if first != now => {
                return Err(RunError::Reconnected { step: step.to_string(), addr: self.addr.to_string(), failed: r.err() }.into());
            }
            None if r.is_ok() => self.connection = Some(now),
            _ => {}
        }
        r.map_err(|message| RunError::Remote { step: step.to_string(), message }.into())
    }

    /// The id of the drawing the app has open (`ui.inspect`'s `session.documents[].uid`): what a
    /// returned handle belongs to. The protocol has no drawing selector, so a switch made in the
    /// window or by another client between two steps shows only here. Ids are unique for the app's
    /// lifetime, so a drawing closed and opened again gets a new one. `None` when the app doesn't
    /// report it (releases before this field). A read the app doesn't answer stops the run, as any
    /// failed request does.
    fn open_drawing(&mut self, step: &str) -> Result<Option<u64>> {
        let r = self.call(&format!("{step} (reading which drawing is open)"), "ui.inspect", json!({}))?;
        let active = |d: &&Value| d.get("active").and_then(Value::as_bool) == Some(true);
        Ok(r.pointer("/session/documents").and_then(Value::as_array).and_then(|docs| docs.iter().find(active)).and_then(|d| d.get("uid")?.as_u64()))
    }
}

/// What the app's reply to `app.open` says reading the file left out (`warnings`), on stderr, where
/// headless `run` prints the same notes.
fn report_opened(r: &Value, io: &mut Streams) {
    for note in r.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        io.errln(format_args!("{note}"));
    }
}

/// What the app's reply to `app.save` or `document.bytes` says about the file at `path`: a folder it
/// had to make, the objects the format left out (`notSaved`), what it holds changed or an image draws
/// short (`warnings`) and the fonts AutoCAD on Windows doesn't have.
/// The app shows these on its own command line; the run must not print only "saved".
fn report_saved(path: &str, r: &Value, io: &mut Streams) {
    if let Some(folder) = r.get("createdFolder").and_then(Value::as_str) {
        io.errln(format_args!("created the folder {folder}, which did not exist"));
    }
    let lost: Vec<String> = r.get("notSaved").and_then(Value::as_object).into_iter().flatten().map(|(kind, n)| format!("{n} {kind}")).collect();
    if !lost.is_empty() {
        io.errln(format_args!("not saved in {path} (the app's command line says why): {}", lost.join(", ")));
    }
    for note in r.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        io.errln(format_args!("{path}: {note}"));
    }
    let fonts: Vec<String> = r
        .get("nonPortableFonts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| Some(format!("{} ({})", f.get("style")?.as_str()?, f.get("font")?.as_str()?)))
        .collect();
    if !fonts.is_empty() {
        io.errln(format_args!("fonts in {path} that AutoCAD on Windows doesn't have: {}", fonts.join(", ")));
    }
}

/// Why a remembered handle is refused once another drawing was open.
const ANOTHER_DRAWING: &str = "the app has had another drawing open since its handle came back";

/// Why a remembered handle is refused when its drawing can't be told.
const UNKNOWN_DRAWING: &str =
    "the app doesn't say which drawing its handle came from (a release without drawing ids, or the drawing changed while the command ran)";

/// Whether `{last}` appears anywhere in `p`.
fn mentions_last(p: &Value) -> bool {
    match p {
        Value::String(t) => t.as_str() == LAST_HANDLE,
        Value::Array(a) => a.iter().any(mentions_last),
        Value::Object(m) => m.values().any(mentions_last),
        _ => false,
    }
}

/// The names of the bindings `p` refers to (`None` for `{last}`).
fn placeholders<'a>(p: &'a ResolvedValue, out: &mut Vec<Option<&'a str>>) {
    match p {
        ResolvedValue::Literal(_) => {}
        ResolvedValue::Last => out.push(None),
        ResolvedValue::Ref(name) => out.push(Some(name)),
        ResolvedValue::Array(a) => a.iter().for_each(|x| placeholders(x, out)),
        ResolvedValue::Object(m) => m.values().for_each(|x| placeholders(x, out)),
    }
}

/// Where a handle a connected run remembers came from.
#[derive(Clone, Copy, Default, PartialEq)]
enum Origin {
    /// The drawing with this id, the open one at every read since.
    Open(u64),
    /// A drawing that was not the open one at some read since. As headless, coming back to it
    /// doesn't bring its handles back.
    Left,
    /// It can't be told.
    #[default]
    Unknown,
}

impl Origin {
    /// This origin after a read that saw drawing `open`.
    fn after(self, open: Option<u64>) -> Self {
        match self {
            Self::Open(id) if open != Some(id) => Self::Left,
            other => other,
        }
    }
}

/// The handles a connected run remembers, each with its [`Origin`].
#[derive(Default)]
struct Remembered {
    last: Option<(Handle, Origin)>,
    /// The `as` and `append_to` bindings. They belong to one drawing, as headless.
    bindings: Bindings,
    bindings_of: Origin,
    budget: Budget,
}

impl Remembered {
    /// Note which drawing a read saw open. Every read goes through here.
    fn saw(&mut self, open: Option<u64>) {
        if let Some((_, of)) = &mut self.last {
            *of = of.after(open);
        }
        self.bindings_of = self.bindings_of.after(open);
    }

    /// Whether a handle from `of` may be sent.
    fn check(step: &str, placeholder: &str, of: Origin) -> Result<(), RunError> {
        let why = match of {
            Origin::Open(_) => return Ok(()),
            Origin::Left => ANOTHER_DRAWING,
            Origin::Unknown => UNKNOWN_DRAWING,
        };
        Err(RunError::Stale { step: step.to_string(), placeholder: placeholder.to_string(), why })
    }

    /// `{last}` for `step`; `None` when nothing returned a handle yet.
    fn last(&self, step: &str) -> Result<Option<Handle>, RunError> {
        self.last.map(|(h, of)| Self::check(step, LAST_HANDLE, of).map(|()| h)).transpose()
    }

    /// Check every handle `params` refers to. A name bound to nothing is left for [`fill_refs`] to
    /// report.
    fn check_refs(&self, step: &str, params: &ResolvedValue) -> Result<(), RunError> {
        let mut used = Vec::new();
        placeholders(params, &mut used);
        for name in used {
            match name {
                None => self.last(step).map(|_| ())?,
                Some(n) if self.bindings.contains_key(n) => Self::check(step, &format!("{{ref:{n}}}"), self.bindings_of)?,
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Remember what an entry returned under its binding name. Handles from elsewhere replace the
    /// earlier bindings, which headless clears when the active drawing changes.
    fn bind(&mut self, spec: BindingSpec, returned: &[Handle], of: Origin) -> Result<(), EntryError> {
        if self.bindings_of != of {
            self.bindings.clear();
            self.budget = Budget::default();
            self.bindings_of = of;
        }
        bind(spec, returned, &mut self.bindings, &mut self.budget)
    }
}

/// How a connected run writes an output file.
enum Output<'a> {
    /// The app writes it: Save As for a drawing file, an export for an image.
    AppSave,
    /// The app sends a drawing snapshot (`document.bytes`) and this process writes `file`. Save As would
    /// give the open drawing the copy's name, and EXPORT writes the block while the Block Editor is
    /// open.
    Copy { file: &'a Path, format: &'static str },
}

/// `run --connect`: the same drawings and steps, sent to the running app's control channel on one
/// connection ([`App`]). Before the first request, script files are read, drawing files are
/// checked to be readable, and drawing and output paths are made absolute. The app resolves paths
/// inside scripts and command parameters when those steps run.
fn run_connected(a: &RunArgs, addr: &str, file_steps: Vec<FileCmd>, io: &mut Streams) -> Result {
    let mut opens: Vec<(String, &'static str, Value)> = Vec::new();
    for d in &a.drawings {
        opens.push(match d {
            Drawing::File(f) => {
                // Checked now, when script files are read: a missing drawing must fail before
                // `--metric` or an earlier file has changed what the app has open.
                let path = app_path(f)?;
                // Not a plain open: a FIFO with no writer would block it forever.
                cadcraft_engine::capped_read::open_regular(f).map_err(|source| RunError::ReadDrawing { path: f.clone(), source })?;
                (format!("open {}", f.display()), "app.open", json!({"path": path}))
            }
            Drawing::Metric => ("--metric".into(), "engine.execute", json!({"command": "new", "params": {"metric": true}})),
            // clap refuses `--sample` with `--connect`: the built-in sample lives in this process.
            Drawing::Sample => return Err(RunError::Remote { step: "--sample".into(), message: "headless only".into() }.into()),
        });
    }
    // Each step with the name an error gives it.
    let mut steps: Vec<(String, Ready)> = Vec::new();
    for step in &a.steps {
        steps.push(match step {
            Step::Script(text) => ("--script".into(), Ready::Script(text.replace("\\n", "\n"))),
            Step::ScriptFile(p) => {
                let bytes = std::fs::read(p).map_err(|source| RunError::ReadScript { path: p.clone(), source })?;
                (format!("--script-file {}", p.display()), Ready::Script(cadcraft_engine::cmd::file::decode_script(&bytes).into_owned()))
            }
            Step::Cmd(c) => (format!("--cmd {}", c.id), Ready::Cmd(c.clone())),
        });
    }
    let commands_path = a.commands.clone().unwrap_or_default();
    steps.extend(
        file_steps.into_iter().map(|c| (format!("--commands {}: entry [{}] ({})", commands_path.display(), c.index, c.id), Ready::FileCmd(c))),
    );
    // Refused as headless, but before a step has changed the open drawing.
    if let Some(p) = [&a.save, &a.export].into_iter().flatten().find(|p| !Format::from_path(p).is_some_and(|f| Format::WRITE.contains(&f))) {
        let ext = p.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        return Err(cadcraft_io::IoError::Unsupported(ext).into());
    }
    let mut outputs = Vec::new();
    if let Some(p) = &a.save {
        outputs.push((app_path(p)?, Output::AppSave));
    }
    if let Some(p) = &a.export {
        match Format::from_path(p).filter(|f| f.is_drawing()) {
            // A template is a DWG file. This process writes the copy and the app is sent only the
            // format, so a name that isn't valid Unicode is fine: it only appears in messages.
            Some(f) => {
                let shown = match app_path(p) {
                    Err(CliError::NotUnicode(abs)) => abs.to_string_lossy().into_owned(),
                    other => other?,
                };
                outputs.push((shown, Output::Copy { file: p, format: if f == Format::Dxf { "dxf" } else { "dwg" } }));
            }
            None => outputs.push((app_path(p)?, Output::AppSave)),
        }
    }

    let remote = cadcraft_mcp::Remote::connect(addr).map_err(|source| RunError::NotReachable { addr: addr.to_string(), source })?;
    let mut app = App { remote, addr, connection: None };
    for (step, method, params) in opens {
        let r = app.call(&step, method, params)?;
        report_opened(&r, io);
    }
    // The open drawing is only asked for when some step uses a remembered handle.
    let chains = steps.iter().any(|(_, s)| match s {
        Ready::Script(_) => false,
        Ready::Cmd(c) => mentions_last(&c.params),
        Ready::FileCmd(c) => {
            let mut used = Vec::new();
            placeholders(&c.params, &mut used);
            !used.is_empty()
        }
    });
    let mut kept = Remembered::default();
    let mut runtime_budget = Budget::default();
    for (step, ready) in steps {
        // One read of the open drawing before each step: remembered handles are checked against
        // it and it is the "before" of the handles a command may return, so no switch can fall
        // between a check and the step except after this read (see docs/cli.md).
        let before = if chains { app.open_drawing(&step)? } else { None };
        if chains {
            kept.saw(before);
        }
        if let Ready::Script(body) = ready {
            let r = app.call(&step, "cmdline.script", json!({"text": body}))?;
            for l in r.get("output").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                io.errln(format_args!("{l}"));
            }
            continue;
        }
        let entry_error = |index: usize, source: EntryError| RunError::CommandsEntry { path: commands_path.clone(), index, source };
        let (id, params, binding) = match ready {
            Ready::Script(_) => continue,
            Ready::Cmd(CmdStep { id, params }) => {
                let h = if mentions_last(&params) { kept.last(&step)? } else { None };
                let params = fill_last(&params, h).map_err(|source| RunError::CmdLast { id: id.clone(), source })?;
                (id, params, None)
            }
            Ready::FileCmd(FileCmd { index, id, params, binding }) => {
                kept.check_refs(&step, &params)?;
                let last = kept.last.map(|(h, _)| h);
                let params = fill_refs(&params, last, &kept.bindings, &mut runtime_budget).map_err(|e| entry_error(index, e))?;
                (id, params, binding.map(|b| (index, b)))
            }
        };
        let r = app.call(&step, "engine.execute", json!({"command": id, "params": params}))?;
        // Printed before the read below: the command ran, whatever that read does.
        if !r.is_null() {
            io.outln(format_args!("{r}"));
        }
        // The app's drawing isn't visible here: a handle field's value counts when it parses as one.
        let returned = returned_handles(&|_| true, &r);
        // Read again after: a switch while the command ran leaves its handles' drawing unknown,
        // never recorded as the drawing switched to. Such handles are never filled in.
        let of = if chains && !returned.is_empty() {
            let after = app.open_drawing(&step)?;
            kept.saw(after);
            before.filter(|b| after == Some(*b)).map_or(Origin::Unknown, Origin::Open)
        } else {
            Origin::Unknown
        };
        if let Some((index, spec)) = binding {
            kept.bind(spec, &returned, of).map_err(|e| entry_error(index, e))?;
        }
        if !only_reports(&id, &params)
            && let Some(h) = returned.last()
        {
            kept.last = Some((*h, of));
        }
    }
    for (path, output) in outputs {
        let step = format!("save {path}");
        let r = match output {
            Output::AppSave => app.call(&step, "app.save", json!({"path": path}))?,
            Output::Copy { file, format } => {
                let r = app.call(&step, "engine.execute", json!({"command": "document.bytes", "params": {"format": format}}))?;
                let bytes = r
                    .get("data")
                    .and_then(Value::as_str)
                    .and_then(cadcraft_engine::cmd::file::base64_decode)
                    .filter(|b| !b.is_empty())
                    .ok_or_else(|| RunError::Remote { step, message: "the app's reply holds no drawing".into() })?;
                report_new_folder(write_atomic(file, &bytes)?, io);
                r
            }
        };
        io.errln(format_args!("saved {path} (in the app at {addr})"));
        report_saved(&path, &r, io);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From WSL, a Linux path is right in a WSL folder and silently wrong on a drive.
    #[test]
    fn a_driveless_path_is_refused_only_on_windows_outside_a_wsl_folder() {
        let on_c = Path::new(r"C:\Users\me");
        let in_wsl = [r"\\wsl.localhost\Ubuntu\home\me", r"\\wsl$\Ubuntu\home\me", r"\\?\UNC\wsl.localhost\Ubuntu\home"];
        for p in ["/home/me/plan.dxf", r"\home\me\plan.dxf"] {
            assert!(driveless_root(Path::new(p), on_c, true).is_some(), "{p} from C:");
            for w in in_wsl {
                assert!(driveless_root(Path::new(p), Path::new(w), true).is_none(), "{p} from {w}");
            }
            assert!(driveless_root(Path::new(p), on_c, false).is_none(), "{p} is a real path off Windows");
        }
        for p in ["plan.dxf", r"C:\plans\plan.dxf", r"\\server\share\plan.dxf", "//server/share/plan.dxf"] {
            assert!(driveless_root(Path::new(p), on_c, true).is_none(), "{p}");
        }
    }

    #[test]
    fn repeated_ref_groups_stop_at_the_shared_runtime_budget() {
        let group = vec![Handle(0), Handle(u64::MAX)];
        let item = handle_group_json_len(&group);
        assert_eq!(item, 24, "two quoted handles, brackets and a comma");
        let bindings = Bindings::from([("g".to_string(), BindingValue::Group(group))]);
        let count = 16usize;
        let refs = ResolvedValue::Array(vec![ResolvedValue::Ref("g".to_string()); count]);
        let before_last = 2usize.saturating_add(count - 1).saturating_add(item * (count - 1));
        let mut budget = Budget::default();
        budget.charge(MAX_RESOLVED_BYTES - before_last).expect("precharge leaves room for all but the last ref");
        let err = fill_refs(&refs, None, &bindings, &mut budget).expect_err("the repeated refs must exceed the budget");
        assert!(matches!(err, EntryError::Budget(_)), "{err:?}");
    }
}
