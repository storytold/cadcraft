//! Host-served fonts (`fonts/manifest.txt`): listing in font menus before fetch, on-demand
//! fetch queueing by family/style/file or script fallback, and resolution once registered.
//! Lives in its own integration test binary so mutating the global `ttf` table does not race
//! with unit tests in `cadcraft-fonts` (like `ttf_font_folders.rs`).

use std::sync::{Mutex, PoisonError};

use cadcraft_fonts::served::{add_fonts, is_failed, mark_failed, parse_manifest, request_for_languages, take_requests};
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
    assert!(take_requests().is_empty(), "SHX predicate should not trigger fetch");

    // Looking up by family queues only the Regular face's canonical stem, not Bold.
    assert!(ttf::find(family).is_none());
    assert_eq!(take_requests(), [parsed[0].stem()], "lookup by family queues only the Regular stem");

    // Looking up a non-served family queues nothing.
    assert!(ttf::find("Definitely Not Served Font").is_none());
    assert!(take_requests().is_empty());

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

    // Startup preload from browser languages requests the matching script fallback's Regular stem.
    request_for_languages(["en-US", "fr"]);
    assert!(take_requests().is_empty());
    request_for_languages(["ka-GE"]);
    assert_eq!(take_requests(), [parsed[0].stem()]);

    // Drawing text in Georgian triggers `ttf::fallback_for`, which requests the served Regular stem.
    let _ = ttf::fallback_for('ა');
    assert_eq!(take_requests(), [parsed[0].stem()], "fallback lookup queues served script face stem");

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
    // Already loaded: a subsequent lookup does not re-queue the stem.
    assert!(take_requests().is_empty());
}

fn single_char_sfnt_with_records(ch: char, records: &[(u16, &str)]) -> Vec<u8> {
    let glyphs = [sfnt::notdef(), sfnt::glyph(&[vec![(0, 0), (500, 0), (500, 700), (0, 700)]])];
    let cp = ch as u16;
    let mut font = sfnt::bytes(&sfnt::Sfnt {
        glyphs: &glyphs,
        cmap: &[(cp, cp, 1 - cp as i16)],
        advance: 600,
        lsb: 0,
        metrics: glyphs.len(),
        fs_type: 0,
        ink_box: [0, 0, 500, 700],
        family: Some("placeholder"),
    });
    // Replace the trailing single-record `name` table with Windows English `records`.
    let num_tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &font[rec..rec + 4] == b"name" {
            let off = u32::from_be_bytes([font[rec + 8], font[rec + 9], font[rec + 10], font[rec + 11]]) as usize;
            font.truncate(off);
            let mut strings = Vec::new();
            let mut recs = Vec::new();
            for (id, text) in records {
                let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
                for v in [3u16, 1, 0x0409, *id, utf16.len() as u16, strings.len() as u16] {
                    recs.extend_from_slice(&v.to_be_bytes());
                }
                strings.extend_from_slice(&utf16);
            }
            let mut name_table = Vec::new();
            for v in [0u16, records.len() as u16, (6 + recs.len()) as u16] {
                name_table.extend_from_slice(&v.to_be_bytes());
            }
            name_table.extend_from_slice(&recs);
            name_table.extend_from_slice(&strings);
            font[rec + 12..rec + 16].copy_from_slice(&(name_table.len() as u32).to_be_bytes());
            font.extend_from_slice(&name_table);
            while !font.len().is_multiple_of(4) {
                font.push(0);
            }
            break;
        }
    }
    font
}

fn single_char_sfnt(ch: char, family: &str, style: &str) -> Vec<u8> {
    single_char_sfnt_with_records(ch, &[(1, family), (2, style)])
}

fn pack_ttc(faces: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(faces.len() as u32).to_be_bytes());
    let header_len = 12 + 4 * faces.len();
    out.resize(header_len, 0);
    for (idx, face) in faces.iter().enumerate() {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let base = out.len() as u32;
        let off_pos = 12 + idx * 4;
        out[off_pos..off_pos + 4].copy_from_slice(&base.to_be_bytes());
        let mut relocated = face.clone();
        let num_tables = usize::from(u16::from_be_bytes([relocated[4], relocated[5]]));
        for t in 0..num_tables {
            let rec = 12 + t * 16;
            let local_off = u32::from_be_bytes([relocated[rec + 8], relocated[rec + 9], relocated[rec + 10], relocated[rec + 11]]);
            relocated[rec + 8..rec + 12].copy_from_slice(&(base + local_off).to_be_bytes());
        }
        out.extend_from_slice(&relocated);
    }
    out
}

#[test]
fn duplicate_manifest_stems_keep_first_entry_and_per_face_requests_stay_isolated() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Scoped Styles";
    // Duplicate (family, style) row with a different file and script is ignored by `add_fonts`.
    let manifest = format!(
        "{family} | Regular | fonts/sss/FirstRegular.ttf | Latn\n\
         {family} | Regular | fonts/sss/SecondRegular.ttf | Tibt\n\
         {family} | Bold | fonts/sss/ScopedBold.ttf | Latn\n\
         {family} | Italic | fonts/sss/ScopedItalic.ttf | Latn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    let reg_stem = parsed[0].stem();
    let bold_stem = parsed[2].stem();
    let italic_stem = parsed[3].stem();

    // First duplicate file stem resolves; the ignored duplicate row's raw file stem and Tibetan script do not.
    assert!(ttf::find("FirstRegular.ttf").is_none());
    assert_eq!(take_requests(), [reg_stem.as_str()]);
    assert!(ttf::find("SecondRegular.ttf").is_none());
    assert!(take_requests().is_empty(), "ignored duplicate row must not register its raw file stem");
    let _ = ttf::fallback_for('ཀ');
    assert!(take_requests().is_empty(), "ignored duplicate row must not advertise a script fallback");

    // Requesting Regular queues only Regular; requesting Bold queues only Bold.
    assert!(ttf::find(family).is_none());
    assert_eq!(take_requests(), [reg_stem.as_str()]);
    assert!(ttf::find(&format!("{family} Bold")).is_none());
    assert_eq!(take_requests(), [bold_stem.as_str()]);
    assert!(ttf::find(&parsed[3].entry_file()).is_none());
    assert_eq!(take_requests(), [italic_stem]);

    // Registering Bold first must not satisfy a subsequent lookup for the unloaded Regular face.
    let bold_bytes = single_char_sfnt('B', family, "Bold");
    assert!(ttf::register_checked(&bold_stem, bold_bytes).is_some());
    assert!(ttf::find(&format!("{family} Bold")).is_some_and(|f| f.has_glyph('B')));
    let _ = take_requests();
    assert!(ttf::find(family).is_none(), "loaded Bold face must not hijack an unloaded Regular lookup");
    assert_eq!(take_requests(), [reg_stem.as_str()]);

    let reg_bytes = single_char_sfnt('R', family, "Regular");
    assert!(ttf::register_checked(&reg_stem, reg_bytes).is_some());
    assert!(ttf::find(family).is_some_and(|f| f.has_glyph('R') && !f.has_glyph('B')));
}

#[test]
fn script_fallback_requests_remaining_unloaded_faces_when_loaded_face_lacks_glyph() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Armenian Split";
    let manifest = format!(
        "{family} | Regular | fonts/armn/SAS-Regular.ttf | Armn\n\
         {family} | Bold | fonts/armn/SAS-Bold.ttf | Armn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    let reg_stem = parsed[0].stem();
    let bold_stem = parsed[1].stem();

    // Missing Armenian glyph 'Ա' initially requests only Regular, not Bold.
    let _ = ttf::fallback_for('Ա');
    assert_eq!(take_requests(), [reg_stem.as_str()]);

    // Register Regular covering only 'Ա' (lacking 'Բ').
    assert!(ttf::register_checked(&reg_stem, single_char_sfnt('Ա', family, "Regular")).is_some());
    assert_eq!(ttf::fallback_for('Ա').and_then(|f| f.family_name()).as_deref(), Some(family));
    assert!(take_requests().is_empty());

    // Looking up 'Բ' (absent from loaded Regular) must still request the unloaded Bold face.
    let _ = ttf::fallback_for('Բ');
    assert_eq!(take_requests(), [bold_stem.as_str()]);

    // Once Bold is registered with 'Բ', fallback resolves 'Բ' to Bold and stops requesting when neither has 'Գ'.
    assert!(ttf::register_checked(&bold_stem, single_char_sfnt('Բ', family, "Bold")).is_some());
    assert!(ttf::fallback_for('Բ').is_some_and(|f| f.has_glyph('Բ')));
    let _ = take_requests();
    let _ = ttf::fallback_for('Գ');
    assert!(take_requests().is_empty(), "all served faces for the script are loaded; nothing left to request");
}

#[test]
fn collection_registration_selects_manifest_face_instead_of_face_zero() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let alpha = "Served TTC Alpha";
    let beta = "Served TTC Beta";
    let duet = "Served TTC Duet";

    // Build a 2-face TTC where face 0 is Alpha ('A') and face 1 is Beta ('B'),
    // and a 2-face TTC where face 0 is Duet Regular ('R') and face 1 is Duet Bold ('D').
    let alpha_beta_ttc = pack_ttc(&[single_char_sfnt('A', alpha, "Regular"), single_char_sfnt('B', beta, "Regular")]);
    let duet_ttc = pack_ttc(&[single_char_sfnt('R', duet, "Regular"), single_char_sfnt('D', duet, "Bold")]);

    let manifest = format!(
        "{beta} | Regular | fonts/ttc/alpha-beta.ttc | Latn\n\
         {duet} | Bold | fonts/ttc/duet-collection.ttc | Latn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    // Register Beta from [Alpha, Beta]: must select face index 1 (Beta), never face 0 (Alpha).
    let beta_stem = parsed[0].stem();
    let registered_beta = ttf::register_checked(&beta_stem, alpha_beta_ttc);
    assert_eq!(registered_beta.as_deref(), Some(&[beta.to_string()][..]));

    for query in [beta, "servedttcbeta-regular.ttf", "alpha-beta.ttc"] {
        let face = ttf::find(query).expect("Beta resolves");
        assert_eq!(face.index, 1, "{query} must select collection face 1");
        assert_eq!(face.family_name().as_deref(), Some(beta), "{query}");
        assert!(face.has_glyph('B') && !face.has_glyph('A'), "{query} must use Beta's cmap, not Alpha's");
    }

    // Register Duet Bold from [Duet Regular, Duet Bold]: must select face index 1 (Bold).
    let duet_bold_stem = parsed[1].stem();
    let registered_duet = ttf::register_checked(&duet_bold_stem, duet_ttc);
    assert_eq!(registered_duet.as_deref(), Some(&[duet.to_string()][..]));
    for query in ["Served TTC Duet Bold", "servedttcduet-bold.ttf"] {
        let face = ttf::find(query).expect("Duet Bold resolves");
        assert_eq!(face.index, 1, "{query} must select collection face 1");
        assert!(face.has_glyph('D') && !face.has_glyph('R'), "{query} must use Bold's cmap, not Regular's");
    }

    // Font listing keeps Beta Regular and Duet Bold cleanly, and never leaks unmanifested Alpha (face 0).
    let listed = ttf::installed_fonts();
    assert!(!listed.iter().any(|e| e.family == alpha), "unmanifested face 0 family {alpha} must not appear in installed_fonts");
    assert!(
        listed.iter().any(|e| e.family == beta && e.style == "Regular" && e.file == "servedttcbeta-regular.ttf"),
        "manifested collection face 1 family {beta} must be listed: {listed:?}"
    );
    assert!(
        listed.iter().any(|e| e.family == duet && e.style == "Bold" && e.file == "servedttcduet-bold.ttf"),
        "manifested collection face 1 style {duet} Bold must be listed: {listed:?}"
    );
}

#[test]
fn collection_ribbi_subfamily_does_not_shadow_typographic_regular() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Noto Weight TTC";

    // Real multi-weight TTCs (such as Noto Sans CJK) store RIBBI ID 2 = "Regular" on Thin/Light/
    // Medium weights while ID 17 holds the true weight ("Thin" vs "Regular").
    let thin_face = single_char_sfnt_with_records('T', &[(1, "Served Noto Weight TTC Thin"), (2, "Regular"), (16, family), (17, "Thin")]);
    let regular_face = single_char_sfnt_with_records('R', &[(1, family), (2, "Regular"), (16, family), (17, "Regular")]);
    let ttc = pack_ttc(&[thin_face, regular_face]);

    let manifest = format!(
        "{family} | Thin | fonts/ttc/noto-weights.ttc | Latn\n\
         {family} | Regular | fonts/ttc/noto-weights.ttc | Latn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    let thin_stem = parsed[0].stem();
    let reg_stem = parsed[1].stem();

    assert!(ttf::register_checked(&reg_stem, ttc.clone()).is_some());
    let reg_face = ttf::find(family).expect("Regular resolves");
    assert_eq!(reg_face.index, 1, "Regular must select face 1, not Thin (face 0) via RIBBI ID 2");
    assert!(reg_face.has_glyph('R') && !reg_face.has_glyph('T'));

    assert!(ttf::register_checked(&thin_stem, ttc).is_some());
    let thin_resolved = ttf::find(&format!("{family} Thin")).expect("Thin resolves");
    assert_eq!(thin_resolved.index, 0, "Thin must select face 0");
    assert!(thin_resolved.has_glyph('T') && !thin_resolved.has_glyph('R'));

    let listed = ttf::installed_fonts();
    assert!(listed.iter().any(|e| e.family == family && e.style == "Thin" && e.file == "servednotoweightttc-thin.ttf"));
    assert!(listed.iter().any(|e| e.family == family && e.style == "Regular" && e.file == "servednotoweightttc-regular.ttf"));
}

#[test]
fn exhausted_regular_fallback_requests_sibling_then_next_family_and_serves_glyph() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let primary = "Served Kannada Primary";
    let secondary = "Served Kannada Secondary";
    let manifest = format!(
        "{primary} | Regular | fonts/knda/SKP-Regular.ttf | Knda\n\
         {primary} | Bold | fonts/knda/SKP-Bold.ttf | Knda\n\
         {secondary} | Regular | fonts/knda/SKS-Regular.ttf | Knda\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    let primary_reg = parsed[0].stem();
    let primary_bold = parsed[1].stem();
    let secondary_reg = parsed[2].stem();

    // Initially requests only primary Regular.
    let _ = ttf::fallback_for('ಕ');
    assert_eq!(take_requests(), [primary_reg.as_str()]);

    // Mark primary Regular exhausted: invalidates cache, removes any stale queued request, and
    // the next fallback lookup requests sibling Bold (without touching secondary yet).
    cadcraft_fonts::served::request(&primary_reg);
    let rev_before = ttf::revision();
    mark_failed(&primary_reg);
    assert!(is_failed(&primary_reg));
    assert_ne!(ttf::revision(), rev_before, "mark_failed must invalidate cached fallback lookups");
    assert!(take_requests().is_empty(), "mark_failed must drop queued request for exhausted stem");

    let _ = ttf::fallback_for('ಕ');
    assert_eq!(take_requests(), [primary_bold.as_str()], "next fallback must be sibling Bold");

    // Preload language request also skips exhausted Regular and picks sibling Bold.
    request_for_languages(["kn-IN"]);
    assert_eq!(take_requests(), [primary_bold.as_str()]);

    // If primary Bold also fails, fallback advances to the next family for the script.
    mark_failed(&primary_bold);
    let _ = ttf::fallback_for('ಕ');
    assert_eq!(take_requests(), [secondary_reg.as_str()], "next fallback must advance to secondary family");

    // Registering secondary Regular resolves the glyph.
    assert!(ttf::register_checked(&secondary_reg, single_char_sfnt('ಕ', secondary, "Regular")).is_some());
    assert!(ttf::fallback_for('ಕ').is_some_and(|f| f.has_glyph('ಕ') && f.family_name().as_deref() == Some(secondary)));

    // Registering a previously failed stem clears its failed mark.
    assert!(ttf::register_checked(&primary_bold, single_char_sfnt('ಖ', primary, "Bold")).is_some());
    assert!(!is_failed(&primary_bold));
}

#[test]
fn exhausted_regular_does_not_block_family_lookup_or_loaded_sibling() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let family = "Served Family Exhausted Test";
    let manifest = format!(
        "{family} | Regular | fonts/sfet/SFET-Regular.ttf | Latn\n\
         {family} | Bold | fonts/sfet/SFET-Bold.ttf | Latn\n"
    );
    let (parsed, skipped) = parse_manifest(&manifest);
    assert!(skipped.is_empty());
    add_fonts(&parsed);
    let _ = take_requests();

    let reg_stem = parsed[0].stem();
    let bold_stem = parsed[1].stem();

    // Initially family lookup queues Regular.
    assert!(ttf::find(family).is_none());
    assert_eq!(take_requests(), [reg_stem.as_str()]);

    // Once Regular is exhausted, explicit Regular lookup does not re-queue it,
    // while family lookup advances to sibling Bold.
    mark_failed(&reg_stem);
    assert!(ttf::find(&format!("{family} Regular")).is_none());
    assert!(take_requests().is_empty(), "explicit lookup for exhausted Regular must not re-queue it");

    assert!(ttf::find(family).is_none());
    assert_eq!(take_requests(), [bold_stem.as_str()], "family lookup must request unloaded sibling Bold");

    // Loading Bold makes family lookup return the loaded sibling immediately.
    assert!(ttf::register_checked(&bold_stem, single_char_sfnt('B', family, "Bold")).is_some());
    let resolved = ttf::find(family).expect("loaded Bold sibling stays usable when Regular is exhausted");
    assert!(resolved.has_glyph('B'));
    assert!(take_requests().is_empty());
}
