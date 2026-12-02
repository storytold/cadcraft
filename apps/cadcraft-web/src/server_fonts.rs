//! Fonts published next to the web app ("server fonts").
//!
//! At startup the web shell fetches `fonts/manifest.json` relative to the page, then downloads
//! each listed font file from the same folder and installs it into [`cadcraft_fonts::ttf`]. A
//! missing manifest (HTTP 404) is silent.
//!
//! Manifest parsing and path validation live here as plain Rust and are tested natively; network
//! fetching runs on `wasm32` only.

use std::collections::HashSet;

/// Where the manifest lives relative to the page. Listed files resolve relative to its folder.
#[cfg(target_arch = "wasm32")]
pub const MANIFEST_URL: &str = "fonts/manifest.json";
/// Most entries one manifest may list; further entries are skipped.
pub const MAX_ENTRIES: usize = 200;
/// Most total bytes loaded from one server font manifest (wasm memory is bounded).
#[cfg(target_arch = "wasm32")]
pub const MAX_TOTAL_BYTES: usize = 256 << 20;

/// Why a server font manifest could not be parsed.
#[derive(Debug, PartialEq, Eq)]
pub enum ManifestError {
    Invalid(String),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Invalid(why) = self;
        write!(f, "invalid server font manifest: {why}")
    }
}

/// Parse `{"fonts": [...]}` into ordered deduplicated relative font file paths and skipped items
/// with reasons.
pub fn parse_manifest(text: &str) -> Result<(Vec<String>, Vec<(String, String)>), ManifestError> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| ManifestError::Invalid(e.to_string()))?;
    let list = json.get("fonts").and_then(|f| f.as_array()).ok_or_else(|| ManifestError::Invalid("expected {\"fonts\": [...]}".into()))?;
    let (mut files, mut skipped, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    for entry in list {
        let name = match entry {
            serde_json::Value::String(s) => Some(s.as_str()),
            serde_json::Value::Object(o) => o.get("file").and_then(|f| f.as_str()),
            _ => None,
        };
        let Some(name) = name else {
            skipped.push((entry.to_string(), "not a file name or an object with \"file\"".to_string()));
            continue;
        };
        if let Err(why) = check_path(name) {
            skipped.push((name.to_string(), why.to_string()));
        } else if files.len() >= MAX_ENTRIES {
            skipped.push((name.to_string(), format!("more than {MAX_ENTRIES} fonts")));
        } else if seen.insert(name.to_string()) {
            files.push(name.to_string());
        }
    }
    Ok((files, skipped))
}

/// Listed font paths must stay inside the `fonts/` folder: relative, no `..`, no scheme or query,
/// and carrying a font extension CADCraft decodes.
fn check_path(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains(':') || name.contains('?') || name.contains('#') {
        return Err("must be a relative path inside the fonts folder");
    }
    if name.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err("must not contain empty, . or .. parts");
    }
    if name.chars().any(char::is_control) {
        return Err("contains a control character");
    }
    if !cadcraft_fonts::ttf::is_font_file_name(name) {
        return Err("not a font file name (ttf, otf, ttc, otc)");
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub use fetch::load_all;

#[cfg(target_arch = "wasm32")]
mod fetch {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::JsValue;

    use super::{MANIFEST_URL, MAX_TOTAL_BYTES, parse_manifest};

    async fn get(url: &str) -> Result<Option<web_sys::Response>, String> {
        let window = web_sys::window().ok_or("no window")?;
        let response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url)).await.map_err(|e| format!("{e:?}"))?;
        let response: web_sys::Response = response.dyn_into().map_err(|_| "not a response".to_string())?;
        if response.status() == 404 {
            return Ok(None);
        }
        if !response.ok() {
            return Err(format!("HTTP {}", response.status()));
        }
        Ok(Some(response))
    }

    fn encode(path: &str) -> String {
        path.split('/').map(|part| String::from(js_sys::encode_uri_component(part))).collect::<Vec<_>>().join("/")
    }

    async fn bytes_of(response: &web_sys::Response) -> Result<Vec<u8>, JsValue> {
        let buffer = wasm_bindgen_futures::JsFuture::from(response.array_buffer()?).await?;
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    async fn fetch_manifest_text() -> Option<String> {
        match get(MANIFEST_URL).await {
            Ok(Some(response)) => match response.text() {
                Ok(promise) => wasm_bindgen_futures::JsFuture::from(promise).await.ok().and_then(|t| t.as_string()),
                Err(_) => None,
            },
            Ok(None) => None,
            Err(e) => {
                log::warn!("server fonts: {MANIFEST_URL}: {e}");
                None
            }
        }
    }

    /// Fetch `fonts/manifest.json` and install each listed font into [`cadcraft_fonts::ttf`].
    pub fn load_all(ctx: egui::Context) {
        wasm_bindgen_futures::spawn_local(async move {
            let Some(text) = fetch_manifest_text().await else { return };
            let (files, skipped) = match parse_manifest(&text) {
                Ok(parsed) => parsed,
                Err(e) => {
                    log::warn!("server fonts: {e}");
                    return;
                }
            };
            for (name, why) in skipped {
                log::warn!("server fonts: skipped {name:?}: {why}");
            }
            let folder = MANIFEST_URL.rsplit_once('/').map_or("", |(dir, _)| dir);
            let (mut total, mut added) = (0usize, 0usize);
            for file in files {
                let url = format!("{folder}/{}", encode(&file));
                let Ok(Some(response)) = get(&url).await.map_err(|e| log::warn!("server fonts: {file:?}: {e}")) else {
                    continue;
                };
                let Ok(bytes) = bytes_of(&response).await.map_err(|e| log::warn!("server fonts: couldn't read {file:?}: {e:?}")) else {
                    continue;
                };
                if bytes.len() > cadcraft_fonts::ttf::MAX_RUNTIME_FONT_BYTES {
                    log::warn!("server fonts: {file:?} is too large; skipped");
                    continue;
                }
                total = total.saturating_add(bytes.len());
                if total > MAX_TOTAL_BYTES {
                    log::warn!("server fonts: stopped at {file:?}: more than {} MB in all", MAX_TOTAL_BYTES >> 20);
                    break;
                }
                match cadcraft_fonts::ttf::install_font(&file, bytes) {
                    Ok(_) => {
                        added += 1;
                        ctx.request_repaint();
                    }
                    Err(cadcraft_fonts::ttf::FontInstallError::AlreadyAvailable(_)) => {}
                    Err(e) => log::warn!("server fonts: {file:?} skipped: {e}"),
                }
            }
            if added > 0 {
                log::info!("server fonts: {added} added");
            }
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<String> {
        parse_manifest(text).map(|(f, _)| f).unwrap_or_default()
    }

    #[test]
    fn reads_names_and_objects_in_order_without_duplicates() {
        let text = r#"{"fonts": ["A.ttf", {"file": "sub/B.ttc", "note": "x"}, "A.ttf"]}"#;
        assert_eq!(files(text), ["A.ttf", "sub/B.ttc"]);
    }

    #[test]
    fn skips_paths_that_leave_the_folder() {
        let text = r#"{"fonts": ["../A.ttf", "/etc/A.ttf", "https://x.test/A.ttf", "a\\b.ttf", "a/../b.ttf", "a//b.ttf", "A.ttf?x", "A.txt", "", 7, {"nofile": 1}, "ok.otf"]}"#;
        let (good, skipped) = parse_manifest(text).unwrap_or_default();
        assert_eq!(good, ["ok.otf"]);
        assert_eq!(skipped.len(), 11);
    }

    #[test]
    fn caps_the_number_of_fonts() {
        let list: Vec<String> = (0..MAX_ENTRIES + 5).map(|i| format!("\"f{i}.ttf\"")).collect();
        let (good, skipped) = parse_manifest(&format!("{{\"fonts\": [{}]}}", list.join(","))).unwrap_or_default();
        assert_eq!((good.len(), skipped.len()), (MAX_ENTRIES, 5));
    }

    #[test]
    fn rejects_other_shapes() {
        for text in ["", "[]", "{}", r#"{"fonts": "A.ttf"}"#, "not json"] {
            assert!(parse_manifest(text).is_err(), "{text}");
        }
        assert_eq!(files(r#"{"fonts": []}"#), Vec::<String>::new());
    }
}
