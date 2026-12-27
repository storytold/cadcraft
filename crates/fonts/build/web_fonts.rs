//! Parser for `crates/fonts/web-fonts.txt` (the craft-fonts faces web builds serve on demand
//! under `fonts/ui/`). Shared by `crates/fonts/build.rs` and `xtask/src/web_fonts.rs` via
//! `#[path]`, so it has no dependencies.

/// One line of `web-fonts.txt`: `when | family | style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed<'a> {
    /// `demand` (fetched when the interface needs a character of one of the face's scripts).
    pub demand: bool,
    pub family: &'a str,
    pub style: &'a str,
}

/// Parse `web-fonts.txt`. Blank lines and `#` comments are skipped; line numbers are 1-based.
pub fn parse_list(text: &str) -> Result<Vec<Listed<'_>>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split(" | ").map(str::trim).collect();
        let [when, family, style] = fields.as_slice() else {
            return Err(format!("web-fonts.txt line {}: expected `when | family | style`", i + 1));
        };
        let demand = match *when {
            "demand" => true,
            other => return Err(format!("web-fonts.txt line {}: `{other}` is not demand", i + 1)),
        };
        if family.is_empty() || style.is_empty() {
            return Err(format!("web-fonts.txt line {}: empty family or style", i + 1));
        }
        out.push(Listed { demand, family, style });
    }
    Ok(out)
}
