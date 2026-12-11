//! The system clipboard: Cut/Copy/Paste key presses, and the drawing clipboard mirrored as DXF
//! text so it can be pasted into another CADCraft window.
//!
//! egui turns Cmd/Ctrl+C, X and V into `Copy`, `Cut` and `Paste(text)` events instead of key
//! presses, so the clipboard shortcuts are read from those. A `Paste` arrives only when the system
//! clipboard holds text; every copy therefore puts its DXF text there.

use std::hash::{DefaultHasher, Hash, Hasher};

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

/// Line endings normalised (pasted text arrives with `\n`), so our own text is recognised.
fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.replace("\r\n", "\n").hash(&mut h);
    h.finish()
}

/// Put a new copy (COPYCLIP, CUTCLIP, COPYBASE from anywhere) on the system clipboard, once.
pub fn mirror(app: &CadApp, ctx: &egui::Context) {
    let Some(src) = &app.session.clipboard_source else { return };
    if src.uid.is_none() || ctx.data(|d| d.get_temp::<u64>(serial_id())) == Some(src.serial) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(serial_id(), src.serial));
    if let Some(text) = clipboard::system_text(&app.session) {
        ctx.data_mut(|d| d.insert_temp(text_id(), hash(&text)));
        ctx.copy_text(text);
    }
}

/// What a Cut/Copy/Paste clipboard event on the canvas asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Command(&'static str),
    PasteTable(String),
    /// A picture on the system clipboard: a screenshot as PNG file contents, or the enhanced metafile a program copied.
    PasteImage(Vec<u8>),
}

/// The actions the Cut/Copy/Paste events of this frame ask for. Pasted DXF text that isn't our
/// own last copy (another CADCraft's) becomes the clipboard first; non-DXF tab-separated table text
/// starts `pastetable`, unless the clipboard holds a picture beside it (then the picture is pasted).
///
/// `fired` holds the events a floating panel's window ran as framework commands ([`CadApp::queue_fired_edits`]); they
/// come before this window's own.
pub fn shortcut_actions(app: &mut CadApp, ctx: &egui::Context, fired: Vec<egui::Event>) -> Vec<ShortcutAction> {
    // Each event with its Shift: the fired chords have none, whatever is held by the time this window reads them.
    let events: Vec<(egui::Event, bool)> = ctx.input(|i| {
        let own = i.events.iter().filter(|e| matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) | egui::Event::PasteImage(_)));
        fired.into_iter().map(|e| (e, false)).chain(own.map(|e| (e.clone(), i.modifiers.shift))).collect()
    });
    let mut out = Vec::new();
    for (e, shift) in events {
        let paste_cmd = || if shift { "pasteblock" } else { "pasteclip" };
        match e {
            egui::Event::Copy => out.push(ShortcutAction::Command(if shift { "copybase" } else { "copyclip" })),
            egui::Event::Cut => out.push(ShortcutAction::Command("cutclip")),
            egui::Event::Paste(text) => {
                // The oldest request sent in an earlier frame and still unanswered gets this
                // `Paste`. It completes the held command only if the command asked for that
                // request; otherwise it answers one whose command is gone and pastes nothing. With
                // no such request it is an ordinary Ctrl+V.
                let (answered, held) = take_answer(app);
                // The text is the system clipboard's either way, so a stale answer still counts.
                let h = hash(&text);
                let is_dxf = if ctx.data(|d| d.get_temp::<u64>(text_id())) == Some(h) {
                    true
                } else if clipboard::load_system_text(&mut app.session, &text) {
                    ctx.data_mut(|d| d.insert_temp(text_id(), h));
                    true
                } else {
                    false
                };
                if held.is_none() && answered.is_some() {
                    continue;
                }
                // Text that is not ours (cells copied in a spreadsheet come with text and a picture) while there is nothing
                // to paste from the drawing: the picture on the clipboard, when it has one. It comes before the table, so
                // cells keep the look they had in the program they came from; a setting that lets the user pick the table
                // would go here.
                if !is_dxf
                    && !shift
                    && app.session.clipboard.is_empty()
                    && held.as_ref().is_none_or(|p| p.id == "pasteclip")
                    && let Some(picture) = system_picture_data(&text)
                {
                    out.push(ShortcutAction::PasteImage(picture));
                    continue;
                }
                if !is_dxf
                    && !shift
                    && cadcraft_engine::cmd::table::is_tsv_table(&text)
                    && (held.is_none() || held.as_ref().is_some_and(|p| p.id == "pasteclip"))
                {
                    out.push(ShortcutAction::PasteTable(text));
                    continue;
                }
                // A paste asked for from a menu or the command line is the command that was held.
                match held {
                    Some(p) if p.line.is_some() => run_now(app, p),
                    Some(p) => out.push(ShortcutAction::Command(p.id)),
                    None => out.push(ShortcutAction::Command(paste_cmd())),
                }
            }
            egui::Event::PasteImage(image) => {
                // Ctrl+V with a picture on the clipboard: not text, so no `Paste` comes with it. It can also answer a held
                // paste (a menu Paste asked the window for the clipboard): that request is done, so its timeout does not
                // run `pasteclip` over the picture's prompt.
                let (answered, held) = take_answer(app);
                // An answer to a request already given up on (Escape) starts nothing, as for text.
                if held.is_none() && answered.is_some() {
                    continue;
                }
                // A paste asked for by another command (paste as a block, paste at the original place) stays that command,
                // as when text answers it: the picture is the clipboard's for the ordinary Paste only.
                match held {
                    Some(p) if p.id != "pasteclip" => {
                        match p.line {
                            Some(_) => run_now(app, p),
                            None => out.push(ShortcutAction::Command(p.id)),
                        }
                        continue;
                    }
                    _ => {}
                }
                // A metafile on the clipboard beside the bitmap is the picture, as when text comes with it.
                match system_metafile().filter(|m| cadcraft_doc::ole_is_metafile(m)).or_else(|| png_of(&image)) {
                    Some(picture) => out.push(ShortcutAction::PasteImage(picture)),
                    None => app.session.echo("The picture on the clipboard can't be pasted.".to_string()),
                }
            }
            _ => {}
        }
    }
    out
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

/// What a paste beside `text` puts in the drawing when the clipboard also holds a picture: the enhanced metafile a program
/// copied (vector art, kept as it is), else the bitmap of cells copied in a spreadsheet (several lines or columns of
/// text; the clipboard is not read for a picture beside one word).
fn system_picture_data(text: &str) -> Option<Vec<u8>> {
    // The unit tests do not read the real clipboard: the picture is the one a test put there.
    #[cfg(test)]
    {
        let _ = text;
        tests::PICTURE.with(|p| p.borrow().clone())
    }
    #[cfg(not(test))]
    {
        system_metafile()
            .filter(|m| cadcraft_doc::ole_is_metafile(m))
            .or_else(|| if text.contains(['\t', '\n']) { system_picture().and_then(|i| png_of(&i)) } else { None })
    }
}

/// The enhanced metafile on the system clipboard, read through `craft-platform` (Windows holds it as a handle), at most
/// [`MAX_METAFILE_BYTES`] long.
#[cfg(not(target_arch = "wasm32"))]
fn system_metafile() -> Option<Vec<u8>> {
    use craft_platform::clipboard::{Clipboard, ClipboardLimits, EMF, SystemClipboard};
    let limits = ClipboardLimits { image_bytes: MAX_METAFILE_BYTES, ..ClipboardLimits::DEFAULT };
    let mut clipboard = Clipboard::new(SystemClipboard::new()).limits(limits);
    if !clipboard.has(&[EMF]) {
        return None;
    }
    clipboard.read(&[EMF]).ok().flatten().map(|flavor| flavor.data)
}

#[cfg(target_arch = "wasm32")]
fn system_metafile() -> Option<Vec<u8>> {
    None
}

/// The most bytes of a metafile read from the clipboard.
#[cfg(not(target_arch = "wasm32"))]
const MAX_METAFILE_BYTES: u64 = 64 << 20;

/// The picture on the system clipboard next to its text, if it has one.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn system_picture() -> Option<egui::ColorImage> {
    let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
    Some(egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.bytes))
}

#[cfg(all(target_arch = "wasm32", not(test)))]
fn system_picture() -> Option<egui::ColorImage> {
    None
}

/// The most bytes of pixels (four a pixel) of a clipboard picture that is pasted: the size of the largest picture file the
/// engine takes.
const MAX_PICTURE_BYTES: usize = 256 << 20;

/// Whether a picture of `size` pixels has some and is within [`MAX_PICTURE_BYTES`].
fn fits(size: [usize; 2]) -> bool {
    size[0] > 0 && size[1] > 0 && size[0].checked_mul(size[1]).and_then(|n| n.checked_mul(4)).is_some_and(|b| b <= MAX_PICTURE_BYTES)
}

/// The PNG file contents of a clipboard picture, or `None` when it has no pixels or is too large to encode.
fn png_of(image: &egui::ColorImage) -> Option<Vec<u8>> {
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

/// Whether this build can ask the window for the system clipboard on demand. The web build gets
/// a `Paste` only from the browser's own paste gesture, so it keeps pasting what the window holds.
const ON_DEMAND: bool = cfg!(not(target_arch = "wasm32"));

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
    /// Whether the window may answer later than the next frame (native Wayland), see
    /// [`Self::set_late_answers`].
    late: bool,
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
        Paste { request: None, wait: None, running: false, sent: Vec::new(), next_id: 0, frame: 0, late: true }
    }
}

impl Paste {
    /// Say whether the window may answer a request later than the next frame. egui-winit reads
    /// the clipboard when it handles the command, right after the frame that sent it is painted,
    /// and the text is in the next frame's input (`request_paste`, `begin_regular_clipboard_paste`
    /// and `take_egui_input`), or nothing comes when there is no text; only its Wayland backend
    /// reads asynchronously. A request is then answerable for one frame, not for seconds, so a
    /// Ctrl+V after it is never taken for its answer. On Wayland that Ctrl+V within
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
    ["pasteclip", "pasteblock", "pasteorig"].into_iter().find(|p| *p == id)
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
    match p.line {
        Some(line) => {
            app.cmdline(&line);
        }
        None => {
            app.cmd.buffer.clear();
            app.start(p.id);
        }
    }
    app.paste.running = false;
}

/// Run `id`, a paste command whose `Paste` event has been read.
pub fn run_read(app: &mut CadApp, id: &'static str) {
    run_now(app, Pending { id, line: None, doc: active_doc(app), inputs: app.session.inputs });
}

/// Once per frame: ask the window for the system clipboard for a newly held paste, and give up on
/// one it never delivered. The text arrives as a `Paste` event ([`shortcut_actions`]).
pub fn pump(app: &mut CadApp, ctx: &egui::Context) {
    let (now, pasted) = ctx.input(|i| (i.time, i.events.iter().any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)))));
    if ctx.current_pass_index() == 0 {
        app.paste.frame += 1;
    }
    let (frame, late) = (app.paste.frame, app.paste.late);
    app.paste.sent.retain(|r| if late { r.until > now } else { r.frame + 1 >= frame });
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
        // A focused text field would take the `Paste` itself.
        if crate::framework::widget_has_keyboard(ctx) {
            run_now(app, p);
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            let id = app.paste.next_id;
            app.paste.next_id += 1;
            app.paste.sent.push(Sent { id, frame, until: now + ANSWER_SECS });
            ctx.request_repaint_after_secs(WAIT_SECS as f32);
            app.paste.wait = Some((p, id, now + WAIT_SECS));
        }
    }
    // A request that can no longer be answered, or the time to give up, ends the wait; a `Paste`
    // in this frame completes the held command first ([`shortcut_actions`]).
    let gone = |app: &CadApp| app.paste.wait.as_ref().is_some_and(|(_, id, _)| !app.paste.sent.iter().any(|r| r.id == *id));
    if (gone(app) || (!pasted && app.paste.wait.as_ref().is_some_and(|(_, _, deadline)| now >= *deadline)))
        && let Some((p, _, _)) = app.paste.wait.take()
    {
        run_now(app, p);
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
pub(crate) mod tests {
    use std::cell::RefCell;

    use cadcraft_engine::Session;

    use super::{ShortcutAction, shortcut_actions};
    use crate::{CadApp, Services};

    thread_local! {
        /// The picture the clipboard holds beside the text in a test (the real clipboard is not read).
        pub(crate) static PICTURE: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
    }

    fn pasted(text: &str, picture: Option<Vec<u8>>) -> Vec<ShortcutAction> {
        PICTURE.with(|p| *p.borrow_mut() = picture);
        let mut app = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { events: vec![egui::Event::Paste(text.into())], ..Default::default() });
        let out = shortcut_actions(&mut app, &ctx, Vec::new());
        let mut frame = ctx.end_pass();
        frame.textures_delta.clear();
        PICTURE.with(|p| *p.borrow_mut() = None);
        out
    }

    #[test]
    fn cells_copied_with_a_picture_paste_the_picture_and_without_one_the_table() {
        let cells = "A\tB\n1\t2";
        let with = pasted(cells, Some(vec![1, 2, 3]));
        assert_eq!(with, vec![ShortcutAction::PasteImage(vec![1, 2, 3])], "the picture comes before the table");
        let without = pasted(cells, None);
        assert_eq!(without, vec![ShortcutAction::PasteTable(cells.to_string())]);
    }
}
