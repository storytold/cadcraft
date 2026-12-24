//! Parameters, bounded template substitution and static validation for `run --commands`.
//!
//! The `--commands` JSON remains a declarative array of engine commands. This module adds one
//! static phase before any drawing opens or any step runs: `--param` / `--params-file` values,
//! exact whole-string `{{var}}` typed substitution, bounded arithmetic in `{{expr}}` (reusing
//! [`cadcraft_constraints::expr`]) and static checks for `as` / `append_to` / `{ref:name}`
//! handle bindings. Anything malformed fails closed with a usage error (exit 2).

use cadcraft_constraints::expr::{self, ExprError};
use cadcraft_engine::doc::Handle;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

/// Maximum `--commands` file size read into memory (16 MiB, matching `roundtrip::baseline::MAX_BYTES`).
pub(crate) const MAX_COMMANDS_FILE_BYTES: usize = 16 << 20;
/// Maximum `--params-file` size read into memory (16 MiB).
pub(crate) const MAX_PARAMS_FILE_BYTES: usize = 16 << 20;
/// Maximum combined serialized size of all statically resolved `--commands` parameters (16 MiB).
/// The parameters materialized at run time and the handles held in bindings have their own
/// [`Budget`] of the same size.
pub(crate) const MAX_RESOLVED_BYTES: usize = 16 << 20;

/// Deepest nesting accepted below a command's `params` object, counting the nesting inside
/// substituted parameter values.
const MAX_JSON_DEPTH: usize = 128;

/// A whole-string `{last}` placeholder: filled at run time only when written directly in a
/// template (or `--cmd` / `--script`), never when it comes from a template parameter value.
pub(crate) const LAST_HANDLE: &str = "{last}";

/// Why the bytes of a `--commands` or `--params-file` file are not text.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TextError {
    #[error("the file is not valid UTF-16")]
    Utf16,
    #[error("the file is not valid UTF-8 (or UTF-16 with a byte-order mark)")]
    Utf8,
}

/// The text of a JSON input file: UTF-8 (a leading BOM is dropped), or UTF-16 when it starts with
/// a little- or big-endian byte-order mark, the encoding Windows PowerShell 5.1 gives `>` and
/// `Out-File` by default.
pub(crate) fn decode_text(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>, TextError> {
    let utf16 = |body: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, rest) = body.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(TextError::Utf16);
        }
        let units: Vec<u16> = pairs.iter().map(|c| unit(*c)).collect();
        String::from_utf16(&units).map(std::borrow::Cow::Owned).map_err(|_| TextError::Utf16)
    };
    if let Some(body) = bytes.strip_prefix(b"\xFF\xFE") {
        utf16(body, u16::from_le_bytes)
    } else if let Some(body) = bytes.strip_prefix(b"\xFE\xFF") {
        utf16(body, u16::from_be_bytes)
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        std::str::from_utf8(body).map(std::borrow::Cow::Borrowed).map_err(|_| TextError::Utf8)
    }
}

/// Why reading/loading a `--commands` or `--params-file` input failed. `Read` is an I/O error
/// (including a file over the size limit, reported by the reader as `InvalidData`); `Content` is
/// malformed content. `run` maps the first to exit 1 or 2 by error kind and `Content` to exit 2.
#[derive(Debug)]
pub(crate) enum LoadError {
    Read(io::Error),
    Content(String),
}

/// A validated `--param K=V` value: its JSON value, or the string itself when it is not JSON.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) value: Value,
}

/// Why a `--param` value was refused (clap prints it, exit 2).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub(crate) enum ParamError {
    #[error("expected K=V, got `{0}`")]
    Format(String),
    #[error("invalid parameter name `{0}`: expected a letter or _ followed by letters, digits or _, at most 64 characters, and not `pi`")]
    Name(String),
}

/// Exceeding a 16 MiB [`Budget`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("resolved command parameters exceed the {MAX_RESOLVED_BYTES}-byte limit")]
pub(crate) struct BudgetExceeded;

/// Why static template resolution failed for one entry (a usage error, exit 2).
#[derive(Debug, thiserror::Error)]
enum ResolveError {
    #[error(transparent)]
    Budget(#[from] BudgetExceeded),
    #[error("nested JSON is too deeply nested")]
    TooDeep,
    #[error("invalid binding name `{name}` in `{{ref:{name}}}`")]
    InvalidRefName { name: String },
    #[error("`{{ref:{name}}}` refers to an unknown binding; define it with `as` or `append_to` in an earlier entry")]
    UnknownRef { name: String },
    #[error("malformed handle reference; use `{{ref:name}}`")]
    MalformedRef,
    #[error("expression {shown}: {source}")]
    Expression { shown: String, source: ExprError },
    #[error("expression {shown}: unknown parameter `{name}`")]
    UnknownVariable { shown: String, name: String },
    #[error("expression {shown}: variable `{name}` must be a number, got {kind}")]
    NonNumeric { shown: String, name: String, kind: &'static str },
    #[error("expression {shown}: result is not a finite number")]
    NonFinite { shown: String },
}

/// Parse one `--param K=V`: the name must satisfy [`expr::valid_name`], and the value is parsed as
/// JSON when valid, otherwise kept as a string.
pub(crate) fn parse_param(s: &str) -> Result<Param, ParamError> {
    let Some((name, raw)) = s.split_once('=') else {
        return Err(ParamError::Format(s.to_string()));
    };
    if !expr::valid_name(name) {
        return Err(ParamError::Name(name.to_string()));
    }
    let value = serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.to_string()));
    Ok(Param { name: name.to_string(), value })
}

/// A JSON length counter that allocates nothing.
#[derive(Default)]
struct Counter(usize);

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn value_len(v: &Value) -> usize {
    let mut c = Counter::default();
    let _ = serde_json::to_writer(&mut c, v);
    c.0
}

pub(crate) fn string_len(s: &str) -> usize {
    let mut c = Counter::default();
    let _ = serde_json::to_writer(&mut c, s);
    c.0
}

/// Serialized JSON string length of one handle (`"1A2B"`), counted without allocating.
pub(crate) fn handle_json_len(h: Handle) -> usize {
    let bits = 64 - h.0.leading_zeros();
    let digits = usize::try_from(bits.div_ceil(4)).unwrap_or(16).max(1);
    2usize.saturating_add(digits)
}

/// Serialized JSON array length of handles as strings (`["1","2"]`), counted before allocating.
pub(crate) fn handle_group_json_len(hs: &[Handle]) -> usize {
    let items = hs.iter().map(|&h| handle_json_len(h)).fold(0usize, |acc, n| acc.saturating_add(n));
    2usize.saturating_add(hs.len().saturating_sub(1)).saturating_add(items)
}

/// One parameter value with its precomputed JSON length and nesting so repeated substitutions can
/// be checked against [`MAX_RESOLVED_BYTES`] and [`MAX_JSON_DEPTH`] before cloning.
#[derive(Clone, Debug)]
struct ParamEntry {
    value: Value,
    json_len: usize,
    nesting: usize,
}

/// How many levels `v` reaches below itself: 0 for a scalar or an empty container.
fn nesting(v: &Value) -> usize {
    let below = |x: &Value| nesting(x).saturating_add(1);
    match v {
        Value::Array(a) => a.iter().map(below).max().unwrap_or(0),
        Value::Object(m) => m.values().map(below).max().unwrap_or(0),
        _ => 0,
    }
}

/// The template parameters from `--params-file` and `--param`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Params {
    entries: BTreeMap<String, ParamEntry>,
}

impl Params {
    /// Add or replace a parameter (an explicit `--param` overrides the file on the same key).
    pub(crate) fn insert(&mut self, name: String, value: Value) {
        let entry = ParamEntry { json_len: value_len(&value), nesting: nesting(&value), value };
        self.entries.insert(name, entry);
    }

    fn get(&self, name: &str) -> Option<&Value> {
        self.entries.get(name).map(|e| &e.value)
    }

    fn entry(&self, name: &str) -> Option<&ParamEntry> {
        self.entries.get(name)
    }
}

/// Read a `--params-file`: a bounded UTF-8/UTF-16-BOM JSON object whose keys are valid parameter
/// names.
pub(crate) fn load_params_file(path: &Path) -> Result<Params, LoadError> {
    let bytes = cadcraft_engine::capped_read::read_capped(path, MAX_PARAMS_FILE_BYTES).map_err(LoadError::Read)?;
    let value: Value = {
        let text = decode_text(&bytes).map_err(|e| LoadError::Content(e.to_string()))?;
        serde_json::from_str(&text).map_err(|e| LoadError::Content(format!("invalid JSON: {e}")))?
    };
    drop(bytes);
    let Value::Object(map) = value else {
        return Err(LoadError::Content("expected a JSON object of parameter values".into()));
    };
    let mut params = Params::default();
    for (name, value) in map {
        if !expr::valid_name(&name) {
            return Err(LoadError::Content(invalid_name_message(&name)));
        }
        params.insert(name, value);
    }
    Ok(params)
}

fn invalid_name_message(name: &str) -> String {
    format!("invalid parameter name `{name}`: expected a letter or _ followed by letters, digits or _, at most 64 characters, and not `pi`")
}

/// What an entry's `as` or `append_to` key asks to remember from its command result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BindingSpec {
    /// `as`: store the last handle the command returned.
    Single(String),
    /// `append_to`: append every handle the command returned to a handle group.
    Append(String),
}

/// A resolved entry value that remembers where it came from. Template placeholders written
/// directly in the file are [`Last`](Self::Last) / [`Ref`](Self::Ref) and are filled at run time;
/// every value substituted from `--param` / `--params-file` is a [`Literal`](Self::Literal) and is
/// never re-interpreted as template syntax, at any depth.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ResolvedValue {
    Literal(Value),
    Last,
    Ref(String),
    Array(Vec<ResolvedValue>),
    Object(BTreeMap<String, ResolvedValue>),
}

/// One statically validated and template-resolved `--commands` entry.
#[derive(Clone, Debug)]
pub(crate) struct FileCmd {
    pub(crate) index: usize,
    pub(crate) id: String,
    pub(crate) params: ResolvedValue,
    pub(crate) binding: Option<BindingSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindingKind {
    Single,
    Group,
}

/// A byte budget of [`MAX_RESOLVED_BYTES`]. Static resolution, run-time materialization and handle
/// bindings each count against their own.
#[derive(Default)]
pub(crate) struct Budget {
    used: usize,
}

impl Budget {
    /// Charge `bytes` against [`MAX_RESOLVED_BYTES`] before the caller allocates the value.
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), BudgetExceeded> {
        self.used = self.used.saturating_add(bytes);
        if self.used > MAX_RESOLVED_BYTES { Err(BudgetExceeded) } else { Ok(()) }
    }
}

fn entry_content(index: usize, message: impl Into<String>) -> LoadError {
    LoadError::Content(format!("entry [{index}]: {}", message.into()))
}

/// Read and statically validate a `--commands` file, resolving every template value against
/// `params` and checking binding names and `{ref:name}` order. No drawing or engine command is
/// touched here: any error is a usage error (exit 2) reported before side effects.
pub(crate) fn load_commands(path: &Path, params: &Params) -> Result<Vec<FileCmd>, LoadError> {
    let bytes = cadcraft_engine::capped_read::read_capped(path, MAX_COMMANDS_FILE_BYTES).map_err(LoadError::Read)?;
    let value: Value = {
        let text = decode_text(&bytes).map_err(|e| LoadError::Content(e.to_string()))?;
        serde_json::from_str(&text).map_err(|e| LoadError::Content(format!("invalid JSON: {e}")))?
    };
    drop(bytes);
    let Value::Array(entries) = value else {
        return Err(LoadError::Content("expected a JSON array of {\"command\": string, \"params\": object} entries".into()));
    };
    let mut out = Vec::with_capacity(entries.len());
    let mut defined: BTreeMap<String, BindingKind> = BTreeMap::new();
    let mut budget = Budget::default();
    for (i, entry) in entries.into_iter().enumerate() {
        let Value::Object(mut obj) = entry else {
            return Err(entry_content(i, "expected a JSON object"));
        };
        for key in obj.keys() {
            if !matches!(key.as_str(), "command" | "params" | "as" | "append_to") {
                return Err(entry_content(i, format!("unknown key `{key}` (allowed keys: command, params, as, append_to)")));
            }
        }
        let Some(Value::String(raw)) = obj.remove("command") else {
            return Err(entry_content(i, "`command` must be a non-empty string"));
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(entry_content(i, "`command` must be a non-empty string"));
        }
        let id = if trimmed.len() == raw.len() { raw } else { trimmed.to_string() };
        let params_value = match obj.remove("params") {
            None => Value::Object(Map::new()),
            Some(v @ Value::Object(_)) => v,
            Some(_) => return Err(entry_content(i, "`params` must be a JSON object")),
        };
        let as_name = match obj.remove("as") {
            None => None,
            Some(Value::String(s)) => Some(s),
            Some(_) => return Err(entry_content(i, "`as` must be a binding name string")),
        };
        let append_name = match obj.remove("append_to") {
            None => None,
            Some(Value::String(s)) => Some(s),
            Some(_) => return Err(entry_content(i, "`append_to` must be a binding name string")),
        };
        if as_name.is_some() && append_name.is_some() {
            return Err(entry_content(i, "`as` and `append_to` cannot be used together"));
        }
        let binding = if let Some(name) = as_name {
            check_binding_name(i, &name)?;
            if defined.contains_key(&name) {
                return Err(entry_content(i, format!("binding `{name}` is already defined")));
            }
            Some(BindingSpec::Single(name))
        } else if let Some(name) = append_name {
            check_binding_name(i, &name)?;
            if matches!(defined.get(&name), Some(BindingKind::Single)) {
                return Err(entry_content(i, format!("binding `{name}` is already defined by `as`")));
            }
            Some(BindingSpec::Append(name))
        } else {
            None
        };
        let resolved = resolve_value(&params_value, params, &defined, &mut budget, 0).map_err(|e| entry_content(i, e.to_string()))?;
        if let Some(spec) = &binding {
            match spec {
                BindingSpec::Single(name) => {
                    defined.insert(name.clone(), BindingKind::Single);
                }
                BindingSpec::Append(name) => {
                    defined.entry(name.clone()).or_insert(BindingKind::Group);
                }
            }
        }
        out.push(FileCmd { index: i, id, params: resolved, binding });
    }
    Ok(out)
}

fn check_binding_name(index: usize, name: &str) -> Result<(), LoadError> {
    if expr::valid_name(name) {
        Ok(())
    } else {
        Err(entry_content(
            index,
            format!("invalid binding name `{name}`: expected a letter or _ followed by letters, digits or _, at most 64 characters, and not `pi`"),
        ))
    }
}

fn template_inner(t: &str) -> Option<&str> {
    let inner = t.strip_prefix("{{")?.strip_suffix("}}")?;
    (!inner.contains("}}")).then_some(inner)
}

/// A whole-string `{ref:name}` placeholder.
pub(crate) fn ref_name(t: &str) -> Option<&str> {
    t.strip_prefix("{ref:")?.strip_suffix('}')
}

fn resolve_value(
    v: &Value,
    params: &Params,
    defined: &BTreeMap<String, BindingKind>,
    budget: &mut Budget,
    depth: usize,
) -> Result<ResolvedValue, ResolveError> {
    if depth > MAX_JSON_DEPTH {
        return Err(ResolveError::TooDeep);
    }
    match v {
        Value::Null | Value::Bool(_) | Value::Number(_) => {
            budget.charge(value_len(v))?;
            Ok(ResolvedValue::Literal(v.clone()))
        }
        Value::String(t) => resolve_string(t, params, defined, budget, depth),
        Value::Array(a) => {
            budget.charge(2usize.saturating_add(a.len().saturating_sub(1)))?;
            let mut out = Vec::with_capacity(a.len());
            for x in a {
                out.push(resolve_value(x, params, defined, budget, depth + 1)?);
            }
            Ok(ResolvedValue::Array(out))
        }
        Value::Object(m) => {
            budget.charge(2usize.saturating_add(m.len().saturating_sub(1)))?;
            let mut out = BTreeMap::new();
            for (k, x) in m {
                budget.charge(string_len(k).saturating_add(1))?;
                out.insert(k.clone(), resolve_value(x, params, defined, budget, depth + 1)?);
            }
            Ok(ResolvedValue::Object(out))
        }
    }
}

fn resolve_string(
    t: &str,
    params: &Params,
    defined: &BTreeMap<String, BindingKind>,
    budget: &mut Budget,
    depth: usize,
) -> Result<ResolvedValue, ResolveError> {
    if let Some(inner) = template_inner(t) {
        let trimmed = inner.trim();
        if expr::valid_name(trimmed)
            && let Some(p) = params.entry(trimmed)
        {
            if depth.saturating_add(p.nesting) > MAX_JSON_DEPTH {
                return Err(ResolveError::TooDeep);
            }
            budget.charge(p.json_len)?;
            // A parameter value is data, never template syntax: keep the whole value literal so
            // fill_refs cannot expand `{last}` / `{ref:name}` text supplied through --param.
            return Ok(ResolvedValue::Literal(p.value.clone()));
        }
        return eval_expression(t, inner, params, budget).map(ResolvedValue::Literal);
    }
    if let Some(name) = ref_name(t) {
        if !expr::valid_name(name) {
            return Err(ResolveError::InvalidRefName { name: name.to_string() });
        }
        if !defined.contains_key(name) {
            return Err(ResolveError::UnknownRef { name: name.to_string() });
        }
        budget.charge(string_len(t))?;
        return Ok(ResolvedValue::Ref(name.to_string()));
    }
    if t == LAST_HANDLE {
        budget.charge(string_len(t))?;
        return Ok(ResolvedValue::Last);
    }
    if t.starts_with("{ref:") {
        return Err(ResolveError::MalformedRef);
    }
    budget.charge(string_len(t))?;
    Ok(ResolvedValue::Literal(Value::String(t.to_string())))
}

fn shown_expr(t: &str) -> String {
    const MAX_SHOWN: usize = 120;
    if t.chars().count() <= MAX_SHOWN {
        format!("`{t}`")
    } else {
        let prefix: String = t.chars().take(MAX_SHOWN).collect();
        format!("`{prefix}…`")
    }
}

fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// A finite expression result as a JSON number: an integral value in `i64` becomes an integer
/// number and one in `[2^63, 2^64)` becomes an unsigned integer number, so commands that read
/// counts and indices with `as_u64` accept both.
fn number_value(v: f64) -> Option<serde_json::Number> {
    if !v.is_finite() {
        return None;
    }
    const I64_MIN_F: f64 = -9_223_372_036_854_775_808.0;
    const I64_LIMIT_F: f64 = 9_223_372_036_854_775_808.0;
    const U64_LIMIT_F: f64 = 18_446_744_073_709_551_616.0;
    if v.fract() == 0.0 {
        if (I64_MIN_F..I64_LIMIT_F).contains(&v) {
            return Some(serde_json::Number::from(v as i64));
        }
        if (I64_LIMIT_F..U64_LIMIT_F).contains(&v) {
            return Some(serde_json::Number::from(v as u64));
        }
    }
    serde_json::Number::from_f64(v)
}

fn eval_expression(t: &str, inner: &str, params: &Params, budget: &mut Budget) -> Result<Value, ResolveError> {
    let shown = shown_expr(t);
    let parsed = expr::parse(inner).map_err(|source| ResolveError::Expression { shown: shown.clone(), source })?;
    let mut names = Vec::new();
    expr::names(&parsed, &mut names);
    for name in &names {
        match params.get(name) {
            None => return Err(ResolveError::UnknownVariable { shown: shown.clone(), name: name.clone() }),
            Some(Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => {}
            Some(v) => {
                return Err(ResolveError::NonNumeric { shown: shown.clone(), name: name.clone(), kind: json_type(v) });
            }
        }
    }
    let value = expr::eval_with(&parsed, &mut |name| match params.get(name) {
        Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite()).ok_or(ExprError::NotFinite),
        _ => Err(ExprError::Unknown(name.to_string())),
    })
    .map_err(|source| ResolveError::Expression { shown: shown.clone(), source })?;
    let number = number_value(value).ok_or(ResolveError::NonFinite { shown })?;
    let value = Value::Number(number);
    budget.charge(value_len(&value))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cadcraft-cli-template-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn load(name: &str, entries: &Value, params: &Params) -> Result<Vec<FileCmd>, LoadError> {
        let dir = scratch_dir("load");
        let path = dir.join(name);
        std::fs::write(&path, serde_json::to_vec(entries).unwrap()).unwrap();
        let result = load_commands(&path, params);
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    fn message(e: LoadError) -> String {
        match e {
            LoadError::Content(m) => m,
            LoadError::Read(source) => source.to_string(),
        }
    }

    fn fail(name: &str, entries: &Value, params: &Params) -> String {
        message(load(name, entries, params).expect_err("must fail"))
    }

    /// The JSON shape of a resolved value, with direct placeholders rendered back to their
    /// original template strings. Provenance is asserted separately where it matters.
    fn literal(v: &ResolvedValue) -> Value {
        match v {
            ResolvedValue::Literal(v) => v.clone(),
            ResolvedValue::Last => json!("{last}"),
            ResolvedValue::Ref(name) => json!(format!("{{ref:{name}}}")),
            ResolvedValue::Array(a) => Value::Array(a.iter().map(literal).collect()),
            ResolvedValue::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), literal(v))).collect()),
        }
    }

    #[test]
    fn param_values_parse_json_or_fall_back_to_text() {
        assert_eq!(parse_param("width=120").unwrap(), Param { name: "width".into(), value: json!(120) });
        assert_eq!(parse_param("flag=true").unwrap().value, json!(true));
        assert_eq!(parse_param("name=Gate").unwrap().value, json!("Gate"));
        assert_eq!(parse_param(r#"name="Gate""#).unwrap().value, json!("Gate"));
        assert_eq!(parse_param("xs=[1,2]").unwrap().value, json!([1, 2]));
        assert_eq!(parse_param("meta={\"a\":1}").unwrap().value, json!({"a": 1}));
        assert_eq!(parse_param("zero=null").unwrap().value, Value::Null);
        assert_eq!(parse_param("x=a=b").unwrap().value, json!("a=b"));
        assert_eq!(parse_param("x=").unwrap().value, json!(""));
        assert_eq!(parse_param("x=NaN").unwrap().value, json!("NaN"));
        assert_eq!(parse_param("pi=3").unwrap_err(), ParamError::Name("pi".into()));
        for bad in ["PI=3", "1x=2", "a-b=2", "=1"] {
            assert!(matches!(parse_param(bad), Err(ParamError::Name(_))), "{bad}");
        }
        for bad in ["x", ""] {
            assert!(matches!(parse_param(bad), Err(ParamError::Format(_))), "{bad}");
        }
    }

    #[test]
    fn params_file_accepts_utf8_bom_and_utf16_bom() {
        let dir = scratch_dir("params-bom");
        let json = r#"{"width":120,"label":"gate"}"#;
        let utf8: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(json.bytes()).collect();
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(json.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(json.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        for (name, bytes) in [("u8.json", utf8), ("le.json", le), ("be.json", be)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let p = load_params_file(&path).unwrap();
            assert_eq!(p.get("width"), Some(&json!(120)), "{name}");
            assert_eq!(p.get("label"), Some(&json!("gate")), "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn params_file_rejects_non_objects_reserved_names_and_bad_content() {
        let dir = scratch_dir("params-bad");
        let check = |name: &str, body: &[u8], needle: &str| {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            let Err(LoadError::Content(msg)) = load_params_file(&path) else {
                panic!("{name} should be a content error");
            };
            assert!(msg.contains(needle), "{name}: {msg}");
            assert!(!msg.contains("panicked"), "{name}: {msg}");
        };
        check("array.json", b"[]", "JSON object");
        check("bad.json", b"{", "invalid JSON");
        check("name.json", br#"{"pi":1}"#, "pi");
        check("badname.json", br#"{"a-b":1}"#, "invalid parameter name");
        let missing = dir.join("missing.json");
        assert!(matches!(load_params_file(&missing), Err(LoadError::Read(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typed_variables_replace_only_a_sole_placeholder() {
        let mut p = Params::default();
        p.insert("width".into(), json!(120));
        p.insert("flag".into(), json!(true));
        p.insert("label".into(), json!("Gate"));
        p.insert("xs".into(), json!([1, 2]));
        p.insert("cfg".into(), json!({"k": "v"}));
        let entries = json!([
            {"command":"line","params":{"a":"{{width}}","b":"{{flag}}","c":"{{label}}","d":"{{xs}}","e":"{{cfg}}"}},
            {"command":"text","params":{"at":[0,0],"text":"x {{width}} y","z":"{{width}} and {{flag}}","inner":"{{width"}}
        ]);
        let cmds = load("typed.json", &entries, &p).unwrap();
        assert_eq!(literal(&cmds[0].params), json!({"a":120,"b":true,"c":"Gate","d":[1,2],"e":{"k":"v"}}));
        assert_eq!(literal(&cmds[1].params), json!({"at":[0,0],"text":"x {{width}} y","z":"{{width}} and {{flag}}","inner":"{{width"}));
    }

    #[test]
    fn parameter_values_stay_literal_at_any_depth() {
        let mut p = Params::default();
        p.insert("label".into(), json!("{last}"));
        p.insert("ref_label".into(), json!("{ref:axes}"));
        p.insert("nested".into(), json!(["{last}", {"k": "{ref:axes}"}]));
        let entries = json!([
            {"command":"line","as":"axes"},
            {"command":"line","params":{
                "from_param":"{{label}}",
                "from_ref_param":"{{ref_label}}",
                "from_nested":"{{nested}}",
                "direct_last":"{last}",
                "direct_ref":"{ref:axes}"
            }}
        ]);
        let cmds = load("provenance.json", &entries, &p).unwrap();
        let ResolvedValue::Object(map) = &cmds[1].params else { panic!("params must resolve to an object") };
        assert_eq!(map.get("from_param"), Some(&ResolvedValue::Literal(json!("{last}"))));
        assert_eq!(map.get("from_ref_param"), Some(&ResolvedValue::Literal(json!("{ref:axes}"))));
        assert_eq!(map.get("from_nested"), Some(&ResolvedValue::Literal(json!(["{last}", {"k": "{ref:axes}"}]))));
        assert_eq!(map.get("direct_last"), Some(&ResolvedValue::Last));
        assert_eq!(map.get("direct_ref"), Some(&ResolvedValue::Ref("axes".into())));
    }

    #[test]
    fn substituted_parameter_nesting_counts_against_the_depth_limit() {
        let nested = |levels: usize| (0..levels).fold(json!(1), |v, _| json!([v]));
        let entries = json!([{"command":"line","params":{"x":"{{deep}}"}}]);
        // `x` is already one level below `params`.
        let mut p = Params::default();
        p.insert("deep".into(), nested(MAX_JSON_DEPTH - 1));
        assert!(load("depth-at.json", &entries, &p).is_ok());
        p.insert("deep".into(), nested(MAX_JSON_DEPTH));
        let msg = fail("depth-over.json", &entries, &p);
        assert!(msg.contains("[0]") && msg.contains("deeply"), "{msg}");
    }

    #[test]
    fn expressions_are_bounded_pure_arithmetic() {
        let mut p = Params::default();
        p.insert("bay_width".into(), json!(200));
        p.insert("post".into(), json!(12));
        p.insert("cols".into(), json!(4));
        let entries = json!([
            {"command":"line","params":{"v":[
                "{{bay_width - 2 * post}}",
                "{{(bay_width - 2 * post) / cols}}",
                "{{-2 * 3 + 1e1}}",
                "{{pi}}",
                "{{2 * pi}}",
                "{{9223372036854775808}}",
                "{{9223372036854775808 + 2048}}"
            ]}}
        ]);
        let cmds = load("expr.json", &entries, &p).unwrap();
        let flat = literal(&cmds[0].params);
        let v = flat["v"].as_array().unwrap();
        assert_eq!(v[0], json!(176));
        assert_eq!(v[1], json!(44));
        assert_eq!(v[2], json!(4));
        assert!((v[3].as_f64().unwrap() - std::f64::consts::PI).abs() < 1e-12);
        assert!((v[4].as_f64().unwrap() - 2.0 * std::f64::consts::PI).abs() < 1e-12);
        assert!(v[0].as_u64().is_some(), "integral results suit integer parameters");
        assert_eq!(v[5].as_u64(), Some(9_223_372_036_854_775_808));
        assert_eq!(v[5].as_i64(), None, "values in [2^63, 2^64) are unsigned JSON integers");
        assert_eq!(v[6].as_u64(), Some(9_223_372_036_854_777_856));
    }

    #[test]
    fn integral_numbers_cover_negative_i64_and_unsigned_64_bit_range() {
        assert_eq!(number_value(9_223_372_036_854_775_808.0).and_then(|n| n.as_u64()), Some(9_223_372_036_854_775_808));
        assert_eq!(number_value(-9_223_372_036_854_775_808.0).and_then(|n| n.as_i64()), Some(i64::MIN));
        assert_eq!(number_value(1.0).and_then(|n| n.as_i64()), Some(1));
        assert!(number_value(2.5).is_some());
        assert_eq!(number_value(f64::INFINITY), None);
    }

    #[test]
    fn bad_expressions_fail_closed_naming_entry_variable_and_expression() {
        let mut p = Params::default();
        p.insert("width".into(), json!(10));
        p.insert("label".into(), json!("gate"));
        let entries = |expr: &str| json!([{"command":"line","params":{"x":expr}}]);
        let missing = fail("missing.json", &entries("{{width + missing}}"), &p);
        assert!(missing.contains("[0]") && missing.contains("missing") && missing.contains("width + missing"), "{missing}");
        let nonnum = fail("nonnum.json", &entries("{{label * 2}}"), &p);
        assert!(nonnum.contains("[0]") && nonnum.contains("label") && nonnum.contains("number"), "{nonnum}");
        for (name, expr, needle) in [
            ("div0.json", "{{width / 0}}", "division by zero"),
            ("syntax.json", "{{1 +}}", "syntax"),
            ("missingparen.json", "{{(width}}", "syntax"),
            ("nonfinite.json", "{{1e308 * 1e308}}", "finite"),
            ("long.json", &format!("{{{{{}1}}}}", "1+".repeat(600)), "too long"),
            ("deep.json", &format!("{{{{{}1{}}}}}", "(".repeat(70), ")".repeat(70)), "deeply"),
        ] {
            let msg = fail(name, &entries(expr), &p);
            assert!(msg.contains("[0]") && msg.contains(needle), "{name}: {msg}");
        }
    }

    #[test]
    fn rejected_entry_keys_and_malformed_entries_name_the_index() {
        let p = Params::default();
        let cases = [
            (json!([{"command":"line","bogus":1}]), "unknown key"),
            (json!([{"command":"  "}]), "command"),
            (json!([{"command":"line","params":[]}]), "params"),
            (json!([{"command":"line","as":3}]), "as"),
            (json!([{"command":"line","append_to":null}]), "append_to"),
            (json!([{"command":"line","as":"a","append_to":"b"}]), "cannot be used together"),
            (json!([{"command":"line","as":""}]), "binding name"),
            (json!([{"command":"line","as":"a-b"}]), "binding name"),
            (json!([{"command":"line","as":"pi"}]), "pi"),
            (json!([42]), "JSON object"),
        ];
        for (i, (entries, needle)) in cases.into_iter().enumerate() {
            let msg = fail(&format!("entry-{i}.json"), &entries, &p);
            assert!(msg.contains("[0]") && msg.contains(needle), "{i}: {msg}");
        }
        let missing_cmd = fail("cmd.json", &json!([{"params":{}}]), &p);
        assert!(missing_cmd.contains("[0]") && missing_cmd.contains("command"), "{missing_cmd}");
        let wrong_root = fail("root.json", &json!({}), &p);
        assert!(wrong_root.contains("JSON array"), "{wrong_root}");
    }

    #[test]
    fn bindings_validate_names_order_and_conflicts() {
        let p = Params::default();
        let ok = json!([
            {"command":"line","as":"post"},
            {"command":"line","append_to":"balusters"},
            {"command":"line","append_to":"balusters"},
            {"command":"line","params":{"handles":["{ref:post}","{ref:balusters}"]}},
            {"command":"line","as":"other"}
        ]);
        let cmds = load("ok.json", &ok, &p).unwrap();
        assert_eq!(cmds[0].binding, Some(BindingSpec::Single("post".into())));
        assert_eq!(cmds[1].binding, Some(BindingSpec::Append("balusters".into())));
        assert_eq!(literal(&cmds[3].params), json!({"handles":["{ref:post}","{ref:balusters}"]}));

        let cases = [
            (json!([{"command":"line","params":{"x":"{ref:unknown}"}}]), "unknown binding"),
            (
                json!([
                    {"command":"line","params":{"x":"{ref:post}"}},
                    {"command":"line","as":"post"}
                ]),
                "unknown binding",
            ),
            (
                json!([
                    {"command":"line","as":"post","params":{"x":"{ref:post}"}}
                ]),
                "unknown binding",
            ),
            (
                json!([
                    {"command":"line","as":"post"},
                    {"command":"line","as":"post"}
                ]),
                "already defined",
            ),
            (
                json!([
                    {"command":"line","append_to":"g"},
                    {"command":"line","as":"g"}
                ]),
                "already defined",
            ),
            (
                json!([
                    {"command":"line","as":"g"},
                    {"command":"line","append_to":"g"}
                ]),
                "already defined by `as`",
            ),
            (json!([{"command":"line","params":{"x":"{ref:}"}}]), "invalid binding name"),
            (json!([{"command":"line","params":{"x":"{ref:a-b}"}}]), "invalid binding name"),
            (json!([{"command":"line","params":{"x":"{ref:post"}}]), "malformed"),
        ];
        for (i, (entries, needle)) in cases.into_iter().enumerate() {
            let msg = fail(&format!("bind-{i}.json"), &entries, &p);
            assert!(msg.contains("[") && msg.contains(needle), "{i}: {msg}");
        }
    }

    #[test]
    fn resolved_output_has_a_byte_budget() {
        let dir = scratch_dir("budget");
        let big = "x".repeat((MAX_RESOLVED_BYTES / 4) + 16);
        let mut p = Params::default();
        p.insert("big".into(), json!(big));
        let entries: Vec<Value> = (0..4).map(|_| json!({"command":"line","params":{"x":"{{big}}"}})).collect();
        let path = dir.join("commands.json");
        std::fs::write(&path, serde_json::to_vec(&json!(entries)).unwrap()).unwrap();
        let Err(LoadError::Content(msg)) = load_commands(&path, &p) else {
            panic!("over-budget commands must fail");
        };
        assert!(msg.contains(&MAX_RESOLVED_BYTES.to_string()), "{msg}");
        // Exactly one reference stays within the limit.
        let one = dir.join("one.json");
        std::fs::write(&one, serde_json::to_vec(&json!([{"command":"line","params":{"x":"{{big}}"}}])).unwrap()).unwrap();
        assert!(load_commands(&one, &p).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
