//! `cargo xtask licences`: every dependency's licence expression must have an option whose every
//! licence is on the `[licenses] allow` list in deny.toml (#1935), and the licence chosen from each
//! `OR` is printed.
//!
//! craft-contrib's standards/licences.md allows an expression "when every identifier in it is on
//! this list". An `OR` offers a choice of licences, so this step reads that rule within the option
//! chosen (storytold/craft-contrib#83 asks the standard to say so): `A OR B` passes when every
//! identifier of `A`, or every identifier of `B`, is allowed, and the first such option in the
//! expression's order is the one elected and printed. Within that option, every licence joined by
//! `AND` and every `WITH` exception must be on the list. It reads every package `cargo metadata`
//! resolves (all targets; normal, build and dev dependencies) and parses its SPDX expression (`AND`,
//! `OR`, `WITH`, parentheses, the deprecated `/` for `OR`, `+`, `LicenseRef-*`); an expression that
//! can't be read fails. `MPL-2.0` follows its section of the standard: it is allowed only for a
//! third-party crate used unmodified: crates.io or an explicitly verified upstream mirror. The step also records
//! which option of each `OR` was taken, in the allowlist's spelling.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use serde_json::Value;

/// Source of crates.io packages in `cargo metadata` (the sparse index reports the same string).
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// Deepest parenthesis nesting the parser follows (real expressions use one or two levels).
const MAX_DEPTH: usize = 32;

/// A package from the resolved graph.
#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// The `license` field: an SPDX expression, or `None` when only `license-file` is set.
    pub license: Option<String>,
    /// `None` for workspace members and path dependencies.
    pub source: Option<String>,
}

/// One licence of an expression: an identifier (`+` kept) and its `WITH` exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub id: String,
    pub exception: Option<String>,
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.exception {
            Some(e) => write!(f, "{} WITH {e}", self.id),
            None => f.write_str(&self.id),
        }
    }
}

/// A parsed SPDX expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Licence(Term),
    /// Every part applies.
    And(Vec<Expr>),
    /// One option is chosen.
    Or(Vec<Expr>),
}

impl Expr {
    fn has_or(&self) -> bool {
        match self {
            Expr::Licence(_) => false,
            Expr::And(parts) => parts.iter().any(Expr::has_or),
            Expr::Or(_) => true,
        }
    }
}

/// The licence elected for a package whose expression has an `OR`: what a NOTICE or attribution
/// step names for it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Election {
    pub name: String,
    pub version: String,
    /// The package's whole licence expression, as `cargo metadata` gives it.
    pub declared: String,
    /// The licences of the elected option as the allowlist spells them, joined by ` AND `.
    pub chosen: String,
}

/// The result over every package: the problems (each fails the step) and the elections.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub errors: Vec<String>,
    pub elections: Vec<Election>,
}

/// Why one licence of an option can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    /// The licence (with its `WITH` exception) is not on the allowlist.
    Unlisted(String),
    /// `MPL-2.0` from a source other than crates.io or a verified unmodified mirror
    /// (`unmodified_mpl_source`).
    MplSource,
}

pub fn run(root: &Path) -> Result<(), String> {
    let path = root.join("deny.toml");
    let toml = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let allow = allow_list(&toml)?;
    let out = crate::cargo().args(["metadata", "--format-version", "1", "--locked"]).output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    let meta: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))?;
    let packages = from_metadata(&meta)?;
    let r = check_graph(&packages, &allow, UNMODIFIED_MPL_MIRRORS);
    println!("Licences (standards/licences.md; allowlist from deny.toml [licenses] allow)\n");
    if !r.elections.is_empty() {
        println!("Elected from each `OR` (the first option, in the expression's order, whose every licence is allowed):");
        for e in &r.elections {
            println!("  {} {}: {} (declared `{}`)", e.name, e.version, e.chosen, e.declared);
        }
        println!();
    }
    if r.errors.is_empty() {
        println!(
            "OK: {} packages; every licence expression has an option whose every licence is allowed ({} elected from an `OR`).",
            packages.len(),
            r.elections.len()
        );
        return Ok(());
    }
    println!("{} problem(s):", r.errors.len());
    for e in &r.errors {
        println!("  - {e}");
    }
    Err(format!("{} licence problem(s) in {} packages", r.errors.len(), packages.len()))
}

/// The packages of `cargo metadata` output (without `--no-deps`: every package in the resolve).
pub fn from_metadata(meta: &Value) -> Result<Vec<Package>, String> {
    let list = meta.get("packages").and_then(Value::as_array).ok_or("cargo metadata: no `packages` array")?;
    list.iter()
        .map(|p| {
            let field = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
            Ok(Package {
                name: field("name").ok_or("cargo metadata: a package has no name")?,
                version: field("version").ok_or("cargo metadata: a package has no version")?,
                license: field("license"),
                source: field("source"),
            })
        })
        .collect()
}

/// Verified upstream releases mirrored without changes, as (name, version, `cargo metadata`
/// source). Each commit matches an upstream acadrust tag and the `.cargo_vcs_info.json` in the
/// corresponding crates.io release archive. The entire source must match, including the requested
/// revision and resolved commit: other refs, URLs and revisions require separate provenance review.
/// An entry must name a package of the resolved graph (`stale_mirrors`, run on `cargo metadata`), so
/// a mirror is approved in the change that brings it in.
const UNMODIFIED_MPL_MIRRORS: &[(&str, &str, &str)] = &[(
    "acadrust",
    "0.6.9",
    "git+https://github.com/storytold/acadrust.git?rev=468b9d8e317755209020d5d3f2f1c8a76210c47f#468b9d8e317755209020d5d3f2f1c8a76210c47f",
)];

fn is_mirror(p: &Package, &(name, version, source): &(&str, &str, &str)) -> bool {
    p.name == name && p.version == version && p.source.as_deref() == Some(source)
}

fn unmodified_mpl_source(p: &Package) -> bool {
    p.source.as_deref() == Some(CRATES_IO) || UNMODIFIED_MPL_MIRRORS.iter().any(|m| is_mirror(p, m))
}

/// A problem for each mirror entry that matches no package: it would approve a source nothing uses.
fn stale_mirrors(packages: &[Package], mirrors: &[(&str, &str, &str)]) -> Vec<String> {
    mirrors
        .iter()
        .filter(|m| !packages.iter().any(|p| is_mirror(p, m)))
        .map(|(name, version, source)| {
            format!(
                "{name} {version}: the verified MPL-2.0 mirror `{source}` is not in the dependency graph; remove it from `UNMODIFIED_MPL_MIRRORS`, or replace it once the new source is verified"
            )
        })
        .collect()
}

/// `check`, plus a problem for each mirror in `mirrors` that no package uses; every problem sorted.
fn check_graph(packages: &[Package], allow: &[String], mirrors: &[(&str, &str, &str)]) -> Outcome {
    let mut r = check(packages, allow);
    r.errors.extend(stale_mirrors(packages, mirrors));
    r.errors.sort();
    r
}

/// Every problem, sorted, each naming the crate and its version, and the licence elected for every
/// package whose expression has an `OR`.
pub fn check(packages: &[Package], allow: &[String]) -> Outcome {
    let mut errors = BTreeSet::new();
    let mut elections = BTreeSet::new();
    for p in packages {
        let who = format!("{} {}", p.name, p.version);
        let Some(expr) = p.license.as_deref() else {
            errors.insert(format!("{who}: no SPDX licence expression (`license` is not set)"));
            continue;
        };
        let tree = match parse(expr) {
            Ok(t) => t,
            Err(e) => {
                errors.insert(format!("{who}: cannot read the licence expression `{expr}`: {e}"));
                continue;
            }
        };
        let from = p.source.as_deref();
        match elect(&tree, allow, unmodified_mpl_source(p)) {
            Ok(chosen) if tree.has_or() => {
                let chosen = chosen.join(" AND ");
                elections.insert(Election { name: p.name.clone(), version: p.version.clone(), declared: expr.to_string(), chosen });
            }
            Ok(_) => {}
            Err(blocks) => {
                let mpl = || {
                    format!(
                        "`MPL-2.0` is allowed only for an unmodified third-party dependency from crates.io or a verified mirror \
                         (standards/licences.md, MPL-2.0), and this one comes from {}",
                        from.unwrap_or("this workspace or a path")
                    )
                };
                if tree.has_or() {
                    let why: Vec<String> = blocks
                        .iter()
                        .map(|b| match b {
                            Block::Unlisted(full) => format!("`{full}` is not on the allowlist"),
                            Block::MplSource => mpl(),
                        })
                        .collect();
                    errors.insert(format!("{who}: no option of `{expr}` has every licence allowed: {}", why.join("; ")));
                } else {
                    for b in blocks {
                        errors.insert(match b {
                            Block::Unlisted(full) => format!("{who}: `{full}` in `{expr}` is not on the allowlist"),
                            Block::MplSource => format!("{who}: {}", mpl()),
                        });
                    }
                }
            }
        }
    }
    Outcome { errors: errors.into_iter().collect(), elections: elections.into_iter().collect() }
}

/// The allowlist entries matching the licences of the first option of `e` (in the expression's
/// order) whose every licence is allowed, or every reason none is (each once, in order).
fn elect<'a>(e: &Expr, allow: &'a [String], unmodified_mpl: bool) -> Result<Vec<&'a str>, Vec<Block>> {
    match e {
        Expr::Licence(t) => {
            // standards/licences.md: "`MPL-2.0+` counts as `MPL-2.0`".
            let id = if t.id.eq_ignore_ascii_case("MPL-2.0+") { "MPL-2.0" } else { t.id.as_str() };
            let full = match &t.exception {
                Some(x) => format!("{id} WITH {x}"),
                None => id.to_string(),
            };
            match allow.iter().find(|a| a.eq_ignore_ascii_case(&full)) {
                None => Err(vec![Block::Unlisted(full)]),
                Some(_) if id.eq_ignore_ascii_case("MPL-2.0") && !unmodified_mpl => Err(vec![Block::MplSource]),
                Some(a) => Ok(vec![a.as_str()]),
            }
        }
        Expr::And(parts) => {
            let mut chosen = Vec::new();
            let mut blocks = Vec::new();
            for part in parts {
                match elect(part, allow, unmodified_mpl) {
                    Ok(c) => chosen.extend(c),
                    Err(b) => add(&mut blocks, b),
                }
            }
            if blocks.is_empty() { Ok(chosen) } else { Err(blocks) }
        }
        Expr::Or(options) => {
            let mut blocks = Vec::new();
            for option in options {
                match elect(option, allow, unmodified_mpl) {
                    Ok(c) => return Ok(c),
                    Err(b) => add(&mut blocks, b),
                }
            }
            Err(blocks)
        }
    }
}

fn add(blocks: &mut Vec<Block>, more: Vec<Block>) {
    for b in more {
        if !blocks.contains(&b) {
            blocks.push(b);
        }
    }
}

/// The `allow` array of deny.toml's `[licenses]` table, each entry with its spaces normalised.
pub fn allow_list(toml: &str) -> Result<Vec<String>, String> {
    let body = licenses_value(toml, "allow")?.ok_or("deny.toml: no `allow` list under [licenses]")?;
    if !body.starts_with('[') {
        return Err("deny.toml: [licenses] `allow` is not a list".into());
    }
    let list: Vec<String> = body.split('"').skip(1).step_by(2).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    if list.is_empty() {
        return Err("deny.toml: the [licenses] `allow` list is empty".into());
    }
    Ok(list)
}

/// The value of `key` in deny.toml's `[licenses]` table, comments removed (an array may span lines).
pub fn licenses_value(toml: &str, key: &str) -> Result<Option<String>, String> {
    let mut table = String::new();
    let mut lines = toml.lines();
    while let Some(line) = lines.next() {
        let t = strip_comment(line).trim();
        if t.starts_with('[') && !t.contains('=') {
            table = t.to_string();
            continue;
        }
        let Some((k, value)) = t.split_once('=') else { continue };
        if table != "[licenses]" || k.trim() != key {
            continue;
        }
        let mut body = value.trim().to_string();
        if body.starts_with('[') {
            while !body.contains(']') {
                let next = lines.next().ok_or_else(|| format!("deny.toml: the [licenses] `{key}` list is not closed"))?;
                body.push('\n');
                body.push_str(strip_comment(next));
            }
        }
        return Ok(Some(body));
    }
    Ok(None)
}

/// `line` up to a `#` that is not inside a string.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return line.get(..i).unwrap_or(line),
            _ => {}
        }
    }
    line
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Open,
    Close,
    And,
    Or,
    With,
    Id(String),
}

/// An SPDX expression as a tree (`WITH` binds tightest, then `AND`, then `OR`), or why it can't be
/// read.
pub fn parse(expr: &str) -> Result<Expr, String> {
    let mut p = Parser { toks: tokens(expr)?, pos: 0 };
    if p.toks.is_empty() {
        return Err("it is empty".into());
    }
    let tree = p.or_expr(0)?;
    if let Some(t) = p.toks.get(p.pos) {
        return Err(format!("unexpected {} after a complete expression", describe(t)));
    }
    Ok(tree)
}

fn tokens(expr: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in expr.chars() {
        match c {
            '(' | ')' | '/' => {
                flush(&mut word, &mut out)?;
                out.push(match c {
                    '(' => Tok::Open,
                    ')' => Tok::Close,
                    // The deprecated `MIT/Apache-2.0` form means `MIT OR Apache-2.0`.
                    _ => Tok::Or,
                });
            }
            c if c.is_whitespace() => flush(&mut word, &mut out)?,
            c if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '+' | ':') => word.push(c),
            other => return Err(format!("unexpected character `{other}`")),
        }
    }
    flush(&mut word, &mut out)?;
    Ok(out)
}

fn flush(word: &mut String, out: &mut Vec<Tok>) -> Result<(), String> {
    if word.is_empty() {
        return Ok(());
    }
    let w = std::mem::take(word);
    out.push(match w.as_str() {
        "AND" | "and" => Tok::And,
        "OR" | "or" => Tok::Or,
        "WITH" | "with" => Tok::With,
        _ => {
            check_id(&w)?;
            Tok::Id(w)
        }
    });
    Ok(())
}

/// An identifier: `+` only at the end; `DocumentRef-…` only as `DocumentRef-…:LicenseRef-…`, the only
/// form with a `:`; an id after each `DocumentRef-` and `LicenseRef-`. The prefixes match in any case,
/// as the allowlist does.
fn check_id(w: &str) -> Result<(), String> {
    let body = w.strip_suffix('+').unwrap_or(w);
    let has = |s: &str, prefix: &str| s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix));
    let named = |s: &str, prefix: &str| has(s, prefix) && s.len() > prefix.len();
    let bad_plus = body.is_empty() || body.contains('+');
    let bad_ref = match body.split_once(':') {
        Some((doc, lic)) => !named(doc, "DocumentRef-") || !named(lic, "LicenseRef-") || lic.contains(':'),
        None => body.eq_ignore_ascii_case("LicenseRef-") || has(body, "DocumentRef-"),
    };
    if bad_plus || bad_ref { Err(format!("`{w}` is not an SPDX identifier")) } else { Ok(()) }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Open => "`(`".into(),
        Tok::Close => "`)`".into(),
        Tok::And => "`AND`".into(),
        Tok::Or => "`OR`".into(),
        Tok::With => "`WITH`".into(),
        Tok::Id(s) => format!("`{s}`"),
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

/// One node for a single part, `make` for several.
fn join(mut parts: Vec<Expr>, make: fn(Vec<Expr>) -> Expr) -> Expr {
    if parts.len() == 1 { parts.remove(0) } else { make(parts) }
}

impl Parser {
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, want: &Tok) -> bool {
        if self.toks.get(self.pos) == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn or_expr(&mut self, depth: usize) -> Result<Expr, String> {
        let mut options = vec![self.and_expr(depth)?];
        while self.eat(&Tok::Or) {
            options.push(self.and_expr(depth)?);
        }
        Ok(join(options, Expr::Or))
    }

    fn and_expr(&mut self, depth: usize) -> Result<Expr, String> {
        let mut parts = vec![self.term(depth)?];
        while self.eat(&Tok::And) {
            parts.push(self.term(depth)?);
        }
        Ok(join(parts, Expr::And))
    }

    fn term(&mut self, depth: usize) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::Open) => {
                if depth >= MAX_DEPTH {
                    return Err(format!("parentheses nest deeper than {MAX_DEPTH}"));
                }
                let inner = self.or_expr(depth + 1)?;
                if self.eat(&Tok::Close) { Ok(inner) } else { Err("a `(` is not closed".into()) }
            }
            Some(Tok::Id(id)) => {
                let exception = if self.eat(&Tok::With) {
                    match self.next() {
                        Some(Tok::Id(e)) => Some(e),
                        _ => return Err(format!("`{id} WITH` needs an exception identifier")),
                    }
                } else {
                    None
                };
                Ok(Expr::Licence(Term { id, exception }))
            }
            Some(t) => Err(format!("expected a licence, found {}", describe(&t))),
            None => Err("it ends where a licence is expected".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn allow() -> Vec<String> {
        allow_list(include_str!("../../deny.toml")).unwrap_or_default()
    }

    fn pkg(name: &str, license: &str) -> Package {
        real(name, "1.0.0", license)
    }

    fn real(name: &str, version: &str, license: &str) -> Package {
        Package { name: name.into(), version: version.into(), license: Some(license.into()), source: Some(CRATES_IO.into()) }
    }

    /// The problems of one crates.io package `dep` 1.0.0 with this expression.
    fn errors(license: &str) -> Vec<String> {
        check(&[pkg("dep", license)], &allow()).errors
    }

    /// What `dep` 1.0.0 elects, or `None` when it fails or its expression has no `OR`.
    fn elected(license: &str) -> Option<String> {
        let r = check(&[pkg("dep", license)], &allow());
        assert!(r.elections.len() <= 1, "{r:?}");
        r.elections.into_iter().next().map(|e| e.chosen)
    }

    /// Every licence of the expression, in order.
    fn ids(expr: &str) -> Vec<String> {
        fn walk(e: &Expr, out: &mut Vec<String>) {
            match e {
                Expr::Licence(t) => out.push(t.to_string()),
                Expr::And(v) | Expr::Or(v) => v.iter().for_each(|x| walk(x, out)),
            }
        }
        let mut out = Vec::new();
        if let Ok(e) = parse(expr) {
            walk(&e, &mut out);
        }
        out
    }

    fn lic(id: &str) -> Expr {
        Expr::Licence(Term { id: id.into(), exception: None })
    }

    #[test]
    fn mpl_verified_mirrors_require_the_exact_package_and_source() {
        for &(name, version, source) in UNMODIFIED_MPL_MIRRORS {
            let rev = source.rsplit('#').next().unwrap_or_default();
            let mut p = real(name, version, "MPL-2.0");
            p.source = Some(source.into());
            assert!(check(&[p.clone()], &allow()).errors.is_empty());
            for bad in [
                source.replace("storytold/", "another/"),
                source.replace(&format!("#{rev}"), "#0000000000000000000000000000000000000000"),
                source.replace("?rev=", "?branch="),
                source.replace("?rev=", "?tag="),
                source.replace("?rev=", "?rev=other&rev="),
            ] {
                let mut wrong = p.clone();
                wrong.source = Some(bad);
                assert!(!check(&[wrong], &allow()).errors.is_empty());
            }
            let mut wrong_name = p.clone();
            wrong_name.name = "other".into();
            assert!(!check(&[wrong_name], &allow()).errors.is_empty());
            let mut wrong_version = p;
            wrong_version.version = "0.0.0".into();
            assert!(!check(&[wrong_version], &allow()).errors.is_empty());
        }
    }

    /// `name`, `version` and `source` of every package in a `Cargo.lock`.
    fn locked(lock: &str) -> Vec<Package> {
        lock.split("[[package]]")
            .skip(1)
            .map(|block| {
                let field =
                    |k: &str| block.lines().find_map(|l| l.strip_prefix(&format!("{k} = \"")).and_then(|v| v.strip_suffix('"')).map(str::to_string));
                Package {
                    name: field("name").unwrap_or_default(),
                    version: field("version").unwrap_or_default(),
                    license: None,
                    source: field("source"),
                }
            })
            .collect()
    }

    #[test]
    fn every_verified_mirror_is_in_cargo_lock() {
        let packages = locked(include_str!("../../Cargo.lock"));
        assert!(packages.iter().any(|p| p.name == "acadrust"), "Cargo.lock was not read");
        assert_eq!(stale_mirrors(&packages, UNMODIFIED_MPL_MIRRORS), Vec::<String>::new());
    }

    #[test]
    fn a_mirror_absent_from_the_graph_is_stale() {
        let mirror = ("m", "1.0.0", "git+https://example.com/m?rev=1#1");
        let mut p = real("m", "1.0.0", "MPL-2.0");
        p.source = Some(mirror.2.into());
        assert_eq!(stale_mirrors(&[p.clone()], &[mirror]), Vec::<String>::new());
        for (field, value) in [("name", "other"), ("version", "2.0.0"), ("source", "git+https://example.com/m?rev=2#2")] {
            let mut wrong = p.clone();
            match field {
                "name" => wrong.name = value.into(),
                "version" => wrong.version = value.into(),
                _ => wrong.source = Some(value.into()),
            }
            let stale = stale_mirrors(&[wrong], &[mirror]);
            assert_eq!(stale.len(), 1, "{field}: {stale:?}");
            assert!(stale[0].contains("m 1.0.0") && stale[0].contains(mirror.2), "{stale:?}");
        }
        assert_eq!(stale_mirrors(&[], &[mirror]).len(), 1);
        // The full check reports it next to the licence problems.
        p.license = Some("MIT".into());
        assert_eq!(check_graph(std::slice::from_ref(&p), &allow(), &[mirror]).errors, Vec::<String>::new());
        let both = check_graph(&[pkg("gpl", "GPL-3.0-only")], &allow(), &[mirror]).errors;
        assert_eq!(both.len(), 2, "{both:?}");
    }

    #[test]
    fn the_allowlist_is_read_from_deny_toml() {
        let a = allow();
        for id in ["MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "LicenseRef-Public-Domain", "MPL-2.0"] {
            assert!(a.iter().any(|x| x == id), "{id} missing from {a:?}");
        }
        let toml = "[advisories]\nallow = [\"GPL-3.0-only\"]\n[licenses]\n# allow = [\"x\"]\nallow = [ # inline\n  \"MIT\", # not \"GPL-3.0-only\"\n  \"Apache-2.0  WITH  LLVM-exception\",\n]\n[bans]\nallow = []\n";
        assert_eq!(allow_list(toml), Ok(vec!["MIT".to_string(), "Apache-2.0 WITH LLVM-exception".to_string()]));
        assert!(allow_list("[licenses]\nallow = [\n  \"MIT\",\n").is_err());
        assert!(allow_list("[licenses]\nallow = []\n").is_err());
        assert!(allow_list("[bans]\nallow = [\"MIT\"]\n").is_err());
    }

    #[test]
    fn a_dev_only_dependency_with_a_disallowed_licence_fails() {
        // A workspace member whose only path to `gpl-tool` is a dev-dependency.
        let meta = json!({
            "packages": [
                {"name": "app", "version": "0.1.0", "license": "MIT OR Apache-2.0", "source": null},
                {"name": "gpl-tool", "version": "2.3.4", "license": "GPL-3.0-only", "source": CRATES_IO}
            ],
            "resolve": {"nodes": [
                {"id": "app", "deps": [{"name": "gpl_tool", "pkg": "gpl-tool", "dep_kinds": [{"kind": "dev", "target": null}]}]},
                {"id": "gpl-tool", "deps": []}
            ]}
        });
        let packages = from_metadata(&meta).unwrap_or_default();
        assert_eq!(packages.len(), 2);
        assert_eq!(check(&packages, &allow()).errors, vec!["gpl-tool 2.3.4: `GPL-3.0-only` in `GPL-3.0-only` is not on the allowlist"]);
        // cargo-deny leaves dev-only dependencies out unless deny.toml says otherwise.
        assert_eq!(licenses_value(include_str!("../../deny.toml"), "include-dev"), Ok(Some("true".to_string())));
        assert_eq!(
            licenses_value("[licenses]\ninclude-dev = false # no\n[bans]\ninclude-dev = true\n", "include-dev"),
            Ok(Some("false".to_string()))
        );
    }

    #[test]
    fn an_or_with_one_allowed_option_passes_and_records_it() {
        let r = check(&[pkg("dep", "MIT OR GPL-3.0-only")], &allow());
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(
            r.elections,
            vec![Election { name: "dep".into(), version: "1.0.0".into(), declared: "MIT OR GPL-3.0-only".into(), chosen: "MIT".into() }]
        );
        // The first allowed option in the expression's order, wherever the disallowed one stands.
        assert_eq!(elected("GPL-3.0-only OR MIT"), Some("MIT".into()));
        assert_eq!(elected("GPL-3.0-only OR Apache-2.0 OR MIT"), Some("Apache-2.0".into()));
        assert_eq!(elected("Apache-2.0 OR MIT"), Some("Apache-2.0".into()));
        assert_eq!(elected("MIT/GPL-3.0-only"), Some("MIT".into()));
        // The election is spelled as on the allowlist, whatever case or `+` the crate declared.
        assert_eq!(elected("mit or apache-2.0"), Some("MIT".into()));
        assert_eq!(elected("MPL-2.0+ OR GPL-3.0-only"), Some("MPL-2.0".into()));
        assert_eq!(elected("apache-2.0 with llvm-exception OR MIT"), Some("Apache-2.0 WITH LLVM-exception".into()));
        assert_eq!(elected("MIT OR Apache-2.0 OR LGPL-2.1-or-later"), Some("MIT".into()));
        // An expression without an `OR` has nothing to elect.
        let r = check(&[pkg("dep", "MIT"), pkg("dep2", "MIT AND Unicode-3.0")], &allow());
        assert_eq!(r, Outcome::default());
    }

    #[test]
    fn an_or_with_no_fully_allowed_option_fails() {
        assert_eq!(
            errors("GPL-2.0-only OR GPL-3.0-only"),
            vec![
                "dep 1.0.0: no option of `GPL-2.0-only OR GPL-3.0-only` has every licence allowed: `GPL-2.0-only` is not on the allowlist; `GPL-3.0-only` is not on the allowlist"
            ]
        );
        // Each option has an allowed licence, but none has only allowed ones.
        assert_eq!(
            errors("(MIT AND GPL-3.0-only) OR (Apache-2.0 AND LGPL-2.1-only)"),
            vec![
                "dep 1.0.0: no option of `(MIT AND GPL-3.0-only) OR (Apache-2.0 AND LGPL-2.1-only)` has every licence allowed: `GPL-3.0-only` is not on the allowlist; `LGPL-2.1-only` is not on the allowlist"
            ]
        );
        // A reason that two options share is named once.
        assert_eq!(errors("(GPL-3.0-only AND MIT) OR (GPL-3.0-only AND Zlib)").len(), 1);
        assert!(errors("(GPL-3.0-only AND MIT) OR (GPL-3.0-only AND Zlib)")[0].ends_with(": `GPL-3.0-only` is not on the allowlist"));
        let r = check(&[pkg("dep", "GPL-2.0-only OR GPL-3.0-only")], &allow());
        assert_eq!(r.elections, Vec::<Election>::new());
    }

    #[test]
    fn an_and_with_one_disallowed_licence_fails() {
        assert_eq!(errors("MIT AND GPL-3.0-only"), vec!["dep 1.0.0: `GPL-3.0-only` in `MIT AND GPL-3.0-only` is not on the allowlist"]);
        assert_eq!(
            errors("GPL-2.0-only AND MIT AND GPL-3.0-only"),
            vec![
                "dep 1.0.0: `GPL-2.0-only` in `GPL-2.0-only AND MIT AND GPL-3.0-only` is not on the allowlist",
                "dep 1.0.0: `GPL-3.0-only` in `GPL-2.0-only AND MIT AND GPL-3.0-only` is not on the allowlist",
            ]
        );
        // An allowed `OR` inside the `AND` doesn't excuse the other part.
        assert_eq!(
            errors("(MIT OR Apache-2.0) AND GPL-3.0-only"),
            vec!["dep 1.0.0: no option of `(MIT OR Apache-2.0) AND GPL-3.0-only` has every licence allowed: `GPL-3.0-only` is not on the allowlist"]
        );
        // Every part of an `AND` is part of the election.
        assert_eq!(elected("(MIT OR Apache-2.0) AND Unicode-3.0"), Some("MIT AND Unicode-3.0".into()));
        assert_eq!(elected("Unicode-3.0 AND (GPL-3.0-only OR Apache-2.0)"), Some("Unicode-3.0 AND Apache-2.0".into()));
    }

    #[test]
    fn an_or_of_and_options_elects_the_fully_allowed_one() {
        assert_eq!(errors("(MIT AND GPL-3.0-only) OR Apache-2.0"), Vec::<String>::new());
        assert_eq!(elected("(MIT AND GPL-3.0-only) OR Apache-2.0"), Some("Apache-2.0".into()));
        // `AND` binds tighter than `OR`, as in SPDX: this is `(GPL-3.0-only AND Apache-2.0) OR MIT`.
        assert_eq!(elected("GPL-3.0-only AND Apache-2.0 OR MIT"), Some("MIT".into()));
        assert_eq!(elected("MIT AND Unicode-3.0 OR Apache-2.0"), Some("MIT AND Unicode-3.0".into()));
        assert_eq!(elected("(MIT AND (GPL-3.0-only OR Zlib)) OR Apache-2.0"), Some("MIT AND Zlib".into()));
    }

    #[test]
    fn with_exceptions_are_judged_inside_the_option() {
        assert_eq!(errors("Apache-2.0 WITH LLVM-exception"), Vec::<String>::new());
        assert_eq!(elected("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), Some("Apache-2.0 WITH LLVM-exception".into()));
        // An unlisted exception rules out its option only.
        assert_eq!(elected("Apache-2.0 WITH Classpath-exception-2.0 OR MIT"), Some("MIT".into()));
        assert_eq!(
            errors("Apache-2.0 WITH Classpath-exception-2.0"),
            vec!["dep 1.0.0: `Apache-2.0 WITH Classpath-exception-2.0` in `Apache-2.0 WITH Classpath-exception-2.0` is not on the allowlist"]
        );
        assert_eq!(
            errors("MIT AND Apache-2.0 WITH Classpath-exception-2.0 OR GPL-2.0-only WITH Classpath-exception-2.0"),
            vec![
                "dep 1.0.0: no option of `MIT AND Apache-2.0 WITH Classpath-exception-2.0 OR GPL-2.0-only WITH Classpath-exception-2.0` has every licence allowed: \
                 `Apache-2.0 WITH Classpath-exception-2.0` is not on the allowlist; `GPL-2.0-only WITH Classpath-exception-2.0` is not on the allowlist"
            ]
        );
        // The exception is not an identifier of its own: `LLVM-exception` alone is not allowed.
        assert_eq!(errors("LLVM-exception").len(), 1);
        assert_eq!(elected("LLVM-exception OR MIT"), Some("MIT".into()));
    }

    #[test]
    fn the_crates_once_pending_pass_by_election() {
        // Their expressions as `cargo metadata` reports them for today's Cargo.lock.
        let pkgs = [
            real("dunce", "1.0.5", "CC0-1.0 OR MIT-0 OR Apache-2.0"),
            real("r-efi", "5.3.0", "MIT OR Apache-2.0 OR LGPL-2.1-or-later"),
            real("r-efi", "6.0.0", "MIT OR Apache-2.0 OR LGPL-2.1-or-later"),
            real("self_cell", "1.3.0", "Apache-2.0 OR GPL-2.0-only"),
        ];
        let r = check(&pkgs, &allow());
        assert_eq!(r.errors, Vec::<String>::new());
        let got: Vec<String> = r.elections.iter().map(|e| format!("{} {}: {}", e.name, e.version, e.chosen)).collect();
        assert_eq!(got, vec!["dunce 1.0.5: CC0-1.0", "r-efi 5.3.0: MIT", "r-efi 6.0.0: MIT", "self_cell 1.3.0: Apache-2.0"]);
    }

    #[test]
    fn mit_or_apache_passes() {
        for e in [
            "MIT OR Apache-2.0",
            "Apache-2.0 OR MIT",
            "MIT/Apache-2.0",
            "MIT / Apache-2.0",
            "(MIT OR Apache-2.0) AND Unicode-3.0",
            "mit or apache-2.0",
        ] {
            assert_eq!(errors(e), Vec::<String>::new(), "{e}");
            assert!(elected(e).is_some(), "{e}");
        }
    }

    #[test]
    fn an_unknown_licence_ref_fails() {
        assert_eq!(
            errors("MIT AND LicenseRef-Proprietary"),
            vec!["dep 1.0.0: `LicenseRef-Proprietary` in `MIT AND LicenseRef-Proprietary` is not on the allowlist"]
        );
        assert_eq!(errors("DocumentRef-spdx:LicenseRef-Other").len(), 1);
        assert_eq!(errors("LicenseRef-Proprietary OR LicenseRef-Other").len(), 1);
        assert_eq!(errors("LicenseRef-Public-Domain"), Vec::<String>::new());
        assert_eq!(elected("LicenseRef-Proprietary OR LicenseRef-Public-Domain"), Some("LicenseRef-Public-Domain".into()));
        assert_eq!(elected("DocumentRef-spdx:LicenseRef-Other OR MIT"), Some("MIT".into()));
    }

    #[test]
    fn mpl_2_0_passes_only_from_crates_io_or_a_verified_mirror() {
        assert_eq!(errors("MPL-2.0"), Vec::<String>::new());
        assert_eq!(errors("MPL-2.0+"), Vec::<String>::new());
        assert_eq!(errors("MIT AND MPL-2.0"), Vec::<String>::new());
        let mut git = pkg("fork", "MPL-2.0");
        git.source = Some("git+https://github.com/someone/fork?rev=1#1".into());
        let mut ours = pkg("ours", "MPL-2.0");
        ours.source = None;
        let bad = check(&[git.clone(), ours], &allow()).errors;
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad.iter().all(|b| b.contains("allowed only for an unmodified third-party dependency")), "{bad:?}");
        // Off crates.io and the verified mirrors, MPL-2.0 is not an option an `OR` can elect.
        git.license = Some("MPL-2.0 OR MIT".into());
        let r = check(std::slice::from_ref(&git), &allow());
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(r.elections.iter().map(|e| e.chosen.as_str()).collect::<Vec<_>>(), vec!["MIT"]);
        git.license = Some("MPL-2.0 OR GPL-3.0-only".into());
        let bad = check(&[git], &allow()).errors;
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].contains("no option of `MPL-2.0 OR GPL-3.0-only`") && bad[0].contains("comes from git+https"), "{bad:?}");
        // From crates.io or a verified mirror it is elected like any other licence.
        assert_eq!(elected("MPL-2.0 OR MIT"), Some("MPL-2.0".into()));
        for &(name, version, source) in UNMODIFIED_MPL_MIRRORS {
            let mut mirror = real(name, version, "MPL-2.0 OR MIT");
            mirror.source = Some(source.into());
            let r = check(&[mirror], &allow());
            assert_eq!(r.errors, Vec::<String>::new());
            assert_eq!(r.elections.iter().map(|e| e.chosen.as_str()).collect::<Vec<_>>(), vec!["MPL-2.0"]);
        }
        // Without MPL-2.0 on the list, it fails like any other identifier.
        let shorter: Vec<String> = allow().into_iter().filter(|a| a != "MPL-2.0").collect();
        assert_eq!(check(&[pkg("dep", "MPL-2.0")], &shorter).errors.len(), 1);
    }

    #[test]
    fn a_package_without_an_expression_or_with_a_broken_one_fails() {
        let mut none = pkg("nofield", "MIT");
        none.license = None;
        assert_eq!(check(&[none], &allow()).errors, vec!["nofield 1.0.0: no SPDX licence expression (`license` is not set)"]);
        for e in [
            "",
            "MIT OR",
            "(MIT",
            "MIT)",
            "MIT Apache-2.0",
            "OR MIT",
            "MIT WITH",
            "MIT WITH (x)",
            "MIT, Apache-2.0",
            "+MIT",
            "MI+T",
            "A:LicenseRef-x",
            // A reference with no id, or a document reference without its licence, even in an
            // option that would not be elected.
            "MIT OR DocumentRef-:LicenseRef-x",
            "MIT OR DocumentRef-a:LicenseRef-",
            "MIT OR LicenseRef-",
            "MIT OR DocumentRef-a",
            "MIT OR LicenseRef-+",
            "MIT OR licenseref-",
            "MIT OR documentref-a",
            "MIT OR DocumentRef-a:LicenseRef-x:y",
            // An allowed first option doesn't excuse a broken rest.
            "MIT OR (Apache-2.0",
            "MIT OR Apache-2.0 GPL-3.0-only",
        ] {
            let r = check(&[pkg("dep", e)], &allow());
            assert_eq!(r.errors.len(), 1, "{e}: {r:?}");
            assert!(r.errors.iter().all(|b| b.contains("cannot read the licence expression")), "{e}: {r:?}");
            assert!(r.elections.is_empty(), "{e}: {r:?}");
        }
        let deep = format!("{}MIT{}", "(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep).is_err());
        let ok = format!("{}MIT{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        assert_eq!(parse(&ok), Ok(lic("MIT")));
    }

    #[test]
    fn the_parser_names_every_licence_and_exception() {
        assert_eq!(ids("(Apache-2.0 OR MIT) AND BSD-3-Clause"), vec!["Apache-2.0", "MIT", "BSD-3-Clause"]);
        assert_eq!(ids("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), vec!["Apache-2.0 WITH LLVM-exception", "Apache-2.0", "MIT"]);
        assert_eq!(ids("BSD-3-Clause/MIT"), vec!["BSD-3-Clause", "MIT"]);
        assert_eq!(ids("GPL-2.0+ with Classpath-exception-2.0"), vec!["GPL-2.0+ WITH Classpath-exception-2.0"]);
        assert_eq!(ids("DocumentRef-a:LicenseRef-b"), vec!["DocumentRef-a:LicenseRef-b"]);
        assert_eq!(ids("documentref-a:licenseref-b"), vec!["documentref-a:licenseref-b"]);
        // `AND` binds tighter than `OR`; parentheses group; one licence is a leaf, not a list of one.
        assert_eq!(parse("A OR B AND C"), Ok(Expr::Or(vec![lic("A"), Expr::And(vec![lic("B"), lic("C")])])));
        assert_eq!(parse("(A OR B) AND C"), Ok(Expr::And(vec![Expr::Or(vec![lic("A"), lic("B")]), lic("C")])));
        assert_eq!(parse("A AND B OR C"), Ok(Expr::Or(vec![Expr::And(vec![lic("A"), lic("B")]), lic("C")])));
        assert_eq!(parse("A OR B OR C"), Ok(Expr::Or(vec![lic("A"), lic("B"), lic("C")])));
        assert_eq!(parse("((A))"), Ok(lic("A")));
        // Every package of the expressions in Cargo.lock today parses (mixed `/`, `AND`, `WITH`).
        for e in [
            "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0",
            "(MIT OR Apache-2.0) AND IJG",
            "CC0-1.0 OR MIT-0 OR Apache-2.0",
            "Zlib OR Apache-2.0 OR MIT",
            "Unlicense/MIT",
        ] {
            assert!(parse(e).is_ok(), "{e}");
        }
    }
}
