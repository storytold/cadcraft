//! Fonts a host serves next to the web app, fetched on demand (`fonts/manifest.txt`).
//!
//! The host lists them in `fonts/manifest.txt` next to `index.html`, in craft-fonts' manifest
//! format (`family | style | file | scripts | licence | licence file | sha256 | source`, with
//! `file` relative to the site root), so a craft-fonts checkout's `fonts/` folder works as it is
//! and any extra font needs one line.
//!
//! This module is the platform-independent part: parsing the manifest, validating relative paths
//! and SHA-256 Subresource Integrity values, keeping the catalog of served families/faces so font
//! menus list them straight away, and queueing faces (by canonical stem) to fetch when a text
//! style, MTEXT run, script fallback or browser language asks for them. The web shell
//! (`apps/cadcraft-web`) fetches the requested files and registers them with
//! [`crate::ttf::register_checked`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::ttf::FontEntry;

/// Maximum number of served font entries kept from a manifest (matches `ttf::list::MAX_ENTRIES`).
const MAX_SERVED_ENTRIES: usize = 5000;
/// Longest family or style name accepted from a manifest line.
const MAX_NAME_CHARS: usize = 128;

/// One font file listed in a host's `fonts/manifest.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServedFont {
    /// The family name (as in the font's naming table: `name` ID 16, else ID 1).
    pub family: String,
    /// The style within the family (`"Regular"`, `"Bold"`, …).
    pub style: String,
    /// Path relative to the site root, e.g. `fonts/vazirmatn/Vazirmatn-Regular.ttf`.
    pub file: String,
    /// ISO 15924 scripts the manifest lists for the file (`Arab`, `Jpan`, …); empty when absent.
    pub scripts: Vec<String>,
    /// Subresource Integrity value (`sha256-<base64>`) from the manifest's SHA-256 column, when
    /// present and valid: the browser rejects any other bytes.
    pub integrity: Option<String>,
}

impl ServedFont {
    /// Canonical font-table lookup key, matching [`crate::CraftFont::stem`]:
    /// `Vazirmatn` `Regular` → `vazirmatn-regular`.
    pub fn stem(&self) -> String {
        format!("{}-{}", self.family, self.style).chars().filter(|c| *c != ' ').flat_map(char::to_lowercase).collect()
    }

    /// The file name stored in a text style and listed in font pickers (`vazirmatn-regular.ttf`),
    /// matching registered faces in [`crate::ttf::installed_fonts`].
    pub fn entry_file(&self) -> String {
        format!("{}.ttf", self.stem())
    }

    /// Lower-case stem of the manifest's own `file` basename, e.g. `vazirmatn[wght]` for
    /// `fonts/vazirmatn/Vazirmatn[wght].ttf`.
    fn raw_file_stem(&self) -> Option<String> {
        let base = self.file.rsplit('/').next()?;
        let lower = base.to_ascii_lowercase();
        let stem = [".ttf", ".otf", ".ttc", ".otc"].iter().find_map(|ext| lower.strip_suffix(ext)).unwrap_or(&lower);
        (!stem.is_empty()).then(|| stem.to_string())
    }
}

/// Reads a manifest in craft-fonts' format: one font file per line, fields separated by ` | `
/// (`family | style | file | scripts | licence | licence file | sha256 | source`); `#` comments
/// and blank lines are ignored. Only family, style and file are required, so a line needs at
/// least `family | style | file` (an empty style defaults to `"Regular"`). Returns the accepted
/// fonts and, for each skipped line, a diagnostic reason.
pub fn parse_manifest(text: &str) -> (Vec<ServedFont>, Vec<String>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut fonts = Vec::new();
    let mut skipped = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let raw_fields: Vec<&str> = trimmed.split(" | ").collect();
        let f: Vec<&str> = raw_fields.iter().map(|s| s.trim()).collect();
        let raw_file = raw_fields.get(2).copied().unwrap_or("");
        let valid_file = raw_file == f.get(2).copied().unwrap_or("") && is_relative_path(raw_file);
        match f.as_slice() {
            [family, style, file, rest @ ..] if valid_name(family) && valid_style(style) && valid_file => {
                if fonts.len() >= MAX_SERVED_ENTRIES {
                    skipped.push(format!("{trimmed}: manifest entry limit ({MAX_SERVED_ENTRIES}) reached"));
                    continue;
                }
                let style = if style.is_empty() { "Regular" } else { *style };
                let scripts =
                    rest.first().map(|s| s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default();
                let integrity = rest.get(3).and_then(|sha| sri(sha));
                fonts.push(ServedFont { family: (*family).to_string(), style: style.to_string(), file: (*file).to_string(), scripts, integrity });
            }
            [_, _, _, ..] if !valid_file => skipped.push(format!("{trimmed}: the file must be a relative path inside the site")),
            _ => skipped.push(format!("{trimmed}: expected `family | style | file | …`")),
        }
    }
    (fonts, skipped)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS && !name.chars().any(char::is_control)
}

fn valid_style(style: &str) -> bool {
    style.chars().count() <= MAX_NAME_CHARS && !style.chars().any(char::is_control)
}

/// A relative path that stays inside the site: no scheme, no leading `/`, no `..` segment, no
/// query or fragment, no ASCII control characters or whitespace, and no percent-encoded control,
/// whitespace or separator characters.
pub fn is_relative_path(p: &str) -> bool {
    if p.is_empty()
        || p.starts_with('/')
        || p.bytes().any(|b| b <= b' ' || b == 0x7f || matches!(b, b'\\' | b'?' | b'#' | b':'))
        || !p.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
    {
        return false;
    }
    let b = p.as_bytes();
    let mut decoded = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let Some(hex) = p.get(i + 1..i + 3) else { return false };
            let Ok(byte) = u8::from_str_radix(hex, 16) else { return false };
            // Never allow encoded path syntax (including '%' for a second decode), ASCII
            // separators, or controls. High bytes are allowed only as valid UTF-8 below.
            if byte <= b' ' || byte == 0x7f || matches!(byte, b'%' | b'/' | b'\\' | b'.' | b'?' | b'#' | b':') {
                return false;
            }
            decoded.push(byte);
            i = i.saturating_add(2);
        } else {
            let Some(&byte) = b.get(i) else { return false };
            decoded.push(byte);
        }
        i = i.saturating_add(1);
    }
    std::str::from_utf8(&decoded).is_ok()
}

/// Canonical ISO 15924 script code if `script` is a fallback script served fonts can cover (those
/// outside the built-in Latin/Greek/Cyrillic coverage). Maps craft-fonts aliases (`Hang` → `Kore`,
/// `Hant-HK` → `Hant`).
fn canonical_fallback_script(script: &str) -> Option<&'static str> {
    match script {
        "Arab" => Some("Arab"),
        "Hebr" => Some("Hebr"),
        "Deva" => Some("Deva"),
        "Beng" => Some("Beng"),
        "Guru" => Some("Guru"),
        "Gujr" => Some("Gujr"),
        "Orya" => Some("Orya"),
        "Taml" => Some("Taml"),
        "Telu" => Some("Telu"),
        "Knda" => Some("Knda"),
        "Mlym" => Some("Mlym"),
        "Sinh" => Some("Sinh"),
        "Thai" => Some("Thai"),
        "Khmr" => Some("Khmr"),
        "Laoo" => Some("Laoo"),
        "Mymr" => Some("Mymr"),
        "Geor" => Some("Geor"),
        "Armn" => Some("Armn"),
        "Ethi" => Some("Ethi"),
        "Tibt" => Some("Tibt"),
        "Jpan" => Some("Jpan"),
        "Hans" => Some("Hans"),
        "Hant" | "Hant-HK" => Some("Hant"),
        "Kore" | "Hang" => Some("Kore"),
        _ => None,
    }
}

/// The script fallbacks in `fonts`: for each non-Latin fallback script, all families in manifest
/// order that list it, deduplicated, as `(script, families)` in order of first appearance.
pub fn script_fallbacks(fonts: &[ServedFont]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for f in fonts {
        for s in &f.scripts {
            let Some(code) = canonical_fallback_script(s) else { continue };
            if let Some((_, families)) = out.iter_mut().find(|(have, _)| have == code) {
                if !families.contains(&f.family) {
                    families.push(f.family.clone());
                }
            } else {
                out.push((code.to_string(), vec![f.family.clone()]));
            }
        }
    }
    out
}

/// Preferred CJK script order for shared Han ideographs, derived from the active UI locale.
pub fn han_order_for_language(language: &str) -> [&'static str; 4] {
    match language_script(language) {
        Some("Hans") => ["Hans", "Hant", "Jpan", "Kore"],
        Some("Hant") => ["Hant", "Hans", "Jpan", "Kore"],
        Some("Kore") => ["Kore", "Jpan", "Hans", "Hant"],
        _ => ["Jpan", "Hans", "Hant", "Kore"],
    }
}

/// Whether `c` is a shared Han (CJK Unified Ideograph) character.
fn is_han(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2EBEF | 0x2F800..=0x2FA1F | 0x30000..=0x323AF
    )
}

/// The fallback script of `c`, or `None` for characters the built-in fonts cover. Shared Han
/// ideographs take the first script in `han_order`.
pub fn script_of(c: char, han_order: &[&'static str; 4]) -> Option<&'static str> {
    if is_han(c) {
        return Some(han_order[0]);
    }
    Some(match c as u32 {
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => "Jpan",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF | 0xD7B0..=0xD7FF => "Kore",
        0x3100..=0x312F | 0x31A0..=0x31BF => "Hant",
        0x0530..=0x058F | 0xFB13..=0xFB17 => "Armn",
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => "Hebr",
        0x0600..=0x06FF | 0x0750..=0x077F | 0x0870..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF | 0x1EE00..=0x1EEFF => "Arab",
        0x0900..=0x097F | 0xA8E0..=0xA8FF => "Deva",
        0x0980..=0x09FF => "Beng",
        0x0A00..=0x0A7F => "Guru",
        0x0A80..=0x0AFF => "Gujr",
        0x0B00..=0x0B7F => "Orya",
        0x0B80..=0x0BFF => "Taml",
        0x0C00..=0x0C7F => "Telu",
        0x0C80..=0x0CFF => "Knda",
        0x0D00..=0x0D7F => "Mlym",
        0x0D80..=0x0DFF => "Sinh",
        0x0E00..=0x0E7F => "Thai",
        0x0E80..=0x0EFF => "Laoo",
        0x0F00..=0x0FFF => "Tibt",
        0x1000..=0x109F | 0xA9E0..=0xA9FF | 0xAA60..=0xAA7F => "Mymr",
        0x10A0..=0x10FF | 0x1C90..=0x1CBF | 0x2D00..=0x2D2F => "Geor",
        0x1200..=0x139F | 0x2D80..=0x2DDF | 0xAB00..=0xAB2F => "Ethi",
        0x1780..=0x17FF | 0x19E0..=0x19FF => "Khmr",
        _ => return None,
    })
}

/// The fallback script a BCP 47 language tag (`ar-EG`, `fa-IR`, `zh-Hant-TW`, …) is written in,
/// if any.
pub fn language_script(tag: &str) -> Option<&'static str> {
    let tag = tag.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = tag.split('-');
    let lang = parts.next()?;
    // RFC 5646: a singleton starts extensions/private use; their values do not choose the script.
    let rest: Vec<&str> = parts.take_while(|part| part.len() != 1).collect();
    Some(match lang {
        "ar" | "fa" | "ur" | "ps" | "ckb" | "sd" | "ug" => "Arab",
        "he" | "iw" | "yi" => "Hebr",
        "hi" | "mr" | "ne" | "sa" => "Deva",
        "bn" | "as" => "Beng",
        "pa" if rest.contains(&"arab") => "Arab",
        "pa" => "Guru",
        "gu" => "Gujr",
        "or" => "Orya",
        "ta" => "Taml",
        "te" => "Telu",
        "kn" => "Knda",
        "ml" => "Mlym",
        "si" => "Sinh",
        "th" => "Thai",
        "km" => "Khmr",
        "lo" => "Laoo",
        "my" => "Mymr",
        "ka" => "Geor",
        "hy" => "Armn",
        "am" | "ti" => "Ethi",
        "bo" | "dz" => "Tibt",
        "ja" => "Jpan",
        "ko" => "Kore",
        // An explicit script takes precedence over regional defaults.
        "zh" if rest.contains(&"hans") => "Hans",
        "zh" if rest.iter().any(|r| matches!(*r, "hant" | "tw" | "hk" | "mo")) => "Hant",
        "zh" => "Hans",
        _ => return None,
    })
}

/// The Subresource Integrity value (`sha256-<base64>`) for a 64-digit hex SHA-256.
fn sri(hex: &str) -> Option<String> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, slot) in bytes.iter_mut().enumerate() {
        let pair = hex.get(2 * i..2 * i + 2)?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(format!("sha256-{}", base64_standard(&bytes)))
}

/// Standard RFC 4648 base64 encoding with `=` padding.
fn base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let Some(&b0) = chunk.first() else { continue };
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

/// Lower-case, without spaces, hyphens and underscores (matches `ttf::norm`).
fn norm(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).flat_map(char::to_lowercase).collect()
}

struct Entry {
    family: String,
    style: String,
    stem: String,
    entry_file: String,
    norm_family: String,
    norm_stem: String,
    raw_file_stem: Option<String>,
}

struct State {
    entries: Vec<Entry>,
    /// Families the host can serve, in order of first appearance.
    families: Vec<String>,
    /// Script fallbacks `(script, families)`: manifest families per script in order of first
    /// appearance.
    fallbacks: Vec<(String, Vec<String>)>,
    /// Canonical face stems requested and not yet taken by [`take_requests`].
    requested: Vec<String>,
    /// Canonical face stems whose download retries are exhausted.
    failed: Vec<String>,
    /// Preferred CJK script order for shared Han ideographs.
    han_order: [&'static str; 4],
}

static HAS_SERVED: AtomicBool = AtomicBool::new(false);

static STATE: Mutex<State> = Mutex::new(State {
    entries: Vec::new(),
    families: Vec::new(),
    fallbacks: Vec::new(),
    requested: Vec::new(),
    failed: Vec::new(),
    han_order: ["Jpan", "Hans", "Hant", "Kore"],
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fast lock-free check used on the hot font-lookup paths when no host manifest has been loaded.
pub(crate) fn has_any() -> bool {
    HAS_SERVED.load(Ordering::Acquire)
}

/// Adds fonts parsed from a host's `fonts/manifest.txt`: lists their families and styles in font
/// menus straight away, records their script fallbacks, and invalidates cached font lookups so
/// already-open drawings request any served fonts they use.
pub fn add_fonts(fonts: &[ServedFont]) {
    let changed = {
        let mut s = state();
        let before_entries = s.entries.len();
        let mut accepted = Vec::new();
        let mut fallback_changed = false;
        for f in fonts {
            let stem = f.stem();
            if s.entries.iter().any(|e| e.stem == stem) {
                continue;
            }
            s.failed.retain(|failed_stem| failed_stem != &stem);
            if !s.families.contains(&f.family) {
                s.families.push(f.family.clone());
            }
            let entry_file = f.entry_file();
            let norm_family = norm(&f.family);
            let norm_stem = norm(&stem);
            let raw_file_stem = f.raw_file_stem();
            s.entries.push(Entry { family: f.family.clone(), style: f.style.clone(), stem, entry_file, norm_family, norm_stem, raw_file_stem });
            accepted.push(f.clone());
        }
        for (code, new_families) in script_fallbacks(&accepted) {
            if let Some((_, families)) = s.fallbacks.iter_mut().find(|(have, _)| have == &code) {
                for family in new_families {
                    if !families.contains(&family) {
                        families.push(family);
                        fallback_changed = true;
                    }
                }
            } else {
                s.fallbacks.push((code, new_families));
                fallback_changed = true;
            }
        }
        let any = !s.entries.is_empty();
        HAS_SERVED.store(any, Ordering::Release);
        s.entries.len() != before_entries || fallback_changed
    };
    if changed {
        crate::ttf::notify_served_changed();
    }
}

/// Marks a served face's canonical stem as terminally failed after download retries are exhausted.
/// Removes any queued request for it, skips it when choosing fallback or family download
/// candidates, and invalidates cached font lookups so the next render tries the next sibling or
/// fallback family.
pub fn mark_failed(stem: &str) {
    if !has_any() {
        return;
    }
    let changed = {
        let mut s = state();
        let k = crate::ttf::key(stem);
        let Some(canonical) = s.entries.iter().find(|e| e.stem == k).map(|e| e.stem.clone()) else {
            return;
        };
        s.requested.retain(|r| r != &canonical);
        if s.failed.contains(&canonical) {
            false
        } else {
            s.failed.push(canonical);
            true
        }
    };
    if changed {
        crate::ttf::notify_served_changed();
    }
}

/// Whether `stem` has been marked terminally failed via [`mark_failed`].
pub fn is_failed(stem: &str) -> bool {
    if !has_any() {
        return false;
    }
    let k = crate::ttf::key(stem);
    state().failed.iter().any(|f| f == &k)
}

/// Removes `stem` from the terminally failed set (e.g. once registered successfully).
pub(crate) fn clear_failed(stem: &str) {
    if !has_any() {
        return;
    }
    let k = crate::ttf::key(stem);
    state().failed.retain(|f| f != &k);
}

/// Updates the CJK Han script preference from the active UI language (`"zh"`, `"zh-TW"`, `"ko"`, …).
pub fn set_ui_language(language: &str) {
    let next = han_order_for_language(language);
    let changed = {
        let mut s = state();
        if s.han_order == next {
            false
        } else {
            s.han_order = next;
            !s.entries.is_empty()
        }
    };
    if changed {
        crate::ttf::notify_served_changed();
    }
}

/// Families the host can serve, downloaded or not.
pub fn families() -> Vec<String> {
    if !has_any() {
        return Vec::new();
    }
    state().families.clone()
}

/// Font menu entries for every face in the served catalog (`(stem, FontEntry)`).
pub(crate) fn font_entries() -> Vec<(String, FontEntry)> {
    if !has_any() {
        return Vec::new();
    }
    state()
        .entries
        .iter()
        .map(|e| (e.stem.clone(), FontEntry { family: e.family.clone(), style: e.style.clone(), file: e.entry_file.clone() }))
        .collect()
}

/// Matches a normalised font lookup key (`ttf::key(name)`) to a served entry, preferring the exact
/// stem or file stem over a family-level match (and non-failed Regular when matching by file stem
/// or family).
fn find_entry<'a>(entries: &'a [Entry], k: &str, failed: &[String]) -> Option<&'a Entry> {
    let want = norm(k);
    if want.is_empty() {
        return None;
    }
    entries
        .iter()
        .find(|e| e.stem == k)
        .or_else(|| entries.iter().find(|e| e.norm_stem == want))
        .or_else(|| {
            entries
                .iter()
                .filter(|e| e.raw_file_stem.as_deref() == Some(k))
                .min_by_key(|e| (failed.contains(&e.stem), !e.style.eq_ignore_ascii_case("Regular")))
        })
        .or_else(|| {
            entries
                .iter()
                .filter(|e| e.norm_family == want || format!("{}regular", e.norm_family) == want)
                .min_by_key(|e| (failed.contains(&e.stem), !e.style.eq_ignore_ascii_case("Regular")))
        })
}

/// Preferred non-failed default face stem for `family` (Regular when present, else first in
/// manifest order).
fn preferred_stem_for_family(entries: &[Entry], family: &str, failed: &[String]) -> Option<String> {
    entries
        .iter()
        .filter(|e| e.family == family && !failed.contains(&e.stem))
        .min_by_key(|e| !e.style.eq_ignore_ascii_case("Regular"))
        .map(|e| e.stem.clone())
}

/// Whether `stem` is a canonical stem in the served catalog.
pub(crate) fn has_stem(stem: &str) -> bool {
    has_any() && state().entries.iter().any(|e| e.stem == stem)
}

/// The manifest `(family, style)` recorded for canonical `stem`, if `stem` is a served entry.
pub(crate) fn family_and_style_for_stem(stem: &str) -> Option<(String, String)> {
    if !has_any() {
        return None;
    }
    state().entries.iter().find(|e| e.stem == stem).map(|e| (e.family.clone(), e.style.clone()))
}

/// Whether `name` matches any served font by family, `family style`, or file stem.
pub(crate) fn has_name(name: &str) -> bool {
    if !has_any() {
        return false;
    }
    let k = crate::ttf::key(name);
    let s = state();
    find_entry(&s.entries, &k, &s.failed).is_some()
}

/// Canonical registered stem for a lookup key `k` when `k` names a served face (including its
/// original manifest file stem such as `vazirmatn[wght]`).
pub(crate) fn stem_for_key(k: &str) -> Option<String> {
    if !has_any() {
        return None;
    }
    let s = state();
    find_entry(&s.entries, k, &s.failed).map(|e| e.stem.clone())
}

/// Queues the canonical stem of the served face matching lookup key `k` (`ttf::key(name)`), if any
/// and not already terminally failed.
pub(crate) fn request_for_key(k: &str) {
    if !has_any() {
        return;
    }
    let mut s = state();
    let Some(stem) = find_entry(&s.entries, k, &s.failed).map(|e| e.stem.clone()) else {
        return;
    };
    if s.failed.contains(&stem) {
        return;
    }
    if !s.requested.contains(&stem) {
        s.requested.push(stem);
    }
}

/// Asks for the served face matching `name` (canonical stem, file name, `family style`, or family
/// name, preferring Regular) to be fetched. Unknown names are ignored; repeated requests before
/// [`take_requests`] are deduplicated.
pub fn request(name: &str) {
    if !has_any() {
        return;
    }
    let k = crate::ttf::key(name);
    request_for_key(&k);
}

fn family_stems(entries: &[Entry], family: &str, failed: &[String]) -> (Vec<String>, bool) {
    let mut stems: Vec<(bool, usize, String)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.family == family)
        .map(|(idx, e)| (!e.style.eq_ignore_ascii_case("Regular"), idx, e.stem.clone()))
        .collect();
    stems.sort();
    let mut had_failed = false;
    let mut usable = Vec::with_capacity(stems.len());
    for (_, _, stem) in stems {
        if failed.contains(&stem) {
            had_failed = true;
        } else {
            usable.push(stem);
        }
    }
    (usable, had_failed)
}

/// Candidate served canonical stems for `c`'s script fallback families, with Regular style ordered
/// first within each family and terminally failed stems skipped. When a family has no failed faces,
/// later families for the same script are not included so missing glyphs do not trigger downloads
/// across every font in the manifest.
pub(crate) fn fallback_for_char(c: char) -> Option<Vec<String>> {
    if !has_any() {
        return None;
    }
    let s = state();
    if s.fallbacks.is_empty() {
        return None;
    }
    let scripts: Vec<&str> = if is_han(c) { s.han_order.to_vec() } else { vec![script_of(c, &s.han_order)?] };
    let mut out = Vec::new();
    for script in scripts {
        let Some((_, families)) = s.fallbacks.iter().find(|(have, _)| have == script) else {
            continue;
        };
        for family in families {
            let (usable, had_failed) = family_stems(&s.entries, family, &s.failed);
            out.extend(usable);
            if !had_failed && !out.is_empty() {
                return Some(out);
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    None
}

/// Asks up front for the default (Regular) face stem of each fallback family matching the scripts
/// `languages` (the browser's `navigator.languages` and the interface language) are written in.
pub fn request_for_languages<'a>(languages: impl IntoIterator<Item = &'a str>) {
    if !has_any() {
        return;
    }
    let mut s = state();
    if s.fallbacks.is_empty() {
        return;
    }
    let mut stems = Vec::new();
    for script in languages.into_iter().filter_map(language_script) {
        let Some((_, families)) = s.fallbacks.iter().find(|(have, _)| have == script) else {
            continue;
        };
        if let Some(stem) = families.iter().find_map(|family| preferred_stem_for_family(&s.entries, family, &s.failed)) {
            stems.push(stem);
        }
    }
    for stem in stems {
        if !s.requested.contains(&stem) {
            s.requested.push(stem);
        }
    }
}

/// The canonical face stems requested since the last call.
pub fn take_requests() -> Vec<String> {
    if !has_any() {
        return Vec::new();
    }
    std::mem::take(&mut state().requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_craft_fonts_manifest_lines() {
        let text = "\u{feff}# Font manifest for the Crafting Apps.\n\
            \n\
            BIZ UDPGothic | Regular | fonts/biz-ud-pgothic/BIZUDPGothic-Regular.ttf | Jpan,Latn | OFL-1.1 | fonts/biz-ud-pgothic/OFL.txt | 258d | https://example.org\n\
            Open Sans | Regular | fonts/open-sans/OpenSans[wdth,wght].ttf\n\
            Vazirmatn |  | fonts/vazirmatn/Vazirmatn-Regular.ttf | Arab\n";
        let (fonts, skipped) = parse_manifest(text);
        assert_eq!(
            fonts,
            [
                ServedFont {
                    family: "BIZ UDPGothic".into(),
                    style: "Regular".into(),
                    file: "fonts/biz-ud-pgothic/BIZUDPGothic-Regular.ttf".into(),
                    scripts: vec!["Jpan".into(), "Latn".into()],
                    integrity: None, // "258d" is not a 64-hex SHA-256
                },
                ServedFont {
                    family: "Open Sans".into(),
                    style: "Regular".into(),
                    file: "fonts/open-sans/OpenSans[wdth,wght].ttf".into(),
                    scripts: vec![],
                    integrity: None,
                },
                ServedFont {
                    family: "Vazirmatn".into(),
                    style: "Regular".into(),
                    file: "fonts/vazirmatn/Vazirmatn-Regular.ttf".into(),
                    scripts: vec!["Arab".into()],
                    integrity: None,
                },
            ]
        );
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    #[test]
    fn skips_malformed_lines_and_paths_outside_the_site() {
        let text = "Lato | Regular\n\
            | Regular | fonts/x.ttf\n\
            A | Regular | /fonts/a.ttf\n\
            B | Regular | ../b.ttf\n\
            C | Regular | fonts/../../c.ttf\n\
            D | Regular | https://example.org/d.ttf\n\
            E | Regular | fonts//e.ttf\n\
            F | Regular | fonts\\f.ttf\n\
            G | Regular | fonts/g.ttf?v=1\n\
            H | Regular | fonts/h.ttf#frag\n\
            Lato | Bold | fonts/lato/Lato-Bold.ttf\n";
        let (fonts, skipped) = parse_manifest(text);
        assert_eq!(
            fonts,
            [ServedFont { family: "Lato".into(), style: "Bold".into(), file: "fonts/lato/Lato-Bold.ttf".into(), scripts: vec![], integrity: None }]
        );
        assert_eq!(skipped.len(), 10, "{skipped:?}");
    }

    #[test]
    fn rejects_encoded_path_separators_and_malformed_escapes() {
        for path in [
            "fonts/%2e%2e/private.ttf",
            "fonts%2fprivate.ttf",
            "fonts%5cprivate.ttf",
            "fonts/%00.ttf",
            "fonts/a%7F.ttf",
            "fonts/%20.ttf",
            "fonts/%zz.ttf",
            "fonts/%2.ttf",
            "fonts/%C0%AF.ttf",
            "fonts/%25%32%65%25%32%65/private.ttf",
            "fonts/%C3%28.ttf",
        ] {
            assert!(!is_relative_path(path), "accepted {path}");
        }
        for path in ["fonts/OpenSans[wdth,wght].ttf", "fonts/é.ttf", "fonts/%C3%A9.ttf"] {
            assert!(is_relative_path(path), "rejected {path}");
        }
    }

    #[test]
    fn manifest_scripts_and_sha256_become_scripts_and_integrity() {
        // SHA-256 of empty bytes: well-known RFC 4648 / SRI test vector.
        let sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let (fonts, _) = parse_manifest(&format!("Vazirmatn | Regular | fonts/v/V.ttf | Arab,Latn | OFL-1.1 | fonts/v/OFL.txt | {sha} | src\n"));
        assert_eq!(fonts[0].scripts, ["Arab", "Latn"]);
        assert_eq!(fonts[0].integrity.as_deref(), Some("sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="));
        // Upper-case hex works too; non-hex is rejected.
        assert_eq!(sri(&sha.to_ascii_uppercase()).as_deref(), Some("sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="));
        assert!(sri(&format!("+f{}", "0".repeat(62))).is_none());
        assert!(sri(&"0".repeat(63)).is_none());
    }

    #[test]
    fn first_served_family_per_script_is_its_fallback() {
        let text = "Vazirmatn | Regular | fonts/v/Vazirmatn-Regular.ttf | Arab,Latn\n\
            Cairo | Regular | fonts/c/Cairo-Regular.ttf | Arab,Latn\n\
            Open Sans | Regular | fonts/o/OpenSans.ttf | Latn,Cyrl\n\
            BIZ UDPGothic | Regular | fonts/b/BIZ.ttf | Jpan,Latn\n\
            Noto Sans KR | Regular | fonts/k/KR.ttf | Hang\n";
        let (fonts, _) = parse_manifest(text);
        assert_eq!(
            script_fallbacks(&fonts),
            [
                ("Arab".to_string(), vec!["Vazirmatn".to_string(), "Cairo".to_string()]),
                ("Jpan".to_string(), vec!["BIZ UDPGothic".to_string()]),
                ("Kore".to_string(), vec!["Noto Sans KR".to_string()]),
            ],
            "Latin and Cyrillic are built-in; Hang maps to Kore; manifest family order is preserved"
        );
    }

    #[test]
    fn characters_and_browser_languages_map_to_scripts() {
        let ja = han_order_for_language("ja-JP");
        let zh = han_order_for_language("zh-CN");
        let tw = han_order_for_language("zh-TW");
        for (c, want) in [
            ('ب', Some("Arab")),
            ('پ', Some("Arab")),
            ('ش', Some("Arab")),
            ('ש', Some("Hebr")),
            ('क', Some("Deva")),
            ('অ', Some("Beng")),
            ('ਅ', Some("Guru")),
            ('ગ', Some("Gujr")),
            ('ଓ', Some("Orya")),
            ('த', Some("Taml")),
            ('అ', Some("Telu")),
            ('ಕ', Some("Knda")),
            ('മ', Some("Mlym")),
            ('අ', Some("Sinh")),
            ('ก', Some("Thai")),
            ('ខ', Some("Khmr")),
            ('ລ', Some("Laoo")),
            ('မ', Some("Mymr")),
            ('ა', Some("Geor")),
            ('Ա', Some("Armn")),
            ('ሀ', Some("Ethi")),
            ('ཀ', Some("Tibt")),
            ('あ', Some("Jpan")),
            ('한', Some("Kore")),
            ('ㄅ', Some("Hant")),
        ] {
            assert_eq!(script_of(c, &ja), want, "{c}");
        }
        for c in ['a', 'Ж', 'Ω', '1', ' ', '€'] {
            assert_eq!(script_of(c, &ja), None, "{c}: covered without served fallback");
        }
        assert_eq!(script_of('漢', &ja), Some("Jpan"));
        assert_eq!(script_of('漢', &zh), Some("Hans"));
        assert_eq!(script_of('漢', &tw), Some("Hant"));

        for (tag, want) in [
            ("fa-IR", Some("Arab")),
            ("ar-EG", Some("Arab")),
            ("he-IL", Some("Hebr")),
            ("hi-IN", Some("Deva")),
            ("pa-IN", Some("Guru")),
            ("pa-Arab-PK", Some("Arab")),
            ("ta-IN", Some("Taml")),
            ("zh-CN", Some("Hans")),
            ("zh-TW", Some("Hant")),
            ("zh-Hans-TW", Some("Hans")),
            ("zh-Hant-TW-u-nu-hans", Some("Hant")),
            ("zh-TW-x-hans", Some("Hant")),
            ("ja-JP", Some("Jpan")),
            ("ko-KR", Some("Kore")),
            ("en-US", None),
            ("ru", None),
        ] {
            assert_eq!(language_script(tag), want, "{tag}");
        }
    }

    #[test]
    fn exact_canonical_stem_beats_earlier_normalized_stem_collision() {
        let (fonts, skipped) = parse_manifest(
            "Open-Sans | Regular | fonts/hyphen/Open-Sans-Regular.ttf\n\
             Open Sans | Regular | fonts/space/OpenSans-Regular.ttf\n",
        );
        assert!(skipped.is_empty());
        let entries: Vec<Entry> = fonts
            .iter()
            .map(|f| {
                let stem = f.stem();
                Entry {
                    family: f.family.clone(),
                    style: f.style.clone(),
                    entry_file: f.entry_file(),
                    norm_family: norm(&f.family),
                    norm_stem: norm(&stem),
                    raw_file_stem: f.raw_file_stem(),
                    stem,
                }
            })
            .collect();
        assert_eq!(entries[0].stem, "open-sans-regular");
        assert_eq!(entries[1].stem, "opensans-regular");
        assert_eq!(entries[0].norm_stem, entries[1].norm_stem);

        assert_eq!(find_entry(&entries, "opensans-regular", &[]).map(|e| e.stem.as_str()), Some("opensans-regular"));
        assert_eq!(find_entry(&entries, "open-sans-regular", &[]).map(|e| e.stem.as_str()), Some("open-sans-regular"));
    }
}
