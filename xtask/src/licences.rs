//! `cargo xtask licences`: every identifier in every dependency's licence expression must be on
//! the `[licenses] allow` list in deny.toml (#1935).
//!
//! craft-contrib's standards/licences.md allows an expression "when every identifier in it is on
//! this list". cargo-deny accepts `MIT OR GPL-3.0-only` because one alternative is allowed, and it
//! has no option to require all of them, so this step checks what cargo-deny can't. It reads every
//! package `cargo metadata` resolves (all targets; normal, build and dev dependencies), parses its
//! SPDX expression (`AND`, `OR`, `WITH`, parentheses, the deprecated `/` for `OR`, `+`,
//! `LicenseRef-*`) and checks each identifier. `MPL-2.0` follows its section of the standard: it is
//! allowed only for a third-party crate used unmodified, which here means one from crates.io.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

/// Source of crates.io packages in `cargo metadata` (the sparse index reports the same string).
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// Deepest parenthesis nesting the parser follows (real expressions use one or two levels).
const MAX_DEPTH: usize = 32;

/// PENDING A MAINTAINER DECISION (storytold/cadcraft#3607, #1935). Each of these packages offers an
/// allowed licence but its expression also names one that is not on the allowlist. The standard says
/// such a licence "MUST NOT be used until an RFC adds it", so each needs an RFC or a replacement
/// crate; this list does not make them compliant, it records them and stops new ones. Until a
/// decision each prints as a warning. An entry is pinned to one crates.io package version, its whole
/// expression and the one identifier: another version or source, a changed expression, another
/// unlisted identifier or any other problem still fails, and an entry that matches nothing in
/// Cargo.lock fails too, so the list cannot go stale.
pub const PENDING: &[Pending] = &[
    // Built for Windows only, through craft-update (craft-libs).
    Pending { name: "dunce", version: "1.0.5", expr: "CC0-1.0 OR MIT-0 OR Apache-2.0", id: "MIT-0" },
    // getrandom 0.3.4 (ahash, so egui) uses it only under
    // `cfg(all(target_os = "uefi", getrandom_backend = "efi_rng"))`.
    Pending { name: "r-efi", version: "5.3.0", expr: "MIT OR Apache-2.0 OR LGPL-2.1-or-later", id: "LGPL-2.1-or-later" },
    // getrandom 0.4.3 (cadcraft-mcp, jobserver) uses it only under the same cfg.
    Pending { name: "r-efi", version: "6.0.0", expr: "MIT OR Apache-2.0 OR LGPL-2.1-or-later", id: "LGPL-2.1-or-later" },
    // Built for every target, through epaint (storytold/egui).
    Pending { name: "self_cell", version: "1.3.0", expr: "Apache-2.0 OR GPL-2.0-only", id: "GPL-2.0-only" },
];

/// A crates.io package and identifier waiting for a maintainer decision (see [`PENDING`]).
#[derive(Debug, Clone, Copy)]
pub struct Pending {
    pub name: &'static str,
    pub version: &'static str,
    /// The package's whole licence expression, as `cargo metadata` gives it.
    pub expr: &'static str,
    /// The identifier (with its `WITH` exception, if any) that is not on the allowlist.
    pub id: &'static str,
}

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

/// A problem with one package's licence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub name: String,
    pub version: String,
    /// The package's licence expression.
    pub expr: Option<String>,
    /// Whether the package comes from crates.io.
    pub crates_io: bool,
    /// The identifier (with its `WITH` exception) that is not on the allowlist; `None` for the other
    /// problems (no expression, one that can't be read, MPL-2.0 not from crates.io).
    pub unlisted: Option<String>,
    pub text: String,
}

/// The problems, split into warnings ([`PENDING`] entries) and errors.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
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
    let r = report(violations(&packages, &allow), PENDING);
    println!("Licence identifiers (standards/licences.md; allowlist from deny.toml [licenses] allow)\n");
    if !r.warnings.is_empty() {
        println!("{} pending a maintainer decision (PENDING in xtask/src/licences.rs):", r.warnings.len());
        for w in &r.warnings {
            println!("  warning: {w}");
        }
        println!();
    }
    if r.errors.is_empty() {
        println!("OK: {} packages; no other identifier in their licence expressions is off the allowlist.", packages.len());
        return Ok(());
    }
    println!("{} problem(s):", r.errors.len());
    for e in &r.errors {
        println!("  - {e}");
    }
    Err(format!("{} licence problem(s) in {} packages", r.errors.len(), packages.len()))
}

/// Problems that match a [`PENDING`] entry become warnings. Every other problem is an error, and
/// so is every entry that matches no problem.
pub fn report(problems: Vec<Problem>, pending: &[Pending]) -> Report {
    let mut used = vec![false; pending.len()];
    let mut r = Report::default();
    for p in problems {
        let hit = pending.iter().position(|e| {
            e.name == p.name
                && e.version == p.version
                && p.crates_io
                && p.expr.as_deref() == Some(e.expr)
                && p.unlisted.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(e.id))
        });
        match hit.and_then(|i| used.get_mut(i)) {
            Some(u) => {
                *u = true;
                r.warnings.push(p.text);
            }
            None => r.errors.push(p.text),
        }
    }
    for (e, _) in pending.iter().zip(&used).filter(|(_, u)| !**u) {
        r.errors.push(format!("PENDING entry {} {} (`{}` in `{}`) matches nothing in Cargo.lock: remove it", e.name, e.version, e.id, e.expr));
    }
    r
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

/// Every problem, sorted, each naming the crate, its version and the identifier.
pub fn violations(packages: &[Package], allow: &[String]) -> Vec<Problem> {
    let mut out = BTreeSet::new();
    for p in packages {
        let who = format!("{} {}", p.name, p.version);
        let problem = |unlisted: Option<String>, text: String| Problem {
            name: p.name.clone(),
            version: p.version.clone(),
            expr: p.license.clone(),
            crates_io: p.source.as_deref() == Some(CRATES_IO),
            unlisted,
            text,
        };
        let Some(expr) = p.license.as_deref() else {
            out.insert(problem(None, format!("{who}: no SPDX licence expression (`license` is not set)")));
            continue;
        };
        let terms = match parse(expr) {
            Ok(t) => t,
            Err(e) => {
                out.insert(problem(None, format!("{who}: cannot read the licence expression `{expr}`: {e}")));
                continue;
            }
        };
        for t in terms {
            // standards/licences.md: "`MPL-2.0+` counts as `MPL-2.0`".
            let id = if t.id.eq_ignore_ascii_case("MPL-2.0+") { "MPL-2.0" } else { t.id.as_str() };
            let full = match &t.exception {
                Some(e) => format!("{id} WITH {e}"),
                None => id.to_string(),
            };
            if !allow.iter().any(|a| a.eq_ignore_ascii_case(&full)) {
                let text = format!("{who}: `{full}` in `{expr}` is not on the allowlist");
                out.insert(problem(Some(full), text));
            } else if id.eq_ignore_ascii_case("MPL-2.0") && p.source.as_deref() != Some(CRATES_IO) {
                let from = p.source.as_deref().unwrap_or("this workspace or a path");
                out.insert(problem(
                    None,
                    format!(
                        "{who}: `MPL-2.0` is allowed only for an unmodified third-party dependency from crates.io \
                         (standards/licences.md, MPL-2.0), and this one comes from {from}"
                    ),
                ));
            }
        }
    }
    out.into_iter().collect()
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

/// The licences an SPDX expression names, in order, or why it can't be read.
pub fn parse(expr: &str) -> Result<Vec<Term>, String> {
    let mut p = Parser { toks: tokens(expr)?, pos: 0, terms: Vec::new() };
    if p.toks.is_empty() {
        return Err("it is empty".into());
    }
    p.or_expr(0)?;
    if let Some(t) = p.toks.get(p.pos) {
        return Err(format!("unexpected {} after a complete expression", describe(t)));
    }
    Ok(p.terms)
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

/// An identifier: `+` only at the end, `:` only in `DocumentRef-…:LicenseRef-…`.
fn check_id(w: &str) -> Result<(), String> {
    let body = w.strip_suffix('+').unwrap_or(w);
    let bad_plus = body.is_empty() || body.contains('+');
    let bad_colon = match body.split_once(':') {
        Some((doc, lic)) => !doc.starts_with("DocumentRef-") || !lic.starts_with("LicenseRef-") || lic.contains(':'),
        None => false,
    };
    if bad_plus || bad_colon { Err(format!("`{w}` is not an SPDX identifier")) } else { Ok(()) }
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
    terms: Vec<Term>,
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

    fn or_expr(&mut self, depth: usize) -> Result<(), String> {
        self.and_expr(depth)?;
        while self.eat(&Tok::Or) {
            self.and_expr(depth)?;
        }
        Ok(())
    }

    fn and_expr(&mut self, depth: usize) -> Result<(), String> {
        self.term(depth)?;
        while self.eat(&Tok::And) {
            self.term(depth)?;
        }
        Ok(())
    }

    fn term(&mut self, depth: usize) -> Result<(), String> {
        match self.next() {
            Some(Tok::Open) => {
                if depth >= MAX_DEPTH {
                    return Err(format!("parentheses nest deeper than {MAX_DEPTH}"));
                }
                self.or_expr(depth + 1)?;
                if self.eat(&Tok::Close) { Ok(()) } else { Err("a `(` is not closed".into()) }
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
                self.terms.push(Term { id, exception });
                Ok(())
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

    fn texts(problems: Vec<Problem>) -> Vec<String> {
        problems.into_iter().map(|p| p.text).collect()
    }

    fn check(license: &str) -> Vec<String> {
        texts(violations(&[pkg("dep", license)], &allow()))
    }

    fn real(name: &str, version: &str, license: &str) -> Package {
        Package { name: name.into(), version: version.into(), license: Some(license.into()), source: Some(CRATES_IO.into()) }
    }

    /// A pending list for the tests, so they don't change when a real entry is decided.
    const FIXTURE: &[Pending] = &[
        Pending { name: "alpha", version: "1.0.0", expr: "MIT OR GPL-2.0-only", id: "GPL-2.0-only" },
        Pending { name: "beta", version: "2.0.0", expr: "CC0-1.0 OR MIT-0", id: "MIT-0" },
    ];

    /// The two FIXTURE packages as they are pinned, and a clean one.
    fn waiting() -> Vec<Package> {
        vec![real("alpha", "1.0.0", "MIT OR GPL-2.0-only"), real("beta", "2.0.0", "CC0-1.0 OR MIT-0"), real("serde", "1.0.228", "MIT OR Apache-2.0")]
    }

    fn with(name: &str, change: impl Fn(&mut Package)) -> Vec<Package> {
        let mut pkgs = waiting();
        for p in pkgs.iter_mut().filter(|p| p.name == name) {
            change(p);
        }
        pkgs
    }

    fn ids(expr: &str) -> Vec<String> {
        parse(expr)
            .unwrap_or_default()
            .into_iter()
            .map(|t| match t.exception {
                Some(e) => format!("{} WITH {e}", t.id),
                None => t.id,
            })
            .collect()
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
        assert_eq!(texts(violations(&packages, &allow())), vec!["gpl-tool 2.3.4: `GPL-3.0-only` in `GPL-3.0-only` is not on the allowlist"]);
        // cargo-deny leaves dev-only dependencies out unless deny.toml says otherwise.
        assert_eq!(licenses_value(include_str!("../../deny.toml"), "include-dev"), Ok(Some("true".to_string())));
        assert_eq!(
            licenses_value("[licenses]\ninclude-dev = false # no\n[bans]\ninclude-dev = true\n", "include-dev"),
            Ok(Some("false".to_string()))
        );
    }

    #[test]
    fn an_or_with_one_disallowed_alternative_fails() {
        assert_eq!(check("MIT OR GPL-3.0-only"), vec!["dep 1.0.0: `GPL-3.0-only` in `MIT OR GPL-3.0-only` is not on the allowlist"]);
        assert_eq!(check("MIT/GPL-3.0-only").len(), 1);
        assert_eq!(check("MIT OR Apache-2.0 OR LGPL-2.1-or-later").len(), 1);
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
            assert_eq!(check(e), Vec::<String>::new(), "{e}");
        }
    }

    #[test]
    fn a_listed_with_exception_passes_and_an_unlisted_one_fails() {
        assert_eq!(check("Apache-2.0 WITH LLVM-exception"), Vec::<String>::new());
        assert_eq!(check("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), Vec::<String>::new());
        assert_eq!(
            check("Apache-2.0 WITH Classpath-exception-2.0"),
            vec!["dep 1.0.0: `Apache-2.0 WITH Classpath-exception-2.0` in `Apache-2.0 WITH Classpath-exception-2.0` is not on the allowlist"]
        );
        // The exception is not an identifier of its own: `LLVM-exception` alone is not allowed.
        assert_eq!(check("LLVM-exception").len(), 1);
    }

    #[test]
    fn an_unknown_licence_ref_fails() {
        assert_eq!(
            check("MIT AND LicenseRef-Proprietary"),
            vec!["dep 1.0.0: `LicenseRef-Proprietary` in `MIT AND LicenseRef-Proprietary` is not on the allowlist"]
        );
        assert_eq!(check("DocumentRef-spdx:LicenseRef-Other").len(), 1);
        assert_eq!(check("LicenseRef-Public-Domain"), Vec::<String>::new());
    }

    #[test]
    fn mpl_2_0_passes_from_crates_io_only() {
        assert_eq!(check("MPL-2.0"), Vec::<String>::new());
        assert_eq!(check("MPL-2.0+"), Vec::<String>::new());
        assert_eq!(check("MIT AND MPL-2.0"), Vec::<String>::new());
        let mut git = pkg("fork", "MPL-2.0");
        git.source = Some("git+https://github.com/someone/fork?rev=1#1".into());
        let mut ours = pkg("ours", "MPL-2.0");
        ours.source = None;
        let bad = texts(violations(&[git, ours], &allow()));
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad.iter().all(|b| b.contains("allowed only for an unmodified third-party dependency")), "{bad:?}");
        // Without MPL-2.0 on the list, it fails like any other identifier.
        let shorter: Vec<String> = allow().into_iter().filter(|a| a != "MPL-2.0").collect();
        assert_eq!(violations(&[pkg("dep", "MPL-2.0")], &shorter).len(), 1);
    }

    #[test]
    fn a_package_without_an_expression_or_with_a_broken_one_fails() {
        let mut none = pkg("nofield", "MIT");
        none.license = None;
        assert_eq!(texts(violations(&[none], &allow())), vec!["nofield 1.0.0: no SPDX licence expression (`license` is not set)"]);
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
        ] {
            let bad = check(e);
            assert_eq!(bad.len(), 1, "{e}: {bad:?}");
            assert!(bad.iter().all(|b| b.contains("cannot read the licence expression")), "{e}: {bad:?}");
        }
        let deep = format!("{}MIT{}", "(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep).is_err());
        let ok = format!("{}MIT{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        assert_eq!(ids(&ok), vec!["MIT"]);
    }

    #[test]
    fn pending_entries_warn_and_the_rest_passes() {
        let r = report(violations(&waiting(), &allow()), FIXTURE);
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(
            r.warnings,
            vec![
                "alpha 1.0.0: `GPL-2.0-only` in `MIT OR GPL-2.0-only` is not on the allowlist",
                "beta 2.0.0: `MIT-0` in `CC0-1.0 OR MIT-0` is not on the allowlist",
            ]
        );
    }

    #[test]
    fn a_pending_crate_at_another_version_fails() {
        let r = report(violations(&with("alpha", |p| p.version = "1.0.1".into()), &allow()), FIXTURE);
        assert_eq!(
            r.errors,
            vec![
                "alpha 1.0.1: `GPL-2.0-only` in `MIT OR GPL-2.0-only` is not on the allowlist",
                "PENDING entry alpha 1.0.0 (`GPL-2.0-only` in `MIT OR GPL-2.0-only`) matches nothing in Cargo.lock: remove it",
            ]
        );
        assert_eq!(r.warnings.len(), 1);
    }

    #[test]
    fn a_pending_crate_with_another_unlisted_identifier_fails() {
        let r = report(violations(&with("alpha", |p| p.license = Some("MIT OR GPL-2.0-only OR GPL-3.0-only".into())), &allow()), FIXTURE);
        assert!(
            r.errors.contains(&"alpha 1.0.0: `GPL-3.0-only` in `MIT OR GPL-2.0-only OR GPL-3.0-only` is not on the allowlist".to_string()),
            "{r:?}"
        );
        // The expression changed, so the pinned identifier is not excused either.
        assert_eq!(r.errors.len(), 3, "{r:?}");
        assert_eq!(r.warnings.len(), 1);
        // An entry pinned to that very expression still excuses only its own identifier.
        let both = [Pending { name: "alpha", version: "1.0.0", expr: "MIT OR GPL-2.0-only OR GPL-3.0-only", id: "GPL-2.0-only" }];
        let r = report(violations(&[real("alpha", "1.0.0", "MIT OR GPL-2.0-only OR GPL-3.0-only")], &allow()), &both);
        assert_eq!(r.errors, vec!["alpha 1.0.0: `GPL-3.0-only` in `MIT OR GPL-2.0-only OR GPL-3.0-only` is not on the allowlist"]);
        assert_eq!(r.warnings, vec!["alpha 1.0.0: `GPL-2.0-only` in `MIT OR GPL-2.0-only OR GPL-3.0-only` is not on the allowlist"]);
    }

    #[test]
    fn a_pending_crate_whose_expression_or_source_changed_fails() {
        // The allowed alternative dropped: only the unlisted licence is left.
        let r = report(violations(&with("alpha", |p| p.license = Some("GPL-2.0-only".into())), &allow()), FIXTURE);
        assert_eq!(
            r.errors,
            vec![
                "alpha 1.0.0: `GPL-2.0-only` in `GPL-2.0-only` is not on the allowlist",
                "PENDING entry alpha 1.0.0 (`GPL-2.0-only` in `MIT OR GPL-2.0-only`) matches nothing in Cargo.lock: remove it",
            ]
        );
        // The same version from a git fork.
        let r = report(violations(&with("alpha", |p| p.source = Some("git+https://github.com/someone/alpha?rev=1#1".into())), &allow()), FIXTURE);
        assert_eq!(r.errors.len(), 2, "{r:?}");
        assert_eq!(r.warnings.len(), 1);
    }

    #[test]
    fn a_pending_entry_that_matches_nothing_fails() {
        let r = report(Vec::new(), FIXTURE);
        assert_eq!(r.errors.len(), FIXTURE.len(), "{r:?}");
        assert!(r.warnings.is_empty());
        // An entry excuses only its own identifier, never another kind of problem.
        let r = report(violations(&with("alpha", |p| p.license = Some("MIT OR".into())), &allow()), FIXTURE);
        assert!(r.errors.iter().any(|e| e.starts_with("alpha 1.0.0: cannot read")), "{r:?}");
        assert!(r.errors.iter().any(|e| e.starts_with("PENDING entry alpha")), "{r:?}");
        assert_eq!(r.warnings.len(), 1);
    }

    #[test]
    fn every_real_pending_entry_is_well_formed() {
        // Each entry's identifier is off the list and in its expression, so a package as pinned warns.
        let a = allow();
        for e in PENDING {
            assert!(!a.iter().any(|x| x.eq_ignore_ascii_case(e.id)), "{} {}: `{}` is on the allowlist", e.name, e.version, e.id);
            assert!(ids(e.expr).iter().any(|i| i == e.id), "{} {}: `{}` is not in `{}`", e.name, e.version, e.id, e.expr);
        }
        let as_pinned: Vec<Package> = PENDING.iter().map(|e| real(e.name, e.version, e.expr)).collect();
        let r = report(violations(&as_pinned, &a), PENDING);
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(r.warnings.len(), PENDING.len());
    }

    #[test]
    fn the_parser_names_every_licence_and_exception() {
        assert_eq!(ids("(Apache-2.0 OR MIT) AND BSD-3-Clause"), vec!["Apache-2.0", "MIT", "BSD-3-Clause"]);
        assert_eq!(ids("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), vec!["Apache-2.0 WITH LLVM-exception", "Apache-2.0", "MIT"]);
        assert_eq!(ids("BSD-3-Clause/MIT"), vec!["BSD-3-Clause", "MIT"]);
        assert_eq!(ids("GPL-2.0+ with Classpath-exception-2.0"), vec!["GPL-2.0+ WITH Classpath-exception-2.0"]);
        assert_eq!(ids("DocumentRef-a:LicenseRef-b"), vec!["DocumentRef-a:LicenseRef-b"]);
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
