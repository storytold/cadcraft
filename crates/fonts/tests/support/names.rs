//! A font file with only a naming table (Windows English family and style names), built in code
//! for tests that list fonts by family and style without a font file in the repository.
//!
//! Test-only, and shared: the engine's `-STYLE` tests (`crates/engine/tests/it/textstyle_cli.rs`),
//! the Text Style dialog's tests (`crates/ui-egui/tests/it/textstyle_dialog.rs`) and the font
//! folder test here each include this file with `#[path]`, as `sfnt.rs` beside it is shared.

/// A font file naming `family` and `style`, with no glyphs.
pub fn font_with_names(family: &str, style: &str) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut recs = Vec::new();
    for (id, s) in [(1u16, family), (2, style)] {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for v in [3u16, 1, 0x0409, id, bytes.len() as u16, strings.len() as u16] {
            recs.extend_from_slice(&v.to_be_bytes());
        }
        strings.extend(bytes);
    }
    let mut name = Vec::new();
    for v in [0u16, 2, (6 + recs.len()) as u16] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    name.extend(recs);
    name.extend(strings);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for v in [1u16, 16, 0, 0] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(b"name");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&28u32.to_be_bytes());
    out.extend_from_slice(&(name.len() as u32).to_be_bytes());
    out.extend(name);
    out
}
