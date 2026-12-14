//! The page's commit: a Save in a live room publishes the room's file to the cabinet.
//!
//! The desktop app has no commit button because the file belongs to the cabinet; a page reaches
//! the cabinet with `fetch`. A Save writes the drawing as DXF (the same writer the application
//! uses), carries the room's version in a [`Publication`] and posts it to `?cabinet=`. The page
//! marks the document saved when the local write succeeds; the cabinet's answer is asynchronous
//! and a refusal is logged rather than replayed, so a later Save retries with the room's next
//! version.
//!
//! [`plan_checkpoint`] counts what the format cannot keep before writing; the publication carries
//! both ADR-0009 lists to the cabinet's audit.

use std::cell::RefCell;

use cadcraft_collab_commit::{CommitFormat, Publication, plan_checkpoint};
use cadcraft_doc::Drawing;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Request, RequestInit, RequestMode, Response};

thread_local! {
    /// The cabinet endpoint (`?cabinet=`) and the file id it names.
    static CABINET: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The room's authoritative drawing and version, refreshed when the replica moves.
    static LATEST: RefCell<Option<(Drawing, u64)>> = const { RefCell::new(None) };
}

/// The page asked for a commit: every Save posts to `cabinet` as `file_id`.
pub fn configure(cabinet: &str, file_id: &str) {
    CABINET.with(|slot| *slot.borrow_mut() = Some(format!("{cabinet}\u{1f}{file_id}")));
}

/// The replica moved: remember what a commit would write.
pub fn track(drawing: Drawing, version: u64) {
    LATEST.with(|slot| *slot.borrow_mut() = Some((drawing, version)));
}

/// The engine's delivery hook: a Save posts the room's file to the cabinet, or downloads it when
/// the page named no cabinet. An asynchronous answer cannot fail a save that already happened;
/// a refusal is logged, and the next Save carries the room's next version.
pub fn deliver(name: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
    let Some((url, file_id)) = CABINET
        .with(|slot| slot.borrow().clone())
        .and_then(|configured| configured.split_once('\u{1f}').map(|(url, file_id)| (url.to_owned(), file_id.to_owned())))
    else {
        return crate::download::download(name, mime, bytes);
    };
    let Some((drawing, version)) = LATEST.with(|slot| slot.borrow().clone()) else {
        return crate::download::download(name, mime, bytes);
    };
    let plan = plan_checkpoint(&drawing, version, CommitFormat::Dxf).map_err(|error| error.to_string())?;
    let publication = Publication::new(&plan, file_id, name, None::<String>);
    if let Some(warning) = publication.warning() {
        log::warn!("the commit loses objects: {warning}");
    }
    let body = serde_json::to_string(&publication).map_err(|error| error.to_string())?;
    spawn_local(async move {
        if let Err(error) = post(&url, &body).await {
            log::error!("the cabinet refused the commit: {error}");
        }
    });
    Ok(())
}

async fn post(url: &str, body: &str) -> Result<(), String> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_mode(RequestMode::Cors);
    init.set_body(&wasm_bindgen::JsValue::from_str(body));
    let request = Request::new_with_str_and_init(url, &init).map_err(describe)?;
    request.headers().set("content-type", "application/json").map_err(describe)?;
    let window = web_sys::window().ok_or_else(|| "the page has no window".to_owned())?;
    let response: Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(describe)?.dyn_into().map_err(describe)?;
    if !response.ok() {
        return Err(format!("the cabinet answered {}", response.status()));
    }
    Ok(())
}

fn describe(error: wasm_bindgen::JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::JSON::stringify(&error).ok().and_then(|value| value.as_string()))
        .unwrap_or_else(|| "unknown error".to_owned())
}
