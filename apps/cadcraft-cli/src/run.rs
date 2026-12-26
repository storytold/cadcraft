use super::args::{Background, CmdStep, Drawing, RunArgs, Step};
use super::error::{CliError, Result};
use super::open;
use super::output::{Streams, empty_model_layouts_message, export, export_framed, export_window, model_views, undrawn_message};
use super::template::{
    self, BindingSpec, Budget, BudgetExceeded, FileCmd, LAST_HANDLE, LoadError, MAX_RESOLVED_BYTES, ResolvedValue, handle_group_json_len,
    handle_json_len, string_len, value_len,
};
use cadcraft_engine::doc::Handle;
use cadcraft_engine::{ScriptReport, Session};
use serde_json::Value;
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
    #[error("script: {failed} line(s) failed, {skipped} skipped")]
    ScriptLines { failed: usize, skipped: usize },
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
fn collect_result_handles(s: &Session, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    if depth > RESULT_DEPTH {
        return;
    }
    match v {
        Value::String(t) => {
            if let Some(h) = Handle::parse_hex(t)
                && s.doc().is_ok_and(|d| d.entity(h).is_some())
            {
                out.push(h);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_result_handles(s, x, depth + 1, out)),
        Value::Object(m) => {
            for (k, x) in m {
                if handle_field(k) {
                    collect_result_handles(s, x, depth + 1, out);
                } else {
                    find_result_handles(s, x, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// Find handle fields nested in containers that are not handles themselves (`groups` in
/// `groups.list`, whose members are handles): strings here are names, never references.
fn find_result_handles(s: &Session, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    if depth > RESULT_DEPTH {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|x| find_result_handles(s, x, depth + 1, out)),
        Value::Object(m) => {
            for (k, x) in m {
                if handle_field(k) {
                    collect_result_handles(s, x, depth + 1, out);
                } else {
                    find_result_handles(s, x, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// The object handles a command result mentions, in the order it lists them. A handle-only result
/// (a handle string or an array of them) counts as it is; otherwise only handle fields do.
fn result_handles(s: &Session, v: &Value, depth: usize, out: &mut Vec<Handle>) {
    match v {
        Value::String(_) => collect_result_handles(s, v, depth, out),
        Value::Array(a) if a.iter().all(Value::is_string) => collect_result_handles(s, v, depth, out),
        Value::Array(_) | Value::Object(_) => find_result_handles(s, v, depth, out),
        _ => {}
    }
}

/// The last handle `r` returned: what a later `{last}` stands for.
pub(crate) fn returned_handle(s: &Session, r: &Value) -> Option<Handle> {
    let mut hs = Vec::new();
    result_handles(s, r, 0, &mut hs);
    hs.last().copied()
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

/// Run a script and report each line that failed or was skipped on stderr, in the script's order;
/// returns how many failed and how many were skipped.
fn run_script(s: &mut Session, body: &str, io: &mut Streams) -> (usize, usize) {
    let ScriptReport { failures, skipped } = s.script_report(body);
    let why = "skipped, it can be an answer to the command that failed".to_string();
    let mut lines: Vec<(usize, String)> = failures.iter().map(|(n, e)| (*n, e.to_string())).collect();
    lines.extend(skipped.iter().map(|n| (*n, why.clone())));
    lines.sort_by_key(|(n, _)| *n);
    for (line, what) in lines {
        io.errln(format_args!("script line {line}: {what}"));
    }
    (failures.len(), skipped.len())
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
    let (mut failed_lines, mut skipped_lines) = (0usize, 0usize);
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
                let (failed, skipped) = run_script(&mut s, &body, io);
                failed_lines += failed;
                skipped_lines += skipped;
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
                let mut returned = Vec::new();
                result_handles(&s, &r, 0, &mut returned);
                let last = returned.last().copied();
                if let Some(spec) = binding {
                    match spec {
                        BindingSpec::Single(name) => {
                            let h = last.ok_or_else(|| entry_error(EntryError::NoHandle(name.clone())))?;
                            binding_budget
                                .charge(name.len().saturating_add(std::mem::size_of::<Handle>()))
                                .map_err(|_| entry_error(EntryError::BindingBudget))?;
                            bindings.insert(name, BindingValue::Single(h));
                        }
                        BindingSpec::Append(name) => {
                            if returned.is_empty() {
                                return Err(entry_error(EntryError::NoHandle(name)).into());
                            }
                            match bindings.entry(name) {
                                Entry::Occupied(mut e) => match e.get_mut() {
                                    BindingValue::Group(v) => {
                                        binding_budget
                                            .charge(returned.len().saturating_mul(std::mem::size_of::<Handle>()))
                                            .map_err(|_| entry_error(EntryError::BindingBudget))?;
                                        v.extend(returned.iter().copied());
                                    }
                                    BindingValue::Single(_) => {
                                        let key = e.key().clone();
                                        return Err(entry_error(EntryError::BindingKind(key)).into());
                                    }
                                },
                                Entry::Vacant(e) => {
                                    binding_budget
                                        .charge(e.key().len().saturating_add(returned.len().saturating_mul(std::mem::size_of::<Handle>())))
                                        .map_err(|_| entry_error(EntryError::BindingBudget))?;
                                    e.insert(BindingValue::Group(returned));
                                }
                            }
                        }
                    }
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
    // The drawing is written first: a bad line costs its command, not the output. The exit status
    // still says so, for the scripts and agents that check it (#1522).
    if failed_lines > 0 {
        return Err(RunError::ScriptLines { failed: failed_lines, skipped: skipped_lines }.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
