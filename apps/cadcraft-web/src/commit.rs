//! The page's commit: a Save in a live room publishes the room's file to the cabinet.
//!
//! The desktop app has no commit button because the file belongs to the cabinet; a page reaches
//! the cabinet with `fetch`. A Save writes the drawing as DXF (the same writer the application
//! uses), carries the room's version in a [`Publication`] and posts it to `?cabinet=`. The engine
//! keeps the drawing unsaved while the cabinet's answer is on its way ([`Delivery::Pending`]): a
//! `200`/`201` marks the captured snapshot saved and remembers the returned etag as the next
//! commit's `expectedVersion`; a refusal or a conflict drops the job and leaves the document
//! unsaved; a dropped connection or a `5xx` keeps the same job queued and sends it again, so a
//! pending commit survives the drop and is delivered. A conflict downloads the built bytes as a
//! copy the user can keep (TASK.md §6).
//!
//! [`plan_checkpoint`] counts what the format cannot keep before writing; the publication carries
//! both ADR-0009 lists to the cabinet's audit.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use cadcraft_collab_commit::{CommitFormat, Publication, SaveQueue, Settled, Step, Verdict, plan_checkpoint};
use cadcraft_doc::Drawing;
use cadcraft_engine::cmd::file::Delivery;
use cadcraft_ui_egui::CadApp;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Request, RequestInit, RequestMode, Response};

struct Cabinet {
    url: String,
    file_id: String,
}

struct Latest {
    uid: u64,
    drawing: Drawing,
    version: u64,
}

#[derive(Default)]
struct State {
    cabinet: Option<Cabinet>,
    latest: Option<Latest>,
    queue: SaveQueue,
    /// The drawing each waiting job belongs to, by [`Publication::identity`].
    snapshots: HashMap<String, u64>,
    /// Answers from the page's `fetch` tasks that have not been read yet.
    replies: VecDeque<(String, Verdict)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// The page asked for a commit: every Save posts to `cabinet` as `file_id`.
pub fn configure(cabinet: &str, file_id: &str) {
    STATE.with(|state| {
        state.borrow_mut().cabinet = Some(Cabinet { url: cabinet.to_owned(), file_id: file_id.to_owned() });
    });
}

/// The replica moved: remember the drawing a Save writes and the document it belongs to.
pub fn track(uid: u64, drawing: Drawing, version: u64) {
    STATE.with(|state| {
        state.borrow_mut().latest = Some(Latest { uid, drawing, version });
    });
}

/// The engine's delivery hook: a Save queues the room's file for the cabinet, or downloads it
/// when the page named no cabinet. [`Delivery::Pending`] keeps the drawing unsaved until the
/// cabinet answers; an error keeps it unsaved too and leaves the previous name and title alone.
pub fn deliver(name: &str, mime: &str, bytes: &[u8]) -> Result<Delivery, String> {
    let Some(cabinet) = STATE.with(|state| state.borrow().cabinet.as_ref().map(|c| (c.url.clone(), c.file_id.clone()))) else {
        return crate::download::download(name, mime, bytes);
    };
    if !is_drawing_name(name) {
        return crate::download::download(name, mime, bytes);
    }
    let Some((uid, drawing, version)) =
        STATE.with(|state| state.borrow().latest.as_ref().map(|latest| (latest.uid, latest.drawing.clone(), latest.version)))
    else {
        return crate::download::download(name, mime, bytes);
    };
    let plan = plan_checkpoint(&drawing, version, CommitFormat::Dxf).map_err(|error| error.to_string())?;
    let publication = Publication::new(&plan, cabinet.1, name, None::<String>);
    if let Some(warning) = publication.warning() {
        log::warn!("the commit loses objects: {warning}");
    }
    let key = publication.identity();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        match state.queue.submit(publication) {
            Ok(()) => {
                state.snapshots.insert(key, uid);
                Ok(Delivery::Pending)
            }
            Err(_) => Err("a commit is already waiting for the cabinet".to_owned()),
        }
    })
}

/// One page beat: read the cabinet's answers, mark the accepted snapshot saved, and send the
/// waiting job (or send it again after a dropped connection).
pub fn tick(app: &mut CadApp, ctx: &egui::Context) {
    let now = js_sys::Date::now() as u64;
    let replies: Vec<(String, Verdict)> = STATE.with(|state| state.borrow_mut().replies.drain(..).collect());
    for (key, verdict) in replies {
        let (settled, snapshot) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let settled = state.queue.settle(&key, verdict, now);
            let snapshot = match &settled {
                Settled::Saved { .. } | Settled::Refused { .. } => state.snapshots.remove(&key),
                _ => None,
            };
            (settled, snapshot)
        });
        match settled {
            Settled::Saved { version, answer, .. } => {
                if let Some(uid) = snapshot
                    && !app.session.confirm_pending_save(uid)
                {
                    log::warn!("the accepted commit belongs to a drawing that is no longer open");
                }
                let mut line = match version {
                    Some(version) => format!("Saved to the cabinet (version {version})"),
                    None => "Saved to the cabinet".to_owned(),
                };
                if let Some(warning) = answer.warning() {
                    log::warn!("the committed file loses objects: {warning}");
                    line.push_str(". ");
                    line.push_str(&warning);
                }
                app.set_status(line);
            }
            Settled::Refused { publication, answer, reason } => {
                if let Some(uid) = snapshot {
                    app.session.cancel_pending_save(uid);
                }
                app.session.echo(reason.clone());
                log::warn!("the cabinet refused the commit: {reason}");
                if answer.keeps_copy() {
                    if let Err(error) = crate::download::download(publication.name(), "application/octet-stream", &publication.bytes) {
                        log::error!("the conflict copy could not be downloaded: {error}");
                    }
                    app.set_status(format!(
                        "The cabinet refused the commit: {reason}. The drawing stays unsaved; the built file was downloaded as a copy."
                    ));
                } else {
                    app.set_status(format!("The cabinet refused the commit: {reason}. The drawing stays unsaved."));
                }
            }
            Settled::Retry { reason, .. } => {
                log::warn!("the commit waits for the cabinet: {reason}");
                app.set_status(format!("Commit waiting for the cabinet: {reason}"));
            }
            Settled::Stale => {}
        }
    }
    let step = STATE.with(|state| state.borrow_mut().queue.poll(now));
    if let Step::Send(publication) = step {
        let cabinet = STATE.with(|state| state.borrow().cabinet.as_ref().map(|c| c.url.clone()));
        let Some(url) = cabinet else { return };
        let key = publication.identity();
        match serde_json::to_string(&publication) {
            Ok(body) => {
                let wake = ctx.clone();
                spawn_local(async move {
                    let verdict = post(&url, &body).await;
                    STATE.with(|state| state.borrow_mut().replies.push_back((key, verdict)));
                    wake.request_repaint();
                });
            }
            Err(error) => {
                STATE.with(|state| {
                    state.borrow_mut().replies.push_back((key, Verdict::transport(format!("the commit cannot be encoded: {error}"))));
                });
            }
        }
    }
    if STATE.with(|state| state.borrow().queue.pending()) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

fn is_drawing_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".dxf") || lower.ends_with(".dwg")
}

async fn post(url: &str, body: &str) -> Verdict {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_mode(RequestMode::Cors);
    init.set_body(&wasm_bindgen::JsValue::from_str(body));
    let request = match Request::new_with_str_and_init(url, &init) {
        Ok(request) => request,
        Err(error) => return Verdict::transport(describe(error)),
    };
    if let Err(error) = request.headers().set("content-type", "application/json") {
        return Verdict::transport(describe(error));
    }
    let Some(window) = web_sys::window() else { return Verdict::transport("the page has no window") };
    let response = match JsFuture::from(window.fetch_with_request(&request)).await {
        Ok(response) => response,
        Err(error) => return Verdict::transport(describe(error)),
    };
    let response = match response.dyn_into::<Response>() {
        Ok(response) => response,
        Err(_) => return Verdict::transport("the cabinet answered outside the page's fetch API"),
    };
    let status = response.status();
    let text = match response.text() {
        Ok(promise) => match JsFuture::from(promise).await {
            Ok(value) => value.as_string().unwrap_or_default(),
            Err(error) => return Verdict::transport(format!("the cabinet's answer could not be read: {}", describe(error))),
        },
        Err(error) => return Verdict::transport(format!("the cabinet's answer could not be read: {}", describe(error))),
    };
    Verdict::of(status, text.as_bytes())
}

fn describe(error: wasm_bindgen::JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::JSON::stringify(&error).ok().and_then(|value| value.as_string()))
        .unwrap_or_else(|| "unknown error".to_owned())
}
