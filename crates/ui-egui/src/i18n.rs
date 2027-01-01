//! Display-time localization, following the sibling Craft apps' TSV convention.
//! English strings remain lookup keys; command IDs, drawing data and automation stay unchanged.
//! Add a catalog, a `LANGUAGES` row and a preference variant to introduce another language.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preference {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "el")]
    Greek,
    #[serde(rename = "uk")]
    Ukrainian,
    #[serde(rename = "pl")]
    Polish,
    #[serde(rename = "pt-BR")]
    BrazilianPortuguese,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "es")]
    Spanish,
    #[serde(rename = "cs")]
    Czech,
    #[serde(rename = "sk")]
    Slovak,
    #[serde(rename = "ru")]
    Russian,
    #[serde(rename = "fr")]
    French,
    #[serde(rename = "zh")]
    Chinese,
    #[serde(rename = "zh-TW")]
    TraditionalChinese,
    #[serde(rename = "it")]
    Italian,
    #[serde(rename = "ko")]
    Korean,
    #[serde(rename = "sv")]
    Swedish,
    #[serde(rename = "ar")]
    Arabic,
    #[serde(rename = "he")]
    Hebrew,
    #[serde(rename = "hu")]
    Hungarian,
    #[serde(rename = "tr")]
    Turkish,
    #[serde(rename = "ka")]
    Georgian,
    #[serde(rename = "bs")]
    Bosnian,
    #[serde(rename = "vi")]
    Vietnamese,
    #[serde(rename = "ta")]
    Tamil,
    #[serde(rename = "nl")]
    Dutch,
    #[serde(rename = "pt-PT")]
    Portuguese,
    #[serde(rename = "fi")]
    Finnish,
    #[serde(rename = "bn")]
    Bangla,
#[serde(rename = "nb")]
    Norwegian,
#[serde(rename = "th")]
    Thai,
}
impl Preference {
    pub const ALL: [Self; 30] = [
        Self::Auto,
        Self::English,
        Self::Greek,
        Self::Ukrainian,
        Self::Polish,
        Self::BrazilianPortuguese,
        Self::German,
        Self::Spanish,
        Self::Czech,
        Self::Slovak,
        Self::Russian,
        Self::French,
        Self::Chinese,
        Self::TraditionalChinese,
        Self::Italian,
        Self::Korean,
        Self::Swedish,
        Self::Arabic,
        Self::Hebrew,
        Self::Hungarian,
        Self::Turkish,
        Self::Georgian,
        Self::Bosnian,
        Self::Vietnamese,
        Self::Tamil,
        Self::Dutch,
        Self::Portuguese,
        Self::Finnish,
        Self::Bangla,
Self::Norwegian,
Self::Thai,
    ];

    /// Every preference in the order the Interface Language dialog lists them: Auto, then English
    /// (the source language), then the rest by the language's own name with accents folded, so
    /// Čeština sits under C and Magyar under M. Names in other scripts follow the Latin ones in
    /// code point order: Greek, Cyrillic, Hebrew, Arabic, Bangla, Tamil, Thai, Georgian, then the CJK languages.
    /// The order follows the registry's native name even where the dialog shows an English label
    /// instead (Korean without a Hangul face), so the list does not reorder when a font appears.
    pub fn for_picker() -> Vec<Self> {
        let mut rest: Vec<Self> = Self::ALL.into_iter().filter(|p| !matches!(p, Self::Auto | Self::English)).collect();
        rest.sort_by_cached_key(|p| name_sort_key(p.native_name()));
        [Self::Auto, Self::English].into_iter().chain(rest).collect()
    }

    /// The language's own name from the registry, whatever the dialog currently shows for it.
    fn native_name(self) -> &'static str {
        LANGUAGES.iter().find(|l| l.code.eq_ignore_ascii_case(self.code())).map_or_else(|| self.name(), |l| l.name)
    }

    /// The codes a preference can be given as, for messages ("auto, en or uk").
    pub fn codes() -> String {
        let codes: Vec<&str> = Self::ALL.iter().map(|p| p.code()).collect();
        match codes.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            _ => codes.join(""),
        }
    }

    /// The BCP 47 code saved in the preferences and matched by `locale_language`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::Greek => "el",
            Self::Ukrainian => "uk",
            Self::Polish => "pl",
            Self::BrazilianPortuguese => "pt-BR",
            Self::German => "de",
            Self::Spanish => "es",
            Self::Czech => "cs",
            Self::Slovak => "sk",
            Self::Russian => "ru",
            Self::French => "fr",
            Self::Chinese => "zh",
            Self::TraditionalChinese => "zh-TW",
            Self::Italian => "it",
            Self::Korean => "ko",
            Self::Swedish => "sv",
            Self::Arabic => "ar",
            Self::Hebrew => "he",
            Self::Hungarian => "hu",
            Self::Turkish => "tr",
            Self::Georgian => "ka",
            Self::Bosnian => "bs",
            Self::Vietnamese => "vi",
            Self::Tamil => "ta",
            Self::Dutch => "nl",
            Self::Portuguese => "pt-PT",
            Self::Finnish => "fi",
            Self::Bangla => "bn",
Self::Norwegian => "nb",
Self::Thai => "th",
        }
    }

    /// Picker label for Hebrew given whether a Hebrew UI font is available.
    pub(crate) fn hebrew_picker_name(can_show: bool) -> &'static str {
        if can_show { "עברית" } else { "Hebrew" }
    }

    /// The language's name in itself, shown in the Interface Language picker.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => t("Auto (system language)"),
            Self::English => "English",
            Self::Greek => "Ελληνικά",
            Self::Ukrainian => "Українська",
            Self::Polish => "Polski",
            Self::BrazilianPortuguese => "Português (Brasil)",
            Self::German => "Deutsch",
            Self::Spanish => "Español",
            Self::Czech => "Čeština",
            Self::Slovak => "Slovenčina",
            Self::Russian => "Русский",
            Self::French => "Français",
            Self::Chinese if crate::theme::can_show("zh") => "简体中文",
            Self::Chinese => "Chinese",
            Self::TraditionalChinese if crate::theme::can_show("zh-TW") => "繁體中文",
            Self::TraditionalChinese => "Traditional Chinese",
            Self::Italian => "Italiano",
            Self::Korean => {
                if crate::theme::shows_hangul(CURRENT.with(Cell::get)) {
                    "한국어"
                } else {
                    "Korean"
                }
            }
            Self::Swedish => "Svenska",
            Self::Arabic if crate::theme::can_show("ar") => "العربية",
            Self::Arabic => "Arabic",
            Self::Hebrew => Self::hebrew_picker_name(crate::theme::can_show("he")),
            Self::Hungarian => "Magyar",
            Self::Turkish => "Türkçe",
            // Georgian letters come from the craft-fonts Georgian face; a build without it shows
            // the English name (as Korean does) and keeps the interface in English.
            Self::Georgian => {
                if crate::theme::can_show("ka") {
                    "ქართული"
                } else {
                    "Georgian"
                }
            }
            Self::Bosnian => "Bosanski",
            // Its letters need a font egui doesn't bundle ([`crate::theme::vietnamese_font`]).
            Self::Vietnamese => {
                if crate::theme::shows_vietnamese(CURRENT.with(Cell::get)) {
                    "Tiếng Việt"
                } else {
                    "Vietnamese"
                }
            }
            // Its letters need a Tamil font, loaded only in the Tamil interface
            // ([`crate::theme::shows_tamil`]); elsewhere the picker reads the English name.
            Self::Tamil => {
                if crate::theme::shows_tamil(CURRENT.with(Cell::get)) {
                    "தமிழ்"
                } else {
                    "Tamil"
                }
            }
            Self::Dutch => "Nederlands",
            Self::Portuguese => "Português (Portugal)",
            Self::Finnish => "Suomi",
            // Its letters need a Bangla font, loaded only in the Bangla interface, as for Tamil.
            Self::Bangla => {
                if crate::theme::shows_bangla(CURRENT.with(Cell::get)) {
                    "বাংলা"
                } else {
                    "Bangla"
                }
            }
Self::Norwegian => "Norsk",
// Its letters need a Thai font, loaded only in the Thai interface, as for Tamil.
            Self::Thai => {
                if crate::theme::shows_thai(CURRENT.with(Cell::get)) {
                    "ไทย"
                } else {
                    "Thai"
                }
            }
        }
    }

    /// The preference a saved code names; `None` for an unknown or obsolete code.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.code() == code)
    }

    /// An invalid or obsolete saved choice follows the system language.
    pub fn restore(saved: Option<&str>) -> Self {
        saved.and_then(Self::parse).unwrap_or_default()
    }

    /// The catalog code to draw in: the chosen language, or the first supported system locale for Auto.
    pub fn resolve(self, locales: &[String]) -> &'static str {
        match self {
            Self::English => "en",
            Self::Greek => "el",
            Self::Ukrainian => "uk",
            Self::Polish => "pl",
            Self::BrazilianPortuguese => "pt-BR",
            Self::German => "de",
            Self::Spanish => "es",
            Self::Czech => "cs",
            Self::Slovak => "sk",
            Self::Russian => "ru",
            Self::French => "fr",
            Self::Chinese => "zh",
            Self::TraditionalChinese => "zh-TW",
            Self::Italian => "it",
            Self::Korean => "ko",
            Self::Swedish => "sv",
            Self::Arabic => "ar",
            Self::Hebrew => "he",
            Self::Hungarian => "hu",
            Self::Turkish => "tr",
            Self::Georgian => "ka",
            Self::Bosnian => "bs",
            Self::Vietnamese => "vi",
            Self::Tamil => "ta",
            Self::Dutch => "nl",
            Self::Portuguese => "pt-PT",
            Self::Auto => locales.iter().find_map(|s| resolve_locale(s, language_is_available)).unwrap_or("en"),
            Self::Finnish => "fi",
            Self::Bangla => "bn",
Self::Norwegian => "nb",
Self::Thai => "th",
        }
    }
}

pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub source: &'static str,
    /// Index of the `@plural` form for an integer count.
    pub plural: fn(u64) -> usize,
    /// Number of `|`-separated forms every `@plural` row must carry.
    pub plural_forms: usize,
    catalog: OnceLock<Catalog<'static>>,
}

pub static LANGUAGES: [Language; 29] = [
    Language { code: "en", name: "English", source: "", plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    Language { code: "pl", name: "Polski", source: include_str!("i18n/pl.tsv"), plural: plural_pl, plural_forms: 3, catalog: OnceLock::new() },
    // Greek: one for exactly 1; other for zero and all other integer counts.
    Language {
        code: "el", name: "Ελληνικά", source: include_str!("i18n/el.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new()
    },
    Language {
        code: "uk", name: "Українська", source: include_str!("i18n/uk.tsv"), plural: plural_uk, plural_forms: 3, catalog: OnceLock::new()
    },
    Language {
        code: "pt-BR",
        name: "Português (Brasil)",
        source: include_str!("i18n/pt_br.tsv"),
        plural: plural_pt,
        plural_forms: 2,
        catalog: OnceLock::new(),
    },
    // German plurals follow the English rule: one (1), other.
    Language { code: "de", name: "Deutsch", source: include_str!("i18n/de.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // Spanish integer plurals follow the English rule too.
    Language { code: "es", name: "Español", source: include_str!("i18n/es.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    Language { code: "cs", name: "Čeština", source: include_str!("i18n/cs.tsv"), plural: plural_cs, plural_forms: 3, catalog: OnceLock::new() },
    Language { code: "sk", name: "Slovenčina", source: include_str!("i18n/sk.tsv"), plural: plural_cs, plural_forms: 3, catalog: OnceLock::new() },
    // Russian integer plurals follow the Ukrainian rule: one (1, 21), few (2–4), many.
    Language {
        code: "ru", name: "Русский", source: include_str!("i18n/ru.tsv"), plural: plural_uk, plural_forms: 3, catalog: OnceLock::new()
    },
    // French integer plurals (CLDR `fr`): one (0, 1), other, the Portuguese rule.
    Language { code: "fr", name: "Français", source: include_str!("i18n/fr.tsv"), plural: plural_pt, plural_forms: 2, catalog: OnceLock::new() },
    // Chinese has no grammatical plural: both `@plural` forms read the same. Its glyphs come from
    // an installed CJK font (`theme::cjk_face_for`); without one the interface stays English.
    Language { code: "zh", name: "简体中文", source: include_str!("i18n/zh.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // Traditional Chinese has no grammatical plural: both `@plural` forms read the same. Its
    // glyphs come from an installed CJK font (`theme::cjk_face_for`, which prefers the
    // Traditional faces); without one the interface stays English.
    Language {
        code: "zh-TW",
        name: "繁體中文",
        source: include_str!("i18n/zh_tw.tsv"),
        plural: plural_en,
        plural_forms: 2,
        catalog: OnceLock::new(),
    },
    // Italian integer plurals (CLDR `it`) follow the English rule: one (1), other.
    Language { code: "it", name: "Italiano", source: include_str!("i18n/it.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // Korean has one integer plural form and needs a Hangul-capable interface font.
    Language { code: "ko", name: "한국어", source: include_str!("i18n/ko.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new() },
    // Swedish plurals follow the English rule: one (1), other.
    Language { code: "sv", name: "Svenska", source: include_str!("i18n/sv.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // العربية (Arabic) is right-to-left; an installed Arabic font (`theme::arabic_font`)
    // covers its glyphs, and the shell keeps egui's left-to-right run order. Six plural
    // forms: zero, one, two, few, many, other.
    Language {
        code: "ar", name: "العربية", source: include_str!("i18n/ar.tsv"), plural: plural_arabic, plural_forms: 6, catalog: OnceLock::new()
    },
    // עברית (Hebrew) is right-to-left; an installed Hebrew font (`theme::hebrew_font`) or
    // embedded `Hebr` face covers its glyphs, and the shell keeps egui's left-to-right run order.
    // Three integer plural forms: one (1), two (2), other (0, 3+).
    Language { code: "he", name: "עברית", source: include_str!("i18n/he.tsv"), plural: plural_he, plural_forms: 3, catalog: OnceLock::new() },
    // Hungarian uses the singular after a numeral, so one form covers every count (the Korean rule).
    Language { code: "hu", name: "Magyar", source: include_str!("i18n/hu.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new() },
    // Turkish keeps a noun singular after a number ("3 commit"), so like Korean it has one form.
    Language { code: "tr", name: "Türkçe", source: include_str!("i18n/tr.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new() },
    // Georgian keeps a noun singular after a numeral ("5 კომიტი"), so one form, the Korean rule.
    // Its letters come from the craft-fonts `Geor` face (`theme::can_show`).
    Language {
        code: "ka", name: "ქართული", source: include_str!("i18n/ka.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new()
    },
    // Bosnian (Latin script, Ijekavian): one (1, 21), few (2–4, 22–24, not 12–14), other — the
    // Ukrainian rule for integer counts.
    Language { code: "bs", name: "Bosanski", source: include_str!("i18n/bs.tsv"), plural: plural_uk, plural_forms: 3, catalog: OnceLock::new() },
    // Vietnamese doesn't inflect a noun for number ("3 commit"), so like Korean it has one form.
    Language {
        code: "vi", name: "Tiếng Việt", source: include_str!("i18n/vi.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new()
    },
    // தமிழ் (Tamil) plurals follow the English rule: one (1), other. Its letters come from an
    // installed Tamil font or the craft-fonts `Taml` face (`theme::can_show`).
    Language {
        code: "ta", name: "தமிழ்", source: include_str!("i18n/ta.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new()
    },
    // বাংলা (Bangla) keeps a noun unchanged after a counted number ("৩টি কমিট"), so like Korean it
    // has one form. Its letters come from an installed Bangla font or the craft-fonts `Beng` face
    // (`theme::can_show`).
    Language {
        code: "bn", name: "বাংলা", source: include_str!("i18n/bn.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new()
    },
    // ไทย (Thai) has no grammatical plural, so one form covers every count, as for Korean. Its
    // letters come from an installed Thai font or the craft-fonts `Thai` face (`theme::can_show`).
    Language { code: "th", name: "ไทย", source: include_str!("i18n/th.tsv"), plural: plural_ko, plural_forms: 1, catalog: OnceLock::new() },
    // Dutch integer plurals follow the English rule: one (1), other.
    // Catalog lives in storytold/craft-i18n (`locales/nl/cadcraft.tsv`); falls back to English until cutover.
    Language { code: "nl", name: "Nederlands", source: "", plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // European Portuguese integer plurals (CLDR `pt-PT`): one (1), other.
    // Catalog lives in storytold/craft-i18n (`locales/pt-pt/cadcraft.tsv`); falls back to English until cutover.
    Language { code: "pt-PT", name: "Português (Portugal)", source: "", plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // Finnish plurals follow the English rule: one (1), other (partitive singular after the number).
    Language { code: "fi", name: "Suomi", source: include_str!("i18n/fi.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
    // Norwegian Bokmål plurals follow the English rule: one (1), other.
    Language { code: "nb", name: "Norsk", source: include_str!("i18n/nb.tsv"), plural: plural_en, plural_forms: 2, catalog: OnceLock::new() },
];

/// BCP 47 and POSIX locale tags, including `uk-UA`, `uk_UA.UTF-8`, `pt_BR.UTF-8`, `pt-PT`
/// and `pt-Latn-PT`. An exact `<language>-<region>` catalog (e.g. `pt-PT`) wins over the
/// primary-language fallback (`pt-BR`). Region matching is restricted to the language portion
/// before any BCP 47 extension or private-use singleton (`x`, `u`, `t`, …) per RFC 5646 §2.1.
/// `no`, `nb` and `nn` all select `nb`, since Windows, macOS and browsers report Bokmål
/// as `nb` while POSIX locales use `no` or `nn`.
pub fn locale_language(tag: &str) -> Option<&'static str> {
    resolve_locale(tag, |_| true)
}

/// Whether `Auto` may select `language`: English itself, or a registered language whose catalog
/// is loaded in this build. Locales registered ahead of `craft-i18n` cutover (`source: ""`) stay
/// selectable explicitly while `Auto` keeps existing translated fallbacks (e.g. `nl-NL, de-DE` →
/// `de`, `pt-PT` → `pt-BR`).
fn language_is_available(language: &Language) -> bool {
    language.code == "en" || !language.source.is_empty()
}

fn resolve_locale(tag: &str, eligible: impl Fn(&Language) -> bool) -> Option<&'static str> {
    let base = tag.trim().split(['.', '@']).next()?;
    let mut parts = base.split(['-', '_']);
    let primary = parts.next()?;
    // Legacy tag for Hebrew.
    let primary = if primary.eq_ignore_ascii_case("iw") { "he" } else { primary };
    if primary.eq_ignore_ascii_case("zh") {
        let mut script = None;
        let mut region = None;
        for subtag in parts {
            if subtag.len() == 1 {
                break;
            }
            if subtag.len() == 4 && subtag.bytes().all(|b| b.is_ascii_alphabetic()) {
                script = Some(subtag);
            } else if (subtag.len() == 2 && subtag.bytes().all(|b| b.is_ascii_alphabetic()))
                || (subtag.len() == 3 && subtag.bytes().all(|b| b.is_ascii_digit()))
            {
                region = Some(subtag);
                break;
            }
        }
        let target = if script.is_some_and(|s| s.eq_ignore_ascii_case("hans")) {
            "zh"
        } else if script.is_some_and(|s| s.eq_ignore_ascii_case("hant"))
            || region.is_some_and(|r| r.eq_ignore_ascii_case("tw") || r.eq_ignore_ascii_case("hk") || r.eq_ignore_ascii_case("mo"))
        {
            "zh-TW"
        } else {
            "zh"
        };
        if let Some(exact) = LANGUAGES.iter().filter(|l| eligible(l)).find(|l| l.code == target) {
            return Some(exact.code);
        }
        return LANGUAGES.iter().filter(|l| eligible(l)).find(|l| l.code == "zh").map(|l| l.code);
    }
    // Norwegian is reported as `nb` by Windows, macOS and browsers, but as `no` (or `nn`
    // for Nynorsk) by POSIX locales; all three select the same catalog.
    let primary = if ["no", "nn"].iter().any(|p| p.eq_ignore_ascii_case(primary)) { "nb" } else { primary };
    if let Some(reg) = bcp47_region(parts)
        && let Some(exact) = LANGUAGES
            .iter()
            .filter(|l| eligible(l))
            .find(|l| l.code.split_once('-').is_some_and(|(p, r)| p.eq_ignore_ascii_case(primary) && r.eq_ignore_ascii_case(reg)))
    {
        return Some(exact.code);
    }
    LANGUAGES.iter().filter(|l| eligible(l)).find(|l| l.code.split('-').next().is_some_and(|p| p.eq_ignore_ascii_case(primary))).map(|l| l.code)
}

/// Extract the BCP 47 region subtag (2 ASCII letters or 3 ASCII digits) from subtags following the
/// primary language, skipping optional extlang (3 ASCII letters, up to 3) and script (4 ASCII
/// letters) subtags, and stopping before variants or extension/private-use singletons (`len == 1`).
fn bcp47_region<'a>(subtags: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut extlangs = 0usize;
    let mut saw_script = false;
    for subtag in subtags {
        if subtag.len() == 1 {
            return None;
        }
        if !saw_script && extlangs < 3 && subtag.len() == 3 && subtag.bytes().all(|b| b.is_ascii_alphabetic()) {
            extlangs += 1;
            continue;
        }
        if !saw_script && subtag.len() == 4 && subtag.bytes().all(|b| b.is_ascii_alphabetic()) {
            saw_script = true;
            continue;
        }
        let is_region = (subtag.len() == 2 && subtag.bytes().all(|b| b.is_ascii_alphabetic()))
            || (subtag.len() == 3 && subtag.bytes().all(|b| b.is_ascii_digit()));
        return is_region.then_some(subtag);
    }
    None
}

thread_local! {
    // Scoped to a single app's render. Headless calls and parallel tests default to English.
    static CURRENT: Cell<&'static str> = const { Cell::new("en") };
    #[cfg(test)]
    static TEST_OVERRIDE: Cell<Option<(&'static str, &'static str, &'static str)>> = const { Cell::new(None) };
}

/// Scopes one test-only `(language, source) -> translated` entry on the current thread so a test
/// can verify that a UI string goes through `tl!` / `i18n::t` without adding non-English rows to
/// shipped catalogs.
#[cfg(test)]
pub(crate) fn with_test_translation<R>(language: &'static str, source: &'static str, translated: &'static str, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<(&'static str, &'static str, &'static str)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_OVERRIDE.set(self.0);
        }
    }
    let _restore = Restore(TEST_OVERRIDE.replace(Some((language, source, translated))));
    run()
}

/// The active UI language code for the current render pass (used to key translated list caches).
pub(crate) fn current_language() -> &'static str {
    CURRENT.with(Cell::get)
}

/// Draws with `language` and restores the previous one even when the closure unwinds.
pub fn with_language<R>(language: &'static str, draw: impl FnOnce() -> R) -> R {
    struct Restore(&'static str);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let _restore = Restore(CURRENT.replace(language));
    draw()
}

type Catalog<'a> = HashMap<(&'a str, &'a str), &'a str>;

/// Malformed rows are ignored at runtime and diagnosed by the catalog tests.
fn parse(source: &str) -> (Catalog<'_>, Vec<String>) {
    let mut entries = HashMap::new();
    let mut errors = Vec::new();
    for (i, line) in source.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let columns: Vec<_> = line.split('\t').collect();
        match columns.as_slice() {
            [context, key, value] if !key.is_empty() && !value.is_empty() => {
                if entries.insert((*context, *key), *value).is_some() {
                    errors.push(format!("line {}: duplicate key {key}", i + 1));
                }
            }
            _ => errors.push(format!("line {}: expected context, source, translation", i + 1)),
        }
    }
    (entries, errors)
}

fn merge_ordinary_zh<'a>(catalog: &mut Catalog<'a>, supplemental: &'a str) {
    for ((context, key), value) in parse(supplemental).0 {
        if context.is_empty() {
            catalog.entry((context, key)).or_insert(value);
        }
    }
}

/// The parsed catalog for `language`, or `None` for English and for a language with no rows.
fn catalog(language: &str) -> Option<&'static Catalog<'static>> {
    LANGUAGES.iter().find(|l| l.code == language && !l.source.is_empty()).map(|l| {
        l.catalog.get_or_init(|| {
            let mut entries = parse(l.source).0;
            if l.code == "zh" {
                merge_ordinary_zh(&mut entries, include_str!("i18n/zh_shared.tsv"));
            }
            entries
        })
    })
}

/// The translation of `source` in `language`, or `source` itself when the catalog lacks it.
pub fn tr<'a>(language: &str, source: &'a str) -> &'a str {
    #[cfg(test)]
    if let Some((lang, key, value)) = TEST_OVERRIDE.get()
        && lang == language
        && key == source
    {
        return value;
    }
    catalog(language).and_then(|c| c.get(&("", source))).copied().unwrap_or(source)
}

/// [`tr`] in the language the interface is drawn in.
pub fn t(source: &str) -> &str {
    CURRENT.with(|l| tr(l.get(), source))
}

/// Menu headings can differ from command or object labels (e.g. Czech Kótování / Kóta).
/// Catalogs without a `menu` entry retain their ordinary translation.
pub fn tr_menu<'a>(language: &str, source: &'a str) -> &'a str {
    catalog(language).and_then(|c| c.get(&("menu", source))).copied().unwrap_or_else(|| tr(language, source))
}

/// [`tr_menu`] in the language the interface is drawn in.
pub fn menu(source: &str) -> &str {
    CURRENT.with(|l| tr_menu(l.get(), source))
}

/// Justification names can differ from the same words elsewhere (German "Zentriert" for the
/// Center justification, "Zentrum" for the Center object snap). Catalogs without a `justify`
/// entry retain their ordinary translation.
pub fn tr_justify<'a>(language: &str, source: &'a str) -> &'a str {
    catalog(language).and_then(|c| c.get(&("justify", source))).copied().unwrap_or_else(|| tr(language, source))
}

pub fn justify(source: &str) -> &str {
    CURRENT.with(|l| tr_justify(l.get(), source))
}

/// Named placeholders allow translations to reorder values. Inserted values are never looked up
/// or substituted again, so a user's name containing `{n}` is preserved verbatim.
pub fn format(source: &str, values: &[(&str, String)]) -> String {
    let text = t(source);
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('{') {
        result.push_str(before);
        let Some((key, after)) = tail.split_once('}') else {
            result.push('{');
            rest = tail;
            break;
        };
        if let Some((_, value)) = values.iter().find(|(name, _)| *name == key) {
            result.push_str(value);
        } else {
            result.push('{');
            result.push_str(key);
            result.push('}');
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

/// Polish plurals: one (1), few (2–4, 22–24), many (0, 5–21, 25–31).
pub fn plural_pl(n: u64) -> usize {
    if n == 1 {
        0
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        1
    } else {
        2
    }
}

/// Ukrainian integer plurals: one (1, 21), few (2–4, 22–24), many (0, 5–20, 25…).
pub fn plural_uk(n: u64) -> usize {
    match (n % 10, n % 100) {
        (1, 11) | (2..=4, 12..=14) => 2,
        (1, _) => 0,
        (2..=4, _) => 1,
        _ => 2,
    }
}

/// Portuguese integer plurals (CLDR `pt`): one (0, 1), other (2 and up).
pub fn plural_pt(n: u64) -> usize {
    usize::from(n > 1)
}

/// Languages that keep one count form for every integer: Korean, Hungarian, Turkish,
/// Georgian and Vietnamese.
fn plural_ko(_n: u64) -> usize {
    0
}

/// Arabic integer plurals (CLDR `ar`): zero (0), one (1), two (2), few (3–10, 103–110),
/// many (11–99) — the same rule pdfcraft uses, so the sibling apps agree.
pub fn plural_arabic(n: u64) -> usize {
    match (n, n % 100) {
        (0, _) => 0,
        (1, _) => 1,
        (2, _) => 2,
        (_, 3..=10) => 3,
        (_, 11..=99) => 4,
        _ => 5,
    }
}

/// English integer plurals: one for exactly 1, other for every other count.
fn plural_en(n: u64) -> usize {
    usize::from(n != 1)
}

/// Czech and Slovak integer plurals: one (1), few (2–4), other (0 and 5 or more).
pub fn plural_cs(n: u64) -> usize {
    match n {
        1 => 0,
        2..=4 => 1,
        _ => 2,
    }
}

/// Hebrew integer plurals: one (1), two (2), other (0 and 3 or more).
pub fn plural_he(n: u64) -> usize {
    match n {
        1 => 0,
        2 => 1,
        _ => 2,
    }
}

/// A count phrased by the catalog's `@plural` row, with `{n}` filled in.
pub fn count(n: u64, one: &str, other: &str) -> String {
    let language = CURRENT.get();
    let source = catalog(language).and_then(|c| c.get(&("@plural", one))).copied();
    let plural = LANGUAGES.iter().find(|l| l.code == language).map_or(plural_en as fn(u64) -> usize, |l| l.plural);
    let form = source.and_then(|s| s.split('|').nth(plural(n))).unwrap_or(if n == 1 { one } else { other });
    format(form, &[("n", n.to_string())])
}

#[macro_export]
macro_rules! tl {
    ($source:literal) => {
        $crate::i18n::t($source)
    };
}

#[macro_export]
macro_rules! tf {
    ($source:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::format($source, &[$((stringify!($name), ($value).to_string())),*])
    };
}

#[cfg(test)]
mod tests;

/// The picker order key: `name` lowercased with the Latin accents that occur in language
/// names folded away, so Čeština sorts under C. Other scripts are left as they are.
fn name_sort_key(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è'..='ë' | 'ē' | 'ě' | 'ę' | 'ế' | 'ệ' => 'e',
            'ì'..='ï' | 'ī' => 'i',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ő' => 'o',
            'ś' | 'š' => 's',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod picker_order_tests {
    use super::*;

    #[test]
    fn picker_lists_auto_and_english_first_then_names_alphabetically() {
        let order = Preference::for_picker();
        assert_eq!(&order[..2], &[Preference::Auto, Preference::English]);
        assert_eq!(order.len(), Preference::ALL.len());
        let keys: Vec<String> = order[2..].iter().map(|p| name_sort_key(p.native_name())).collect();
        assert!(keys.windows(2).all(|w| w[0] <= w[1]), "{keys:?}");
        let pos = |p: Preference| order.iter().position(|q| *q == p).unwrap_or(usize::MAX);
        assert!(pos(Preference::Czech) < pos(Preference::German), "Čeština sorts under C");
        assert!(pos(Preference::Italian) < pos(Preference::Hungarian), "Magyar sorts under M");
        assert!(pos(Preference::Turkish) < pos(Preference::Greek), "Latin names come before Greek");
        assert!(pos(Preference::Bosnian) < pos(Preference::Czech), "Bosanski sorts under B");
        assert!(pos(Preference::Swedish) < pos(Preference::Vietnamese), "Tiếng Việt sorts under T");
        assert!(pos(Preference::Vietnamese) < pos(Preference::Turkish), "Tiếng comes before Türkçe");
        assert!(pos(Preference::Arabic) < pos(Preference::Tamil) && pos(Preference::Tamil) < pos(Preference::Georgian), "தமிழ் sorts by code point");
        assert!(pos(Preference::Arabic) < pos(Preference::Bangla) && pos(Preference::Bangla) < pos(Preference::Tamil), "বাংলা sorts by code point");
        assert!(pos(Preference::Tamil) < pos(Preference::Thai) && pos(Preference::Thai) < pos(Preference::Georgian), "ไทย sorts by code point");
        assert_eq!(name_sort_key("Türkçe"), "turkce");
    }
}
