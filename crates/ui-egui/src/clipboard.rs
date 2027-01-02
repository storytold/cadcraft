//! The system clipboard: Cut/Copy/Paste key presses, and the drawing clipboard mirrored as DXF
//! text so it can be pasted into another CADCraft window.
//!
//! egui turns Cmd/Ctrl+C, X and V into `Copy`, `Cut` and `Paste(text)` events instead of key
//! presses, so the clipboard shortcuts are read from those. A `Paste` arrives only when the system
//! clipboard holds text; a drawing copy puts DXF text or a local-copy marker there.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use web_time::SystemTime;

use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::{CommandSpec, Session};

use crate::CadApp;

/// egui memory: the clipboard copy last mirrored, and the hash of the text it became.
fn serial_id() -> egui::Id {
    egui::Id::unique("cc_clipboard_serial")
}
fn text_id() -> egui::Id {
    egui::Id::unique("cc_clipboard_text")
}

/// A Paste this soon (s) after a middle click is that click's, not a Ctrl+V: the browser reports the paste a frame or two after the button.
const MIDDLE_PASTE_S: f64 = 0.5;

/// egui memory: the time of the last frame with a middle button press, hold or release.
fn middle_id() -> egui::Id {
    egui::Id::unique("cc_middle_click_time")
}

/// Takes a middle click's paste out of `events`, for the web build. In a browser on Linux that click, used to pan, also pastes
/// the primary selection (whatever text was last highlighted anywhere) as a Paste. The desktop app gets another event,
/// `MiddleClickPaste`, which only a text box reads. A paste that was asked for stays: Ctrl+V, or the answer a Paste command `awaits`.
fn drop_middle_click_paste(ctx: &egui::Context, awaits: bool, events: &mut Vec<egui::Event>) {
    if !cfg!(any(target_arch = "wasm32", test)) {
        return;
    }
    // A middle click that is pressed, held or let go in this frame, or a moment ago.
    let (middle, now) =
        ctx.input(|i| (i.pointer.button_down(egui::PointerButton::Middle) || i.pointer.button_released(egui::PointerButton::Middle), i.time));
    if middle {
        ctx.data_mut(|d| d.insert_temp(middle_id(), now));
    }
    let asked = awaits || ctx.input(|i| i.modifiers.command);
    if !asked && ctx.data(|d| d.get_temp::<f64>(middle_id())).is_some_and(|t| now - t < MIDDLE_PASTE_S) {
        events.retain(|e| !matches!(e, egui::Event::Paste(_)));
    }
}

const LOCAL_COPY_PREFIX: &str = "CADCraft clipboard (local drawing objects): ";

#[derive(Clone)]
struct LocalCopy {
    serial: u64,
    marker: String,
}

fn local_copy_id() -> egui::Id {
    egui::Id::unique("cc_clipboard_local_copy")
}

impl LocalCopy {
    fn new(serial: u64) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        Self { serial, marker: format!("{LOCAL_COPY_PREFIX}{time}-{sequence}") }
    }

    /// Identify our copy even if the clipboard transport truncates the DXF. A DXF group 999
    /// comment after the first section name is ignored by other drawing readers.
    fn mark_dxf(&self, text: &mut String) {
        if let Some((at, _)) = text.match_indices('\n').nth(3) {
            let newline = if text[..at].ends_with('\r') { "\r\n" } else { "\n" };
            text.insert_str(at + 1, &format!("999{newline}{}{newline}", self.marker));
        }
    }

    fn marked_dxf(&self, text: &str) -> bool {
        let mut lines = text.lines().skip(4);
        lines.next().is_some_and(|line| line.trim() == "999") && lines.next() == Some(self.marker.as_str())
    }

    fn matches_session(&self, session: &Session) -> bool {
        matches_local_serial(session, self.serial)
    }
}

fn matches_local_serial(session: &Session, serial: u64) -> bool {
    !session.clipboard.is_empty() && session.clipboard_source.as_ref().is_some_and(|src| src.uid.is_some() && src.serial == serial)
}

/// Line endings normalised (pasted text arrives with `\n`), so our own text is recognised.
fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    // Hash without allocating another clipboard-sized string.
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        c.hash(&mut h);
    }
    h.finish()
}

/// Put a new copy (COPYCLIP, CUTCLIP, COPYBASE from anywhere) on the system clipboard, once.
pub fn mirror(app: &CadApp, ctx: &egui::Context) {
    let Some(src) = &app.session.clipboard_source else { return };
    if src.uid.is_none() || ctx.data(|d| d.get_temp::<u64>(serial_id())) == Some(src.serial) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(serial_id(), src.serial));
    if let Some(mut text) = clipboard::system_text(&app.session) {
        let copy = LocalCopy::new(src.serial);
        copy.mark_dxf(&mut text);
        ctx.data_mut(|d| {
            d.insert_temp(local_copy_id(), copy);
            d.insert_temp(text_id(), hash(&text));
        });
        ctx.copy_text(text);
    } else if !app.session.clipboard.is_empty() {
        // If DXF encoding is unavailable, replace the old OS text with a marker for this copy.
        // Unlike a sticky fallback flag, the marker cannot swallow text copied in another app.
        let copy = LocalCopy::new(src.serial);
        ctx.copy_text(copy.marker.clone());
        ctx.data_mut(|d| {
            d.remove::<u64>(text_id());
            d.insert_temp(local_copy_id(), copy);
        });
    }
}

/// What a Cut/Copy/Paste clipboard event on the canvas asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Command(&'static str),
    /// Recover only the local copy identified by the incomplete DXF, even if a queued Copy runs first.
    RecoveredPaste {
        id: &'static str,
        serial: u64,
    },
    PasteTable(String),
    /// A picture on the system clipboard (a screenshot), as PNG file contents.
    PasteImage(Vec<u8>),
}

/// The actions the Cut/Copy/Paste events of this frame ask for. Complete pasted DXF text that
/// isn't our own last copy (another CADCraft's) becomes the clipboard first, except from a stale
/// answer while a paste prompt its request did not start is open (`protects_open_paste`); non-DXF
/// tab-separated table text starts `pastetable`; other plain text stays in this window's events for
/// the command line.
///
/// `fired` holds the events a floating panel's window ran as framework commands ([`CadApp::queue_fired_edits`]); they
/// come before this window's own.
pub fn shortcut_actions(app: &mut CadApp, ctx: &egui::Context, fired: Vec<egui::Event>) -> Vec<ShortcutAction> {
    // Each event with its Shift: the fired chords have none, whatever is held by the time this window reads them.
    // Taking this window's events without cloning avoids copying a clipboard-sized payload.
    let shift = ctx.input(|i| i.modifiers.shift);
    let mut own = ctx.input_mut(|i| std::mem::take(&mut i.events));
    // `sent` too: a late answer is still one after the command has fallen back to its own objects.
    drop_middle_click_paste(ctx, !app.paste.sent.is_empty(), &mut own);
    let mut last_hash = ctx.data(|d| d.get_temp::<u64>(text_id()));
    let local_copy = ctx.data(|d| d.get_temp::<LocalCopy>(local_copy_id()));
    let mut kept = Vec::with_capacity(own.len());
    let mut out = Vec::new();
    // Characters this window's earlier events of the frame will have put in the command buffer (still in `kept`).
    let mut typed_len = 0usize;
    let events = fired.into_iter().map(|e| (e, false, false)).chain(own.into_iter().map(|e| (e, shift, true)));
    for (e, shift, own) in events {
        let paste_cmd = || if shift { "pasteblock" } else { "pasteclip" };
        match e {
            egui::Event::Copy => {
                if own {
                    kept.push(egui::Event::Copy);
                }
                out.push(ShortcutAction::Command(if shift { "copybase" } else { "copyclip" }));
            }
            egui::Event::Cut => {
                if own {
                    kept.push(egui::Event::Cut);
                }
                out.push(ShortcutAction::Command("cutclip"));
            }
            egui::Event::Paste(text) => {
                // The oldest request sent in an earlier frame and still unanswered gets this
                // `Paste`. It completes the held command only if the command asked for that
                // request; otherwise it is stale: its command no longer waits, and it starts no
                // paste of its own. With no such request it is an ordinary Ctrl+V.
                let (answered, held) = take_answer(app);
                // Whether this text made another window's objects the clipboard.
                let mut loaded = false;
                if clipboard::incomplete_system_text(&text) {
                    recover_incomplete_dxf(app, local_copy.as_ref(), &text, answered, held, paste_cmd(), &mut out);
                    continue;
                }
                let drawing_payload = if text.starts_with(LOCAL_COPY_PREFIX) {
                    if held.is_none() && answered.is_some() {
                        continue;
                    }
                    let matches_copy = local_copy.as_ref().is_some_and(|copy| copy.marker == text && copy.matches_session(&app.session));
                    if !matches_copy && held.is_none() {
                        app.session.echo("These clipboard objects are only available in the CADCraft window that copied them.");
                        continue;
                    }
                    // An explicit paste command still runs below when the marker does not match;
                    // its local-object fallback is its concern.
                    true
                } else {
                    // A stale answer's text is the system clipboard's too, so it is loaded like
                    // any other, unless a paste prompt is open that its request did not start.
                    let keep = protects_open_paste(app, held.is_none(), answered);
                    let drawing;
                    (drawing, loaded) = system_drawing(app, &text, &mut last_hash, keep);
                    drawing
                };
                if held.is_none() && answered.is_some() {
                    adopt_late_answer(app, loaded, answered);
                    continue;
                }
                // While the user is typing or a command asks for input, a TSV clipboard paste is
                // command-line text rather than a new table.
                // Text typed or pasted earlier in this frame is still in `kept`, not yet in the buffer.
                let command_line_owns = own && held.is_none() && (typed_len > 0 || !app.cmd.buffer.is_empty() || app.session.prompting());
                if !drawing_payload
                    && !shift
                    && !command_line_owns
                    && cadcraft_engine::cmd::table::is_tsv_table(&text)
                    && (held.is_none() || held.as_ref().is_some_and(|p| p.id == "pasteclip"))
                {
                    out.push(ShortcutAction::PasteTable(text));
                    continue;
                }
                // Text that is not ours (cells copied in a spreadsheet come with text and a picture) while there is nothing
                // to paste from the drawing: the picture on the clipboard, when it has one.
                if !drawing_payload
                    && !command_line_owns
                    && !shift
                    && app.session.clipboard.is_empty()
                    && held.as_ref().is_none_or(|p| p.id == "pasteclip")
                    && cadcraft_engine::cmd::picture_before_text(&text)
                    && let Some(Ok(image)) = picture_beside_text(app)
                    && let Some(png) = png_of(&image)
                {
                    out.push(ShortcutAction::PasteImage(png));
                    continue;
                }
                // Paste Special offers all there is: this text, unless it is how drawing objects travel, a picture beside
                // it, and the objects this window holds.
                if held.as_ref().is_some_and(|p| p.id == crate::paste_special::COMMAND) {
                    let picture = picture_beside_text(app);
                    crate::paste_special::open(app, if drawing_payload { String::new() } else { text }, picture, drawing_payload);
                    continue;
                }
                // A paste asked for from a menu or the command line is the command that was held.
                if let Some(p) = held {
                    if p.line.is_some() {
                        run_now(app, p);
                    } else {
                        out.push(ShortcutAction::Command(p.id));
                    }
                    continue;
                }
                if drawing_payload {
                    out.push(ShortcutAction::Command(paste_cmd()));
                    continue;
                }
                // Plain text from this window's clipboard chord belongs to the command line; a
                // floating panel's paste (no event of its own here) keeps pasting what it asked for.
                if own && !text.is_empty() {
                    // The text did not answer a held paste; cancel any request still waiting so its
                    // later fallback cannot replace the command-line text with a paste.
                    app.paste.cancel();
                    // The command line refuses a payload over its limit, so it types nothing.
                    if text.len() <= crate::cmdline::MAX_PASTED_BUFFER_BYTES {
                        typed_len = typed_len.saturating_add(text.chars().count());
                    }
                    kept.push(egui::Event::Paste(text));
                } else {
                    out.push(ShortcutAction::Command(paste_cmd()));
                }
            }
            egui::Event::PasteImage(image) => {
                // Ctrl+V with a picture on the clipboard: not text, so no `Paste` comes with it. It can also answer a held
                // paste (a menu Paste asked the window for the clipboard): that request is done, so its timeout does not
                // run `pasteclip` over the picture's prompt.
                let (answered, held) = take_answer(app);
                // An answer to a paste that was given up (escaped, or another command started) pastes nothing.
                if held.is_none() && answered.is_some() {
                    continue;
                }
                if held.as_ref().is_some_and(|p| p.id == crate::paste_special::COMMAND) {
                    crate::paste_special::open(app, String::new(), Some(Ok((*image).clone())), false);
                    continue;
                }
                // A paste other than the plain one asked for (Paste as Block, Paste to Original Coordinates, or one typed)
                // runs as asked, as it does for text; the picture is the plain paste's.
                match held {
                    Some(p) if p.id != "pasteclip" && p.line.is_some() => {
                        run_now(app, p);
                        continue;
                    }
                    Some(p) if p.id != "pasteclip" => {
                        out.push(ShortcutAction::Command(p.id));
                        continue;
                    }
                    _ => {}
                }
                match png_of(&image) {
                    Some(png) => out.push(ShortcutAction::PasteImage(png)),
                    None => app.session.echo("The picture on the clipboard can't be pasted.".to_string()),
                }
            }
            other => {
                if own {
                    match &other {
                        egui::Event::Text(t) | egui::Event::Ime(egui::ImeEvent::Commit(t)) => typed_len = typed_len.saturating_add(t.chars().count()),
                        // A plain Backspace takes one typed character back. A word-wise Backspace, Enter (submits)
                        // and Escape (clears) leave nothing of the earlier typing in the line.
                        egui::Event::Key { key: egui::Key::Backspace, pressed: true, modifiers, .. }
                            if !(modifiers.alt || modifiers.ctrl || modifiers.command) =>
                        {
                            typed_len = typed_len.saturating_sub(1);
                        }
                        egui::Event::Key { key: egui::Key::Backspace | egui::Key::Enter | egui::Key::Escape, pressed: true, .. } => typed_len = 0,
                        _ => {}
                    }
                    kept.push(other);
                }
            }
        }
    }
    ctx.input_mut(|i| i.events = kept);
    if let Some(h) = last_hash {
        ctx.data_mut(|d| d.insert_temp(text_id(), h));
    }
    out
}

/// Whether a paste prompt is open, running or suspended under a transparent command.
fn paste_prompt_open(app: &CadApp) -> bool {
    [&app.session.running, &app.session.suspended].into_iter().flatten().any(|r| paste_id(&r.id).is_some_and(|id| id != "pasteorig"))
}

/// Whether the answer to request `answered` (no held command asked for it) must leave the clipboard
/// as it is: a paste prompt is open that is not the one that request started, and it places the
/// copy it started on.
fn protects_open_paste(app: &CadApp, unheld: bool, answered: Option<u64>) -> bool {
    let owner = answered.map(|request| (request, app.session.commands_started));
    let open = paste_prompt_open(app);
    unheld && owner.is_some() && app.paste.fallback != owner && open
}

/// The text of a `Paste` that is not a local copy's marker: whether it is drawing objects, and
/// whether they are another window's, now the clipboard, as this text made them (loaded now, or
/// by an earlier answer with the same text). `keep` leaves the clipboard unchanged.
fn system_drawing(app: &mut CadApp, text: &str, last_hash: &mut Option<u64>, keep: bool) -> (bool, bool) {
    let h = hash(text);
    if *last_hash == Some(h) && !app.session.clipboard.is_empty() {
        (true, app.session.clipboard_source.as_ref().is_some_and(|src| src.uid.is_none()))
    } else if !keep && clipboard::load_system_text(&mut app.session, text) {
        *last_hash = Some(h);
        (true, true)
    } else {
        (false, false)
    }
}

/// A late answer that loaded another window's objects, to the request whose wait ran out and
/// started the paste now open with this window's copy: that prompt holds the replaced copy and
/// would cancel at the click, so it takes the newer objects (it shows and places them). Only the
/// prompt that request started does: the answer to another request, or a command started since,
/// changes nothing.
fn adopt_late_answer(app: &mut CadApp, loaded: bool, answered: Option<u64>) {
    if let Some((_, command)) = app.paste.fallback.filter(|(request, _)| loaded && answered == Some(*request)) {
        app.session.adopt_clipboard(command);
    }
}

/// An incomplete DXF can only recover the particular local copy it identifies. A stale reply
/// must neither start a paste nor cancel a newer request.
fn recover_incomplete_dxf(
    app: &mut CadApp,
    local_copy: Option<&LocalCopy>,
    text: &str,
    answered: Option<u64>,
    held: Option<Pending>,
    id: &'static str,
    out: &mut Vec<ShortcutAction>,
) {
    if held.is_none() && answered.is_some() {
        cancel_open_fallback(app, local_copy, text, answered);
        return;
    }
    let Some(copy) = local_copy.filter(|copy| copy.marked_dxf(text) && copy.matches_session(&app.session)) else {
        cancel_recovery(app);
        return;
    };
    match held {
        Some(p) if p.line.is_some() => {
            if confirm_recovery(app, copy.serial) {
                run_now_expecting(app, p, Some(copy.serial));
            }
        }
        p => out.push(ShortcutAction::RecoveredPaste { id: p.map_or(id, |p| p.id), serial: copy.serial }),
    }
}

/// A late incomplete DXF answers the request whose wait ran out and started the paste now open on
/// this window's copy: unless it is that copy's own cut-short mirror, the system clipboard holds
/// something this window cannot paste, so that paste ends with a message instead of placing the
/// older copy. A paste or command started since is left alone.
fn cancel_open_fallback(app: &mut CadApp, local_copy: Option<&LocalCopy>, text: &str, answered: Option<u64>) {
    let owner = answered.map(|request| (request, app.session.commands_started));
    let open = paste_prompt_open(app);
    let own = local_copy.is_some_and(|copy| copy.marked_dxf(text) && copy.matches_session(&app.session));
    if open && !own && owner.is_some() && app.paste.fallback == owner {
        app.session.echo(crate::i18n::t("Incomplete system clipboard DXF. Paste cancelled."));
        app.session.cancel();
    }
}

fn cancel_recovery(app: &mut CadApp) {
    app.paste.cancel();
    app.session.echo(crate::i18n::t("Incomplete system clipboard DXF. Paste cancelled."));
}

/// Check again when dispatching: another event may have replaced the clipboard since we matched
/// the marker. Only announce recovery when the identified copy is still the one being pasted.
fn confirm_recovery(app: &mut CadApp, serial: u64) -> bool {
    if !matches_local_serial(&app.session, serial) {
        cancel_recovery(app);
        return false;
    }
    app.session.echo(crate::i18n::t("Incomplete system clipboard DXF. Using the original drawing copy."));
    true
}

/// The request a `Paste` or `PasteImage` event answers: the oldest one sent in an earlier frame and still unanswered, and
/// the held paste command that asked for it, when it did (it is no longer waiting).
fn take_answer(app: &mut CadApp) -> (Option<u64>, Option<Pending>) {
    let answered = app.paste.sent.first().filter(|r| r.frame < app.paste.frame).map(|r| r.id);
    if answered.is_some() {
        app.paste.sent.remove(0);
    }
    let mine = app.paste.wait.as_ref().is_some_and(|(_, id, _)| answered == Some(*id));
    let held = if mine { app.paste.wait.take().map(|(p, _, _)| p) } else { None };
    (answered, held)
}

/// The picture on the clipboard next to its text, if it has one and the host can read it.
fn picture_beside_text(app: &CadApp) -> Option<Result<egui::ColorImage, TooLarge>> {
    app.services.clipboard_picture.as_ref().and_then(|read| read())
}

/// There is a picture on the clipboard, but one too large to paste.
#[derive(Clone, Copy, Debug)]
pub struct TooLarge;

/// The picture on the system clipboard ([`crate::Services::clipboard_picture`]). Only for the main thread: macOS
/// takes its pasteboard from one thread at a time.
#[cfg(not(target_arch = "wasm32"))]
pub fn system_picture() -> Option<Result<egui::ColorImage, TooLarge>> {
    let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
    // arboard gives no size before the pixels (they are already in memory here); a picture too large is not copied again into
    // a second buffer of ours.
    if !fits([image.width, image.height]) {
        return (image.width > 0 && image.height > 0).then_some(Err(TooLarge));
    }
    Some(Ok(egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.bytes)))
}

/// The most bytes of pixels (four a pixel) of a clipboard picture that is pasted: the size of the largest picture file the
/// engine takes.
const MAX_PICTURE_BYTES: usize = 256 << 20;

/// Whether a picture of `size` pixels has some and is within [`MAX_PICTURE_BYTES`].
pub(crate) fn fits(size: [usize; 2]) -> bool {
    size[0] > 0 && size[1] > 0 && size[0].checked_mul(size[1]).and_then(|n| n.checked_mul(4)).is_some_and(|b| b <= MAX_PICTURE_BYTES)
}

/// The PNG file contents of a clipboard picture, or `None` when it has no pixels or is too large to encode.
pub(crate) fn png_of(image: &egui::ColorImage) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    // Before the pixels are copied and encoded: a picture larger than the command takes is not worth the memory.
    if !fits(image.size) {
        return None;
    }
    let [w, h] = image.size;
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, u32::try_from(w).ok()?, u32::try_from(h).ok()?, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(png)
}

/// How long a menu, context menu or typed paste waits for the window to deliver the system
/// clipboard before it pastes what this window already holds (the clipboard holds no text, or an
/// image, and then no `Paste` ever arrives).
const WAIT_SECS: f64 = 0.5;

/// How long the Wayland backend may take to answer a `RequestPaste`. Its read starts after the
/// frame that queued the request has been painted and is given 3 s from then (`DELIVERY_BUDGET`,
/// egui-winit `clipboard_bridge.rs`, counted from `begin_regular`); an answer later than that
/// never comes. The 2 s of margin over the budget cover that painting and the frame that
/// delivers the answer, which are not bounded.
const ANSWER_SECS: f64 = 5.0;

/// How many frames after the one that sent it a `RequestPaste` can be answered in, except on
/// Wayland. eframe takes the command up at the end of the frame that sent it and reads the
/// clipboard once the next one is painted, so the text is in the input of the frame after that.
const ANSWER_FRAMES: u64 = 2;

/// Whether this build can ask the window for the system clipboard on demand. The web build gets
/// a `Paste` only from the browser's own paste gesture, so it keeps pasting what the window holds.
pub(crate) const ON_DEMAND: bool = cfg!(not(target_arch = "wasm32"));

/// A paste command asked for outside the keyboard, held until the system clipboard has been read.
struct Pending {
    id: &'static str,
    /// The command line text it was typed as, when it was.
    line: Option<String>,
    /// The drawing it was asked for in (its `uid`): it pastes there or not at all.
    doc: Option<u64>,
    /// The inputs the session had been given when it was asked for (`Session::inputs`).
    inputs: u64,
}

/// Paste commands waiting for the system clipboard ([`defer`], [`pump`]).
pub struct Paste {
    /// Asked for this frame; the window has not been asked for the clipboard yet.
    request: Option<Pending>,
    /// Asked for the clipboard; its `Paste` event, or the time to give up.
    /// The held command, the request it asked for ([`Sent::id`]), and the time to give up.
    wait: Option<(Pending, u64, f64)>,
    /// A held command is being run now, and must not be held again.
    pub(crate) running: bool,
    /// The `RequestPaste`s that may still be answered, oldest first. A `Paste` answers the oldest,
    /// so one that arrives after its command was escaped or gave up is not taken for a paste of
    /// its own, nor for the answer to a newer request.
    sent: Vec<Sent>,
    next_id: u64,
    /// Frames pumped so far.
    frame: u64,
    /// Whether the window may answer later than [`ANSWER_FRAMES`] (native Wayland), see
    /// [`Self::set_late_answers`].
    late: bool,
    /// The request whose wait ran out last, and the number of the command the session was on once
    /// that paste had run with this window's copy ([`Session::commands_started`]).
    fallback: Option<(u64, u64)>,
}

/// A `RequestPaste` that may still be answered.
struct Sent {
    id: u64,
    /// The frame it was sent in; its answer is in a later frame's input.
    frame: u64,
    /// When it stops being answerable on a window that answers late.
    until: f64,
}

impl Default for Paste {
    fn default() -> Self {
        Paste { request: None, wait: None, running: false, sent: Vec::new(), next_id: 0, frame: 0, late: true, fallback: None }
    }
}

impl Paste {
    /// Say whether the window may answer a request later than [`ANSWER_FRAMES`]. egui-winit reads
    /// the clipboard when it handles the command, and the text is in the next frame's input
    /// (`request_paste`, `begin_regular_clipboard_paste` and `take_egui_input`); only its Wayland
    /// backend reads asynchronously. A request is then answerable for those frames, not for
    /// seconds, so a Ctrl+V after them is never taken for its answer. On Wayland that Ctrl+V within
    /// [`ANSWER_SECS`] of a request that got no answer is, once, taken for it.
    pub fn set_late_answers(&mut self, late: bool) {
        self.late = late;
    }

    /// Drop a held paste (Escape, or another command started). A request already sent to the
    /// window stays in `sent`, so its answer, if it comes, pastes nothing.
    pub fn cancel(&mut self) {
        self.request = None;
        self.wait = None;
    }

    /// Whether a paste is held, waiting for the clipboard: what [`Self::cancel`] drops.
    pub(crate) fn holding(&self) -> bool {
        self.request.is_some() || self.wait.is_some()
    }
}

/// The drawing shown now, as a held paste remembers it.
fn active_doc(app: &CadApp) -> Option<u64> {
    app.session.state().ok().map(|s| s.uid)
}

pub(crate) fn paste_id(id: &str) -> Option<&'static str> {
    ["pasteclip", "pasteblock", "pasteorig", crate::paste_special::COMMAND].into_iter().find(|p| *p == id)
}

/// Whether the menus offer `spec`. The paste commands count as available while a drawing is open
/// and nothing was copied in this window, since the system clipboard may hold DXF text
/// copied in another one; they report an empty clipboard when they run and it does not.
pub fn offered(session: &Session, spec: &CommandSpec) -> bool {
    (spec.enabled)(session).is_ok() || (ON_DEMAND && paste_id(spec.id).is_some() && session.clipboard.is_empty() && session.doc().is_ok())
}

/// Hold the paste command `id` (typed as `line`, if it was) until the system clipboard has been
/// read, so the newest of this window's clipboard and the system's is pasted. `false` when the
/// command runs right away: not a paste, a build that cannot ask, or already read.
pub fn defer(app: &mut CadApp, id: &str, line: Option<&str>) -> bool {
    let Some(id) = paste_id(id).filter(|_| ON_DEMAND && !app.paste.running) else { return false };
    app.paste.cancel();
    app.paste.request = Some(Pending { id, line: line.map(str::to_string), doc: active_doc(app), inputs: app.session.inputs });
    true
}

/// Run a held command, or `id` from a `Paste` event, without holding it again.
fn run_now(app: &mut CadApp, p: Pending) {
    app.paste.running = true;
    // A typed command keeps what has been typed since. Either way the command accepted is what
    // runs, by its id: a routine of the typed alias's name may be visible by now.
    if p.line.is_none() {
        app.cmd.buffer.clear();
    }
    app.start(p.id);
    app.paste.running = false;
}

/// [`run_now`] for a paste that may only use the copy `serial` (a recovered one): starting the command can
/// cancel the one running, and that may copy something else before the paste reads the clipboard.
fn run_now_expecting(app: &mut CadApp, p: Pending, serial: Option<u64>) {
    app.session.paste_expects = serial;
    run_now(app, p);
    app.session.paste_expects = None;
}

/// Run `id`, a paste command whose `Paste` event has been read.
pub fn run_read(app: &mut CadApp, id: &'static str, recovered_serial: Option<u64>) {
    if recovered_serial.is_some_and(|serial| !confirm_recovery(app, serial)) {
        return;
    }
    run_now_expecting(app, Pending { id, line: None, doc: active_doc(app), inputs: app.session.inputs }, recovered_serial);
}

/// Once per frame: ask the window for the system clipboard for a newly held paste, and give up on
/// one it never delivered. The text arrives as a `Paste` event ([`shortcut_actions`]).
pub fn pump(app: &mut CadApp, ctx: &egui::Context) {
    let (now, pasted) = ctx.input(|i| (i.time, i.events.iter().any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)))));
    if ctx.current_pass_index() == 0 {
        app.paste.frame += 1;
    }
    let (frame, late) = (app.paste.frame, app.paste.late);
    app.paste.sent.retain(|r| if late { r.until > now } else { r.frame + ANSWER_FRAMES >= frame });
    // A held paste belongs to the drawing it was asked for in. If another one is shown by now (a
    // file read in the background finished opening, or the tab was switched), it is dropped
    // rather than run there.
    let held = app.paste.request.as_ref().or(app.paste.wait.as_ref().map(|(p, _, _)| p));
    if held.is_some_and(|p| p.doc != active_doc(app)) {
        app.paste.cancel();
        app.session.echo("Paste cancelled: another drawing became active before the clipboard was read.");
    }
    // Input that reached the session since it was asked for answered the prompt of the command
    // still running (a coordinate for LINE), which the paste would now cancel: that input stands,
    // and the held paste is dropped like one a newly started command replaces.
    let held = app.paste.request.as_ref().or(app.paste.wait.as_ref().map(|(p, _, _)| p));
    if held.is_some_and(|p| p.inputs != app.session.inputs) {
        app.paste.cancel();
    }
    if let Some(p) = app.paste.request.take() {
        // Paste Special opens a window, which takes the keyboard from the field that has it.
        if p.id == crate::paste_special::COMMAND
            && let Some(field) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(field));
        }
        // A focused text field would take the `Paste` itself.
        if crate::framework::widget_has_keyboard(ctx) {
            run_now(app, p);
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            let id = app.paste.next_id;
            app.paste.next_id += 1;
            app.paste.sent.push(Sent { id, frame, until: now + ANSWER_SECS });
            // The other pastes have this window's copy to fall back on. Paste Special would open without what was copied
            // elsewhere, so it waits as long as the window may take to answer.
            let wait = if late && p.id == crate::paste_special::COMMAND { ANSWER_SECS } else { WAIT_SECS };
            ctx.request_repaint_after_secs(wait as f32);
            app.paste.wait = Some((p, id, now + wait));
        }
    }
    // A request that can no longer be answered, or the time to give up, ends the wait; a `Paste`
    // in this frame completes the held command first ([`shortcut_actions`]). Where the answer
    // comes within [`ANSWER_FRAMES`] only those count: slow frames could use up the time before it.
    let gone = |app: &CadApp| app.paste.wait.as_ref().is_some_and(|(_, id, _)| !app.paste.sent.iter().any(|r| r.id == *id));
    if (gone(app) || (late && !pasted && app.paste.wait.as_ref().is_some_and(|(_, _, deadline)| now >= *deadline)))
        && let Some((p, request, _)) = app.paste.wait.take()
    {
        run_now(app, p);
        app.paste.fallback = Some((request, app.session.commands_started));
    } else if app.paste.wait.is_some() && !late {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod picture_size_tests {
    use super::fits;

    #[test]
    fn a_picture_over_the_size_the_command_takes_is_left_before_it_is_copied() {
        assert!(fits([4, 2]));
        assert!(fits([4000, 4000]));
        assert!(!fits([20_000, 20_000]));
        assert!(!fits([usize::MAX, 2]), "the size does not overflow");
        assert!(!fits([0, 5]));
    }
}

#[cfg(test)]
mod incomplete_dxf_tests {
    use super::*;
    use serde_json::json;

    fn local_copy_with_two_lines() -> (CadApp, LocalCopy) {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let a = app.session.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let b = app.session.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
        app.session.execute("copyclip", &json!({"handles": [a["handles"][0], b["handles"][0]]})).unwrap();
        assert_eq!(app.session.clipboard.len(), 2);
        let copy = LocalCopy::new(app.session.clipboard_source.as_ref().unwrap().serial);
        (app, copy)
    }

    /// Original synthetic content, cut after its first entity.
    fn truncated_dxf() -> String {
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n".into()
    }

    fn paste(app: &mut CadApp, copy: LocalCopy, text: String) -> Vec<ShortcutAction> {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(local_copy_id(), copy));
        ctx.begin_pass(egui::RawInput { events: vec![egui::Event::Paste(text)], ..Default::default() });
        let actions = shortcut_actions(app, &ctx, Vec::new());
        assert!(!ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))));
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        actions
    }

    #[test]
    fn incomplete_own_copy_pastes_the_intact_local_objects() {
        let (mut app, copy) = local_copy_with_two_lines();
        let mut text = truncated_dxf();
        copy.mark_dxf(&mut text);
        let actions = paste(&mut app, copy, text.replace('\n', "\r\n"));
        let [ShortcutAction::RecoveredPaste { id, serial }] = actions.as_slice() else { panic!("expected a recovered paste") };
        run_read(&mut app, id, Some(*serial));
        assert_eq!(app.session.clipboard.len(), 2);
        assert!(app.session.log.iter().any(|s| s.contains("Using the original drawing copy")));
        app.session.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(100.0, 100.0))).unwrap();
        assert_eq!(app.session.doc().unwrap().model.len(), 4, "both copied objects are placed");
    }

    #[test]
    fn earlier_copy_in_same_frame_cannot_substitute_recovered_objects() {
        let (mut app, copy) = local_copy_with_two_lines();
        let mut text = truncated_dxf();
        copy.mark_dxf(&mut text);
        let one = app.session.clipboard[0].handle;
        app.session.set_selection(vec![one]);

        let ctx = egui::Context::default();
        ctx.data_mut(|d| {
            d.insert_temp(serial_id(), copy.serial);
            d.insert_temp(local_copy_id(), copy);
        });
        ctx.begin_pass(egui::RawInput { events: vec![egui::Event::Copy, egui::Event::Paste(text)], ..Default::default() });
        crate::menus::shortcuts(&mut app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();

        assert_eq!(app.session.clipboard.len(), 1, "the newer copy succeeds");
        assert!(app.session.running.is_none(), "must not start a paste of the newer copy");
        assert!(app.session.log.iter().any(|s| s.contains("Paste cancelled")));
    }

    #[test]
    fn incomplete_foreign_copy_cannot_replace_or_paste_unrelated_local_objects() {
        let (mut app, copy) = local_copy_with_two_lines();
        let mut text = truncated_dxf();
        LocalCopy::new(copy.serial).mark_dxf(&mut text);
        let actions = paste(&mut app, copy, text);
        assert!(actions.is_empty());
        assert_eq!(app.session.clipboard.len(), 2);
        assert!(app.session.log.iter().any(|s| s.contains("Paste cancelled")));
    }
}

#[cfg(test)]
mod middle_click_tests {
    use super::*;

    #[test]
    fn a_middle_click_does_not_paste_but_a_later_ctrl_v_does() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        let middle = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Middle,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let paste = || egui::Event::Paste("text selected elsewhere".into());
        // Whether the frame at `time` with these events leaves anything of the paste.
        let mut frame = |time, modifiers, events: Vec<egui::Event>| {
            let events = std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect();
            ctx.begin_pass(egui::RawInput { time: Some(time), events, ..Default::default() });
            let actions = shortcut_actions(&mut app, &ctx, Vec::new());
            let pasted = !actions.is_empty() || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
            let mut out = ctx.end_pass();
            out.textures_delta.clear();
            pasted
        };
        let (plain, ctrl) = (egui::Modifiers::NONE, egui::Modifiers::COMMAND);
        assert!(!frame(1.0, plain, vec![middle(true), paste()]), "the click's own paste");
        assert!(!frame(1.1, plain, vec![middle(false)]));
        assert!(!frame(1.2, plain, vec![paste()]), "the browser's late paste");
        assert!(frame(1.3, ctrl, vec![paste()]), "a Ctrl+V just after the click");
        assert!(frame(5.0, plain, vec![paste()]), "a paste long afterwards");
    }
}
