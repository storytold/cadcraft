//! Legacy Vietnamese 8-bit encoding tables and transcoder (TCVN3, TCVN3H, VNI Windows).
//!
//! # Source Attribution & Standard References
//! The character mapping tables in this module follow published national standards and de facto
//! conventions, described from the public specifications below. No third-party implementation
//! source is copied.
//!
//! 1. **TCVN3 (ABC) Encoding:**
//!    - **TCVN 5712:1993**: *Information technology – 8-bit coded character set for Vietnamese*
//!      (specifically the VN3 / TCVN3 variant commonly paired with ABC font pairs). Standardized
//!      by the Directorate for Standards, Metrology and Quality (STAMEQ), Ministry of Science,
//!      Technology and Environment of Vietnam (1993).
//!
//! 2. **VNI Windows Encoding (2-byte composite & single-byte):**
//!    - De facto industry convention established by VNI Software Company (late 1980s–1990s)
//!      for Vietnamese typography on Microsoft Windows and AutoCAD, pairing base ASCII vowels
//!      with Latin-1 / extended accent codes.
//!
//! 3. **Unicode Canonical Composition (UAX #15):**
//!    - All conversions deterministically emit standard precomposed Unicode NFC.
//!
//! In Vietnamese AEC CAD workflows, legacy drawings frequently use 8-bit encodings:
//! - **TCVN 5712 / TCVN3 (ABC)**: Paired with fonts starting with `.Vn` or known `vn` stems
//!   (e.g. `.VnTime`, `.VnArial`, `.VnTimeH`, `vnsimli.shx`).
//! - **VNI Windows**: Paired with fonts starting with `VNI-` or 8.3 VNI stems
//!   (e.g. `VNI-Helve`, `VNI-Times`, `VHELVCN.TTF`).
//!
//! This module implements [`super::LegacyProfile`] as the first profile in
//! [`crate::legacy_encoding`], while preserving the public `vietnamese` API.

use super::{FontClass, LegacyProfile, ProfileHit};
use std::borrow::Cow;

const VARIANT_TCVN3: u8 = 1;
const VARIANT_TCVN3H: u8 = 2;
const VARIANT_VNI: u8 = 3;

/// Legacy encoding profile for Vietnamese CAD fonts (TCVN3, TCVN3H, and VNI Windows).
pub struct Vietnamese;

impl VietnameseEncoding {
    fn to_hit(self) -> ProfileHit {
        let variant = match self {
            VietnameseEncoding::Tcvn3 => VARIANT_TCVN3,
            VietnameseEncoding::Tcvn3H => VARIANT_TCVN3H,
            VietnameseEncoding::Vni => VARIANT_VNI,
        };
        ProfileHit { profile: "vietnamese", variant }
    }

    fn from_hit(hit: ProfileHit) -> Option<Self> {
        if hit.profile != "vietnamese" {
            return None;
        }
        match hit.variant {
            VARIANT_TCVN3 => Some(VietnameseEncoding::Tcvn3),
            VARIANT_TCVN3H => Some(VietnameseEncoding::Tcvn3H),
            VARIANT_VNI => Some(VietnameseEncoding::Vni),
            _ => None,
        }
    }
}

impl LegacyProfile for Vietnamese {
    fn name(&self) -> &'static str {
        "vietnamese"
    }

    fn match_font(&self, font: &str) -> Option<ProfileHit> {
        is_vietnamese_font(font).map(VietnameseEncoding::to_hit)
    }

    fn decode<'a>(&self, s: &'a str, hit: ProfileHit) -> Cow<'a, str> {
        let Some(enc) = VietnameseEncoding::from_hit(hit) else {
            return Cow::Borrowed(s);
        };
        if (s.is_ascii() && enc != VietnameseEncoding::Tcvn3H) || is_already_unicode_vietnamese(s, enc) {
            return Cow::Borrowed(s);
        }
        match enc {
            VietnameseEncoding::Vni => transcode_vni(s),
            VietnameseEncoding::Tcvn3 => transcode_tcvn3(s),
            VietnameseEncoding::Tcvn3H => transcode_tcvn3_h(s),
        }
    }

    fn substitute(&self, font: &str) -> FontClass {
        let lower = font.trim().to_ascii_lowercase();
        let is_serif = lower.contains("time")
            || lower.contains("century")
            || lower.contains("roman")
            || lower.contains("book")
            || lower.contains("cambria")
            || lower.contains("palatin");
        if is_serif { FontClass::Serif } else { FontClass::Sans }
    }
}

/// Detected or specified legacy Vietnamese encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VietnameseEncoding {
    /// TCVN3 (ABC) single-byte lowercase / composite uppercase encoding.
    Tcvn3,
    /// TCVN3H all-uppercase font encoding (where lowercase byte slots display capital letters).
    Tcvn3H,
    /// VNI Windows composite and extended byte encoding.
    Vni,
}

const VNI_PREFIXES: &[&str] = &[
    "vni", "vhelv", "vtime", "vavon", "vapto", "vcomm", "vkorin", "vpres", "vrevu", "vsouv", "vtekn", "vuniv", "vbaham", "vbook", "vcent", "vcoop",
    "vcour", "vfree", "vgoud", "vpark", "vscri",
];

const TCVN3_DOTLESS_PREFIXES: &[&str] = &[
    "vntime",
    "vnarial",
    "vnuniverse",
    "vnavant",
    "vncourier",
    "vncentury",
    "vngothic",
    "vnhelvet",
    "vnsouthern",
    "vnteknical",
    "vnvogue",
    "vnpresent",
    "vnrevue",
    "vnfree",
    "vncooper",
    "vnpark",
    "vnlincoln",
    "vnlinus",
    "vnkoala",
    "vnmemorandum",
    "vnmystical",
    "vnstamp",
    "vnsim",
    "vnroman",
    "vntxt",
    "vnmono",
    "vn-",
    "vn_",
    "tcvn",
];

/// Detect whether a font name indicates a legacy Vietnamese encoding.
pub fn is_vietnamese_font(font: &str) -> Option<VietnameseEncoding> {
    let lower = font.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".ttf").or_else(|| lower.strip_suffix(".shx")).or_else(|| lower.strip_suffix(".otf")).unwrap_or(&lower).trim();

    if stem.is_empty() {
        return None;
    }

    if VNI_PREFIXES.iter().any(|p| stem.starts_with(p)) {
        return Some(VietnameseEncoding::Vni);
    }

    let is_tcvn = (stem.starts_with(".vn") && stem.len() > 3) || stem == "vn" || TCVN3_DOTLESS_PREFIXES.iter().any(|p| stem.starts_with(p));

    if is_tcvn {
        let is_header = stem.ends_with('h')
            && !stem.ends_with("tech")
            && !stem.ends_with("math")
            && !stem.ends_with("graph")
            && !stem.ends_with("flash")
            && !stem.ends_with("brush");
        if is_header { Some(VietnameseEncoding::Tcvn3H) } else { Some(VietnameseEncoding::Tcvn3) }
    } else {
        None
    }
}

#[inline]
fn is_latin1_vietnamese_vowel(c: char) -> bool {
    matches!(
        c,
        'À' | 'Á'
            | 'Â'
            | 'Ã'
            | 'È'
            | 'É'
            | 'Ê'
            | 'Ì'
            | 'Í'
            | 'Ò'
            | 'Ó'
            | 'Ô'
            | 'Õ'
            | 'Ù'
            | 'Ú'
            | 'Ý'
            | 'à'
            | 'á'
            | 'â'
            | 'ã'
            | 'è'
            | 'é'
            | 'ê'
            | 'ì'
            | 'í'
            | 'ò'
            | 'ó'
            | 'ô'
            | 'õ'
            | 'ù'
            | 'ú'
            | 'ý'
    )
}

#[inline]
fn is_numeric_diameter(chars: &[char], idx: usize) -> bool {
    if chars.get(idx) != Some(&'Ø') {
        return false;
    }
    if idx > 0 && chars[idx - 1].is_ascii_digit() {
        return true;
    }
    if chars.get(idx + 1).is_some_and(char::is_ascii_digit) {
        return true;
    }
    (idx == 0 || !chars[idx - 1].is_alphanumeric())
        && chars.get(idx + 1).is_some_and(|c| c.is_whitespace())
        && chars[idx + 1..].iter().find(|c| !c.is_whitespace()).is_some_and(char::is_ascii_digit)
}

#[inline]
fn is_numeric_multiply(chars: &[char], idx: usize) -> bool {
    if chars.get(idx) != Some(&'×') {
        return false;
    }
    let left_digit = chars[..idx].iter().rev().find(|c| !c.is_whitespace()).is_some_and(char::is_ascii_digit);
    let right_digit = chars[idx + 1..].iter().find(|c| !c.is_whitespace()).is_some_and(char::is_ascii_digit);
    left_digit && right_digit
}

fn has_invalid_mixed_case_word(chars: &[char]) -> bool {
    let mut start = 0usize;
    while start < chars.len() {
        while start < chars.len() && !(chars[start].is_alphanumeric() || chars[start] == '\u{00AD}') {
            start += 1;
        }
        if start >= chars.len() {
            break;
        }
        let mut end = start;
        while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '\u{00AD}') {
            end += 1;
        }
        let word = &chars[start..end];
        let has_non_ascii = word.iter().any(|c| !c.is_ascii());
        if has_non_ascii {
            let has_lower = word.iter().any(|c| c.is_lowercase());
            let has_non_initial_upper = word.iter().skip(1).any(|c| c.is_uppercase());
            if has_lower && has_non_initial_upper {
                return true;
            }
        }
        start = end;
    }
    false
}

fn is_impossible_unicode_vni_pair(prev: char, c: char) -> bool {
    if match_vni_composite(prev, c).is_none() {
        return false;
    }
    (matches!(prev, 'A' | 'a')
        && matches!(c, 'Ù' | 'ù' | 'Á' | 'á' | 'À' | 'à' | 'Ã' | 'ã' | 'Â' | 'â' | 'Ê' | 'ê' | 'É' | 'é' | 'È' | 'è' | 'Ú' | 'ú' | 'Õ' | 'õ'))
        || (matches!(prev, 'E' | 'e') && matches!(c, 'Ù' | 'ù' | 'Á' | 'á' | 'À' | 'à' | 'Ã' | 'ã' | 'Â' | 'â' | 'Õ' | 'õ'))
        || (matches!(prev, 'I' | 'i' | 'U' | 'u' | 'Y' | 'y' | 'Ô' | 'ô') && matches!(c, 'Ù' | 'ù' | 'Õ' | 'õ'))
        || (matches!(prev, 'O' | 'o') && matches!(c, 'Ù' | 'ù' | 'Â' | 'â' | 'Õ' | 'õ'))
}

fn has_legacy_evidence(chars: &[char], enc: VietnameseEncoding) -> bool {
    match enc {
        VietnameseEncoding::Tcvn3 | VietnameseEncoding::Tcvn3H => {
            for (idx, &c) in chars.iter().enumerate() {
                if match_tcvn3_single(c).is_some()
                    && !is_latin1_vietnamese_vowel(c)
                    && !is_numeric_diameter(chars, idx)
                    && !is_numeric_multiply(chars, idx)
                {
                    return true;
                }
                if let Some(&next) = chars.get(idx + 1) {
                    if !(next == 'Ø' && is_numeric_diameter(chars, idx + 1))
                        && !(next == '×' && is_numeric_multiply(chars, idx + 1))
                        && match_tcvn3_composite(c, next).is_some()
                    {
                        return true;
                    }
                    if matches!(c, 'I' | 'i') && matches!(next, 'Ò' | 'Ô' | 'Ó' | 'Õ' | 'Ì') {
                        return true;
                    }
                    if c == 'Ý'
                        && !idx.checked_sub(1).and_then(|p| chars.get(p)).is_some_and(|p| matches!(p, 'U' | 'u'))
                        && next.is_ascii_alphabetic()
                        && !matches!(next.to_ascii_uppercase(), 'A' | 'E' | 'I' | 'O' | 'U' | 'Y')
                    {
                        return true;
                    }
                }
            }
            has_invalid_mixed_case_word(chars)
        }
        VietnameseEncoding::Vni => {
            for (idx, &c) in chars.iter().enumerate() {
                if match_vni_single(c).is_some() && !is_latin1_vietnamese_vowel(c) {
                    return true;
                }
                if idx > 0 {
                    let prev = chars[idx - 1];
                    if match_vni_composite(prev, c).is_some()
                        && ((!is_latin1_vietnamese_vowel(c) && !is_numeric_diameter(chars, idx)) || is_impossible_unicode_vni_pair(prev, c))
                    {
                        return true;
                    }
                    if idx >= 2 && matches!(chars[idx - 2], 'U' | 'u') && matches!(prev, 'O' | 'o') && matches!(c, 'Á' | 'á' | 'À' | 'à' | 'Ã' | 'ã')
                    {
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// Check if a string already contains genuine Unicode Vietnamese diacritic characters
/// using a 3-tier encoding-aware decision:
/// 1. **Tier 1 (Certain Unicode):** Any char in `U+0100..=U+024F` or `U+1E00..=U+1EFF`
///    (e.g. `Đ`, `đ`, `Ă`, `Ơ`, `Ư`, `ệ`, `ộ`, `ả`) cannot come from 8-bit TCVN3/VNI tables,
///    so modern Unicode strings are always preserved.
/// 2. **Tier 2 (Certain Legacy Evidence for `enc`):** Unambiguous 8-bit bytes or
///    Unicode-impossible sequences (such as intra-word mixed case in TCVN3 or `OÁ`/`UOÀ`
///    VNI pairs) prove the string is legacy-encoded and bypass Tier 3 heuristics.
/// 3. **Tier 3 (Ambiguous pure-Latin-1 region):** Applied only to ALL-CAPS words (without
///    ASCII lowercase letters) when neither Tier 1 nor Tier 2 fired, protecting uppercase
///    Unicode phrases like `"TÒA NHÀ"`, `"CHÚNG TÔI"`, `"HÌNH DÁNG"`, `"CÔ)"`.
///    Trade-off: standalone mixed-case Latin-1-only Unicode words without `> U+00FF` chars
///    (e.g. `"Công"`) under an explicit legacy font hint are treated as legacy, and
///    standalone ALL-CAPS Latin-1 homoglyphs that are also valid uppercase Unicode words
///    (e.g. `"KÌM"` or `"HÌNH DÁNG"`, and under a VNI font `"NGOÀI"` → `"NGỒI"`, `"XOÁY"` →
///    `"XỐY"`) remain preserved unless accompanied by Tier-2 context (whereas `"kÌm"`, `"KÌm"`,
///    and `"KÌM THEO B¶N VÏ"` decode cleanly).
pub fn is_already_unicode_vietnamese(s: &str, enc: VietnameseEncoding) -> bool {
    let chars: Vec<char> = s.chars().collect();

    // Tier 1: Certain Unicode Vietnamese (> U+00FF)
    for &c in &chars {
        let code = c as u32;
        if (0x0100..=0x024F).contains(&code) || (0x1E00..=0x1EFF).contains(&code) {
            return true;
        }
    }

    // Tier 2: Certain Legacy Evidence for `enc`
    if has_legacy_evidence(&chars, enc) {
        return false;
    }

    // Tier 3: Ambiguous pure-Latin-1 region (ALL-CAPS words only)
    let mut start = 0usize;
    while start < chars.len() {
        while start < chars.len() && !chars[start].is_alphanumeric() {
            start += 1;
        }
        if start >= chars.len() {
            break;
        }
        let mut end = start;
        while end < chars.len() && chars[end].is_alphanumeric() {
            end += 1;
        }
        let word = &chars[start..end];
        if !word.iter().any(|c| c.is_ascii_lowercase()) {
            for (i, &c) in word.iter().enumerate() {
                if !is_latin1_vietnamese_vowel(c) {
                    continue;
                }
                let prev = i.checked_sub(1).map(|p| word[p]);
                let next_c = word.get(i + 1).copied();

                // Case A: Unicode "TÒA" ('Ò' before 'A')
                if c == 'Ò' && next_c == Some('A') {
                    return true;
                }

                // Case B: Unicode diphthong OÁ, OÀ, OÃ followed by a final ASCII consonant (TOÁN, HOÀN, KHOÁC, HOÃN)
                if prev == Some('O')
                    && matches!(c, 'Á' | 'À' | 'Ã')
                    && next_c.is_some_and(|post| post.is_ascii_alphabetic() && !matches!(post, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y'))
                {
                    return true;
                }

                // Case C: Standalone uppercase Latin-1 vowel not forming a VNI composite with neighbor
                let is_vni_prev = prev.is_some_and(|p| match_vni_composite(p, c).is_some());
                let is_vni_next = next_c.is_some_and(|n| match_vni_composite(c, n).is_some());
                if !is_vni_prev && !is_vni_next {
                    if c == 'Ô' {
                        if next_c == Some('I')
                            || (next_c == Some('N') && word.get(i + 2).copied() == Some('G'))
                            || (prev.is_some_and(|p| p.is_ascii_uppercase()) && next_c.is_none())
                        {
                            return true;
                        }
                    } else if matches!(c, 'À' | 'Á' | 'Ã' | 'Ì' | 'Í' | 'Ù' | 'Ú' | 'Ý') {
                        return true;
                    }
                }
            }
        }
        start = end;
    }

    false
}

/// Transcode a VNI Windows string to Unicode NFC.
pub fn transcode_vni(s: &str) -> Cow<'_, str> {
    if s.is_ascii() || is_already_unicode_vietnamese(s, VietnameseEncoding::Vni) {
        return Cow::Borrowed(s);
    }

    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        if let Some(&next) = chars.get(i + 1)
            && !(next == 'Ø' && is_numeric_diameter(&chars, i + 1))
            && let Some(comp) = match_vni_composite(c, next)
        {
            out.push_str(comp);
            i += 2;
            changed = true;
            continue;
        }
        if let Some(single) = match_vni_single(c) {
            out.push(single);
            changed = true;
        } else {
            out.push(c);
        }
        i += 1;
    }

    if changed { Cow::Owned(out) } else { Cow::Borrowed(s) }
}

fn is_tcvn3_all_caps(s: &str) -> bool {
    let mut has_upper = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' && chars.peek() == Some(&'%') {
            chars.next();
            if let Some(&next) = chars.peek() {
                if next.is_ascii_alphabetic() {
                    chars.next();
                    continue;
                }
                if next.is_ascii_digit() {
                    for _ in 0..3 {
                        if let Some(&d) = chars.peek() {
                            if d.is_ascii_digit() {
                                chars.next();
                            } else {
                                break;
                            }
                        }
                    }
                    continue;
                }
            }
            continue;
        }
        if c.is_ascii_lowercase() {
            return false;
        }
        if c.is_ascii_uppercase() {
            has_upper = true;
        }
    }
    has_upper
}

/// Transcode a TCVN3 (ABC) standard string to Unicode NFC.
pub fn transcode_tcvn3(s: &str) -> Cow<'_, str> {
    if s.is_ascii() || is_already_unicode_vietnamese(s, VietnameseEncoding::Tcvn3) {
        return Cow::Borrowed(s);
    }

    let all_caps = is_tcvn3_all_caps(s);
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        if let Some(&next) = chars.get(i + 1)
            && !(next == 'Ø' && is_numeric_diameter(&chars, i + 1))
            && !(next == '×' && is_numeric_multiply(&chars, i + 1))
            && let Some(comp) = match_tcvn3_composite(c, next)
        {
            out.push_str(comp);
            i += 2;
            changed = true;
            continue;
        }
        if !is_numeric_diameter(&chars, i)
            && !is_numeric_multiply(&chars, i)
            && let Some(single) = match_tcvn3_single(c)
        {
            if all_caps {
                out.extend(single.to_uppercase());
            } else {
                out.push(single);
            }
            changed = true;
        } else {
            out.push(c);
        }
        i += 1;
    }

    if changed { Cow::Owned(out) } else { Cow::Borrowed(s) }
}

/// Transcode a TCVN3H all-uppercase string to Unicode NFC uppercase.
pub fn transcode_tcvn3_h(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        let upper = s.to_uppercase();
        if upper == s { Cow::Borrowed(s) } else { Cow::Owned(upper) }
    } else {
        let transcoded = transcode_tcvn3(s);
        let upper = transcoded.to_uppercase();
        if upper == s { Cow::Borrowed(s) } else { Cow::Owned(upper) }
    }
}

/// Main entry point: transcode legacy Vietnamese text to Unicode NFC.
///
/// Thin wrapper delegating to [`super::transcode`]. If legacy font hint detection has been
/// disabled via [`super::set_legacy_font_hint_disabled`], `font_hint` is ignored.
pub fn transcode_vietnamese<'a>(s: &'a str, font_hint: Option<&str>) -> Cow<'a, str> {
    if super::is_legacy_font_hint_disabled() {
        return Cow::Borrowed(s);
    }
    super::transcode_with(&[&Vietnamese], s, font_hint)
}

// ---------------------------------------------------------------------------
// VNI Windows lookup tables
// ---------------------------------------------------------------------------

fn match_vni_composite(c1: char, c2: char) -> Option<&'static str> {
    match (c1, c2) {
        ('A', 'Ø') => Some("À"),
        ('A', 'Ù') => Some("Á"),
        ('A', 'Â') => Some("Â"),
        ('A', 'Õ') => Some("Ã"),
        ('A', 'Ï') => Some("Ạ"),
        ('A', 'Û') => Some("Ả"),
        ('A', 'Á') => Some("Ấ"),
        ('A', 'À') => Some("Ầ"),
        ('A', 'Å') => Some("Ẩ"),
        ('A', 'Ã') => Some("Ẫ"),
        ('A', 'Ä') => Some("Ậ"),
        ('A', 'Ê') => Some("Ă"),
        ('A', 'É') => Some("Ắ"),
        ('A', 'È') => Some("Ằ"),
        ('A', 'Ú') => Some("Ẳ"),
        ('A', 'Ü') => Some("Ẵ"),
        ('A', 'Ë') => Some("Ặ"),
        ('E', 'Ø') => Some("È"),
        ('E', 'Ù') => Some("É"),
        ('E', 'Â') => Some("Ê"),
        ('E', 'Õ') => Some("Ẽ"),
        ('E', 'Ï') => Some("Ẹ"),
        ('E', 'Û') => Some("Ẻ"),
        ('E', 'Á') => Some("Ế"),
        ('E', 'À') => Some("Ề"),
        ('E', 'Å') => Some("Ể"),
        ('E', 'Ã') => Some("Ễ"),
        ('E', 'Ä') => Some("Ệ"),
        ('I', 'Ø') => Some("Ì"),
        ('I', 'Ù') => Some("Í"),
        ('I', 'Û') => Some("Ỉ"),
        ('I', 'Õ') => Some("Ĩ"),
        ('I', 'Ï') => Some("Ị"),
        ('O', 'Ø') => Some("Ò"),
        ('O', 'Ù') => Some("Ó"),
        ('O', 'Â') => Some("Ô"),
        ('O', 'Õ') => Some("Õ"),
        ('O', 'Ï') => Some("Ọ"),
        ('O', 'Û') => Some("Ỏ"),
        ('O', 'Á') => Some("Ố"),
        ('O', 'À') => Some("Ồ"),
        ('O', 'Å') => Some("Ổ"),
        ('O', 'Ã') => Some("Ỗ"),
        ('O', 'Ä') => Some("Ộ"),
        ('Ô', 'Ù') => Some("Ớ"),
        ('Ô', 'Ø') => Some("Ờ"),
        ('Ô', 'Û') => Some("Ở"),
        ('Ô', 'Õ') => Some("Ỡ"),
        ('Ô', 'Ï') => Some("Ợ"),
        ('U', 'Ø') => Some("Ù"),
        ('U', 'Ù') => Some("Ú"),
        ('U', 'Õ') => Some("Ũ"),
        ('U', 'Ï') => Some("Ụ"),
        ('U', 'Û') => Some("Ủ"),
        ('Ö', 'Ù') => Some("Ứ"),
        ('Ö', 'Ø') => Some("Ừ"),
        ('Ö', 'Û') => Some("Ử"),
        ('Ö', 'Õ') => Some("Ữ"),
        ('Ö', 'Ï') => Some("Ự"),
        ('Y', 'Ø') => Some("Ỳ"),
        ('Y', 'Ù') => Some("Ý"),
        ('Y', 'Õ') => Some("Ỹ"),
        ('Y', 'Û') => Some("Ỷ"),
        ('Y', 'Ï') => Some("Ỵ"),
        ('a', 'ø') => Some("à"),
        ('a', 'ù') => Some("á"),
        ('a', 'â') => Some("â"),
        ('a', 'õ') => Some("ã"),
        ('a', 'ï') => Some("ạ"),
        ('a', 'û') => Some("ả"),
        ('a', 'á') => Some("ấ"),
        ('a', 'à') => Some("ầ"),
        ('a', 'å') => Some("ẩ"),
        ('a', 'ã') => Some("ẫ"),
        ('a', 'ä') => Some("ậ"),
        ('a', 'ê') => Some("ă"),
        ('a', 'é') => Some("ắ"),
        ('a', 'è') => Some("ằ"),
        ('a', 'ú') => Some("ẳ"),
        ('a', 'ü') => Some("ẵ"),
        ('a', 'ë') => Some("ặ"),
        ('e', 'ø') => Some("è"),
        ('e', 'ù') => Some("é"),
        ('e', 'â') => Some("ê"),
        ('e', 'õ') => Some("ẽ"),
        ('e', 'ï') => Some("ẹ"),
        ('e', 'û') => Some("ẻ"),
        ('e', 'á') => Some("ế"),
        ('e', 'à') => Some("ề"),
        ('e', 'å') => Some("ể"),
        ('e', 'ã') => Some("ễ"),
        ('e', 'ä') => Some("ệ"),
        ('i', 'ø') => Some("ì"),
        ('i', 'ù') => Some("í"),
        ('i', 'û') => Some("ỉ"),
        ('i', 'õ') => Some("ĩ"),
        ('i', 'ï') => Some("ị"),
        ('o', 'ø') => Some("ò"),
        ('o', 'ù') => Some("ó"),
        ('o', 'â') => Some("ô"),
        ('o', 'õ') => Some("õ"),
        ('o', 'ï') => Some("ọ"),
        ('o', 'û') => Some("ỏ"),
        ('o', 'á') => Some("ố"),
        ('o', 'à') => Some("ồ"),
        ('o', 'å') => Some("ổ"),
        ('o', 'ã') => Some("ỗ"),
        ('o', 'ä') => Some("ộ"),
        ('ô', 'ù') => Some("ớ"),
        ('ô', 'ø') => Some("ờ"),
        ('ô', 'û') => Some("ở"),
        ('ô', 'õ') => Some("ỡ"),
        ('ô', 'ï') => Some("ợ"),
        ('u', 'ø') => Some("ù"),
        ('u', 'ù') => Some("ú"),
        ('u', 'õ') => Some("ũ"),
        ('u', 'ï') => Some("ụ"),
        ('u', 'û') => Some("ủ"),
        ('ö', 'ù') => Some("ứ"),
        ('ö', 'ø') => Some("ừ"),
        ('ö', 'û') => Some("ử"),
        ('ö', 'õ') => Some("ữ"),
        ('ö', 'ï') => Some("ự"),
        ('y', 'ø') => Some("ỳ"),
        ('y', 'ù') => Some("ý"),
        ('y', 'õ') => Some("ỹ"),
        ('y', 'û') => Some("ỷ"),
        ('y', 'ï') => Some("ỵ"),
        _ => None,
    }
}

fn match_vni_single(c: char) -> Option<char> {
    match c {
        'Ñ' => Some('Đ'),
        'ñ' => Some('đ'),
        'Ô' => Some('Ơ'),
        'ô' => Some('ơ'),
        'Ö' => Some('Ư'),
        'ö' => Some('ư'),
        'Æ' => Some('Ỉ'),
        'æ' => Some('ỉ'),
        'Ò' => Some('Ị'),
        'ò' => Some('ị'),
        'Î' => Some('Ỵ'),
        'î' => Some('ỵ'),
        'Ó' => Some('Ĩ'),
        'ó' => Some('ĩ'),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// TCVN3 (ABC) lookup tables
// ---------------------------------------------------------------------------

fn match_tcvn3_composite(c1: char, c2: char) -> Option<&'static str> {
    match (c1, c2) {
        ('A', 'µ') => Some("À"),
        ('A', '¸') => Some("Á"),
        ('A', '·') => Some("Ã"),
        ('A', '¹') => Some("Ạ"),
        ('A', '¶') => Some("Ả"),
        ('E', 'Ì') => Some("È"),
        ('E', 'Ð') => Some("É"),
        ('E', 'Ñ') => Some("Ẹ"),
        ('E', 'Î') => Some("Ẻ"),
        ('E', 'Ï') => Some("Ẽ"),
        ('I', '×') => Some("Ì"),
        ('I', 'Ý') => Some("Í"),
        ('I', 'Ü') => Some("Ĩ"),
        ('I', 'Ø') => Some("Ỉ"),
        ('I', 'Þ') => Some("Ị"),
        ('O', 'ß') => Some("Ò"),
        ('O', 'ã') => Some("Ó"),
        ('O', 'â') => Some("Õ"),
        ('O', 'ä') => Some("Ọ"),
        ('O', 'á') => Some("Ỏ"),
        ('U', 'ï') => Some("Ù"),
        ('U', 'ó') => Some("Ú"),
        ('U', 'ò') => Some("Ũ"),
        ('U', 'ô') => Some("Ụ"),
        ('U', 'ñ') => Some("Ủ"),
        ('Y', 'ý') => Some("Ý"),
        ('Y', 'ú') => Some("Ỳ"),
        ('Y', 'þ') => Some("Ỵ"),
        ('Y', 'û') => Some("Ỷ"),
        ('Y', 'ü') => Some("Ỹ"),
        ('¢', 'Ê') => Some("Ấ"),
        ('¢', 'Ç') => Some("Ầ"),
        ('¢', 'È') => Some("Ẩ"),
        ('¢', 'É') => Some("Ẫ"),
        ('¢', 'Ë') => Some("Ậ"),
        ('¡', '¾') => Some("Ắ"),
        ('¡', '»') => Some("Ằ"),
        ('¡', '¼') => Some("Ẳ"),
        ('¡', '½') => Some("Ẵ"),
        ('¡', 'Æ') => Some("Ặ"),
        ('£', 'Õ') => Some("Ế"),
        ('£', 'Ò') => Some("Ề"),
        ('£', 'Ó') => Some("Ể"),
        ('£', 'Ô') => Some("Ễ"),
        ('£', 'Ö') => Some("Ệ"),
        ('¤', 'è') => Some("Ố"),
        ('¤', 'å') => Some("Ồ"),
        ('¤', 'æ') => Some("Ổ"),
        ('¤', 'ç') => Some("Ỗ"),
        ('¤', 'é') => Some("Ộ"),
        ('¥', 'í') => Some("Ớ"),
        ('¥', 'ê') => Some("Ờ"),
        ('¥', 'ë') => Some("Ở"),
        ('¥', 'ì') => Some("Ỡ"),
        ('¥', 'î') => Some("Ợ"),
        ('¦', 'ø') => Some("Ứ"),
        ('¦', 'õ') => Some("Ừ"),
        ('¦', 'ö') => Some("Ử"),
        ('¦', '÷') => Some("Ữ"),
        ('¦', 'ù') => Some("Ự"),
        _ => None,
    }
}

fn match_tcvn3_single(c: char) -> Option<char> {
    match c {
        '¢' => Some('Â'),
        '£' => Some('Ê'),
        '¤' => Some('Ô'),
        '¥' => Some('Ơ'),
        '¦' => Some('Ư'),
        '§' => Some('Đ'),
        '¡' => Some('Ă'),
        'µ' => Some('à'),
        '¸' => Some('á'),
        '¶' => Some('ả'),
        '·' => Some('ã'),
        '¹' => Some('ạ'),
        '¨' => Some('ă'),
        '»' => Some('ằ'),
        '¾' => Some('ắ'),
        '¼' => Some('ẳ'),
        '½' => Some('ẵ'),
        'Æ' => Some('ặ'),
        '©' => Some('â'),
        'Ç' => Some('ầ'),
        'Ê' => Some('ấ'),
        'È' => Some('ẩ'),
        'É' => Some('ẫ'),
        'Ë' => Some('ậ'),
        '®' => Some('đ'),
        'Ì' => Some('è'),
        'Ð' => Some('é'),
        'Î' => Some('ẻ'),
        'Ï' => Some('ẽ'),
        'Ñ' => Some('ẹ'),
        'ª' => Some('ê'),
        'Ò' => Some('ề'),
        'Õ' => Some('ế'),
        'Ó' => Some('ể'),
        'Ô' => Some('ễ'),
        'Ö' => Some('ệ'),
        '×' => Some('ì'),
        'Ý' => Some('í'),
        'Ø' => Some('ỉ'),
        'Ü' => Some('ĩ'),
        'Þ' => Some('ị'),
        'ß' => Some('ò'),
        'ã' => Some('ó'),
        'á' => Some('ỏ'),
        'â' => Some('õ'),
        'ä' => Some('ọ'),
        '«' => Some('ô'),
        'å' => Some('ồ'),
        'è' => Some('ố'),
        'æ' => Some('ổ'),
        'ç' => Some('ỗ'),
        'é' => Some('ộ'),
        '¬' => Some('ơ'),
        'ê' => Some('ờ'),
        'í' => Some('ớ'),
        'ë' => Some('ở'),
        'ì' => Some('ỡ'),
        'î' => Some('ợ'),
        'ï' => Some('ù'),
        'ó' => Some('ú'),
        'ñ' => Some('ủ'),
        'ò' => Some('ũ'),
        'ô' => Some('ụ'),
        '­' => Some('ư'),
        'õ' => Some('ừ'),
        'ø' => Some('ứ'),
        'ö' => Some('ử'),
        '÷' => Some('ữ'),
        'ù' => Some('ự'),
        'ú' => Some('ỳ'),
        'ý' => Some('ý'),
        'û' => Some('ỷ'),
        'ü' => Some('ỹ'),
        'þ' => Some('ỵ'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transcoded_output_is_nfc_composed() {
        let samples = [
            ("B¶n vÏ chi tiÕt", ".VnTime"),
            ("MÆT B»NG KÕT CÊU", ".VnTime"),
            ("TI£U CHUÈN", ".VnTime"),
            ("B¶n vÏ", ".VnArialH"),
            ("BAÛN VEÕ CHI TIEÁT", "VNI-Times"),
            ("Maët baèng keát caáu", "VNI-Helve"),
            ("Tieâu chuaån kyõ thuaät", "VNI-Aptima"),
            ("NHOÂM 3003 DAØY 2MM", "VNI-Times"),
        ];

        for (input, hint) in samples {
            let out = transcode_vietnamese(input, Some(hint));
            assert_ne!(out, input, "Must be transcoded");
            // In NFC, Vietnamese characters are precomposed codepoints, containing no
            // combining diacritical marks (U+0300..=U+036F or U+1DC0..=U+1DFF).
            for c in out.chars() {
                assert!(
                    !matches!(c, '\u{0300}'..='\u{036F}' | '\u{1DC0}'..='\u{1DFF}'),
                    "Transcoded output for {:?} contains combining mark {:?}",
                    input,
                    c
                );
            }
        }
    }

    #[test]
    fn test_font_name_starting_with_legacy_stem_but_modern_unicode_text_is_protected() {
        // "VNIcons" starts with "vni", matching the legacy stem, but modern Unicode or ASCII
        // text must be strictly protected by the Unicode guard and ASCII fast-path.
        assert_eq!(
            transcode_vietnamese("TÒA NHÀ", Some("VNIcons")),
            "TÒA NHÀ",
            "Unicode text must be protected even under a font matching the VNI stem"
        );
        assert_eq!(transcode_vietnamese("Home Search Settings", Some("VNIcons")), "Home Search Settings", "ASCII text must be protected");
        // Genuine legacy VNI composite should still transcode as expected
        assert_eq!(transcode_vietnamese("NHOÂM 6063", Some("VNIcons")), "NHÔM 6063", "Genuine VNI text should still transcode");
    }

    #[test]
    fn test_vni_nhom_day() {
        assert_eq!(transcode_vni("NHOÂM 3003 DAØY 2MM"), "NHÔM 3003 DÀY 2MM");
    }

    #[test]
    fn test_vni_tong_khoi_luong() {
        assert_eq!(transcode_vni("TOÅNG KHOÁI LÖÔÏNG"), "TỔNG KHỐI LƯỢNG");
    }

    #[test]
    fn test_vni_quy_cach() {
        assert_eq!(transcode_vni("QUY CAÙCH"), "QUY CÁCH");
    }

    #[test]
    fn test_vni_dang_hinh_dung() {
        assert_eq!(transcode_vni("DAÙNG"), "DÁNG");
        assert_eq!(transcode_vni("ÑÖÙNG"), "ĐỨNG");
        assert_eq!(transcode_vni("HIØNH ÑÖÙNG"), "HÌNH ĐỨNG");
    }

    #[test]
    fn test_vni_composites() {
        assert_eq!(transcode_vni("OÂ"), "Ô");
        assert_eq!(transcode_vni("AÙ"), "Á");
        assert_eq!(transcode_vni("OÅ"), "Ổ");
        assert_eq!(transcode_vni("OÃ"), "Ỗ");
        assert_eq!(transcode_vni("EÂ"), "Ê");
        assert_eq!(transcode_vni("ÖÔÏ"), "ƯỢ");
        assert_eq!(transcode_vni("oâ"), "ô");
        assert_eq!(transcode_vni("aù"), "á");
        assert_eq!(transcode_vni("öôï"), "ượ");
    }

    #[test]
    fn test_already_unicode_never_transcoded() {
        for unicode in ["HÌNH CHIẾU ĐỨNG", "HÌNH DÁNG", "TÒA NHÀ", "CHÚNG TÔI", "BÁO CÁO"] {
            assert!(is_already_unicode_vietnamese(unicode, VietnameseEncoding::Vni), "failed on {unicode} (VNI)");
            assert!(is_already_unicode_vietnamese(unicode, VietnameseEncoding::Tcvn3), "failed on {unicode} (TCVN3)");
            assert_eq!(transcode_vietnamese(unicode, Some("VNI-Helve")), unicode);
            assert_eq!(transcode_vietnamese(unicode, Some(".VnTime")), unicode);
            assert_eq!(transcode_vietnamese(unicode, None), unicode);
        }
    }

    #[test]
    fn test_false_positives_never_transcoded() {
        for word in ["Hòa Bình", "Chúng tôi", "Báo cáo công tác quý II", "Bê tông mác 200, cát vàng", "Piñón", "Café"] {
            assert_eq!(transcode_vietnamese(word, None), word);
            assert_eq!(transcode_vietnamese(word, Some("Standard")), word);
        }
    }

    #[test]
    fn test_diameter_symbols_never_transcoded() {
        for sym in ["Ø20", "OØ20", "oØ20", "2OØ25"] {
            assert_eq!(transcode_vietnamese(sym, None), sym);
            assert_eq!(transcode_vietnamese(sym, Some("Standard")), sym);
        }
    }

    #[test]
    fn test_cad_symbols_and_uppercase_european_never_transcoded() {
        let cases = ["© 2026 ACME ®", "1½ x ¾", "§ 5 ¶ 2", "NIÑO", "ÉCOLE", "100° ± 0.5°", "AREA: 50 m² ± 2 m²"];
        for s in cases {
            assert_eq!(transcode_vietnamese(s, None), s, "failed unhinted transcoding on {s}");
            assert_eq!(transcode_vietnamese(s, Some("Standard")), s, "failed Standard font transcoding on {s}");
        }
    }

    #[test]
    fn test_tcvn3h_ascii_and_legacy() {
        assert_eq!(transcode_vietnamese("ban ve chi tiet", Some(".VnTimeH")), "BAN VE CHI TIET");
        assert_eq!(transcode_vietnamese("B¶n vÏ chi tiÕt", Some(".VnTimeH")), "BẢN VẼ CHI TIẾT");
        match transcode_vietnamese("BAN VE", Some(".VnTimeH")) {
            Cow::Borrowed(b) => assert_eq!(b, "BAN VE"),
            Cow::Owned(_) => panic!("expected borrowed string for already-uppercase ASCII"),
        }
    }

    #[test]
    fn test_tcvn3_all_caps() {
        assert_eq!(transcode_tcvn3("MÆT B»NG KÕT CÊU"), "MẶT BẰNG KẾT CẤU");
        assert_eq!(transcode_tcvn3("B¶N VÏ CHI TIÕT"), "BẢN VẼ CHI TIẾT");
    }

    #[test]
    fn test_hinh_dang_unicode() {
        assert_eq!(transcode_vietnamese("HÌNH DÁNG", None), "HÌNH DÁNG");
    }

    #[test]
    fn test_non_legacy_fonts_never_transcode_by_content() {
        let inputs = ["João", "Più", "Façade", "Niño", "Straße", "THOÂNG SOÁ", "NHOÂM 3003 DAØY 2MM", "B¶n vÏ chi tiÕt"];
        let hints = [None, Some("Standard"), Some("Arial"), Some("romans.shx"), Some("txt")];
        for input in inputs {
            for hint in hints {
                let res = transcode_vietnamese(input, hint);
                assert!(matches!(res, Cow::Borrowed(_)), "Expected Cow::Borrowed for {input:?} with hint {hint:?}, got {res:?}");
                assert_eq!(res, input);
            }
        }
    }

    #[test]
    fn test_tcvn3_ban_ve_chi_tiet() {
        assert_eq!(transcode_tcvn3("B¶n vÏ chi tiÕt"), "Bản vẽ chi tiết");
    }

    #[test]
    fn test_tcvn3_mat_bang_ket_cau() {
        assert_eq!(transcode_tcvn3("MÆt b»ng kÕt cÊu"), "Mặt bằng kết cấu");
    }

    #[test]
    fn test_tcvn3_cad_controls() {
        assert_eq!(transcode_tcvn3("%%c20 thÐp gèi"), "%%c20 thép gối");
        assert_eq!(transcode_tcvn3("%%c20 B¶N VÏ"), "%%c20 BẢN VẼ");
        assert_eq!(transcode_tcvn3("%%d45 GãC NGHI£NG"), "%%d45 GÓC NGHIÊNG");
    }

    #[test]
    fn test_is_vietnamese_font() {
        assert_eq!(is_vietnamese_font(".VnTime"), Some(VietnameseEncoding::Tcvn3));
        assert_eq!(is_vietnamese_font(".VnArialH"), Some(VietnameseEncoding::Tcvn3H));
        assert_eq!(is_vietnamese_font("vnsimli.shx"), Some(VietnameseEncoding::Tcvn3));
        assert_eq!(is_vietnamese_font("VNI-Helve"), Some(VietnameseEncoding::Vni));
        assert_eq!(is_vietnamese_font("VNI-Times.ttf"), Some(VietnameseEncoding::Vni));
        assert_eq!(is_vietnamese_font("arial.ttf"), None);
        assert_eq!(is_vietnamese_font("vnext.ttf"), None);
        assert_eq!(is_vietnamese_font("vnorth"), None);
        assert_eq!(is_vietnamese_font(".VnTech"), Some(VietnameseEncoding::Tcvn3));
    }

    #[test]
    fn test_transcode_vietnamese_with_font_hint() {
        assert_eq!(transcode_vietnamese("NHOÂM 3003 DAØY 2MM", Some("VNI-Helve")), "NHÔM 3003 DÀY 2MM");
        assert_eq!(transcode_vietnamese("B¶n vÏ chi tiÕt", Some(".VnTime")), "Bản vẽ chi tiết");
        let ascii = "SIMPLE TEXT 123";
        match transcode_vietnamese(ascii, Some(".VnTime")) {
            Cow::Borrowed(b) => assert_eq!(b, ascii),
            Cow::Owned(_) => panic!("expected borrowed string for ascii"),
        }
    }
}

#[cfg(test)]
mod adversarial_tests {
    use super::*;

    #[test]
    fn test_unicode_latin1_standalone_never_corrupted() {
        let words = ["TÒA NHÀ", "TÒA ÁN", "TÔI ĐI", "CÔ", "CÔ)", "CÔ GÁI", "BÁO CÁO", "CHÚ Ý", "LÝ DO", "ĐỒNG HỒ", "GIA ĐÌNH", "TÓM TẮT"];
        for w in words {
            assert_eq!(transcode_vietnamese(w, Some("VNI-Helve")), w, "Failed on {w}");
            assert_eq!(transcode_vietnamese(w, None), w, "Failed on {w}");
        }
    }

    #[test]
    fn test_unicode_diphthongs_never_corrupted() {
        let words = ["DỰ TOÁN", "THANH TOÁN", "HOÀN CÔNG", "BẢN VẼ HOÀN CÔNG", "AN TOÀN LAO ĐỘNG", "ÁO KHOÁC", "THOÁT HIỂM", "HOÀ BÌNH", "TRÌ HOÃN"];
        for w in words {
            assert_eq!(transcode_vietnamese(w, Some("VNI-Helve")), w, "Failed on {w}");
            assert_eq!(transcode_vietnamese(w, None), w, "Failed on {w}");
        }
    }

    #[test]
    fn test_genuine_vni_still_transcodes() {
        let tests = [
            ("SOÁ LIEÄU", "SỐ LIỆU"),
            ("PHOÁ COÅ", "PHỐ CỔ"),
            ("MOÃI NGAØY", "MỖI NGÀY"),
            ("NHOÂM 6063", "NHÔM 6063"),
            ("TOÅNG COÄNG", "TỔNG CỘNG"),
            ("QUY CAÙCH", "QUY CÁCH"),
        ];
        for (input, expected) in tests {
            assert_eq!(transcode_vietnamese(input, Some("VNI-Helve")), expected, "Failed on {input}");
            assert!(matches!(transcode_vietnamese(input, None), Cow::Borrowed(b) if b == input), "Expected unhinted {input:?} to stay borrowed");
        }
    }

    #[test]
    fn test_technical_and_foreign_strings() {
        let safe = ["Ø20", "OØ20", "Café", "Piñón", "Château", "%%c25"];
        for w in safe {
            assert_eq!(transcode_vietnamese(w, None), w, "Failed on {w}");
        }
    }

    #[test]
    fn test_western_european_ambiguous_pairs_never_transcoded() {
        let words = ["AÉROPORT", "aéré", "où", "d'où", "maïs", "naïf", "coïncidence", "Uña", "uña", "SEÑOR", "señor"];
        for w in words {
            assert_eq!(transcode_vietnamese(w, None), w, "Failed unhinted transcoding on {w}");
            assert_eq!(transcode_vietnamese(w, Some("Standard")), w, "Failed Standard font transcoding on {w}");
        }
    }

    #[test]
    fn test_multilingual_european_languages_never_transcoded_without_hint() {
        // French (CAD terms & common words)
        let french = ["FAÇADE", "BÉTON", "où", "maïs", "côté", "hôtel", "être", "bâtiment", "aéronef"];
        // Spanish (CAD terms & common words)
        let spanish = ["CIMENTACIÓN", "AÑO", "DISEÑO", "Uña", "señal", "niño", "SEÑOR", "plano"];
        // German
        let german = ["GRÖSSE", "ÜBERGANG", "MÜLLER", "Straße", "Fläche", "Höhe"];
        // Portuguese & Italian
        let portuguese = ["João", "Più", "SÃO", "CONEXÃO", "CÔNCAVO", "ORÇAMENTO", "seção", "construção"];
        // Romanian, Polish, Czech, Hungarian, Turkish, Scandinavian
        let other_european = [
            "ăsta", "România", "clădire", "mój", "błąd", "część", "rysunek", "výkres", "čára", "půdorys", "méret", "terv", "épület", "kâğıt",
            "sağlam", "MÆRSK", "Jökull",
        ];

        let all_cases = french.iter().chain(spanish.iter()).chain(german.iter()).chain(portuguese.iter()).chain(other_european.iter());

        for &text in all_cases {
            assert_eq!(transcode_vietnamese(text, None), text, "Failed to preserve unhinted European text: {text}");
            assert_eq!(transcode_vietnamese(text, Some("Standard")), text, "Failed to preserve Standard font text: {text}");
            assert_eq!(transcode_vietnamese(text, Some("Arial")), text, "Failed to preserve Arial font text: {text}");
        }
    }
    #[test]
    fn test_cad_symbols_and_scientific_notation_with_mixed_text() {
        let cad_terms = [
            "Ø25 ±0.5",
            "⌀ 10 H7",
            "1½\" x ¾\"",
            "100 m²",
            "5°C",
            "§ 5 ¶ 2",
            "© 2026 ACME ®",
            "€ 200.00",
            "MATH GRAPH TECH FLASH BRUSH",
            "VISA SOFA DATA AUTO",
        ];

        for &text in &cad_terms {
            assert_eq!(transcode_vietnamese(text, None), text, "CAD/Sci text corrupted: {text}");
            assert_eq!(transcode_vietnamese(text, Some("Standard")), text, "Standard font corrupted: {text}");
        }
    }

    #[test]
    fn test_punctuation_and_whitespaces_do_not_trigger_false_positives() {
        let punctuated = ["(TÒA NHÀ)", "\"où\"", "« attention »", "TÒA, TÔI, CÔ", "FAÇADE, BÉTON", "où est la gare?", "O Ù", "A É"];

        for &text in &punctuated {
            assert_eq!(transcode_vietnamese(text, None), text, "Punctuated text corrupted: {text}");
        }

        // Bracketed genuine legacy text still transcodes as expected
        assert_eq!(transcode_vietnamese("[NHOÂM]", Some("VNI-Helve")), "[NHÔM]");
        assert_eq!(transcode_vietnamese("[B¶n vÏ]", Some(".VnTime")), "[Bản vẽ]");
    }

    #[test]
    fn test_office_group1_tcvn3_soft_hyphen_u_horn() {
        // Why: TCVN3 encodes 'ư' at 0xAD (U+00AD); transcode must decode it to 'ư'/'Ư' rather than dropping it as a soft hyphen.
        for (raw, expected) in [("n\u{00AD}íc", "nước"), ("t\u{00AD}êng", "tường"), ("®\u{00AD}êng", "đường"), ("ph\u{00AD}¬ng", "phương")]
        {
            assert_eq!(transcode_vietnamese(raw, Some(".VnTime")), expected, "TCVN3 0xAD failed for {raw:?}");
        }
        assert_eq!(transcode_vietnamese("t\u{00AD}êng", Some(".VnTimeH")), "TƯỜNG");
    }

    #[test]
    fn test_office_group2_steel_and_technical_symbols_under_legacy_fonts() {
        // Why: 'Ø' and '×' in numeric steel/dimension contexts must stay literal under .VnTime and VNI-Times instead of turning into 'ỉ'/'ì' or VNI grave accents.
        let tcvn_cases = [
            ("2Ø20 a150", "2Ø20 a150"),
            ("ThÐp L50×50×5", "Thép L50×50×5"),
            ("Cèt ±0.000", "Cốt ±0.000"),
            ("Gãc 45°", "Góc 45°"),
            ("DiÖn tÝch 120.5 m²", "Diện tích 120.5 m²"),
        ];
        for (raw, expected) in tcvn_cases {
            assert_eq!(transcode_vietnamese(raw, Some(".VnTime")), expected, "TCVN3 symbol failed on {raw:?}");
        }

        let vni_cases =
            [("2Ø20 a150", "2Ø20 a150"), ("2OØ25", "2OØ25"), ("AØ10", "AØ10"), ("Coát ±0.000", "Cốt ±0.000"), ("Theùp L50×50×5", "Thép L50×50×5")];
        for (raw, expected) in vni_cases {
            assert_eq!(transcode_vietnamese(raw, Some("VNI-Times")), expected, "VNI symbol failed on {raw:?}");
        }
    }

    #[test]
    fn test_office_group3_common_words_from_review_and_drawings() {
        // Why: Everyday TCVN3/VNI words containing ô/ò/Ô/Ò/Ý/í must not be vetoed by the Unicode guard when a legacy font is active.
        let tcvn_cases = [
            ("sö dông", "sử dụng"),
            ("còng", "cũng"),
            ("nÒn", "nền"),
            ("diÔn", "diễn"),
            ("lîi Ých", "lợi ích"),
            ("B¶n vÏ", "Bản vẽ"),
            ("tû lÖ", "tỷ lệ"),
            ("kÕt cÊu", "kết cấu"),
            ("thiÕt kÕ", "thiết kế"),
            ("kiÓm tra", "kiểm tra"),
            ("nghiÖm thu", "nghiệm thu"),
        ];
        for (raw, expected) in tcvn_cases {
            assert_eq!(transcode_vietnamese(raw, Some(".VnTime")), expected, "TCVN3 common word failed on {raw:?}");
        }

        let vni_cases = [("Ñôn vò", "Đơn vị"), ("caûm ôn", "cảm ơn"), ("Baûn veõ", "Bản vẽ")];
        for (raw, expected) in vni_cases {
            assert_eq!(transcode_vietnamese(raw, Some("VNI-Times")), expected, "VNI common word failed on {raw:?}");
        }
    }

    #[test]
    fn test_office_group4_all_caps_legacy_vs_all_caps_unicode() {
        // Why: ALL-CAPS TCVN3/TCVN3H/VNI words with Tier-2 legacy evidence must still transcode while ALL-CAPS Unicode title-block words remain intact.
        for (raw, font, expected) in [
            ("Sö DôNG", ".VnTime", "SỬ DỤNG"),
            ("CòNG", ".VnTime", "CŨNG"),
            ("NÒN", ".VnTime", "NỀN"),
            ("DIÔN", ".VnTime", "DIỄN"),
            ("LîI ÝCH", ".VnTime", "LỢI ÍCH"),
            ("§ÌN", ".VnTimeH", "ĐÈN"),
            ("ÑÔN VÒ", "VNI-Times", "ĐƠN VỊ"),
            ("CAÛM ÔN", "VNI-Times", "CẢM ƠN"),
        ] {
            assert_eq!(transcode_vietnamese(raw, Some(font)), expected, "ALL-CAPS legacy failed for {raw:?} ({font})");
        }

        for unicode in ["TÒA NHÀ", "CHÚNG TÔI", "HÌNH DÁNG", "CÔ)"] {
            assert_eq!(transcode_vietnamese(unicode, Some(".VnTime")), unicode, "ALL-CAPS Unicode corrupted under .VnTime: {unicode:?}");
            assert_eq!(transcode_vietnamese(unicode, Some("VNI-Times")), unicode, "ALL-CAPS Unicode corrupted under VNI-Times: {unicode:?}");
        }
    }

    #[test]
    fn test_office_group5_vni_complex_syllables_and_engineering_acronyms() {
        // Why: VNI vowel+tone pairs (OÁ/UOÀ/EÁ/ÒA) and adjacent uppercase English acronyms must decode cleanly without distorting PCCC/MEP/HVAC/VNIcons.
        for (raw, expected) in [
            ("COÁT THEÙP", "CỐT THÉP"),
            ("NGUOÀN", "NGUỒN"),
            ("THIEÁT KEÁ", "THIẾT KẾ"),
            ("ñòa chæ", "địa chỉ"),
            ("ÑÒA CHAÁT", "ĐỊA CHẤT"),
            ("HEÄ THOÁNG PCCC", "HỆ THỐNG PCCC"),
            ("QA/QC MEP HVAC", "QA/QC MEP HVAC"),
        ] {
            assert_eq!(transcode_vietnamese(raw, Some("VNI-Times")), expected, "VNI complex syllable failed on {raw:?}");
        }
        assert_eq!(transcode_vietnamese("Home Search Settings", Some("VNIcons")), "Home Search Settings");
    }

    #[test]
    fn test_office_group9_mixed_case_unicode_above_ff_under_legacy_fonts() {
        // Why: Tier 1 (> U+00FF) protects mixed-case Unicode notes typed into drawings whose style still names a legacy Vietnamese font.
        for unicode in ["Phòng ngủ 1", "Cộng hòa", "Đồ án"] {
            assert_eq!(transcode_vietnamese(unicode, Some(".VnTime")), unicode, "Tier-1 failed under .VnTime for {unicode:?}");
            assert_eq!(transcode_vietnamese(unicode, Some("VNI-Times")), unicode, "Tier-1 failed under VNI-Times for {unicode:?}");
        }
    }

    fn encode_tcvn3_char(c: char) -> char {
        match c {
            'Đ' => '§',
            'đ' => '®',
            'à' => 'µ',
            'á' => '¸',
            'ả' => '¶',
            'ã' => '·',
            'ạ' => '¹',
            'ă' => '¨',
            'ằ' => '»',
            'ắ' => '¾',
            'ẳ' => '¼',
            'ẵ' => '½',
            'ặ' => 'Æ',
            'â' => '©',
            'ầ' => 'Ç',
            'ấ' => 'Ê',
            'ẩ' => 'È',
            'ẫ' => 'É',
            'ậ' => 'Ë',
            'è' => 'Ì',
            'é' => 'Ð',
            'ẻ' => 'Î',
            'ẽ' => 'Ï',
            'ẹ' => 'Ñ',
            'ê' => 'ª',
            'ề' => 'Ò',
            'ế' => 'Õ',
            'ể' => 'Ó',
            'ễ' => 'Ô',
            'ệ' => 'Ö',
            'ì' => '×',
            'í' => 'Ý',
            'ỉ' => 'Ø',
            'ĩ' => 'Ü',
            'ị' => 'Þ',
            'ò' => 'ß',
            'ó' => 'ã',
            'ỏ' => 'á',
            'õ' => 'â',
            'ọ' => 'ä',
            'ô' => '«',
            'ồ' => 'å',
            'ố' => 'è',
            'ổ' => 'æ',
            'ỗ' => 'ç',
            'ộ' => 'é',
            'ơ' => '¬',
            'ờ' => 'ê',
            'ớ' => 'í',
            'ở' => 'ë',
            'ỡ' => 'ì',
            'ợ' => 'î',
            'ù' => 'ï',
            'ú' => 'ó',
            'ủ' => 'ñ',
            'ũ' => 'ò',
            'ụ' => 'ô',
            'ư' => '\u{00AD}',
            'ừ' => 'õ',
            'ứ' => 'ø',
            'ử' => 'ö',
            'ữ' => '÷',
            'ự' => 'ù',
            'ỳ' => 'ú',
            'ý' => 'ý',
            'ỷ' => 'û',
            'ỹ' => 'ü',
            'ỵ' => 'þ',
            other => other,
        }
    }

    fn encode_tcvn3_lower(s: &str, out: &mut String) {
        out.clear();
        for c in s.chars() {
            out.push(encode_tcvn3_char(c));
        }
    }

    fn encode_tcvn3_upper_slots(s: &str, out: &mut String) {
        out.clear();
        for c in s.chars() {
            if c.is_ascii() {
                out.push(c.to_ascii_uppercase());
            } else if c == 'Đ' || c == 'đ' {
                out.push('§');
            } else {
                for lc in c.to_lowercase() {
                    out.push(encode_tcvn3_char(lc));
                }
            }
        }
    }

    fn encode_vni_into(s: &str, out: &mut String) {
        out.clear();
        for c in s.chars() {
            match c {
                'Đ' => out.push('Ñ'),
                'đ' => out.push('ñ'),
                'Ơ' => out.push('Ô'),
                'ơ' => out.push('ô'),
                'Ư' => out.push('Ö'),
                'ư' => out.push('ö'),
                'Ỉ' => out.push('Æ'),
                'ỉ' => out.push('æ'),
                'Ị' => out.push('Ò'),
                'ị' => out.push('ò'),
                'Ĩ' => out.push('Ó'),
                'ĩ' => out.push('ó'),
                'Ỵ' => out.push('Î'),
                'ỵ' => out.push('î'),
                'À' => out.push_str("AØ"),
                'Á' => out.push_str("AÙ"),
                'Â' => out.push_str("AÂ"),
                'Ã' => out.push_str("AÕ"),
                'Ạ' => out.push_str("AÏ"),
                'Ả' => out.push_str("AÛ"),
                'Ấ' => out.push_str("AÁ"),
                'Ầ' => out.push_str("AÀ"),
                'Ẩ' => out.push_str("AÅ"),
                'Ẫ' => out.push_str("AÃ"),
                'Ậ' => out.push_str("AÄ"),
                'Ă' => out.push_str("AÊ"),
                'Ắ' => out.push_str("AÉ"),
                'Ằ' => out.push_str("AÈ"),
                'Ẳ' => out.push_str("AÚ"),
                'Ẵ' => out.push_str("AÜ"),
                'Ặ' => out.push_str("AË"),
                'È' => out.push_str("EØ"),
                'É' => out.push_str("EÙ"),
                'Ê' => out.push_str("EÂ"),
                'Ẽ' => out.push_str("EÕ"),
                'Ẹ' => out.push_str("EÏ"),
                'Ẻ' => out.push_str("EÛ"),
                'Ế' => out.push_str("EÁ"),
                'Ề' => out.push_str("EÀ"),
                'Ể' => out.push_str("EÅ"),
                'Ễ' => out.push_str("EÃ"),
                'Ệ' => out.push_str("EÄ"),
                'Ì' => out.push_str("IØ"),
                'Í' => out.push_str("IÙ"),
                'Ò' => out.push_str("OØ"),
                'Ó' => out.push_str("OÙ"),
                'Ô' => out.push_str("OÂ"),
                'Õ' => out.push_str("OÕ"),
                'Ọ' => out.push_str("OÏ"),
                'Ỏ' => out.push_str("OÛ"),
                'Ố' => out.push_str("OÁ"),
                'Ồ' => out.push_str("OÀ"),
                'Ổ' => out.push_str("OÅ"),
                'Ỗ' => out.push_str("OÃ"),
                'Ộ' => out.push_str("OÄ"),
                'Ớ' => out.push_str("ÔÙ"),
                'Ờ' => out.push_str("ÔØ"),
                'Ở' => out.push_str("ÔÛ"),
                'Ỡ' => out.push_str("ÔÕ"),
                'Ợ' => out.push_str("ÔÏ"),
                'Ù' => out.push_str("UØ"),
                'Ú' => out.push_str("UÙ"),
                'Ũ' => out.push_str("UÕ"),
                'Ụ' => out.push_str("UÏ"),
                'Ủ' => out.push_str("UÛ"),
                'Ứ' => out.push_str("ÖÙ"),
                'Ừ' => out.push_str("ÖØ"),
                'Ử' => out.push_str("ÖÛ"),
                'Ữ' => out.push_str("ÖÕ"),
                'Ự' => out.push_str("ÖÏ"),
                'Ỳ' => out.push_str("YØ"),
                'Ý' => out.push_str("YÙ"),
                'Ỹ' => out.push_str("YÕ"),
                'Ỷ' => out.push_str("YÛ"),
                'à' => out.push_str("aø"),
                'á' => out.push_str("aù"),
                'â' => out.push_str("aâ"),
                'ã' => out.push_str("aõ"),
                'ạ' => out.push_str("aï"),
                'ả' => out.push_str("aû"),
                'ấ' => out.push_str("aá"),
                'ầ' => out.push_str("aà"),
                'ẩ' => out.push_str("aå"),
                'ẫ' => out.push_str("aã"),
                'ậ' => out.push_str("aä"),
                'ă' => out.push_str("aê"),
                'ắ' => out.push_str("aé"),
                'ằ' => out.push_str("aè"),
                'ẳ' => out.push_str("aú"),
                'ẵ' => out.push_str("aü"),
                'ặ' => out.push_str("aë"),
                'è' => out.push_str("eø"),
                'é' => out.push_str("eù"),
                'ê' => out.push_str("eâ"),
                'ẽ' => out.push_str("eõ"),
                'ẹ' => out.push_str("eï"),
                'ẻ' => out.push_str("eû"),
                'ế' => out.push_str("eá"),
                'ề' => out.push_str("eà"),
                'ể' => out.push_str("eå"),
                'ễ' => out.push_str("eã"),
                'ệ' => out.push_str("eä"),
                'ì' => out.push_str("iø"),
                'í' => out.push_str("iù"),
                'ò' => out.push_str("oø"),
                'ó' => out.push_str("où"),
                'ô' => out.push_str("oâ"),
                'õ' => out.push_str("oõ"),
                'ọ' => out.push_str("oï"),
                'ỏ' => out.push_str("oû"),
                'ố' => out.push_str("oá"),
                'ồ' => out.push_str("oà"),
                'ổ' => out.push_str("oå"),
                'ỗ' => out.push_str("oã"),
                'ộ' => out.push_str("oä"),
                'ớ' => out.push_str("ôù"),
                'ờ' => out.push_str("ôø"),
                'ở' => out.push_str("ôû"),
                'ỡ' => out.push_str("ôõ"),
                'ợ' => out.push_str("ôï"),
                'ù' => out.push_str("uø"),
                'ú' => out.push_str("uù"),
                'ũ' => out.push_str("uõ"),
                'ụ' => out.push_str("uï"),
                'ủ' => out.push_str("uû"),
                'ứ' => out.push_str("öù"),
                'ừ' => out.push_str("öø"),
                'ử' => out.push_str("öû"),
                'ữ' => out.push_str("öõ"),
                'ự' => out.push_str("öï"),
                'ỳ' => out.push_str("yø"),
                'ý' => out.push_str("yù"),
                'ỹ' => out.push_str("yõ"),
                'ỷ' => out.push_str("yû"),
                other => out.push(other),
            }
        }
    }

    #[test]
    fn exhaustive_vietnamese_syllable_roundtrip_sweep() {
        // Why: Exhaustively sweeps 7,128 generated Vietnamese syllables (18 onsets x 66 vowels x 6 codas)
        // across lowercase, Title Case, and ALL CAPS in TCVN3/TCVN3H/VNI (plus > U+00FF Unicode protection)
        // so no individual syllable pattern can slip past the 3-tier Unicode guard.
        const ONSETS: [&str; 18] = ["b", "c", "ch", "d", "đ", "g", "h", "k", "l", "m", "n", "ng", "nh", "ph", "t", "th", "tr", "v"];
        const VOWELS: [char; 66] = [
            'à', 'á', 'ả', 'ã', 'ạ', 'ă', 'ằ', 'ắ', 'ẳ', 'ẵ', 'ặ', 'â', 'ầ', 'ấ', 'ẩ', 'ẫ', 'ậ', 'è', 'é', 'ẻ', 'ẽ', 'ẹ', 'ê', 'ề', 'ế', 'ể', 'ễ',
            'ệ', 'ì', 'í', 'ỉ', 'ĩ', 'ị', 'ò', 'ó', 'ỏ', 'õ', 'ọ', 'ô', 'ồ', 'ố', 'ổ', 'ỗ', 'ộ', 'ơ', 'ờ', 'ớ', 'ở', 'ỡ', 'ợ', 'ù', 'ú', 'ủ', 'ũ',
            'ụ', 'ư', 'ừ', 'ứ', 'ử', 'ữ', 'ự', 'ỳ', 'ý', 'ỷ', 'ỹ', 'ỵ',
        ];
        const CODAS: [&str; 6] = ["", "c", "m", "n", "ng", "t"];

        let mut syl = String::with_capacity(16);
        let mut title = String::with_capacity(16);
        let mut upper = String::with_capacity(16);
        let mut phrase_lower = String::with_capacity(32);
        let mut phrase_title = String::with_capacity(32);
        let mut phrase_upper = String::with_capacity(32);
        let mut encoded = String::with_capacity(48);

        for &onset in &ONSETS {
            for &vowel in &VOWELS {
                for &coda in &CODAS {
                    syl.clear();
                    syl.push_str(onset);
                    syl.push(vowel);
                    syl.push_str(coda);

                    title.clear();
                    let mut sc = syl.chars();
                    if let Some(first) = sc.next() {
                        for uc in first.to_uppercase() {
                            title.push(uc);
                        }
                        title.push_str(sc.as_str());
                    }

                    upper.clear();
                    for uc in syl.to_uppercase().chars() {
                        upper.push(uc);
                    }

                    // 1. Standalone syllable decode sweep
                    encode_tcvn3_lower(&syl, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTime")), syl, "TCVN3 standalone failed: {syl}");
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTimeH")), upper, "TCVN3H standalone failed: {syl}");

                    encode_vni_into(&syl, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some("VNI-Times")), syl, "VNI standalone failed: {syl}");

                    // 2. 2-word phrase sweep (lowercase, Title Case, ALL CAPS)
                    phrase_lower.clear();
                    phrase_lower.push_str("bản vẽ ");
                    phrase_lower.push_str(&syl);
                    encode_tcvn3_lower(&phrase_lower, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTime")), phrase_lower, "TCVN3 phrase lower failed: {phrase_lower}");
                    encode_vni_into(&phrase_lower, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some("VNI-Times")), phrase_lower, "VNI phrase lower failed: {phrase_lower}");

                    phrase_title.clear();
                    phrase_title.push_str("Bản vẽ ");
                    phrase_title.push_str(&title);
                    encode_tcvn3_lower(&phrase_title, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTime")), phrase_title, "TCVN3 phrase title failed: {phrase_title}");
                    encode_vni_into(&phrase_title, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some("VNI-Times")), phrase_title, "VNI phrase title failed: {phrase_title}");

                    phrase_upper.clear();
                    phrase_upper.push_str("BẢN VẼ ");
                    phrase_upper.push_str(&upper);
                    encode_tcvn3_upper_slots(&phrase_upper, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTime")), phrase_upper, "TCVN3 phrase upper failed: {phrase_upper}");
                    encode_tcvn3_lower(&phrase_lower, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some(".VnTimeH")), phrase_upper, "TCVN3H phrase upper failed: {phrase_upper}");
                    encode_vni_into(&phrase_upper, &mut encoded);
                    assert_eq!(transcode_vietnamese(&encoded, Some("VNI-Times")), phrase_upper, "VNI phrase upper failed: {phrase_upper}");

                    // 3. Unicode > U+00FF protection sweep
                    for u in [&syl, &title, &upper] {
                        if u.chars().any(|c| c as u32 > 0x00FF) {
                            let r_tcvn = transcode_vietnamese(u, Some(".VnTime"));
                            assert!(matches!(r_tcvn, Cow::Borrowed(_)) && r_tcvn == u.as_str(), "TCVN3 corrupted >U+00FF Unicode {u}");
                            let r_vni = transcode_vietnamese(u, Some("VNI-Times"));
                            assert!(matches!(r_vni, Cow::Borrowed(_)) && r_vni == u.as_str(), "VNI corrupted >U+00FF Unicode {u}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_all_tcvn3_composites_are_reachable_through_transcode() {
        // Why: Every 2-char TCVN3 uppercase composite (including EÌ -> È and IÝ -> Í) must be
        // recognized as Tier-2 legacy evidence so no composite table entry is shadowed by Tier 3.
        let pairs = [
            ("Aµ", "À"),
            ("A¸", "Á"),
            ("A·", "Ã"),
            ("A¹", "Ạ"),
            ("A¶", "Ả"),
            ("EÌ", "È"),
            ("EÐ", "É"),
            ("EÑ", "Ẹ"),
            ("EÎ", "Ẻ"),
            ("EÏ", "Ẽ"),
            ("I×", "Ì"),
            ("IÝ", "Í"),
            ("IÜ", "Ĩ"),
            ("IØ", "Ỉ"),
            ("IÞ", "Ị"),
            ("Oß", "Ò"),
            ("Oã", "Ó"),
            ("Oâ", "Õ"),
            ("Oä", "Ọ"),
            ("Oá", "Ỏ"),
            ("Uï", "Ù"),
            ("Uó", "Ú"),
            ("Uò", "Ũ"),
            ("Uô", "Ụ"),
            ("Uñ", "Ủ"),
            ("Yý", "Ý"),
            ("Yú", "Ỳ"),
            ("Yþ", "Ỵ"),
            ("Yû", "Ỷ"),
            ("Yü", "Ỹ"),
            ("¢Ê", "Ấ"),
            ("¢Ç", "Ầ"),
            ("¢È", "Ẩ"),
            ("¢É", "Ẫ"),
            ("¢Ë", "Ậ"),
            ("¡¾", "Ắ"),
            ("¡»", "Ằ"),
            ("¡¼", "Ẳ"),
            ("¡½", "Ẵ"),
            ("¡Æ", "Ặ"),
            ("£Õ", "Ế"),
            ("£Ò", "Ề"),
            ("£Ó", "Ể"),
            ("£Ô", "Ễ"),
            ("£Ö", "Ệ"),
            ("¤è", "Ố"),
            ("¤å", "Ồ"),
            ("¤æ", "Ổ"),
            ("¤ç", "Ỗ"),
            ("¤é", "Ộ"),
            ("¥í", "Ớ"),
            ("¥ê", "Ờ"),
            ("¥ë", "Ở"),
            ("¥ì", "Ỡ"),
            ("¥î", "Ợ"),
            ("¦ø", "Ứ"),
            ("¦õ", "Ừ"),
            ("¦ö", "Ử"),
            ("¦÷", "Ữ"),
            ("¦ù", "Ự"),
        ];
        assert_eq!(pairs.len(), 60);
        for (raw, expected) in pairs {
            assert_eq!(transcode_vietnamese(raw, Some(".VnTime")), expected, "TCVN3 composite failed: {raw:?}");
            assert_eq!(transcode_vietnamese(raw, Some(".VnTimeH")), expected, "TCVN3H composite failed: {raw:?}");
        }
    }

    #[test]
    fn test_tcvn3_all_caps_y_acute_and_kim_homoglyph_boundary() {
        // Why: In Vietnamese orthography, 'Ý' before a consonant (not after 'U') is impossible in Unicode
        // and proves TCVN3 'Í', whereas standalone ALL-CAPS "KÌM" is a valid Unicode homoglyph.
        for (raw, expected) in [("TÝNH", "TÍNH"), ("KÝCH", "KÍCH"), ("CHÝNH", "CHÍNH"), ("ÝCH", "ÍCH"), ("ÝT", "ÍT"), ("KÝN", "KÍN")] {
            assert_eq!(transcode_vietnamese(raw, Some(".VnTime")), expected, ".VnTime failed for {raw:?}");
            assert_eq!(transcode_vietnamese(raw, Some(".VnTimeH")), expected, ".VnTimeH failed for {raw:?}");
        }

        for unicode in ["CHÚ Ý", "LÝ DO", "QUÝT", "TÍNH"] {
            assert_eq!(transcode_vietnamese(unicode, Some(".VnTime")), unicode, ".VnTime corrupted Unicode {unicode:?}");
            assert_eq!(transcode_vietnamese(unicode, Some("VNI-Times")), unicode, "VNI-Times corrupted Unicode {unicode:?}");
        }

        assert_eq!(transcode_vietnamese("kÌm", Some(".VnTime")), "kèm");
        assert_eq!(transcode_vietnamese("KÌm", Some(".VnTime")), "Kèm");
        assert_eq!(transcode_vietnamese("KÌM THEO B¶N VÏ", Some(".VnTime")), "KÈM THEO BẢN VẼ");
        assert_eq!(transcode_vietnamese("kÌm", Some(".VnTimeH")), "KÈM");
        // Irreducible Tier-3 homoglyph boundary: standalone ALL-CAPS "KÌM" is also valid Unicode ("KÌM").
        assert_eq!(transcode_vietnamese("KÌM", Some(".VnTime")), "KÌM");
    }

    #[test]
    fn test_all_vni_composites_and_singles_are_reachable_through_transcode() {
        // Why: Sweeps the full domain of `match_vni_composite` (128 entries) and `match_vni_single`
        // (14 entries) directly against `transcode_vietnamese(..., Some("VNI-Times"))` so no entry
        // can be silently shadowed by the Unicode guard.
        let mut composite_count = 0usize;
        for b1 in 0x41u8..=0xFFu8 {
            let c1 = b1 as char;
            for b2 in 0x80u8..=0xFFu8 {
                let c2 = b2 as char;
                if let Some(expected) = match_vni_composite(c1, c2) {
                    composite_count += 1;
                    let raw = format!("{c1}{c2}");
                    assert_eq!(transcode_vietnamese(&raw, Some("VNI-Times")), expected, "VNI standalone composite failed: {raw:?}");
                    if c1.is_uppercase() && !matches!((c1, c2), ('O', 'Á') | ('O', 'À') | ('O', 'Ã')) {
                        let phrase_raw = format!("{raw} TOÀN");
                        let phrase_expected = format!("{expected} TỒN");
                        assert_eq!(
                            transcode_vietnamese(&phrase_raw, Some("VNI-Times")),
                            phrase_expected,
                            "VNI Tier-2 composite phrase failed: {phrase_raw:?}"
                        );
                    }
                }
            }
        }
        assert_eq!(composite_count, 128);

        for (raw, expected) in [("BAÕO TOÀN", "BÃO TỒN"), ("VEÕ TOÀN", "VẼ TỒN"), ("YÙ TOÀN", "Ý TỒN"), ("LÔÙN TOÀN", "LỚN TỒN")]
        {
            assert_eq!(transcode_vietnamese(raw, Some("VNI-Times")), expected, "VNI Tier-2 phrase failed: {raw:?}");
        }

        let mut single_count = 0usize;
        for b in 0x80u8..=0xFFu8 {
            let c = b as char;
            if let Some(expected) = match_vni_single(c) {
                single_count += 1;
                let raw = c.to_string();
                let exp = expected.to_string();
                assert_eq!(transcode_vietnamese(&raw, Some("VNI-Times")), exp, "VNI standalone single failed: {raw:?}");
            }
        }
        assert_eq!(single_count, 14);
    }

    #[test]
    fn test_all_tcvn3_singles_are_reachable_through_transcode() {
        // Why: Sweeps every entry of `match_tcvn3_single` over 0x80..=0xFF standalone against
        // `.VnTime` and `.VnTimeH`, documenting the only two irreducible standalone ALL-CAPS
        // homoglyphs (`'Ì'` and `'Ý'`).
        let mut single_count = 0usize;
        for b in 0x80u8..=0xFFu8 {
            let c = b as char;
            if let Some(expected) = match_tcvn3_single(c) {
                single_count += 1;
                let raw = c.to_string();
                if matches!(c, 'Ì' | 'Ý') {
                    assert_eq!(transcode_vietnamese(&raw, Some(".VnTime")), raw, "TCVN3 homoglyph should stay literal: {raw:?}");
                    assert_eq!(transcode_vietnamese(&raw, Some(".VnTimeH")), raw, "TCVN3H homoglyph should stay literal: {raw:?}");
                    let mixed = format!("k{c}m");
                    let exp_lower = format!("k{expected}m");
                    let exp_upper = format!("K{}M", expected.to_uppercase());
                    assert_eq!(transcode_vietnamese(&mixed, Some(".VnTime")), exp_lower, "TCVN3 mixed-case failed: {mixed:?}");
                    assert_eq!(transcode_vietnamese(&mixed, Some(".VnTimeH")), exp_upper, "TCVN3H mixed-case failed: {mixed:?}");
                } else {
                    let exp_lower = expected.to_string();
                    let exp_upper = expected.to_uppercase().to_string();
                    assert_eq!(transcode_vietnamese(&raw, Some(".VnTime")), exp_lower, "TCVN3 standalone single failed: {raw:?}");
                    assert_eq!(transcode_vietnamese(&raw, Some(".VnTimeH")), exp_upper, "TCVN3H standalone single failed: {raw:?}");
                }
            }
        }
        assert_eq!(single_count, 74);
    }

    #[test]
    fn test_font_hint_variants_and_negative_guards() {
        // Why: Verifies all legacy Vietnamese font stem families (TCVN3, TCVN3H, VNI) and
        // ensures non-legacy fonts and empty/short stems return None, while `VNIcons` keeps its
        // pinned Unicode/ASCII protection.
        for font in [
            ".VnTime",
            ".VnArial.ttf",
            ".VnTech",
            ".VnMath",
            ".VnGraph",
            ".VnFlash",
            ".VnBrush",
            "vnsimli.shx",
            "vntime.ttf",
            "vnroman.shx",
            "tcvn.ttf",
            "vn",
        ] {
            assert_eq!(is_vietnamese_font(font), Some(VietnameseEncoding::Tcvn3), "Expected Tcvn3 for {font:?}");
        }

        for font in [".VnTimeH", ".VnArialH", "vntimeh.ttf", "vnarialh.shx"] {
            assert_eq!(is_vietnamese_font(font), Some(VietnameseEncoding::Tcvn3H), "Expected Tcvn3H for {font:?}");
        }

        for font in ["VNI-Helve", "VNI-Times.ttf", "VNI-Aptima", "VHELVCN.TTF", "VTIMESN.TTF", "VAVON.TTF", "vcour.ttf"] {
            assert_eq!(is_vietnamese_font(font), Some(VietnameseEncoding::Vni), "Expected Vni for {font:?}");
        }

        for font in ["", "   ", ".vn", "arial.ttf", "Standard", "romans.shx", "txt", "vnext.ttf", "vnorth", "Times New Roman"] {
            assert_eq!(is_vietnamese_font(font), None, "Expected None for {font:?}");
        }

        assert_eq!(is_vietnamese_font("VNIcons"), Some(VietnameseEncoding::Vni));
        let u = transcode_vietnamese("TÒA NHÀ", Some("VNIcons"));
        assert!(matches!(u, Cow::Borrowed(_)) && u == "TÒA NHÀ");
        let a = transcode_vietnamese("Home Search Settings", Some("VNIcons"));
        assert!(matches!(a, Cow::Borrowed(_)) && a == "Home Search Settings");
    }
}
