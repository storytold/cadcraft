# Interface languages

Choose **Edit → Interface Language** and select **Auto (system language)**, **English**,
**Українська**, **Português (Brasil)**, **Deutsch**, **Español**, **Čeština** (Czech), **Slovenčina** (Slovak), **Русский**, **Français**, **简体中文**, **繁體中文**, **Italiano**, **한국어** (Korean), **日本語** (Japanese), **Svenska** (Swedish), **العربية** (Arabic), **עברית** (Hebrew), **Magyar** (Hungarian), **Türkçe** (Turkish), **Ελληνικά** (Greek), **Bosanski** (Bosnian), **ქართული** (Georgian), **Tiếng Việt** (Vietnamese), **தமிழ்** (Tamil), **Nederlands** (Dutch), **Português (Portugal)** (European Portuguese), **Suomi** (Finnish), or **বাংলা** (Bangla).
The interface updates without restarting, including the native macOS menus.
The choice is saved with the other interface preferences (`cadcraft.prefs`, beside the theme):
eframe storage on the desktop, browser local storage on the web. Installations without a saved
choice use Auto.

Auto uses the first supported language in the operating system's preferred locales, or the
browser's `navigator.languages` on the web. BCP 47 and POSIX tags match an exact `<language>-<region>` catalog first (e.g. `pt-PT`) and otherwise select their primary language:
`uk-UA` → `uk`, `de_AT.UTF-8` → `de`, `es-MX` → `es`, `pt_BR.UTF-8` → `pt-BR`,
`cs-CZ` and `cs_CZ.UTF-8` → `cs`, `sk-SK` and `sk_SK.UTF-8` → `sk`, `it-IT` and `it_CH.UTF-8` → `it`, `ko-KR` and `ko_KR.UTF-8` → `ko`, `ja-JP` and `ja_JP.UTF-8` → `ja`,
`sv-SE`, `sv-FI` and `sv_SE.UTF-8` → `sv`, `he-IL` and `iw-IL` → `he`, `hu-HU` and `hu_HU.UTF-8` → `hu`, `tr-TR` and `tr_TR.UTF-8` → `tr`, `ka-GE` and `ka_GE.UTF-8` → `ka`, `ta-IN`, `ta-LK` and `ta_IN.UTF-8` → `ta`, `bn-BD`, `bn-IN` and `bn_BD.UTF-8` → `bn`, `fi-FI` and `fi_FI.UTF-8` → `fi`, `zh-Hant`, `zh-TW`, `zh-HK` and `zh-MO` → `zh-TW`, while `zh-Hans`, `zh-CN` and bare `zh` → `zh`, `nl-NL`, `nl-BE` and `nl_NL.UTF-8` → `nl`, `pt-PT`, `pt_PT.UTF-8` and `pt-Latn-PT` → `pt-PT` (extension/private-use tags like `pt-x-pt` fall back to `pt-BR`). Until CADCraft embeds the `nl` and `pt-PT` catalogs from `storytold/craft-i18n`, `Auto` skips empty catalogs so existing translated fallbacks stay intact (`nl-NL, de-DE` → `de`; `pt-PT` → `pt-BR`), while explicitly selecting `nl` or `pt-PT` saves the preference and displays English.
Set `CADCRAFT_LOCALE=cs-CZ` to override the desktop's locale for a launch.
An explicit saved language choice takes precedence over that override.

Automation can select the language through the existing control channel:

```json
{"id":1,"method":"engine.execute","params":{"command":"ui.language","params":{"lang":"cs"}}}
```

The `ui.set` method also accepts `{"interfaceLanguage":"cs"}`. Supported values are `auto`,
`en`, `uk`, `pt-BR`, `de`, `es`, `cs`, `sk`, `ru`, `fr`, `zh`, `zh-TW`, `it`, `ko`, `ja`, `sv`, `ar`, `he`, `hu`, `tr`, `bs`, `el`, `ka`, `vi`, `ta`, `nl`, `pt-PT`, `fi`, and `bn`; invalid values are rejected without changing the current
selection. Resetting palettes keeps the language choice.

## Translation coverage

The catalogs cover command and menu labels, tool groups and tooltips, the Start page,
file and model-space tabs, status controls, object snaps, drafting prompts, property labels,
dialogs, and the About window's controls. The command reference can be searched by English
command ID, English label, or translated label. A missing entry falls back to English and
never fails a build; `cargo xtask i18n` (a step of `cargo xtask ci`) lists each language's.

Czech has 1,672 catalog rows (counted 2026-11-28), including the Dimension Style Manager,
dimension and text properties, unit formats and arrowheads, and 19 later strings for the Array
dialog, the update and right-click option hints, the unsaved-changes prompt, and Unnamed. Four `menu` entries distinguish menu headings from object/command
labels: **Zobrazení / Pohled**, **Kreslení / Kreslit**, **Kótování / Kóta**, and **Modifikace / Upravit**.
The translation is AI-assisted work by @Losminek, reviewed against Czech desktop and CAD UI
conventions and an independent review pass; it has not yet been proofread by a native speaker.

Japanese has **1,895 rows**: 1,893 ordinary labels and the two single-form count templates. It
covers the union of the existing catalogs (1,503 rows: menus, command labels, tools, object snaps,
marked UI strings, Options, dialogs, tooltips and the drafting prompts the other catalogs carry)
and 392 further strings no other catalog has yet, mostly engine command prompts found by scanning
`Prompt::new` literals ("Enter layer name", "Select a table"). Prompts read "…を指定" for Specify,
"…を入力" for Enter and "…を選択" for Select, and clickable keywords (`Top`, `Zero`, `Bottom`,
`_tan to`, `nX`/`nXP`, bracketed option lists inside a prompt) keep the spelling the engine accepts.
Engine diagnostics and uncatalogued text remain English.
Terminology follows general Japanese desktop-CAD vocabulary rather than any product's wording:
レイヤ (layer), 寸法 (dimension), 拘束 (constraint), スナップ (snap), ハッチ (hatch), 線種
(linetype), 尺度 (scale) and 印刷 (plot). The translation is original, AI-assisted work written
from the English strings; independent native proofreading and platform IME testing remain
follow-up work.
Russian has 2,277 catalog rows (counted 2026-12-08). The original catalog was contributed by
@pechnikov2026-star; this update adds the remaining rows, Linux desktop, AppStream and MIME
strings, and 15 later UI labels (the Array dialog, and the update and right-click option hints).
Five `menu` entries are present, Edit among them for the macOS menu bar. Wording corrections from @JaffarSk24 on #2296 are included,
and @JaffarSk24, a native speaker, has since proofread the added rows. The catalog writes е, not ё.


Korean has **1,235 rows**: 1,229 ordinary labels, four contextual menu headings, and
two single-form count templates. It covers the union of the existing catalogs, including
the Ukrainian reference, the current Czech catalog, Options, prompts, dialogs, and tooltips.
The translations are original, AI-assisted Korean CAD terminology (for example, 도면층,
치수, 모깎기, 모따기, 간격띄우기 and 객체 스냅). Independent native proofreading and
platform-specific layout/IME validation remain follow-up work.

Brazilian Portuguese has 1,447 catalog rows and also covers the reference catalog, every marked UI
literal and the strings the sibling catalogs translate: commands, menus, tool groups and tooltips, object snaps, drafting prompts, dialogs and
Preferences; its gaps are now zero. Its plural rule is `one|other` (0 and 1 are `one`), as CLDR defines
for `pt`, and the catalog's accented letters (`Á Â Í Ó Ú à á â ã ç é ê í ó ô õ ú`) render in the
bundled fonts. The original catalog was contributed by @WladmirJunior; the remaining rows were completed
by @RicSchonfelder with AI assistance. A native-speaker terminology pass by @ffishman (2026-10-19) fixed
mistranslations (Thaw Layer, Snap type, Revolve) and made the CAD vocabulary consistent with Brazilian
usage: *snap* for every snap mode, *viewport*, *grip* and *offset* kept as loanwords (Brazilian university
AutoCAD handouts keep these names in English), *Ligar/Desligar camada*, *Explodir*, *Multilinha*.

Hungarian has **1,326 rows**: 1,320 ordinary labels, four contextual menu headings, and two
single-form count templates. It covers the reference catalog and every marked UI literal,
including Options, prompts, dialogs, and tooltips; only **Méretezés / Méret** (Dimension) differs
between the menu heading and the object label. The interface addresses the user informally, and
a count takes one form because a Hungarian numeral is followed by the singular. The translation
was written from the meaning of CADCraft's English strings; no other product's localization was
used as a source. It has not yet been proofread by an independent native speaker.

Turkish has **2,248 rows** (2,242 ordinary labels, four contextual menu headings —
**Ölçülendirme** for the Dimension menu, **Ölçü** for the object — and two single-form count
templates, since a Turkish noun stays singular after a number, "3 commit"). No marked UI literal
falls back to English. Prompts read "… girin" for Enter and "… belirtin" for Specify, and clickable
keywords (`Top`, `Zero`, `Bottom`, `_tan to`, `nX`/`nXP`) keep the spelling the engine accepts.
The original catalog is AI-assisted work by @ogzhnklvz, written from the English strings
with Turkish desktop-CAD vocabulary (Katman, Tarama, Yuvarlatma, Pah, Öteleme, Nesne Kenetleme,
Görünüm Penceresi); the running app for that original catalog was reviewed by a native speaker, and
line-by-line proofreading is still to do. The 870 additional rows added in #3291 are original,
AI-assisted translations by @HolyZephyros written from CADCraft's English strings (no other catalog
or proprietary localization used as a source) and have not yet been reviewed by a native speaker.
The bundled egui fonts cover `Ç Ğ İ Ö Ş Ü ç ğ ı ö ş ü`.

Finnish has 1,889 catalog rows: the union of the existing catalogs, including the Ukrainian
reference, four contextual menu headings and two count templates. Its plural rule is `one|other`
like English; after any number but 1 Finnish uses the partitive singular (`1 osallistuja`,
`2 osallistujaa`). The menu headings **Muokkaa** (Edit) and **Muuta** (Modify) are kept apart, and
**Mitoitus** heads the Dimension menu while a dimension object is **Mitta**. A Finnish system
locale (`fi-FI`) selects Finnish; `sv-FI` keeps Swedish. The bundled fonts cover `ÄÖÅäöå` and
`ŠšŽž`. The translation is AI-assisted (Claude Code), written from the English strings in
ordinary Finnish CAD vocabulary; it has not yet been proofread line by line.

Traditional Chinese has 2,397 catalog rows: it covers the Ukrainian reference and most of the
other catalogs, with five contextual menu headings and two count templates, plus eight
interface strings that no other catalog had yet. It does not yet cover the full union of the
other catalogs (`Attribute Editor` is one string without a row); text without a row shows in
English. Its plural rule is
`one|other` like English; both forms read the same, since Chinese has no grammatical plural
(`1 次提交`, `5 次提交`). The menu headings read **標註** (Dimension), **繪圖** (Draw),
**編輯** (Edit), **修改** (Modify) and **檢視** (View). A Traditional Chinese system locale
(`zh-TW`, `zh-Hant`, `zh-HK`, `zh-MO`) selects Traditional Chinese, while `zh-Hans`, `zh-CN`
and bare `zh` select Simplified Chinese. The translation is written from the English strings in
Taiwan CAD vocabulary (圖層, 標註, 視埠, 出圖); it has not yet been proofread line by line by
a second native speaker.

Drawing titles, layer/layout/block/style names, parameter names and expressions, text in a
drawing, and command-line input are user data and retain their original spelling. Clickable
command keywords retain their English spelling so the text shown matches the input accepted
by the engine. CLI/MCP/control responses, engine diagnostics and command history remain
English. Uncatalogued text also falls back to English. Number formatting and the operating
system's own file-picker controls follow the existing behavior.

The bundled egui fonts cover Ukrainian (`Ґґ Єє Іі Її`), German (`ÄÖÜ äöü ß`), Czech
(`ÁČĎÉĚÍŇÓŘŠŤÚŮÝŽ áčďéěíňóřšťúůýž`, including typographic quotes `„…“`), and Hungarian
(`ÁÉÍÓÖŐÚÜŰ áéíóöőúüű`, including `„…”`).
The translations add no font assets and work on the web without system fonts.

Korean needs a font that covers **every Hangul character in its catalog** and the language
picker label. Installing the interface fonts loads no CJK or Hangul face up front; the on-demand
loader adds a face for a script the first time a character of it is drawn, in any interface
language. The CJK font (Noto Sans CJK, Microsoft YaHei, PingFang) usually covers Hangul already,
and then nothing more is needed. Otherwise the Korean gate looks for a `Hang`/`Kore` face from the
optional `CRAFT_FONTS_DIR` input, then installed fonts: Malgun Gothic/Gulim on Windows, Apple SD
Gothic Neo/AppleGothic on macOS, and Nanum Gothic or Noto CJK on Linux/FreeBSD. Collection faces
are checked individually, and file reads/face scans are bounded. No system fonts or new font
assets are redistributed.

Japanese needs a font that covers **every kana, kanji and Japanese punctuation mark in its
catalog** and the picker label. A Japanese interface first tries the installed Japanese faces it
already uses for drawing names (`japanese_fonts`: Hiragino on macOS, Yu Gothic/Meiryo/MS Gothic on
Windows, IPA Gothic on Linux/FreeBSD), then the CJK face loaded in every language; when either
covers the catalog the interface switches, otherwise it stays English, the saved `ja` preference
is kept, and the language command says a font is needed. An English interface uses the readable
label **Japanese** wherever kana can't be shown. Web builds cannot read installed fonts: without a
`CRAFT_FONTS_DIR` face carrying `Jpan`, the web interface stays English. No font assets are
redistributed, and platform IME behaviour is not changed here.

Web builds cannot read installed fonts and embed no Korean face (to stay within hosting size
limits), so the web interface stays English when Korean is chosen. Without a font covering the
catalog, the saved `ko` preference is kept but the interface falls back to English; the language
command reports that a font is needed, and the picker uses the readable label **Korean** wherever
Hangul can't be shown. This change does not fix platform IME issues or localize engine output.

The bundled egui fonts have no Georgian letters. Georgian is drawn with the Noto Sans Georgian face
(`Geor`) of the craft-fonts build input, which release builds embed (`craft-fonts-ref` in the
workflows, and `web-craft-fonts` for the web build, whose embedded faces include it). The face loads
in every interface language, so Georgian text (file, layout and layer names, labels) draws. A build
without craft-fonts has no Georgian face.

## Greek (`el`) interface

The Greek translation covers all **1,330** distinct source keys collected from the existing
language catalogs: **1,324** ordinary interface labels, **4** contextual menu headings and
**2** integer-count templates. The interface can be selected as **Ελληνικά** under
Edit → Interface Language, or automatically when the system language is `el-GR` or `el-CY`.
Greek integer plurals distinguish 1 from all other counts.

The terminology follows native Greek CAD vocabulary; specialist terms retain the English
name in parentheses when it helps professionals match a known CAD command (for example,
**Επίπεδο (Layer)**, **Πολυγραμμή (Polyline)** and **Διαγράμμιση (Hatch)**).
Common actions such as Open and Save appear simply in Greek. Existing command identifiers,
drawing content, names of user objects and file formats remain unchanged. The translation is
original AI-assisted work contributed by @Camthalion77 with language review; it is not sourced
from Autodesk localization files. Independent native proofreading and visual checks remain
follow-up work.

## Georgian (`ka`) interface

Georgian has **1,458 rows**: 1,452 ordinary labels, four contextual menu headings (**ზომების
დატანა** for the Dimension menu, **ზომა** for the object; **ხატვა** for Draw) and two single-form
count templates, since a Georgian noun stays singular after a numeral ("5 კომიტი"). It covers the
union of the existing catalogs, and no marked UI literal falls back to English. Commands are verbal
nouns (**შენახვა**, **შემობრუნება**); prompts read "მიუთითეთ …" for Specify, "შეიყვანეთ …" for
Enter and "მონიშნეთ …" for Select, and clickable keywords keep the spelling the engine accepts.
Georgian has no letter case, so nothing is capitalised, and Mtavruli (a display style, not upper
case) never appears; a test checks that. The translation is original: written with Claude Code from
the meaning of each English string, with Georgian technical-drawing vocabulary (შრე, დაშტრიხვა,
მომრგვალება, ფასკა, წანაცვლება, ობიექტზე მიბმა, ხედვის არე); terminology and doubtful strings
were decided by a native Georgian speaker (@devius). No other product's localization was consulted.

egui's bundled faces have no Georgian letters, so Georgian is drawn with the craft-fonts Noto Sans
Georgian (`Geor`) face, which loads in every interface language when a build embeds it; the picker
then shows **ქართული**. A build without that face keeps the saved `ka` choice but shows the interface
in English, names the language **Georgian** in the picker, and the language command reports that a
Georgian font is needed.

## Tamil (`ta`) interface

Tamil has **1,507 rows**: 1,505 ordinary labels and two count templates with one and other forms
(**1 கமிட்**, **5 கமிட்கள்**). Menu headings take their ordinary translation, so there are no `menu`
rows, and no marked UI literal falls back to English. 1,289 rows come from the Tamil CADCraft and
shared catalogs in [storytold/craft-i18n](https://github.com/storytold/craft-i18n) (`locales/ta/`),
reviewed there for language and terminology by native speakers; the other 218 (newer strings: the
Hatch and Gradient dialog, dynamic blocks, selection and grip options, command aliases, plot
settings, drawing units and save warnings) are AI-assisted. Native speakers Radhika and Mohan Raj
reviewed the whole Tamil interface in the running app on 2026-11-14. Commands use the
imperative (**சேமி**, **திற**); prompts read "… குறிப்பிடவும்" for Specify, "… உள்ளிடவும்" for
Enter and "… தேர்ந்தெடுக்கவும்" for Select. The vocabulary is ordinary Tamil drafting language:
அடுக்கு (layer), தொகுதி (block), பரிமாணம் (dimension), கோட்டு நிரப்பு (hatch), தளவமைப்பு
(layout), காட்சிப்புலம் (viewport), பிடிப்புள்ளி (grip), வெளிப்புறக் குறிப்பீடு (xref). Command
IDs, keywords the engine accepts and product and format names (DXF, PDF, AutoLISP) keep their
spelling. No other product's localization was consulted.

egui's bundled faces have no Tamil letters. The Tamil interface loads an installed Tamil font whose
first face has every Tamil letter the catalog uses (Nirmala UI or Latha on Windows, Tamil Sangam MN
or Tamil MN on macOS, Noto Sans Tamil, Lohit Tamil or Samyak Tamil on Linux), or the craft-fonts
Noto Sans Tamil (`Taml`) face when a build embeds it; the web build keeps that face among its
embedded ones. egui shapes the text with HarfRust, so vowel signs take their places around the
consonant. Only the Tamil interface installs that Tamil font up front, so the picker shows **தமிழ்**
there and **Tamil** in every other language (other interfaces load a Tamil face on demand only when
Tamil text is drawn). Without a Tamil font the saved `ta` choice is kept, the
interface stays in English, and the language command reports that a Tamil font is needed.

## Bangla (`bn`) interface

Bangla has **2,227 rows**: 2,221 ordinary labels, four contextual `menu` headings and two count
templates with one form (**1টি কমিট**, **5টি কমিট**). It started from the Bangla CADCraft and shared
catalogs in [storytold/craft-i18n](https://github.com/storytold/craft-i18n) (`locales/bn/`); the
wording was then revised throughout and 867 missing rows were written, AI-assisted, with
@sarwar-uddin, a native speaker, choosing the vocabulary and checking it
in the running app on 2026-12-18. It has not been proofread line by line.
No other product's localization was consulted.

The wording is easy, everyday Bangla. Words for tools and commands that people say in English are
written in Bangla letters: লেয়ার (layer), ডাইমেনশন (dimension), ট্রিম (trim), সেভ (save), এডিট
(edit). Everyday words stay Bangla: বৃত্ত (circle), চাপ (arc), কোণ (angle), মুছুন (delete). Prompts
read "… দিন" for Specify, "… লিখুন" for Enter and "… নির্বাচন করুন" for Select. Keywords the engine
accepts, numbers to type, 2D and 3D, and product and format names keep their spelling.

As for Tamil, the Bangla interface loads an installed font whose first face has every Bangla letter
the catalog uses (Nirmala UI or Vrinda on Windows, Kohinoor Bangla, Bangla Sangam MN or Bangla MN on
macOS, Noto Sans Bengali or Lohit Bengali on Linux), or the craft-fonts `Beng` face when a build
embeds it, and the picker shows **বাংলা** there and **Bangla** in every other language. Without such a
font the saved `bn` choice is kept, the interface stays in English, and the language command reports
that a Bangla font is needed. The web build embeds no Bangla face, so there the command points to the
desktop app instead.

## Hebrew (`he`) interface

Hebrew has **2,333 rows**: **2,325** ordinary labels, **4** contextual `menu` headings (**מידות / מידה** for Dimension, **שינוי / עריכה** for Modify, plus **ציור** for Draw and **תצוגה** for View), and **4** integer-count `@plural` templates using CLDR 3-form Hebrew pluralization (`one|two|other`). It accepts `he`, `he-*`, and legacy `iw` / `iw-*` locale tags. Commands use Hebrew action/construct nouns, instructions use gender-neutral impersonal forms, and command IDs, clickable keywords, technology/product names, and user data stay unchanged. CADCraft keeps its existing left-to-right shell layout (matching Arabic `ar`), while `egui` shapes inline bidirectional Hebrew/numeral/Latin text.

The translations are original, clean-room, AI-assisted work written from the plain meaning of CADCraft's English strings; no other product's localization was consulted. **1,444** rows come from [storytold/craft-i18n#42](https://github.com/storytold/craft-i18n/pull/42) (`locales/he/common.tsv` and `locales/he/cadcraft.tsv`, revision `fdff86e3`, by @hrb9 with additional CADCraft rows by @nocturney with ChatGPT), and **443** additional CADCraft rows were written by @hrb9. Terminology and the running app were reviewed by @hrb9 (a native Hebrew speaker) for those 1,887 rows; independent line-by-line proofreading by a second native speaker remains pending.

A later update adds **446** rows: property palette and Dimension Style labels, dialogs, command-line prompts, two count templates, and the Plot dialog words that are not yet routed through the catalog (open pull request #3115 would route them). They are original, AI-assisted (Claude Code) translations written from CADCraft's English strings, contributed by @EphraimElgrabli. They have not been reviewed by a native speaker or checked in the running app.

egui's bundled faces have no Hebrew letters. Desktop builds search for an installed Hebrew font whose first matching face covers `"עברית"` and every Hebrew letter in `he.tsv` (macOS `SFHebrew.ttf`, `ArialHB.ttc`, `Raanana.ttc`, `Arial.ttf`; Windows `segoeui.ttf`, `tahoma.ttf`, `arial.ttf`, `david.ttf`; Linux/BSD Noto Sans Hebrew, DejaVu Sans, FreeSans), or load a `Hebr` face from the optional `CRAFT_FONTS_DIR` build input when embedded. That validated face loads in every interface language so the language picker shows **עברית**; without a usable Hebrew font, the saved `he` choice is kept, the interface stays in English, the picker shows **Hebrew**, and the language command reports that a Hebrew font is needed.

## Adding translations

The implementation follows the display-time catalog pattern used by
[VectorCraft #205](https://github.com/storytold/vectorcraft/pull/205),
[PdfCraft #106](https://github.com/storytold/pdfcraft/pull/106), and
[FilmCraft #238](https://github.com/storytold/filmcraft/pull/238). Its code is local to CADCraft.

- `crates/ui-egui/src/i18n/*.tsv` are UTF-8 with three tab-separated columns:
  `context`, `English source`, and `translation`. Ordinary labels have an empty context.
  Optional `menu` entries translate menu headings via `i18n::menu` / `i18n::tr_menu`;
  without one, the ordinary translation is used.
- `@plural` entries hold the language's forms for integer counts: Ukrainian `one|few|many`,
  German and Spanish `one|other`, Brazilian Portuguese `one|other` (0 and 1 are `one`),
  Czech `one|few|other` (1; 2–4; everything else, including 0, 11, 21 and 22).
  Korean, Hungarian, Turkish and Japanese have one form (`other`) for all integer counts.
  The API takes `u64`, so fractional counts are not accepted.
- Register a new catalog in `i18n::LANGUAGES`, add its preference variant and code/name,
  and set its integer plural rule and form count on the `Language` row.
- Use `crate::tl!("English label")` for a literal, `i18n::t(label)` for a known dynamic UI
  label, and `crate::tf!("Version {version}", version = value)` for named placeholders.
  Translate only at the display boundary; never look up arbitrary user names or identifiers.
- Windows retain explicit IDs based on their English source, and tool groups retain their
  source names as keys, so switching languages preserves their state.
- Add a translation attribution row in `ATTRIBUTION.md`, update the language lists, and add
  the language's locale tags and plural rule. The rendering, font-glyph and live-switch tests
  run for every catalog; no test checks one language's wording, and adding a command needs
  only its English label.
- Catalogs are embedded and parsed once. Missing or malformed rows cannot crash the app;
  tests reject invalid rows, duplicate keys, changed placeholders, and mismatched ellipses.
- `cargo test -p cadcraft-ui-egui i18n` checks the catalogs, locale resolution, preferences,
  integer plurals, bundled glyphs and actual egui renders with language switching.
  `cargo xtask i18n` prints the strings each language shows in English. `cargo xtask assets` checks asset attribution;
  `cargo xtask ci` runs the workspace quality gates.

Translations are original work under `MIT OR Apache-2.0`, written from the meaning of
CADCraft's English strings. Do not copy proprietary localization resources.
