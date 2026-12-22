//! `cargo xtask web-fonts`: the Trunk `post_build` hook (`apps/cadcraft-web/Trunk.toml`).
//! Publishes the craft-fonts faces listed in `crates/fonts/web-fonts.txt` from `$CRAFT_FONTS_DIR`
//! into `$TRUNK_STAGING_DIR/fonts/ui/` using the same `craft_fonts_build::Embed::serve` call as
//! `crates/fonts/build.rs`, so URLs, integrity hashes and licences match `SERVED_FONTS`.
//!
//! A no-op without `CRAFT_FONTS_DIR`. A listed face the checkout lacks (an older craft-fonts) is
//! left out with a warning rather than an error.

use std::path::{Path, PathBuf};

use craft_fonts_build::Embed;

#[path = "../../crates/fonts/build/web_fonts.rs"]
mod list;

/// The hook: reads `CRAFT_FONTS_DIR` and Trunk's `TRUNK_STAGING_DIR`.
pub fn run(root: &Path) -> Result<(), String> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    run_with(root, var("CRAFT_FONTS_DIR"), var("TRUNK_STAGING_DIR"))
}

fn run_with(root: &Path, craft_fonts: Option<PathBuf>, staging: Option<PathBuf>) -> Result<(), String> {
    let Some(dir) = craft_fonts else { return Ok(()) };
    // Relative like build.rs: from the workspace root, not the directory Trunk runs hooks in.
    let dir = if dir.is_absolute() { dir } else { root.join(dir) };
    let staging = staging.ok_or("TRUNK_STAGING_DIR is unset: run this as the Trunk post_build hook")?;
    let published = publish(&root.join("crates/fonts/web-fonts.txt"), &dir, &staging)?;
    println!("web-fonts: published {published} interface font(s) into {}", staging.join("fonts/ui").display());
    Ok(())
}

/// Publish the `demand` faces listed in `list_path` from `dir` into `site/fonts/ui/` with their
/// licences beside them. Returns how many faces were written.
fn publish(list_path: &Path, dir: &Path, site: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(list_path).map_err(|e| format!("{}: {e}", list_path.display()))?;
    let faces: Vec<(String, String)> =
        list::parse_list(&text)?.into_iter().filter(|e| e.demand).map(|e| (e.family.to_owned(), e.style.to_owned())).collect();
    if faces.is_empty() {
        return Ok(0);
    }
    let out_dir = site.join("fonts/ui");
    let scratch = std::env::temp_dir().join(format!("cadcraft-web-fonts-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&scratch);
    let table = scratch.join("served.rs");
    let written = Embed::new()
        .dir(dir)
        .filter(move |f| faces.iter().any(|(family, style)| f.family == *family && f.style == *style))
        .serve(&out_dir, "fonts/ui/")
        .write(&table)
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(written.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_craft_fonts_the_hook_does_nothing() {
        let site = std::env::temp_dir().join(format!("cadcraft-web-fonts-noop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&site);
        run_with(Path::new("/nonexistent"), None, Some(site.clone())).unwrap();
        assert!(!site.exists());
    }

    #[test]
    fn empty_list_publishes_nothing() {
        let base = std::env::temp_dir().join(format!("cadcraft-web-fonts-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let list = base.join("web-fonts.txt");
        std::fs::write(&list, "# empty\n").unwrap();
        let count = publish(&list, &base, &base.join("site")).unwrap();
        assert_eq!(count, 0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
