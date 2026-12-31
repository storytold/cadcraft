//! Host-served fonts (`fonts/manifest.txt`): listing in font menus before fetch, on-demand
//! fetch queueing by family/style/file or script fallback, and resolution once registered.
//! Lives in its own integration test binary so mutating the global `ttf` table does not race
//! with unit tests in `cadcraft-fonts` (like `ttf_font_folders.rs`).

use std::sync::{Mutex, PoisonError};

use cadcraft_fonts::served::{add_fonts, parse_manifest, request_for_languages, take_requests};
use cadcraft_fonts::ttf::{self, FontEntry};

#[path = "support/sfnt.rs"]
mod sfnt;

/// Serialises tests that read or drain the process-wide served request queue.
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn served_fonts_appear_in_menus_queue_on_lookup_and_resolve_when_registered() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Catalog Test";
    let manifest = format!(
        "{family} | Regular | fonts/sct/ServedCatalogTest[wght].ttf | Latn\n\
         {family} | Bold | fonts/sct/ServedCatalogTest-Bold.ttf | Latn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    let gen_before = ttf::generation();
    add_fonts(&parsed);
    assert_ne!(ttf::generation(), gen_before, "adding served fonts refreshes font pickers and drawing caches");

    // Listed straight away in font menus with both styles before any file is fetched.
    let listed = ttf::installed_fonts();
    let matching: Vec<&FontEntry> = listed.iter().filter(|e| e.family == family).collect();
    assert_eq!(matching.len(), 2, "{matching:?}");
    assert_eq!(matching[0].style, "Regular");
    assert_eq!(matching[0].file, "servedcatalogtest-regular.ttf");
    assert_eq!(matching[1].style, "Bold");
    assert_eq!(matching[1].file, "servedcatalogtest-bold.ttf");

    // Extensionless served family is not mistaken for an SHX font and does not eagerly fetch.
    let _ = take_requests();
    assert!(!cadcraft_fonts::is_shx_name(family));
    assert!(!take_requests().iter().any(|f| f == family), "SHX predicate should not trigger fetch");

    // Looking up by family queues the family for fetch.
    assert!(ttf::find(family).is_none());
    assert!(take_requests().iter().any(|f| f == family), "lookup by family queues fetch");

    // Looking up a non-served family queues nothing.
    assert!(ttf::find("Definitely Not Served Font").is_none());
    assert!(!take_requests().iter().any(|f| f == "Definitely Not Served Font"));

    // Registering the downloaded bytes under its canonical stem makes lookups succeed,
    // including by original manifest filename stem.
    let tiny_sfnt = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let gen_before_reg = ttf::generation();
    assert!(ttf::register_checked(&parsed[0].stem(), tiny_sfnt).is_some());
    assert_ne!(ttf::generation(), gen_before_reg);
    assert!(ttf::find(family).is_some());
    assert!(ttf::find("servedcatalogtest-regular.ttf").is_some());
    assert!(ttf::find("ServedCatalogTest[wght].ttf").is_some());
    // Invalid (HTML SPA fallback) bytes are rejected without panicking.
    assert!(ttf::register_checked("served-invalid-html", b"<!doctype html>".to_vec()).is_none());
}

#[test]
fn script_fallback_queues_on_missing_glyph_and_resolves_after_registration() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Georgian Fallback";
    let manifest = format!("{family} | Regular | fonts/geor/SGF-Regular.ttf | Geor\n");
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    // Startup preload from browser languages requests the matching script fallback.
    request_for_languages(["en-US", "fr"]);
    assert!(!take_requests().iter().any(|f| f == family));
    request_for_languages(["ka-GE"]);
    assert!(take_requests().iter().any(|f| f == family));

    // Drawing text in Georgian triggers `ttf::fallback_for`, which requests the served family.
    let _ = ttf::fallback_for('ა');
    assert!(take_requests().iter().any(|f| f == family), "fallback lookup queues served script font");

    // Once downloaded and registered, `ttf::fallback_for` serves the host's Georgian face.
    let glyphs = [sfnt::notdef(), sfnt::glyph(&[vec![(0, 0), (500, 0), (500, 700), (0, 700)]])];
    let geor_a = 'ა' as u16;
    let bytes = sfnt::bytes(&sfnt::Sfnt {
        glyphs: &glyphs,
        cmap: &[(geor_a, geor_a, 1 - geor_a as i16)],
        advance: 600,
        lsb: 0,
        metrics: glyphs.len(),
        fs_type: 0,
        ink_box: [0, 0, 500, 700],
        family: Some(family),
    });
    let registered = ttf::register_checked(&parsed[0].stem(), bytes);
    assert_eq!(registered.as_deref(), Some(&[family.to_string()][..]));
    let face = ttf::fallback_for('ა');
    assert_eq!(face.and_then(|f| f.family_name()).as_deref(), Some(family));
    // Already loaded: a subsequent lookup does not re-queue the family.
    assert!(!take_requests().iter().any(|f| f == family));
}
