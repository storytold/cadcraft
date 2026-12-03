//! Korean text: the fonts Korean drawings name, the installed fonts that stand in for them,
//! Hangul character classes and the composition of conjoining jamo.
//!
//! Korean drawings name their fonts by Korean family name (`맑은 고딕`, `굴림`, `HY견고딕`) or by
//! a Windows file (`gulim.ttc`, `malgun.ttf`) that no other system has. A font file's stem never
//! looks like its Korean name, so [`crate::ttf::find`] asks here for the files that may hold it
//! ([`known`]), then for an installed font of the same kind ([`Class`]): a gothic (sans-serif)
//! face for a gothic font, a myeongjo (serif) face for a myeongjo one. Latin letters and digits
//! then stay in a font drawn like the text's Hangul instead of the stroke font.

/// The kind of a Korean font, for picking an installed font that stands in for a missing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// 고딕 / 돋움 (sans-serif).
    Gothic,
    /// 명조 / 바탕 / 궁서 (serif).
    Serif,
}

/// A Korean font known by its names: `names` are normalised (lower case, no spaces, hyphens or
/// underscores; Korean and English family names and the Windows file stem), `files` are the
/// normalised file stems that hold it (a collection such as `gulim.ttc` holds several families;
/// the face is picked by name).
pub(crate) struct Known {
    pub(crate) names: &'static [&'static str],
    pub(crate) files: &'static [&'static str],
    pub(crate) class: Class,
}

const fn k(names: &'static [&'static str], files: &'static [&'static str], class: Class) -> Known {
    Known { names, files, class }
}

/// The fonts Korean drawings name most: those Windows, macOS and the common free families ship.
const KNOWN: &[Known] = &[
    k(&["맑은고딕", "malgungothic", "malgun"], &["malgun"], Class::Gothic),
    k(&["굴림", "gulim"], &["gulim"], Class::Gothic),
    k(&["굴림체", "gulimche"], &["gulim"], Class::Gothic),
    k(&["돋움", "dotum"], &["gulim", "dotum"], Class::Gothic),
    k(&["돋움체", "dotumche"], &["gulim", "dotum"], Class::Gothic),
    k(&["바탕", "batang"], &["batang"], Class::Serif),
    k(&["바탕체", "batangche"], &["batang"], Class::Serif),
    k(&["궁서", "gungsuh"], &["batang", "gungsuh"], Class::Serif),
    k(&["궁서체", "gungsuhche"], &["batang", "gungsuh"], Class::Serif),
    k(&["나눔고딕", "nanumgothic"], &["nanumgothic"], Class::Gothic),
    k(&["나눔바른고딕", "nanumbarungothic"], &["nanumbarungothic"], Class::Gothic),
    k(&["나눔스퀘어", "nanumsquare"], &["nanumsquare", "nanumsquarer"], Class::Gothic),
    k(&["나눔명조", "nanummyeongjo"], &["nanummyeongjo"], Class::Serif),
    k(&["애플sd산돌고딕neo", "applesdgothicneo"], &["applesdgothicneo"], Class::Gothic),
    k(&["애플고딕", "applegothic"], &["applegothic"], Class::Gothic),
    k(&["애플명조", "applemyungjo"], &["applemyungjo"], Class::Serif),
    k(
        &["본고딕", "sourcehansanskr", "sourcehansansk", "notosanscjkkr", "notosanskr"],
        &["sourcehansanskr", "notosanscjkkr", "notosanskr"],
        Class::Gothic,
    ),
    k(
        &["본명조", "sourcehanserifkr", "sourcehanserifk", "notoserifcjkkr", "notoserifkr"],
        &["sourcehanserifkr", "notoserifcjkkr", "notoserifkr"],
        Class::Serif,
    ),
];

/// Installed gothic fonts that stand in for a missing gothic Korean font, best first. Matched as
/// parts of normalised file stems.
pub(crate) const GOTHIC: &[&str] = &[
    "malgun",
    "applesdgothicneo",
    "nanumgothic",
    "notosanscjkkr",
    "notosanskr",
    "sourcehansanskr",
    "nanumbarungothic",
    "notosanscjk",
    "sourcehansans",
    "applegothic",
    "gulim",
    "unfonts",
    "baekmuk",
];

/// Installed myeongjo fonts that stand in for a missing serif Korean font, best first.
pub(crate) const SERIF: &[&str] =
    &["batang", "applemyungjo", "nanummyeongjo", "notoserifcjkkr", "notoserifkr", "sourcehanserifkr", "notoserifcjk", "sourcehanserif"];

/// File stems (normalised prefixes) of fonts that may carry a Korean family name: searched by
/// name when a drawing names a Korean font CADCraft doesn't know (`HY견고딕` is `H2GTRE.TTF`).
pub(crate) const NAME_HINTS: &[&str] = &[
    "h2",
    "hy",
    "hm",
    "hc",
    "hanbatang",
    "handotum",
    "hcr",
    "nanum",
    "malgun",
    "gulim",
    "batang",
    "dotum",
    "gungsuh",
    "applesdgothic",
    "applegothic",
    "applemyungjo",
    "notosanskr",
    "notoserifkr",
    "notosanscjk",
    "notoserifcjk",
    "sourcehan",
    "spoqa",
    "pretendard",
    "kopub",
    "yoon",
    "sandoll",
    "binggrae",
    "kakao",
    "gmarket",
    "suit",
];

/// The known Korean font with this normalised name, if any.
pub(crate) fn known(name: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|f| f.names.contains(&name))
}

/// The kind of Korean font `name` (normalised) is: a known font's, or for a Korean name CADCraft
/// doesn't know, myeongjo when the name says so and gothic otherwise. `None` for other names.
pub(crate) fn class(name: &str) -> Option<Class> {
    if let Some(f) = known(name) {
        return Some(f.class);
    }
    if !name.chars().any(is_hangul) {
        return None;
    }
    let serif = ["명조", "바탕", "궁서", "신명", "myeongjo", "myungjo", "batang", "serif"];
    Some(if serif.iter().any(|w| name.contains(w)) { Class::Serif } else { Class::Gothic })
}

/// The stand-in font names for a class.
pub(crate) fn substitutes(class: Class) -> &'static [&'static str] {
    match class {
        Class::Gothic => GOTHIC,
        Class::Serif => SERIF,
    }
}

/// Whether `c` is Hangul: a syllable, a conjoining or compatibility jamo, or a halfwidth jamo.
pub(crate) fn is_hangul(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7AF}'
        | '\u{D7B0}'..='\u{D7FF}'
        | '\u{FFA0}'..='\u{FFDC}')
}

/// Characters Korean text shares with Chinese and Japanese text (Hanja, CJK punctuation and
/// symbols such as ㎡, ①, 「」, ※, fullwidth forms), which a Korean font draws in Korean forms.
pub(crate) fn is_cjk_shared(c: char) -> bool {
    matches!(c,
        '\u{203B}'
        | '\u{2460}'..='\u{24FF}'
        | '\u{2E80}'..='\u{2FDF}'
        | '\u{3000}'..='\u{303F}'
        | '\u{3200}'..='\u{33FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF00}'..='\u{FFEF}')
}

thread_local! {
    /// Whether the text being laid out on this thread has Hangul (see [`scope`]).
    static KOREAN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While alive, text laid out on this thread is Korean when `s` has Hangul or an enclosing scope
/// said so; dropping it restores the enclosing state.
pub(crate) struct Scope(bool);

impl Drop for Scope {
    fn drop(&mut self) {
        KOREAN.with(|k| k.set(self.0));
    }
}

/// Mark the text `s` (a whole TEXT string or MTEXT contents) being laid out on this thread as
/// Korean if it has Hangul, so the characters Korean shares with Chinese and Japanese text
/// ([`is_cjk_shared`]) come from the font that draws its Hangul. MTEXT lays its words out one by
/// one; a word of Hanja alone still belongs to the Korean text around it.
pub(crate) fn scope(s: &str) -> Scope {
    let prev = KOREAN.with(std::cell::Cell::get);
    KOREAN.with(|k| k.set(prev || s.chars().any(is_hangul)));
    Scope(prev)
}

/// Whether the text being laid out on this thread is Korean ([`scope`]).
pub(crate) fn in_korean_text() -> bool {
    KOREAN.with(std::cell::Cell::get)
}

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// The syllable `a` and `b` compose to (Unicode's canonical composition of Hangul: a leading
/// consonant and a vowel make an LV syllable, an LV syllable and a trailing consonant an LVT one).
fn compose_pair(a: char, b: char) -> Option<char> {
    let (a, b) = (u32::from(a), u32::from(b));
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return char::from_u32(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE).is_multiple_of(T_COUNT) && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return char::from_u32(a + (b - T_BASE));
    }
    None
}

/// Compose conjoining jamo into syllables (as NFC does), keeping each syllable's first letter's
/// flags: text from macOS file names and other NFD sources shows `한` rather than `ㅎㅏㄴ`. Other
/// characters, and jamo with no modern syllable, are left as they are.
pub(crate) fn compose<T: Copy>(chars: Vec<(char, T)>) -> Vec<(char, T)> {
    if !chars.iter().any(|(c, _)| matches!(*c, '\u{1100}'..='\u{11FF}')) {
        return chars;
    }
    let mut out: Vec<(char, T)> = Vec::with_capacity(chars.len());
    for (c, flags) in chars {
        if let Some(last) = out.last_mut()
            && let Some(s) = compose_pair(last.0, c)
        {
            last.0 = s;
            continue;
        }
        out.push((c, flags));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composed(s: &str) -> String {
        compose(s.chars().map(|c| (c, ())).collect()).into_iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn conjoining_jamo_compose_into_syllables() {
        // 한글 도면 in NFD (as macOS file names store it).
        assert_eq!(composed("\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF} \u{1103}\u{1169}\u{1106}\u{1167}\u{11AB}"), "한글 도면");
        // An LV syllable takes a following trailing consonant.
        assert_eq!(composed("하\u{11AB}"), "한");
        // Compatibility jamo, lone jamo and other text stay as they are.
        assert_eq!(composed("ㅎㅏㄴ abc"), "ㅎㅏㄴ abc");
        assert_eq!(composed("\u{1100}\u{1100}\u{11AB}"), "\u{1100}\u{1100}\u{11AB}");
        assert_eq!(composed("한\u{11AB}"), "한\u{11AB}");
        assert_eq!(composed(""), "");
        // Archaic jamo outside the modern ranges have no precomposed syllable.
        assert_eq!(composed("\u{1113}\u{1161}"), "\u{1113}\u{1161}");
    }

    #[test]
    fn korean_names_and_classes() {
        assert_eq!(known("맑은고딕").map(|f| f.files), Some(&["malgun"][..]));
        assert_eq!(known("gulim").map(|f| f.class), Some(Class::Gothic));
        assert_eq!(class("바탕체"), Some(Class::Serif));
        assert_eq!(class("hy견고딕"), Some(Class::Gothic));
        assert_eq!(class("hy신명조"), Some(Class::Serif));
        assert_eq!(class("arial"), None);
        assert_eq!(class(""), None);
    }

    #[test]
    fn hangul_and_shared_cjk_classes() {
        for c in ['가', '힣', 'ㄱ', '\u{1100}', '\u{FFBE}'] {
            assert!(is_hangul(c), "{c}");
        }
        for c in ['建', '築', '①', '㎡', '「', '※', '（'] {
            assert!(is_cjk_shared(c) && !is_hangul(c), "{c}");
        }
        assert!(!is_hangul('A') && !is_cjk_shared('A'));
    }

    #[test]
    fn korean_scope_nests_and_restores() {
        assert!(!in_korean_text());
        {
            let _outer = scope("建築 설계");
            assert!(in_korean_text());
            {
                let _inner = scope("建築");
                assert!(in_korean_text(), "a Hanja word inside Korean text stays Korean");
            }
            assert!(in_korean_text());
        }
        assert!(!in_korean_text());
        let _latin = scope("建築 ABC");
        assert!(!in_korean_text());
    }
}
