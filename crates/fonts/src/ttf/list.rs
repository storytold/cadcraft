//! The installed and registered fonts by family and style, as a font picker lists them. Only
//! each file's table directory and naming table are read, so listing every installed font is
//! cheap; the installed fonts are listed once per font set (again after a font-folder change or
//! rescan, see [`super::generation`]).

#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, PoisonError};

use skrifa::raw::tables::name::{Name, NameId};
use skrifa::raw::{FontData, FontRead};

use super::{Source, face_file_name, file_stem_key, lock, norm};

/// A font face a text style can name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontEntry {
    /// The family ("Arial"): the typographic family when the font names one.
    pub family: String,
    /// The style within the family ("Regular", "Bold Italic").
    pub style: String,
    /// What a text style stores to use this face: its file name ("arialbd.ttf"), or
    /// `"bundle.ttc#1"` for a nonzero face inside a font collection.
    pub file: String,
}

/// Family, subfamily, and normalized lookup aliases extracted from one face's `name` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ParsedFaceName {
    pub(super) family: String,
    pub(super) style: String,
    pub(super) aliases: Vec<String>,
}

/// Faces listed at most, and the longest family or style name kept.
const MAX_ENTRIES: usize = 5000;
const MAX_NAME_CHARS: usize = 128;
/// Bounds on what is read of one file: table records, and the naming table's size.
const MAX_TABLES: usize = 512;
const MAX_NAME_TABLE: usize = 1 << 20;

/// Every installed or registered font face (including all faces of `.ttc`/`.otc` collections),
/// by family then style (Regular, Italic, Bold, Bold Italic, then the rest by name). Fonts
/// without a usable naming table are left out.
pub fn installed_fonts() -> Vec<FontEntry> {
    /// The installed files' faces, with the font set's change count they were listed at.
    static INSTALLED: Mutex<Option<(u64, Arc<Vec<FontEntry>>)>> = Mutex::new(None);
    // Registered fonts (web builds, tests) have no file; installed files loaded so far are
    // listed from their paths. A font registered under an installed file's name overrides that
    // file, so the registered face is listed in its place.
    let (registered, overrides): (Vec<(String, Arc<Vec<u8>>)>, std::collections::HashSet<String>) = {
        let g = lock();
        let live: Vec<(String, Arc<Vec<u8>>)> = g
            .files
            .iter()
            .filter(|(k, _)| g.registered.contains(*k) || !g.paths.contains_key(*k))
            .map(|(k, b)| (g.stem_file_name(k), b.clone()))
            .collect();
        let overrides =
            g.files.keys().filter(|k| (g.registered.contains(*k) || !g.paths.contains_key(*k)) && g.paths.contains_key(*k)).cloned().collect();
        (live, overrides)
    };
    let generation = super::generation();
    let cached = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|(g, _)| *g == generation).map(|(_, v)| v.clone());
    let installed = cached.unwrap_or_else(|| {
        let mut paths: Vec<(String, Source, String)> = {
            let g = lock();
            g.paths
                .iter()
                .map(|(k, s)| {
                    let base = match s {
                        Source::File(path) => {
                            path.file_name().map(|f| f.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| g.stem_file_name(k))
                        }
                        Source::Static(_) => g.stem_file_name(k),
                    };
                    (k.clone(), s.clone(), base)
                })
                .collect()
        };
        paths.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = Vec::new();
        for (_stem, source, base) in paths {
            let faces = match source {
                Source::File(path) => file_faces(&path),
                Source::Static(bytes) => memory_faces(bytes),
            };
            for (idx, info) in faces {
                out.push(FontEntry { family: info.family, style: info.style, file: face_file_name(&base, idx) });
                if out.len() >= MAX_ENTRIES {
                    break;
                }
            }
            if out.len() >= MAX_ENTRIES {
                break;
            }
        }
        let out = Arc::new(out);
        *INSTALLED.lock().unwrap_or_else(PoisonError::into_inner) = Some((generation, out.clone()));
        out
    });
    let mut all: Vec<FontEntry> = installed.iter().filter(|e| !overrides.contains(&file_stem_key(&e.file))).cloned().collect();
    for (base, bytes) in registered {
        for (idx, info) in memory_faces(&bytes) {
            all.push(FontEntry { family: info.family, style: info.style, file: face_file_name(&base, idx) });
        }
    }
    sorted(all)
}

/// `entries` sorted, one per family and style (standalone / face-0 files win over collection
/// `#index` faces, then the first file listed wins).
fn sorted(mut entries: Vec<FontEntry>) -> Vec<FontEntry> {
    entries.sort_by(|a, b| {
        a.family
            .to_lowercase()
            .cmp(&b.family.to_lowercase())
            .then(style_rank(&a.style).cmp(&style_rank(&b.style)))
            .then(a.file.contains('#').cmp(&b.file.contains('#')))
            .then(a.file.cmp(&b.file))
    });
    entries.dedup_by(|a, b| a.family.eq_ignore_ascii_case(&b.family) && a.style.eq_ignore_ascii_case(&b.style));
    entries.truncate(MAX_ENTRIES);
    entries
}

/// Regular, Italic, Bold and Bold Italic first, as AutoCAD's Font Style list has them.
fn style_rank(style: &str) -> (usize, String) {
    let s = style.to_lowercase();
    let rank = ["regular", "italic", "bold", "bold italic"].iter().position(|r| *r == s).unwrap_or(4);
    (rank, s)
}

/// `(face_index, ParsedFaceName)` for every face of a font file on disk, opening non-blocking
/// and checking that it is a regular file within the size bound, reading only table directories
/// and naming tables.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn file_faces(path: &std::path::Path) -> Vec<(u32, ParsedFaceName)> {
    let Some(file) = super::open_regular_font_file(path) else { return Vec::new() };
    let mut reader = BufReader::with_capacity(4096, file);
    let mut read = |offset: u64, len: usize| -> Option<Vec<u8>> {
        reader.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    faces_from(&mut read)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn file_faces(_path: &std::path::Path) -> Vec<(u32, ParsedFaceName)> {
    Vec::new()
}

/// `(face_index, ParsedFaceName)` for every face of font bytes held in memory.
pub(super) fn memory_faces(bytes: &[u8]) -> Vec<(u32, ParsedFaceName)> {
    let mut read = |offset: u64, len: usize| -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        bytes.get(start..start.checked_add(len)?).map(<[u8]>::to_vec)
    };
    faces_from(&mut read)
}

/// `(face_index, ParsedFaceName)` for every face of an sfnt font or collection read through
/// `read(offset, len)`: the sfnt or collection header, the table records, then the naming tables.
pub(super) fn faces_from(read: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>) -> Vec<(u32, ParsedFaceName)> {
    let Some(head) = read(0, 12) else { return Vec::new() };
    if head.get(0..4) == Some(b"ttcf") {
        let Some(count) = be32(&head, 8).map(|c| c.min(super::MAX_FACES_PER_FILE)) else { return Vec::new() };
        let Some(byte_len) = usize::try_from(count).ok().and_then(|n| n.checked_mul(4)) else { return Vec::new() };
        let Some(offs) = read(12, byte_len) else { return Vec::new() };
        let mut out = Vec::new();
        for i in 0..count {
            let Some(off) = usize::try_from(i).ok().and_then(|k| be32(&offs, k * 4)).map(u64::from) else { break };
            if let Some(info) = sfnt_name(read, off, None) {
                out.push((i, info));
            }
        }
        out
    } else if let Some(info) = sfnt_name(read, 0, Some(&head)) {
        vec![(0, info)]
    } else {
        Vec::new()
    }
}

fn sfnt_name(read: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>, face: u64, pre_read_head: Option<&[u8]>) -> Option<ParsedFaceName> {
    let owned_dir;
    let dir: &[u8] = match pre_read_head {
        Some(h) => h,
        None => {
            owned_dir = read(face, 12)?;
            &owned_dir
        }
    };
    if !matches!(dir.get(0..4), Some(b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1")) {
        return None;
    }
    let tables = usize::from(be16(dir, 4)?).min(MAX_TABLES);
    let records = read(face.checked_add(12)?, tables.checked_mul(16)?)?;
    let (offset, len) = (0..tables).find_map(|i| {
        let r = records.get(i * 16..i * 16 + 16)?;
        (r.get(0..4)? == b"name").then(|| Some((be32(r, 8)?, be32(r, 12)?)))?
    })?;
    let len = usize::try_from(len).ok().filter(|l| *l > 0 && *l <= MAX_NAME_TABLE)?;
    parse_name_table(&read(u64::from(offset), len)?)
}

/// (family, style) of the first face of a font file read through `read(offset, len)`.
#[cfg(test)]
pub(super) fn names_from(read: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>) -> Option<(String, String)> {
    faces_from(read).into_iter().next().map(|(_, info)| (info.family, info.style))
}

#[cfg(test)]
fn memory_names(bytes: &[u8]) -> Option<(String, String)> {
    memory_faces(bytes).into_iter().next().map(|(_, info)| (info.family, info.style))
}

#[cfg(test)]
fn family_and_style(table: &[u8]) -> Option<(String, String)> {
    parse_name_table(table).map(|info| (info.family, info.style))
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Whether `s` is a valid font name for face identity (not a hidden dotfile, control sequence,
/// Private Use Area glyph, or the built-in stroke font, which is always offered separately).
pub(super) fn usable_font_name(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && !s.starts_with('.')
        && !s.eq_ignore_ascii_case(crate::BUILTIN_FONT)
        && s.chars().all(|c| !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c))
}

/// Whether `s` contains only printable ASCII characters (preferred for display names over
/// localized CJK/Hangul records when a face provides both).
fn is_ascii_display_name(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// The family, style and lookup aliases a naming table gives: the typographic family and
/// subfamily (IDs 16, 17) when present, else the family and subfamily (IDs 1, 2); English/ASCII
/// names preferred. Legacy names (IDs 1, 2) and full name (ID 4) are kept as lookup aliases.
fn parse_name_table(table: &[u8]) -> Option<ParsedFaceName> {
    let name = Name::read(FontData::new(table)).ok()?;
    let data = name.string_data();
    // Lower is better: ASCII before non-ASCII, then Windows English, Unicode, Mac English,
    // other Windows, anything else.
    let platform_rank = |platform: u16, language: u16| match (platform, language) {
        (3, 0x0409) => 0u8,
        (0, _) => 1,
        (1, 0) => 2,
        (3, _) => 3,
        _ => 4,
    };
    let best = |id: NameId| -> Option<String> {
        let mut found: Option<((u8, u8), String)> = None;
        for r in name.name_record().iter().filter(|r| r.name_id() == id) {
            let pr = platform_rank(r.platform_id(), r.language_id());
            let Ok(s) = r.string(data) else { continue };
            let s: String = s.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
            let s = s.trim();
            if s.is_empty() || s.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c)) {
                continue;
            }
            let rk = (u8::from(!is_ascii_display_name(s)), pr);
            if found.as_ref().is_some_and(|(k, _)| *k <= rk) {
                continue;
            }
            found = Some((rk, s.to_string()));
            if rk == (0, 0) {
                break;
            }
        }
        found.map(|(_, s)| s)
    };
    let typo_fam = best(NameId::TYPOGRAPHIC_FAMILY_NAME);
    let typo_sub = best(NameId::TYPOGRAPHIC_SUBFAMILY_NAME);
    let leg_fam = best(NameId::FAMILY_NAME);
    let leg_sub = best(NameId::SUBFAMILY_NAME);
    let full_name = best(NameId::FULL_NAME);

    // A face whose English/primary family name starts with `.` (macOS hidden system faces such as
    // `.Apple SD Gothic NeoI`) is skipped as a whole rather than falling back to another locale.
    let family = typo_fam.clone().or_else(|| leg_fam.clone()).filter(|f| usable_font_name(f))?;
    if leg_fam.as_deref().is_some_and(|f| f.starts_with('.')) {
        return None;
    }
    let style = if typo_fam.is_some() { typo_sub.or_else(|| leg_sub.clone()) } else { leg_sub.clone().or(typo_sub) }
        .filter(|s| usable_font_name(s))
        .unwrap_or_else(|| "Regular".into());

    let mut aliases = Vec::new();
    let mut push_alias = |raw: &str| {
        let n = norm(raw);
        if !n.is_empty() && !aliases.contains(&n) {
            aliases.push(n);
        }
    };
    if let Some(lf) = leg_fam.as_deref()
        && !lf.eq_ignore_ascii_case(&family)
    {
        push_alias(lf);
        if let Some(ls) = leg_sub.as_deref() {
            push_alias(&format!("{lf} {ls}"));
        }
    } else if let Some(ls) = leg_sub.as_deref()
        && !ls.eq_ignore_ascii_case(&style)
    {
        push_alias(&format!("{family} {ls}"));
    }
    if let Some(full) = full_name.as_deref() {
        push_alias(full);
    }

    Some(ParsedFaceName { family, style, aliases })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be16v(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }

    /// A naming table with Windows English records (platform 3, encoding 1, UTF-16BE).
    pub(crate) fn name_table(records: &[(u16, &str)]) -> Vec<u8> {
        let mut strings = Vec::new();
        let mut recs = Vec::new();
        for (id, s) in records {
            let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for v in [3u16, 1, 0x0409, *id, bytes.len() as u16, strings.len() as u16] {
                be16v(&mut recs, v);
            }
            strings.extend(bytes);
        }
        let mut t = Vec::new();
        for v in [0u16, records.len() as u16, (6 + recs.len()) as u16] {
            be16v(&mut t, v);
        }
        t.extend(recs);
        t.extend(strings);
        t
    }

    /// An sfnt with only a naming table, or a collection of one such face.
    pub(crate) fn font_with_names(records: &[(u16, &str)], collection: bool) -> Vec<u8> {
        let name = name_table(records);
        let base = if collection { 16u32 } else { 0 };
        let mut out = Vec::new();
        if collection {
            out.extend_from_slice(b"ttcf");
            out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(&base.to_be_bytes());
        }
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        for v in [1u16, 16, 0, 0] {
            be16v(&mut out, v);
        }
        out.extend_from_slice(b"name");
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&(base + 28).to_be_bytes());
        out.extend_from_slice(&(name.len() as u32).to_be_bytes());
        out.extend(name);
        out
    }

    fn read_from(bytes: &[u8]) -> impl FnMut(u64, usize) -> Option<Vec<u8>> + '_ {
        |offset, len| {
            let start = usize::try_from(offset).ok()?;
            bytes.get(start..start.checked_add(len)?).map(<[u8]>::to_vec)
        }
    }

    #[test]
    fn families_and_styles_come_from_the_naming_table() {
        let plain = font_with_names(&[(1, "Test Sans Semibold"), (2, "Regular"), (16, "Test Sans"), (17, "Semibold")], false);
        assert_eq!(names_from(&mut read_from(&plain)), Some(("Test Sans".into(), "Semibold".into())), "typographic names first");
        let old = font_with_names(&[(1, "Old Face"), (2, "Bold Italic")], true);
        assert_eq!(names_from(&mut read_from(&old)), Some(("Old Face".into(), "Bold Italic".into())), "a collection's first face");
        assert_eq!(memory_names(&font_with_names(&[(1, "In Memory")], false)), Some(("In Memory".into(), "Regular".into())));
        assert_eq!(names_from(&mut read_from(&font_with_names(&[(2, "Bold")], false))), None, "no family");
        // A hidden macOS-style face whose English name starts with `.` is excluded as a whole,
        // even when another localization carries a name without a leading dot.
        let mut recs = Vec::new();
        let mut strings = Vec::new();
        for (lang, id, s) in [(0x0409u16, 16u16, ".Hidden Face"), (0x0412, 16, "숨김"), (0x0409, 17, "Regular")] {
            let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for v in [3u16, 1, lang, id, bytes.len() as u16, strings.len() as u16] {
                be16v(&mut recs, v);
            }
            strings.extend(bytes);
        }
        let mut hidden = Vec::new();
        for v in [0u16, 3, (6 + recs.len()) as u16] {
            be16v(&mut hidden, v);
        }
        hidden.extend(recs);
        hidden.extend(strings);
        assert_eq!(family_and_style(&hidden), None, "hidden dot-prefixed face must not fall back to localized name");
    }

    #[test]
    fn styles_sort_as_autocad_lists_them() {
        let e = |family: &str, style: &str, file: &str| FontEntry { family: family.into(), style: style.into(), file: file.into() };
        let got = sorted(vec![
            e("b", "Bold", "bb.ttf"),
            e("B", "Light", "bl.ttf"),
            e("b", "Regular", "b.ttf"),
            e("a", "Regular", "a.ttf"),
            e("b", "Bold Italic", "bz.ttf"),
            e("B", "regular", "copy.ttf"),
            e("B", "Regular", "aa.ttc#1"),
            e("b", "Italic", "bi.ttf"),
        ]);
        let order: Vec<&str> = got.iter().map(|e| e.file.as_str()).collect();
        assert_eq!(order, ["a.ttf", "b.ttf", "bi.ttf", "bb.ttf", "bz.ttf", "bl.ttf"]);
    }

    #[test]
    fn hostile_font_files_never_panic() {
        let good = font_with_names(&[(1, "Fine")], true);
        let mut cases: Vec<Vec<u8>> = vec![Vec::new(), b"ttcf".to_vec(), vec![0xFF; 12], vec![0; 40]];
        for cut in [3, 12, 15, 20, 30, 40, good.len() - 1] {
            cases.push(good[..cut.min(good.len())].to_vec());
        }
        // A huge table count, a name table past the end, an absurd length.
        let mut many = good.clone();
        many[20..22].copy_from_slice(&u16::MAX.to_be_bytes());
        cases.push(many);
        let mut far = good.clone();
        far[36..40].copy_from_slice(&u32::MAX.to_be_bytes());
        cases.push(far);
        let mut long = good.clone();
        long[40..44].copy_from_slice(&u32::MAX.to_be_bytes());
        cases.push(long);
        let mut seed = 0x9E37_79B9u32;
        for _ in 0..200 {
            let mut b = good.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let i = seed as usize % b.len();
                b[i] = (seed >> 24) as u8;
            }
            cases.push(b);
        }
        for c in &cases {
            let _ = faces_from(&mut read_from(c));
            let _ = names_from(&mut read_from(c));
            let _ = memory_faces(c);
            let _ = memory_names(c);
            let _ = family_and_style(c);
        }
    }
}
