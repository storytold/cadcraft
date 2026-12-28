//! Embeds the fonts of the optional craft-fonts build input (`CRAFT_FONTS_DIR`) as `CRAFT_FONTS`.
//! The recipe is craft-fonts' `docs/integration.md` (as in the other Crafting Apps); unset or
//! empty, `CRAFT_FONTS` is empty and the build is unchanged. It only reads the local checkout
//! (no network). A bad checkout is a warning, or an error with `CRAFT_FONTS_REQUIRED=1`.
//!
//! On wasm32 it embeds only `BIZ UDPGothic` Regular, the `Arab`, `Geor` and `Taml` faces and the
//! `Thai` Regular faces (about 6.4 MB), to keep the web build within hosting limits (Cloudflare
//! Pages: 25 MiB per file). The web build has no system fonts, so these are its only fallback for
//! Japanese, Arabic-script, Georgian, Tamil and Thai text.

use std::fmt::Write as _;
use std::path::PathBuf;

#[path = "build/web_fonts.rs"]
mod web_fonts;

fn main() {
    println!("cargo::rerun-if-env-changed=CRAFT_FONTS_DIR");
    println!("cargo::rerun-if-env-changed=CRAFT_FONTS_REQUIRED");
    println!("cargo::rerun-if-changed=web-fonts.txt");
    println!("cargo::rerun-if-changed=build/web_fonts.rs");
    let required = std::env::var_os("CRAFT_FONTS_REQUIRED").is_some();
    let dir = std::env::var_os("CRAFT_FONTS_DIR").filter(|d| !d.is_empty()).map(|d| from_workspace(PathBuf::from(d)));
    let mut src = String::from("pub static CRAFT_FONTS: &[CraftFont] = &[\n");
    if let Some(dir) = &dir {
        match craft_fonts(dir) {
            Ok(entries) => src.push_str(&entries),
            Err(e) if required => {
                println!("cargo::error=CRAFT_FONTS_DIR={}: {}", one_line(&dir.display().to_string()), one_line(&e));
            }
            Err(e) => {
                println!("cargo::warning=building without craft-fonts: CRAFT_FONTS_DIR={}: {}", one_line(&dir.display().to_string()), one_line(&e));
            }
        }
    }
    src.push_str("];\n");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let out = out_dir.join("craft_fonts.rs");
    if let Err(e) = std::fs::write(&out, src) {
        println!("cargo::error=writing {}: {e}", out.display());
    }
    if craft_fonts_build::target_is_wasm()
        && let Err(e) = write_served_fonts(dir.as_deref(), required, &out_dir)
    {
        println!("cargo::error={e}");
    }
}

/// A relative `CRAFT_FONTS_DIR` is resolved from the workspace root (matching `xtask web-fonts`),
/// not from this crate's directory where build scripts run.
fn from_workspace(dir: PathBuf) -> PathBuf {
    if dir.is_absolute() {
        return dir;
    }
    let crate_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    crate_dir.join("../..").join(dir)
}

/// Write `craft_fonts_served.rs` for wasm32 builds: the `demand` faces listed in `web-fonts.txt`
/// from `CRAFT_FONTS_DIR`, served under `fonts/ui/`. Empty slice when `CRAFT_FONTS_DIR` is unset.
fn write_served_fonts(dir: Option<&std::path::Path>, required: bool, out_dir: &std::path::Path) -> Result<(), String> {
    let list_path = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default()).join("web-fonts.txt");
    let list = std::fs::read_to_string(&list_path).map_err(|e| format!("{}: {e}", list_path.display()))?;
    let faces: Vec<(String, String)> =
        web_fonts::parse_list(&list)?.into_iter().filter(|e| e.demand).map(|e| (e.family.to_owned(), e.style.to_owned())).collect();
    let embed = craft_fonts_build::Embed::new().required(required);
    let embed = match dir {
        Some(dir) => embed.dir(dir),
        None => embed,
    };
    embed
        .filter(move |f| faces.iter().any(|(family, style)| f.family == *family && f.style == *style))
        .serve(out_dir.join("served"), "fonts/ui/")
        .write("craft_fonts_served.rs")
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Family-name prefixes AGENTS.md bars (no Adobe fonts, ever): Adobe's Source families and Noto
/// CJK, which is Source Han under another name. `src/craft_fonts.rs` tests the same list.
const BARRED_FAMILIES: [&str; 5] = ["Source Han", "Source Serif", "Source Sans", "Noto Sans CJK", "Noto Serif CJK"];

/// One `CraftFont { .. }` initialiser per manifest line, in manifest order.
fn craft_fonts(dir: &std::path::Path) -> Result<String, String> {
    let manifest = dir.join("fonts/manifest.txt");
    rerun_if_changed(&manifest)?;
    // Resolve the checkout root once so every manifest file can be confined inside it.
    let root = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    // The manifest itself is confined too (a symlink in the checkout can't point it elsewhere), must
    // be a regular file, and is read through a limit so `/dev/zero` can't fill memory.
    let text = read_manifest(&resolve_font(&root, "fonts/manifest.txt")?)?;
    let wasm = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32");
    let mut out = String::new();
    for (n, line) in text.lines().enumerate().map(|(n, l)| (n + 1, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split(" | ").map(str::trim).collect();
        // The line's text is not repeated: it comes from the checkout and goes to the build output.
        let [family, style, file, scripts, ..] = f.as_slice() else {
            return Err(format!("malformed manifest line {n}"));
        };
        if BARRED_FAMILIES.iter().any(|barred| family.starts_with(barred)) {
            println!("cargo::warning=craft-fonts: not embedding {family} {style} (AGENTS.md: no Adobe fonts)");
            continue;
        }
        let has = |script: &str| scripts.split(',').any(|s| s.trim() == script);
        let web_face =
            (*family == "BIZ UDPGothic" && *style == "Regular") || has("Arab") || has("Geor") || has("Taml") || (has("Thai") && *style == "Regular");
        if wasm && !web_face {
            continue;
        }
        let path = resolve_font(&root, file)?;
        rerun_if_changed(&path)?;
        let scripts: Vec<String> = scripts.split(',').map(|s| format!("{:?}", s.trim())).collect();
        let _ = writeln!(
            out,
            "    CraftFont {{ family: {family:?}, style: {style:?}, scripts: &[{}], bytes: include_bytes!({:?}) }},",
            scripts.join(", "),
            path.display().to_string(),
        );
    }
    Ok(out)
}

/// The most a manifest may hold; the real one is a few KiB.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;

/// Read the regular file `path` as text, at most [`MAX_MANIFEST_BYTES`].
fn read_manifest(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read as _;
    // stat never blocks, but opening a FIFO with no writer does, so refuse non-regular files first.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let mut text = String::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_string(&mut text).map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(format!("{}: larger than {MAX_MANIFEST_BYTES} bytes", path.display()));
    }
    Ok(text)
}

/// Resolve a manifest `file` field to a real path *confined to the checkout* `root` (CWE-22).
///
/// The field is rejected if it is absolute or contains a parent (`..`) component, and the
/// canonicalised result must still live inside `root`, so a crafted manifest or a symlink in the
/// checkout cannot make the generated `include_bytes!` read an arbitrary file on the build host.
fn resolve_font(root: &std::path::Path, file: &str) -> Result<PathBuf, String> {
    let rel = std::path::Path::new(file);
    if rel.is_absolute() || rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(format!("{file}: manifest paths must be relative and stay inside the checkout"));
    }
    let path = root.join(rel).canonicalize().map_err(|e| format!("{file}: {e}"))?;
    if !path.starts_with(root) {
        return Err(format!("{file}: resolves outside the craft-fonts checkout"));
    }
    Ok(path)
}

/// Collapse CR/LF in a diagnostic derived from checkout contents to a single space, so it cannot
/// introduce an additional Cargo directive on the newline-delimited build-script stream (CWE-74).
fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// Emit a `cargo::rerun-if-changed` directive for `path`, refusing paths that contain a line
/// separator (CWE-74): Cargo's build-script protocol is newline-delimited, so a path with an
/// embedded CR/LF could smuggle an extra directive such as `cargo::rustc-env=OUT_DIR=…`.
fn rerun_if_changed(path: &std::path::Path) -> Result<(), String> {
    let shown = path.display().to_string();
    if shown.contains(['\n', '\r']) {
        return Err(format!("{shown:?}: path contains a line separator"));
    }
    println!("cargo::rerun-if-changed={shown}");
    Ok(())
}
