//! Web font fetching:
//!
//! - [`BrowserFetcher`]: fetches compiled-in on-demand interface fonts served beside the wasm
//!   under `fonts/ui/` (published by `cargo xtask web-fonts`), checked against their build-time
//!   Subresource Integrity values.
//! - [`HostFonts`]: reads an optional `fonts/manifest.txt` served next to `index.html` in the
//!   craft-fonts manifest format, lists its families in font menus straight away via
//!   [`cadcraft_fonts::served`], fetches a family's files on first use (with the manifest's
//!   SHA-256 as Subresource Integrity), and registers arriving faces in [`cadcraft_fonts::ttf`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::fonts::{FetchDone, FetchWake, FontFetcher};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

/// Timeout per fetched font file, in milliseconds.
const FETCH_TIMEOUT_MS: i32 = 120_000;
/// Path of the optional host font manifest next to `index.html`.
const FONTS_MANIFEST: &str = "fonts/manifest.txt";
/// Largest host manifest accepted (matches `crates/fonts/build.rs`).
const MAX_MANIFEST_BYTES: usize = 1 << 20;

/// Fetches served interface faces with the browser's `fetch`, and tracks retry time.
pub struct BrowserFetcher;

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

#[derive(Clone)]
struct HostFontFile {
    stem: String,
    file: String,
    integrity: Option<String>,
}

struct ArrivedFont {
    family: String,
    stem: String,
    file: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct HostFontsState {
    /// Files per family from `fonts/manifest.txt`.
    files: HashMap<String, Vec<HostFontFile>>,
    /// Families already fetched (each family is fetched at most once).
    fetched: HashSet<String>,
    /// Downloaded files waiting to be registered on the next frame.
    arrived: Vec<ArrivedFont>,
}

/// Manages optional host-served fonts from `fonts/manifest.txt` beside `index.html`.
pub struct HostFonts {
    state: Arc<Mutex<HostFontsState>>,
    ui_language: String,
}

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
            let mut files: HashMap<String, Vec<HostFontFile>> = HashMap::new();
            for f in &fonts {
                files.entry(f.family.clone()).or_default().push(HostFontFile {
                    stem: f.stem(),
                    file: f.file.clone(),
                    integrity: f.integrity.clone(),
                });
            }
            log::info!("cadcraft-web: {} served font families", files.len());
            shared.lock().unwrap_or_else(PoisonError::into_inner).files = files;
            cadcraft_fonts::served::add_fonts(&fonts);
            cadcraft_fonts::served::request_for_languages(languages.iter().map(String::as_str).chain([initial_ui_language.as_str()]));
            wake.request_repaint();
        });
        Self { state, ui_language: ui_language.to_owned() }
    }

    /// Registers any arrived host fonts and dispatches browser fetches for newly requested
    /// families. Cheap when nothing is queued or waiting.
    pub fn poll(&mut self, ctx: &egui::Context, ui_language: &str) {
        if self.ui_language != ui_language {
            self.ui_language = ui_language.to_owned();
            cadcraft_fonts::served::set_ui_language(ui_language);
            cadcraft_fonts::served::request_for_languages([ui_language]);
        }
        let requested = cadcraft_fonts::served::take_requests();
        let (to_fetch, arrived) = {
            let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut to_fetch = Vec::new();
            for family in requested {
                if let Some(files) = s.files.get(&family).cloned()
                    && s.fetched.insert(family.clone())
                {
                    to_fetch.extend(files.into_iter().map(|entry| (family.clone(), entry)));
                }
            }
            (to_fetch, std::mem::take(&mut s.arrived))
        };
        for (family, entry) in to_fetch {
            let shared = Arc::clone(&self.state);
            let wake = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match fetch(&entry.file, entry.integrity.as_deref(), FETCH_TIMEOUT_MS).await {
                    Ok(bytes) => {
                        shared.lock().unwrap_or_else(PoisonError::into_inner).arrived.push(ArrivedFont {
                            family,
                            stem: entry.stem,
                            file: entry.file,
                            bytes,
                        });
                        wake.request_repaint();
                    }
                    Err(e) => log::error!("couldn't fetch served font {}: {e}", entry.file),
                }
            });
        }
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
                None => log::warn!("served font {} is not a valid font file", item.file),
            }
        }
    }
}

/// GET `url` (a relative path on the same origin) with optional Subresource Integrity `integrity`,
/// aborted after `timeout_ms`.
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

fn js(e: wasm_bindgen::JsValue) -> String {
    format!("{e:?}")
}
