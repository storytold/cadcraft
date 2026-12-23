use super::args::{Background, CmdStep, Drawing, RunArgs, Step};
use super::error::{CliError, Result};
use super::open;
use super::output::{Streams, empty_model_layouts_message, export, export_framed, export_window, model_views, undrawn_message};
use cadcraft_engine::Session;
use cadcraft_engine::doc::Handle;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A `--cmd` parameter value of exactly `{last}` is filled in with the last object handle an
/// earlier `--cmd` in the same run returned: `mview` answers `{"viewports":["100"]}`, so
/// `viewport.set {"handle":"{last}","scale":1}` changes viewport 100. Any other string is passed
/// through unchanged, and `--script` text is never rewritten.
const LAST_HANDLE: &str = "{last}";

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
}

/// A `{last}` placeholder with no handle to fill in.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{{last}}` needs an earlier --cmd in this run to have returned a handle")]
pub(crate) struct NoLastHandle;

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
/// in the drawing it came from, and `new`, `open`, `document.switch` and `close` can make another
/// drawing current.
fn active_drawing(s: &Session) -> Option<u64> {
    s.docs.get(s.active).map(|st| st.uid)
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

/// A step ready to run: script text, or a command.
enum Ready {
    Script(String),
    Cmd(CmdStep),
}

/// Maximum `--commands` file size read into memory (16 MiB, matching `roundtrip::baseline::MAX_BYTES`).
pub(crate) const MAX_COMMANDS_FILE_BYTES: usize = 16 << 20;

/// Why the bytes of a `--commands` file are not text.
#[derive(Debug, thiserror::Error)]
enum CommandsTextError {
    #[error("the file is not valid UTF-16")]
    Utf16,
    #[error("the file is not valid UTF-8 (or UTF-16 with a byte-order mark)")]
    Utf8,
}

/// The text of a `--commands` file: UTF-8 (a leading BOM is dropped), or UTF-16 when it starts with
/// a little- or big-endian byte-order mark, the encoding Windows PowerShell 5.1 gives `>` and
/// `Out-File` by default.
fn commands_text(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>, CommandsTextError> {
    let utf16 = |body: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, rest) = body.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(CommandsTextError::Utf16);
        }
        let units: Vec<u16> = pairs.iter().map(|c| unit(*c)).collect();
        String::from_utf16(&units).map(std::borrow::Cow::Owned).map_err(|_| CommandsTextError::Utf16)
    };
    if let Some(body) = bytes.strip_prefix(b"\xFF\xFE") {
        utf16(body, u16::from_le_bytes)
    } else if let Some(body) = bytes.strip_prefix(b"\xFE\xFF") {
        utf16(body, u16::from_be_bytes)
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        std::str::from_utf8(body).map(std::borrow::Cow::Borrowed).map_err(|_| CommandsTextError::Utf8)
    }
}

/// Read a `--commands` file: a UTF-8 (optionally BOM-prefixed) or BOM-prefixed UTF-16 JSON array of
/// `{"command": "...", "params": {...}}` entries. `params` defaults to `{}` when absent; when
/// present it must be a JSON object. Paths inside `params` are handed to the commands as written,
/// so they resolve against the current working directory like `--cmd` paths.
fn load_commands(path: &Path) -> Result<Vec<CmdStep>, RunError> {
    let error = |message: String| RunError::Commands { path: path.to_path_buf(), message };
    let bytes = cadcraft_engine::capped_read::read_capped(path, MAX_COMMANDS_FILE_BYTES)
        .map_err(|source| RunError::ReadCommands { path: path.to_path_buf(), source })?;
    let value: Value = {
        let text = commands_text(&bytes).map_err(|e| error(e.to_string()))?;
        serde_json::from_str(&text).map_err(|e| error(format!("invalid JSON: {e}")))?
    };
    drop(bytes);
    let Value::Array(entries) = value else {
        return Err(error("expected a JSON array of {\"command\": string, \"params\": object} entries".into()));
    };
    let mut out = Vec::with_capacity(entries.len());
    for (i, entry) in entries.into_iter().enumerate() {
        let Value::Object(mut obj) = entry else {
            return Err(error(format!("entry [{i}]: expected a JSON object")));
        };
        let Some(Value::String(raw)) = obj.remove("command") else {
            return Err(error(format!("entry [{i}]: `command` must be a non-empty string")));
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(error(format!("entry [{i}]: `command` must be a non-empty string")));
        }
        let id = if trimmed.len() == raw.len() { raw } else { trimmed.to_string() };
        let params = match obj.remove("params") {
            None => Value::Object(serde_json::Map::new()),
            Some(v @ Value::Object(_)) => v,
            Some(_) => return Err(error(format!("entry [{i}]: `params` must be a JSON object"))),
        };
        out.push(CmdStep { id, params });
    }
    Ok(out)
}

pub(crate) fn run_cmds(a: &RunArgs, io: &mut Streams) -> Result {
    // Parse and validate --commands before opening any drawing or running any step, so a bad file
    // never leaves a half-run drawing or a written output (RFC-0018). A file that cannot be read
    // is an I/O failure like a missing --script-file (exit 1); malformed content and a file over
    // the size limit are usage errors (exit 2).
    let file_steps = match &a.commands {
        Some(path) => Some(load_commands(path).map_err(|e| match &e {
            RunError::ReadCommands { source, .. } if source.kind() != std::io::ErrorKind::InvalidData => CliError::Run(e),
            _ => CliError::Usage(e.to_string()),
        })?),
        None => None,
    };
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
            Step::ScriptFile(p) => Ready::Script(std::fs::read_to_string(p).map_err(|source| RunError::ReadScript { path: p.clone(), source })?),
            Step::Cmd(c) => Ready::Cmd(c.clone()),
        });
    }
    if let Some(commands) = file_steps {
        steps.extend(commands.into_iter().map(Ready::Cmd));
    }
    if s.docs.is_empty() {
        s.new_drawing(false);
    }
    let before = model_views(&s);
    let mut last_handle: Option<Handle> = None;
    for step in steps {
        // A handle belongs to the drawing that returned it: if this step makes another drawing
        // current (`new`, `open`, `document.switch`, `close`, or a script running one of them),
        // the remembered handle is stale. A handle the step itself returns is taken afterwards,
        // so it is a handle of the drawing it made current.
        let drawing = active_drawing(&s);
        match step {
            Ready::Script(body) => {
                s.script(&body)?;
                if active_drawing(&s) != drawing {
                    last_handle = None;
                }
            }
            Ready::Cmd(cmd) => {
                let CmdStep { id, params } = cmd;
                let params = fill_last(&params, last_handle).map_err(|source| RunError::CmdLast { id: id.clone(), source })?;
                let r = s.execute(&id, &params)?;
                if active_drawing(&s) != drawing {
                    last_handle = None;
                }
                if let Some(h) = returned_handle(&s, &r) {
                    last_handle = Some(h);
                }
                if !r.is_null() {
                    io.outln(format_args!("{r}"));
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
