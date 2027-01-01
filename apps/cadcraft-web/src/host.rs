//! Host modes: a page that runs CADCraft opens drawings in it and stores what it saves instead
//! of the browser downloading. The messages and the two transports are `craft-web-host`'s
//! (storytold/craft-libs), the same contract as the other Craft apps' bridges, with the
//! `cadcraft:` prefix. This module is CADCraft's part of it.
//!
//! - `?host=parent` (an `<iframe>`, such as a Nextcloud app) talks to the same-origin parent over
//!   `postMessage`; `data-host="page"` on the canvas (the page's own document, no iframe) uses
//!   DOM `CustomEvent`s on the canvas instead. `?host=parent` wins when both are present. With no
//!   parent, or a parent on another origin, there is no bridge: the normal app with downloads.
//! - `cadcraft:ready` once the app is listening; send a drawing now. CADCraft reads bytes, so it
//!   says `file: false` and a host sends `bytes`.
//! - `cadcraft:open` (from the host): `{ name, bytes }`. It opens like a file picked with
//!   File › Open or dropped on the window, and has the host's file as its own: SAVE writes it
//!   again under `name`. Without a `name` it has no file yet. An oversized
//!   drawing is refused before it is copied.
//! - `cadcraft:save` (to the host): `{ name, saveAs, bytes }` for every file CADCraft would
//!   otherwise download (SAVE, SAVEAS, exports): it replaces the engine's delivery hook. The host
//!   stores the file and reports failures itself. `saveAs` is `true` when the drawing keeps the
//!   file from now on: SAVEAS, and the first save of a drawing that has no file yet (a new one, or
//!   one picked or dropped in the app). It is `false` for a save to the drawing's own file, and for
//!   an export, which this version of the contract can't tell apart.
//! - `cadcraft:dirty` whenever unsaved changes appear or go away, `cadcraft:failed` when the app
//!   couldn't start and when a file the host sent with `cadcraft:open`, or one picked or dropped
//!   in the app, couldn't be opened. A LISP file is loaded rather than opened, and a load error
//!   is not posted: it shows on the command line, and in the status bar when the file is refused.
//!
//! In both host modes the app starts on the Start tab rather than an empty Drawing1, and the
//! host guards leaving the page.

use std::cell::RefCell;
use std::rc::Rc;

use cadcraft_engine::cmd::file::Delivery;
use cadcraft_ui_egui::CadApp;
use craft_web_host::web::{FileData, Host, Message};

/// The app id in the host messages (`cadcraft:ready`).
const APP: &str = "cadcraft";

/// The name a drawing gets when the host sent none (the crate says `document` for a blank name).
const DEFAULT_NAME: &str = "Drawing.dxf";

thread_local! {
    /// The bridge [`deliver`] posts through (the engine's hook is a plain `fn`).
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
}

#[derive(Clone)]
pub struct Bridge {
    host: Rc<Host>,
}

impl Bridge {
    /// The bridge for this page, or `None` when CADCraft isn't hosted: no `?host=parent` and no
    /// `data-host="page"` on the canvas, an unframed `?host=parent` page (it stays the normal app
    /// with downloads), or a parent on another origin.
    pub fn connect(canvas: &web_sys::HtmlCanvasElement) -> Option<Self> {
        Some(Self { host: Rc::new(Host::connect(APP, canvas)?) })
    }

    /// Make this the bridge [`deliver`] uses.
    pub fn install(&self) {
        BRIDGE.with(|b| *b.borrow_mut() = Some(self.clone()));
    }

    pub fn post_ready(&self) {
        let _ = self.host.post_ready(env!("CARGO_PKG_VERSION"), false);
    }

    pub fn post_failed(&self, error: &str) {
        let _ = self.host.post_failed(error, None);
    }

    /// Hear drawings from the host; they arrive through the upload inbox.
    pub fn listen(&self, inbox: crate::upload::Inbox) {
        self.host.listen(move |message| {
            if let Message::Open { name, data } = message {
                receive_open(name.as_deref().unwrap_or("document"), &data, &inbox);
            }
        });
    }

    /// After each logic callback (including a hidden tab's): tell the host when unsaved changes
    /// appear or go away. The crate does not repeat a state it already reported, so this is
    /// idempotent.
    pub fn report_dirty(&self, app: &CadApp) {
        self.host.post_dirty(app.session.docs.iter().any(|d| d.is_dirty()));
    }

    fn post_save(&self, name: &str, bytes: &[u8], delivery: Delivery) -> Result<(), String> {
        self.host.post_save(name, bytes, None, delivery == Delivery::SaveAs)
    }
}

/// The engine's delivery hook in host mode ([`cadcraft_engine::cmd::file::set_deliver`]): hand
/// the file to the host page. `Ok` once it was sent; the engine then counts a drawing as saved.
pub fn deliver(name: &str, _mime: &str, bytes: &[u8], delivery: Delivery) -> Result<(), String> {
    let bridge = BRIDGE.with(|b| b.borrow().clone()).ok_or("the page that embeds CADCraft is gone")?;
    bridge.post_save(name, bytes, delivery)
}

/// The `cadcraft:open` payload, `{ name, bytes }` where `bytes` holds a drawing: it opens like a
/// file picked with File › Open or dropped on the window, with the host's file as
/// its own. The crate has cleaned the name (and cut
/// it to 255 characters); a blank one comes as `document` and becomes `Drawing.dxf`. An oversized
/// drawing is refused before it is copied.
fn receive_open(name: &str, data: &FileData, inbox: &crate::upload::Inbox) {
    // Sent without a name: `Drawing.dxf` is only what the tab says, and the first SAVE is a new
    // file, so it can't replace another drawing the host keeps under that name.
    let named = name != "document";
    let name = if named { name } else { DEFAULT_NAME }.to_string();
    let FileData::Bytes(array) = data else {
        inbox.refuse(format!("Open: {name} came as a File; CADCraft reads bytes"));
        return;
    };
    // Refuse an oversized drawing before copying it into the app's memory (the data's own length).
    if let Some(e) = CadApp::open_size_error(&name, data.size() as u64) {
        inbox.refuse(e);
        return;
    }
    inbox.receive(name, array.to_vec(), named);
}
