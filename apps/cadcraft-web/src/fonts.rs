//! Web font fetching:
//!
//! - [`BrowserFetcher`]: fetches compiled-in on-demand interface fonts served beside the wasm
//!   under `fonts/ui/` (published by `cargo xtask web-fonts`), checked against their build-time
//!   Subresource Integrity values.
//! - [`HostFonts`]: reads an optional `fonts/manifest.txt` served next to `index.html` in the
//!   craft-fonts manifest format, lists its families in font menus straight away via
//!   [`cadcraft_fonts::served`], fetches requested faces on demand by canonical stem (with the
//!   manifest's SHA-256 as Subresource Integrity and bounded exponential-backoff retries), and
//!   registers arriving faces in [`cadcraft_fonts::ttf`].

use std::collections::HashMap;
#[cfg(target_arch = "wasm32")]
use std::sync::{Arc, Mutex, PoisonError};

use cadcraft_fonts::served::ServedFont;
#[cfg(target_arch = "wasm32")]
use craft::ui::fonts::{FetchDone, FetchWake, FontFetcher};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast as _;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::closure::Closure;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_futures::JsFuture;

/// Timeout per fetched font file, in milliseconds.
#[cfg(target_arch = "wasm32")]
const FETCH_TIMEOUT_MS: i32 = 120_000;
/// Path of the optional host font manifest next to `index.html`.
const FONTS_MANIFEST: &str = "fonts/manifest.txt";
/// Largest host manifest accepted (matches `crates/fonts/build.rs`).
#[cfg(target_arch = "wasm32")]
const MAX_MANIFEST_BYTES: usize = 1 << 20;

/// Initial retry delay after a failed font download, in milliseconds.
const INITIAL_RETRY_MS: f64 = 1_000.0;
/// Upper bound on retry backoff delay between download attempts, in milliseconds.
const MAX_RETRY_MS: f64 = 30_000.0;
/// Maximum number of retries after the initial download attempt.
const MAX_RETRIES: u32 = 3;
/// Total download attempts per canonical stem before giving up (1 initial + 3 retries).
const MAX_ATTEMPTS: u32 = 1 + MAX_RETRIES;

/// Fetches served interface faces with the browser's `fetch`, and tracks retry time.
#[cfg(target_arch = "wasm32")]
pub struct BrowserFetcher;

#[cfg(target_arch = "wasm32")]
impl FontFetcher for BrowserFetcher {
    fn fetch(&self, url: &'static str, integrity: &'static str, done: FetchDone) {
        let integrity = (!integrity.is_empty()).then_some(integrity);
        wasm_bindgen_futures::spawn_local(async move { done(fetch(url, integrity, FETCH_TIMEOUT_MS).await) });
    }

    fn now(&self) -> f64 {
        cadcraft_ui_egui::now_ms() / 1000.0
    }

    fn after(&self, seconds: f64, wake: FetchWake) {
        let ms = (seconds * 1000.0).ceil().clamp(0.0, f64::from(i32::MAX)) as i32;
        wasm_bindgen_futures::spawn_local(async move {
            crate::api::sleep(ms).await;
            wake();
        });
    }
}

/// Outcome of recording a failed download attempt for a canonical stem.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FailureOutcome {
    /// Retry after this backoff delay, in milliseconds.
    RetryIn(f64),
    /// All download attempts are exhausted; terminal failure was just recorded.
    Exhausted,
    /// Stem is unknown, already loaded, or already terminally failed.
    Ignored,
}

/// Registers downloaded font payloads in [`cadcraft_fonts::ttf`]. When a payload is rejected as
/// empty, oversized, or invalid (e.g. an HTTP 200 HTML SPA fallback), marks its stem terminally
/// failed in [`cadcraft_fonts::served`] and returns the rejected stems so the caller records
/// exhaustion in [`HostFontsState`] and requests a repaint.
fn register_arrived(arrived: Vec<ArrivedFont>) -> Vec<String> {
    let mut rejected = Vec::new();
    for item in arrived {
        match cadcraft_fonts::ttf::register_checked(&item.stem, item.bytes) {
            Some(registered_families) => {
                if !registered_families.is_empty() && !registered_families.iter().any(|f| f.eq_ignore_ascii_case(&item.family)) {
                    log::warn!(
                        "a served font file listed as {:?} registers {:?}; the family in {FONTS_MANIFEST} should match the font's own",
                        item.family,
                        registered_families
                    );
                }
            }
            None => {
                log::warn!("served font {} is not a valid font file", item.file);
                cadcraft_fonts::served::mark_failed(&item.stem);
                rejected.push(item.stem);
            }
        }
    }
    rejected
}

/// Per-stem download status in [`HostFontsState`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum DownloadState {
    Pending,
    Loaded,
    Failed { attempts: u32, retry_after_ms: f64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HostFontFile {
    family: String,
    stem: String,
    file: String,
    integrity: Option<String>,
}

struct HostFontSlot {
    info: HostFontFile,
    attempts: u32,
    state: Option<DownloadState>,
}

#[derive(Debug, PartialEq, Eq)]
struct ArrivedFont {
    family: String,
    stem: String,
    file: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct HostFontsState {
    /// Deduplicated download entries keyed by canonical stem (`ServedFont::stem`), keeping only
    /// the first accepted manifest row per stem consistently with `cadcraft_fonts::served::add_fonts`.
    entries: HashMap<String, HostFontSlot>,
    /// Canonical stems in manifest order for deterministic retry scheduling.
    order: Vec<String>,
    /// Downloaded files waiting to be registered on the next frame.
    arrived: Vec<ArrivedFont>,
}

impl HostFontsState {
    fn sanitize_now(now_ms: f64) -> f64 {
        if now_ms.is_finite() && now_ms >= 0.0 { now_ms } else { 0.0 }
    }

    /// Exponential backoff delay in milliseconds after `attempts` failed attempts (1-based).
    fn backoff_ms(attempts: u32) -> f64 {
        let shift = attempts.saturating_sub(1).min(10);
        (INITIAL_RETRY_MS * f64::from(1u32 << shift)).min(MAX_RETRY_MS)
    }

    /// Populates the download catalog from parsed manifest entries, keeping the first accepted
    /// file for each canonical stem.
    fn set_manifest(&mut self, fonts: &[ServedFont]) {
        self.entries.clear();
        self.order.clear();
        for f in fonts {
            let stem = f.stem();
            if self.entries.contains_key(&stem) {
                continue;
            }
            self.order.push(stem.clone());
            self.entries.insert(
                stem.clone(),
                HostFontSlot {
                    info: HostFontFile { family: f.family.clone(), stem, file: f.file.clone(), integrity: f.integrity.clone() },
                    attempts: 0,
                    state: None,
                },
            );
        }
    }

    fn face_count(&self) -> usize {
        self.order.len()
    }

    /// Advances the per-stem download state machine at `now_ms`: starts newly requested stems and
    /// due retries, drains arrived font payloads ready for `ttf::register_checked`, and reports
    /// the milliseconds until the next pending retry (if any).
    fn poll_step(&mut self, requested: &[String], now_ms: f64) -> (Vec<HostFontFile>, Vec<ArrivedFont>, Option<f64>) {
        let now_ms = Self::sanitize_now(now_ms);
        let mut to_fetch = Vec::new();
        for stem in requested {
            let Some(slot) = self.entries.get_mut(stem) else { continue };
            let should_start = match slot.state {
                None => true,
                Some(DownloadState::Failed { attempts, retry_after_ms }) => attempts < MAX_ATTEMPTS && now_ms >= retry_after_ms,
                Some(DownloadState::Pending | DownloadState::Loaded) => false,
            };
            if should_start {
                slot.attempts = slot.attempts.saturating_add(1);
                slot.state = Some(DownloadState::Pending);
                to_fetch.push(slot.info.clone());
            }
        }
        for stem in &self.order {
            let Some(slot) = self.entries.get_mut(stem) else { continue };
            if let Some(DownloadState::Failed { attempts, retry_after_ms }) = slot.state
                && attempts < MAX_ATTEMPTS
                && now_ms >= retry_after_ms
            {
                slot.attempts = slot.attempts.saturating_add(1);
                slot.state = Some(DownloadState::Pending);
                to_fetch.push(slot.info.clone());
            }
        }
        let next_retry = self
            .order
            .iter()
            .filter_map(|stem| self.entries.get(stem))
            .filter_map(|slot| match slot.state {
                Some(DownloadState::Failed { attempts, retry_after_ms }) if attempts < MAX_ATTEMPTS => Some((retry_after_ms - now_ms).max(1.0)),
                _ => None,
            })
            .reduce(f64::min);
        (to_fetch, std::mem::take(&mut self.arrived), next_retry)
    }

    /// Marks `stem` as loaded and queues its bytes for `ttf::register_checked` on the next `poll`.
    fn record_success(&mut self, stem: &str, bytes: Vec<u8>) {
        let Some(slot) = self.entries.get_mut(stem) else { return };
        slot.state = Some(DownloadState::Loaded);
        self.arrived.push(ArrivedFont { family: slot.info.family.clone(), stem: slot.info.stem.clone(), file: slot.info.file.clone(), bytes });
    }

    /// Records a failed download attempt for `stem` at `now_ms`. Returns the backoff delay when
    /// another retry remains, [`FailureOutcome::Exhausted`] once [`MAX_ATTEMPTS`] are first
    /// exhausted, or [`FailureOutcome::Ignored`] when unknown, already loaded, or already
    /// terminally failed.
    fn record_failure(&mut self, stem: &str, now_ms: f64) -> FailureOutcome {
        let now_ms = Self::sanitize_now(now_ms);
        let Some(slot) = self.entries.get_mut(stem) else {
            return FailureOutcome::Ignored;
        };
        match slot.state {
            Some(DownloadState::Loaded) => return FailureOutcome::Ignored,
            Some(DownloadState::Failed { attempts, .. }) if attempts >= MAX_ATTEMPTS => {
                return FailureOutcome::Ignored;
            }
            _ => {}
        }
        let attempts = slot.attempts.max(1);
        if attempts < MAX_ATTEMPTS {
            let delay_ms = Self::backoff_ms(attempts);
            slot.state = Some(DownloadState::Failed { attempts, retry_after_ms: now_ms + delay_ms });
            FailureOutcome::RetryIn(delay_ms)
        } else {
            slot.state = Some(DownloadState::Failed { attempts, retry_after_ms: f64::INFINITY });
            FailureOutcome::Exhausted
        }
    }

    /// Marks `stem` terminally failed (e.g. after its downloaded payload was rejected as invalid).
    fn mark_exhausted(&mut self, stem: &str) {
        let Some(slot) = self.entries.get_mut(stem) else { return };
        slot.attempts = MAX_ATTEMPTS;
        slot.state = Some(DownloadState::Failed { attempts: MAX_ATTEMPTS, retry_after_ms: f64::INFINITY });
    }

    #[cfg(test)]
    fn state_of(&self, stem: &str) -> Option<DownloadState> {
        self.entries.get(stem).and_then(|slot| slot.state)
    }
}

/// Manages optional host-served fonts from `fonts/manifest.txt` beside `index.html`.
#[cfg(target_arch = "wasm32")]
pub struct HostFonts {
    state: Arc<Mutex<HostFontsState>>,
    ui_language: String,
}

#[cfg(target_arch = "wasm32")]
impl HostFonts {
    /// Begins loading `fonts/manifest.txt` in the background. A missing manifest (404) or HTML
    /// single-page-app fallback is treated as the normal "no host fonts" case.
    pub fn start(ctx: &egui::Context, ui_language: &str, browser_languages: &[String]) -> Self {
        let state = Arc::new(Mutex::new(HostFontsState::default()));
        cadcraft_fonts::served::set_ui_language(ui_language);
        let shared = Arc::clone(&state);
        let wake = ctx.clone();
        let initial_ui_language = ui_language.to_owned();
        let languages = browser_languages.to_vec();
        wasm_bindgen_futures::spawn_local(async move {
            let bytes = match fetch(FONTS_MANIFEST, None, FETCH_TIMEOUT_MS).await {
                Ok(bytes) => bytes,
                Err(e) => {
                    log::debug!("{FONTS_MANIFEST}: not loaded: {e}");
                    return;
                }
            };
            if bytes.len() > MAX_MANIFEST_BYTES {
                log::warn!("{FONTS_MANIFEST}: skipped (larger than {MAX_MANIFEST_BYTES} bytes)");
                return;
            }
            let text = String::from_utf8_lossy(&bytes);
            // A host that answers unknown paths with its HTML page (single-page app fallback).
            if text.trim_start().starts_with('<') {
                return;
            }
            let (fonts, skipped) = cadcraft_fonts::served::parse_manifest(&text);
            for reason in skipped {
                log::warn!("{FONTS_MANIFEST}: skipped {reason}");
            }
            let count = {
                let mut guard = shared.lock().unwrap_or_else(PoisonError::into_inner);
                guard.set_manifest(&fonts);
                guard.face_count()
            };
            log::info!("cadcraft-web: {count} served font faces");
            cadcraft_fonts::served::add_fonts(&fonts);
            cadcraft_fonts::served::request_for_languages(languages.iter().map(String::as_str).chain([initial_ui_language.as_str()]));
            wake.request_repaint();
        });
        Self { state, ui_language: ui_language.to_owned() }
    }

    /// Registers any arrived host fonts and dispatches browser fetches for newly requested
    /// canonical stems and due retries. Cheap when nothing is queued or waiting.
    pub fn poll(&mut self, ctx: &egui::Context, ui_language: &str) {
        if self.ui_language != ui_language {
            self.ui_language = ui_language.to_owned();
            cadcraft_fonts::served::set_ui_language(ui_language);
            cadcraft_fonts::served::request_for_languages([ui_language]);
        }
        let requested = cadcraft_fonts::served::take_requests();
        let now_ms = cadcraft_ui_egui::now_ms();
        let (to_fetch, arrived, next_retry) = self.state.lock().unwrap_or_else(PoisonError::into_inner).poll_step(&requested, now_ms);
        if let Some(wait_ms) = next_retry {
            let ms = wait_ms.ceil().clamp(1.0, f64::from(u32::MAX)) as u64;
            ctx.request_repaint_after(std::time::Duration::from_millis(ms));
        }
        for entry in to_fetch {
            let shared = Arc::clone(&self.state);
            let wake = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match fetch(&entry.file, entry.integrity.as_deref(), FETCH_TIMEOUT_MS).await {
                    Ok(bytes) => {
                        shared.lock().unwrap_or_else(PoisonError::into_inner).record_success(&entry.stem, bytes);
                        wake.request_repaint();
                    }
                    Err(e) => {
                        let outcome = shared.lock().unwrap_or_else(PoisonError::into_inner).record_failure(&entry.stem, cadcraft_ui_egui::now_ms());
                        match outcome {
                            FailureOutcome::RetryIn(delay_ms) => {
                                log::warn!("couldn't fetch served font {} (retrying in {delay_ms:.0} ms): {e}", entry.file);
                                let ms = delay_ms.ceil().clamp(0.0, f64::from(i32::MAX - 5)) as i32 + 5;
                                crate::api::sleep(ms).await;
                                wake.request_repaint();
                            }
                            FailureOutcome::Exhausted => {
                                log::error!("couldn't fetch served font {} after {MAX_ATTEMPTS} attempts: {e}", entry.file);
                                cadcraft_fonts::served::mark_failed(&entry.stem);
                                wake.request_repaint();
                            }
                            FailureOutcome::Ignored => {}
                        }
                    }
                }
            });
        }
        let rejected = register_arrived(arrived);
        if !rejected.is_empty() {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for stem in rejected {
                guard.mark_exhausted(&stem);
            }
            drop(guard);
            ctx.request_repaint();
        }
    }
}

/// GET `url` (a relative path on the same origin) with optional Subresource Integrity `integrity`,
/// aborted after `timeout_ms`.
#[cfg(target_arch = "wasm32")]
async fn fetch(url: &str, integrity: Option<&str>, timeout_ms: i32) -> Result<Vec<u8>, String> {
    if !cadcraft_fonts::served::is_relative_path(url) {
        return Err(format!("url must be a relative path: {url}"));
    }
    let window = web_sys::window().ok_or("no window")?;
    let abort = web_sys::AbortController::new().map_err(js)?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_mode(web_sys::RequestMode::SameOrigin);
    if let Some(sri) = integrity
        && !sri.is_empty()
    {
        init.set_integrity(sri);
    }
    init.set_signal(Some(&abort.signal()));
    let on_timeout = {
        let abort = abort.clone();
        Closure::<dyn FnMut()>::new(move || abort.abort())
    };
    let timer = window.set_timeout_with_callback_and_timeout_and_arguments_0(on_timeout.as_ref().unchecked_ref(), timeout_ms).map_err(js)?;
    let result = async {
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await.map_err(js)?.dyn_into().map_err(js)?;
        if !response.ok() {
            return Err(format!("HTTP {} for {url}", response.status()));
        }
        let buffer = JsFuture::from(response.array_buffer().map_err(js)?).await.map_err(js)?;
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }
    .await;
    window.clear_timeout_with_handle(timer);
    // Kept alive until the timer can no longer fire.
    drop(on_timeout);
    result
}

#[cfg(target_arch = "wasm32")]
fn js(e: wasm_bindgen::JsValue) -> String {
    format!("{e:?}")
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use cadcraft_fonts::served::{add_fonts, is_failed, mark_failed, parse_manifest, take_requests};
    use cadcraft_fonts::ttf;

    use super::{DownloadState, FailureOutcome, HostFontsState, INITIAL_RETRY_MS, MAX_ATTEMPTS, register_arrived};

    /// Serialises tests that touch the process-wide `served` request queue and `ttf` cache.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn duplicate_family_style_rows_map_deterministically_to_first_accepted_file() {
        let manifest = "\
            Open Sans | Regular | fonts/open-sans/First-Regular.ttf\n\
            Open Sans | Regular | fonts/open-sans/Second-Regular.ttf\n\
            Open Sans | regular | fonts/open-sans/Third-Regular.ttf\n\
            Open Sans | Bold | fonts/open-sans/OpenSans-Bold.ttf\n";
        let (fonts, skipped) = parse_manifest(manifest);
        assert!(skipped.is_empty());

        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);
        assert_eq!(state.face_count(), 2, "duplicate canonical stems collapse to one slot");

        let (to_fetch, arrived, next_retry) = state.poll_step(&["opensans-regular".to_string()], 0.0);
        assert!(arrived.is_empty());
        assert_eq!(next_retry, None);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, "opensans-regular");
        assert_eq!(to_fetch[0].file, "fonts/open-sans/First-Regular.ttf");
    }

    #[test]
    fn requesting_one_face_fetches_only_its_stem_and_keeps_loaded_faces_when_sibling_fails() {
        let manifest = "\
            Lato | Regular | fonts/lato/Lato-Regular.ttf\n\
            Lato | Bold | fonts/lato/Lato-Bold.ttf\n\
            Lato | Italic | fonts/lato/Lato-Italic.ttf\n";
        let (fonts, _) = parse_manifest(manifest);
        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);

        // Requesting Regular fetches only Regular, not Bold or Italic.
        let (to_fetch, _, _) = state.poll_step(&["lato-regular".to_string()], 10.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].file, "fonts/lato/Lato-Regular.ttf");
        assert_eq!(state.state_of("lato-regular"), Some(DownloadState::Pending));
        assert_eq!(state.state_of("lato-bold"), None);

        // Regular completes and stays Loaded even when Bold later fails.
        state.record_success("lato-regular", vec![1, 2, 3, 4]);
        assert_eq!(state.state_of("lato-regular"), Some(DownloadState::Loaded));
        let (to_fetch, arrived, _) = state.poll_step(&["lato-bold".to_string()], 20.0);
        assert_eq!(arrived.len(), 1);
        assert_eq!(arrived[0].stem, "lato-regular");
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, "lato-bold");

        assert_eq!(state.record_failure("lato-bold", 50.0), FailureOutcome::RetryIn(INITIAL_RETRY_MS));
        assert_eq!(state.state_of("lato-regular"), Some(DownloadState::Loaded));
        assert_eq!(state.state_of("lato-bold"), Some(DownloadState::Failed { attempts: 1, retry_after_ms: 50.0 + INITIAL_RETRY_MS }));
        assert_eq!(state.state_of("lato-italic"), None);
    }

    #[test]
    fn failed_download_retries_after_backoff_and_succeeds() {
        let (fonts, _) = parse_manifest("Vazirmatn | Regular | fonts/v/Vazirmatn-Regular.ttf | Arab\n");
        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);
        let stem = "vazirmatn-regular";

        // Initial request transitions None -> Pending.
        let (to_fetch, _, next_retry) = state.poll_step(&[stem.to_string()], 100.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(next_retry, None);
        assert_eq!(state.state_of(stem), Some(DownloadState::Pending));

        // Failure transitions Pending -> Failed { attempts: 1, retry_after_ms: 1150.0 }.
        let delay = state.record_failure(stem, 150.0);
        assert_eq!(delay, FailureOutcome::RetryIn(1_000.0));
        assert_eq!(state.state_of(stem), Some(DownloadState::Failed { attempts: 1, retry_after_ms: 1_150.0 }));

        // Polling before retry_after_ms (even if re-requested) waits for backoff.
        let (to_fetch, _, next_retry) = state.poll_step(&[stem.to_string()], 600.0);
        assert!(to_fetch.is_empty());
        assert_eq!(next_retry, Some(550.0));
        assert_eq!(state.state_of(stem), Some(DownloadState::Failed { attempts: 1, retry_after_ms: 1_150.0 }));

        // Polling once backoff expires automatically retries even with no new request in queue.
        let (to_fetch, _, next_retry) = state.poll_step(&[], 1_150.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, stem);
        assert_eq!(next_retry, None);
        assert_eq!(state.state_of(stem), Some(DownloadState::Pending));

        // Retry succeeds -> Loaded, delivers bytes once, and never re-fetches.
        state.record_success(stem, vec![0, 1, 0, 0]);
        assert_eq!(state.state_of(stem), Some(DownloadState::Loaded));
        let (to_fetch, arrived, next_retry) = state.poll_step(&[stem.to_string()], 2_000.0);
        assert!(to_fetch.is_empty());
        assert_eq!(next_retry, None);
        assert_eq!(arrived.len(), 1);
        assert_eq!(arrived[0].bytes, [0, 1, 0, 0]);
    }

    #[test]
    fn failed_download_stops_after_max_attempts() {
        let (fonts, _) = parse_manifest("BIZ UDPGothic | Regular | fonts/b/BIZ.ttf | Jpan\n");
        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);
        let stem = "bizudpgothic-regular";

        // Attempt 1 at t = 0.
        let (to_fetch, _, _) = state.poll_step(&[stem.to_string()], 0.0);
        assert_eq!(to_fetch.len(), 1);

        let mut now = 10.0;
        let expected_delays = [1_000.0, 2_000.0, 4_000.0];
        for (idx, expected_delay) in expected_delays.into_iter().enumerate() {
            let attempts = u32::try_from(idx + 1).unwrap_or(1);
            assert_eq!(state.record_failure(stem, now), FailureOutcome::RetryIn(expected_delay));
            assert_eq!(state.state_of(stem), Some(DownloadState::Failed { attempts, retry_after_ms: now + expected_delay }));
            now += expected_delay;
            let (retry_batch, _, _) = state.poll_step(&[], now);
            assert_eq!(retry_batch.len(), 1, "retry {} should dispatch at {now}", idx + 1);
            now += 10.0;
        }

        // Final attempt fails (attempts == MAX_ATTEMPTS): no more retries scheduled or dispatched.
        assert_eq!(state.record_failure(stem, now), FailureOutcome::Exhausted);
        assert_eq!(state.record_failure(stem, now + 50.0), FailureOutcome::Ignored);
        assert_eq!(state.state_of(stem), Some(DownloadState::Failed { attempts: MAX_ATTEMPTS, retry_after_ms: f64::INFINITY }));
        let (to_fetch, _, next_retry) = state.poll_step(&[stem.to_string()], now + 1_000_000.0);
        assert!(to_fetch.is_empty(), "must stop retrying once MAX_ATTEMPTS is reached");
        assert_eq!(next_retry, None);
    }

    #[test]
    fn exhausted_regular_publishes_terminal_failure_and_requests_sibling_fallback() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let family = "Web Exhausted Fallback Test";
        let manifest = format!(
            "{family} | Regular | fonts/weft/WEFT-Regular.ttf | Ethi\n\
             {family} | Bold | fonts/weft/WEFT-Bold.ttf | Ethi\n"
        );
        let (fonts, skipped) = parse_manifest(&manifest);
        assert!(skipped.is_empty());
        add_fonts(&fonts);
        let _ = take_requests();

        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);
        let reg_stem = fonts[0].stem();
        let bold_stem = fonts[1].stem();

        // First fallback lookup caches miss and requests Regular.
        let _ = ttf::fallback_for('ሀ');
        let requested = take_requests();
        assert_eq!(requested, [reg_stem.as_str()]);
        let (to_fetch, _, _) = state.poll_step(&requested, 0.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, reg_stem);

        // Exhaust all MAX_ATTEMPTS for Regular.
        let mut now = 10.0;
        for _ in 0..3 {
            let outcome = state.record_failure(&reg_stem, now);
            let FailureOutcome::RetryIn(delay_ms) = outcome else {
                panic!("expected RetryIn, got {outcome:?}");
            };
            assert!(!is_failed(&reg_stem));
            now += delay_ms;
            let (retry_batch, _, _) = state.poll_step(&[], now);
            assert_eq!(retry_batch.len(), 1);
            now += 10.0;
        }
        let gen_before_fail = ttf::generation();
        let rev_before_fail = ttf::revision();
        let final_outcome = state.record_failure(&reg_stem, now);
        assert_eq!(final_outcome, FailureOutcome::Exhausted);
        mark_failed(&reg_stem);
        assert!(is_failed(&reg_stem));
        assert_ne!(ttf::generation(), gen_before_fail, "terminal failure must bump font generation");
        assert_ne!(ttf::revision(), rev_before_fail, "terminal failure must invalidate cached lookups");

        // Duplicate failure error is ignored.
        assert_eq!(state.record_failure(&reg_stem, now + 10.0), FailureOutcome::Ignored);

        // Next lookup automatically skips exhausted Regular and requests sibling Bold.
        let _ = ttf::fallback_for('ሀ');
        let next_req = take_requests();
        assert_eq!(next_req, [bold_stem.as_str()], "must request sibling Bold after Regular exhausts retries");
        let (to_fetch, _, _) = state.poll_step(&next_req, now + 20.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, bold_stem);
    }

    #[test]
    fn invalid_arrived_payload_marks_stem_failed_and_requests_sibling_fallback() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let family = "Web Invalid Payload Fallback";
        let manifest = format!(
            "{family} | Regular | fonts/wipf/WIPF-Regular.ttf | Sinh\n\
             {family} | Bold | fonts/wipf/WIPF-Bold.ttf | Sinh\n"
        );
        let (fonts, skipped) = parse_manifest(&manifest);
        assert!(skipped.is_empty());
        add_fonts(&fonts);
        let _ = take_requests();

        let mut state = HostFontsState::default();
        state.set_manifest(&fonts);
        let reg_stem = fonts[0].stem();
        let bold_stem = fonts[1].stem();

        // Lookup caches miss and requests Regular.
        let _ = ttf::fallback_for('අ');
        let requested = take_requests();
        assert_eq!(requested, [reg_stem.as_str()]);
        let (to_fetch, _, _) = state.poll_step(&requested, 0.0);
        assert_eq!(to_fetch.len(), 1);

        // Host answers HTTP 200 with HTML (SPA fallback).
        state.record_success(&reg_stem, b"<!doctype html>".to_vec());
        let (_, arrived, _) = state.poll_step(&[], 10.0);
        assert_eq!(arrived.len(), 1);

        let rev_before = ttf::revision();
        let rejected = register_arrived(arrived);
        assert_eq!(rejected, [reg_stem.as_str()]);
        for stem in &rejected {
            state.mark_exhausted(stem);
        }
        assert!(is_failed(&reg_stem));
        assert_eq!(state.state_of(&reg_stem), Some(DownloadState::Failed { attempts: MAX_ATTEMPTS, retry_after_ms: f64::INFINITY }));
        assert_ne!(ttf::revision(), rev_before, "rejected payload must invalidate cached lookups");

        // Re-requesting Regular is ignored; next fallback lookup advances to sibling Bold.
        let (to_fetch, _, next_retry) = state.poll_step(std::slice::from_ref(&reg_stem), 1_000_000.0);
        assert!(to_fetch.is_empty());
        assert_eq!(next_retry, None);

        let _ = ttf::fallback_for('අ');
        let next_req = take_requests();
        assert_eq!(next_req, [bold_stem.as_str()], "invalid Regular payload must advance fallback to Bold");
        let (to_fetch, _, _) = state.poll_step(&next_req, 1_000_010.0);
        assert_eq!(to_fetch.len(), 1);
        assert_eq!(to_fetch[0].stem, bold_stem);
    }
}
