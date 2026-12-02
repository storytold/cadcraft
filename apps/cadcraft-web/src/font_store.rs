//! Runtime fonts kept in IndexedDB (`cadcraft` / `fonts`) so user uploads and host-preloaded
//! font packs load cleanly on startup across reloads without hitting localStorage's ~5 MB cap.
//! Storage failures are logged and skipped: a font that cannot be saved still works for the
//! current session.

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{IdbDatabase, IdbRequest, IdbTransactionMode};

const DB_NAME: &str = "cadcraft";
const STORE: &str = "fonts";

fn js(e: JsValue) -> String {
    format!("{e:?}")
}

/// Wait for an IndexedDB request and return its result.
async fn done(req: &IdbRequest) -> Result<JsValue, String> {
    let promise = js_sys::Promise::new(&mut |resolve: js_sys::Function, reject: js_sys::Function| {
        let ok_req = req.clone();
        let ok = Closure::once_into_js(move || {
            let _ = resolve.call1(&JsValue::NULL, &ok_req.result().unwrap_or(JsValue::UNDEFINED));
        });
        let err = Closure::once_into_js(move || {
            let _ = reject.call1(&JsValue::NULL, &JsValue::from_str("IndexedDB request failed"));
        });
        req.set_onsuccess(Some(ok.unchecked_ref()));
        req.set_onerror(Some(err.unchecked_ref()));
    });
    wasm_bindgen_futures::JsFuture::from(promise).await.map_err(js)
}

/// Open the IndexedDB font database, creating its object store on first use.
async fn open() -> Result<IdbDatabase, String> {
    let factory = web_sys::window().ok_or("no window")?.indexed_db().map_err(js)?.ok_or("IndexedDB is unavailable")?;
    let req = factory.open_with_u32(DB_NAME, 1).map_err(js)?;
    let upgrade_req = req.clone();
    let upgrade = Closure::<dyn FnMut()>::new(move || {
        if let Ok(db) = upgrade_req.result().and_then(|r| r.dyn_into::<IdbDatabase>())
            && !db.object_store_names().contains(STORE)
            && let Err(e) = db.create_object_store(STORE)
        {
            log::error!("couldn't make the font store: {e:?}");
        }
    });
    req.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let db = done(&req).await;
    req.set_onupgradeneeded(None);
    drop(upgrade);
    db?.dyn_into::<IdbDatabase>().map_err(js)
}

async fn store_async(name: String, bytes: Vec<u8>) -> Result<(), String> {
    let db = open().await?;
    let store = db.transaction_with_str_and_mode(STORE, IdbTransactionMode::Readwrite).map_err(js)?.object_store(STORE).map_err(js)?;
    let req = store.put_with_key(&js_sys::Uint8Array::from(bytes.as_slice()), &JsValue::from_str(&name)).map_err(js)?;
    done(&req).await.map(|_| ())
}

/// Persist font file `bytes` under `name` for subsequent visits.
pub fn store(name: &str, bytes: &[u8]) {
    let (name, bytes) = (name.to_string(), bytes.to_vec());
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(e) = store_async(name.clone(), bytes).await {
            log::error!("couldn't keep the font {name} for the next visit: {e}");
        }
    });
}

/// Load every font stored in IndexedDB into [`cadcraft_fonts::ttf`], then request a repaint so
/// UI language detection and CAD drawing text pick them up immediately.
pub fn load_all(ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        let r: Result<usize, String> = async {
            let db = open().await?;
            let store = db.transaction_with_str(STORE).map_err(js)?.object_store(STORE).map_err(js)?;
            let keys = done(&store.get_all_keys().map_err(js)?).await?;
            let values = done(&store.get_all().map_err(js)?).await?;
            let (keys, values) = (js_sys::Array::from(&keys), js_sys::Array::from(&values));
            let mut added = 0usize;
            for i in 0..keys.length().min(values.length()) {
                let Some(name) = keys.get(i).as_string() else { continue };
                let Ok(bytes) = values.get(i).dyn_into::<js_sys::Uint8Array>() else { continue };
                if bytes.length() as usize > cadcraft_fonts::ttf::MAX_RUNTIME_FONT_BYTES {
                    log::warn!("stored font {name} is too large; skipped");
                    continue;
                }
                match cadcraft_fonts::ttf::install_font(&name, bytes.to_vec()) {
                    Ok(_) => added += 1,
                    Err(cadcraft_fonts::ttf::FontInstallError::AlreadyAvailable(_)) => {}
                    Err(e) => log::warn!("stored font {name} skipped: {e}"),
                }
            }
            Ok(added)
        }
        .await;
        match r {
            Ok(added) if added > 0 => log::info!("stored fonts: {added} loaded"),
            Ok(_) => {}
            Err(e) => log::warn!("no stored fonts: {e}"),
        }
        ctx.request_repaint();
    });
}
