//! TrueType/OpenType text: system fonts found at run time (never bundled), glyph outlines as
//! closed polylines in CAD text units (text height = cap height).
//!
//! Fonts are found by file stem (`arial.ttf`, `msjh.ttc`) and, failing that, by family name
//! (`Noto Sans CJK TC`) among installed files with a similar name. TrueType collections
//! (`.ttc` / `.otc`) are scanned too; a stem lookup takes their first face.
//!
//! System fonts are searched in the platform's own directories: `/System/Library/Fonts` and
//! friends on macOS, `C:\Windows\Fonts` on Windows, `/system/fonts` and the product/vendor
//! partitions on Android and `HarmonyOS`, and the XDG directories elsewhere. Web builds have no
//! system fonts.
//!
//! Two process-wide settings (like `AutoCAD`'s profile variables) control substitution:
//! - [`font_alt`] (`FONTALT`): the font used for a text style font that can't be found (an SHX
//!   file we don't read, a missing TTF). Empty = the built-in stroke font.
//! - [`fallback_fonts`] (`FONTFALLBACK`): fonts tried first for characters the text's font
//!   lacks (CJK in an SHX big font, for example), before the automatic system font search.
//!
//! Both start empty; the host sets its starting values ([`set_font_alt`], [`set_fallback_fonts`]).
//!
//! Besides the system font folders, the user's own font folders ([`set_font_dirs`], Options ▸
//! Fonts) are searched first: a font placed there wins over an installed one with the same file
//! name.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

use cadcraft_geom::{Bounds2, Vec2};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::FileRef;
use skrifa::raw::types::Tag;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::{Run, Shaped};

mod list;
pub use list::{FontEntry, installed_fonts};
#[cfg(not(target_arch = "wasm32"))]
mod dirs;

/// One face of a font file (a TrueType collection holds several).
#[derive(Clone)]
pub struct Face {
    pub bytes: Arc<Vec<u8>>,
    /// Face index inside a collection (0 for a plain font file).
    pub index: u32,
}

/// The same face of the same loaded file.
impl PartialEq for Face {
    fn eq(&self, other: &Face) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes) && self.index == other.index
    }
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face").field("len", &self.bytes.len()).field("index", &self.index).finish()
    }
}

impl Face {
    /// Face `index` of font file `bytes`, if it parses.
    pub fn new(bytes: Arc<Vec<u8>>, index: u32) -> Option<Face> {
        FontRef::from_index(&bytes, index).ok()?;
        Some(Face { bytes, index })
    }
    /// The font file's bytes and this face's index in it (a collection holds several faces).
    pub fn data(&self) -> (&Arc<Vec<u8>>, u32) {
        (&self.bytes, self.index)
    }
    pub(crate) fn font(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(&self.bytes, self.index).ok()
    }
    /// Whether two handles are the same face of the same loaded file.
    pub(crate) fn same(&self, other: &Face) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes) && self.index == other.index
    }
    /// Whether the face has OpenType Arabic joining features (`init` / `medi` / `fina`). Faces
    /// without them get Unicode presentation forms instead ([`crate::bidi::presentation_forms`]).
    pub(crate) fn has_joining_features(&self) -> bool {
        use skrifa::raw::TableProvider;
        let tags = [Tag::new(b"init"), Tag::new(b"medi"), Tag::new(b"fina")];
        self.font()
            .and_then(|f| f.gsub().ok())
            .and_then(|g| g.feature_list().ok())
            .is_some_and(|l| l.feature_records().iter().any(|r| tags.contains(&r.feature_tag())))
    }
    /// Whether the face maps `c` to a glyph.
    pub fn has_glyph(&self, c: char) -> bool {
        self.font().is_some_and(|f| f.charmap().map(c).is_some())
    }
    /// The family name, as the font gives it (the typographic family, else the family when that
    /// is missing or blank). A record that reads as blank (empty, or in an encoding that is not
    /// decoded, such as a Mac name in Shift-JIS) is passed over for the next one with the same id.
    pub fn family_name(&self) -> Option<String> {
        let f = self.font()?;
        [skrifa::string::StringId::TYPOGRAPHIC_FAMILY_NAME, skrifa::string::StringId::FAMILY_NAME].into_iter().find_map(|id| {
            // At most MAX_NAME_RECORDS records per id, each read up to MAX_NAME_CHARS characters,
            // as in `names`.
            f.localized_strings(id).take(MAX_NAME_RECORDS).find_map(|s| {
                let s = s.chars().take(MAX_NAME_CHARS).filter(|c| !c.is_control()).take(80).collect::<String>();
                (!s.trim().is_empty()).then_some(s)
            })
        })
    }
    /// How tall the glyph of `c` is, from its lowest to its highest point, in ems: `None` when the
    /// face doesn't map `c` or its glyph has no outline (a space, or one too big to keep).
    pub fn glyph_height(&self, c: char) -> Option<f64> {
        let g = glyph(self, c);
        if !g.mapped {
            return None;
        }
        let (low, high) = g.contours.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| (low.min(p.y), high.max(p.y)));
        let height = (high - low) / f64::from(UPEM);
        (height.is_finite() && height > 0.0).then_some(height)
    }

    /// The glyph ids the face's character map gives `chars` (`None` for an unmapped one).
    pub(crate) fn glyph_ids(&self, chars: &[char]) -> Vec<Option<u32>> {
        let Some(f) = self.font() else { return vec![None; chars.len()] };
        let map = f.charmap();
        chars.iter().map(|c| map.map(*c).map(skrifa::GlyphId::to_u32)).collect()
    }
    /// Every family / typographic-family / full name record of the face, normalised
    /// (lowercase, spaces, hyphens and underscores removed), in record order. A face
    /// localises its name per language — Microsoft JhengHei's first record reads
    /// 微軟正黑體 — so callers matching a face by name must look at all of them, not
    /// only [`family_name`](Self::family_name)'s first.
    pub fn family_names(&self) -> Vec<String> {
        self.names()
    }
    fn names(&self) -> Vec<String> {
        let Some(f) = self.font() else { return Vec::new() };
        [skrifa::string::StringId::FAMILY_NAME, skrifa::string::StringId::TYPOGRAPHIC_FAMILY_NAME, skrifa::string::StringId::FULL_NAME]
            .into_iter()
            // A name table can hold many records that point at one big string: at most
            // MAX_NAME_RECORDS per name id, each decoded only up to MAX_NAME_CHARS characters.
            .flat_map(|id| {
                f.localized_strings(id).take(MAX_NAME_RECORDS).map(|s| norm(&s.chars().take(MAX_NAME_CHARS).collect::<String>())).collect::<Vec<_>>()
            })
            .collect()
    }
}

/// Faces of a font file: every face of a collection (capped), or the single font.
pub fn faces(bytes: &Arc<Vec<u8>>) -> Vec<Face> {
    match FileRef::new(bytes) {
        Ok(FileRef::Collection(c)) => (0..c.len().min(MAX_FACES_PER_FILE)).filter_map(|i| Face::new(bytes.clone(), i)).collect(),
        Ok(FileRef::Font(_)) => vec![Face { bytes: bytes.clone(), index: 0 }],
        Err(_) => Vec::new(),
    }
}

const MAX_FACES_PER_FILE: u32 = 32;
/// Name records read per name id of a face, and characters read of each: real fonts have a few
/// dozen short ones.
const MAX_NAME_RECORDS: usize = 64;
const MAX_NAME_CHARS: usize = 256;
/// Bounds of the missing-glyph search: files loaded, bytes loaded, faces checked per character.
const MAX_FALLBACK_FILES: usize = 24;
const MAX_FALLBACK_BYTES: usize = 160 << 20;
const MAX_FALLBACK_FACES: usize = 256;
/// Files loaded by one family-name lookup.
const MAX_FAMILY_FILES: usize = 6;
/// Further files a family-name lookup loads: those starting with the name's first word.
const MAX_FIRST_WORD_FILES: usize = 24;
/// Total bytes of system font files loaded from disk: a drawing naming many styles can't pull
/// every installed font into memory.
const MAX_LOADED_BYTES: usize = 256 << 20;
const MAX_CACHED_NAMES: usize = 4096;
const MAX_CACHED_CHARS: usize = 50_000;
/// Cumulative outline points one shaped line may retain, so an oversized expanded glyph repeated
/// across a string cannot grow the result without bound (CWE-400).
pub(crate) const MAX_SHAPED_POINTS: usize = 8_000_000;

/// Fonts known to cover many scripts (CJK first), tried first for missing glyphs. Matched as
/// substrings of the normalised file stem. The last two are the wide nets: GNU FreeSerif (most
/// non-CJK scripts, with real OpenType shaping; in the default font set of NixOS and many
/// distributions), then Unifont (every BMP character, as bitmap-like outlines; the only
/// CJK-capable font of NixOS's default set) for what FreeSerif lacks. Both come before the
/// alphabetical rest, which the bounded search never gets through.
const PREFERRED_FALLBACK: &[&str] = &[
    "notosanscjk",
    "sourcehansans",
    "notoserifcjk",
    "sourcehanserif",
    "wqyzenhei",
    "wqymicrohei",
    "droidsansfallback",
    "pingfang",
    "hiraginosans",
    "stheiti",
    "msjh",
    "msyh",
    "yugoth",
    "msgothic",
    "malgun",
    "simsun",
    "mingliu",
    "arialuni",
    "notosans",
    "dejavusans",
    "segoeui",
    "arial",
    "freeserif",
    "unifont",
];
/// Fonts known to cover a right-to-left script, tried before the general search for its
/// characters (the general search loads a bounded number of files, and wide-coverage CJK fonts
/// come first in it). Matched as substrings of the normalised file stem.
const ARABIC_FALLBACK: &[&str] = &[
    "vazirmatn",
    "vazir",
    "notonaskharabic",
    "notosansarabic",
    "notokufiarabic",
    "amiri",
    "sahel",
    "samim",
    "geezapro",
    "segoeui",
    "tahoma",
    "arial",
    "dejavusans",
];
const HEBREW_FALLBACK: &[&str] = &["notosanshebrew", "notoserifhebrew", "arial", "tahoma", "segoeui", "dejavusans"];
/// Fonts known to cover Thai, with the OpenType mark positioning its stacked vowels and tone
/// marks need. First the Windows faces Thai drawings are laid out with (Cordia New, Angsana New,
/// Browallia New: Thai SHX fonts such as `cordia2.shx` copy their design and widths, so text
/// keeps its fit in title blocks and tables), then IBM Plex Sans Thai (installed, or embedded
/// from craft-fonts, which makes it the web build's Thai font), then Noto and the fonts each OS
/// ships (macOS Thonburi and Sukhumvit, Windows Leelawadee and Tahoma, the Linux TLWG fonts).
/// Matched as parts of file names: `angsa` and `browa` find both today's Windows collections
/// (`angsana.ttc`, `browalia.ttc`) and the older single faces (`angsa.ttf`, `browab.ttf`).
const THAI_FALLBACK: &[&str] = &[
    "cordia",
    "angsa",
    "browa",
    "ibmplexsansthai",
    "notosansthai",
    "notoserifthai",
    "thonburi",
    "sukhumvit",
    "leelawui",
    "leelawadeeui",
    "leelawad",
    "tahoma",
    "kinnari",
    "norasi",
    "garuda",
    "loma",
    "waree",
    "sarabun",
];
/// Script-specific fallback files loaded per character, at most.
const MAX_SCRIPT_FILES: usize = 4;

/// The font file stems matching a script's fallback `names`, best first: regular weights before
/// bold, light and the like, then in the order of `names`, then by name.
fn script_candidates(stems: &[String], names: &[&str]) -> Vec<String> {
    let mut v: Vec<(usize, usize, String)> = stems
        .iter()
        .filter_map(|s| {
            let n = norm(s);
            names.iter().position(|p| n.contains(p)).map(|pref| (weight_penalty(s, ""), pref, s.clone()))
        })
        .collect();
    v.sort();
    v.dedup_by(|a, b| a.2 == b.2);
    v.into_iter().map(|(_, _, s)| s).collect()
}

/// Script-specific fallback font names for `c`, if any.
fn script_fallback(c: char) -> &'static [&'static str] {
    match c {
        '\u{0600}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' => ARABIC_FALLBACK,
        '\u{0590}'..='\u{05FF}' | '\u{FB1D}'..='\u{FB4F}' => HEBREW_FALLBACK,
        '\u{0E00}'..='\u{0E7F}' => THAI_FALLBACK,
        _ => &[],
    }
}

const WEIGHT_WORDS: &[&str] = &["thin", "light", "medium", "semibold", "bold", "black", "heavy", "italic", "oblique", "mono", "condensed"];

#[derive(Default)]
struct Db {
    scanned: bool,
    /// Font files found by the scan and fonts compiled into the binary, by lower-case file stem.
    paths: HashMap<String, Source>,
    /// Loaded or registered font file bytes, by lower-case file stem.
    files: HashMap<String, Arc<Vec<u8>>>,
    /// The keys of `files` given by [`register`]: kept over a file of the same stem, and by a
    /// rescan.
    registered: std::collections::HashSet<String>,
    /// Original extension (`.ttf`, `.otf`, `.ttc`, `.otc`) of fonts added via [`register`] or
    /// [`register_static`], so non-TTF extensions stay preserved in [`installed_fonts`].
    registered_exts: HashMap<String, &'static str>,
    /// Name lookups already answered, found or not.
    resolved: HashMap<String, Option<Face>>,
    /// Scanned font families and their styles, keyed by their `name` tables (built on first use).
    families: Option<Vec<FamilyEntry>>,
    /// Normalized legacy family/subfamily and full-name aliases → `(family, style, stem, face_index)`.
    alias_faces: HashMap<String, (String, String, String, u32)>,
    fallback: Fallback,
    /// Bytes of font files loaded from disk so far (bounded by `MAX_LOADED_BYTES`).
    loaded_bytes: usize,
    /// Stems of the fonts found in the user's font folders.
    user: std::collections::HashSet<String>,
    /// Names read from user font files for lists and family searches, by stem. Reading them
    /// does not keep the file's bytes, so it does not use up `MAX_LOADED_BYTES`.
    face_names: HashMap<String, Arc<FaceNames>>,
}

/// One style face within a scanned font family.
#[derive(Clone)]
struct FamilyStyle {
    style: String,
    stem: String,
    index: u32,
}

/// One scanned font family and its sorted style faces.
#[derive(Clone)]
struct FamilyEntry {
    family: String,
    styles: Vec<FamilyStyle>,
}

/// The names inside one font file.
#[derive(Default)]
struct FaceNames {
    /// The first face's family name.
    family: Option<String>,
    /// Each face's normalized names (family, typographic family, full name).
    faces: Vec<Vec<String>>,
}

/// State of the missing-glyph search.
#[derive(Default)]
struct Fallback {
    /// Candidate file stems, best first (built on first use).
    order: Option<Vec<String>>,
    /// Next candidate in `order` to load.
    next: usize,
    files: usize,
    bytes: usize,
    /// Faces of the loaded candidates, in candidate order.
    faces: Vec<Face>,
    /// Character → index in `faces` (None: nothing covers it).
    by_char: HashMap<char, Option<usize>>,
}

/// Where a font file's bytes come from.
#[derive(Clone)]
enum Source {
    /// An installed font file, read on first use.
    File(PathBuf),
    /// A font compiled into the binary ([`crate::CRAFT_FONTS`]), copied on first use.
    Static(&'static [u8]),
}

fn lock() -> MutexGuard<'static, Db> {
    static DB: OnceLock<Mutex<Db>> = OnceLock::new();
    let mut g = DB.get_or_init(|| Mutex::new(Db::default())).lock().unwrap_or_else(PoisonError::into_inner);
    if !g.scanned {
        g.scanned = true;
        let user = scan_dirs(&user_dirs(), true);
        g.user = user.keys().cloned().collect();
        let mut all = scan();
        all.extend(user);
        g.paths = all.into_iter().map(|(stem, p)| (stem, Source::File(p))).collect();
        // Embedded craft-fonts fonts take the place of an installed file with the same stem,
        // but not of a font in the user's own folders (which they chose to use).
        for f in crate::CRAFT_FONTS {
            let stem = f.stem();
            if !g.user.contains(&stem) {
                g.paths.insert(stem, Source::Static(f.bytes));
            }
        }
    }
    g
}

/// The platform's system font directories, in search order.
#[cfg(not(target_arch = "wasm32"))]
fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"].map(Into::into));
        if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(h).join("Library/Fonts"));
        }
    } else if cfg!(any(target_os = "android", target_env = "ohos")) {
        // Android and HarmonyOS keep system fonts under /system/fonts; Android devices also use
        // the product and vendor partitions for faces of their own. An app may read all of them,
        // and directories a device lacks are skipped.
        dirs.extend(["/system/fonts", "/product/fonts", "/system_ext/fonts", "/vendor/fonts"].map(Into::into));
    } else if cfg!(windows) {
        dirs.push("C:\\Windows\\Fonts".into());
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(l).join("Microsoft\\Windows\\Fonts"));
        }
    } else {
        // Where fontconfig looks: NixOS, Guix and Flatpak keep fonts outside /usr/share/fonts
        // (#674). Later directories take precedence (the stack pops them first), so the
        // resolver's priority order is reversed; [`scan_dirs`] reads each resolved
        // directory once and skips missing ones.
        dirs.extend(dirs::font_dirs(|k| std::env::var_os(k), dirs::read_config).into_iter().rev());
    }
    add_font_store(&mut dirs, &craft_font_catalog::FontEnv::from_process(), std::env::var_os("HOST_XDG_DATA_HOME").map(PathBuf::from));
    dirs
}

/// Adds the craft-fonts store (where FontCraft installs fonts, shared by the Craft apps) to the
/// search directories, last so it is read first like the user's other folders.
///
/// Inside a Flatpak, `XDG_DATA_HOME` points into the sandbox (`~/.var/app/<id>/data`), while the
/// `xdg-data/craft-fonts` grant mounts the host's store at its host path, so the host's data
/// folder is used there: `host_data_home` (`HOST_XDG_DATA_HOME`), else `~/.local/share`.
#[cfg(not(target_arch = "wasm32"))]
fn add_font_store(dirs: &mut Vec<PathBuf>, env: &craft_font_catalog::FontEnv, host_data_home: Option<PathBuf>) {
    let mut store_env = env.clone();
    if env.flatpak {
        store_env.xdg_data_home = host_data_home;
    }
    if let Some(store) = craft_font_catalog::font_store_dir(&store_env) {
        dirs.retain(|d| *d != store);
        dirs.push(store);
    }
}

/// Every font file under [`system_font_dirs`], by lower-case file stem.
#[cfg(not(target_arch = "wasm32"))]
fn scan() -> HashMap<String, PathBuf> {
    scan_dirs(&system_font_dirs(), false)
}

/// Font files under `dirs` by lower-case stem; the first file found with a stem wins
/// (`in_order`: a folder listed earlier wins over a later one).
#[cfg(not(target_arch = "wasm32"))]
fn scan_dirs(dirs: &[PathBuf], in_order: bool) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    walk_font_files(dirs, in_order, |stem, p| {
        out.entry(stem).or_insert(p);
    });
    out
}

/// Every font file under `dirs` whose lower-case stem is one of `stems`, in the order
/// [`scan_dirs`] meets them: for each stem, the file it keeps first, then those it passes over.
#[cfg(not(target_arch = "wasm32"))]
fn files_with_stems(dirs: &[PathBuf], in_order: bool, stems: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_font_files(dirs, in_order, |stem, p| {
        if stems.contains(&stem) {
            out.push(p);
        }
    });
    out
}

/// Gives `each` the lower-case stem and the path of every font file under `dirs`, in search
/// order (`in_order`: a folder listed earlier first), stopping after 20 000 entries.
#[cfg(not(target_arch = "wasm32"))]
fn walk_font_files(dirs: &[PathBuf], in_order: bool, mut each: impl FnMut(String, PathBuf)) {
    let mut stack: Vec<PathBuf> = if in_order { dirs.iter().rev().cloned().collect() } else { dirs.to_vec() };
    let mut seen = 0usize;
    let mut visited = std::collections::HashSet::new();
    while let Some(d) = stack.pop() {
        if !first_visit(&mut visited, &d) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 20_000 {
                return;
            }
            let p = e.path();
            // Linked folders are followed (font folders often are links); `first_visit` keeps a
            // circle of links from reading a folder twice.
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") {
                continue;
            }
            if let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()) {
                each(stem, p);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn scan() -> HashMap<String, PathBuf> {
    HashMap::new()
}

#[cfg(target_arch = "wasm32")]
fn scan_dirs(_dirs: &[PathBuf], _in_order: bool) -> HashMap<String, PathBuf> {
    HashMap::new()
}

/// Most user font folders.
pub const MAX_FONT_DIRS: usize = 16;
/// The longest font folder path kept.
const MAX_DIR_CHARS: usize = 1024;

fn dirs_lock() -> MutexGuard<'static, Vec<PathBuf>> {
    static DIRS: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    DIRS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

fn user_dirs() -> Vec<PathBuf> {
    dirs_lock().clone()
}

/// Counts changes to what font lookups answer: the font set ([`set_font_dirs`], [`rescan`],
/// [`register`]) and FONTALT and FONTFALLBACK ([`set_font_alt`], [`set_fallback_fonts`]). Text
/// drawn before a change may have been drawn with another font; every change bumps it through
/// [`changed`].
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The font set's change count (see [`GENERATION`]).
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// The user's font folders, searched before the system's.
pub fn font_dirs() -> Vec<String> {
    user_dirs().iter().map(|p| p.to_string_lossy().to_string()).collect()
}

/// Clean a font folder list: trimmed, without empty, repeated or over-long entries, at most
/// [`MAX_FONT_DIRS`].
pub fn clean_dirs<S: AsRef<str>>(dirs: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in dirs.iter().take(MAX_FONT_DIRS * 4) {
        let d = d.as_ref().trim();
        if d.is_empty() || d.chars().count() > MAX_DIR_CHARS || d.chars().any(char::is_control) || out.iter().any(|o| o == d) {
            continue;
        }
        out.push(d.to_string());
        if out.len() >= MAX_FONT_DIRS {
            break;
        }
    }
    out
}

/// Set the user's font folders (Options ▸ Fonts) and look for fonts again.
pub fn set_font_dirs<S: AsRef<str>>(dirs: &[S]) {
    let dirs: Vec<PathBuf> = clean_dirs(dirs).into_iter().map(PathBuf::from).collect();
    {
        let mut current = dirs_lock();
        if *current == dirs {
            return;
        }
        *current = dirs;
    }
    rescan();
}

/// Forget what was found and look for fonts again (files added to a font folder).
pub fn rescan() {
    let mut g = lock();
    // Fonts registered by name stay, also where a found file has the same stem; bytes read
    // from found files go.
    let paths = std::mem::take(&mut g.paths);
    let Db { files, registered, registered_exts, .. } = &mut *g;
    files.retain(|k, _| registered.contains(k) || !paths.contains_key(k));
    registered_exts.retain(|k, _| registered.contains(k));
    g.scanned = false;
    g.resolved.clear();
    g.families = None;
    g.alias_faces.clear();
    g.fallback = Fallback::default();
    g.loaded_bytes = 0;
    g.user.clear();
    g.face_names.clear();
    drop(g);
    // The per-thread lookup caches start over too: the folders' fonts are gone from the shared tables.
    changed();
    // SHX files in the same folders: the SHX font table looks there too.
    crate::shx::set_font_dirs(shx_dirs(&user_dirs()));
}

/// Whether folder `d` is read for the first time (by its real path: a link to a folder already
/// read, or a circle of links, is not read again).
#[cfg(not(target_arch = "wasm32"))]
fn first_visit(visited: &mut std::collections::HashSet<PathBuf>, d: &std::path::Path) -> bool {
    visited.insert(std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()))
}

/// The folders under `dirs` (them included) that hold SHX files, in order, bounded like the
/// font scan.
#[cfg(not(target_arch = "wasm32"))]
fn shx_dirs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.iter().rev().cloned().collect();
    let mut seen = 0usize;
    let mut visited = std::collections::HashSet::new();
    while let Some(d) = stack.pop() {
        if !first_visit(&mut visited, &d) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut subs = Vec::new();
        let mut has_shx = false;
        for e in rd.flatten() {
            seen += 1;
            if seen > 20_000 {
                return out;
            }
            if e.path().is_dir() {
                subs.push(e.path());
            } else if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("shx")) {
                has_shx = true;
            }
        }
        if has_shx && !out.contains(&d) {
            out.push(d);
        }
        stack.extend(subs.into_iter().rev());
    }
    out
}

#[cfg(target_arch = "wasm32")]
fn shx_dirs(_dirs: &[PathBuf]) -> Vec<PathBuf> {
    Vec::new()
}

/// A font file CADCraft can use, for font lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFile {
    /// The name a text style stores: the file name (`arial.ttf`), or the name of a font built
    /// into CADCraft.
    pub name: String,
    /// The family name inside the file, read for fonts in the user's folders.
    pub family: Option<String>,
    /// Found in one of the user's font folders.
    pub user: bool,
}

/// The fonts CADCraft can use: those in the user's folders first (with their family names),
/// then the installed and built-in ones, by name.
pub fn installed() -> Vec<FontFile> {
    /// Fonts whose family name is read for the list.
    const MAX_NAMED: usize = 200;
    let mut g = lock();
    let mut list: Vec<(String, String, bool)> = g
        .paths
        .iter()
        .map(|(stem, src)| {
            let name = match src {
                Source::File(p) => p.file_name().map_or_else(|| stem.clone(), |n| n.to_string_lossy().to_string()),
                Source::Static(_) => stem.clone(),
            };
            (stem.clone(), name, g.user.contains(stem))
        })
        .collect();
    list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    let mut named = 0usize;
    list.into_iter()
        .map(|(stem, name, user)| {
            let family = if user && named < MAX_NAMED {
                named += 1;
                g.face_names(&stem).and_then(|n| n.family.clone())
            } else {
                None
            };
            FontFile { name, family, user }
        })
        .collect()
}

/// Whether a text style font is drawn as named: a font CADCraft found, or its own stroke font.
/// Other names (an SHX file, a missing TTF) are drawn with a substitute ([`crate::TextFont::resolve`]).
pub fn available(name: &str) -> bool {
    let k = key(name);
    // The built-in stroke font is CADCraft's own stand-in for the basic stroke fonts.
    let stand_in = matches!(k.trim_end_matches(".shx"), "txt" | "simplex" | "romans");
    k.is_empty() || stand_in || k == crate::BUILTIN_FONT.to_ascii_lowercase() || crate::shx::find(name).is_some() || find(name).is_some()
}

/// Font files larger than this are never read or offered in font pickers.
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILE_BYTES: u64 = 96 << 20;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn open_regular_font_file(path: &std::path::Path) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    Some(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let file = open_regular_font_file(path)?;
    let mut buf = Vec::new();
    let limit = MAX_FILE_BYTES.saturating_add(1);
    file.take(limit).read_to_end(&mut buf).ok()?;
    (u64::try_from(buf.len()).unwrap_or(u64::MAX) <= MAX_FILE_BYTES).then_some(buf)
}

#[cfg(target_arch = "wasm32")]
fn read_file(_path: &std::path::Path) -> Option<Vec<u8>> {
    None
}

/// Find a face inside `bytes` matching the normalized query `want` by `(family, style)` or
/// legacy/full-name aliases. When `allow_unnamed` is true (direct filename candidates), a header-only
/// sfnt without a `name` table still returns face 0.
fn match_face_in_bytes(bytes: &Arc<Vec<u8>>, want: &str, allow_unnamed: bool) -> Option<Face> {
    let parsed = list::memory_faces(bytes);
    if parsed.is_empty() {
        return allow_unnamed.then(|| faces(bytes).into_iter().next()).flatten();
    }
    for (idx, info) in &parsed {
        if norm(&format!("{} {}", info.family, info.style)) == want || info.aliases.iter().any(|a| a == want) {
            return Face::new(Arc::clone(bytes), *idx);
        }
    }
    let mut best: Option<(u8, String, u32)> = None;
    for (idx, info) in &parsed {
        let fam_norm = norm(&info.family);
        if fam_norm == want || format!("{fam_norm}regular") == want {
            let (rank, lower) = family_style_rank(&info.style);
            let key = (rank, lower, *idx);
            if best.as_ref().is_none_or(|b| key < *b) {
                best = Some(key);
            }
        }
    }
    if let Some((_, _, idx)) = best {
        return Face::new(Arc::clone(bytes), idx);
    }
    faces(bytes).into_iter().find(|f| f.names().iter().any(|n| *n == want))
}

fn family_style_rank(style: &str) -> (u8, String) {
    let lower = style.trim().to_ascii_lowercase();
    let rank = match lower.as_str() {
        "regular" => 0,
        "roman" | "normal" | "book" | "plain" => 1,
        "italic" | "oblique" => 2,
        "bold" => 3,
        "bold italic" | "bold oblique" => 4,
        _ => 5,
    };
    (rank, lower)
}

#[derive(Default)]
struct FamilyBuilder {
    families: Vec<FamilyEntry>,
    family_idx: HashMap<String, usize>,
    alias_faces: HashMap<String, (String, String, String, u32)>,
}

impl FamilyBuilder {
    fn insert(&mut self, info: list::ParsedFaceName, stem: String, index: u32) {
        if !list::usable_font_name(&info.family) || !list::usable_font_name(&info.style) {
            return;
        }
        let fam_key = info.family.to_ascii_lowercase();
        let (canon_family, canon_style) = if let Some(&fi) = self.family_idx.get(&fam_key) {
            let entry = &mut self.families[fi];
            let canon_fam = entry.family.clone();
            let canon_st = if let Some(existing) = entry.styles.iter_mut().find(|s| s.style.eq_ignore_ascii_case(&info.style)) {
                if (index > 0, stem.len(), &stem, index) < (existing.index > 0, existing.stem.len(), &existing.stem, existing.index) {
                    existing.stem = stem.clone();
                    existing.index = index;
                }
                existing.style.clone()
            } else {
                let st_name = info.style.clone();
                entry.styles.push(FamilyStyle { style: info.style, stem: stem.clone(), index });
                st_name
            };
            (canon_fam, canon_st)
        } else {
            let fi = self.families.len();
            self.family_idx.insert(fam_key, fi);
            let canon_fam = info.family.clone();
            let canon_st = info.style.clone();
            self.families.push(FamilyEntry { family: info.family, styles: vec![FamilyStyle { style: info.style, stem: stem.clone(), index }] });
            (canon_fam, canon_st)
        };
        for alias in info.aliases {
            self.alias_faces.entry(alias).or_insert_with(|| (canon_family.clone(), canon_style.clone(), stem.clone(), index));
        }
    }
}

impl Db {
    /// Bytes of the font file with this stem, loading it on first use.
    fn file(&mut self, stem: &str) -> Option<Arc<Vec<u8>>> {
        if let Some(b) = self.files.get(stem) {
            return Some(b.clone());
        }
        if self.loaded_bytes >= MAX_LOADED_BYTES {
            return None;
        }
        let bytes = self.peek(stem)?;
        self.loaded_bytes = self.loaded_bytes.saturating_add(bytes.len());
        self.files.insert(stem.to_string(), bytes.clone());
        Some(bytes)
    }

    /// Bytes of the font file with this stem, without keeping them or charging the load budget.
    fn peek(&self, stem: &str) -> Option<Arc<Vec<u8>>> {
        if let Some(b) = self.files.get(stem) {
            return Some(b.clone());
        }
        Some(Arc::new(match self.paths.get(stem)? {
            Source::File(path) => read_file(path)?,
            Source::Static(bytes) => bytes.to_vec(),
        }))
    }

    /// The names inside the font file with this stem, read once (the bytes are dropped after).
    fn face_names(&mut self, stem: &str) -> Option<Arc<FaceNames>> {
        if let Some(n) = self.face_names.get(stem) {
            return Some(n.clone());
        }
        let bytes = self.peek(stem)?;
        let all = faces(&bytes);
        let names = Arc::new(FaceNames { family: all.first().and_then(Face::family_name), faces: all.iter().map(Face::names).collect() });
        self.face_names.insert(stem.to_string(), names.clone());
        Some(names)
    }

    pub(super) fn stem_file_name(&self, stem: &str) -> String {
        let ext: &str = if self.registered.contains(stem) {
            self.registered_exts.get(stem).copied().unwrap_or("ttf")
        } else if let Some(&ext) = self.registered_exts.get(stem) {
            ext
        } else if let Some(Source::File(path)) = self.paths.get(stem) {
            path.to_str().and_then(font_ext).unwrap_or("ttf")
        } else {
            "ttf"
        };
        format!("{stem}.{ext}")
    }

    fn is_active_embedded(&self, f: &crate::CraftFont) -> bool {
        let stem = f.stem();
        !self.registered.contains(&stem)
            && matches!(
                self.paths.get(&stem),
                Some(Source::Static(bytes)) if std::ptr::eq(bytes.as_ptr(), f.bytes.as_ptr()) && bytes.len() == f.bytes.len()
            )
    }

    fn ensure_families(&mut self) -> &[FamilyEntry] {
        self.ensure_families_with(crate::CRAFT_FONTS)
    }

    fn ensure_families_with(&mut self, embedded: &[crate::CraftFont]) -> &[FamilyEntry] {
        if self.families.is_none() {
            let mut builder = FamilyBuilder::default();
            let mut active_embedded = std::collections::HashSet::new();
            for f in embedded {
                if self.is_active_embedded(f) {
                    let stem = f.stem();
                    active_embedded.insert(stem.clone());
                    builder.insert(list::ParsedFaceName { family: f.family.to_string(), style: f.style.to_string(), aliases: Vec::new() }, stem, 0);
                }
            }
            let mut file_stems: Vec<String> = self.files.keys().cloned().collect();
            file_stems.sort();
            for stem in file_stems {
                if active_embedded.contains(&stem) {
                    continue;
                }
                if let Some(bytes) = self.files.get(&stem) {
                    for (idx, info) in list::memory_faces(bytes) {
                        builder.insert(info, stem.clone(), idx);
                    }
                }
            }
            let mut path_stems: Vec<String> = self.paths.keys().cloned().collect();
            path_stems.sort();
            for stem in path_stems {
                if self.files.contains_key(&stem) || active_embedded.contains(&stem) {
                    continue;
                }
                let entries = match self.paths.get(&stem) {
                    Some(Source::File(path)) => list::file_faces(path),
                    Some(Source::Static(bytes)) => list::memory_faces(bytes),
                    None => Vec::new(),
                };
                for (idx, info) in entries {
                    builder.insert(info, stem.clone(), idx);
                }
            }
            for entry in &mut builder.families {
                entry.styles.sort_by(|a, b| family_style_rank(&a.style).cmp(&family_style_rank(&b.style)).then_with(|| a.stem.cmp(&b.stem)));
            }
            builder.families.sort_by(|a, b| a.family.to_ascii_lowercase().cmp(&b.family.to_ascii_lowercase()).then_with(|| a.family.cmp(&b.family)));
            self.alias_faces = builder.alias_faces;
            self.families = Some(builder.families);
        }
        self.families.as_deref().unwrap_or(&[])
    }

    fn find_indexed_target(&mut self, want: &str) -> Option<(String, u32, String, String, bool)> {
        self.ensure_families();
        let entries = self.families.as_deref().unwrap_or(&[]);
        for entry in entries {
            for st in &entry.styles {
                if norm(&format!("{} {}", entry.family, st.style)) == want {
                    return Some((st.stem.clone(), st.index, entry.family.clone(), st.style.clone(), false));
                }
            }
        }
        if let Some((fam, st, stem, index)) = self.alias_faces.get(want) {
            return Some((stem.clone(), *index, fam.clone(), st.clone(), true));
        }
        for entry in entries {
            let fam_norm = norm(&entry.family);
            if (fam_norm == want || format!("{fam_norm}regular") == want)
                && let Some(first) = entry.styles.first()
            {
                return Some((first.stem.clone(), first.index, entry.family.clone(), first.style.clone(), false));
            }
        }
        None
    }

    fn by_family_table(&mut self, k: &str) -> Option<Face> {
        let want = norm(k);
        if want.is_empty() {
            return None;
        }
        for attempt in 0..2 {
            let (stem, index, expected_fam, expected_style, via_alias) = self.find_indexed_target(&want)?;
            let Some(bytes) = self.file(&stem) else {
                // If the load budget blocked the read, do not rescan; otherwise the disk file may
                // have disappeared since the metadata scan, so refresh once for another source.
                if attempt == 0 && self.loaded_bytes < MAX_LOADED_BYTES {
                    self.families = None;
                    self.alias_faces.clear();
                    continue;
                }
                return None;
            };
            // Verify that a non-embedded source still supplies the indexed face (and alias when
            // matched via alias); if replaced on disk since the metadata scan, refresh once.
            let is_embedded_active = crate::CRAFT_FONTS.iter().any(|f| f.stem() == stem && self.is_active_embedded(f));
            if !is_embedded_active {
                let parsed = list::memory_faces(&bytes);
                let matches = parsed.iter().any(|(idx, info)| {
                    *idx == index
                        && if via_alias {
                            info.aliases.iter().any(|a| a == &want)
                        } else {
                            info.family.eq_ignore_ascii_case(&expected_fam) && info.style.eq_ignore_ascii_case(&expected_style)
                        }
                });
                if !matches {
                    if attempt == 0 {
                        self.families = None;
                        self.alias_faces.clear();
                        continue;
                    }
                    return None;
                }
            }
            return Face::new(bytes, index);
        }
        None
    }

    fn lookup(&mut self, k: &str) -> Option<Face> {
        if let Some((base, idx)) = split_face_index(k) {
            let bytes = self.file(&key(base))?;
            return Face::new(bytes, idx);
        }
        let candidates = [k.to_string(), k.replace(' ', ""), format!("{k} regular"), format!("{}-regular", k.replace(' ', ""))];
        let want = norm(k);
        for c in &candidates {
            if let Some(bytes) = self.file(c) {
                if c == k {
                    if let Some(face) = faces(&bytes).into_iter().next() {
                        return Some(face);
                    }
                } else if let Some(face) = match_face_in_bytes(&bytes, &want, true) {
                    return Some(face);
                }
            }
        }
        self.by_family(k).or_else(|| self.user_family(k))
    }

    /// A face in the user's font folders whose family or full name is `k`, whatever its file is
    /// called (the folders are small; at most 200 files are looked at).
    fn user_family(&mut self, k: &str) -> Option<Face> {
        let want = norm(k);
        if want.is_empty() {
            return None;
        }
        let mut stems: Vec<String> = self.user.iter().cloned().collect();
        stems.sort();
        for stem in stems.into_iter().take(200) {
            let Some(names) = self.face_names(&stem) else { continue };
            let Some(i) = names.faces.iter().position(|f| f.iter().any(|n| *n == want || format!("{n}regular") == want)) else { continue };
            // Only the file that has the face is kept, charged to the load budget like any other
            // (once it is used up, no more faces are loaded). A file that cannot be read now
            // (deleted, too large) does not end the search: another file may hold the family.
            let Some(bytes) = self.file(&stem) else { continue };
            return faces(&bytes).into_iter().nth(i);
        }
        None
    }

    /// A face whose family or full name is `k`: consults the scanned `name`-table family index
    /// first (preferring Regular over other styles across all files without loading non-matching
    /// bytes), then falls back to similar-stem files inspected via `face_names` before charging
    /// `MAX_LOADED_BYTES`.
    fn by_family(&mut self, k: &str) -> Option<Face> {
        if let Some(face) = self.by_family_table(k) {
            return Some(face);
        }
        let want = norm(k);
        if want.len() >= 5 {
            let stems: Vec<String> = self.paths.keys().chain(self.files.keys()).cloned().collect();
            for stem in family_candidates(&stems, &want, &norm(k.split_whitespace().next().unwrap_or(""))) {
                let Some(names) = self.face_names(&stem) else { continue };
                let Some(i) = names.faces.iter().position(|f| f.iter().any(|n| *n == want || format!("{n}regular") == want)) else { continue };
                let Some(bytes) = self.file(&stem) else { continue };
                return faces(&bytes).into_iter().nth(i);
            }
        }
        None
    }

    /// Load the next fallback candidate file. False when none is left or a bound is reached.
    fn load_next_fallback(&mut self) -> bool {
        if self.fallback.order.is_none() {
            let stems: Vec<String> = self.paths.keys().chain(self.files.keys()).cloned().collect();
            self.fallback.order = Some(rank_fallback(&stems));
        }
        loop {
            if self.fallback.files >= MAX_FALLBACK_FILES || self.fallback.bytes >= MAX_FALLBACK_BYTES {
                return false;
            }
            let Some(stem) = self.fallback.order.as_ref().and_then(|o| o.get(self.fallback.next)).cloned() else { return false };
            self.fallback.next += 1;
            let Some(bytes) = self.file(&stem) else { continue };
            self.fallback.files += 1;
            self.fallback.bytes = self.fallback.bytes.saturating_add(bytes.len());
            let fs = faces(&bytes);
            if !fs.is_empty() {
                self.fallback.faces.extend(fs);
                return true;
            }
        }
    }

    /// Index in `fallback.faces` of a face of a font known to cover `c`'s script (loaded and
    /// added on demand), if one is installed and has `c`.
    fn search_script_fallback(&mut self, c: char) -> Option<usize> {
        let names = script_fallback(c);
        if names.is_empty() {
            return None;
        }
        let stems: Vec<String> = self.paths.keys().chain(self.files.keys()).cloned().collect();
        for stem in script_candidates(&stems, names).into_iter().take(MAX_SCRIPT_FILES) {
            let Some(bytes) = self.file(&stem) else { continue };
            let Some(face) = faces(&bytes).into_iter().find(|f| f.has_glyph(c)) else { continue };
            if let Some(i) = self.fallback.faces.iter().position(|f| f.same(&face)) {
                return Some(i);
            }
            if self.fallback.faces.len() >= MAX_FALLBACK_FACES {
                return None;
            }
            self.fallback.faces.push(face);
            return Some(self.fallback.faces.len() - 1);
        }
        None
    }

    /// Index in `fallback.faces` of the first face that has `c`.
    fn search_fallback(&mut self, c: char) -> Option<usize> {
        if let Some(r) = self.fallback.by_char.get(&c) {
            return *r;
        }
        let mut found = self.search_script_fallback(c);
        let mut i = 0;
        while found.is_none() && i < MAX_FALLBACK_FACES {
            if i >= self.fallback.faces.len() && !self.load_next_fallback() {
                break;
            }
            if self.fallback.faces.get(i).is_some_and(|f| f.has_glyph(c)) {
                found = Some(i);
                break;
            }
            i += 1;
        }
        if self.fallback.by_char.len() >= MAX_CACHED_CHARS {
            self.fallback.by_char.clear();
        }
        self.fallback.by_char.insert(c, found);
        found
    }
}

/// Lower-case, without spaces, hyphens and underscores.
fn norm(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).flat_map(char::to_lowercase).collect()
}

/// The font file stems to check for the family `want` (normalised), best first: those sharing a
/// long prefix with it ([`MAX_FAMILY_FILES`]), then those starting with its `first` word
/// ([`MAX_FIRST_WORD_FILES`]).
fn family_candidates(stems: &[String], want: &str, first: &str) -> Vec<String> {
    let mut by_prefix: Vec<(usize, usize, String)> =
        stems.iter().map(|s| (weight_penalty(s, want), common_prefix(&norm(s), want), s.clone())).filter(|(_, p, _)| *p >= 5).collect();
    by_prefix.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    by_prefix.dedup_by(|a, b| a.2 == b.2);
    let mut out: Vec<String> = by_prefix.into_iter().take(MAX_FAMILY_FILES).map(|(_, _, s)| s).collect();
    if first.chars().count() >= 4 {
        let mut by_word: Vec<(usize, usize, String)> =
            stems.iter().filter(|s| norm(s).starts_with(first) && !out.contains(s)).map(|s| (weight_penalty(s, want), s.len(), s.clone())).collect();
        by_word.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        by_word.dedup_by(|a, b| a.2 == b.2);
        out.extend(by_word.into_iter().take(MAX_FIRST_WORD_FILES).map(|(_, _, s)| s));
    }
    out
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

/// Weight / style words in a file name that the wanted name doesn't ask for.
fn weight_penalty(stem: &str, want: &str) -> usize {
    let n = norm(stem);
    WEIGHT_WORDS.iter().filter(|w| n.contains(*w) && !want.contains(*w)).count()
}

/// Order font file stems for the missing-glyph search: known wide-coverage (CJK) fonts first,
/// regular weights before bold, light and the like, then by name.
pub(crate) fn rank_fallback(stems: &[String]) -> Vec<String> {
    let embedded_rank = PREFERRED_FALLBACK.iter().position(|p| *p == "notosans").unwrap_or(PREFERRED_FALLBACK.len());
    let mut v: Vec<(usize, usize, String)> = stems
        .iter()
        .map(|s| {
            let n = norm(s);
            let pref = PREFERRED_FALLBACK.iter().position(|p| n.contains(p)).unwrap_or(PREFERRED_FALLBACK.len());
            // Embedded craft-fonts fonts come right after the installed wide-coverage (CJK) fonts,
            // before the general-purpose ones, so the bounded search always reaches them.
            let pref = if crate::craft_fonts::is_embedded(s) { pref.min(embedded_rank) } else { pref };
            (pref, weight_penalty(s, ""), s.clone())
        })
        .collect();
    v.sort();
    v.dedup_by(|a, b| a.2 == b.2);
    v.into_iter().map(|(_, _, s)| s).collect()
}

/// Register font bytes under a name (web builds and tests).
pub fn register(name: &str, bytes: Vec<u8>) {
    let mut g = lock();
    let k = key(name);
    if let Some(ext) = font_ext(name) {
        g.registered_exts.insert(k.clone(), ext);
    } else {
        g.registered_exts.remove(&k);
    }
    g.files.insert(k.clone(), Arc::new(bytes));
    g.registered.insert(k);
    g.resolved.clear();
    g.families = None;
    g.alias_faces.clear();
    g.fallback = Fallback::default();
    changed();
}

/// Register font bytes that live for the whole process under a name; they are copied only when
/// the font is first used, the way the embedded craft-fonts fonts are listed.
#[cfg(test)]
pub(crate) fn register_static(name: &str, bytes: &'static [u8]) {
    let mut g = lock();
    let k = key(name);
    if let Some(ext) = font_ext(name) {
        g.registered_exts.insert(k.clone(), ext);
    } else {
        g.registered_exts.remove(&k);
    }
    g.files.remove(&k);
    g.registered.remove(&k);
    g.paths.insert(k, Source::Static(bytes));
    g.resolved.clear();
    g.families = None;
    g.alias_faces.clear();
    g.fallback = Fallback::default();
    changed();
}

/// Supported font file extension from `name`, lower-cased.
fn font_ext(name: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(name.trim()).extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("ttf") {
        Some("ttf")
    } else if ext.eq_ignore_ascii_case("otf") {
        Some("otf")
    } else if ext.eq_ignore_ascii_case("ttc") {
        Some("ttc")
    } else if ext.eq_ignore_ascii_case("otc") {
        Some("otc")
    } else {
        None
    }
}

/// Split a collection-face reference (`"bundle.ttc#1"`) into `(file_name, face_index)`.
fn split_face_index(name: &str) -> Option<(&str, u32)> {
    let (base, idx_str) = name.trim().rsplit_once('#')?;
    font_ext(base)?;
    let idx = idx_str.parse::<u32>().ok().filter(|&i| i < MAX_FACES_PER_FILE)?;
    Some((base, idx))
}

/// Format a file name with an optional nonzero collection face index (`"bundle.ttc#1"`).
pub(super) fn face_file_name(base: &str, index: u32) -> String {
    if index == 0 { base.to_string() } else { format!("{base}#{index}") }
}

/// Lookup stem key of a font file or collection-face reference (`"bundle.ttc#1"` → `"bundle"`).
pub(super) fn file_stem_key(name: &str) -> String {
    key(split_face_index(name).map_or(name, |(base, _)| base))
}

/// Normalise a style font name ("arial.ttf", "Arial", "ARIALBD.TTF") to a lookup key.
fn key(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    n.trim_end_matches(".ttf").trim_end_matches(".otf").trim_end_matches(".ttc").trim_end_matches(".otc").to_string()
}

/// Names that mean a stroke font: never looked up as TrueType.
fn is_stroke_name(k: &str) -> bool {
    k.is_empty()
        || k.ends_with(".shx")
        || std::path::Path::new(k).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("shx"))
        || k == crate::BUILTIN_FONT.to_ascii_lowercase()
        || k == "txt"
        || k == "simplex"
        || k == "romans"
}

/// Bumped whenever a font lookup can answer differently (a font registered, FONTALT or
/// FONTFALLBACK changed), so the per-thread caches start over.
static LOOKUP_GENERATION: AtomicU64 = AtomicU64::new(0);

fn changed() {
    // Release: a thread that sees the new generation also sees what changed.
    LOOKUP_GENERATION.fetch_add(1, Ordering::Release);
    // The public count the drawing caches key on follows every change too.
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The generation now, taken before a lookup whose answer [`keep`] may cache.
fn lookup_generation() -> u64 {
    LOOKUP_GENERATION.load(Ordering::Acquire)
}

/// Changes whenever text may come out in other fonts than before: the outline font set changed
/// ([`generation`]: folders, rescans), an outline font lookup can answer differently (a font
/// registered, FONTALT or FONTFALLBACK changed), or the SHX font table did
/// ([`crate::shx::generation`]). Callers that keep drawn text compare it to know when to draw it
/// again.
pub fn revision() -> [u64; 3] {
    [generation(), lookup_generation(), crate::shx::generation()]
}

/// `f` on this thread's cache, only when lookups haven't changed since `seen` ([`lookup_generation`]
/// before the lookup): an answer found while a font was being registered may be the old one, and
/// is used once but not kept.
fn keep(seen: u64, f: impl FnOnce(&mut Local)) {
    LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        // Kept under `seen` itself: should lookups change after this check, the next lookup
        // finds a newer generation and starts over without it.
        if lookup_generation() != seen {
            return;
        }
        if l.generation != seen {
            *l = Local { generation: seen, ..Local::default() };
        }
        f(&mut l);
    });
}

/// Most entries each per-thread cache holds before it starts over.
const MAX_LOCAL: usize = 8192;

/// Per-thread answers of [`find`] (by the name as given) and [`fallback_for`]. Display lists are
/// built on all cores and look a font up for every text and a fallback for every character a
/// text's font lacks (all of a CJK text's): through the shared tables each lookup took global
/// locks, so text-heavy drawings spent most of their build waiting on them (#662, #666).
#[derive(Default)]
struct Local {
    generation: u64,
    find: HashMap<String, Option<Face>>,
    fallback: HashMap<char, Option<Face>>,
    /// FONTALT, asked for every text whose font isn't installed.
    alt: Option<String>,
    /// Glyph outlines, in front of the shared [`glyph_cache`] (whose lock every core reads).
    glyphs: HashMap<GlyphCacheKey, Arc<GlyphOutline>>,
    /// The points of the outlines in `glyphs`, held within [`MAX_LOCAL_GLYPH_POINTS`].
    glyph_points: usize,
}

/// Most outline points each thread keeps in front of the shared cache: a part of its budget, since
/// every core has its own and they keep outlines alive after the shared cache lets them go. An
/// outline above a quarter of it is read from the shared cache each time.
const MAX_LOCAL_GLYPH_POINTS: usize = MAX_SHAPED_POINTS / 16;

thread_local! {
    static LOCAL: RefCell<Local> = RefCell::new(Local::default());
}

/// `f` on this thread's cache, emptied first when lookups changed since it was filled.
fn local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        let generation = lookup_generation();
        if l.generation != generation {
            *l = Local { generation, ..Local::default() };
        }
        f(&mut l)
    })
}

/// A face of an installed (or registered) font by file name or family name. Stroke-font names
/// (".shx", empty) return `None`.
pub fn find(name: &str) -> Option<Face> {
    if let Some(r) = local(|l| l.find.get(name).cloned()) {
        return r;
    }
    let seen = lookup_generation();
    let r = find_shared(name);
    keep(seen, |l| {
        if l.find.len() >= MAX_LOCAL {
            l.find.clear();
        }
        l.find.insert(name.to_string(), r.clone());
    });
    r
}

/// [`find`] through the shared table.
fn find_shared(name: &str) -> Option<Face> {
    let k = key(name);
    if is_stroke_name(&k) {
        return None;
    }
    let mut g = lock();
    if let Some(r) = g.resolved.get(&k) {
        return r.clone();
    }
    let r = g.lookup(&k);
    if g.resolved.len() >= MAX_CACHED_NAMES {
        g.resolved.clear();
    }
    g.resolved.insert(k, r.clone());
    r
}

/// The installed font file with this stem (`DejaVuSans`, `NotoSansCJK-Regular`; case and an
/// extension don't matter), wherever the system keeps its fonts. A font compiled in from
/// craft-fonts is no file and gives `None`.
pub fn installed_font_path(stem: &str) -> Option<PathBuf> {
    match lock().paths.get(&key(stem))? {
        Source::File(p) => Some(p.clone()),
        Source::Static(_) => None,
    }
}

/// Every installed font file with one of these stems (as [`installed_font_path`] takes them):
/// those in the user's font folders first, then wherever the system keeps its fonts, each in
/// search order. The font table keeps one file per stem, the one [`installed_font_path`] gives;
/// this also lists the files with the same stem in other folders, for a caller whose first file
/// lacks the letters it needs. It walks the font folders again, so it is for that rare case.
#[cfg(not(target_arch = "wasm32"))]
pub fn installed_font_files(stems: &[&str]) -> Vec<PathBuf> {
    let keys: Vec<String> = stems.iter().map(|s| key(s)).collect();
    let mut out = files_with_stems(&user_dirs(), true, &keys);
    out.extend(files_with_stems(&system_font_dirs(), false, &keys));
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The web build has no font files.
#[cfg(target_arch = "wasm32")]
pub fn installed_font_files(_stems: &[&str]) -> Vec<PathBuf> {
    Vec::new()
}

struct Prefs {
    alt: String,
    fallback: Vec<String>,
}

fn prefs() -> MutexGuard<'static, Prefs> {
    static P: Mutex<Prefs> = Mutex::new(Prefs { alt: String::new(), fallback: Vec::new() });
    P.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held for the whole of every unit test that sets FONTALT or FONTFALLBACK and reads them back.
/// The preferences are one process-wide value, and `cargo test` runs tests in parallel, so the
/// per-call lock in [`prefs`] does not stop another test from changing a value in between.
#[cfg(test)]
pub(crate) static PREFS_TEST_LOCK: Mutex<()> = Mutex::new(());

/// A font name setting: trimmed, capped, "." = none.
fn clean_name(s: &str) -> String {
    let s = s.trim();
    if s == "." { String::new() } else { s.chars().take(255).collect() }
}

fn split_list(s: &str) -> Vec<String> {
    s.split([',', ';']).map(clean_name).filter(|n| !n.is_empty()).take(16).collect()
}

/// FONTALT: the font used for a text style font that can't be found. Empty = the built-in
/// stroke font.
pub fn font_alt() -> String {
    if let Some(a) = local(|l| l.alt.clone()) {
        return a;
    }
    let seen = lookup_generation();
    let a = prefs().alt.clone();
    keep(seen, |l| l.alt = Some(a.clone()));
    a
}

/// Set FONTALT ("" or "." clears it). The value it has already changes nothing, so nothing is
/// drawn again for it.
pub fn set_font_alt(name: &str) {
    let name = clean_name(name);
    // Held until the change is counted, so another thread that sees the value also sees the count.
    let mut prefs = prefs();
    if prefs.alt != name {
        prefs.alt = name;
        changed();
    }
}

/// The TrueType font FONTALT's font `name` means. It may be the full path of a font file: its file
/// name is looked up among the fonts CADCraft found, as SHX fonts are, and nothing is read from
/// the path itself, which a script or an AutoLISP routine can set to any folder.
pub(crate) fn find_alt(name: &str) -> Option<Face> {
    let native = std::path::Path::new(name).file_name().and_then(|n| n.to_str());
    find(name)
        .or_else(|| native.filter(|&file| file != name).and_then(find))
        .or_else(|| file_name(name).filter(|&file| Some(file) != native).and_then(find))
}

/// The file name of `name` when it is a path, of any system.
fn file_name(name: &str) -> Option<&str> {
    name.rsplit_once(['/', '\\']).map(|(_, file)| file)
}

/// The fonts FONTALT names that CADCraft doesn't find, so they replace nothing. Its second name,
/// after a comma, replaces big fonts, which only an SHX font does.
pub fn missing_font_alt() -> Vec<String> {
    let alt = font_alt();
    let (main, big) = alt.split_once(',').map_or((alt.as_str(), ""), |(main, big)| (main.trim(), big.trim()));
    let main_found = available(main) || find_alt(main).is_some();
    let big_found = big.is_empty() || crate::shx::find(big).is_some();
    [(main, main_found), (big, big_found)].into_iter().filter(|(_, found)| !found).map(|(name, _)| name.to_string()).collect()
}

/// FONTFALLBACK: fonts tried first for characters a text's font lacks, comma-separated.
pub fn fallback_fonts() -> String {
    prefs().fallback.join(", ")
}

/// Set FONTFALLBACK from a comma- or semicolon-separated list ("" or "." clears it). The list it
/// has already changes nothing, as for [`set_font_alt`].
pub fn set_fallback_fonts(list: &str) {
    let list = split_list(list);
    let mut prefs = prefs();
    if prefs.fallback != list {
        prefs.fallback = list;
        changed();
    }
}

/// Characters worth a fallback search (not spaces, controls or private-use code points).
fn wants_fallback(c: char) -> bool {
    let u = u32::from(c);
    !(c.is_whitespace() || c.is_control() || (0xE000..=0xF8FF).contains(&u) || u >= 0xF_0000 || (u & 0xFFFE) == 0xFFFE)
}

/// A face that has `c`, for text whose own font lacks it: FONTFALLBACK fonts, then FONTALT,
/// then installed fonts (wide-coverage CJK fonts first). Bounded and cached.
pub fn fallback_for(c: char) -> Option<Face> {
    if !wants_fallback(c) {
        return None;
    }
    if let Some(r) = local(|l| l.fallback.get(&c).cloned()) {
        return r;
    }
    let seen = lookup_generation();
    let r = fallback_shared(c);
    keep(seen, |l| {
        if l.fallback.len() >= MAX_LOCAL {
            l.fallback.clear();
        }
        l.fallback.insert(c, r.clone());
    });
    r
}

/// [`fallback_for`] through the shared tables.
fn fallback_shared(c: char) -> Option<Face> {
    let (list, alt) = {
        let p = prefs();
        (p.fallback.clone(), p.alt.clone())
    };
    if let Some(f) = list.iter().filter_map(|n| find(n)).chain(std::iter::once_with(|| find_alt(&alt)).flatten()).find(|f| f.has_glyph(c)) {
        return Some(f);
    }
    let mut g = lock();
    let i = g.search_fallback(c)?;
    g.fallback.faces.get(i).cloned()
}

/// A glyph outline in font units (at 1000 units per em), flattened, plus its advance and the
/// font's cap height.
#[derive(Default)]
pub(crate) struct GlyphOutline {
    pub(crate) contours: Arc<[Vec<Vec2>]>,
    pub(crate) points: usize,
    /// The extent of `contours`, found once as the outline is built (empty when it has none).
    bounds: Bounds2,
    pub(crate) advance: f64,
    pub(crate) cap: f64,
    /// The font maps the character (false: the missing-glyph shape).
    mapped: bool,
    /// Its glyph id and face, for output that keeps text as text ([`crate::TextGlyph`]).
    gid: u32,
    face: Option<Face>,
}

/// A glyph by character (through the face's character map) or by glyph id (shaper output).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum GlyphKey {
    Char(char),
    Id(u32),
}

/// Cached glyph outlines keyed by (font bytes address, length, face, glyph). Fonts live for the
/// whole process in the font table, so the address identifies them. A read-write lock: display
/// lists are built on all cores and nearly every lookup is a hit, which a mutex serialized.
type GlyphCacheKey = (usize, usize, u32, GlyphKey);
#[derive(Default)]
struct GlyphCache {
    glyphs: HashMap<GlyphCacheKey, Arc<GlyphOutline>>,
    points: usize,
}

/// Return the process-wide outline cache whose retained glyph and point counts are bounded during insertion.
fn glyph_cache() -> &'static RwLock<GlyphCache> {
    static C: OnceLock<RwLock<GlyphCache>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(GlyphCache::default()))
}

const MAX_CACHED_GLYPHS: usize = 40_000;
const UPEM: f32 = 1000.0;

#[derive(Default)]
struct Pen {
    contours: Vec<Vec<Vec2>>,
    cur: Vec<Vec2>,
    points: usize,
    truncated: bool,
}

const MAX_OUTLINE_POINTS: usize = 65_536;

impl Pen {
    /// Append one flattened outline point, discarding all contours if the per-glyph point limit is exceeded.
    fn push(&mut self, point: Vec2) {
        if self.truncated {
            return;
        }
        if self.points == MAX_OUTLINE_POINTS {
            // An incomplete contour is not safe to fill; retain only the advance for this glyph.
            self.truncated = true;
            self.cur.clear();
            self.contours.clear();
            return;
        }
        self.points += 1;
        self.cur.push(point);
    }

    fn pt(x: f32, y: f32) -> Vec2 {
        Vec2::new(f64::from(x), f64::from(y))
    }
    /// Close and retain a nondegenerate contour only if its closing point also fits the outline budget.
    fn flush(&mut self) {
        if self.cur.len() > 2 {
            if let (Some(f), Some(l)) = (self.cur.first().copied(), self.cur.last().copied())
                && f != l
            {
                self.push(f);
            }
            if !self.truncated {
                self.contours.push(std::mem::take(&mut self.cur));
            }
        } else {
            self.cur.clear();
        }
    }
}

impl OutlinePen for Pen {
    /// Finish the preceding contour and begin a new one through the budgeted point writer.
    fn move_to(&mut self, x: f32, y: f32) {
        self.flush();
        self.push(Self::pt(x, y));
    }
    /// Append a line endpoint through the budgeted point writer.
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Self::pt(x, y));
    }
    /// Flatten a quadratic segment into six samples, charging each retained point to the glyph budget.
    fn quad_to(&mut self, cx0: f32, cy0: f32, end_x: f32, end_y: f32) {
        let start = self.cur.last().copied().unwrap_or_default();
        let control = Self::pt(cx0, cy0);
        let end = Self::pt(end_x, end_y);
        for step in 1..=6 {
            let ratio = f64::from(step) / 6.0;
            let inverse_ratio = 1.0 - ratio;
            self.push(start * (inverse_ratio * inverse_ratio) + control * (2.0 * inverse_ratio * ratio) + end * (ratio * ratio));
        }
    }
    /// Flatten a cubic segment into eight samples, charging each retained point to the glyph budget.
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, end_x: f32, end_y: f32) {
        let start = self.cur.last().copied().unwrap_or_default();
        let c0 = Self::pt(cx0, cy0);
        let c1 = Self::pt(cx1, cy1);
        let end = Self::pt(end_x, end_y);
        for step in 1..=8 {
            let ratio = f64::from(step) / 8.0;
            let inverse_ratio = 1.0 - ratio;
            self.push(
                start * (inverse_ratio * inverse_ratio * inverse_ratio)
                    + c0 * (3.0 * inverse_ratio * inverse_ratio * ratio)
                    + c1 * (3.0 * inverse_ratio * ratio * ratio)
                    + end * (ratio * ratio * ratio),
            );
        }
    }
    fn close(&mut self) {
        self.flush();
    }
}

/// How far below the baseline a face reaches, as a fraction of the text height (which is the
/// face's cap height): its descent over its cap height. A bottom-justified text's alignment
/// point is there, as `AutoCAD` places it (#2229). `None` when the face has no usable descent.
pub fn descent_ratio(face: &Face) -> Option<f64> {
    let f = face.font()?;
    let descent = -f64::from(f.metrics(Size::new(UPEM), LocationRef::default()).descent);
    let r = descent / cached_cap_height(face, &f);
    // The bound is on the descent itself (two ems is nonsense), not on its ratio to the cap
    // height: a short "A" makes a sound descent a large ratio, and the glyphs are scaled by that
    // same cap height.
    (r.is_finite() && r > 0.0 && descent < 2.0 * f64::from(UPEM)).then_some(r)
}

/// Cap heights the installation pins for metric-compatible substitutes, from `CADCRAFT_CAP_HEIGHT`
/// (`LiberationSans=715.8;LiberationSans-Bold=715.8`): a substitute keeps the advance widths of
/// the font it stands in for but not its cap height, so scaling by the substitute's own OS/2
/// value draws text the size of the substitute, not of the requested font. Each entry names a
/// substitute's PostScript name and the cap height to give it, in font units at 1000 per em: the
/// height of the "A" of the font it replaces, not of its own.
fn cap_height_overrides() -> &'static HashMap<String, f64> {
    static OVERRIDES: OnceLock<HashMap<String, f64>> = OnceLock::new();
    OVERRIDES.get_or_init(|| parse_cap_height_overrides(&std::env::var("CADCRAFT_CAP_HEIGHT").unwrap_or_default()))
}

/// Parse a `Name=height;…` list; entries without a name or with a height below 1 unit or not
/// finite are dropped (a font's own cap height is never taken below 1 either: a tiny one would
/// scale its glyphs past any drawing's extent). Names are matched normalised, like family names.
fn parse_cap_height_overrides(spec: &str) -> HashMap<String, f64> {
    spec.split(';')
        .filter_map(|entry| {
            let (name, height) = entry.split_once('=')?;
            let height: f64 = height.trim().parse().ok()?;
            (height.is_finite() && height >= 1.0 && !name.trim().is_empty()).then(|| (norm(name.trim()), height))
        })
        .collect()
}

/// A contour that encloses less area than this (font units squared, at 1000 units per em) is not
/// part of a glyph's drawn shape: a hairline or a degenerate path (collinear points) encloses
/// none. One unit squared is a sliver a thousandth of an em wide and an em long at most; the
/// `f32` outline coordinates cannot add more error than a fraction of that to a real zero.
const MIN_CONTOUR_AREA: f64 = 1.0;

/// The signed area of a closed contour (shoelace formula), which is zero for a contour that
/// encloses nothing.
fn contour_area(c: &[Vec2]) -> f64 {
    let Some(&last) = c.last() else { return 0.0 };
    let (sum, _) = c.iter().fold((0.0, last), |(sum, prev), &p| (sum + prev.x * p.y - p.x * prev.y, p));
    sum / 2.0
}

/// How high the outline of "A" reaches above the baseline, in font units at 1000 units per em:
/// the top of the contours that enclose an area, so a stray zero-area contour above the letter
/// does not count (that is not the `glyf` `yMax`). `None` when the face has no "A", it draws
/// nothing, or the outline is too big to keep. Curves are flattened like every outline here, so
/// an apex that is not an on-curve point is read a little below its true top by the flattening
/// error, and the text is drawn from the same flattened outline, so its "A" still comes out exactly
/// the text height. A contour that crosses itself and nets out to no area (a figure eight) counts
/// as having none.
fn a_outline_top(f: &FontRef) -> Option<f64> {
    let gid = f.charmap().map('A')?;
    let mut pen = Pen::default();
    f.outline_glyphs().get(gid)?.draw(DrawSettings::unhinted(Size::new(UPEM), LocationRef::default()), &mut pen).ok()?;
    pen.flush();
    let top = pen.contours.iter().filter(|c| contour_area(c).abs() >= MIN_CONTOUR_AREA).flatten().map(|p| p.y).reduce(f64::max)?;
    (top.is_finite() && top > 0.0).then_some(top)
}

/// Cap height of a font in font units at 1000 units per em, which is what a text's height is:
/// the value `CADCRAFT_CAP_HEIGHT` pins for this font's PostScript name, else the top of the
/// outline of its "A" (#4123), else the OS/2 value, else the
/// height of its "H", else an estimate from the ascent.
fn cap_height(f: &FontRef) -> f64 {
    let named = f.localized_strings(skrifa::string::StringId::POSTSCRIPT_NAME).next().map(|s| norm(&s.to_string()));
    if let Some(height) = named.as_deref().and_then(|n| cap_height_overrides().get(n)) {
        return *height;
    }
    if let Some(top) = a_outline_top(f) {
        return top.max(1.0);
    }
    let metrics = f.metrics(Size::new(UPEM), LocationRef::default());
    let measured = || {
        let gid = f.charmap().map('H')?;
        let b = f.glyph_metrics(Size::new(UPEM), LocationRef::default()).bounds(gid)?;
        Some(b.y_max).filter(|y| y.is_finite() && *y > 0.0)
    };
    let cap = metrics.cap_height.filter(|c| c.is_finite() && *c > 0.0).or_else(measured).unwrap_or(metrics.ascent * 0.72);
    f64::from(cap).max(1.0)
}

/// `cap_height` of `face`, computed once per face: it draws the outline of "A", which every
/// glyph of the face would otherwise repeat. Keyed like the glyph cache; each entry holds the font
/// bytes, so their address cannot be reused by another font while the entry stands. The few
/// faces a drawing uses stay far below the bound.
fn cached_cap_height(face: &Face, f: &FontRef) -> f64 {
    const MAX_FACES: usize = 4096;
    type Caps = HashMap<(usize, usize, u32), (Arc<Vec<u8>>, f64)>;
    static CAPS: OnceLock<RwLock<Caps>> = OnceLock::new();
    let caps = CAPS.get_or_init(Default::default);
    let key = (face.bytes.as_ptr() as usize, face.bytes.len(), face.index);
    if let Some((_, cap)) = caps.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return *cap;
    }
    let cap = cap_height(f);
    let mut caps = caps.write().unwrap_or_else(PoisonError::into_inner);
    if caps.len() >= MAX_FACES {
        caps.clear();
    }
    caps.insert(key, (face.bytes.clone(), cap));
    cap
}

/// The outline of `c` in `face` (its missing-glyph shape when unmapped; empty when the face
/// doesn't parse).
pub(crate) fn glyph(face: &Face, c: char) -> Arc<GlyphOutline> {
    outline(face, GlyphKey::Char(c))
}

/// The outline of glyph `gid` of `face` (as a shaper returns it); its advance is the font's
/// nominal one.
pub(crate) fn glyph_by_id(face: &Face, gid: u32) -> Arc<GlyphOutline> {
    outline(face, GlyphKey::Id(gid))
}

/// Closed, flattened contours of a glyph at 1000 font units per em. Shared with the outline
/// cache so renderers can tessellate once before applying each occurrence's affine placement.
pub fn glyph_contours(face: &Face, gid: u16) -> Arc<[Vec<Vec2>]> {
    glyph_by_id(face, u32::from(gid)).contours.clone()
}

/// The extent of [`glyph_contours`] in the same font units (empty for a glyph without ink), so
/// renderers can test a placement against a view without visiting the outline's points.
pub fn glyph_bounds(face: &Face, gid: u16) -> Bounds2 {
    glyph_by_id(face, u32::from(gid)).bounds
}

/// Load or build a glyph outline with bounded flattening, retaining its advance even when contours are discarded.
/// Cache insertion clears existing entries when the glyph-count or aggregate point allowance would be exceeded.
fn outline(face: &Face, k: GlyphKey) -> Arc<GlyphOutline> {
    let key = (face.bytes.as_ptr() as usize, face.bytes.len(), face.index, k);
    if let Some(g) = local(|l| l.glyphs.get(&key).cloned()) {
        return g;
    }
    let g = outline_shared(face, key);
    local(|l| l.keep_glyph(key, &g));
    g
}

impl Local {
    /// Keep an outline in front of the shared cache, within [`MAX_LOCAL`] entries and
    /// [`MAX_LOCAL_GLYPH_POINTS`] points (started over when either would be passed); an outline
    /// above a quarter of the points isn't kept.
    fn keep_glyph(&mut self, key: GlyphCacheKey, g: &Arc<GlyphOutline>) {
        if g.points > MAX_LOCAL_GLYPH_POINTS / 4 {
            return;
        }
        if self.glyphs.len() >= MAX_LOCAL || self.glyph_points.saturating_add(g.points) > MAX_LOCAL_GLYPH_POINTS {
            self.glyphs.clear();
            self.glyph_points = 0;
        }
        if self.glyphs.insert(key, g.clone()).is_none() {
            self.glyph_points = self.glyph_points.saturating_add(g.points);
        }
    }
}

/// Most faces whose hint-reliance is remembered; the memory is emptied when it would pass this.
const MAX_TRICKY_FACES: usize = 64;

/// A face's hinting instance, when its outlines are only right hinted, remembered by face.
type TrickyEntry = (std::sync::Weak<Vec<u8>>, u32, Option<Arc<skrifa::outline::HintingInstance>>);

/// The hinting instance for `face` at [`UPEM`] when the face is hint-reliant (FreeType calls
/// these "tricky": DFKai-SB, MingLiU and other older CJK fonts build characters from parts that
/// only their hinting program puts in place), run through the TrueType interpreter as the font
/// expects. `None` for every other face, which is drawn unhinted as before. Finding out reads the
/// name table and may checksum tables, so the answer is kept per face.
fn tricky_hinting(face: &Face, outlines: &skrifa::outline::OutlineGlyphCollection) -> Option<Arc<skrifa::outline::HintingInstance>> {
    use skrifa::outline::{Engine, HintingInstance, HintingOptions, Target};
    static SEEN: OnceLock<Mutex<Vec<TrickyEntry>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Mutex::default);
    let same = |(bytes, index, _): &TrickyEntry| *index == face.index && bytes.upgrade().is_some_and(|b| Arc::ptr_eq(&b, &face.bytes));
    if let Some((_, _, h)) = seen.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|e| same(e)) {
        return h.clone();
    }
    let hinting = outlines
        .require_interpreter()
        .then(|| {
            HintingInstance::new(
                outlines,
                Size::new(UPEM),
                LocationRef::default(),
                HintingOptions { engine: Engine::Interpreter, target: Target::Mono },
            )
            .ok()
        })
        .flatten()
        .map(Arc::new);
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    seen.retain(|(bytes, _, _)| bytes.strong_count() > 0);
    if seen.len() >= MAX_TRICKY_FACES {
        seen.clear();
    }
    seen.push((Arc::downgrade(&face.bytes), face.index, hinting.clone()));
    hinting
}

/// [`outline`] through the shared cache.
fn outline_shared(face: &Face, key: GlyphCacheKey) -> Arc<GlyphOutline> {
    let k = key.3;
    if let Some(g) = glyph_cache().read().unwrap_or_else(PoisonError::into_inner).glyphs.get(&key) {
        return g.clone();
    }
    let Some(f) = face.font() else { return Arc::new(GlyphOutline { cap: 1.0, ..Default::default() }) };
    let mapped = match k {
        GlyphKey::Char(c) => f.charmap().map(c),
        GlyphKey::Id(id) => Some(GlyphId::new(id)),
    };
    let gid = mapped.unwrap_or_default();
    let mut pen = Pen::default();
    let outlines = f.outline_glyphs();
    if let Some(g) = outlines.get(gid) {
        // Hint-reliant ("tricky") faces such as DFKai-SB and MingLiU place a glyph's strokes with
        // their hinting program: drawn unhinted, the parts of a character land in the wrong place.
        let drawn = tricky_hinting(face, &outlines).is_some_and(|h| g.draw(DrawSettings::hinted(&h, true), &mut pen).is_ok());
        if !drawn {
            pen = Pen::default();
            let _ = g.draw(DrawSettings::unhinted(Size::new(UPEM), LocationRef::default()), &mut pen);
        }
        pen.flush();
    }
    let advance = f64::from(f.glyph_metrics(Size::new(UPEM), LocationRef::default()).advance_width(gid).unwrap_or(UPEM * 0.5));
    let (cap, mapped, gid) = (cached_cap_height(face, &f), mapped.is_some(), gid.to_u32());
    let points = pen.contours.iter().map(Vec::len).sum();
    let bounds = Bounds2::from_points(pen.contours.iter().flatten().copied());
    let g = Arc::new(GlyphOutline { points, bounds, contours: pen.contours.into(), advance, cap, mapped, gid, face: Some(face.clone()) });
    let mut cache = glyph_cache().write().unwrap_or_else(PoisonError::into_inner);
    if cache.glyphs.len() >= MAX_CACHED_GLYPHS || cache.points.saturating_add(points) > MAX_SHAPED_POINTS {
        cache.glyphs.clear();
        cache.points = 0;
    }
    if let Some(old) = cache.glyphs.insert(key, g.clone()) {
        cache.points -= old.points;
    }
    cache.points += points;
    g
}

/// The outline of `c` from a fallback font, if any installed font has it.
pub(crate) fn fallback_glyph(c: char) -> Option<Arc<GlyphOutline>> {
    let f = fallback_for(c)?;
    Some(glyph(&f, c)).filter(|g| g.mapped)
}

/// The glyph of `c` in `face`, or from a fallback font when `face` lacks it, and the character
/// it shows: a character the face lacks is one of its [`crate::substitutes`] in the face when it
/// has one, before a fallback font is tried.
fn glyph_or_fallback(face: &Face, c: char, fallback: &dyn Fn(char) -> Option<Face>) -> (Arc<GlyphOutline>, char) {
    let g = glyph(face, c);
    if g.mapped || c.is_whitespace() {
        return (g, c);
    }
    if let Some(s) = crate::substitutes(c).iter().copied().find(|&s| face.has_glyph(s)) {
        return (glyph(face, s), s);
    }
    (fallback(c).map(|f| glyph(&f, c)).filter(|fg| fg.mapped).unwrap_or(g), c)
}

/// Advance of `c` drawn as `g`, or by the stroke font when no font has it.
fn advance(g: &GlyphOutline, c: char, h: f64, wf: f64) -> f64 {
    let stand_in = if g.mapped { None } else { crate::stroke_stand_in_advance(c, h, wf) };
    stand_in.unwrap_or(g.advance * h / g.cap * wf)
}

/// The [`crate::TextGlyph`] of a glyph placed like [`place_glyph`] does (its outline index is
/// set when it is added). `None` for the missing-glyph shape.
pub(crate) fn text_glyph(g: &GlyphOutline, c: char, x: f64, h: f64, wf: f64, shear: f64) -> Option<crate::TextGlyph> {
    // Font units at 1000 per em scale by h / cap.
    text_glyph_at(g, c, Vec2::new(x, 0.0), h / g.cap, wf, shear)
}

/// [`text_glyph`] with the glyph's origin at `origin` and font units scaled by `scale`.
pub(crate) fn text_glyph_at(g: &GlyphOutline, c: char, origin: Vec2, scale: f64, wf: f64, shear: f64) -> Option<crate::TextGlyph> {
    let gid = u16::try_from(g.gid).ok().filter(|_| g.mapped)?;
    let face = g.face.clone()?;
    let em = 1000.0 * scale;
    (em.is_finite() && em > 0.0).then(|| crate::TextGlyph {
        face,
        gid,
        ch: c,
        outline: 0,
        origin,
        x: Vec2::new(em * wf, 0.0),
        y: Vec2::new(em * shear, em),
    })
}

/// Charge source outline points before copying and transforming a glyph.
/// Return `None` without spending fuel when it cannot fit; empty outlines remain valid at zero budget.
pub(crate) fn place_glyph_budgeted(g: &GlyphOutline, x: f64, h: f64, wf: f64, shear: f64, points_left: &mut usize) -> Option<Vec<Vec<Vec2>>> {
    *points_left = points_left.checked_sub(g.points)?;
    Some(place_glyph(g, x, h, wf, shear))
}

/// Contours of a glyph scaled so its font's cap height is `h`, at pen position `x`.
pub(crate) fn place_glyph(g: &GlyphOutline, x: f64, h: f64, wf: f64, shear: f64) -> Vec<Vec<Vec2>> {
    place_glyph_at(g, Vec2::new(x, 0.0), h / g.cap, wf, shear)
}

/// Contours of a glyph with its origin at `origin` and font units scaled by `scale`; the shear
/// slants about the baseline (y = 0).
pub(crate) fn place_glyph_at(g: &GlyphOutline, origin: Vec2, scale: f64, wf: f64, shear: f64) -> Vec<Vec<Vec2>> {
    g.contours
        .iter()
        .map(|ct| {
            ct.iter()
                .map(|p| {
                    let y = origin.y + p.y * scale;
                    Vec2::new(origin.x + p.x * scale * wf + y * shear, y)
                })
                .collect()
        })
        .collect()
}

/// Shape one line with a TrueType face: closed glyph contours grouped per glyph (baseline at
/// y = 0, x from 0) plus `%%u`/`%%o` decorations as strokes. Text height = cap height.
/// Characters the face lacks come from a fallback font, scaled to its own cap height; those no
/// font has are drawn by the stroke font when it has them, at its advance and in
/// [`Shaped::strokes`] rather than [`Shaped::glyphs`], else as the face's missing-glyph shape.
pub fn shape(face: &Face, s: &str, height: f64, width_factor: f64, oblique: f64) -> Option<Shaped> {
    shape_dir(face, s, height, width_factor, oblique, None)
}

/// [`shape`] in the direction `base_rtl` (`None`: that of the line's first strong character).
pub fn shape_dir(face: &Face, s: &str, height: f64, width_factor: f64, oblique: f64, base_rtl: Option<bool>) -> Option<Shaped> {
    shape_dir_with(face, s, height, width_factor, oblique, base_rtl, &fallback_for)
}

/// [`shape_dir`] using a caller-supplied fallback lookup (for isolated tests).
pub(crate) fn shape_dir_with(
    face: &Face,
    s: &str,
    height: f64,
    width_factor: f64,
    oblique: f64,
    base_rtl: Option<bool>,
    fallback: &dyn Fn(char) -> Option<Face>,
) -> Option<Shaped> {
    face.font()?;
    // As in [`crate::shape_stroke_dir`]: a line asked to run right to left takes the bidi path.
    if (crate::complex::needed(s) || base_rtl == Some(true))
        && let Some(sh) = crate::complex::shape_with(Some(face), s, height, width_factor, oblique, base_rtl, fallback)
    {
        return Some(sh);
    }
    let h = if height.is_finite() && height > 0.0 { height } else { 1.0 };
    let wf = if width_factor.is_finite() && width_factor.abs() > 1e-6 { width_factor } else { 1.0 };
    let shear = oblique.tan().clamp(-10.0, 10.0);
    let mut out = Shaped::default();
    let mut spans = Vec::new();
    let mut x = 0.0;
    // Cumulative retained-point budget: a compact CFF/OTF font can expand one glyph into a huge
    // outline, and a short repeated string copies it per occurrence, so cap the total geometry
    // kept in the Shaped result (CWE-400). Advances still accumulate so the width stays sensible.
    let mut points_left: usize = MAX_SHAPED_POINTS;
    for (c, under, over) in crate::decode_controls(s) {
        if crate::bidi::is_format_control(c) {
            continue;
        }
        let (g, shown) = glyph_or_fallback(face, c, fallback);
        if !g.mapped
            && let Some(adv) = crate::draw_stroke_stand_in(&mut out, c, x, h, wf, shear, &mut points_left)
        {
            spans.push((x, x + adv, under, over));
            x += adv;
            continue;
        }
        if !c.is_whitespace()
            && let Some(contours) = place_glyph_budgeted(&g, x, h, wf, shear, &mut points_left)
        {
            // Even an empty mapped glyph needs a valid outline slot for text export.
            out.push_glyph(contours, text_glyph(&g, shown, x, h, wf, shear));
        }
        let adv = advance(&g, c, h, wf);
        spans.push((x, x + adv, under, over));
        x += adv;
    }
    out.strokes.extend(crate::decorations(&spans, h));
    out.width = x;
    Some(out)
}

/// Width of one line set in a TrueType face.
pub fn width(face: &Face, s: &str, height: f64, width_factor: f64) -> Option<f64> {
    width_with(face, s, height, width_factor, &fallback_for)
}

/// [`width`] using a caller-supplied fallback lookup (for isolated tests).
pub(crate) fn width_with(face: &Face, s: &str, height: f64, width_factor: f64, fallback: &dyn Fn(char) -> Option<Face>) -> Option<f64> {
    face.font()?;
    if crate::complex::needed(s)
        && let Some(sh) = crate::complex::shape_with(Some(face), s, height, width_factor, 0.0, None, fallback)
    {
        return Some(sh.width);
    }
    let wf = if width_factor.is_finite() && width_factor.abs() > 1e-6 { width_factor } else { 1.0 };
    Some(
        crate::decode_controls(s)
            .iter()
            .filter(|(c, _, _)| !crate::bidi::is_format_control(*c))
            .map(|(c, _, _)| advance(&glyph_or_fallback(face, *c, fallback).0, *c, height, wf))
            .sum(),
    )
}

/// Lay out one line with a TrueType face: closed glyph contours (baseline at y = 0).
pub fn layout_line(face: &Face, s: &str, height: f64, width_factor: f64, oblique: f64) -> Option<Run> {
    let sh = shape(face, s, height, width_factor, oblique)?;
    let mut strokes: Vec<Vec<Vec2>> = sh.glyphs.into_iter().flatten().collect();
    strokes.extend(sh.strokes);
    Some(Run { strokes, width: sh.width })
}

#[cfg(test)]
mod missing_glyph_tests {
    use super::*;

    /// A character no font has is drawn by the stroke font when it has it (with the stroke
    /// font's advance), else as the face's missing-glyph shape.
    #[test]
    fn stroke_font_draws_what_no_font_has() {
        let missing = GlyphOutline { advance: 500.0, cap: 700.0, ..Default::default() };
        let own = |c: char, g: &GlyphOutline| (advance(g, c, 2.0, 0.5) - g.advance * 2.0 / g.cap * 0.5).abs() < 1e-9;
        assert!((advance(&missing, '\u{2300}', 2.0, 0.5) - crate::char_advance('\u{2300}')).abs() < 1e-9);
        assert!(own('\u{E000}', &missing) && own(' ', &missing));
        let mapped = GlyphOutline { mapped: true, ..missing };
        assert!(own('\u{2300}', &mapped));
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;

    #[test]
    fn font_folders_are_cleaned_and_unknown_shx_names_are_not_available() {
        let long = "x".repeat(MAX_DIR_CHARS + 1);
        let many: Vec<String> = (0..40).map(|i| format!("/fonts/{i}")).collect();
        assert_eq!(clean_dirs(&["  /a ", "", "/a", "/b", long.as_str(), "bad\u{0}dir"]), vec!["/a".to_string(), "/b".to_string()]);
        assert_eq!(clean_dirs(&many).len(), MAX_FONT_DIRS);
        assert!(!available("gost_cadcraft.shx"));
        assert!(available("txt.shx") && available("SIMPLEX.SHX"), "the built-in stroke font stands in for these");
        assert!(available(""));
        assert!(available(crate::BUILTIN_FONT));
    }

    /// A `name` table record: platform, encoding, language, name id, the string's bytes as stored.
    type Record = (u16, u16, u16, u16, Vec<u8>);

    /// A font file holding only a `name` table with `records`, which is all reading names parses.
    fn font_with_names(records: &[Record]) -> Vec<u8> {
        let count = u16::try_from(records.len()).unwrap();
        let mut name: Vec<u8> = [0, count, 6 + 12 * count].into_iter().flat_map(u16::to_be_bytes).collect();
        let mut strings = Vec::new();
        for (platform, encoding, language, id, text) in records {
            let (len, offset) = (u16::try_from(text.len()).unwrap(), u16::try_from(strings.len()).unwrap());
            name.extend([*platform, *encoding, *language, *id, len, offset].into_iter().flat_map(u16::to_be_bytes));
            strings.extend_from_slice(text);
        }
        name.extend(strings);
        // TrueType table directory with one table record; the table follows at byte 28.
        let mut font = 0x0001_0000u32.to_be_bytes().to_vec();
        font.extend([1u16, 16, 0, 0].into_iter().flat_map(u16::to_be_bytes));
        font.extend(b"name");
        font.extend([0, 28, u32::try_from(name.len()).unwrap()].into_iter().flat_map(u32::to_be_bytes));
        font.extend(name);
        font
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    /// Reading a user font's names for a list keeps none of its bytes and uses none of the load
    /// budget. The font file is written here, so the check does not depend on which fonts are
    /// installed. (Font folders themselves are process-wide: `tests/ttf_font_folders.rs`.)
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reading_a_user_fonts_names_keeps_no_font_bytes() {
        /// A folder of this test's own, made here so nothing else put it there first, and removed
        /// with the font in it when the test ends, also when it fails.
        struct TestDir(std::path::PathBuf);
        impl Drop for TestDir {
            /// Removes the folder and all it holds.
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let mut attempt = 0u32;
        let dir = loop {
            let dir = std::env::temp_dir().join(format!("cadcraft-face-names-{}-{attempt}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => break TestDir(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(e) => panic!("{}: {e}", dir.display()),
            }
        };
        let path = dir.0.join("face.ttf");
        std::fs::write(&path, font_with_names(&[(3, 1, 0x409, 1, utf16("Face Family"))])).unwrap();
        let mut db = Db::default();
        db.user.insert("face".into());
        db.paths.insert("face".into(), Source::File(path));
        let family = db.face_names("face").and_then(|n| n.family.clone());
        assert_eq!(family.as_deref(), Some("Face Family"), "the names are read from the file");
        assert!(db.files.is_empty() && db.loaded_bytes == 0);
    }

    /// A family name is read past name records that read as blank: an empty Unicode-platform
    /// record before the Mac and Windows names (the shape of some installed fonts), or a Mac name
    /// in Shift-JIS, which is not decoded.
    #[test]
    fn a_family_name_is_read_past_blank_name_records() {
        let family = |records: &[Record]| faces(&Arc::new(font_with_names(records))).first().and_then(Face::family_name);
        let empty = (0, 0, 0, 1, Vec::new());
        let mac = (1, 0, 0, 1, b"Face Family".to_vec());
        let windows = (3, 1, 0x409, 1, utf16("Face Family"));
        assert_eq!(family(&[empty.clone(), mac, windows.clone()]).as_deref(), Some("Face Family"));
        // Fullwidth "MS" in Shift-JIS: Mac platform 1, Japanese encoding 1, language 11.
        let sjis = |id| (1, 1, 11, id, vec![0x82, 0x6C, 0x82, 0x72]);
        assert_eq!(family(&[sjis(1), windows]).as_deref(), Some("Face Family"));
        // The typographic family still comes first when its first record reads as blank.
        let typographic = [empty.clone(), sjis(16), (3, 1, 0x409, 1, utf16("Face")), (3, 1, 0x409, 16, utf16("Face Family"))];
        assert_eq!(family(&typographic).as_deref(), Some("Face Family"));
        assert_eq!(family(&[empty, (1, 0, 0, 1, b"  ".to_vec()), sjis(1)]), None, "no name that can be read");
    }

    /// One unreadable user font file with the family does not stop the search: the next file
    /// that has the family is still read.
    #[test]
    fn an_unreadable_user_font_does_not_end_the_family_search() {
        let mut db = Db::default();
        let names = || Arc::new(FaceNames { family: Some("Foo".into()), faces: vec![vec!["foo".into()]] });
        for stem in ["a", "b"] {
            db.user.insert(stem.into());
            db.face_names.insert(stem.into(), names());
        }
        // "a" has no file left on disk; "b" can be read.
        db.paths.insert("b".into(), Source::Static(b"not a font"));
        let _ = db.user_family("Foo");
        assert!(db.files.contains_key("b"), "the second file with the family was tried");
    }

    /// A face found by family name is loaded within the font-byte budget: once it is used up,
    /// none is read past it (#2316 review).
    #[test]
    fn a_family_search_keeps_to_the_load_budget() {
        let mut db = Db::default();
        db.user.insert("b".into());
        db.face_names.insert("b".into(), Arc::new(FaceNames { family: Some("Foo".into()), faces: vec![vec!["foo".into()]] }));
        db.paths.insert("b".into(), Source::Static(b"not a font"));
        db.loaded_bytes = MAX_LOADED_BYTES;
        assert!(db.user_family("Foo").is_none());
        assert!(db.files.is_empty(), "nothing read past the budget");
    }

    /// Linked font folders are followed, and a circle of links reads each folder once.
    #[cfg(unix)]
    #[test]
    fn linked_font_folders_are_followed_once() {
        let root = std::env::temp_dir().join(format!("cadcraft-fontlinks-{}", std::process::id()));
        let real = root.join("real");
        let _ = std::fs::create_dir_all(&real);
        let Ok(()) = std::fs::write(real.join("LinkedFace.ttf"), b"x") else { return };
        let _ = std::fs::write(real.join("linked.shx"), b"x");
        let _ = std::os::unix::fs::symlink(&real, root.join("link"));
        // A link back up: a circle.
        let _ = std::os::unix::fs::symlink(&root, real.join("up"));
        let found = scan_dirs(&[root.join("link")], true);
        assert!(found.contains_key("linkedface"), "{found:?}");
        assert_eq!(shx_dirs(std::slice::from_ref(&root)).len(), 1, "the folder with the SHX file, once");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Non-regular font entries (such as a FIFO with no writer) are skipped without blocking,
    /// while symlinks to regular font files are still scanned and read.
    #[cfg(unix)]
    #[test]
    fn non_regular_font_entries_are_skipped_without_blocking_and_symlinks_work() {
        struct TestDir(std::path::PathBuf);
        impl Drop for TestDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let mut attempt = 0u32;
        let root = loop {
            let dir = std::env::temp_dir().join(format!("cadcraft-font-fifo-{}-{attempt}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => break TestDir(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(e) => panic!("{}: {e}", dir.display()),
            }
        };
        let real_dir = root.0.join("real");
        let scan_dir = root.0.join("scan");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::create_dir_all(&scan_dir).unwrap();

        let real_font = real_dir.join("RealFace.ttf");
        let bytes = font_with_names(&[(3, 1, 0x409, 1, utf16("Linked Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        std::fs::write(&real_font, bytes).unwrap();
        let linked_font = scan_dir.join("LinkedFace.ttf");
        std::os::unix::fs::symlink(&real_font, &linked_font).unwrap();

        let fifo = scan_dir.join("PipeFace.ttf");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());

        let found = scan_dirs(std::slice::from_ref(&scan_dir), true);
        assert!(!found.contains_key("pipeface"), "FIFO should not be admitted: {found:?}");
        assert!(found.contains_key("linkedface"), "symlink to regular font should be admitted: {found:?}");

        assert!(list::file_faces(&fifo).is_empty(), "direct open of FIFO returns empty without blocking");
        assert!(read_file(&fifo).is_none(), "full read of FIFO returns None without blocking");
        let linked = list::file_faces(&linked_font);
        assert_eq!(linked.len(), 1);
        assert_eq!((linked[0].0, linked[0].1.family.as_str(), linked[0].1.style.as_str()), (0, "Linked Family", "Regular"));
    }

    /// Build a minimal TrueType Collection (`.ttc`) whose faces each carry a `name` table.
    fn ttc_with_faces(face_records: &[&[Record]]) -> Vec<u8> {
        let count = u32::try_from(face_records.len()).unwrap();
        let name_tables: Vec<Vec<u8>> = face_records
            .iter()
            .map(|records| {
                let n = u16::try_from(records.len()).unwrap();
                let mut name: Vec<u8> = [0, n, 6 + 12 * n].into_iter().flat_map(u16::to_be_bytes).collect();
                let mut strings = Vec::new();
                for (platform, encoding, language, id, text) in *records {
                    let (len, offset) = (u16::try_from(text.len()).unwrap(), u16::try_from(strings.len()).unwrap());
                    name.extend([*platform, *encoding, *language, *id, len, offset].into_iter().flat_map(u16::to_be_bytes));
                    strings.extend_from_slice(text);
                }
                name.extend(strings);
                name
            })
            .collect();
        let header_len = 12usize + 4 * face_records.len();
        let dir_len = 28usize; // 12-byte sfnt header + 16-byte single `name` table record
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&1u16.to_be_bytes());
        ttc.extend_from_slice(&0u16.to_be_bytes());
        ttc.extend_from_slice(&count.to_be_bytes());
        for i in 0..face_records.len() {
            let off = u32::try_from(header_len + i * dir_len).unwrap();
            ttc.extend_from_slice(&off.to_be_bytes());
        }
        let mut next_name_off = header_len + face_records.len() * dir_len;
        for tbl in &name_tables {
            ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            ttc.extend([1u16, 16, 0, 0].into_iter().flat_map(u16::to_be_bytes));
            ttc.extend_from_slice(b"name");
            ttc.extend([0u32, u32::try_from(next_name_off).unwrap(), u32::try_from(tbl.len()).unwrap()].into_iter().flat_map(u32::to_be_bytes));
            next_name_off += tbl.len();
        }
        for tbl in &name_tables {
            ttc.extend_from_slice(tbl);
        }
        ttc
    }

    /// Regular beats aliases like Book, registered non-TTF extensions stay preserved in
    /// `installed_fonts`, multi-face `.ttc` collections list and resolve nonzero faces via
    /// `<file>#<index>`, typographic/legacy/full-name lookups work across collections, and
    /// Regular beats a Bold face with a closer stem.
    #[test]
    fn family_index_and_installed_fonts_handle_regular_extensions_and_ttc_faces() {
        // 1. Regular takes precedence over aliases like Book.
        let book = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft Rank Family")), (3, 1, 0x409, 2, utf16("Book"))]);
        let regular = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft Rank Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        register("ccrankbook.ttf", book.clone());
        register("ccrankreg.ttf", regular.clone());
        assert_eq!(find("CADCraft Rank Family").unwrap().bytes.as_slice(), regular.as_slice());
        assert_eq!(find("CADCraft Rank Family Regular").unwrap().bytes.as_slice(), regular.as_slice());
        assert_eq!(find("CADCraft Rank Family Book").unwrap().bytes.as_slice(), book.as_slice());

        // 2. Registered non-TTF extensions (.otf, .otc) are preserved in `installed_fonts`.
        let otf = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft OTF Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        let otc = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft OTC Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        let noext = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft NoExt Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        register("ccsampleotf.OTF", otf);
        register("ccsampleotc.otc", otc);
        register("ccsamplenoext", noext);
        let listed = installed_fonts();
        let entry_file = |fam: &str, style: &str| listed.iter().find(|e| e.family == fam && e.style == style).map(|e| e.file.clone());
        assert_eq!(entry_file("CADCraft OTF Family", "Regular").as_deref(), Some("ccsampleotf.otf"));
        assert_eq!(entry_file("CADCraft OTC Family", "Regular").as_deref(), Some("ccsampleotc.otc"));
        assert_eq!(entry_file("CADCraft NoExt Family", "Regular").as_deref(), Some("ccsamplenoext.ttf"));

        // 3. Multi-face `.ttc` collection lists all faces with `<file>#<index>` for nonzero faces,
        //    and both `find` and `available` resolve the nonzero face unambiguously.
        let face0 = [(3, 1, 0x409, 1, utf16("CADCraft Bundle Other")), (3, 1, 0x409, 2, utf16("Regular"))];
        let face1 = [(3, 1, 0x409, 1, utf16("CADCraft Bundle")), (3, 1, 0x409, 2, utf16("Regular"))];
        register("cadcraftbundle.ttc", ttc_with_faces(&[&face0, &face1]));
        let listed = installed_fonts();
        let find_listed = |fam: &str| listed.iter().find(|e| e.family == fam).map(|e| e.file.clone());
        assert_eq!(find_listed("CADCraft Bundle Other").as_deref(), Some("cadcraftbundle.ttc"));
        let face1_ref = find_listed("CADCraft Bundle").expect("collection face 1 is listed");
        assert_eq!(face1_ref, "cadcraftbundle.ttc#1");
        assert!(available(&face1_ref));
        assert_eq!(find(&face1_ref).expect("nonzero collection face resolves").index, 1);

        // 4. Derived space-free collection candidate checks subfamily rather than returning face 0
        //    (Bold at index 0, Regular at index 1 in `<family>regular.ttc`), while explicit
        //    filename lookup still returns face 0.
        let bold0 = [(3, 1, 0x409, 1, utf16("CADCraft SubTtc")), (3, 1, 0x409, 2, utf16("Bold"))];
        let reg1 = [(3, 1, 0x409, 1, utf16("CADCraft SubTtc")), (3, 1, 0x409, 2, utf16("Regular"))];
        register("cadcraftsubttcregular.ttc", ttc_with_faces(&[&bold0, &reg1]));
        assert_eq!(find("cadcraftsubttcregular.ttc#1").expect("Regular ref resolves").index, 1);
        assert_eq!(find("CADCraft SubTtc Regular").expect("qualified name resolves").index, 1);
        assert_eq!(find("cadcraftsubttcregular.ttc").expect("explicit filename preserves face 0").index, 0);

        // 5. Collection face full-name (ID 4) lookup resolves to face 1 even when a standalone file
        //    has a colliding stem.
        let other_standalone = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft Unrelated")), (3, 1, 0x409, 2, utf16("Regular"))]);
        register("cadcraft colacme regular.ttf", other_standalone);
        let col0 = [(3, 1, 0x409, 1, utf16("CADCraft ColOther")), (3, 1, 0x409, 2, utf16("Regular"))];
        let col1 =
            [(3, 1, 0x409, 1, utf16("CADCraft ColAcme")), (3, 1, 0x409, 2, utf16("Regular")), (3, 1, 0x409, 4, utf16("CADCraft ColAcme Display"))];
        register("cadcraftcolbundle.ttc", ttc_with_faces(&[&col0, &col1]));
        assert_eq!(find("cadcraftcolbundle.ttc#1").expect("collection face resolves").index, 1);
        assert_eq!(find("CADCraft ColAcme Display").expect("full-name lookup on collection face").index, 1);

        // 6. Typographic names (IDs 16/17) group extended families (including localized subfamilies)
        //    while keeping legacy IDs 1/2 as lookup aliases.
        let light = font_with_names(&[
            (3, 1, 0x409, 1, utf16("CADCraft Typo Light")),
            (3, 1, 0x409, 2, utf16("Regular")),
            (3, 1, 0x409, 16, utf16("CADCraft Typo")),
            (3, 1, 0x409, 17, utf16("Light")),
        ]);
        let cjk_sub = font_with_names(&[
            (3, 1, 0x409, 1, utf16("CADCraft Typo")),
            (3, 1, 0x409, 2, utf16("Regular")),
            (3, 1, 0x409, 16, utf16("CADCraft Typo")),
            (3, 1, 0x0804, 17, utf16("中黑")),
        ]);
        let reg = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft Typo")), (3, 1, 0x409, 2, utf16("Regular"))]);
        register("cctypolight.ttf", light.clone());
        register("cctypocjk.ttf", cjk_sub);
        register("cctyporeg.ttf", reg);
        let typo_styles: Vec<String> = installed_fonts().into_iter().filter(|e| e.family == "CADCraft Typo").map(|e| e.style).collect();
        assert!(
            typo_styles.iter().any(|s| s == "Light") && typo_styles.iter().any(|s| s == "Regular") && typo_styles.iter().any(|s| s == "中黑"),
            "{typo_styles:?}"
        );
        assert_eq!(find("CADCraft Typo Light").unwrap().bytes.as_slice(), light.as_slice());

        // 7. Known family lookup resolves Regular from the index even when a Bold face has a
        //    more similar file stem.
        let sim_bold = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft SimFam")), (3, 1, 0x409, 2, utf16("Bold"))]);
        let sim_reg = font_with_names(&[(3, 1, 0x409, 1, utf16("CADCraft SimFam")), (3, 1, 0x409, 2, utf16("Regular"))]);
        register("cadcraftsimfam-bold.ttf", sim_bold);
        register("zvendor-r.ttf", sim_reg.clone());
        assert_eq!(find("CADCraft SimFam").unwrap().bytes.as_slice(), sim_reg.as_slice());
    }

    /// Compiled embedded font metadata is only used when the embedded source is active; user disk
    /// overrides and registered-byte overrides replace the compiled family with their own names,
    /// and a disk file replaced after the metadata scan is detected and refreshed once on lookup.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn active_source_replaces_embedded_family_metadata() {
        struct TestDir(std::path::PathBuf);
        impl Drop for TestDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        static EMBEDDED_BYTES: [u8; 12] = [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let embedded = [crate::CraftFont { family: "Compiled Family", style: "Regular", scripts: &["Latn"], bytes: &EMBEDDED_BYTES }];
        let stem = embedded[0].stem();

        // Active embedded source uses compiled metadata.
        let mut db = Db::default();
        db.paths.insert(stem.clone(), Source::Static(&EMBEDDED_BYTES));
        let fams: Vec<&str> = db.ensure_families_with(&embedded).iter().map(|e| e.family.as_str()).collect();
        assert_eq!(fams, vec!["Compiled Family"]);

        // User file override replaces compiled metadata with the file's actual family.
        let mut attempt = 0u32;
        let dir = loop {
            let d = std::env::temp_dir().join(format!("cadcraft-embed-override-{}-{attempt}", std::process::id()));
            match std::fs::create_dir(&d) {
                Ok(()) => break TestDir(d),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(e) => panic!("{}: {e}", d.display()),
            }
        };
        let user_path = dir.0.join(format!("{stem}.ttf"));
        let user_bytes = font_with_names(&[(3, 1, 0x409, 1, utf16("User Override Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        std::fs::write(&user_path, &user_bytes).unwrap();
        let mut db_user = Db::default();
        db_user.paths.insert(stem.clone(), Source::File(user_path));
        let user_fams: Vec<&str> = db_user.ensure_families_with(&embedded).iter().map(|e| e.family.as_str()).collect();
        assert_eq!(user_fams, vec!["User Override Family"]);

        // Registered bytes override replaces compiled metadata even while Static remains in paths.
        let reg_bytes = font_with_names(&[(3, 1, 0x409, 1, utf16("Registered Override Family")), (3, 1, 0x409, 2, utf16("Regular"))]);
        let mut db_reg = Db::default();
        db_reg.paths.insert(stem.clone(), Source::Static(&EMBEDDED_BYTES));
        db_reg.files.insert(stem.clone(), Arc::new(reg_bytes));
        db_reg.registered.insert(stem);
        let reg_fams: Vec<&str> = db_reg.ensure_families_with(&embedded).iter().map(|e| e.family.as_str()).collect();
        assert_eq!(reg_fams, vec!["Registered Override Family"]);

        // Stale disk file replaced after metadata scan is detected and refreshed on lookup.
        let swap_path = dir.0.join("swapfont.ttf");
        let before = font_with_names(&[(3, 1, 0x409, 1, utf16("Swap Before")), (3, 1, 0x409, 2, utf16("Regular"))]);
        let after = font_with_names(&[(3, 1, 0x409, 1, utf16("Swap After")), (3, 1, 0x409, 2, utf16("Regular"))]);
        std::fs::write(&swap_path, &before).unwrap();
        let mut db_swap = Db::default();
        db_swap.paths.insert("swapfont".into(), Source::File(swap_path.clone()));
        assert_eq!(db_swap.ensure_families_with(&[]).iter().map(|e| e.family.as_str()).collect::<Vec<_>>(), vec!["Swap Before"]);
        std::fs::write(&swap_path, &after).unwrap();
        assert!(db_swap.by_family_table("swap before").is_none(), "replaced file is not returned under stale family");
        assert!(db_swap.by_family_table("swap after").is_some(), "refreshed index resolves the replacement family");
    }

    #[test]
    fn thai_looks_in_thai_fonts_before_the_general_search() {
        // Letters, vowels, tone marks and digits: the general search loads a bounded number of
        // files with the CJK fonts first, none of which has Thai.
        for c in ['\u{0E01}', '\u{0E33}', '\u{0E34}', '\u{0E4C}', '\u{0E50}'] {
            assert!(script_fallback(c).contains(&"notosansthai"), "{c}");
        }
        assert!(script_fallback('a').is_empty() && script_fallback('\u{0E80}').is_empty());
        // Windows, macOS and Linux each ship one of them under these file names.
        let stems: Vec<String> = ["LeelawUI", "Thonburi", "Loma", "msyh"].map(norm).to_vec();
        assert!(stems.iter().filter(|s| THAI_FALLBACK.iter().any(|p| s.contains(p))).count() == 3);
        // The faces Thai drawings are laid out with come first, then IBM Plex Sans Thai (an
        // installed file or the craft-fonts face, both under this stem), then the others; regular
        // weights before bold.
        let stems: Vec<String> =
            ["notosansthai-regular", "ibmplexsansthai-bold", "ibmplexsansthai-regular", "msyh", "cordiab", "cordia", "ibmplexsansthailooped-regular"]
                .map(String::from)
                .to_vec();
        assert_eq!(
            script_candidates(&stems, THAI_FALLBACK),
            ["cordia", "cordiab", "ibmplexsansthai-regular", "ibmplexsansthailooped-regular", "notosansthai-regular", "ibmplexsansthai-bold"]
        );
        // A text style naming the family looks in its regular file first, not the Latin Plex
        // Sans or the looped or bold variants.
        let stems: Vec<String> = ["ibmplexsans-regular", "ibmplexsansthai-bold", "ibmplexsansthailooped-regular", "ibmplexsansthai-regular", "arial"]
            .map(String::from)
            .to_vec();
        let found = family_candidates(&stems, &norm("IBM Plex Sans Thai"), "ibm");
        assert_eq!(found.first().map(String::as_str), Some("ibmplexsansthai-regular"), "{found:?}");
        // Angsana New and Browallia New under today's Windows file names and the older ones.
        let stems: Vec<String> = ["browa", "notosansthai-regular", "angsana", "browalia", "angsa", "arial"].map(String::from).to_vec();
        assert_eq!(script_candidates(&stems, THAI_FALLBACK), ["angsa", "angsana", "browa", "browalia", "notosansthai-regular"]);
    }

    #[test]
    fn a_family_is_looked_for_in_files_starting_with_its_first_word() {
        let stems: Vec<String> = ["gost", "gost2304a", "gost common", "arial", "isocpeur"].map(String::from).to_vec();
        let c = family_candidates(&stems, &norm("gost type a"), "gost");
        assert!(c.contains(&"gost".to_string()), "GOST.TTF holds \"GOST type A\": {c:?}");
        assert!(!c.contains(&"arial".to_string()));
        assert!(family_candidates(&stems, &norm("gost type a"), "go").is_empty(), "too short a word matches nothing");
        let many: Vec<String> = (0..100).map(|i| format!("gost{i:03}")).collect();
        assert!(family_candidates(&many, "gosttypea", "gost").len() <= MAX_FAMILY_FILES + MAX_FIRST_WORD_FILES);
    }

    #[test]
    fn dotfile_shx_names_are_stroke_names() {
        for name in [".shx", ".shx.ttf", ".SHX", ".SHX.TTF", "sub/.shx", "sub/.SHX"] {
            assert!(is_stroke_name(&key(name)), "{name}");
        }
    }
}

#[cfg(test)]
mod cap_height_override_tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn cap_height_env_parses_name_height_entries() {
        let m = parse_cap_height_overrides("LiberationSans=715.8;LiberationSans-Bold=715.8");
        let mut want = HashMap::new();
        want.insert("liberationsans".to_string(), 715.8);
        want.insert("liberationsansbold".to_string(), 715.8);
        assert_eq!(m, want);
        assert_eq!(
            parse_cap_height_overrides("LiberationSans = 715.8 ; NotoSansCJK=1466"),
            parse_cap_height_overrides("LiberationSans=715.8;NotoSansCJK=1466").into_iter().collect::<HashMap<_, _>>(),
            "spaces around names and heights are tolerated"
        );
        assert!(
            parse_cap_height_overrides("noheight;=5;Arial=0;Arial=-1;Arial=abc").is_empty(),
            "entries without a name or a positive finite height are dropped"
        );
        assert!(parse_cap_height_overrides("").is_empty());
        assert!(
            parse_cap_height_overrides("Arial=0.0001;Arial=1e-300").is_empty(),
            "a height below 1 unit is dropped, as `cap_height` never goes below 1"
        );
    }

    #[test]
    fn cap_height_override_applies_only_to_the_named_font() {
        let m = parse_cap_height_overrides("LiberationSans=715.8");
        assert_eq!(m.get(&norm("LiberationSans")), Some(&715.8));
        assert_eq!(m.get(&norm("Liberation Sans")), Some(&715.8), "names match normalised");
        assert_eq!(m.get(&norm("DejaVuSans")), None);
        assert_eq!(m.get(&norm("LiberationSans-Bold")), None);
    }

    /// With no override for the face, `cap_height` walks its chain: the top of the outline of the
    /// face's "A", else the OS/2 value when the face has one, else the height of its "H", else an
    /// estimate from the ascent (the synthetic faces in `tests/ttf_cap_height.rs` pin each step
    /// and what differs between them; this reads a real face when one is installed). Uses the first of
    /// these common fonts that is installed (Windows, macOS and Linux each have one); skips
    /// without any. No override is in play: `CADCRAFT_CAP_HEIGHT` names other faces, and the
    /// test binary's env is read once — a face this test does not name stays unoverridden.
    #[test]
    fn cap_height_without_an_override_follows_the_fallback_chain() {
        let found = ["Arial", "Helvetica", "DejaVuSans", "Verdana", "LiberationSans-Regular"].into_iter().find_map(find);
        let Some(face) = found else { return };
        let f = face.font().expect("the face parses");
        let named = f.localized_strings(skrifa::string::StringId::POSTSCRIPT_NAME).next().map(|s| norm(&s.to_string())).unwrap_or_default();
        let m = f.metrics(Size::new(UPEM), LocationRef::default());
        let h_height = || {
            let gid = f.charmap().map('H')?;
            let b = f.glyph_metrics(Size::new(UPEM), LocationRef::default()).bounds(gid)?;
            Some(b.y_max).filter(|y| y.is_finite() && *y > 0.0)
        };
        let got = cap_height(&f);
        let want = if cap_height_overrides().contains_key(&named) {
            return; // this installation pins the face: the override leg is covered by the parser tests
        } else if let Some(top) = a_outline_top(&f) {
            top
        } else if let Some(cap) = m.cap_height.filter(|c| c.is_finite() && *c > 0.0) {
            f64::from(cap)
        } else if let Some(h) = h_height() {
            f64::from(h)
        } else {
            f64::from(m.ascent) * 0.72
        };
        assert!((got - want.max(1.0)).abs() < 1.0, "cap height {got} tracks the chain's value {want}");
    }
}

#[cfg(test)]
mod geometry_budget_tests {
    use super::*;
    /// Placement checks the source point cost before copying and accepts empty outlines without spending points.
    #[test]
    fn placement_checks_source_size_and_accepts_empty_glyphs() {
        let glyph = GlyphOutline { contours: vec![vec![Vec2::ZERO; 4]].into(), points: 4, cap: 1.0, ..Default::default() };
        let mut budget = 3;
        assert!(place_glyph_budgeted(&glyph, 0.0, 1.0, 1.0, 0.0, &mut budget).is_none());
        assert_eq!(budget, 3);
        let empty = GlyphOutline { cap: 1.0, ..Default::default() };
        assert_eq!(place_glyph_budgeted(&empty, 0.0, 1.0, 1.0, 0.0, &mut 0), Some(Vec::new()));
        let mut budget = 4;
        assert!(place_glyph_budgeted(&glyph, 0.0, 1.0, 1.0, 0.0, &mut budget).is_some());
        assert_eq!(budget, 0);
        assert!(place_glyph_budgeted(&glyph, 0.0, 1.0, 1.0, 0.0, &mut budget).is_none());
    }
    /// Exceeding the per-glyph flattening limit discards all contour geometry before it reaches the cache.
    #[test]
    fn flattened_outlines_are_bounded_before_caching() {
        let mut pen = Pen::default();
        for _ in 0..MAX_OUTLINE_POINTS {
            pen.line_to(0.0, 0.0);
        }
        pen.line_to(1.0, 1.0);
        pen.close();
        assert!(pen.truncated);
        assert!(pen.contours.is_empty() && pen.cur.is_empty());
        assert_eq!(pen.points, MAX_OUTLINE_POINTS);
    }
    /// A mapped empty glyph retains text metadata referring to an existing empty outline slot.
    #[test]
    fn mapped_empty_glyph_keeps_text_and_a_valid_outline_slot() {
        // Metadata placement does not parse the face; an empty face suffices to check the index contract.
        let glyph = GlyphOutline { cap: 1.0, mapped: true, gid: 1, face: Some(Face { bytes: Arc::new(Vec::new()), index: 0 }), ..Default::default() };
        let contours = place_glyph_budgeted(&glyph, 0.0, 1.0, 1.0, 0.0, &mut 0).unwrap();
        let mut shaped = Shaped::default();
        shaped.push_glyph(contours, text_glyph(&glyph, 'x', 0.0, 1.0, 1.0, 0.0));
        assert_eq!(shaped.text.len(), 1);
        assert_eq!(shaped.text[0].outline, 0);
        assert!(shaped.glyphs[shaped.text[0].outline].is_empty());
    }

    /// An empty glyph with no text mapping leaves the shaped result empty.
    #[test]
    fn unmapped_empty_glyph_does_not_make_the_shape_nonempty() {
        let glyph = GlyphOutline { cap: 1.0, ..Default::default() };
        let contours = place_glyph_budgeted(&glyph, 0.0, 1.0, 1.0, 0.0, &mut 0).unwrap();
        let mut shaped = Shaped::default();
        shaped.push_glyph(contours, text_glyph(&glyph, 'x', 0.0, 1.0, 1.0, 0.0));
        assert!(shaped.is_empty());
        assert!(shaped.text.is_empty());
    }

    /// Missing text metadata does not discard a glyph that has drawable contours.
    #[test]
    fn an_unmapped_glyph_with_contours_still_draws() {
        let mut shaped = Shaped::default();
        let contours = vec![vec![Vec2::ZERO, Vec2::new(1.0, 1.0)]];
        shaped.push_glyph(contours.clone(), None);
        assert!(!shaped.is_empty());
        assert_eq!(shaped.glyphs, vec![contours]);
        assert!(shaped.text.is_empty());
    }

    #[test]
    fn diameter_stand_in_no_fallback_unconditional() {
        let face = synthetic_face(&[('A', 500)]);
        let no_fb = |_: char| None;
        let expected_w = crate::char_advance('\u{2300}') * 10.0;
        let stroke = crate::shape_stroke("\u{2300}", 10.0, 1.0, 0.0);

        let ltr = shape_dir_with(&face, "%%c", 10.0, 1.0, 0.0, None, &no_fb).expect("LTR shapes");
        assert_eq!(ltr.strokes, stroke.strokes);
        assert!(ltr.glyphs.is_empty());
        assert!((ltr.width - expected_w).abs() < 1e-9);

        let w = width_with(&face, "%%c", 10.0, 1.0, &no_fb).expect("measures");
        assert!((w - expected_w).abs() < 1e-9);

        let rtl = shape_dir_with(&face, "%%c", 10.0, 1.0, 0.0, Some(true), &no_fb).expect("RTL shapes");
        assert!((rtl.width - expected_w).abs() < 1e-9);

        let neg = shape_dir_with(&face, "%%c", 10.0, -1.0, 0.0, Some(true), &no_fb).expect("negative wf shapes");
        assert!((neg.width + expected_w).abs() < 1e-9);

        // After a letter on a right-to-left line: the sign is the stroke font's strokes, the
        // letter the only outline, and that outline is not the face's missing-glyph box.
        let mixed = shape_dir_with(&face, "A%%c", 10.0, 1.0, 0.0, Some(true), &no_fb).expect("RTL shapes");
        assert_eq!(mixed.strokes.len(), stroke.strokes.len(), "the stroke font's diameter sign");
        assert_eq!(mixed.glyphs.len(), 1, "only the letter is an outline");
        let notdef = shape_dir_with(&face, "\u{E000}", 10.0, 1.0, 0.0, None, &no_fb).expect("shapes");
        assert!(notdef.glyphs.first().is_some_and(|box_| !mixed.glyphs.contains(box_)), "no missing-glyph box");
        // Right-to-left puts the sign, the later character, to the left of the letter: all of
        // its strokes end before the letter's outline starts.
        let sign_right = mixed.strokes.iter().flatten().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let letter_left = mixed.glyphs.iter().flatten().flatten().map(|p| p.x).fold(f64::INFINITY, f64::min);
        assert!(sign_right.is_finite() && letter_left.is_finite(), "both the sign and the letter have points");
        assert!(sign_right <= letter_left + 1e-9, "the sign ({sign_right}) is drawn left of the letter ({letter_left})");
        // The same text left to right is the other way round, so the check can tell the two apart.
        let ltr_mixed = shape_dir_with(&face, "A%%c", 10.0, 1.0, 0.0, Some(false), &no_fb).expect("LTR shapes");
        let ltr_sign_left = ltr_mixed.strokes.iter().flatten().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let ltr_letter_right = ltr_mixed.glyphs.iter().flatten().flatten().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        assert!(ltr_sign_left.is_finite() && ltr_letter_right.is_finite(), "both the sign and the letter have points");
        assert!(ltr_sign_left >= ltr_letter_right - 1e-9, "left to right, the sign is right of the letter");
    }

    #[test]
    fn diameter_mapped_fallback_precedence() {
        let primary = synthetic_face(&[('A', 500)]);
        let fallback_face = synthetic_face(&[('\u{2300}', 700)]);
        let fb = |c: char| (c == '\u{2300}').then(|| fallback_face.clone());

        let shaped = shape_dir_with(&primary, "%%c", 10.0, 1.0, 0.0, None, &fb).expect("shapes");
        assert!(shaped.strokes.is_empty(), "mapped fallback avoids stroke stand-in");
        assert_eq!(shaped.glyphs.len(), 1);
        // The fallback face's own width for the sign.
        let expected_w = width_with(&fallback_face, "\u{2300}", 10.0, 1.0, &|_| None).expect("measures");
        assert!((shaped.width - expected_w).abs() < 1e-9);
        assert!((width_with(&primary, "%%c", 10.0, 1.0, &fb).expect("measures") - expected_w).abs() < 1e-9);
    }

    #[test]
    fn stroke_stand_in_respects_point_budget() {
        let face = synthetic_face(&[('A', 500)]);
        let count: u32 = 727_273;
        let s = "\u{2300}".repeat(count as usize);
        let shaped = shape_dir_with(&face, &s, 10.0, 1.0, 0.0, None, &|_| None).expect("shapes");
        let total_points: usize = shaped.strokes.iter().map(Vec::len).sum();
        assert!(total_points <= MAX_SHAPED_POINTS, "retained {total_points} points, budget {MAX_SHAPED_POINTS}");
        let expected_w = f64::from(count) * crate::char_advance('\u{2300}') * 10.0;
        assert!((shaped.width - expected_w).abs() < 1e-3);
    }
}

/// Build a minimal TrueType face mapping each `(char, advance)` pair (plus `.notdef` at gid 0).
#[cfg(test)]
pub(crate) fn synthetic_face(entries: &[(char, u16)]) -> Face {
    fn push_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn push_i16(v: &mut Vec<u8>, x: i16) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn glyph_rect(points: &[(i16, i16)]) -> Vec<u8> {
        let (x_min, x_max) = points.iter().fold((0, 0), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)));
        let (y_min, y_max) = points.iter().fold((0, 0), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
        let mut v = Vec::new();
        push_i16(&mut v, 1);
        for x in [x_min, y_min, x_max, y_max] {
            push_i16(&mut v, x);
        }
        push_u16(&mut v, u16::try_from(points.len().saturating_sub(1)).unwrap_or(0));
        push_u16(&mut v, 0);
        v.extend(std::iter::repeat_n(0x01, points.len()));
        let mut last = 0;
        for (x, _) in points {
            push_i16(&mut v, x - last);
            last = *x;
        }
        last = 0;
        for (_, y) in points {
            push_i16(&mut v, y - last);
            last = *y;
        }
        if !v.len().is_multiple_of(2) {
            v.push(0);
        }
        v
    }

    let num_glyphs = u16::try_from(1 + entries.len()).unwrap_or(1);
    let notdef = glyph_rect(&[(0, 0), (500, 0), (500, 800), (0, 800)]);
    let tri = glyph_rect(&[(0, 0), (250, 800), (500, 0)]);
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    push_u16(&mut loca, 0);
    glyf.extend_from_slice(&notdef);
    push_u16(&mut loca, u16::try_from(glyf.len() / 2).unwrap_or(0));
    for _ in entries {
        glyf.extend_from_slice(&tri);
        push_u16(&mut loca, u16::try_from(glyf.len() / 2).unwrap_or(0));
    }

    let mut head = vec![0_u8; 54];
    head[..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000_u16.to_be_bytes());
    head[38..40].copy_from_slice(&(-200_i16).to_be_bytes());
    head[40..42].copy_from_slice(&500_i16.to_be_bytes());
    head[42..44].copy_from_slice(&800_i16.to_be_bytes());

    let mut hhea = vec![0_u8; 36];
    hhea[..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800_i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200_i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut maxp = vec![0_u8; 32];
    maxp[..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::new();
    push_u16(&mut hmtx, 500);
    push_i16(&mut hmtx, 0);
    for (_, adv) in entries {
        push_u16(&mut hmtx, *adv);
        push_i16(&mut hmtx, 0);
    }

    let mut sorted: Vec<(u32, u32)> = entries.iter().enumerate().map(|(i, (c, _))| (u32::from(*c), u32::try_from(i + 1).unwrap_or(1))).collect();
    sorted.sort_by_key(|(cp, _)| *cp);
    let mut cmap = Vec::new();
    push_u16(&mut cmap, 0);
    push_u16(&mut cmap, 1);
    push_u16(&mut cmap, 3);
    push_u16(&mut cmap, 10);
    cmap.extend_from_slice(&12_u32.to_be_bytes());
    let sub_len = u32::try_from(16 + sorted.len() * 12).unwrap_or(16);
    push_u16(&mut cmap, 12);
    push_u16(&mut cmap, 0);
    cmap.extend_from_slice(&sub_len.to_be_bytes());
    cmap.extend_from_slice(&0_u32.to_be_bytes());
    cmap.extend_from_slice(&u32::try_from(sorted.len()).unwrap_or(0).to_be_bytes());
    for (cp, gid) in sorted {
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&cp.to_be_bytes());
        cmap.extend_from_slice(&gid.to_be_bytes());
    }

    let tables: [(&[u8; 4], Vec<u8>); 7] =
        [(b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    let mut bytes = vec![0_u8; 12 + tables.len() * 16];
    bytes[..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    bytes[4..6].copy_from_slice(&u16::try_from(tables.len()).unwrap_or(0).to_be_bytes());
    bytes[6..8].copy_from_slice(&64_u16.to_be_bytes());
    bytes[8..10].copy_from_slice(&2_u16.to_be_bytes());
    for (i, (tag, data)) in tables.iter().enumerate() {
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
        let record = 12 + i * 16;
        let offset = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
        bytes[record..record + 4].copy_from_slice(*tag);
        bytes[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
        bytes[record + 12..record + 16].copy_from_slice(&len.to_be_bytes());
        bytes.extend_from_slice(data);
    }
    Face::new(Arc::new(bytes), 0).expect("synthetic face parses")
}

#[cfg(test)]
mod local_cache_tests {
    use super::*;

    /// An answer looked up while lookups changed (a font registered meanwhile) is not kept: the
    /// thread asks again instead of keeping a stale "not found".
    #[test]
    fn a_lookup_overtaken_by_a_change_is_not_kept() {
        let seen = lookup_generation();
        changed();
        keep(seen, |l| l.alt = Some("stale".into()));
        assert_ne!(local(|l| l.alt.clone()), Some("stale".to_string()));
        let now = lookup_generation();
        keep(now, |l| l.alt = Some("fresh".into()));
        // Kept unless yet another change came in between (other tests may register fonts).
        let cached = local(|l| l.alt.clone());
        if lookup_generation() == now {
            assert_eq!(cached, Some("fresh".to_string()));
        }
    }

    /// Each thread's outlines stay within [`MAX_LOCAL_GLYPH_POINTS`], and an outline too large
    /// for it isn't kept.
    #[test]
    fn a_threads_outlines_stay_within_their_point_budget() {
        let mut l = Local::default();
        let key = |i: u32| (0usize, 0usize, 0u32, GlyphKey::Id(i));
        let big = MAX_LOCAL_GLYPH_POINTS / 8;
        let g = Arc::new(GlyphOutline { points: big, cap: 1.0, ..Default::default() });
        for i in 0..100 {
            l.keep_glyph(key(i), &g);
            assert!(l.glyph_points <= MAX_LOCAL_GLYPH_POINTS, "{}", l.glyph_points);
            assert_eq!(l.glyph_points, l.glyphs.len() * big);
        }
        let huge = Arc::new(GlyphOutline { points: MAX_LOCAL_GLYPH_POINTS / 2, cap: 1.0, ..Default::default() });
        l.keep_glyph(key(500), &huge);
        assert!(!l.glyphs.contains_key(&key(500)), "an outline above a quarter of the budget isn't kept");
    }

    /// FONTALT, FONTFALLBACK and a registered font change what lookups answer, so each one moves
    /// the generation that drawing caches (the Text Style preview, the canvas list) key on.
    #[test]
    fn a_lookup_change_moves_the_font_generation() {
        let _prefs = PREFS_TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let name = "cadcraft-generation-registered.ttf";
        let before = generation();
        set_font_alt("cadcraft-generation-alt.ttf");
        assert_ne!(generation(), before, "FONTALT");
        let before = generation();
        set_fallback_fonts("cadcraft-generation-fallback.ttf");
        assert_ne!(generation(), before, "FONTFALLBACK");
        // The same values again move nothing. Another test may register a font just then, so one
        // quiet try is enough.
        let quiet = (0..100).any(|_| {
            let before = generation();
            set_font_alt("cadcraft-generation-alt.ttf");
            set_fallback_fonts("cadcraft-generation-fallback.ttf");
            generation() == before
        });
        assert!(quiet, "settings that stay as they are");
        let before = generation();
        register(name, Vec::new());
        assert_ne!(generation(), before, "a registered font");
        set_font_alt("");
        set_fallback_fonts("");
        let mut g = lock();
        g.files.remove(&key(name));
        g.registered.remove(&key(name));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod scan_tests {
    use super::*;

    /// Each platform searches its own system font directories. A branch that is missing or
    /// misnamed leaves a device with no fonts at all, so the platform's main location is checked
    /// here rather than discovered by a drawing full of missing-glyph boxes.
    #[test]
    fn the_platforms_system_font_directory_is_searched() {
        let dirs = system_font_dirs();
        #[cfg(target_os = "macos")]
        assert!(dirs.iter().any(|d| d == std::path::Path::new("/System/Library/Fonts")), "{dirs:?}");
        #[cfg(target_os = "android")]
        assert!(dirs.iter().any(|d| d == std::path::Path::new("/system/fonts")), "{dirs:?}");
        #[cfg(target_env = "ohos")]
        assert!(dirs.iter().any(|d| d == std::path::Path::new("/system/fonts")), "{dirs:?}");
        #[cfg(windows)]
        assert!(dirs.iter().any(|d| d == std::path::Path::new("C:\\Windows\\Fonts")), "{dirs:?}");
        #[cfg(all(unix, not(any(target_os = "macos", target_os = "android", target_env = "ohos"))))]
        assert!(dirs.iter().any(|d| d == std::path::Path::new("/usr/share/fonts")), "{dirs:?}");
    }

    /// The craft-fonts store is searched on every platform, so fonts installed through FontCraft
    /// show up without being copied into a system folder.
    #[test]
    fn the_craft_fonts_store_is_searched() {
        let store = std::env::temp_dir().join("cadcraft-font-store-dirs");
        let env = craft_font_catalog::FontEnv { font_store: Some(store.clone()), ..Default::default() };
        let mut dirs = vec![PathBuf::from("/some/system/fonts")];
        add_font_store(&mut dirs, &env, None);
        assert_eq!(dirs, vec![PathBuf::from("/some/system/fonts"), store.clone()]);
        // A directory listed twice is kept once.
        add_font_store(&mut dirs, &env, None);
        assert_eq!(dirs.iter().filter(|d| **d == store).count(), 1);
    }

    /// Inside a Flatpak the store is the host's one that the `xdg-data/craft-fonts` grant mounts,
    /// not one in the sandbox's private `XDG_DATA_HOME`.
    #[test]
    fn a_flatpak_searches_the_hosts_craft_fonts_store() {
        let home = std::env::temp_dir().join("cadcraft-flatpak-home");
        let env = craft_font_catalog::FontEnv {
            os: craft_font_catalog::Os::Unix,
            home: Some(home.clone()),
            xdg_data_home: Some(home.join(".var/app/ai.storyteller.cadcraft/data")),
            flatpak: true,
            ..Default::default()
        };
        let mut dirs = Vec::new();
        add_font_store(&mut dirs, &env, None);
        assert_eq!(dirs, vec![home.join(".local/share").join("craft-fonts")]);
        let host = std::env::temp_dir().join("cadcraft-flatpak-host-data");
        let mut dirs = Vec::new();
        add_font_store(&mut dirs, &env, Some(host.clone()));
        assert_eq!(dirs, vec![host.join("craft-fonts")]);
        // Outside a Flatpak, XDG_DATA_HOME is the user's own data folder.
        let mut dirs = Vec::new();
        add_font_store(&mut dirs, &craft_font_catalog::FontEnv { flatpak: false, ..env.clone() }, Some(host));
        assert_eq!(dirs, vec![home.join(".var/app/ai.storyteller.cadcraft/data/craft-fonts")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_back_up_the_tree_does_not_hide_the_other_font_directories() {
        let root = std::env::temp_dir().join(format!("cadcraft-font-walk-{}", std::process::id()));
        let (looped, other) = (root.join("looped"), root.join("other"));
        std::fs::create_dir_all(&looped).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(looped.join("a.ttf"), b"").unwrap();
        // The kernel gives up on a symlink chain after about 40 hops; with this many entries,
        // reading the directory at every hop would still run past the 20 000 entry budget.
        for i in 0..600 {
            std::fs::write(looped.join(format!("readme{i}.txt")), b"").unwrap();
        }
        std::fs::write(other.join("b.ttf"), b"").unwrap();
        std::os::unix::fs::symlink(&looped, looped.join("again")).unwrap();
        // The looped directory is walked first.
        let found = scan_dirs(&[other.clone(), looped.clone()], false);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(found.contains_key("a") && found.contains_key("b"), "{found:?}");
    }

    /// The font table keeps one file per stem; every file with a stem is listed, the one it keeps
    /// first, then the one with the same stem in a later folder.
    #[test]
    fn every_file_with_a_stem_is_listed_after_the_one_the_table_keeps() {
        let root = std::env::temp_dir().join(format!("cadcraft-font-stems-{}", std::process::id()));
        let (first, second) = (root.join("first"), root.join("second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        for dir in [&first, &second] {
            std::fs::write(dir.join("Same.ttf"), b"").unwrap();
        }
        std::fs::write(second.join("Other.ttf"), b"").unwrap();
        let dirs = [first.clone(), second.clone()];
        let kept = scan_dirs(&dirs, true);
        let listed = files_with_stems(&dirs, true, &["same".to_string()]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(listed, [first.join("Same.ttf"), second.join("Same.ttf")]);
        assert_eq!(kept.get("same"), listed.first());
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../tests/support/sfnt.rs"]
mod sfnt_support;

#[cfg(test)]
mod tricky_tests {
    use super::*;

    use super::sfnt_support as sfnt;

    fn synthetic(program: &[u8]) -> Face {
        let glyphs = [sfnt::notdef(), sfnt::glyph_with_program(&[vec![(0, 0), (100, 0), (100, 100), (0, 100)]], program)];
        let bytes = sfnt::bytes(&sfnt::Sfnt {
            glyphs: &glyphs,
            cmap: &[(0x41, 0x41, 1 - 0x41)],
            advance: 1000,
            lsb: 0,
            metrics: 2,
            fs_type: 0,
            ink_box: [0, 0, 100, 100],
            family: Some("DFKai-SB"),
        });
        Face::new(Arc::new(bytes), 0).expect("synthetic font parses")
    }

    fn unhinted_bounds(face: &Face) -> Bounds2 {
        let f = face.font().expect("synthetic font parses");
        let gid = f.charmap().map('A').expect("synthetic font maps A");
        let mut pen = Pen::default();
        if let Some(g) = f.outline_glyphs().get(gid) {
            let _ = g.draw(DrawSettings::unhinted(Size::new(UPEM), LocationRef::default()), &mut pen);
        }
        pen.flush();
        Bounds2::from_points(pen.contours.iter().flatten().copied())
    }

    #[test]
    fn synthetic_hint_reliant_glyph_program_moves_points_and_failure_falls_back() {
        let shift_right = [0xB0, 1, 0xB8, 0x64, 0x00, 0x38, 0xB0, 2, 0xB8, 0x64, 0x00, 0x38];
        let moved = synthetic(&shift_right);
        let mut failing_program = shift_right.to_vec();
        failing_program.push(0x21);
        let failing = synthetic(&failing_program);
        for face in [&moved, &failing] {
            assert!(face.font().expect("synthetic font parses").outline_glyphs().require_interpreter());
        }
        let unhinted = unhinted_bounds(&moved);
        assert!(glyph(&moved, 'A').bounds.width() > unhinted.width() * 4.0, "hinted {:?}, unhinted {unhinted:?}", glyph(&moved, 'A').bounds);
        let fallen_back = glyph(&failing, 'A').bounds;
        assert!(
            (fallen_back.width() - unhinted.width()).abs() < 1.0 && (fallen_back.height() - unhinted.height()).abs() < 1.0,
            "failed hinting {fallen_back:?}, unhinted {unhinted:?}"
        );
    }

    /// A hint-reliant face (DFKai-SB, installed as `kaiu` on Windows) builds its characters from
    /// parts that only its hinting program puts in place: drawn unhinted they huddle in a corner
    /// of the character cell. Our outlines spread over the cell and stay inside it. Skips when the
    /// font is not installed.
    #[test]
    fn hint_reliant_cjk_glyphs_fill_their_cell() {
        let Some(face) = find("kaiu") else { return };
        let Some(f) = face.font() else { return };
        let outlines = f.outline_glyphs();
        if !outlines.require_interpreter() {
            return;
        }
        for c in "大中方戶地".chars() {
            let Some(gid) = f.charmap().map(c) else { continue };
            let mut pen = Pen::default();
            if let Some(g) = outlines.get(gid) {
                let _ = g.draw(DrawSettings::unhinted(Size::new(UPEM), LocationRef::default()), &mut pen);
            }
            pen.flush();
            let unhinted = Bounds2::from_points(pen.contours.iter().flatten().copied());
            let g = glyph(&face, c);
            let area = |b: &Bounds2| b.width() * b.height();
            assert!(area(&g.bounds) > area(&unhinted) * 1.4, "{c}: hinted {:?}, unhinted {unhinted:?}", g.bounds);
            assert!(g.bounds.min.x > -0.05 * g.advance && g.bounds.max.x < 1.05 * g.advance, "{c}: {:?} out of a cell {} wide", g.bounds, g.advance);
        }
    }
}
