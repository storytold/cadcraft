//! Bake the contributor credits and validate the shared Chinese overlay at build time.
//!
//! - contributors/contributors.json: commit stats per GitHub username, with a mark for whose people.toml
//!   entry is verified.
//! - contributors/people.toml: the names people chose for themselves. A name is used only when the
//!   JSON says the entry was verified (`people_entry`).
//!
//! A missing or malformed file gives empty tables (or no names) and a warning.

use std::fmt::Write as _;

use serde_json::Value;

const SHARED_ZH: &str = "src/i18n/zh_shared.tsv";
const SHARED_ZH_KEY: &str = "Construction Geometry";

fn main() {
    verify_shared_zh();
    windows_gnu_manifest();
    // Cargo runs build scripts from the package root, so this relative path is this checkout's
    // contributors folder even when a shared target directory reuses the compiled build script.
    let dir = std::path::Path::new("../../contributors");
    let json = read(&dir.join("contributors.json"), "the About window shows no contributors", |t| {
        serde_json::from_str::<Value>(t).map_err(|e| e.to_string())
    })
    .unwrap_or(Value::Null);
    let people = read(&dir.join("people.toml"), "contributors are shown by username only", |t| t.parse::<toml::Table>().map_err(|e| e.to_string()))
        .unwrap_or_default();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("credits.rs");
    if let Err(e) = std::fs::write(&out, generate(&json, &people)) {
        println!("cargo::warning=writing {}: {e}", out.display());
    }
}

/// Gives this crate's test programs the manifest `cadcraft.exe` gets in a Windows GNU build
/// (apps/cadcraft/build.rs says why): they link the same Windows libraries and don't start without it.
fn windows_gnu_manifest() {
    println!("cargo::rerun-if-changed=../../packaging/windows/common-controls.manifest");
    let is = |key: &str, value: &str| std::env::var(key).as_deref() == Ok(value);
    if !(is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "gnu")) {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_manifest(include_str!("../../packaging/windows/common-controls.manifest"));
    if let Err(e) = res.compile() {
        println!("cargo::warning=the test programs were built without a Windows manifest and won't start: {e}");
    }
}

// Local/offline builds use the checked-in projection. Hosted and release builds with
// craft-i18n.rev also check it against their canonical craft-i18n checkout.
fn verify_shared_zh() {
    println!("cargo::rerun-if-env-changed=CRAFT_I18N_DIR");
    println!("cargo::rerun-if-env-changed=CRAFT_I18N_REQUIRED");
    println!("cargo::rerun-if-changed={SHARED_ZH}");
    let result = projected_row(include_str!("src/i18n/zh_shared.tsv")).and_then(verify_checkout);
    if let Err(e) = result {
        println!("cargo::error=shared Simplified Chinese catalog: {e}");
    }
}

fn projected_row(projection: &str) -> Result<&str, String> {
    let mut rows = projection.lines().filter(|line| !line.is_empty() && !line.starts_with('#'));
    let Some(row) = rows.next() else {
        return Err(format!("missing projected key {SHARED_ZH_KEY:?}"));
    };
    let valid = row
        .strip_prefix('\t')
        .and_then(|rest| rest.split_once('\t'))
        .is_some_and(|(key, value)| key == SHARED_ZH_KEY && !value.trim().is_empty() && !value.contains(['\t', '\\', '\r']));
    if rows.next().is_some() || !valid {
        return Err(format!("expected exactly one ordinary literal row for {SHARED_ZH_KEY:?}"));
    }
    Ok(row)
}

fn verify_checkout(projected: &str) -> Result<(), String> {
    let required = std::env::var("CRAFT_I18N_REQUIRED").is_ok_and(|v| v.trim() == "1");
    let Some(dir) = std::env::var_os("CRAFT_I18N_DIR").filter(|dir| !dir.is_empty()) else {
        return if required { Err("CRAFT_I18N_REQUIRED=1 but CRAFT_I18N_DIR is unset".to_string()) } else { Ok(()) };
    };
    let dir = std::path::PathBuf::from(dir);
    if !dir.is_absolute() {
        return Err("CRAFT_I18N_DIR must be an absolute path".to_string());
    }
    let catalog = dir.join("locales/zh-hans/cadcraft.tsv");
    println!("cargo::rerun-if-changed={}", catalog.display());
    let source = std::fs::read_to_string(&catalog).map_err(|e| format!("reading {}: {e}", catalog.display()))?;
    let mut rows = source.lines().filter(|row| row.strip_prefix('\t').is_some_and(|rest| rest.split('\t').next() == Some(SHARED_ZH_KEY)));
    if rows.next() != Some(projected) || rows.next().is_some() {
        return Err(format!("projected key {SHARED_ZH_KEY:?} is missing, duplicated or differs from the checked-out source"));
    }
    Ok(())
}

fn read<T>(path: &std::path::Path, fallback: &str, parse: impl Fn(&str) -> Result<T, String>) -> Option<T> {
    println!("cargo::rerun-if-changed={}", path.display());
    let r = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| parse(&t));
    if let Err(e) = &r {
        println!("cargo::warning={}: {e}; {fallback}", path.display());
    }
    r.ok()
}

/// A non-empty string field of someone's people.toml entry, as a Rust `Option<&str>` literal.
fn name(v: Option<&str>) -> String {
    match v.map(str::trim).filter(|s| !s.is_empty()) {
        Some(x) => format!("Some({x:?})"),
        None => "None".into(),
    }
}

fn s(v: &Value, k: &str) -> String {
    format!("{:?}", v.get(k).and_then(Value::as_str).unwrap_or(""))
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn rows(json: &Value, k: &str) -> Vec<Value> {
    json.get(k).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn generate(json: &Value, people: &toml::Table) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "pub static TOTAL_COMMITS: u64 = {};", n(json, "commits"));
    let _ = writeln!(o, "pub static CONTRIBUTORS: &[Contributor] = &[");
    for c in rows(json, "contributors") {
        let login = c.get("login").and_then(Value::as_str).unwrap_or("");
        if login.is_empty() {
            continue;
        }
        // Names only from a verified, self-chosen people.toml entry.
        let entry = people.get("people").and_then(|p| p.get(login)).filter(|_| c.get("people_entry").and_then(Value::as_bool) == Some(true));
        let field = |k: &str| entry.and_then(|e| e.get(k)).and_then(toml::Value::as_str);
        let synced = entry.and_then(|e| e.get("sync_github_name")).and_then(toml::Value::as_bool) == Some(true);
        let display = field("display_name")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| if synced { c.get("github_name").and_then(Value::as_str) } else { None });
        let _ = writeln!(
            o,
            "    Contributor {{ login: {login:?}, display_name: {}, real_name: {}, prs: {}, commits: {}, lines_added: {}, lines_deleted: {}, binary_added: {}, binary_deleted: {}, first_commit: {}, last_commit: {} }},",
            name(display),
            name(field("real_name")),
            n(&c, "prs"),
            n(&c, "commits"),
            n(&c, "lines_added"),
            n(&c, "lines_deleted"),
            n(&c, "binary_added"),
            n(&c, "binary_deleted"),
            s(&c, "first_commit"),
            s(&c, "last_commit"),
        );
    }
    let _ = writeln!(o, "];");
    let _ = writeln!(o, "pub static MODELS: &[Model] = &[");
    for m in rows(json, "models") {
        let _ = writeln!(
            o,
            "    Model {{ company: {}, model: {}, version: {}, commits: {}, lines_added: {}, lines_deleted: {} }},",
            s(&m, "company"),
            s(&m, "model"),
            s(&m, "version"),
            n(&m, "commits"),
            n(&m, "lines_added"),
            n(&m, "lines_deleted"),
        );
    }
    let _ = writeln!(o, "];");
    o
}
